//! Issue #135: document flow layout and page breaking (design
//! `render-theming-pdf` §5.5).
//!
//! The paginator turns parsed markdown blocks into positioned
//! [`Op`]s in **top-down page coordinates** (y grows downward from the
//! page top; the emit phase in `super` flips to PDF space). Every
//! geometry constant mirrors the live preview so the export reproduces
//! the document's typography: the heading ladder is the preview's
//! px ladder scaled by `BODY_PT / 16`, the quote bar is 3pt, and the
//! code-block and table hairlines are 1pt (design lines 233–235).
//!
//! Pure logic — no GPUI. Diagram resolution is injected as a
//! callback and memoized per `(kind, source)`, so a document that
//! repeats the same fence renders one PNG. Issue #169: inline images
//! decode through [`crate::image_surface`] using `base_dir` (file I/O
//! stays on the export worker, never the UI thread).

mod inline;
mod paginator;
#[cfg(test)]
mod tests;

// Keep the `layout::…` paths the parent module and its tests use.
pub(crate) use paginator::layout;

use std::collections::HashMap;
use std::sync::Arc;

use super::fonts::StyleKey;
use super::png::{self, DecodedPng};
use super::{DiagramKind, DiagramOutcome};

// ----- geometry (design §5.5; preview ladder × 10.5/16) -----

/// Body text size in points (the preview's 16px base scaled to print).
const BODY_PT: f32 = 10.5;
/// Monospace size for code blocks and inline code.
const MONO_PT: f32 = 9.0;
/// Heading sizes: the preview's 30/22/18/16/14/13px ladder scaled.
const HEAD_SIZES: [f32; 6] = [19.5, 14.5, 12.0, 10.5, 9.0, 8.5];
/// Heading top margins: 0/34/26/20/18/16px scaled.
const HEAD_MT: [f32; 6] = [0.0, 22.3, 17.1, 13.1, 11.8, 10.5];
/// Heading bottom margins: 18/12/8/8/6/6px scaled.
const HEAD_MB: [f32; 6] = [11.8, 7.9, 5.2, 5.2, 3.9, 3.9];
/// Paragraph bottom margin: the preview's 20px scaled.
const PARA_MB: f32 = 13.1;
/// Tight (list-context) paragraph margin: 6px scaled.
const TIGHT_MB: f32 = 3.9;
/// Code block inner padding.
const CODE_PAD: f32 = 6.0;
/// The blockquote bar width (design: 3pt).
const QUOTE_BAR_PT: f32 = 3.0;
/// Quote text indent from the bar.
const QUOTE_INDENT: f32 = 14.0;
/// Code-block / failed-diagram border width (design: 1pt).
const PRE_BORDER_PT: f32 = 1.0;
/// Table grid line width (design: 1pt).
const TABLE_GRID_PT: f32 = 1.0;
/// Marker-to-text hang inside a list item.
const LIST_HANG: f32 = 16.0;
/// PNG pixels to points at 96dpi.
const IMG_PX_TO_PT: f32 = 0.75;
/// Header / footer text size.
const HF_PT: f32 = 8.5;
/// Body line height factor.
const LINE_H: f32 = 1.5;
/// Heading line height factor (the preview's 1.3).
const HEAD_LINE_H: f32 = 1.3;
/// Baseline offset below a line's top, in em.
const BASELINE: f32 = 1.18;
/// Inline-math image max height, in em.
const INLINE_MATH_EM: f32 = 1.6;
/// Space below an inline image's baseline.
const IMG_DESCENT: f32 = 0.2;
/// Table cell padding.
const CELL_PAD: f32 = 4.0;
/// Table row top/bottom padding.
const ROW_PAD: f32 = 5.0;
/// Gap after a rule.
const RULE_GAP: f32 = 12.0;
/// Gap after a diagram image.
const IMG_GAP: f32 = 10.0;

// ----- ops -----

/// One positioned drawing instruction in top-down page coordinates.
/// Rect `y` is the rect top; [`Op::Text`] `y` is the **baseline**.
/// The emit phase maps to PDF space (`y_pdf = page_h − y`).
#[derive(Debug, Clone)]
pub(crate) enum Op {
    FillRect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: u32,
    },
    StrokeRect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: u32,
        line_pt: f32,
    },
    Line {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        color: u32,
        line_pt: f32,
    },
    Text {
        x: f32,
        baseline: f32,
        size: f32,
        color: u32,
        key: StyleKey,
        text: String,
        width: f32,
        underline: bool,
        strike: bool,
        /// Inline-code chip: the emitter paints a `code_bg` pill
        /// behind the run.
        chip: bool,
    },
    Image {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        png: Arc<DecodedPng>,
    },
}

// ----- diagram cache -----

/// A resolved diagram: the decoded PNG, or the engine's failure reason.
pub(crate) enum CachedDiagram {
    Png(Arc<DecodedPng>),
    Failed(String),
}

impl CachedDiagram {
    fn clone_of(cached: &CachedDiagram) -> CachedDiagram {
        match cached {
            CachedDiagram::Png(arc) => CachedDiagram::Png(arc.clone()),
            CachedDiagram::Failed(reason) => CachedDiagram::Failed(reason.clone()),
        }
    }
}

/// Memoizes diagram resolution per `(kind, source)`.
pub(crate) struct DiagramCache {
    memo: HashMap<(DiagramKind, String), CachedDiagram>,
}

impl DiagramCache {
    fn new() -> Self {
        Self {
            memo: HashMap::new(),
        }
    }

    fn get(
        &mut self,
        kind: DiagramKind,
        source: &str,
        resolve: &mut dyn FnMut(DiagramKind, &str) -> DiagramOutcome,
    ) -> CachedDiagram {
        let key = (kind, source.to_string());
        if let Some(hit) = self.memo.get(&key) {
            return CachedDiagram::clone_of(hit);
        }
        let cached = match resolve(kind, source) {
            DiagramOutcome::Png(bytes) => match png::decode(&bytes) {
                Ok(decoded) => CachedDiagram::Png(Arc::new(decoded)),
                Err(reason) => CachedDiagram::Failed(format!("PNG decode failed: {reason}")),
            },
            DiagramOutcome::Failed(reason) => CachedDiagram::Failed(reason),
        };
        self.memo.insert(key, CachedDiagram::clone_of(&cached));
        cached
    }
}

// ----- inline runs -----

/// A styled text fragment (or an inline image placeholder) before
/// wrapping.
struct Seg {
    text: String,
    key: StyleKey,
    size: f32,
    color: u32,
    underline: bool,
    strike: bool,
    chip: bool,
    /// Set for resolved inline math; the text is empty.
    image: Option<Arc<DecodedPng>>,
    /// Issue #169: a document image (not inline math) — scaled to the
    /// column, never upscaled, never capped to math line height.
    document_image: bool,
}

/// A placed item on a wrapped line.
enum PlacedItem {
    Text {
        x: f32,
        text: String,
        key: StyleKey,
        size: f32,
        color: u32,
        width: f32,
        underline: bool,
        strike: bool,
        chip: bool,
    },
    Image {
        x: f32,
        w: f32,
        h: f32,
        png: Arc<DecodedPng>,
    },
    /// A forced line break (hard break in the source).
    Break,
}

/// One wrapped visual line.
struct PlacedLine {
    items: Vec<PlacedItem>,
}

impl PlacedLine {
    /// The line's height: 1.5 × the largest run size (body floor).
    fn height(&self) -> f32 {
        let mut max = BODY_PT;
        for item in &self.items {
            if let PlacedItem::Text { size, .. } = item {
                max = max.max(*size);
            }
        }
        max * LINE_H
    }

    /// The rightmost edge reached by any item, in absolute x.
    fn right(&self, x0: f32) -> f32 {
        self.items
            .iter()
            .map(|item| match item {
                PlacedItem::Text { x, width, .. } => *x + width,
                PlacedItem::Image { x, w, .. } => *x + w,
                PlacedItem::Break => x0,
            })
            .fold(x0, f32::max)
    }
}

#[derive(Clone, Copy)]
struct SegStyle {
    bold: bool,
    italic: bool,
    strike: bool,
}

/// One buffered character of an in-progress Latin word (issue #141).
/// The style snapshot travels with the character so a word spanning
/// styled segments (e.g. `**bold**tail`) still merges correctly.
struct PendingChar {
    ch: char,
    key: StyleKey,
    size: f32,
    color: u32,
    underline: bool,
    strike: bool,
    chip: bool,
}

/// One open background region (code block, quote bar, failed-diagram
/// box) whose fill must survive page breaks as per-page segments.
struct Anchor {
    page: usize,
    index: usize,
    y_start: f32,
    x: f32,
    w: f32,
    kind: AnchorKind,
}

#[derive(Clone, Copy, PartialEq)]
enum AnchorKind {
    /// `pre_bg` fill + 1pt `pre_border` stroke.
    CodeBox,
    /// A 3pt `quote_bar` fill.
    QuoteBar,
}

/// The flow context: the current horizontal band, base text color, and
/// spacing regime.
#[derive(Clone, Copy)]
struct Ctx {
    left: f32,
    right: f32,
    tight: bool,
    ink: u32,
}

impl Ctx {
    fn para_mb(self) -> f32 {
        if self.tight { TIGHT_MB } else { PARA_MB }
    }
}
