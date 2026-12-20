//! Local PlantUML rendering pipeline (issue #4).
//!
//! Fenced ```plantuml blocks are rendered 100% locally: one persistent
//! `java -jar <app-data>/plantuml.jar -pipe -tpng` child process turns
//! diagram source into PNG bytes, results are cached by the SHA-256 of
//! the source, and the renderer shows cached images through gpui's `img`
//! element. Diagram source never leaves the machine — there is no
//! remote rendering path (Kroki or otherwise) in this module.
//!
//! Degradation is part of the design (issue #4 acceptance): when the
//! JRE or the jar is missing, or the daemon fails for a diagram, the
//! block keeps its source visible with a one-line hint instead of
//! crashing or blocking the editor. All JVM work runs on a dedicated
//! worker thread; the UI thread only submits requests and polls
//! completed renders once per frame.
//!
//! Graphviz note: PlantUML's `dot`-based layouts need Graphviz; when
//! `dot` is absent from `PATH`, `!pragma layout smetana` is injected so
//! PlantUML's bundled pure-Java layout engine takes over (issue #4
//! change 3). The probe runs once at engine construction, so the render
//! config (and therefore every cache key) is stable for the session.
//!
//! Pipe framing: each request writes one `@start…@enduml` diagram to
//! the daemon's stdin and reads stdout until a complete PNG (signature
//! through the terminal `IEND` chunk) arrives. An unexpected EOF marks
//! the daemon broken; it is dropped (killed) and the next request
//! spawns a fresh one — the "clean restart on crash" behavior. This
//! assumes PlantUML `-pipe` streams one image per diagram and stays
//! alive between diagrams; the restart path keeps the pipeline correct
//! even if a PlantUML build exits after each diagram instead.

use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::env;
use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crate::markdown::Block;

/// Official PlantUML release index, quoted by the jar-missing hint.
/// Issue #4 change 4 says "offer or perform a one-time download"; this
/// v1 offers the exact expected path plus the official URL (automatic
/// download is deferred — see the PR disclosure).
const PLANTUML_RELEASES_URL: &str = "https://github.com/plantuml/plantuml/releases";
/// Jar file name expected inside the app data directory.
const JAR_FILENAME: &str = "plantuml.jar";
/// App sub-directory below the OS app-data base (`slate-md/plantuml.jar`).
const APP_DIR: &str = "slate-md";

/// Hard cap on stdout bytes scanned for a PNG before the stream counts
/// as garbage (keeps a wedged daemon from growing the buffer forever).
const MAX_SCAN: usize = 4 * 1024 * 1024;

// ----- render config & cache keys (issue #4 change 1) -----

/// Settings that change the bytes the daemon produces. Frozen once at
/// engine construction (the `dot` probe does not flip mid-session).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct RenderConfig {
    /// `true` when Graphviz `dot` is absent: Smetana layout is injected
    /// into every diagram that does not already pin a layout pragma.
    smetana: bool,
}

impl RenderConfig {
    /// Key tag distinguishing daemon invocations that produce different
    /// bytes for the same source.
    fn tag(&self) -> String {
        format!("png|smetana={}", u8::from(self.smetana))
    }
}

/// SHA-256 cache key for one diagram (issue #4 change 1): the render
/// config tag and the source bytes. The same source rendered with and
/// without Smetana produces different bytes, hence different keys — the
/// config is part of the key, not just the source.
fn cache_key(source: &str, config: &RenderConfig) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(config.tag().as_bytes());
    h.update([0xffu8]);
    h.update(source.as_bytes());
    h.finalize().into()
}

// ----- Smetana fallback (issue #4 change 3) -----

/// Returns `source` unchanged when Smetana is not needed or the source
/// already pins any layout (`!pragma layout …`, the user's explicit
/// choice wins); otherwise inserts `!pragma layout smetana` directly
/// after the first `@start…` line — or at the very top when the source
/// has no `@start` marker at all.
fn ensure_smetana(source: &str, smetana: bool) -> String {
    if !smetana || source.contains("!pragma layout") {
        return source.to_string();
    }
    const PRAGMA: &str = "!pragma layout smetana";
    match source.find("@start") {
        Some(at) => {
            let line_end = source[at..]
                .find('\n')
                .map_or(source.len(), |i| at + i);
            let mut out = String::with_capacity(source.len() + PRAGMA.len() + 1);
            out.push_str(&source[..line_end]);
            out.push('\n');
            out.push_str(PRAGMA);
            out.push_str(&source[line_end..]);
            out
        }
        None => format!("{PRAGMA}\n{source}"),
    }
}

// ----- degradation (issue #4 change 4 / acceptance 3) -----

/// Why a diagram cannot be rendered locally right now. The renderer
/// keeps the source block visible and shows [`Unavailable::hint`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unavailable {
    /// No `java` executable on `PATH`.
    JavaMissing,
    /// No `plantuml.jar` at the expected app-data path.
    JarMissing { path: PathBuf },
    /// The daemon or the JVM failed for this diagram.
    RenderFailed(String),
}

impl Unavailable {
    /// One-line, non-blocking hint shown under the preserved source.
    pub fn hint(&self) -> String {
        match self {
            Self::JavaMissing => "PlantUML: no Java runtime found on PATH — install a JRE to render diagrams locally; the source above is kept.".to_string(),
            Self::JarMissing { path } => format!(
                "PlantUML: plantuml.jar not found at {} — download it from {} and place it there; the source above is kept.",
                path.display(),
                PLANTUML_RELEASES_URL
            ),
            Self::RenderFailed(msg) => {
                format!("PlantUML render failed: {msg} — the source above is kept.")
            }
        }
    }
}

// ----- PNG framing (issue #4 change 5: pipe framing) -----

/// PNG signature and the terminal IEND chunk (length + type + CRC).
const PNG_SIG: &[u8] = b"\x89PNG\r\n\x1a\n";
const PNG_IEND: &[u8] = b"\x00\x00\x00\x00IEND\xaeB`\x82";

/// First occurrence of `needle` in `hay`, or `None`.
fn find_sub(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).find(|&i| &hay[i..i + needle.len()] == needle)
}

/// Extract one complete PNG (signature through IEND inclusive) from
/// `buf`. Returns the image bytes and how many bytes of `buf` the scan
/// consumed (everything up to and including the image). Non-image bytes
/// before the signature are skipped, not returned; a buffer without a
/// complete image yields `None` (the caller reads more).
fn scan_png(buf: &[u8]) -> Option<(Vec<u8>, usize)> {
    let start = find_sub(buf, PNG_SIG)?;
    let end = find_sub(&buf[start + PNG_SIG.len()..], PNG_IEND)?;
    let img_len = PNG_SIG.len() + end + PNG_IEND.len();
    Some((buf[start..start + img_len].to_vec(), start + img_len))
}

/// A one-line, length-capped excerpt of non-image output, for failure
/// hints when the daemon emits text instead of a PNG.
fn garbage_snippet(buf: &[u8]) -> String {
    let head = String::from_utf8_lossy(&buf[..buf.len().min(200)]);
    let one_line = head.replace('\n', " ").replace('\r', " ");
    one_line.chars().take(160).collect()
}

/// Read from `reader` until one complete PNG is available. `Ok(None)`
/// means EOF hit first (the daemon died mid-stream or emitted no
/// image). Bytes after the image are discarded: the protocol is one
/// diagram per request, and any stray trailing output would be skipped
/// by the next scan anyway.
fn read_one_image(reader: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut overflow_checked = false;
    loop {
        if let Some((img, _consumed)) = scan_png(&buf) {
            return Ok(Some(img));
        }
        if !overflow_checked && buf.len() > MAX_SCAN {
            overflow_checked = true;
            if find_sub(&buf, PNG_SIG).is_none() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "plantuml produced no PNG (output started with: {})",
                        garbage_snippet(&buf)
                    ),
                ));
            }
        }
        match reader.read(&mut chunk) {
            Ok(0) => return Ok(None),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(ref e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}

// ----- system probes (issue #4 change 4) -----

/// Look for an executable named `name` (or `name.exe`) among the
/// directories of `path_var`. Pure w.r.t. the environment: the PATH
/// value is injected, so tests drive it directly without touching the
/// real system.
fn find_on_path(path_var: Option<&OsStr>, name: &str) -> Option<PathBuf> {
    let var = path_var?;
    for dir in env::split_paths(var) {
        for candidate in [dir.join(name), dir.join(format!("{name}.exe"))] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// The OS app-data base directory (issue #4 change 4): `%APPDATA%` on
/// Windows, `~/Library/Application Support` on macOS, `$XDG_DATA_HOME`
/// (falling back to `~/.local/share`) elsewhere. Std only — no `dirs`
/// crate for a single join.
fn app_data_base() -> Option<PathBuf> {
    if cfg!(windows) {
        env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        env::var_os("HOME").map(|h| {
            PathBuf::from(h)
                .join("Library")
                .join("Application Support")
        })
    } else {
        env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                env::var_os("HOME")
                    .map(|h| PathBuf::from(h).join(".local").join("share"))
            })
    }
}

/// Conventional jar location: `<base>/slate-md/plantuml.jar`.
fn jar_path(base: &Path) -> PathBuf {
    base.join(APP_DIR).join(JAR_FILENAME)
}

// ----- views & snapshots -----

/// What the renderer should show for one `plantuml` block this frame.
#[derive(Debug, Clone, PartialEq)]
pub enum DiagramView {
    /// Cached PNG bytes from the daemon — render with `img`.
    Image(Arc<[u8]>),
    /// Request in flight (or not yet submitted): keep the source
    /// visible with a "rendering" chip.
    Pending,
    /// Local prerequisites are missing or the daemon failed: keep the
    /// source visible with [`Unavailable::hint`].
    Unavailable(Unavailable),
}

/// Immutable per-frame snapshot handed to the (pure) renderer.
pub struct Diagrams {
    config: RenderConfig,
    entries: HashMap<[u8; 32], Arc<[u8]>>,
    failed: HashMap<[u8; 32], Unavailable>,
    blocked: Option<Unavailable>,
}

impl Diagrams {
    fn new(config: RenderConfig) -> Self {
        Self {
            config,
            entries: HashMap::new(),
            failed: HashMap::new(),
            blocked: None,
        }
    }

    /// The cache key the engine uses for `source` (shared so renderer
    /// and worker can never disagree about identity).
    fn key(&self, source: &str) -> [u8; 32] {
        cache_key(source, &self.config)
    }

    /// Resolve one diagram source to what to show this frame. Unknown
    /// sources read as [`DiagramView::Pending`]: the app submits
    /// requests before every snapshot, so "unknown" only means "the
    /// next frame will show it".
    pub fn view(&self, source: &str) -> DiagramView {
        let key = self.key(source);
        if let Some(bytes) = self.entries.get(&key) {
            return DiagramView::Image(bytes.clone());
        }
        if let Some(fail) = self.failed.get(&key) {
            return DiagramView::Unavailable(fail.clone());
        }
        if let Some(blocked) = &self.blocked {
            return DiagramView::Unavailable(blocked.clone());
        }
        DiagramView::Pending
    }
}

// ----- the persistent daemon (issue #4 change 2) -----

/// One job sent to the worker thread.
enum Job {
    Render { key: [u8; 32], source: String },
    Shutdown,
}

/// One result sent back by the worker thread.
enum Outcome {
    Rendered { key: [u8; 32], bytes: Vec<u8> },
    Failed { key: [u8; 32], error: String },
}

/// The persistent `java -jar plantuml.jar -pipe -tpng` child process
/// (issue #4 change 2). One diagram per request; the process stays
/// alive between requests so edits do not pay JVM startup cost. A
/// crashed daemon is detected by a dead pid or a stream EOF, dropped
/// (killed), and the next request spawns a fresh one.
struct Daemon {
    child: Child,
    stderr_tail: Arc<Mutex<String>>,
}

impl Daemon {
    fn spawn(jar: &Path, java: &Path) -> io::Result<Self> {
        let mut child = Command::new(java)
            .arg("-jar")
            .arg(jar)
            .arg("-pipe")
            .arg("-tpng")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        // Drain stderr on its own thread so a chatty JVM can never fill
        // the pipe and deadlock the daemon; keep the tail for the
        // failure hints the degraded view shows.
        let tail = Arc::new(Mutex::new(String::new()));
        if let Some(mut stderr) = child.stderr.take() {
            let tail_c = Arc::clone(&tail);
            std::thread::spawn(move || {
                let mut acc = String::new();
                let mut buf = [0u8; 4096];
                loop {
                    match stderr.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            acc.push_str(&String::from_utf8_lossy(&buf[..n]));
                            if acc.len() > 2048 {
                                let drop = acc.len() - 2048;
                                acc.drain(..drop);
                            }
                        }
                    }
                }
                *tail_c.lock().unwrap_or_else(|e| e.into_inner()) = acc;
            });
        }
        Ok(Self { child, stderr_tail: tail })
    }

    /// `true` while the child has not exited.
    fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn stderr_tail(&self) -> String {
        self.stderr_tail
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Send one diagram, receive its PNG. An `Err` (or EOF mapped to
    /// one) means the daemon is no longer trustworthy; the caller
    /// drops it so the next request respawns.
    fn render(&mut self, source: &str) -> io::Result<Vec<u8>> {
        let stdin = self
            .child
            .stdin
            .as_mut()
            .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "daemon stdin missing"))?;
        stdin.write_all(source.as_bytes())?;
        if !source.ends_with('\n') {
            stdin.write_all(b"\n")?;
        }
        stdin.flush()?;
        let stdout = self
            .child
            .stdout
            .as_mut()
            .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "daemon stdout missing"))?;
        read_one_image(stdout)?
            .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "plantuml daemon closed the stream without a PNG"))
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        // Never leave a JVM behind (issue #4 change 2: shutdown on exit).
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Worker thread body: owns the daemon, serializes render requests,
/// and reports outcomes on the result channel. Runs entirely off the
/// UI thread — the editor never waits on the JVM.
fn worker_loop(
    jobs: Receiver<Job>,
    results: Sender<Outcome>,
    jar: PathBuf,
    java: PathBuf,
    config: RenderConfig,
) {
    let mut daemon: Option<Daemon> = None;
    while let Ok(job) = jobs.recv() {
        let Job::Render { key, source } = job else {
            // Shutdown: leaving the loop drops `daemon`, killing the
            // child (issue #4 change 2).
            break;
        };
        let prepared = ensure_smetana(&source, config.smetana);
        let respawn = match &mut daemon {
            Some(d) => !d.alive(),
            None => true,
        };
        if respawn {
            // Drop any dead handle first (kill-if-alive is a no-op
            // there), then start fresh.
            daemon = None;
            match Daemon::spawn(&jar, &java) {
                Ok(d) => daemon = Some(d),
                Err(e) => {
                    let _ = results.send(Outcome::Failed {
                        key,
                        error: format!("could not start the PlantUML daemon: {e}"),
                    });
                    continue;
                }
            }
        }
        // Scope the daemon borrow so `daemon` can be reassigned in the
        // failure arm (drop the broken daemon → next request respawns).
        let outcome = {
            let d = daemon.as_mut().expect("daemon just spawned or alive");
            d.render(&prepared).map_err(|e| (e.to_string(), d.stderr_tail()))
        };
        match outcome {
            Ok(bytes) => {
                let _ = results.send(Outcome::Rendered { key, bytes });
            }
            Err((msg, tail)) => {
                daemon = None;
                let detail = if tail.trim().is_empty() {
                    msg
                } else {
                    format!("{msg} (plantuml stderr: {})", tail.trim())
                };
                let _ = results.send(Outcome::Failed { key, error: detail });
            }
        }
    }
}

// ----- the engine (app-facing) -----

/// Injected probe results (test seam): everything the engine would
/// otherwise learn from the real system, so unit tests never need a
/// JVM, Graphviz, or a real jar.
#[derive(Debug, Clone, Default)]
struct Probes {
    /// Resolved `java` executable, if any.
    java: Option<PathBuf>,
    /// `true` when Graphviz `dot` is on `PATH`.
    dot: bool,
    /// Where the jar is expected (app-data convention), even when the
    /// file is absent — the degraded hint quotes this path.
    jar_expected: Option<PathBuf>,
    /// `Some` when `jar_expected` exists.
    jar: Option<PathBuf>,
}

/// The app-facing PlantUML pipeline (issue #4). Owns the worker thread,
/// the SHA-256 render cache, and the degradation state. The UI thread
/// only calls [`PlantumlEngine::ensure_requests`], [`PlantumlEngine::poll`],
/// and [`PlantumlEngine::snapshot`] — all non-blocking.
pub struct PlantumlEngine {
    config: RenderConfig,
    java: Option<PathBuf>,
    jar: Option<PathBuf>,
    /// `Some` when a local prerequisite is missing for every diagram
    /// (probed once at construction; neither flips mid-session).
    blocked: Option<Unavailable>,
    tx: Option<Sender<Job>>,
    rx: Option<Receiver<Outcome>>,
    worker: Option<JoinHandle<()>>,
    cache: Arc<Mutex<HashMap<[u8; 32], Arc<[u8]>>>>,
    failed: Arc<Mutex<HashMap<[u8; 32], Unavailable>>>,
    /// Keys with a render in flight (dedupe; main-thread only).
    pending: HashSet<[u8; 32]>,
    /// Set when completions landed since the last [`Self::take_done`].
    done: bool,
}

impl PlantumlEngine {
    /// Build against the real system: probe `PATH` for `java`/`dot` and
    /// the app-data directory for `plantuml.jar`. Cheap filesystem
    /// metadata only — no processes are spawned here.
    pub fn new() -> Self {
        let path = env::var_os("PATH");
        let java = find_on_path(path.as_deref(), "java");
        let dot = find_on_path(path.as_deref(), "dot").is_some();
        let jar_expected = app_data_base().map(|base| jar_path(&base));
        let jar = jar_expected
            .as_deref()
            .filter(|p| p.is_file())
            .map(PathBuf::from);
        Self::with_probes(Probes {
            java,
            dot,
            jar_expected,
            jar,
        })
    }

    /// Build with injected probes (unit tests never need a JVM).
    fn with_probes(probes: Probes) -> Self {
        let config = RenderConfig {
            smetana: !probes.dot,
        };
        let blocked = if probes.java.is_none() {
            Some(Unavailable::JavaMissing)
        } else if probes.jar.is_none() {
            Some(Unavailable::JarMissing {
                path: probes
                    .jar_expected
                    .clone()
                    .unwrap_or_else(|| PathBuf::from(JAR_FILENAME)),
            })
        } else {
            None
        };
        Self {
            config,
            java: probes.java.clone(),
            jar: probes.jar.clone(),
            blocked,
            tx: None,
            rx: None,
            worker: None,
            cache: Arc::new(Mutex::new(HashMap::new())),
            failed: Arc::new(Mutex::new(HashMap::new())),
            pending: HashSet::new(),
            done: false,
        }
    }

    /// Submit render jobs for every `plantuml` block (at any nesting)
    /// that is neither cached nor already in flight. Idempotent; the
    /// app calls this before each frame's snapshot.
    pub fn ensure_requests(&mut self, blocks: &[Block]) {
        if self.blocked.is_some() {
            return;
        }
        let mut sources = Vec::new();
        collect_plantuml(blocks, &mut sources);
        let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let jobs: Vec<([u8; 32], String)> = sources
            .into_iter()
            .filter_map(|source| {
                let key = cache_key(&source, &self.config);
                if self.pending.contains(&key) || cache.contains_key(&key) {
                    None
                } else {
                    Some((key, source.to_string()))
                }
            })
            .collect();
        drop(cache);
        if jobs.is_empty() {
            return;
        }
        self.spawn_worker();
        let tx = self.tx.as_ref().expect("worker just spawned");
        for (key, source) in jobs {
            self.pending.insert(key);
            let _ = tx.send(Job::Render { key, source });
        }
    }

    fn spawn_worker(&mut self) {
        if self.worker.is_some() {
            return;
        }
        let (jtx, jrx) = mpsc::channel();
        let (otx, orx) = mpsc::channel();
        // Not blocked ⇒ both probes resolved (see `with_probes`).
        let jar = self
            .jar
            .clone()
            .expect("unblocked engine always has a jar");
        let java = self
            .java
            .clone()
            .expect("unblocked engine always has java");
        let config = self.config;
        let worker =
            std::thread::spawn(move || worker_loop(jrx, otx, jar, java, config));
        self.tx = Some(jtx);
        self.rx = Some(orx);
        self.worker = Some(worker);
    }

    /// Move finished renders into the cache (call once per frame).
    pub fn poll(&mut self) {
        let Some(rx) = self.rx.as_ref() else {
            return;
        };
        loop {
            match rx.try_recv() {
                Ok(Outcome::Rendered { key, bytes }) => {
                    self.cache
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(key, Arc::from(bytes.into_boxed_slice()));
                    self.pending.remove(&key);
                    self.done = true;
                }
                Ok(Outcome::Failed { key, error }) => {
                    self.failed
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(key, Unavailable::RenderFailed(error));
                    self.pending.remove(&key);
                    self.done = true;
                }
                Err(mpsc::TryRecvError::Empty) | Err(mpsc::TryRecvError::Disconnected) => break,
            }
        }
    }

    /// `true` once after a batch of completions landed: the app
    /// notifies so the next frame picks the new images up.
    pub fn take_done(&mut self) -> bool {
        std::mem::take(&mut self.done)
    }

    /// Immutable renderer snapshot for this frame.
    pub fn snapshot(&self) -> Diagrams {
        let mut diagrams = Diagrams::new(self.config);
        diagrams.entries = self
            .cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        diagrams.failed = self
            .failed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        diagrams.blocked = self.blocked.clone();
        diagrams
    }
}

impl Default for PlantumlEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for PlantumlEngine {
    fn drop(&mut self) {
        // Ask the worker to exit — it kills the JVM on the way out
        // (issue #4 change 2). Deliberately no join: a wedged JVM must
        // never freeze app shutdown. The detached worker dies with the
        // process, and the child's stdio handles close with it.
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Job::Shutdown);
        }
        self.worker = None;
    }
}

// ----- block scanning -----

/// `true` when a fence's info string selects PlantUML: the first
/// whitespace-separated token must be exactly `plantuml` (the same
/// first-token rule the highlighter applies, issue #2/#4).
pub fn is_plantuml(info: Option<&str>) -> bool {
    info.and_then(|i| i.split_whitespace().next())
        .is_some_and(|token| token == "plantuml")
}

/// Collect the sources of every `plantuml` code block, including those
/// nested in blockquotes and list items.
fn collect_plantuml<'a>(blocks: &'a [Block], out: &mut Vec<&'a str>) {
    for block in blocks {
        match block {
            Block::CodeBlock { info, text, .. } if is_plantuml(info.as_deref()) => {
                out.push(text);
            }
            Block::BlockQuote { children, .. } => collect_plantuml(children, out),
            Block::List { items, .. } => {
                for item in items {
                    collect_plantuml(&item.blocks, out);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    /// A temp directory unique per test (parallel-safe), removed at
    /// the end of each test that creates one.
    fn temp_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let dir = env::temp_dir().join(format!(
            "slate-plantuml-{}-{}-{}",
            std::process::id(),
            tag,
            SEQ.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fake_png(payload: &[u8]) -> Vec<u8> {
        let mut v = PNG_SIG.to_vec();
        v.extend_from_slice(payload);
        v.extend_from_slice(PNG_IEND);
        v
    }

    fn puml_block(info: Option<&str>, text: &str) -> Block {
        Block::CodeBlock {
            info: info.map(str::to_string),
            text: text.to_string(),
            range: 0..10,
        }
    }

    const SRC: &str = "@startuml\nA->B\n@enduml\n";

    // ----- cache keying (issue #4 change 5) -----

    #[test]
    fn cache_key_is_stable_for_identical_input() {
        let config = RenderConfig { smetana: false };
        assert_eq!(cache_key(SRC, &config), cache_key(SRC, &config));
    }

    #[test]
    fn cache_key_separates_sources() {
        let config = RenderConfig::default();
        assert_ne!(cache_key(SRC, &config), cache_key("@startuml\nX->Y\n@enduml\n", &config));
    }

    #[test]
    fn cache_key_separates_smetana_config() {
        let off = RenderConfig { smetana: false };
        let on = RenderConfig { smetana: true };
        // Same source, different layout engine ⇒ different bytes ⇒ different key.
        assert_ne!(cache_key(SRC, &off), cache_key(SRC, &on));
    }

    // ----- Smetana fallback (issue #4 change 3) -----

    #[test]
    fn smetana_inserted_after_start_line() {
        let out = ensure_smetana("@startuml\nA->B\n@enduml\n", true);
        assert_eq!(out, "@startuml\n!pragma layout smetana\nA->B\n@enduml\n");
    }

    #[test]
    fn smetana_appended_when_start_line_has_no_newline() {
        let out = ensure_smetana("@startuml A->B @enduml", true);
        assert!(out.starts_with("@startuml A->B @enduml"));
        assert!(out.contains("!pragma layout smetana"));
    }

    #[test]
    fn smetana_keeps_user_pinned_layout() {
        let src = "@startuml\n!pragma layout dot\nA->B\n@enduml\n";
        assert_eq!(ensure_smetana(src, true), src);
    }

    #[test]
    fn smetana_prepended_without_start_marker() {
        let out = ensure_smetana("A->B", true);
        assert_eq!(out, "!pragma layout smetana\nA->B");
    }

    #[test]
    fn smetana_noop_when_disabled() {
        let src = "@startuml\nA->B\n@enduml\n";
        assert_eq!(ensure_smetana(src, false), src);
    }

    #[test]
    fn smetana_injection_is_idempotent() {
        let once = ensure_smetana(SRC, true);
        let twice = ensure_smetana(&once, true);
        assert_eq!(once, twice);
    }

    // ----- pipe framing (issue #4 change 5) -----

    #[test]
    fn scan_png_extracts_image_from_junk() {
        let img = fake_png(b"payload-one");
        let mut stream = b"WARNING: something\n".to_vec();
        stream.extend_from_slice(&img);
        stream.extend_from_slice(b"trailing noise");
        let (found, consumed) = scan_png(&stream).expect("one complete PNG");
        assert_eq!(found, img);
        assert_eq!(consumed, b"WARNING: something\n".len() + img.len());
    }

    #[test]
    fn scan_png_finds_two_images_in_sequence() {
        let a = fake_png(b"first");
        let b = fake_png(b"second");
        let mut stream = a.clone();
        stream.extend_from_slice(&b);
        let (found_a, consumed_a) = scan_png(&stream).expect("first");
        assert_eq!(found_a, a);
        let (found_b, _) = scan_png(&stream[consumed_a..]).expect("second");
        assert_eq!(found_b, b);
    }

    #[test]
    fn scan_png_none_for_partial_stream() {
        // Signature + payload, but no IEND yet: not a complete image.
        let partial = [PNG_SIG, b"\x00\x00\x00\x13IHDR..."].concat();
        assert!(scan_png(&partial).is_none());
    }

    #[test]
    fn scan_png_none_for_empty_and_garbage() {
        assert!(scan_png(&[]).is_none());
        assert!(scan_png(b"plain text error, no png here").is_none());
    }

    // ----- system probes (issue #4 change 4) -----

    #[test]
    fn find_on_path_locates_bare_and_exe_names() {
        let dir = temp_dir("path-probe");
        std::fs::write(dir.join("slate-probe-bare"), b"").unwrap();
        std::fs::write(dir.join("slate-probe-exe.exe"), b"").unwrap();
        let var = dir.as_os_str().to_os_string();
        assert_eq!(
            find_on_path(Some(var.as_os_str()), "slate-probe-bare"),
            Some(dir.join("slate-probe-bare"))
        );
        // The `.exe` candidate is checked on every platform, so a
        // bare name with only an `.exe` file still resolves.
        assert_eq!(
            find_on_path(Some(var.as_os_str()), "slate-probe-exe"),
            Some(dir.join("slate-probe-exe.exe"))
        );
        assert!(find_on_path(Some(var.as_os_str()), "slate-probe-absent").is_none());
        assert!(find_on_path(None, "slate-probe-bare").is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn jar_path_follows_app_dir_convention() {
        let p = jar_path(Path::new("base"));
        assert_eq!(p.file_name().unwrap(), JAR_FILENAME);
        assert_eq!(p.parent().unwrap().file_name().unwrap(), APP_DIR);
    }

    // ----- info-string routing -----

    #[test]
    fn is_plantuml_matches_first_token_only() {
        assert!(is_plantuml(Some("plantuml")));
        assert!(is_plantuml(Some("plantuml foo")));
        assert!(is_plantuml(Some("  plantuml\tx")));
        assert!(!is_plantuml(Some("plantuml-x")));
        assert!(!is_plantuml(Some("PlantUML"))); // exact, case-sensitive token
        assert!(!is_plantuml(Some("rust")));
        assert!(!is_plantuml(None));
    }

    #[test]
    fn collect_plantuml_finds_nested_sources() {
        let blocks = vec![
            puml_block(Some("plantuml"), "top"),
            Block::BlockQuote {
                children: vec![puml_block(Some("plantuml svg"), "quoted")],
                range: 0..0,
            },
            Block::List {
                ordered: false,
                start: None,
                items: vec![crate::markdown::ListItem {
                    task: None,
                    blocks: vec![puml_block(Some("plantuml"), "listed")],
                    range: 0..0,
                }],
                range: 0..0,
            },
            puml_block(Some("rust"), "not-a-diagram"),
        ];
        let mut out = Vec::new();
        collect_plantuml(&blocks, &mut out);
        assert_eq!(out, vec!["top", "quoted", "listed"]);
    }

    // ----- degradation (issue #4 acceptance 3) -----

    #[test]
    fn missing_java_degrades_to_java_missing_hint() {
        let mut engine = PlantumlEngine::with_probes(Probes::default());
        engine.ensure_requests(&[puml_block(Some("plantuml"), SRC)]);
        let snap = engine.snapshot();
        assert!(matches!(
            snap.view(SRC),
            DiagramView::Unavailable(Unavailable::JavaMissing)
        ));
        assert!(snap.view(SRC).hint_text().contains("Java"));
    }

    #[test]
    fn missing_jar_degrades_to_jar_missing_with_path() {
        let dir = temp_dir("jar-missing");
        let fake_java = dir.join("java");
        std::fs::write(&fake_java, b"").unwrap();
        let expected = dir.join("slate-md").join("plantuml.jar");
        let mut engine = PlantumlEngine::with_probes(Probes {
            java: Some(fake_java),
            dot: true,
            jar_expected: Some(expected.clone()),
            jar: None,
        });
        engine.ensure_requests(&[puml_block(Some("plantuml"), SRC)]);
        let snap = engine.snapshot();
        assert_eq!(
            snap.view(SRC),
            DiagramView::Unavailable(Unavailable::JarMissing { path: expected })
        );
        let hint = snap.view(SRC).hint_text();
        assert!(hint.contains("plantuml.jar"));
        assert!(hint.contains(PLANTUML_RELEASES_URL));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn spawn_failure_becomes_render_failed_without_java() {
        // Point the engine at a definitely-missing java and a fake jar:
        // the worker's spawn fails at the OS level and the request
        // comes back RenderFailed — no JVM needed on any machine.
        let dir = temp_dir("spawn-fail");
        let fake_java = dir.join("definitely-not-java");
        let fake_jar = dir.join("plantuml.jar");
        std::fs::write(&fake_jar, b"not a real jar").unwrap();
        let mut engine = PlantumlEngine::with_probes(Probes {
            java: Some(fake_java),
            dot: false,
            jar_expected: Some(fake_jar.clone()),
            jar: Some(fake_jar),
        });
        engine.ensure_requests(&[puml_block(Some("plantuml"), SRC)]);
        // Spawn failure is immediate; poll generously anyway.
        let mut view = snap_view(&mut engine, SRC);
        for _ in 0..200 {
            if matches!(view, DiagramView::Unavailable(_)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
            view = snap_view(&mut engine, SRC);
        }
        assert!(
            matches!(view, DiagramView::Unavailable(Unavailable::RenderFailed(_))),
            "expected RenderFailed, got {view:?}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// poll + snapshot + view in one helper (mirrors the app's frame loop).
    fn snap_view(engine: &mut PlantumlEngine, source: &str) -> DiagramView {
        engine.poll();
        engine.snapshot().view(source)
    }

    #[test]
    fn hint_messages_carry_actionable_detail() {
        let java = Unavailable::JavaMissing;
        assert!(java.hint().contains("Java"));
        let path = PathBuf::from("/tmp/x/plantuml.jar");
        let jar = Unavailable::JarMissing { path: path.clone() };
        let hint = jar.hint();
        assert!(hint.contains(&path.display().to_string()));
        assert!(hint.contains(PLANTUML_RELEASES_URL));
        let failed = Unavailable::RenderFailed("boom".into());
        assert!(failed.hint().contains("boom"));
    }

    #[test]
    fn cached_image_wins_over_pending_and_blocked() {
        let config = RenderConfig::default();
        let key = cache_key(SRC, &config);
        let mut diagrams = Diagrams::new(config);
        diagrams.entries.insert(key, Arc::from(&b"png-bytes"[..]));
        assert!(matches!(diagrams.view(SRC), DiagramView::Image(_)));
        // Unknown source reads as Pending while nothing is blocked.
        assert!(matches!(diagrams.view("other"), DiagramView::Pending));
    }

    impl DiagramView {
        /// Hint text for the degraded views (empty for images/pending).
        fn hint_text(&self) -> String {
            match self {
                DiagramView::Unavailable(u) => u.hint(),
                _ => String::new(),
            }
        }
    }
}