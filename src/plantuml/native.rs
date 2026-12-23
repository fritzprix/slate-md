//! Native PlantUML rendering path (issue #47).
//!
//! `plantuml-core` (pure Rust, default `graphviz` feature — a pure-Rust
//! Graphviz port) turns diagram source into SVG in-process, and
//! `resvg`/`usvg` rasterize that SVG to PNG through the same bundled
//! Cousine faces the Mermaid pipeline uses (issue #5). The common
//! diagram families therefore render with no JVM, no `plantuml.jar`,
//! and no network.
//!
//! The JVM daemon (`daemon.rs`) is the fallback, not the default:
//! diagram types `plantuml-core` does not implement yet
//! (`plantuml_core::Error::Unsupported`) go to
//! `java -jar <app-data>/plantuml.jar -pipe -tpng` when both `java`
//! and the jar are present, and keep their source with a one-line hint
//! otherwise. Deterministic failures (syntax errors, a missing
//! `@start` block) surface immediately instead of paying JVM startup —
//! which also enforces the offline-first rule: remote `!include` URLs
//! are a parse error here, never a network fetch.
//!
//! Rasterization fonts: usvg's default `Options` carry an empty
//! `fontdb` and a "Times New Roman" default family, so text would
//! silently drop out of the PNG. [`bundled_font_db`] injects a `fontdb`
//! preloaded with `merman_export::bundled_font_data()` (Cousine
//! Regular/Bold/Italic) and maps every generic family (`serif`,
//! `sans-serif`, `cursive`, `fantasy`, `monospace`) onto "Cousine",
//! which makes usvg's default font selector — the SVG family list plus
//! a `Serif` fallback query — resolve to the bundled face for any SVG
//! PlantUML emits (verified: PlantUML SVGs use `sans-serif`).

use std::sync::Arc;

/// Why the native path could not produce PNG bytes (issue #47).
///
/// The classification drives [`route`]: deterministic failures surface
/// to the degraded view as-is, while the two "the jar might still know
/// this" cases may fall back to the JVM daemon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NativeError {
    /// `plantuml-core` could not parse the source.
    Syntax(String),
    /// The source contains no `@start...` block at all.
    NoDiagram,
    /// A diagram type `plantuml-core` does not implement yet; the JVM
    /// jar may still render it.
    Unsupported(String),
    /// `plantuml-core` returned an SVG with no drawable elements.
    Empty,
    /// SVG → PNG rasterization failed (bad SVG or allocation).
    Raster(String),
}

impl NativeError {
    /// One-line reason quoted by the degraded-view hint.
    pub(crate) fn reason(&self) -> String {
        match self {
            Self::Syntax(msg) => msg.clone(),
            Self::NoDiagram => "no @start block found".to_string(),
            Self::Unsupported(kind) => {
                format!("native renderer does not implement '{kind}' diagrams")
            }
            Self::Empty => "native renderer produced an empty diagram".to_string(),
            Self::Raster(msg) => format!("rasterization failed: {msg}"),
        }
    }
}

/// What the worker does with a native failure (issue #47).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Route {
    /// Surface the failure as-is (deterministic, or no fallback left).
    Surface,
    /// Hand the diagram to the JVM daemon instead.
    FallbackJvm,
}

/// Pure routing decision (issue #47): `Unsupported` and `Empty` are
/// the only cases the JVM might still handle, and only when a JVM is
/// actually installed; every other native failure is deterministic and
/// surfaces without spawning a process.
pub(crate) fn route(err: &NativeError, jvm_ready: bool) -> Route {
    let jvm_candidate = matches!(err, NativeError::Unsupported(_) | NativeError::Empty);
    if jvm_candidate && jvm_ready {
        Route::FallbackJvm
    } else {
        Route::Surface
    }
}

/// Render one diagram source to PNG bytes (issue #47).
pub(crate) fn render_png(source: &str) -> Result<Vec<u8>, NativeError> {
    let svg = plantuml_core::render(source).map_err(classify_core)?;
    if is_empty_render(&svg) {
        return Err(NativeError::Empty);
    }
    svg_to_png(&svg).map_err(NativeError::Raster)
}

fn classify_core(err: plantuml_core::Error) -> NativeError {
    match err {
        plantuml_core::Error::Syntax(msg) => NativeError::Syntax(msg),
        plantuml_core::Error::NoDiagram => NativeError::NoDiagram,
        plantuml_core::Error::Unsupported(kind) => NativeError::Unsupported(kind),
    }
}

/// Tag heuristic for "plantuml-core returned nothing drawable": a real
/// diagram SVG always contains at least one of these element tags
/// (defensive guard — the supported failure modes surface as
/// `Syntax`/`Unsupported` before this point). Cheap substring scan;
/// no XML parse needed.
pub(crate) fn is_empty_render(svg: &str) -> bool {
    const DRAWABLE_TAGS: [&str; 9] = [
        "<path",
        "<rect",
        "<circle",
        "<ellipse",
        "<line",
        "<polyline",
        "<polygon",
        "<text",
        "<use",
    ];
    !DRAWABLE_TAGS.iter().any(|tag| svg.contains(tag))
}

/// SVG → PNG through usvg + tiny-skia, with the bundled Cousine faces
/// injected (see module docs).
fn svg_to_png(svg: &str) -> Result<Vec<u8>, String> {
    let mut opts = resvg::usvg::Options::default();
    opts.fontdb = Arc::new(bundled_font_db());
    let tree = resvg::usvg::Tree::from_str(svg, &opts).map_err(|e| format!("usvg parse: {e}"))?;
    let size = tree.size();
    let width = size.width().ceil().max(1.0) as u32;
    let height = size.height().ceil().max(1.0) as u32;
    let mut pixmap =
        resvg::tiny_skia::Pixmap::new(width, height).ok_or("pixmap allocation failed")?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::default(),
        &mut pixmap.as_mut(),
    );
    pixmap.encode_png().map_err(|e| format!("png encode: {e}"))
}

/// A `fontdb` preloaded with the bundled Cousine faces, with every
/// generic family mapped onto "Cousine" so usvg's default selector
/// (SVG family list + `Serif` fallback) always resolves offline.
fn bundled_font_db() -> fontdb::Database {
    let mut db = fontdb::Database::new();
    for face in merman_export::bundled_font_data() {
        db.load_font_data(face);
    }
    db.set_serif_family("Cousine");
    db.set_sans_serif_family("Cousine");
    db.set_cursive_family("Cousine");
    db.set_fantasy_family("Cousine");
    db.set_monospace_family("Cousine");
    db
}