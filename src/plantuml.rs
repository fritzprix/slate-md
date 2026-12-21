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

use std::collections::{HashMap, HashSet};
use std::env;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;


mod cache;
mod daemon;
mod png;
mod probe;
mod smetana;
#[cfg(test)]
mod tests;

pub use smetana::is_plantuml;
use cache::cache_key;
use daemon::{Job, Outcome};
use probe::{app_data_base, find_on_path, jar_path, PLANTUML_RELEASES_URL, Probes};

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
