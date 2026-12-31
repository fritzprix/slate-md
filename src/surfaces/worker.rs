//! Background worker: the job/outcome channel, engine construction
//! (Mermaid renderer + LaTeX math fonts), theme-document compilation,
//! and the render loop.

use super::{DecodedSurfaceImage, SurfaceKind, bgra_render_image};
use crate::diagram_theme::{DiagramTheme, hex6};
use crate::image_surface;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};

// ----- the worker -----

/// One job sent to the worker thread. Issue #131: the job carries the
/// theme the render must use — the variant can flip between jobs.
pub(super) enum Job {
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
pub(super) enum Outcome {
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

pub(super) fn shared_mermaid_font_context() -> Result<merman_export::NativeFontContext, String> {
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
pub(super) fn mermaid_theme_document(theme: &DiagramTheme) -> String {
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

pub(super) fn worker_loop(jobs: Receiver<Job>, results: Sender<Outcome>) {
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
