//! Offline math and Mermaid rendering surfaces (issue #5).
//!
//! Fenced ```mermaid blocks and `$ … $` / `$$ … $$` math spans are
//! rendered 100% locally by pure-Rust engines — `merman` for Mermaid,
//! `latex-rust` (with its embedded STIX Two Math font) for LaTeX math —
//! on one dedicated worker thread. Results are cached by the SHA-256
//! of (kind, source) exactly like the PlantUML pipeline (issue #4), and
//! the renderer shows cached PNGs through gpui's `img` element. No
//! browser, no network, no system toolchain: diagram and math source
//! never leaves the machine, and the build stays toolchain-free.
//!
//! Degradation mirrors issue #4: a construct the engine rejects fails
//! that one surface with the engine's own message shown under the
//! preserved source; nothing blocks the editor. A failed surface is
//! not resubmitted within the session (no render churn), matching the
//! deterministic-cache philosophy of issue #4.
//!
//! Theme note: PNGs are rendered with the engines' default (dark-ink,
//! transparent-background) styling and presented by the renderer
//! inside a light "figure card" (and, inline, a fixed line-height
//! slot), so they stay readable on both themes without making the
//! render cache theme-dependent.

use crate::markdown::{Block, Inline, TableCell};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

// ----- views & snapshots -----

/// Which engine renders one surface. The variant is part of the cache
/// key: the same source text renders differently per kind (and math
/// display style differs from inline style), so the bytes must never
/// be shared across kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SurfaceKind {
    /// A ```mermaid fence.
    Mermaid,
    /// An inline `$ … $` span (text style).
    MathInline,
    /// A `$$ … $$` block (display style).
    MathDisplay,
}

impl SurfaceKind {
    /// The cache-key tag (stable; changing it invalidates caches).
    fn tag(self) -> &'static str {
        match self {
            SurfaceKind::Mermaid => "mermaid",
            SurfaceKind::MathInline => "math-inline",
            SurfaceKind::MathDisplay => "math-display",
        }
    }
}

/// SHA-256 cache key for one surface (issue #5, mirroring issue #4's
/// change 1): the kind tag and the source bytes.
fn cache_key(kind: SurfaceKind, source: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(kind.tag().as_bytes());
    h.update([0xffu8]);
    h.update(source.as_bytes());
    h.finalize().into()
}

/// What the renderer should show for one surface this frame.
#[derive(Debug, Clone, PartialEq)]
pub enum RenderView {
    /// Cached PNG bytes — render with `img`.
    Image(Arc<[u8]>),
    /// Request in flight (or not yet submitted): show a placeholder.
    Pending,
    /// The engine rejected the source: show its message.
    Failed(String),
}

/// Immutable per-frame snapshot handed to the (pure) renderer.
#[derive(Debug, Clone, Default)]
pub struct Surfaces {
    entries: HashMap<[u8; 32], Arc<[u8]>>,
    failed: HashMap<[u8; 32], String>,
}

impl Surfaces {
    /// Resolve one surface source to what to show this frame. Unknown
    /// sources read as [`RenderView::Pending`]: the app submits
    /// requests before every snapshot, so "unknown" only means "the
    /// next frame will show it".
    pub fn view(&self, kind: SurfaceKind, source: &str) -> RenderView {
        let key = cache_key(kind, source);
        if let Some(bytes) = self.entries.get(&key) {
            return RenderView::Image(bytes.clone());
        }
        if let Some(msg) = self.failed.get(&key) {
            return RenderView::Failed(msg.clone());
        }
        RenderView::Pending
    }
}

// ----- the worker -----

/// One job sent to the worker thread.
enum Job {
    Render {
        key: [u8; 32],
        kind: SurfaceKind,
        source: String,
    },
    Shutdown,
}

/// One result sent back by the worker thread.
enum Outcome {
    Rendered { key: [u8; 32], bytes: Vec<u8> },
    Failed { key: [u8; 32], error: String },
}

/// The worker's long-lived engines, built once per thread: the
/// Mermaid renderer carries the bundled Cousine font context (the PNG
/// export rasterizes text, and merman's `bundled-fonts` feature
/// supplies the faces — no host font discovery, no network), and the
/// math renderer carries the embedded STIX Two Math face.
struct WorkerEngines {
    mermaid: Result<merman::Renderer, String>,
    math_font: Result<latex_rust::MathFont, String>,
}

fn build_engines() -> WorkerEngines {
    let mermaid = (|| -> Result<merman::Renderer, String> {
        let context = merman_export::NativeFontContext::from_font_bytes(
            merman_export::bundled_font_data(),
            merman_export::NativeFontLimits::default(),
            &merman::OperationControl::new(),
        )
        .map_err(|e| format!("mermaid: font context: {e}"))?;
        merman::Renderer::builder()
            .with_native_font_context(context)
            .map_err(|e| format!("mermaid: renderer: {e}"))?
            .build()
            .map_err(|e| format!("mermaid: builder: {e}"))
    })();
    let math_font = latex_rust::MathFont::stix_two_math()
        .map_err(|e| format!("math: embedded font unavailable: {e}"));
    WorkerEngines { mermaid, math_font }
}

/// Render one surface with the worker's engine for its kind. Both
/// engines are deterministic and offline; errors carry the engine's
/// own message so the UI can show *why* a surface failed.
fn render_surface(
    kind: SurfaceKind,
    source: &str,
    engines: &WorkerEngines,
) -> Result<Vec<u8>, String> {
    match kind {
        SurfaceKind::Mermaid => {
            let renderer = engines.mermaid.as_ref().map_err(|e| e.clone())?;
            let out = renderer
                .render_png(source)
                .map_err(|e| format!("mermaid: {e}"))?;
            Ok(out.into_bytes())
        }
        SurfaceKind::MathInline | SurfaceKind::MathDisplay => {
            let font = engines.math_font.as_ref().map_err(|e| e.clone())?;
            let mut options = latex_rust::PngOptions::new();
            options.display = matches!(kind, SurfaceKind::MathDisplay);
            latex_rust::latex_to_png(source, font, &options)
                .map_err(|e| format!("math: {e}"))
        }
    }
}

fn worker_loop(jobs: Receiver<Job>, results: Sender<Outcome>) {
    let engines = build_engines();
    while let Ok(job) = jobs.recv() {
        let Job::Render { key, kind, source } = job else {
            // Shutdown: leaving the loop ends the thread (no join by
            // policy — see `Drop`).
            break;
        };
        let outcome = match render_surface(kind, &source, &engines) {
            Ok(bytes) => Outcome::Rendered { key, bytes },
            Err(error) => Outcome::Failed { key, error },
        };
        let _ = results.send(outcome);
    }
}

// ----- the engine (app-facing) -----

/// The app-facing math/Mermaid pipeline (issue #5). Owns the worker
/// thread and the SHA-256 render cache. The UI thread only calls
/// [`SurfaceEngine::ensure_requests`], [`SurfaceEngine::poll`], and
/// [`SurfaceEngine::snapshot`] — all non-blocking.
pub struct SurfaceEngine {
    tx: Option<Sender<Job>>,
    rx: Option<Receiver<Outcome>>,
    worker: Option<std::thread::JoinHandle<()>>,
    cache: Arc<Mutex<HashMap<[u8; 32], Arc<[u8]>>>>,
    failed: Arc<Mutex<HashMap<[u8; 32], String>>>,
    /// Keys with a render in flight (dedupe; main-thread only).
    pending: HashSet<[u8; 32]>,
    /// Set when completions landed since the last [`Self::take_done`].
    done: bool,
}

impl SurfaceEngine {
    pub fn new() -> Self {
        Self {
            tx: None,
            rx: None,
            worker: None,
            cache: Arc::new(Mutex::new(HashMap::new())),
            failed: Arc::new(Mutex::new(HashMap::new())),
            pending: HashSet::new(),
            done: false,
        }
    }

    /// Submit render jobs for every Mermaid fence and math span (at any
    /// nesting) that is neither cached, failed, nor already in flight.
    /// Idempotent; the app calls this before each frame's snapshot.
    pub fn ensure_requests(&mut self, blocks: &[Block]) {
        let mut requests = Vec::new();
        collect_surfaces(blocks, &mut requests);
        let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let failed = self.failed.lock().unwrap_or_else(|e| e.into_inner());
        let jobs: Vec<([u8; 32], SurfaceKind, String)> = requests
            .into_iter()
            .filter_map(|(kind, source)| {
                let key = cache_key(kind, &source);
                if self.pending.contains(&key)
                    || cache.contains_key(&key)
                    || failed.contains_key(&key)
                {
                    None
                } else {
                    Some((key, kind, source.to_string()))
                }
            })
            .collect();
        drop(cache);
        drop(failed);
        if jobs.is_empty() {
            return;
        }
        self.spawn_worker();
        let tx = self.tx.as_ref().expect("worker just spawned");
        for (key, kind, source) in jobs {
            self.pending.insert(key);
            let _ = tx.send(Job::Render { key, kind, source });
        }
    }

    fn spawn_worker(&mut self) {
        if self.worker.is_some() {
            return;
        }
        let (jtx, jrx) = mpsc::channel();
        let (otx, orx) = mpsc::channel();
        let worker = std::thread::spawn(move || worker_loop(jrx, otx));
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
                        .insert(key, error);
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
    pub fn snapshot(&self) -> Surfaces {
        Surfaces {
            entries: self
                .cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
            failed: self
                .failed
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
        }
    }
}

impl Default for SurfaceEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for SurfaceEngine {
    fn drop(&mut self) {
        // Ask the worker to exit; deliberately no join (same policy as
        // the PlantUML engine). The pure-Rust worker never outlives the
        // process anyway.
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Job::Shutdown);
        }
        self.worker = None;
    }
}

// ----- block scanning -----

/// `true` when a fence's info string selects Mermaid: the first
/// whitespace-separated token must be exactly `mermaid` (the same
/// first-token rule [`crate::plantuml::is_plantuml`] applies).
pub fn is_mermaid(info: Option<&str>) -> bool {
    info.and_then(|i| i.split_whitespace().next())
        .is_some_and(|token| token == "mermaid")
}

/// Collect every renderable surface (Mermaid fence or math span), with
/// its kind, at any nesting — including blockquotes, list items, and
/// table cells.
fn collect_surfaces(blocks: &[Block], out: &mut Vec<(SurfaceKind, String)>) {
    for block in blocks {
        match block {
            Block::CodeBlock { info, text, .. } if is_mermaid(info.as_deref()) => {
                out.push((SurfaceKind::Mermaid, text.clone()));
            }
            Block::MathBlock { text, .. } => {
                out.push((SurfaceKind::MathDisplay, text.clone()));
            }
            Block::Paragraph { children, .. } | Block::Heading { children, .. } => {
                collect_inline_math(children, out);
            }
            Block::BlockQuote { children, .. } => collect_surfaces(children, out),
            Block::List { items, .. } => {
                for item in items {
                    collect_surfaces(&item.blocks, out);
                }
            }
            Block::Table { rows, .. } => {
                for row in rows {
                    for cell in &row.cells {
                        collect_cell(cell, out);
                    }
                }
            }
            Block::Rule { .. }
            | Block::HtmlBlock { .. }
            // Non-Mermaid fences keep their highlighted source.
            | Block::CodeBlock { .. } => {}
        }
    }
}

fn collect_cell(cell: &TableCell, out: &mut Vec<(SurfaceKind, String)>) {
    collect_inline_math(&cell.inlines, out);
    collect_surfaces(&cell.blocks, out);
}

fn collect_inline_math(inlines: &[Inline], out: &mut Vec<(SurfaceKind, String)>) {
    for inline in inlines {
        match inline {
            Inline::Math(text) => out.push((SurfaceKind::MathInline, text.clone())),
            Inline::Emphasis(children)
            | Inline::Strong(children)
            | Inline::Strikethrough(children)
            | Inline::Link { children, .. } => collect_inline_math(children, out),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::parse;
    use std::time::Duration;

    /// Drive the engine until every collected surface settles (Image
    /// or Failed — never Pending), with a generous deadline.
    fn settle(engine: &mut SurfaceEngine, blocks: &[Block]) -> Surfaces {
        for _ in 0..600 {
            engine.ensure_requests(blocks);
            engine.poll();
            let snap = engine.snapshot();
            let mut requests = Vec::new();
            collect_surfaces(blocks, &mut requests);
            let settled = requests
                .iter()
                .all(|(kind, src)| snap.view(*kind, src) != RenderView::Pending);
            if settled {
                return snap;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("surfaces did not settle in time");
    }

    // ----- fence detection (mirrors the plantuml first-token rule) -----

    #[test]
    fn is_mermaid_first_token_rule() {
        assert!(is_mermaid(Some("mermaid")));
        assert!(is_mermaid(Some("mermaid title=flow")));
        assert!(!is_mermaid(Some("Mermaid")));
        assert!(!is_mermaid(Some("mmd")));
        assert!(!is_mermaid(Some("plantuml")));
        assert!(!is_mermaid(None));
    }

    // ----- cache keying (issue #5, mirrors issue #4 change 1) -----

    #[test]
    fn cache_key_is_stable_and_separates_kinds() {
        assert_eq!(
            cache_key(SurfaceKind::MathInline, "x"),
            cache_key(SurfaceKind::MathInline, "x")
        );
        assert_ne!(
            cache_key(SurfaceKind::MathInline, "x"),
            cache_key(SurfaceKind::MathDisplay, "x")
        );
        assert_ne!(
            cache_key(SurfaceKind::Mermaid, "graph TD;A-->B;"),
            cache_key(SurfaceKind::MathDisplay, "graph TD;A-->B;")
        );
    }

    // ----- block scanning -----

    #[test]
    fn collect_finds_nested_surfaces() {
        let blocks = parse("> $$x^2$$\n\n- item $y$\n\n```mermaid\ngraph TD;\nA-->B;\n```\n");
        let mut requests = Vec::new();
        collect_surfaces(&blocks, &mut requests);
        assert!(requests
            .contains(&(SurfaceKind::MathDisplay, "x^2".to_string())));
        assert!(requests.contains(&(SurfaceKind::MathInline, "y".to_string())));
        assert!(requests.contains(&(
            SurfaceKind::Mermaid,
            "graph TD;\nA-->B;".to_string()
        )));
    }

    #[test]
    fn collect_finds_math_in_table_cells() {
        let blocks = parse("| a | b |\n| --- | --- |\n| $x$ | y |\n");
        let mut requests = Vec::new();
        collect_surfaces(&blocks, &mut requests);
        assert!(requests.contains(&(SurfaceKind::MathInline, "x".to_string())));
    }

    // ----- offline rendering (the real engines, no system deps) -----

    #[test]
    fn mermaid_renders_offline() {
        // Labeled nodes: exercises the bundled-Cousine text raster
        // path, not just edge geometry.
        let source = "graph TD;\nA[Start] --> B[Done];";
        let blocks = parse(&format!("```mermaid\n{source}\n```\n"));
        let mut engine = SurfaceEngine::new();
        let snap = settle(&mut engine, &blocks);
        match snap.view(SurfaceKind::Mermaid, source) {
            RenderView::Image(bytes) => {
                assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']));
            }
            RenderView::Failed(msg) => panic!("mermaid render failed: {msg}"),
            RenderView::Pending => panic!("mermaid render pending"),
        }
    }

    #[test]
    fn math_renders_offline_inline_and_display() {
        let blocks = parse("Inline $\\frac{1}{2}$ here.\n\n$$\\sqrt{x}$$\n");
        let mut engine = SurfaceEngine::new();
        let snap = settle(&mut engine, &blocks);
        let inline = snap.view(SurfaceKind::MathInline, r"\frac{1}{2}");
        assert!(
            matches!(&inline, RenderView::Image(b) if b.starts_with(&[0x89, b'P', b'N', b'G'])),
            "inline math: {inline:?}"
        );
        let display = snap.view(SurfaceKind::MathDisplay, r"\sqrt{x}");
        assert!(
            matches!(&display, RenderView::Image(b) if b.starts_with(&[0x89, b'P', b'N', b'G'])),
            "display math: {display:?}"
        );
    }

    #[test]
    fn unsupported_math_fails_with_a_readable_message() {
        // latex-rust rejects constructs it cannot lay out with its own
        // error; the surface must carry that message instead of
        // hanging or faking a render.
        let blocks = parse("$$\\notacommand{x}$$\n");
        let mut engine = SurfaceEngine::new();
        let snap = settle(&mut engine, &blocks);
        match snap.view(SurfaceKind::MathDisplay, r"\notacommand{x}") {
            RenderView::Failed(msg) => assert!(msg.contains("math"), "got: {msg}"),
            other => panic!("expected a readable failure, got {other:?}"),
        }
    }

    // ----- cache / dedupe behavior -----

    #[test]
    fn cached_surface_is_not_resubmitted() {
        let blocks = parse("$$x$$\n");
        let mut engine = SurfaceEngine::new();
        let _ = settle(&mut engine, &blocks);
        engine.take_done(); // clear the completion that settled it
        engine.ensure_requests(&blocks);
        engine.poll();
        assert!(!engine.take_done(), "cached source re-submitted");
    }

    #[test]
    fn failed_surface_is_not_resubmitted() {
        // No render churn: a failed key stays failed for the session.
        let blocks = parse("$$\\notacommand{x}$$\n");
        let mut engine = SurfaceEngine::new();
        let _ = settle(&mut engine, &blocks);
        engine.take_done();
        engine.ensure_requests(&blocks);
        engine.poll();
        assert!(!engine.take_done(), "failed source re-submitted");
    }
}