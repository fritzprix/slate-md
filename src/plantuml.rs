//! Local PlantUML rendering pipeline (issues #4, #47).
//!
//! Fenced ```plantuml blocks are rendered 100% locally: `plantuml-core`
//! (pure Rust, default `graphviz` feature) turns diagram source into
//! SVG in-process and `resvg` rasterizes it to PNG through the bundled
//! Cousine faces — no JVM, no `plantuml.jar`, and no network for the
//! diagram families the native renderer implements. Results are cached
//! by the SHA-256 of the source, and the renderer shows cached images
//! through gpui's `img` element. Diagram source never leaves the
//! machine — there is no remote rendering path (Kroki or otherwise) in
//! this module.
//!
//! The JVM daemon is the fallback, not the default (issue #47): diagram
//! types `plantuml-core` does not implement yet go to a persistent
//! `java -jar <app-data>/plantuml.jar -pipe -tpng` child process when
//! both `java` and the jar are present, and keep their source visible
//! with a one-line hint otherwise. Degradation is still part of the
//! design (issue #4 acceptance): a failing diagram never crashes or
//! blocks the editor. All render work runs on a dedicated worker
//! thread; the UI thread only submits requests and polls completed
//! renders once per frame.
//!
//! Graphviz note: the native path lays out `dot`-based diagrams with
//! `graphviz-pure` (a pure-Rust Graphviz port), so host Graphviz is
//! not needed there. The JVM fallback keeps the issue #4 behavior: when
//! `dot` is absent from `PATH`, `!pragma layout smetana` is injected
//! into the daemon's input so PlantUML's bundled pure-Java layout
//! engine takes over. The probe runs once at engine construction, so
//! the render config (and therefore every cache key) is stable for the
//! session.
//!
//! Theming (issue #131): the active [`DiagramTheme`] rides every
//! render job — it cannot live in the frozen [`RenderConfig`] because
//! the variant flips mid-session. The worker injects the theme's
//! `skinparam` block into the source ([`theming::inject_theme`])
//! before both render paths, and the theme hash is part of the cache
//! key, so a flip re-keys the bounded LRU caches instead of
//! invalidating them (a flip back serves cached bytes).
//!
//! Pipe framing: each request writes one `@start…@enduml` diagram to
//! the daemon's stdin and reads stdout until a complete PNG (signature
//! through the terminal `IEND` chunk) arrives. An unexpected EOF marks
//! the daemon broken; it is dropped (killed) and the next request
//! spawns a fresh one — the "clean restart on crash" behavior. This
//! assumes PlantUML `-pipe` streams one image per diagram and stays
//! alive between diagrams; the restart path keeps the pipeline correct
//! even if a PlantUML build exits after each diagram instead.
//!
//! Issue #168: PlantUML reports a syntax error twice — a verbose error
//! PNG on stdout *and* an `ERROR` block on stderr — while the `-pipe`
//! process stays alive. The daemon's stderr is therefore accumulated
//! incrementally, and after each render the worker settles and scans
//! that request's stderr window: an `ERROR` report fails the diagram
//! with a concise `plantuml: <message>` hint (the error PNG is dropped,
//! not cached) while the persistent daemon is kept for the next
//! request — only a transport-level failure drops it.
//!
//! Issue #189: the JVM fallback can no longer wedge the whole
//! pipeline. The worker split in two — a dispatcher renders native
//! `plantuml-core` diagrams inline and forwards JVM-routed jobs to a
//! dedicated daemon worker, so a slow or swallowed JVM job never
//! delays native diagrams. Every daemon read is bounded by
//! [`daemon::JVM_RENDER_TIMEOUT`]: a request the jar swallows (it
//! consumed stdin without emitting a PNG or EOF) fails as a timeout,
//! kills the wedged daemon, and the next request respawns it. Before
//! a source reaches the daemon's stdin, [`framing`] validates it is
//! exactly one properly framed `@start<kind>` … `@end<kind>` block —
//! mismatched, unclosed, or multi-block inputs are rejected
//! immediately. And `PlantumlEngine::ensure_requests` skips keys
//! already recorded as failed (mirroring `SurfaceEngine`) and
//! deduplicates identical blocks within one call, so a failed diagram
//! is never re-submitted in a loop.

use std::collections::{HashMap, HashSet};
use std::env;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

mod cache;
mod daemon;
// Issue #189: the JVM `-pipe` framing guard — validates one matched
// `@start<kind>` … `@end<kind>` block before a source reaches the
// persistent daemon's stdin.
mod framing;
// Issue #170: `pub(crate)` so the image surface's SVG decoder (M2,
// ADR-02) reuses `native::shared_font_db` — the same memoized bundled
// Cousine font database that makes PlantUML SVG text render offline.
pub(crate) mod native;
mod png;
mod probe;
mod smetana;
#[cfg(test)]
mod tests;
mod theming;

use crate::render_cache::LruCache;
use cache::cache_key;
use daemon::{Job, Jvm, Outcome};
use probe::{Probes, app_data_base, find_on_path, jar_path};
pub use smetana::is_plantuml;

/// Issue #135: theme-inject + native-render one PlantUML source for
/// the PDF export worker — the same two steps the engine's native
/// path takes ([`daemon`]'s `inject_theme` → `native::render_png`),
/// minus the JVM fallback and the smetana branch: the export stays
/// pure-Rust and offline by design, and a native failure becomes the
/// degraded view's reason string, never an export abort.
pub(crate) fn render_native_themed(
    source: &str,
    theme: &crate::diagram_theme::DiagramTheme,
) -> Result<Vec<u8>, String> {
    let prepared = theming::inject_theme(source, theme);
    native::render_png(&prepared).map_err(|e| e.reason())
}

/// Settings that change the bytes the daemon produces. Frozen once at
/// engine construction (the `dot` probe does not flip mid-session).
/// The *theme* deliberately does not live here: the variant flips
/// mid-session, so [`DiagramTheme`](crate::diagram_theme::DiagramTheme)
/// rides each render job and the cache key instead.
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
/// Since issue #47 the common families render natively without a JVM,
/// so the only remaining failure is a render error whose message
/// carries the actionable detail (install hints included).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unavailable {
    /// The renderer (native or JVM fallback) failed for this diagram.
    RenderFailed(String),
}

impl Unavailable {
    /// One-line, non-blocking hint shown under the preserved source.
    pub fn hint(&self) -> String {
        match self {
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
    /// Issue #131: the theme hash the engine keyed its cache with —
    /// [`Self::view`] recomputes keys under the same theme so the
    /// renderer and the worker can never disagree about identity.
    theme_hash: [u8; 32],
    entries: HashMap<[u8; 32], Arc<[u8]>>,
    failed: HashMap<[u8; 32], Unavailable>,
}

impl Diagrams {
    fn new(config: RenderConfig, theme_hash: [u8; 32]) -> Self {
        Self {
            config,
            theme_hash,
            entries: HashMap::new(),
            failed: HashMap::new(),
        }
    }

    /// The cache key the engine uses for `source` under the snapshot's
    /// theme (shared so renderer and worker can never disagree about
    /// identity).
    fn key(&self, source: &str) -> [u8; 32] {
        cache_key(source, &self.config, &self.theme_hash)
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
        DiagramView::Pending
    }
}

// ----- the persistent daemon (issue #4 change 2) -----

/// The app-facing PlantUML pipeline (issue #4). Owns the worker thread,
/// the SHA-256 render cache, and the degradation state. The UI thread
/// only calls [`PlantumlEngine::ensure_requests`], [`PlantumlEngine::poll`],
/// and [`PlantumlEngine::snapshot`] — all non-blocking. Issue #131: the
/// caches are bounded LRUs keyed per theme, and every call carries the
/// active [`DiagramTheme`](crate::diagram_theme::DiagramTheme).
pub struct PlantumlEngine {
    config: RenderConfig,
    /// JVM fallback availability, probed once at construction (issue
    /// #47): the native render path needs neither entry.
    jvm: Jvm,
    /// Issue #189: the bounded render timeout for one JVM daemon
    /// request — a swallowed diagram fails instead of occupying the
    /// worker forever. Frozen with the workers at spawn; unit tests
    /// shorten it via `set_jvm_render_timeout`.
    jvm_render_timeout: Duration,
    tx: Option<Sender<Job>>,
    rx: Option<Receiver<Outcome>>,
    /// Issue #189: the dispatcher and the dedicated JVM fallback
    /// worker (a wedged JVM job must never delay native diagrams).
    workers: Vec<JoinHandle<()>>,
    cache: Arc<Mutex<LruCache<Arc<[u8]>>>>,
    failed: Arc<Mutex<LruCache<Unavailable>>>,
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
        // Ask the workers to exit — the dispatcher forwards the
        // shutdown to the JVM worker, which kills the daemon on the
        // way out (issue #4 change 2, issue #189). Deliberately no
        // join: a wedged JVM must never freeze app shutdown (its
        // render is timeout-bounded, so the worker exits on its own
        // shortly after). The detached workers die with the process,
        // and the child's stdio handles close with it.
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Job::Shutdown);
        }
        self.workers.clear();
    }
}

// ----- block scanning -----
