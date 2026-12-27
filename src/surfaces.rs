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
//! Theme note (issue #131): every surface renders with the active
//! [`DiagramTheme`] derived from the resolved preview palette —
//! Mermaid through a compiled merman theme document (transparent
//! canvas, `surface` node fills, `accent` strokes, `ink` labels,
//! `ink_dim` edges, `border` clusters; a source that declares its own
//! Mermaid theme wins via `ThemePrecedence::Source`), math through the
//! palette's ink on a transparent PNG. The theme hash is part of every
//! cache key, so a variant flip re-keys the bounded LRU caches instead
//! of invalidating them: a flip back serves cached bytes.
//!
//! Degradation mirrors issue #4: a construct the engine rejects fails
//! that one surface with the engine's own message shown under the
//! preserved source; nothing blocks the editor. A failed surface is
//! not resubmitted within the session (no render churn), matching the
//! deterministic-cache philosophy of issue #4 — failed entries are
//! keyed per theme, so a failure under one theme never blocks the
//! other.

use crate::diagram_theme::{DiagramTheme, hex6};
use crate::image_surface;
use crate::markdown::{Block, Inline, TableCell};
use crate::render_cache::LruCache;
use gpui::RenderImage;
use image::RgbaImage;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};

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
    /// An inline `![alt](dest)` image (issue #169).
    Image,
}

impl SurfaceKind {
    /// The cache-key tag (stable; changing it invalidates caches).
    fn tag(self) -> &'static str {
        match self {
            SurfaceKind::Mermaid => "mermaid",
            SurfaceKind::MathInline => "math-inline",
            SurfaceKind::MathDisplay => "math-display",
            SurfaceKind::Image => "image",
        }
    }
}

/// Decoded image payload for one inline image (issue #169): the GPUI
/// `RenderImage` built once on the worker (issue #187 — the channel
/// swap and `RenderImage::new` happen there, so repaints reuse the
/// same texture handle instead of re-uploading pixels per frame).
#[derive(Clone, Debug)]
pub struct DecodedSurfaceImage {
    pub width: u32,
    pub height: u32,
    /// Issue #187: the GPUI render surface built once on the worker
    /// (RGBA→BGRA swap + `RenderImage::new`), so every repaint reuses
    /// the same texture handle instead of reallocating pixels and
    /// re-uploading to the sprite atlas per frame. Pixels read back
    /// BGRA via [`RenderImage::as_bytes`].
    pub render_image: Arc<RenderImage>,
}

/// Issue #187: GPUI `RenderImage` stores BGRA; decoded surfaces are
/// RGBA. Built once on the worker thread, never on the UI thread.
fn bgra_render_image(rgba: RgbaImage) -> Arc<RenderImage> {
    let mut bgra = rgba;
    for pixel in bgra.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new([image::Frame::new(bgra)]))
}

/// What the renderer should show for one inline image this frame.
#[derive(Clone)]
pub enum ImageView {
    Ready(DecodedSurfaceImage),
    Pending,
    Failed(String),
}

/// SHA-256 cache key for one surface (issue #5, mirroring issue #4's
/// change 1, extended by issue #131): the kind tag, the theme hash,
/// and the source bytes. The same source renders differently per kind
/// *and* per theme (math display style differs from inline; Mermaid
/// and math colors follow the palette), so the bytes must never be
/// shared across kinds or themes. Mixing the theme in — instead of
/// clearing the cache on a variant flip — is what makes a flip back
/// serve cached bytes.
fn cache_key(kind: SurfaceKind, theme_hash: &[u8; 32], source: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(kind.tag().as_bytes());
    h.update([0xffu8]);
    h.update(theme_hash);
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
    /// Issue #131: the theme hash the engine keyed its cache with —
    /// [`Self::view`] recomputes keys under the same theme so the
    /// renderer and the worker can never disagree about identity.
    theme_hash: [u8; 32],
    entries: HashMap<[u8; 32], Arc<[u8]>>,
    failed: HashMap<[u8; 32], String>,
    /// Issue #169: document directory used to resolve relative image
    /// paths; `None` means an unsaved buffer (resolve against CWD).
    base_dir: Option<PathBuf>,
    /// Issue #170: the `remote_images` setting this snapshot was
    /// taken under. [`Self::image_view`] fails remote destinations
    /// immediately while it is off (REQ-004: no fetch, chip +
    /// reason) — and because no failure entry is recorded for the
    /// gated case, flipping the setting on retries without a cache
    /// clear (the no-resubmit rule only masks recorded failures).
    remote_images: bool,
    images: HashMap<[u8; 32], DecodedSurfaceImage>,
    image_failed: HashMap<[u8; 32], String>,
    /// Issue #187: known `(width, height)` per destination from an
    /// earlier successful decode, for the open document only — the
    /// renderer reserves the same box while a re-decode is in flight
    /// instead of collapsing to the chip.
    image_dims: HashMap<String, (u32, u32)>,
}

impl Surfaces {
    /// Resolve one surface source to what to show this frame. Unknown
    /// sources read as [`RenderView::Pending`]: the app submits
    /// requests before every snapshot, so "unknown" only means "the
    /// next frame will show it".
    pub fn view(&self, kind: SurfaceKind, source: &str) -> RenderView {
        let key = cache_key(kind, &self.theme_hash, source);
        if let Some(bytes) = self.entries.get(&key) {
            return RenderView::Image(bytes.clone());
        }
        if let Some(msg) = self.failed.get(&key) {
            return RenderView::Failed(msg.clone());
        }
        RenderView::Pending
    }

    /// Resolve one inline image destination for this frame. Unknown
    /// sources read as [`ImageView::Pending`].
    pub fn image_view(&self, dest: &str) -> ImageView {
        // Issue #170 (REQ-004): with the setting off, remote
        // destinations degrade immediately — the worker never
        // submits a fetch, so nothing is in flight or recorded. The
        // gate precedes the cache lookups: the setting governs
        // rendering, not just fetching, so a decode cached under an
        // earlier "on" frame does not leak through a flip to "off".
        if !self.remote_images && image_surface::is_remote(dest) {
            return ImageView::Failed(
                image_surface::ImageReason::RemoteDisabled
                    .user_message()
                    .to_string(),
            );
        }
        match image_surface::cache_key(dest, self.base_dir.as_deref()) {
            Err(reason) => ImageView::Failed(reason.user_message().to_string()),
            Ok(key) => {
                if let Some(image) = self.images.get(&key) {
                    return ImageView::Ready(image.clone());
                }
                if let Some(msg) = self.image_failed.get(&key) {
                    return ImageView::Failed(msg.clone());
                }
                ImageView::Pending
            }
        }
    }

    /// Issue #187: dimensions recorded from an earlier successful
    /// decode of this destination — `None` until the first decode
    /// lands (or once the document leaves and the engine retires the
    /// entry).
    pub fn image_dimensions(&self, dest: &str) -> Option<(u32, u32)> {
        self.image_dims.get(dest).copied()
    }
}

// ----- the worker -----

/// One job sent to the worker thread. Issue #131: the job carries the
/// theme the render must use — the variant can flip between jobs.
enum Job {
    Render {
        key: [u8; 32],
        kind: SurfaceKind,
        source: String,
        theme: DiagramTheme,
    },
    DecodeImage {
        key: [u8; 32],
        dest: String,
        base_dir: Option<PathBuf>,
        /// Issue #170: the `remote_images` setting at submission
        /// time — the worker's fetch gate (REQ-004). A remote
        /// destination is only ever submitted while the setting is
        /// on; the flag rides the job so a mid-flight settings flip
        /// cannot change an in-flight job's behavior.
        remote_images: bool,
    },
    Shutdown,
}

/// One result sent back by the worker thread.
enum Outcome {
    Rendered {
        key: [u8; 32],
        bytes: Vec<u8>,
    },
    Failed {
        key: [u8; 32],
        error: String,
    },
    ImageReady {
        key: [u8; 32],
        dest: String,
        image: DecodedSurfaceImage,
    },
    ImageFailed {
        key: [u8; 32],
        error: String,
    },
}

/// The worker's long-lived engines, built once per thread: the
/// Mermaid renderer carries the native font context (the PNG export
/// rasterizes text through it), and the math renderer carries the
/// embedded STIX Two Math face.
///
/// Issue #65: the Mermaid context admits the bundled Cousine faces as
/// explicit priority sources *and* the platform's system fonts, so
/// scripts Cousine does not cover (Korean, emoji) rasterize with real
/// glyphs while Latin text keeps its bundled metrics. No network and
/// no toolchain are involved; system discovery is bounded and
/// cancellable inside merman-export's font catalog, and memoized
/// process-wide (see [`shared_mermaid_font_context`]).
///
/// Issue #135: `pub(crate)` — the PDF export worker rebuilds these
/// engines on its own thread and reuses [`render_surface`] for every
/// diagram/math PNG it embeds, off the UI thread.
pub(crate) struct WorkerEngines {
    mermaid: Result<merman::Renderer, String>,
    math_font: Result<latex_rust::MathFont, String>,
    /// Issue #131: compiled Mermaid themes memoized per theme hash —
    /// one palette compiles one document once, and every diagram (and
    /// every later flip back to that palette) reuses the resolved
    /// theme. Keyed by [`DiagramTheme::hash_tag`].
    mermaid_themes: HashMap<[u8; 32], merman::theme::ThemeSelection>,
}

/// Issue #65: the process-wide memo for the Mermaid font context.
/// System font discovery is a bounded walk of the platform font roots
/// that measures seconds on a cold cache (6.5 s on the #65 dev
/// machine), so every worker shares one scan instead of repeating it
/// per thread. The memo also caches the bundled-only fallback result,
/// so a machine without system discovery pays the attempt once.
static SHARED_MERMAID_FONTS: OnceLock<Result<merman_export::NativeFontContext, String>> =
    OnceLock::new();

fn shared_mermaid_font_context() -> Result<merman_export::NativeFontContext, String> {
    SHARED_MERMAID_FONTS
        .get_or_init(|| {
            let control = merman::OperationControl::new();
            build_mermaid_font_context(&control)
        })
        .clone()
}

/// Issue #65: stage the bundled Cousine faces as individual files in a
/// fresh per-worker temp directory, returning the directory and the
/// face paths in `bundled_font_data`'s order (regular, bold, italic —
/// the explicit-source priority order the catalog admits them in).
/// `NativeFontOptions` accepts file paths only while the bundled faces
/// live in the binary as byte buffers; a partial staging failure
/// removes the directory instead of leaking it.
fn stage_bundled_faces() -> std::io::Result<(PathBuf, Vec<PathBuf>)> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "slate-md-mermaid-fonts-{}-{seq}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir)?;
    let mut paths = Vec::new();
    for (i, bytes) in merman_export::bundled_font_data().enumerate() {
        let path = dir.join(format!("cousine-{i}.ttf"));
        if let Err(e) = std::fs::write(&path, bytes) {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(e);
        }
        paths.push(path);
    }
    Ok((dir, paths))
}

/// Issue #65: the preferred Mermaid font context — the bundled Cousine
/// faces as explicit priority sources plus bounded system-font
/// discovery, so uncovered scripts fall back to platform faces (the
/// local experiment for #65 measured byte-identical Latin renders and
/// real Korean/emoji glyphs, 447 catalog faces on a stock Linux
/// desktop). The catalog materializes the admitted faces into memory
/// during `load` — a probe render stayed byte-identical after the
/// staged directory was removed — so the files are only needed for
/// discovery and are removed here, best-effort (a platform holding
/// the last handle leaves them for the OS temp policy).
fn try_system_font_context(
    control: &merman::OperationControl,
) -> Result<merman_export::NativeFontContext, String> {
    let (dir, paths) =
        stage_bundled_faces().map_err(|e| format!("mermaid: staging bundled faces: {e}"))?;
    let mut opts = merman_export::NativeFontOptions::default();
    for path in &paths {
        opts = opts.with_font_file(path.clone());
    }
    let result = opts
        .with_system_fonts(true)
        .with_limits(merman_export::NativeFontLimits::default())
        .load(control);
    let _ = std::fs::remove_dir_all(&dir);
    result.map_err(|e| format!("mermaid: system font context: {e}"))
}

/// Issue #65: build the Mermaid native font context, preferring
/// bundled-plus-system faces and falling back to the bundled-only
/// context (the pre-#65 behavior) when that fails, so a diagram always
/// renders even where system font discovery is unavailable.
fn build_mermaid_font_context(
    control: &merman::OperationControl,
) -> Result<merman_export::NativeFontContext, String> {
    match try_system_font_context(control) {
        Ok(context) => Ok(context),
        Err(system_err) => merman_export::NativeFontContext::from_font_bytes(
            merman_export::bundled_font_data(),
            merman_export::NativeFontLimits::default(),
            control,
        )
        .map_err(|e| format!("mermaid: font context (system attempt failed — {system_err}): {e}")),
    }
}

/// Issue #135: `pub(crate)` — the PDF export worker builds these once
/// per export via [`build_engines`] (the process-wide font-context
/// memo makes the rebuild cheap) and renders every diagram surface
/// with [`render_surface`].
pub(crate) fn build_engines() -> WorkerEngines {
    let mermaid = shared_mermaid_font_context().and_then(|context| {
        merman::Renderer::builder()
            .with_native_font_context(context)
            .map_err(|e| format!("mermaid: renderer: {e}"))?
            .build()
            .map_err(|e| format!("mermaid: builder: {e}"))
    });
    let math_font = latex_rust::MathFont::stix_two_math()
        .map_err(|e| format!("math: embedded font unavailable: {e}"));
    WorkerEngines {
        mermaid,
        math_font,
        mermaid_themes: HashMap::new(),
    }
}

// ----- issue #131: the Mermaid theme document -----

/// The Mermaid v2 theme document for one palette (design §5.1):
/// transparent canvas, `surface` node fills, `accent` node strokes,
/// `ink` labels, `ink_dim` edges, `border` clusters. The compiler
/// derives the remaining roles from the seed; every role the design
/// names is pinned explicitly so the render is deterministic.
fn mermaid_theme_document(theme: &DiagramTheme) -> String {
    let appearance = if theme.dark { "dark" } else { "light" };
    let ink = hex6(theme.ink);
    let ink_dim = hex6(theme.ink_dim);
    let accent = hex6(theme.accent);
    let surface = hex6(theme.surface);
    let border = hex6(theme.border);
    format!(
        r##"{{
  "schema_version": 2,
  "default_appearance": "{appearance}",
  "appearances": {{
    "{appearance}": {{
      "seed": {{
        "canvas": "#00000000",
        "ink": "{ink}",
        "accent": "{accent}",
        "surface": "{surface}",
        "callout": "{surface}"
      }},
      "roles": {{
        "surface.node": "{surface}",
        "surface.container": "{surface}",
        "surface.callout": "{surface}",
        "surface.emphasis": "{surface}",
        "stroke.border": "{border}",
        "stroke.connector": "{ink_dim}",
        "stroke.guide": "{ink_dim}",
        "text.primary": "{ink}",
        "text.muted": "{ink_dim}",
        "text.title": "{ink}",
        "text.callout": "{ink}"
      }}
    }}
  }}
}}"##
    )
}

/// Issue #131: the preset-fallback notice is logged once per process
/// (design §5.1: "fallback logs once to stderr").
static PRESET_FALLBACK_LOGGED: OnceLock<()> = OnceLock::new();

fn log_preset_fallback_once(reason: &str) {
    if PRESET_FALLBACK_LOGGED.set(()).is_ok() {
        eprintln!(
            "slate-md: Mermaid theme document rejected ({reason}); \
             themed diagram renders fall back to the merman Studio preset"
        );
    }
}

/// Issue #131: the compiled Mermaid theme for one palette, memoized
/// per theme hash in the worker's engines. `ThemeSelection::document`
/// validates the document up front; a rejection degrades to merman's
/// paired Studio preset (logged once) so a diagram always renders —
/// defensive per design §5.1. `ThemePrecedence::Source` keeps an
/// authored Mermaid theme (`%%{init: {"theme": …}}%%`) in charge when
/// the source declares one (design decision #4).
fn mermaid_theme_selection(
    engines: &mut WorkerEngines,
    theme: &DiagramTheme,
) -> Result<merman::theme::ThemeSelection, String> {
    let tag = theme.hash_tag();
    if let Some(selection) = engines.mermaid_themes.get(&tag) {
        return Ok(selection.clone());
    }
    let appearance = if theme.dark {
        merman::theme::Appearance::Dark
    } else {
        merman::theme::Appearance::Light
    };
    let selection =
        match serde_json::from_str::<merman::theme::ThemeDocument>(&mermaid_theme_document(theme))
            .map_err(|e| e.to_string())
            .and_then(|document| {
                merman::theme::ThemeSelection::document(document, Some(appearance))
                    .map_err(|e| e.to_string())
            }) {
            Ok(selection) => selection,
            Err(reason) => {
                log_preset_fallback_once(&reason);
                merman::theme::ThemeSelection::preset(
                    merman::theme::BuiltinPreset::Studio,
                    Some(appearance),
                )
            }
        };
    let selection = selection.with_precedence(merman::theme::ThemePrecedence::Source);
    engines.mermaid_themes.insert(tag, selection.clone());
    Ok(selection)
}

/// Render one surface with the worker's engine for its kind. Both
/// engines are deterministic and offline; errors carry the engine's
/// own message so the UI can show *why* a surface failed. Issue
/// #131: `theme` selects the colors — Mermaid through the compiled
/// theme document, math through the palette's ink on a transparent
/// PNG (the figure card supplies the backdrop on both themes).
/// Issue #135: `pub(crate)` — the PDF export worker renders every
/// diagram/math surface through this same function off the UI thread.
pub(crate) fn render_surface(
    kind: SurfaceKind,
    source: &str,
    engines: &mut WorkerEngines,
    theme: &DiagramTheme,
) -> Result<Vec<u8>, String> {
    match kind {
        SurfaceKind::Mermaid => {
            let selection = mermaid_theme_selection(engines, theme)?;
            let renderer = engines.mermaid.as_ref().map_err(|e| e.clone())?;
            // Same bounded defaults `render_png` uses, with the
            // renderer's own graphical request carrying the native
            // theme — the font context and output profile stay
            // exactly what the unprompted path produces.
            let request = merman::PngRequest::default()
                .with_svg(renderer.default_svg_request().with_native_theme(selection));
            let out = renderer
                .render_png_with(source, request, merman::OperationControl::new())
                .map_err(|e| format!("mermaid: {e}"))?;
            Ok(out.into_bytes())
        }
        SurfaceKind::MathInline | SurfaceKind::MathDisplay => {
            let font = engines.math_font.as_ref().map_err(|e| e.clone())?;
            let mut options = latex_rust::PngOptions::new();
            options.display = matches!(kind, SurfaceKind::MathDisplay);
            // Issue #131: math ink follows the active palette and the
            // PNG stays transparent, so the surface reads on both
            // themes without the engine guessing a backdrop.
            options.color = latex_rust::Color::rgb(
                ((theme.ink >> 16) & 0xff) as u8,
                ((theme.ink >> 8) & 0xff) as u8,
                (theme.ink & 0xff) as u8,
            );
            options.background = latex_rust::PngBackground::Transparent;
            latex_rust::latex_to_png(source, font, &options).map_err(|e| format!("math: {e}"))
        }
        SurfaceKind::Image => {
            // Image decode is a separate worker job (`Job::DecodeImage`);
            // this PNG path is never used for inline images.
            Err("image: decode uses the image worker path".into())
        }
    }
}

fn worker_loop(jobs: Receiver<Job>, results: Sender<Outcome>) {
    let mut engines = build_engines();
    while let Ok(job) = jobs.recv() {
        match job {
            Job::Shutdown => {
                // Leaving the loop ends the thread (no join by
                // policy — see `Drop`).
                break;
            }
            Job::Render {
                key,
                kind,
                source,
                theme,
            } => {
                let outcome = match render_surface(kind, &source, &mut engines, &theme) {
                    Ok(bytes) => Outcome::Rendered { key, bytes },
                    Err(error) => Outcome::Failed { key, error },
                };
                let _ = results.send(outcome);
            }
            Job::DecodeImage {
                key,
                dest,
                base_dir,
                remote_images,
            } => {
                let outcome =
                    match image_surface::load_and_decode(&dest, base_dir.as_deref(), remote_images)
                    {
                        Ok(rgba) => Outcome::ImageReady {
                            key,
                            dest,
                            image: DecodedSurfaceImage {
                                width: rgba.width(),
                                height: rgba.height(),
                                render_image: bgra_render_image(rgba),
                            },
                        },
                        Err(reason) => Outcome::ImageFailed {
                            key,
                            error: reason.user_message().to_string(),
                        },
                    };
                let _ = results.send(outcome);
            }
        }
    }
}

// ----- the engine (app-facing) -----

/// The app-facing math/Mermaid pipeline (issue #5). Owns the worker
/// thread and the SHA-256 render cache. The UI thread only calls
/// [`SurfaceEngine::ensure_requests`], [`SurfaceEngine::poll`], and
/// [`SurfaceEngine::snapshot`] — all non-blocking. Issue #131: the
/// caches are bounded LRUs keyed per theme, and every call carries
/// the active [`DiagramTheme`].
pub struct SurfaceEngine {
    tx: Option<Sender<Job>>,
    rx: Option<Receiver<Outcome>>,
    worker: Option<std::thread::JoinHandle<()>>,
    cache: Arc<Mutex<LruCache<Arc<[u8]>>>>,
    failed: Arc<Mutex<LruCache<String>>>,
    /// Issue #169: decoded inline images, keyed by source identity.
    image_cache: Arc<Mutex<LruCache<DecodedSurfaceImage>>>,
    image_failed: Arc<Mutex<LruCache<String>>>,
    /// Issue #187: dimensions of the open document's decoded images,
    /// keyed by destination — backs the layout-stable pending box and
    /// is retired per document on every `ensure_requests`.
    image_dims: Arc<Mutex<HashMap<String, (u32, u32)>>>,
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
            // Issue #131: bounded LRU caches — the theme hash is part
            // of every key, so both themes' renders coexist under the
            // entry/byte budgets instead of growing unbounded.
            cache: Arc::new(Mutex::new(LruCache::new_default())),
            failed: Arc::new(Mutex::new(LruCache::new_default())),
            image_cache: Arc::new(Mutex::new(LruCache::new(
                crate::render_cache::CACHE_MAX_ENTRIES,
                crate::render_cache::IMAGE_CACHE_MAX_BYTES,
            ))),
            image_failed: Arc::new(Mutex::new(LruCache::new_default())),
            image_dims: Arc::new(Mutex::new(HashMap::new())),
            pending: HashSet::new(),
            done: false,
        }
    }

    /// Submit render jobs for every Mermaid fence and math span (at any
    /// nesting) that is neither cached, failed, nor already in flight.
    /// Idempotent; the app calls this before each frame's snapshot.
    /// Issue #131: `theme` keys the cache and rides the jobs; a cache
    /// hit refreshes the entry's LRU position. Issue #170:
    /// `remote_images` gates remote image destinations — with the
    /// setting off they are never submitted (the snapshot degrades
    /// them immediately instead, and the absence of a recorded
    /// failure keeps a later flip-on from being masked by the
    /// no-resubmit rule).
    pub fn ensure_requests(
        &mut self,
        blocks: &[Block],
        theme: &DiagramTheme,
        base_dir: Option<&Path>,
        remote_images: bool,
    ) {
        let mut requests = Vec::new();
        collect_surfaces(blocks, &mut requests);
        let theme_hash = theme.hash_tag();
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let failed = self.failed.lock().unwrap_or_else(|e| e.into_inner());
        let jobs: Vec<([u8; 32], SurfaceKind, String)> = requests
            .into_iter()
            .filter_map(|(kind, source)| {
                if kind == SurfaceKind::Image {
                    return None;
                }
                let key = cache_key(kind, &theme_hash, &source);
                if self.pending.contains(&key) || failed.peek(&key).is_some() {
                    return None;
                }
                if cache.get(&key).is_some() {
                    // Cached render for this theme — `get` refreshed
                    // its LRU position, so hot diagrams survive
                    // eviction pressure.
                    return None;
                }
                Some((key, kind, source.to_string()))
            })
            .collect();
        drop(cache);
        drop(failed);

        let mut image_dests = Vec::new();
        collect_images(blocks, &mut image_dests);
        let mut image_cache = self.image_cache.lock().unwrap_or_else(|e| e.into_inner());
        let image_failed = self.image_failed.lock().unwrap_or_else(|e| e.into_inner());
        // Issue #187: pin every live destination of the open document
        // so eviction cannot cycle the document's own images
        // (evict→re-decode→evict oscillation under the byte budget),
        // and retire dimension entries for documents that left.
        let mut pin_keys: HashSet<[u8; 32]> = HashSet::new();
        let mut image_jobs: Vec<([u8; 32], String)> = Vec::new();
        for dest in &image_dests {
            // Issue #170 (REQ-004): a remote destination with
            // the setting off is never submitted — no socket,
            // no worker job, no recorded failure.
            if !remote_images && image_surface::is_remote(dest) {
                continue;
            }
            let key = match image_surface::cache_key(dest, base_dir) {
                Ok(key) => key,
                Err(_) => continue,
            };
            pin_keys.insert(key);
            if self.pending.contains(&key) || image_failed.peek(&key).is_some() {
                continue;
            }
            if image_cache.get(&key).is_some() {
                continue;
            }
            image_jobs.push((key, dest.clone()));
        }
        image_cache.set_pinned(&pin_keys);
        drop(image_cache);
        drop(image_failed);
        self.image_dims
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|dest, _| image_dests.iter().any(|keep| keep == dest));

        if jobs.is_empty() && image_jobs.is_empty() {
            return;
        }
        self.spawn_worker();
        let tx = self.tx.as_ref().expect("worker just spawned");
        for (key, kind, source) in jobs {
            self.pending.insert(key);
            let _ = tx.send(Job::Render {
                key,
                kind,
                source,
                theme: *theme,
            });
        }
        let base_dir_owned = base_dir.map(Path::to_path_buf);
        for (key, dest) in image_jobs {
            self.pending.insert(key);
            let _ = tx.send(Job::DecodeImage {
                key,
                dest,
                base_dir: base_dir_owned.clone(),
                remote_images,
            });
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
                        .insert(key, error, len);
                    self.pending.remove(&key);
                    self.done = true;
                }
                Ok(Outcome::ImageReady { key, dest, image }) => {
                    let len = (image.width as usize)
                        .saturating_mul(image.height as usize)
                        .saturating_mul(4);
                    self.image_dims
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(dest, (image.width, image.height));
                    self.image_cache
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(key, image, len);
                    self.pending.remove(&key);
                    self.done = true;
                }
                Ok(Outcome::ImageFailed { key, error }) => {
                    let len = error.len();
                    self.image_failed
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(key, error, len);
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
    /// `ensure_requests` but not finished by the render worker (or not
    /// drained by `poll`) yet. Issue #151: the preview's render-wake
    /// task uses this to decide whether to keep polling; when it goes
    /// false the wake disarms itself.
    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Immutable renderer snapshot for this frame, keyed under the
    /// given theme (issue #131): [`Surfaces::view`] recomputes the
    /// same keys the engine's caches hold. Issue #170: `remote_images`
    /// rides the snapshot so [`Surfaces::image_view`] can gate remote
    /// destinations without an engine round-trip.
    pub fn snapshot(
        &self,
        theme: &DiagramTheme,
        base_dir: Option<&Path>,
        remote_images: bool,
    ) -> Surfaces {
        Surfaces {
            theme_hash: theme.hash_tag(),
            entries: self
                .cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .map(|(key, bytes)| (*key, bytes.clone()))
                .collect(),
            failed: self
                .failed
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .map(|(key, message)| (*key, message.clone()))
                .collect(),
            base_dir: base_dir.map(Path::to_path_buf),
            remote_images,
            images: self
                .image_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .map(|(key, image)| (*key, image.clone()))
                .collect(),
            image_failed: self
                .image_failed
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .map(|(key, message)| (*key, message.clone()))
                .collect(),
            image_dims: self
                .image_dims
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
                collect_inline_image_kinds(children, out);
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
    collect_inline_image_kinds(&cell.inlines, out);
    collect_surfaces(&cell.blocks, out);
}

fn collect_inline_image_kinds(inlines: &[Inline], out: &mut Vec<(SurfaceKind, String)>) {
    for inline in inlines {
        match inline {
            Inline::Image { dest, .. } => out.push((SurfaceKind::Image, dest.clone())),
            Inline::Emphasis(children)
            | Inline::Strong(children)
            | Inline::Strikethrough(children)
            | Inline::Link { children, .. } => collect_inline_image_kinds(children, out),
            _ => {}
        }
    }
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

/// Collect every inline image destination at any nesting, including
/// blockquotes, list items, and table cells (issue #169).
fn collect_images(blocks: &[Block], out: &mut Vec<String>) {
    for block in blocks {
        match block {
            Block::Paragraph { children, .. } | Block::Heading { children, .. } => {
                collect_inline_images(children, out);
            }
            Block::BlockQuote { children, .. } => collect_images(children, out),
            Block::List { items, .. } => {
                for item in items {
                    collect_images(&item.blocks, out);
                }
            }
            Block::Table { rows, .. } => {
                for row in rows {
                    for cell in &row.cells {
                        collect_inline_images(&cell.inlines, out);
                        collect_images(&cell.blocks, out);
                    }
                }
            }
            Block::Rule { .. }
            | Block::HtmlBlock { .. }
            | Block::CodeBlock { .. }
            | Block::MathBlock { .. } => {}
        }
    }
}

fn collect_inline_images(inlines: &[Inline], out: &mut Vec<String>) {
    for inline in inlines {
        match inline {
            Inline::Image { dest, .. } => out.push(dest.clone()),
            Inline::Emphasis(children)
            | Inline::Strong(children)
            | Inline::Strikethrough(children)
            | Inline::Link { children, .. } => collect_inline_images(children, out),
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
    /// or Failed — never Pending), with a generous deadline. Issue
    /// #65: the worker's first Mermaid font context runs a bounded
    /// system-font scan that measures ~6.5 s on Linux but ~35–40 s on
    /// the Windows CI runner (larger font roots, slower per-file
    /// metadata reads). Tests that start while the scan runs block on
    /// the shared `OnceLock`, so the deadline must cover the slowest
    /// platform with headroom — PR #75's first Windows CI run failed
    /// three tests at the previous uniform 30 s bound. The bound only
    /// caps the wait: tests unblock as soon as the scan finishes, so
    /// the larger Windows figure costs nothing on fast machines.
    #[cfg(windows)]
    const SETTLE_ITERATIONS: u32 = 18_000; // 180 s
    #[cfg(not(windows))]
    const SETTLE_ITERATIONS: u32 = 3_000; // 30 s

    fn settle(engine: &mut SurfaceEngine, blocks: &[Block]) -> Surfaces {
        settle_with(engine, blocks, &light_theme())
    }

    /// Issue #131: the light palette's theme — the default under
    /// which the pre-theming tests run.
    fn light_theme() -> DiagramTheme {
        DiagramTheme::from_palette(&crate::markdown_render::Palette::light())
    }

    /// Issue #165: the dark palette's theme, so the showcase guard
    /// covers both variants.
    fn dark_theme() -> DiagramTheme {
        DiagramTheme::from_palette(&crate::markdown_render::Palette::dark())
    }

    /// Count `$$` delimiters in `src`, ignoring fenced and inline
    /// code so documentation mentions of the syntax do not inflate the
    /// total. Issue #165: every remaining pair must parse into a
    /// [`SurfaceKind::MathDisplay`] surface.
    fn display_math_delimiter_pairs(src: &str) -> usize {
        let mut delimiters = 0usize;
        let mut in_fence = false;
        let mut fence_ticks = 0usize;
        for line in src.lines() {
            let trimmed = line.trim_start();
            let ticks = trimmed.chars().take_while(|c| *c == '`').count();
            if ticks >= 3 {
                if in_fence {
                    if ticks >= fence_ticks {
                        in_fence = false;
                        fence_ticks = 0;
                    }
                } else {
                    in_fence = true;
                    fence_ticks = ticks;
                }
                continue;
            }
            if in_fence {
                continue;
            }
            delimiters += dollar_delimiters_outside_inline_code(line);
        }
        delimiters
    }

    fn dollar_delimiters_outside_inline_code(line: &str) -> usize {
        let bytes = line.as_bytes();
        let mut i = 0usize;
        let mut count = 0usize;
        while i < bytes.len() {
            if bytes[i] == b'`' {
                let start = i;
                while i < bytes.len() && bytes[i] == b'`' {
                    i += 1;
                }
                let ticks = i - start;
                let mut closed = false;
                while i < bytes.len() {
                    if bytes[i] == b'`' {
                        let close_start = i;
                        while i < bytes.len() && bytes[i] == b'`' {
                            i += 1;
                        }
                        if i - close_start == ticks {
                            closed = true;
                            break;
                        }
                    } else {
                        i += 1;
                    }
                }
                if !closed {
                    // Unclosed inline code: treat the rest of the line as code.
                    break;
                }
                continue;
            }
            if bytes[i] == b'$' && i + 1 < bytes.len() && bytes[i + 1] == b'$' {
                count += 1;
                i += 2;
                continue;
            }
            i += 1;
        }
        count
    }

    fn settle_with(engine: &mut SurfaceEngine, blocks: &[Block], theme: &DiagramTheme) -> Surfaces {
        for _ in 0..SETTLE_ITERATIONS {
            engine.ensure_requests(blocks, theme, None, false);
            engine.poll();
            let snap = engine.snapshot(theme, None, false);
            let mut requests = Vec::new();
            collect_surfaces(blocks, &mut requests);
            let mut image_dests = Vec::new();
            collect_images(blocks, &mut image_dests);
            let settled = requests.iter().all(|(kind, src)| {
                if *kind == SurfaceKind::Image {
                    !matches!(snap.image_view(src), ImageView::Pending)
                } else {
                    snap.view(*kind, src) != RenderView::Pending
                }
            }) && image_dests
                .iter()
                .all(|dest| !matches!(snap.image_view(dest), ImageView::Pending));
            if settled {
                return snap;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("surfaces did not settle in time");
    }

    /// Unwrap a settled render, asserting it is a real PNG.
    fn image(view: RenderView) -> Arc<[u8]> {
        match view {
            RenderView::Image(bytes) => {
                assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']));
                bytes
            }
            RenderView::Failed(msg) => panic!("render failed: {msg}"),
            RenderView::Pending => panic!("render pending"),
        }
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
            cache_key(SurfaceKind::MathInline, &[0u8; 32], "x"),
            cache_key(SurfaceKind::MathInline, &[0u8; 32], "x")
        );
        assert_ne!(
            cache_key(SurfaceKind::MathInline, &[0u8; 32], "x"),
            cache_key(SurfaceKind::MathDisplay, &[0u8; 32], "x")
        );
        assert_ne!(
            cache_key(SurfaceKind::Mermaid, &[0u8; 32], "graph TD;A-->B;"),
            cache_key(SurfaceKind::MathDisplay, &[0u8; 32], "graph TD;A-->B;")
        );
    }

    #[test]
    fn cache_key_separates_themes() {
        // Issue #131: the theme hash is part of the key, so the same
        // source under two palettes never shares a cache entry.
        let light = light_theme().hash_tag();
        let dark = DiagramTheme::from_palette(&crate::markdown_render::Palette::dark()).hash_tag();
        assert_ne!(light, dark);
        assert_eq!(
            cache_key(SurfaceKind::Mermaid, &light, "x"),
            cache_key(SurfaceKind::Mermaid, &light, "x")
        );
        assert_ne!(
            cache_key(SurfaceKind::Mermaid, &light, "x"),
            cache_key(SurfaceKind::Mermaid, &dark, "x")
        );
        assert_ne!(
            cache_key(SurfaceKind::MathInline, &light, "x"),
            cache_key(SurfaceKind::MathInline, &dark, "x")
        );
    }

    // ----- block scanning -----

    #[test]
    fn collect_finds_nested_surfaces() {
        let blocks = parse("> $$x^2$$\n\n- item $y$\n\n```mermaid\ngraph TD;\nA-->B;\n```\n");
        let mut requests = Vec::new();
        collect_surfaces(&blocks, &mut requests);
        assert!(requests.contains(&(SurfaceKind::MathDisplay, "x^2".to_string())));
        assert!(requests.contains(&(SurfaceKind::MathInline, "y".to_string())));
        assert!(requests.contains(&(SurfaceKind::Mermaid, "graph TD;\nA-->B;".to_string())));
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
        engine.ensure_requests(&blocks, &light_theme(), None, false);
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
        engine.ensure_requests(&blocks, &light_theme(), None, false);
        engine.poll();
        assert!(!engine.take_done(), "failed source re-submitted");
    }

    #[test]
    fn mermaid_renders_korean_and_emoji() {
        // Issue #65: a diagram with Korean labels and an emoji must
        // render end-to-end through the augmented font context (the
        // system-font fallback faces carry the glyphs). The assertion
        // is a successful, non-trivial PNG — glyph presence on a
        // machine that actually has CJK/emoji fonts is the visual
        // check disclosed in the PR.
        let source = "graph TD;\nA[안녕 세상] --> B[두뇌 🧠];";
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
    fn mermaid_font_context_admits_bundled_faces() {
        // Issue #65: the shared context always admits at least the
        // three bundled Cousine faces — the system-augmented path adds
        // platform faces, and the bundled-only fallback path (used
        // when system discovery fails) yields exactly these three.
        let context = shared_mermaid_font_context().expect("font context builds");
        assert!(
            context.face_count() >= 3,
            "bundled faces missing: {}",
            context.face_count()
        );
    }

    // ----- issue #131: themed rendering -----

    #[test]
    fn mermaid_theme_document_parses_and_validates() {
        // The document the engine feeds merman must parse as a v2
        // ThemeDocument and pass the compiler's validation for both
        // appearances — otherwise every render would silently degrade
        // to the preset fallback.
        for (theme, appearance) in [
            (light_theme(), merman::theme::Appearance::Light),
            (
                DiagramTheme::from_palette(&crate::markdown_render::Palette::dark()),
                merman::theme::Appearance::Dark,
            ),
        ] {
            let document: merman::theme::ThemeDocument =
                serde_json::from_str(&mermaid_theme_document(&theme))
                    .expect("theme document parses");
            merman::theme::ThemeSelection::document(document, Some(appearance))
                .expect("theme document validates");
            let doc = mermaid_theme_document(&theme);
            // Design §5.1 mapping, pinned: transparent canvas, ink
            // labels, ink_dim edges, surface fills, border strokes.
            assert!(doc.contains("\"canvas\": \"#00000000\""));
            assert!(doc.contains(&format!("\"text.primary\": \"{}\"", hex6(theme.ink))));
            assert!(doc.contains(&format!(
                "\"stroke.connector\": \"{}\"",
                hex6(theme.ink_dim)
            )));
            assert!(doc.contains(&format!("\"surface.node\": \"{}\"", hex6(theme.surface))));
            assert!(doc.contains(&format!("\"stroke.border\": \"{}\"", hex6(theme.border))));
            let expected_appearance = if theme.dark { "dark" } else { "light" };
            assert!(doc.contains(&format!(
                "\"default_appearance\": \"{expected_appearance}\""
            )));
        }
    }

    #[test]
    fn themed_renders_differ_per_theme_and_round_trip_from_cache() {
        // Issue #131 acceptance: offline themed PNGs — the same
        // Mermaid fence and math span render differently under the
        // light and dark themes, and flipping back serves the cached
        // bytes without re-rendering.
        let light = light_theme();
        let dark = DiagramTheme::from_palette(&crate::markdown_render::Palette::dark());
        let mermaid_src = "graph TD;\nA[Start] --> B[Done];";
        let math_src = r"\frac{1}{2}";
        let blocks = parse(&format!(
            "```mermaid\n{mermaid_src}\n```\nInline ${math_src}$.\n"
        ));
        let mut engine = SurfaceEngine::new();

        let light_snap = settle_with(&mut engine, &blocks, &light);
        let light_mermaid = image(light_snap.view(SurfaceKind::Mermaid, mermaid_src));
        let light_math = image(light_snap.view(SurfaceKind::MathInline, math_src));
        engine.take_done();

        let dark_snap = settle_with(&mut engine, &blocks, &dark);
        let dark_mermaid = image(dark_snap.view(SurfaceKind::Mermaid, mermaid_src));
        let dark_math = image(dark_snap.view(SurfaceKind::MathInline, math_src));
        assert_ne!(light_mermaid, dark_mermaid, "Mermaid must render per theme");
        assert_ne!(light_math, dark_math, "math must render per theme");

        // Round trip: the light render is served from cache — no new
        // work, identical bytes.
        engine.take_done();
        engine.ensure_requests(&blocks, &light, None, false);
        engine.poll();
        assert!(
            !engine.take_done(),
            "light renders must be served from cache after the round trip"
        );
        let snap = engine.snapshot(&light, None, false);
        assert_eq!(
            snap.view(SurfaceKind::Mermaid, mermaid_src),
            RenderView::Image(light_mermaid)
        );
        assert_eq!(
            snap.view(SurfaceKind::MathInline, math_src),
            RenderView::Image(light_math)
        );
    }

    // ----- docs/showcase.md guard -----

    /// Every PlantUML fence in a parsed document, at any nesting
    /// (Mirrors [`collect_surfaces`], which covers Mermaid and math).
    fn collect_plantuml_fences(blocks: &[Block], out: &mut Vec<String>) {
        for block in blocks {
            match block {
                Block::CodeBlock { info, text, .. }
                    if crate::plantuml::is_plantuml(info.as_deref()) =>
                {
                    out.push(text.clone());
                }
                Block::BlockQuote { children, .. } => collect_plantuml_fences(children, out),
                Block::List { items, .. } => {
                    for item in items {
                        collect_plantuml_fences(&item.blocks, out);
                    }
                }
                Block::Table { rows, .. } => {
                    for row in rows {
                        for cell in &row.cells {
                            collect_plantuml_fences(&cell.blocks, out);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// `docs/showcase.md` is the shipped feature demo: every Mermaid,
    /// PlantUML, and math surface in it must render offline with the
    /// real engines, so the document never shows a broken block.
    /// PlantUML families `plantuml-core` does not implement are the
    /// documented JVM-fallback case and are reported, not failed.
    #[test]
    fn showcase_document_renders_every_surface_offline() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/docs/showcase.md");
        let src = std::fs::read_to_string(path).expect("docs/showcase.md must exist");
        let blocks = parse(&src);

        let mut surfaces = Vec::new();
        collect_surfaces(&blocks, &mut surfaces);
        let mut plantuml = Vec::new();
        collect_plantuml_fences(&blocks, &mut plantuml);
        assert!(
            surfaces.len() >= 10,
            "expected the showcase's mermaid/math surfaces, found {}",
            surfaces.len()
        );
        assert!(
            plantuml.len() >= 8,
            "expected the showcase's plantuml fences, found {}",
            plantuml.len()
        );

        let math_display = surfaces
            .iter()
            .filter(|(kind, _)| *kind == SurfaceKind::MathDisplay)
            .count();
        let delimiters = display_math_delimiter_pairs(&src);
        assert_eq!(
            delimiters % 2,
            0,
            "docs/showcase.md has an unpaired $$ delimiter ({delimiters} found)"
        );
        assert_eq!(
            math_display * 2,
            delimiters,
            "every $$ pair in docs/showcase.md must parse into MathDisplay \
             (found {math_display} MathDisplay surfaces, {delimiters} $$ delimiters)"
        );

        let snippet = |s: &str| -> String {
            let flat = s.replace('\n', "\\n");
            if flat.chars().count() > 90 {
                format!("{}…", flat.chars().take(90).collect::<String>())
            } else {
                flat
            }
        };
        for (label, theme) in [("light", light_theme()), ("dark", dark_theme())] {
            let mut engine = SurfaceEngine::new();
            let snap = settle_with(&mut engine, &blocks, &theme);
            engine.take_done();

            let mut failed: Vec<(String, String)> = Vec::new();
            for (kind, source) in &surfaces {
                if *kind == SurfaceKind::Image {
                    // Image surfaces are asserted after the theme loop,
                    // with the document folder as base_dir — settle_with
                    // resolves relative paths against the crate root.
                    continue;
                }
                match snap.view(*kind, source) {
                    RenderView::Image(bytes) if !bytes.is_empty() => {}
                    RenderView::Image(_) => failed.push((
                        format!("{label} {kind:?} {}", snippet(source)),
                        "empty PNG".to_string(),
                    )),
                    RenderView::Failed(msg) => {
                        failed.push((format!("{label} {kind:?} {}", snippet(source)), msg))
                    }
                    RenderView::Pending => failed.push((
                        format!("{label} {kind:?} {}", snippet(source)),
                        "still pending".into(),
                    )),
                }
            }

            let mut degraded = Vec::new();
            for source in &plantuml {
                match crate::plantuml::render_native_themed(source, &theme) {
                    Ok(bytes) if !bytes.is_empty() => {}
                    Ok(_) => failed.push((format!("{label} PlantUML"), "empty PNG".into())),
                    Err(reason) => {
                        if reason.contains("does not implement") {
                            degraded.push(reason);
                        } else {
                            failed.push((format!("{label} PlantUML"), reason));
                        }
                    }
                }
            }

            println!(
                "showcase ({label}): {} mermaid/math surfaces + {} plantuml fences, {} native-miss (JVM path)",
                surfaces.len(),
                plantuml.len(),
                degraded.len()
            );
            for reason in &degraded {
                println!("  JVM-fallback family: {reason}");
            }
            assert!(
                failed.is_empty(),
                "showcase surfaces failed to render under {label}: {failed:#?}"
            );
        }

        // Issue #171 (M3, REQ-011): the showcase's image references
        // resolve against the document folder — the committed
        // placeholder renders, and the intentionally dangling reference
        // (docs/showcase.md §4.7) degrades to the "file not found"
        // chip instead of breaking the document.
        let docs_dir = std::path::Path::new(path)
            .parent()
            .expect("docs/showcase.md lives in docs/");
        let mut image_engine = SurfaceEngine::new();
        let img_snap = settle_images(&mut image_engine, &blocks, Some(docs_dir), false);
        let mut dests = Vec::new();
        collect_images(&blocks, &mut dests);
        assert_eq!(
            dests.len(),
            2,
            "the showcase carries one resolving and one dangling image reference"
        );
        let mut rendered = 0;
        let mut dangling = 0;
        for dest in &dests {
            match img_snap.image_view(dest) {
                ImageView::Ready(img) => {
                    assert!(
                        img.width > 0 && img.height > 0,
                        "{dest} decoded to an empty surface"
                    );
                    rendered += 1;
                }
                ImageView::Failed(msg) => {
                    assert_eq!(
                        msg, "file not found",
                        "only the intentional dangling reference may degrade ({dest}): {msg:?}"
                    );
                    dangling += 1;
                }
                ImageView::Pending => panic!("image {dest} should settle offline"),
            }
        }
        assert_eq!(
            (rendered, dangling),
            (1, 1),
            "the committed showcase image renders and exactly one dangling reference degrades"
        );
    }

    // ----- issue #169: inline images -----

    fn write_temp_png(dir: &std::path::Path, name: &str, w: u32, h: u32, alpha: u8) {
        let mut img = image::RgbaImage::new(w, h);
        for pixel in img.pixels_mut() {
            *pixel = image::Rgba([200, 40, 40, alpha]);
        }
        img.save(dir.join(name)).expect("write png");
    }

    fn settle_images(
        engine: &mut SurfaceEngine,
        blocks: &[Block],
        base_dir: Option<&std::path::Path>,
        remote_images: bool,
    ) -> Surfaces {
        let theme = light_theme();
        for _ in 0..SETTLE_ITERATIONS {
            engine.ensure_requests(blocks, &theme, base_dir, remote_images);
            engine.poll();
            let snap = engine.snapshot(&theme, base_dir, remote_images);
            let mut dests = Vec::new();
            collect_images(blocks, &mut dests);
            if dests
                .iter()
                .all(|dest| !matches!(snap.image_view(dest), ImageView::Pending))
            {
                return snap;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("image surfaces did not settle in time");
    }

    #[test]
    fn local_png_decodes_on_the_worker() {
        let dir = std::env::temp_dir().join(format!(
            "slate-md-surf-img-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        write_temp_png(&dir, "pic.png", 8, 4, 255);
        let blocks = parse("![dot](pic.png)\n");
        let mut engine = SurfaceEngine::new();
        let snap = settle_images(&mut engine, &blocks, Some(&dir), false);
        match snap.image_view("pic.png") {
            ImageView::Ready(image) => {
                assert_eq!((image.width, image.height), (8, 4));
                assert!(
                    image
                        .render_image
                        .as_bytes(0)
                        .is_some_and(|b| !b.is_empty())
                );
            }
            ImageView::Failed(msg) => panic!("image failed: {msg}"),
            ImageView::Pending => panic!("image pending"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn data_uri_png_renders_through_the_engine() {
        let mut img = image::RgbaImage::new(2, 2);
        for pixel in img.pixels_mut() {
            *pixel = image::Rgba([0, 255, 0, 128]);
        }
        let mut bytes = Vec::new();
        img.write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .unwrap();
        let b64 = {
            const TABLE: &[u8] =
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let mut out = String::new();
            for chunk in bytes.chunks(3) {
                let a = chunk[0];
                let b = if chunk.len() > 1 { chunk[1] } else { 0 };
                let c = if chunk.len() > 2 { chunk[2] } else { 0 };
                out.push(TABLE[(a >> 2) as usize] as char);
                out.push(TABLE[(((a & 0x03) << 4) | (b >> 4)) as usize] as char);
                if chunk.len() > 1 {
                    out.push(TABLE[(((b & 0x0f) << 2) | (c >> 6)) as usize] as char);
                } else {
                    out.push('=');
                }
                if chunk.len() > 2 {
                    out.push(TABLE[(c & 0x3f) as usize] as char);
                } else {
                    out.push('=');
                }
            }
            out
        };
        let dest = format!("data:image/png;base64,{b64}");
        let blocks = parse(&format!("![embed]({dest})\n"));
        let mut engine = SurfaceEngine::new();
        let snap = settle_images(&mut engine, &blocks, None, false);
        match snap.image_view(&dest) {
            ImageView::Ready(image) => {
                assert_eq!((image.width, image.height), (2, 2));
                // BGRA: the alpha byte sits at offset 3.
                assert_eq!(image.render_image.as_bytes(0).unwrap()[3], 128);
            }
            ImageView::Failed(msg) => panic!("data uri failed: {msg}"),
            ImageView::Pending => panic!("data uri pending"),
        }
    }

    #[test]
    fn missing_image_degrades_with_file_not_found() {
        let blocks = parse("![gone](missing-image-169.png)\n");
        let mut engine = SurfaceEngine::new();
        let snap = settle_images(&mut engine, &blocks, None, false);
        match snap.image_view("missing-image-169.png") {
            ImageView::Failed(msg) => assert_eq!(msg, "file not found"),
            other => panic!(
                "expected failure, got {:?}",
                matches!(other, ImageView::Pending)
            ),
        }
    }

    /// Issue #170 (REQ-004): the setting defaults off — a remote
    /// destination degrades to chip + reason. The snapshot gate
    /// answers before any worker submission (no failure entry is
    /// recorded), so flipping the setting on retries without a cache
    /// clear; M1's worker-recorded degradation becomes immediate and
    /// retry-safe.
    #[test]
    fn remote_image_degrades_with_remote_disabled() {
        let dest = "https://example.invalid/pic.png";
        let blocks = parse(&format!("![remote]({dest})\n"));
        let mut engine = SurfaceEngine::new();
        let snap = settle_images(&mut engine, &blocks, None, false);
        match snap.image_view(dest) {
            ImageView::Failed(msg) => assert_eq!(msg, "remote images disabled"),
            ImageView::Ready(_) => panic!("remote image must not render while off"),
            ImageView::Pending => panic!("remote image should settle as failed"),
        }
    }

    /// Issue #187 acceptance: a document whose decoded RGBA total
    /// exceeds the old 64 MiB compressed-budget cache renders
    /// steadily — every image settles, nothing cycles back to
    /// `Pending` on a later frame, and the same `Arc` pixel/render
    /// handles come back (no re-decode, no per-frame texture churn).
    #[test]
    fn multi_image_document_over_64mib_settles_and_stays_settled() {
        let dir = temp_fixture_dir("thrash");
        for name in ["a.png", "b.png", "c.png"] {
            write_temp_png(&dir, name, 3000, 3000, 255);
        }
        let blocks = parse("![a](a.png)\n![b](b.png)\n![c](c.png)\n");
        let mut engine = SurfaceEngine::new();
        let snap = settle_images(&mut engine, &blocks, Some(&dir), false);
        let theme = light_theme();
        let mut dests = Vec::new();
        collect_images(&blocks, &mut dests);
        assert_eq!(dests.len(), 3);
        let first: Vec<DecodedSurfaceImage> = dests
            .iter()
            .map(|dest| match snap.image_view(dest) {
                ImageView::Ready(img) => img,
                _ => panic!("image {dest} should settle in one document pass"),
            })
            .collect();
        assert!(
            !engine.has_pending(),
            "a settled document must leave nothing in flight"
        );
        // 3 × 3000×3000 RGBA = 108 MiB — over the old 64 MiB budget;
        // with issue #187's pinning and separate budget nothing
        // cycles out and back.
        engine.ensure_requests(&blocks, &theme, Some(&dir), false);
        engine.poll();
        let snap2 = engine.snapshot(&theme, Some(&dir), false);
        for (dest, first_img) in dests.iter().zip(&first) {
            match snap2.image_view(dest) {
                ImageView::Ready(img) => {
                    assert!(
                        Arc::ptr_eq(&img.render_image, &first_img.render_image),
                        "{dest} rebuilt its RenderImage across frames"
                    );
                }
                _ => panic!("image {dest} regressed after settling"),
            }
        }
        assert!(!engine.has_pending());
    }

    /// Issue #187: the dimensions map backs the layout-stable pending
    /// box — populated on every successful decode and retired per
    /// document on every `ensure_requests`, so it cannot grow
    /// unbounded across document switches.
    #[test]
    fn image_dimensions_track_the_open_document() {
        let dir = temp_fixture_dir("dims");
        write_temp_png(&dir, "small.png", 8, 6, 255);
        let blocks = parse("![s](small.png)\n");
        let mut engine = SurfaceEngine::new();
        let _snap = settle_images(&mut engine, &blocks, Some(&dir), false);
        let snap = engine.snapshot(&light_theme(), Some(&dir), false);
        assert_eq!(snap.image_dimensions("small.png"), Some((8, 6)));
        // A different document leaves: its dimensions retire.
        let other = temp_fixture_dir("dims-other");
        write_temp_png(&other, "other.png", 4, 4, 255);
        let blocks2 = parse("![o](other.png)\n");
        engine.ensure_requests(&blocks2, &light_theme(), Some(&other), false);
        let snap2 = engine.snapshot(&light_theme(), Some(&other), false);
        assert_eq!(snap2.image_dimensions("small.png"), None);
        assert_eq!(snap2.image_dimensions("other.png"), None, "not decoded yet");
    }

    // ----- issue #170: M2 formats through the engine (REQ-009) -----

    /// A unique-per-test fixture directory (the
    /// `local_png_decodes_on_the_worker` pattern).
    fn temp_fixture_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "slate-md-surf-{}-{}-{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Issue #170 (REQ-009): one headless render per format — SVG
    /// rasterizes through usvg on the worker at its natural size
    /// (ADR-02), with the bundled font database available for text.
    #[test]
    fn svg_renders_through_the_engine() {
        let dir = temp_fixture_dir("svg");
        std::fs::write(
            dir.join("pic.svg"),
            b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"6\" height=\"4\"><rect width=\"6\" height=\"4\" fill=\"#ff0000\"/></svg>",
        )
        .unwrap();
        let blocks = parse("![dot](pic.svg)\n");
        let mut engine = SurfaceEngine::new();
        let snap = settle_images(&mut engine, &blocks, Some(&dir), false);
        match snap.image_view("pic.svg") {
            ImageView::Ready(image) => {
                assert_eq!((image.width, image.height), (6, 4));
                let pixel = image.render_image.as_bytes(0).unwrap();
                assert_eq!(&pixel[..3], &[0, 0, 255], "fill color (BGRA)");
            }
            ImageView::Failed(msg) => panic!("image failed: {msg}"),
            ImageView::Pending => panic!("image pending"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Issue #170 (REQ-009): WebP decodes through the `image` crate's
    /// pure-Rust codec on the worker.
    #[test]
    fn webp_renders_through_the_engine() {
        let dir = temp_fixture_dir("webp");
        let mut img = image::RgbaImage::new(3, 2);
        for pixel in img.pixels_mut() {
            *pixel = image::Rgba([10, 200, 90, 255]);
        }
        let mut bytes = Vec::new();
        image::codecs::webp::WebPEncoder::new_lossless(&mut bytes)
            .encode(img.as_raw(), 3, 2, image::ExtendedColorType::Rgba8)
            .unwrap();
        std::fs::write(dir.join("pic.webp"), &bytes).unwrap();
        let blocks = parse("![dot](pic.webp)\n");
        let mut engine = SurfaceEngine::new();
        let snap = settle_images(&mut engine, &blocks, Some(&dir), false);
        match snap.image_view("pic.webp") {
            ImageView::Ready(image) => {
                assert_eq!((image.width, image.height), (3, 2));
                assert_eq!(
                    &image.render_image.as_bytes(0).unwrap()[..4],
                    &[90, 200, 10, 255],
                    "BGRA pixel"
                );
            }
            ImageView::Failed(msg) => panic!("image failed: {msg}"),
            ImageView::Pending => panic!("image pending"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Issue #170 (REQ-009): an animated GIF shows its **first
    /// frame** (ADR-03) — the engine test asserts frame 0's
    /// dimensions and color, never frame 1's.
    #[test]
    fn gif_first_frame_renders_through_the_engine() {
        let dir = temp_fixture_dir("gif");
        use image::codecs::gif::{GifEncoder, Repeat};
        let mut bytes = Vec::new();
        {
            let mut encoder = GifEncoder::new(&mut bytes);
            encoder.set_repeat(Repeat::Finite(1)).unwrap();
            // Frame 0: 6×4 red. Frame 1: 6×4 blue — a playback or
            // ordering leak would surface as the blue pixel.
            let mut frame0 = vec![0u8; 6 * 4 * 4];
            for px in frame0.chunks_exact_mut(4) {
                px.copy_from_slice(&[255, 0, 0, 255]);
            }
            let mut frame1 = vec![0u8; 6 * 4 * 4];
            for px in frame1.chunks_exact_mut(4) {
                px.copy_from_slice(&[0, 0, 255, 255]);
            }
            encoder
                .encode(&frame0, 6, 4, image::ExtendedColorType::Rgba8)
                .unwrap();
            encoder
                .encode(&frame1, 6, 4, image::ExtendedColorType::Rgba8)
                .unwrap();
        }
        std::fs::write(dir.join("pic.gif"), &bytes).unwrap();
        let blocks = parse("![dot](pic.gif)\n");
        let mut engine = SurfaceEngine::new();
        let snap = settle_images(&mut engine, &blocks, Some(&dir), false);
        match snap.image_view("pic.gif") {
            ImageView::Ready(image) => {
                assert_eq!((image.width, image.height), (6, 4), "frame-0 dims");
                let pixel = image.render_image.as_bytes(0).unwrap();
                assert_eq!(&pixel[..3], &[0, 0, 255], "frame-0 color (BGRA)");
            }
            ImageView::Failed(msg) => panic!("image failed: {msg}"),
            ImageView::Pending => panic!("image pending"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
