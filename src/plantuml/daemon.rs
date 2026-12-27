use crate::markdown::Block;
use std::collections::HashSet;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::*;

use super::cache::cache_key;
use super::native::{self, NativeError, Route};
use super::png::read_one_image;
use super::probe::{JAR_FILENAME, PLANTUML_RELEASES_URL, Probes};
use super::smetana::{collect_plantuml, ensure_smetana};
use super::theming::inject_theme;
use crate::diagram_theme::DiagramTheme;
use crate::render_cache::LruCache;

/// One job sent to the worker thread. Issue #131: the job carries the
/// theme the render must use — the variant can flip between jobs, so
/// the theme cannot live in the frozen [`RenderConfig`].
pub(crate) enum Job {
    Render {
        key: [u8; 32],
        source: String,
        theme: DiagramTheme,
    },
    Shutdown,
}

/// One result sent back by the worker thread.
pub(crate) enum Outcome {
    Rendered { key: [u8; 32], bytes: Vec<u8> },
    Failed { key: [u8; 32], error: String },
}

// ----- issue #168: daemon stderr ERROR detection -----

/// Cap on the retained stderr text (the failure-hint excerpt); the
/// reader thread keeps appending past it and only the tail survives.
const STDERR_TAIL_CAP: usize = 2048;

/// Issue #168 settle-window tuning (see [`Daemon::settle_stderr`]):
/// poll every `STDERR_POLL_MS`, end the wait early after
/// `STDERR_QUIET_MS` of quiet, and cap it at `STDERR_SETTLE_MAX_MS`
/// for a pathologically chatty JVM.
const STDERR_POLL_MS: u64 = 25;
const STDERR_QUIET_MS: u64 = 100;
const STDERR_SETTLE_MAX_MS: u64 = 400;

/// The daemon child's stderr, accumulated incrementally by the reader
/// thread (issue #168: the old reader copied its buffer into the
/// shared slot only after EOF, so a live persistent daemon's stderr
/// was invisible until the process died). `appended` is a monotonic
/// count of the bytes ever pushed — the position marker that delimits
/// one render request's stderr from earlier output, even while the
/// front of `text` is drained to honour [`STDERR_TAIL_CAP`].
#[derive(Default)]
struct StderrLog {
    text: String,
    appended: usize,
}

impl StderrLog {
    fn push(&mut self, chunk: &str) {
        self.text.push_str(chunk);
        self.appended += chunk.len();
        if self.text.len() > STDERR_TAIL_CAP {
            let start = self
                .text
                .floor_char_boundary(self.text.len() - STDERR_TAIL_CAP);
            self.text.drain(..start);
        }
    }

    /// The text appended after position `mark`: the exact new bytes
    /// while they are fully retained, otherwise the whole retained
    /// tail (the mark itself was drained — best effort only).
    fn since(&self, mark: usize) -> &str {
        let fresh = self.appended.saturating_sub(mark);
        if fresh >= self.text.len() {
            return &self.text;
        }
        let start = self.text.floor_char_boundary(self.text.len() - fresh);
        &self.text[start..]
    }
}

/// The result of one daemon render request (issue #168).
enum RenderOutcome {
    /// A valid PNG, with no `ERROR` report on stderr for this request.
    Image(Vec<u8>),
    /// PlantUML reported a syntax error for this diagram: the concise
    /// one-line message for the degraded hint. The daemon itself is
    /// healthy — the caller keeps it for the next request instead of
    /// respawning the JVM, and the error PNG is dropped, not cached.
    DiagramError(String),
}

/// Why a JVM render request failed (issue #168): `Diagram` is the
/// diagram's own syntax error (the daemon stays usable and the next
/// request reuses it); `Stream` is a transport-level failure (the
/// caller drops the daemon so the next request respawns it).
enum RenderFailure {
    Diagram(String),
    Stream { cause: String, stderr: String },
}

/// The persistent `java -jar plantuml.jar -pipe -tpng` child process
/// (issue #4 change 2). One diagram per request; the process stays
/// alive between requests so edits do not pay JVM startup cost. A
/// crashed daemon is detected by a dead pid or a stream EOF, dropped
/// (killed), and the next request spawns a fresh one. Issue #168: a
/// syntax error is no longer a stream failure — [`Daemon::render`]
/// scans the request's stderr window for PlantUML's `ERROR` report
/// and the daemon survives it.
pub(crate) struct Daemon {
    child: Child,
    stderr: Arc<Mutex<StderrLog>>,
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
        // the pipe and deadlock the daemon. Issue #168: append into the
        // shared log incrementally — the worker inspects stderr while
        // the persistent daemon is still alive, so the old
        // copy-at-EOF behaviour was too late to ever see an `ERROR`
        // report. The retained tail still feeds the failure hints the
        // degraded view shows.
        let log = Arc::new(Mutex::new(StderrLog::default()));
        if let Some(mut stderr) = child.stderr.take() {
            let log_c = Arc::clone(&log);
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                loop {
                    match stderr.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let chunk = String::from_utf8_lossy(&buf[..n]);
                            let mut log = log_c.lock().unwrap_or_else(|e| e.into_inner());
                            log.push(&chunk);
                        }
                    }
                }
            });
        }
        Ok(Self { child, stderr: log })
    }

    /// `true` while the child has not exited.
    fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// The retained stderr tail (the failure-hint excerpt).
    fn stderr_tail(&self) -> String {
        self.stderr
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .text
            .clone()
    }

    /// Issue #168: the stderr position marker delimiting the next
    /// render request's stderr window.
    fn stderr_mark(&self) -> usize {
        self.stderr
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .appended
    }

    /// Issue #168: wait (bounded) for the stderr pipe to go quiet so
    /// this request's `ERROR` report has landed before the scan. The
    /// two pipes deliver independently, so the error report can trail
    /// the error image by a moment; [`STDERR_QUIET_MS`] of quiet ends
    /// the wait early and [`STDERR_SETTLE_MAX_MS`] caps it.
    fn settle_stderr(&self) {
        let deadline = Instant::now() + Duration::from_millis(STDERR_SETTLE_MAX_MS);
        let quiet_needed = (STDERR_QUIET_MS / STDERR_POLL_MS) as u32;
        let mut quiet = 0;
        let mut last = self.stderr_mark();
        while quiet < quiet_needed && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(STDERR_POLL_MS));
            let now = self.stderr_mark();
            if now == last {
                quiet += 1;
            } else {
                quiet = 0;
                last = now;
            }
        }
    }

    /// Send one diagram, receive its PNG. Issue #168: after the PNG
    /// arrives, the request's stderr window is settled and scanned — a
    /// PlantUML `ERROR` report becomes a [`RenderOutcome::DiagramError`]
    /// carrying the concise one-line message, and the error PNG is
    /// dropped instead of cached. An `Err` (or EOF mapped to one)
    /// means the daemon is no longer trustworthy; the caller drops it
    /// so the next request respawns.
    fn render(&mut self, source: &str) -> io::Result<RenderOutcome> {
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
        let mark = self.stderr_mark();
        let stdout =
            self.child.stdout.as_mut().ok_or_else(|| {
                io::Error::new(io::ErrorKind::BrokenPipe, "daemon stdout missing")
            })?;
        let bytes = read_one_image(stdout)?.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "plantuml daemon closed the stream without a PNG",
            )
        })?;
        self.settle_stderr();
        let message = {
            let log = self.stderr.lock().unwrap_or_else(|e| e.into_inner());
            extract_plantuml_error(log.since(mark))
        };
        match message {
            Some(message) => Ok(RenderOutcome::DiagramError(message)),
            None => Ok(RenderOutcome::Image(bytes)),
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        // Never leave a JVM behind (issue #4 change 2: shutdown on exit).
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Issue #168: extract the concise one-line error from a PlantUML
/// stderr error report. Probe-verified format (plantuml 1.2023.12,
/// `-pipe -tpng`): an `ERROR` marker line, an error-count line, then
/// the message lines —
///
/// ```text
/// ERROR
/// 1
/// Syntax Error?
/// Some diagram description contains errors
/// ```
///
/// Returns `plantuml: <messages joined>` for the first report block,
/// or `None` when the text carries no exact `ERROR` marker line (a
/// valid render's stderr is empty, probe-verified, and JVM chatter
/// never matches the bare marker). The joined message is capped so
/// the degraded hint stays one line.
pub(crate) fn extract_plantuml_error(stderr: &str) -> Option<String> {
    let mut messages: Vec<String> = Vec::new();
    let mut in_block = false;
    let mut skip_count = false;
    for line in stderr.lines() {
        let trimmed = line.trim();
        if trimmed == "ERROR" {
            if in_block && !messages.is_empty() {
                break; // a second report: the first block wins
            }
            in_block = true;
            skip_count = true;
            continue;
        }
        if !in_block {
            continue;
        }
        if skip_count && !trimmed.is_empty() {
            skip_count = false;
            if trimmed.chars().all(|c| c.is_ascii_digit()) {
                continue; // the error-count line is not a message
            }
        }
        if trimmed.is_empty() {
            continue;
        }
        messages.push(trimmed.to_string());
        if messages.iter().map(String::len).sum::<usize>() >= 256 {
            break; // keep the hint bounded
        }
    }
    if !in_block {
        return None;
    }
    let detail = if messages.is_empty() {
        "diagram rejected".to_string()
    } else {
        messages.join(" ").chars().take(200).collect()
    };
    Some(format!("plantuml: {detail}"))
}

/// Local JVM fallback availability (issue #47): the probed `java` and
/// `plantuml.jar` paths, plus the expected jar location quoted by the
/// degraded hint when the fallback cannot be used. The native render
/// path (`native.rs`) needs none of this.
#[derive(Debug, Clone)]
pub(crate) struct Jvm {
    pub(crate) java: Option<PathBuf>,
    pub(crate) jar: Option<PathBuf>,
    pub(crate) jar_expected: Option<PathBuf>,
}

impl Jvm {
    /// `true` when both prerequisites resolved, i.e. the daemon can run.
    pub(crate) fn ready(&self) -> bool {
        self.java.is_some() && self.jar.is_some()
    }

    /// Why the JVM fallback cannot be used — the install detail the
    /// degraded hint quotes (the old `JavaMissing`/`JarMissing` hints
    /// from issue #4, now folded into the render-failed message).
    pub(crate) fn missing_note(&self) -> String {
        if self.java.is_none() {
            return "no Java runtime found on PATH — install a JRE for diagram types the native renderer lacks".to_string();
        }
        let path = self
            .jar_expected
            .clone()
            .unwrap_or_else(|| PathBuf::from(JAR_FILENAME));
        format!(
            "plantuml.jar not found at {} — download it from {} for diagram types the native renderer lacks",
            path.display(),
            PLANTUML_RELEASES_URL
        )
    }
}

/// Worker thread body: renders natively first (issue #47) and only
/// touches the JVM daemon for diagram types the native renderer does
/// not implement — and only when `java` and `plantuml.jar` are both
/// present. Owns the daemon, serializes render requests, and reports
/// outcomes on the result channel. Runs entirely off the UI thread —
/// the editor never waits on a render.
pub(crate) fn worker_loop(
    jobs: Receiver<Job>,
    results: Sender<Outcome>,
    jvm: Jvm,
    config: RenderConfig,
) {
    let mut daemon: Option<Daemon> = None;
    while let Ok(job) = jobs.recv() {
        let Job::Render { key, source, theme } = job else {
            // Shutdown: leaving the loop drops `daemon`, killing the
            // child (issue #4 change 2).
            break;
        };
        // Issue #131: paint the diagram with the job's theme. The
        // injection runs before routing so the native and JVM paths
        // produce theme-consistent bytes for the one cache key; a
        // source that declares its own theme passes through verbatim.
        let prepared = inject_theme(&source, &theme);
        // Issue #47: native first. Deterministic failures (syntax
        // errors, missing `@start` block) never pay JVM startup, and
        // `Unsupported`/`Empty` fall back to the daemon only when one
        // is installed.
        match native::render_png(&prepared) {
            Ok(bytes) => {
                let _ = results.send(Outcome::Rendered { key, bytes });
                continue;
            }
            Err(err) => {
                if native::route(&err, jvm.ready()) == Route::FallbackJvm {
                    // Fall through to the JVM daemon below.
                } else {
                    let mut error = err.reason();
                    if matches!(err, NativeError::Unsupported(_) | NativeError::Empty) {
                        // `route` surfaces these only when no JVM is ready.
                        error.push_str(". ");
                        error.push_str(&jvm.missing_note());
                    }
                    let _ = results.send(Outcome::Failed { key, error });
                    continue;
                }
            }
        }
        // ----- JVM fallback path (issue #4): daemon flow unchanged -----
        let (Some(java), Some(jar)) = (jvm.java.clone(), jvm.jar.clone()) else {
            // Unreachable: `route` falls back only when the JVM is ready.
            let _ = results.send(Outcome::Failed {
                key,
                error: "JVM fallback requested but java or plantuml.jar is missing".to_string(),
            });
            continue;
        };
        let prepared = ensure_smetana(&prepared, config.smetana);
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
            match d.render(&prepared) {
                Ok(RenderOutcome::Image(bytes)) => Ok(bytes),
                Ok(RenderOutcome::DiagramError(message)) => Err(RenderFailure::Diagram(message)),
                Err(e) => Err(RenderFailure::Stream {
                    cause: e.to_string(),
                    stderr: d.stderr_tail(),
                }),
            }
        };
        match outcome {
            Ok(bytes) => {
                let _ = results.send(Outcome::Rendered { key, bytes });
            }
            // Issue #168: the syntax error belongs to the diagram, not
            // the daemon — surface the concise message and keep the
            // persistent JVM for the next request instead of caching
            // PlantUML's error PNG.
            Err(RenderFailure::Diagram(message)) => {
                let _ = results.send(Outcome::Failed {
                    key,
                    error: message,
                });
            }
            Err(RenderFailure::Stream { cause, stderr }) => {
                daemon = None;
                let detail = if stderr.trim().is_empty() {
                    cause
                } else {
                    format!("{cause} (plantuml stderr: {})", stderr.trim())
                };
                let _ = results.send(Outcome::Failed { key, error: detail });
            }
        }
    }
}

// ----- the engine (app-facing) -----

impl PlantumlEngine {
    /// Build with injected probes (unit tests never need a JVM).
    pub(crate) fn with_probes(probes: Probes) -> Self {
        let config = RenderConfig {
            smetana: !probes.dot,
        };
        Self {
            config,
            jvm: Jvm {
                java: probes.java,
                jar: probes.jar,
                jar_expected: probes.jar_expected,
            },
            tx: None,
            rx: None,
            worker: None,
            // Issue #131: bounded LRU caches — the theme hash is part
            // of every key, so both themes' renders coexist under the
            // entry/byte budgets instead of growing unbounded.
            cache: Arc::new(Mutex::new(LruCache::new_default())),
            failed: Arc::new(Mutex::new(LruCache::new_default())),
            pending: HashSet::new(),
            done: false,
        }
    }

    /// Submit render jobs for every `plantuml` block (at any nesting)
    /// that is neither cached nor already in flight. Idempotent; the
    /// app calls this before each frame's snapshot. Since issue #47
    /// this always runs — the native path needs no prerequisites.
    /// Issue #131: `theme` keys the cache and rides the jobs; a cache
    /// hit refreshes the entry's LRU position.
    pub fn ensure_requests(&mut self, blocks: &[Block], theme: &DiagramTheme) {
        let mut sources = Vec::new();
        collect_plantuml(blocks, &mut sources);
        let theme_hash = theme.hash_tag();
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let jobs: Vec<([u8; 32], String)> = sources
            .into_iter()
            .filter_map(|source| {
                let key = cache_key(&source, &self.config, &theme_hash);
                if self.pending.contains(&key) || cache.get(&key).is_some() {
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
            let _ = tx.send(Job::Render {
                key,
                source,
                theme: *theme,
            });
        }
    }

    pub(crate) fn spawn_worker(&mut self) {
        if self.worker.is_some() {
            return;
        }
        let (jtx, jrx) = mpsc::channel();
        let (otx, orx) = mpsc::channel();
        // The worker renders natively first; the JVM config only tells
        // it whether a fallback daemon is available (issue #47).
        let jvm = self.jvm.clone();
        let config = self.config;
        let worker = std::thread::spawn(move || worker_loop(jrx, otx, jvm, config));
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
                    let len = bytes.len();
                    self.cache.lock().unwrap_or_else(|e| e.into_inner()).insert(
                        key,
                        Arc::from(bytes.into_boxed_slice()),
                        len,
                    );
                    self.pending.remove(&key);
                    self.done = true;
                }
                Ok(Outcome::Failed { key, error }) => {
                    let len = error.len();
                    self.failed
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(key, Unavailable::RenderFailed(error), len);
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

    /// Whether any submission is still in flight — submitted by
    /// `ensure_requests` but not finished by the worker thread (or not
    /// drained by `poll`) yet. Issue #151: the preview's render-wake
    /// task uses this to decide whether to keep polling; when it goes
    /// false the wake disarms itself.
    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }
}
