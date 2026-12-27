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

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::fonts::{StyleKey, font_book};
use super::png::{self, DecodedPng};
use super::{DiagramKind, DiagramOutcome, PdfPalette};
use crate::markdown::{Align, Block, Inline, ListItem, TableRow};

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

fn plain_style() -> SegStyle {
    SegStyle {
        bold: false,
        italic: false,
        strike: false,
    }
}

/// Flattens inline AST runs into styled [`Seg`]s. The recursion
/// composes bold / italic / strike flags exactly like the preview's
/// `inline_runs`; inline math resolves through the memoized cache.
fn collect_inlines(
    inlines: &[Inline],
    style: SegStyle,
    palette: &PdfPalette,
    base_ink: u32,
    out: &mut Vec<Seg>,
    cache: &mut DiagramCache,
    resolve: &mut dyn FnMut(DiagramKind, &str) -> DiagramOutcome,
    base_dir: Option<&Path>,
    // Issue #170 (REQ-004): the `remote_images` setting — rides the
    // recursion to the image decode exactly like `base_dir`.
    remote_images: bool,
) {
    let text_seg = |text: String, key: StyleKey, size: f32, color: u32, chip: bool| Seg {
        text,
        key,
        size,
        color,
        // Issue #141: only links underline (the `Inline::Link` arm
        // sets it afterwards); `strike` used to leak into
        // `underline` here, so strikethrough text got both rules.
        underline: false,
        strike: style.strike,
        chip,
        image: None,
        document_image: false,
    };
    let body = StyleKey::body(style.bold, style.italic);
    for inline in inlines {
        match inline {
            Inline::Text(text) => {
                out.push(text_seg(text.clone(), body, BODY_PT, base_ink, false));
            }
            Inline::Code(text) => out.push(text_seg(
                text.clone(),
                StyleKey::mono(style.bold, style.italic),
                MONO_PT,
                palette.code_ink,
                true,
            )),
            Inline::Math(latex) => {
                // Inline math renders as a small image; a failure
                // degrades to the raw source in mono, never an abort.
                match cache.get(DiagramKind::MathInline, latex, resolve) {
                    CachedDiagram::Png(decoded) => out.push(Seg {
                        image: Some(decoded),
                        ..text_seg(String::new(), body, BODY_PT, base_ink, false)
                    }),
                    CachedDiagram::Failed(_) => out.push(text_seg(
                        format!("${latex}$"),
                        StyleKey::mono(style.bold, style.italic),
                        MONO_PT,
                        base_ink,
                        false,
                    )),
                }
            }
            Inline::SoftBreak => {
                out.push(text_seg(" ".to_string(), body, BODY_PT, base_ink, false));
            }
            Inline::HardBreak => {
                out.push(text_seg("\n".to_string(), body, BODY_PT, base_ink, false));
            }
            Inline::Emphasis(children) => {
                let mut inner = style;
                inner.italic = true;
                collect_inlines(
                    children,
                    inner,
                    palette,
                    base_ink,
                    out,
                    cache,
                    resolve,
                    base_dir,
                    remote_images,
                );
            }
            Inline::Strong(children) => {
                let mut inner = style;
                inner.bold = true;
                collect_inlines(
                    children,
                    inner,
                    palette,
                    base_ink,
                    out,
                    cache,
                    resolve,
                    base_dir,
                    remote_images,
                );
            }
            Inline::Strikethrough(children) => {
                let mut inner = style;
                inner.strike = true;
                collect_inlines(
                    children,
                    inner,
                    palette,
                    base_ink,
                    out,
                    cache,
                    resolve,
                    base_dir,
                    remote_images,
                );
            }
            Inline::Link { children, .. } => {
                // Links keep the accent color plus an underline so a
                // printed page retains the affordance.
                let before = out.len();
                collect_inlines(
                    children,
                    style,
                    palette,
                    base_ink,
                    out,
                    cache,
                    resolve,
                    base_dir,
                    remote_images,
                );
                for seg in &mut out[before..] {
                    seg.color = palette.accent;
                    seg.underline = true;
                }
            }
            Inline::Image { dest, alt } => {
                // Issue #169: embed a decoded local/`data:` image; any
                // failure keeps the muted chip plus the REQ-006 reason.
                // Issue #170: remote sources join the set when the
                // `remote_images` setting is on (the fetch runs on the
                // export worker).
                match decode_document_image(dest, base_dir, remote_images) {
                    Ok(decoded) => out.push(Seg {
                        image: Some(decoded),
                        document_image: true,
                        ..text_seg(String::new(), body, BODY_PT, base_ink, false)
                    }),
                    Err(reason) => {
                        out.push(text_seg(
                            format!("[image: {alt}]"),
                            body,
                            BODY_PT,
                            palette.ink_dim,
                            true,
                        ));
                        out.push(text_seg(
                            format!(" {reason}"),
                            body,
                            BODY_PT,
                            palette.ink_dim,
                            false,
                        ));
                    }
                }
            }
            Inline::RawHtml(text) => {
                out.push(text_seg(
                    text.clone(),
                    body,
                    BODY_PT,
                    palette.ink_dim,
                    false,
                ));
            }
        }
    }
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

/// Issue #141: the characters that form a Latin word — anything
/// non-whitespace outside the CJK breakable ranges — buffered until a
/// word boundary instead of breaking mid-word.
fn is_word_char(ch: char) -> bool {
    !ch.is_whitespace() && !is_cjk_breakable(ch)
}

/// The CJK (and CJK-adjacent) ranges where a line may break between
/// any two characters: the mixed-script line-breaking approximation
/// browsers and PDF engines use (Hangul, kana, ideographs, and their
/// compatibility blocks).
fn is_cjk_breakable(ch: char) -> bool {
    matches!(
        ch as u32,
        0x1100..=0x11FF       // Hangul Jamo
            | 0x2E80..=0x303F   // CJK radicals, Kangxi, CJK symbols
            | 0x3040..=0x30FF   // Hiragana, Katakana
            | 0x3105..=0x312F   // Bopomofo
            | 0x3130..=0x318F   // Hangul Compatibility Jamo
            | 0x31A0..=0x31BF   // Bopomofo Extended
            | 0x31F0..=0x31FF   // Katakana Phonetic Extensions
            | 0x3400..=0x4DBF   // CJK Unified Ideographs Extension A
            | 0x4E00..=0x9FFF   // CJK Unified Ideographs
            | 0xA000..=0xA4CF   // Yi Syllables and Radicals
            | 0xAC00..=0xD7AF   // Hangul Syllables
            | 0xF900..=0xFAFF   // CJK Compatibility Ideographs
            | 0xFE10..=0xFE19   // Vertical Forms
            | 0xFE30..=0xFE6F   // CJK Compatibility Forms
            | 0xFF00..=0xFFEF   // Halfwidth and Fullwidth Forms
            | 0x20000..=0x2FA1F // CJK Extensions B+ and Compat Supplement
    )
}

/// Greedy line breaking of collected runs (issue #141): Latin words
/// wrap at word boundaries — a single word wider than a full line
/// falls back to per-character breaking — while CJK and other
/// breakable content wraps at every character boundary. Hard breaks
/// split lines; images wrap as atomic units. Returns one or more
/// [`PlacedLine`]s with absolute x positions.
fn wrap_segs(segs: &[Seg], x0: f32, x1: f32) -> Vec<PlacedLine> {
    let book = font_book();
    let mut lines: Vec<PlacedLine> = Vec::new();
    let mut items: Vec<PlacedItem> = Vec::new();
    let mut x = x0;
    // The Latin word currently being accumulated (issue #141). Its
    // characters are placed only once a boundary — whitespace, a
    // breakable character, a hard break, an image, or the end of the
    // input — proves the word complete.
    let mut pending: Vec<PendingChar> = Vec::new();
    let mut pending_w = 0.0f32;

    // Places one character: wraps the line when the character would
    // overflow, then merges into the trailing run when the style
    // matches. The merge accumulates `width` (issue #141: it used to
    // keep only the first character's width, so every underline,
    // strikethrough, chip rectangle, and table alignment measured a
    // single character).
    macro_rules! place {
        ($ch:expr, $key:expr, $size:expr, $color:expr, $underline:expr, $strike:expr, $chip:expr) => {{
            let adv = book.advance($key, $ch, $size);
            if x + adv > x1 && !items.is_empty() {
                lines.push(PlacedLine {
                    items: std::mem::take(&mut items),
                });
                x = x0;
            }
            // Merge into the trailing run when the style matches.
            if let Some(PlacedItem::Text {
                text,
                width,
                key,
                size,
                color,
                underline,
                strike,
                chip,
                ..
            }) = items.last_mut()
            {
                if *key == $key
                    && *size == $size
                    && *color == $color
                    && *underline == $underline
                    && *strike == $strike
                    && *chip == $chip
                {
                    text.push($ch);
                    *width += adv;
                    x += adv;
                    continue;
                }
            }
            items.push(PlacedItem::Text {
                x,
                text: $ch.to_string(),
                key: $key,
                size: $size,
                color: $color,
                width: adv,
                underline: $underline,
                strike: $strike,
                chip: $chip,
            });
            x += adv;
        }};
    }

    // Places every buffered character of the in-progress word.
    macro_rules! flush_pending {
        () => {
            for wc in pending.drain(..) {
                place!(
                    wc.ch,
                    wc.key,
                    wc.size,
                    wc.color,
                    wc.underline,
                    wc.strike,
                    wc.chip
                );
            }
            pending_w = 0.0;
        };
    }

    for seg in segs {
        if let Some(png) = &seg.image {
            flush_pending!();
            let (h, w) = if seg.document_image {
                fit_document_image(png, x, x1)
            } else {
                fit_inline(png, x, x1)
            };
            if !items.is_empty() && x + w > x1 {
                lines.push(PlacedLine {
                    items: std::mem::take(&mut items),
                });
                x = x0;
            }
            items.push(PlacedItem::Image {
                x,
                w,
                h,
                png: png.clone(),
            });
            x += w + 2.0;
            continue;
        }
        for ch in seg.text.chars() {
            if ch == '\n' {
                flush_pending!();
                items.push(PlacedItem::Break);
                lines.push(PlacedLine {
                    items: std::mem::take(&mut items),
                });
                x = x0;
                continue;
            }
            let adv = book.advance(seg.key, ch, seg.size);
            if ch.is_whitespace() {
                // The word ends here: place it, then the space.
                flush_pending!();
                place!(
                    ch,
                    seg.key,
                    seg.size,
                    seg.color,
                    seg.underline,
                    seg.strike,
                    seg.chip
                );
                continue;
            }
            if is_word_char(ch) {
                if pending.is_empty() {
                    // Starting a new word: move to a fresh line when
                    // even the first character overflows.
                    if x + adv > x1 && !items.is_empty() {
                        lines.push(PlacedLine {
                            items: std::mem::take(&mut items),
                        });
                        x = x0;
                    }
                } else if !items.is_empty() && x + pending_w + adv > x1 {
                    // The word no longer fits the remainder: close
                    // the line so the whole word continues below.
                    lines.push(PlacedLine {
                        items: std::mem::take(&mut items),
                    });
                    x = x0;
                }
                pending.push(PendingChar {
                    ch,
                    key: seg.key,
                    size: seg.size,
                    color: seg.color,
                    underline: seg.underline,
                    strike: seg.strike,
                    chip: seg.chip,
                });
                pending_w += adv;
                continue;
            }
            // CJK and other per-character-breakable content: the word
            // ends here, and the character may break the line itself.
            flush_pending!();
            place!(
                ch,
                seg.key,
                seg.size,
                seg.color,
                seg.underline,
                seg.strike,
                seg.chip
            );
        }
    }
    for wc in pending.drain(..) {
        place!(
            wc.ch,
            wc.key,
            wc.size,
            wc.color,
            wc.underline,
            wc.strike,
            wc.chip
        );
    }
    if !items.is_empty() {
        lines.push(PlacedLine { items });
    }
    if lines.is_empty() {
        lines.push(PlacedLine { items: Vec::new() });
    }
    lines
}

/// Fits an inline image into the remaining line width and a sane
/// height band; a too-wide image shrinks, never splits. Issue #170:
/// `remote_images` gates the remote fetch (REQ-004) — the same
/// setting the preview engine applies.
fn decode_document_image(
    dest: &str,
    base_dir: Option<&Path>,
    remote_images: bool,
) -> Result<Arc<DecodedPng>, String> {
    let rgba = crate::image_surface::load_and_decode(dest, base_dir, remote_images)
        .map_err(|reason| reason.user_message().to_string())?;
    let (width, height, color, alpha) = crate::image_surface::rgba_to_pdf_planes(&rgba);
    Ok(Arc::new(DecodedPng {
        width,
        height,
        color,
        gray: false,
        alpha,
    }))
}

/// Document images scale to the remaining column width and never
/// upscale past source size (SPEC REQ-005 / REQ-007).
fn fit_document_image(png: &DecodedPng, x: f32, x1: f32) -> (f32, f32) {
    let h_pt = (png.height.max(1) as f32) * IMG_PX_TO_PT;
    let w_pt = (png.width.max(1) as f32) * IMG_PX_TO_PT;
    let room = (x1 - x).max(BODY_PT);
    let scale = (room / w_pt).min(1.0);
    (h_pt * scale, w_pt * scale)
}

fn fit_inline(png: &DecodedPng, x: f32, x1: f32) -> (f32, f32) {
    let h_pt = (png.height.max(1) as f32) * IMG_PX_TO_PT;
    let w_pt = (png.width.max(1) as f32) * IMG_PX_TO_PT;
    let max_h = INLINE_MATH_EM * BODY_PT;
    let scale = (max_h / h_pt).min(1.0);
    let (mut w, mut h) = (w_pt * scale, h_pt * scale);
    let room = (x1 - x).max(BODY_PT);
    if w > room {
        let s = room / w;
        w *= s;
        h *= s;
    }
    (h, w)
}

// ----- the paginator -----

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

struct Paginator<'a> {
    palette: &'a PdfPalette,
    page_w: f32,
    page_h: f32,
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
    y: f32,
    page_idx: usize,
    pages: Vec<Vec<Op>>,
    cache: DiagramCache,
    header_footer: bool,
    title: String,
    base_dir: Option<PathBuf>,
    /// Issue #170 (REQ-004): the `remote_images` setting at export
    /// time — rides every [`collect_inlines`] call to the image
    /// decode, exactly like `base_dir` rides the local resolution.
    remote_images: bool,
    /// The background region currently open, if any. [`Paginator::ensure`]
    /// closes and re-opens it across every page break automatically.
    seg_anchor: Option<Anchor>,
}

impl<'a> Paginator<'a> {
    fn new(
        palette: &'a PdfPalette,
        page: (f32, f32),
        margins: [f32; 4],
        header_footer: bool,
        title: &str,
        base_dir: Option<&Path>,
        remote_images: bool,
    ) -> Self {
        let (page_w, page_h) = page;
        let [mt, mr, mb, ml] = margins;
        Self {
            palette,
            page_w,
            page_h,
            left: ml,
            right: page_w - mr,
            top: mt,
            bottom: page_h - mb,
            y: mt,
            page_idx: 0,
            pages: Vec::new(),
            cache: DiagramCache::new(),
            header_footer,
            title: title.to_string(),
            base_dir: base_dir.map(Path::to_path_buf),
            remote_images,
            seg_anchor: None,
        }
    }

    // ----- page mechanics -----

    /// Page-breaks when `h` no longer fits, but never leaves an empty
    /// page behind (a block taller than a page starts on it anyway).
    fn ensure(&mut self, h: f32) {
        // A page holding only its background counts as empty: the
        // first block of a document never pushes a blank page.
        let current_empty = self
            .pages
            .get(self.page_idx)
            .map_or(true, |ops| ops.len() <= 1);
        if self.y + h > self.bottom && !current_empty {
            let overflow_y = self.y;
            self.pages.push(Vec::new());
            self.page_idx = self.pages.len() - 1;
            self.y = self.top;
            self.paint_bg();
            if let Some(mut anchor) = self.seg_anchor.take() {
                self.anchor_segment(&anchor, overflow_y);
                anchor.page = self.page_idx;
                // Index 1: the segment sits above the page background.
                anchor.index = 1;
                anchor.y_start = self.top;
                self.seg_anchor = Some(anchor);
            }
        }
    }

    /// Paints the palette background over the full page — the first op
    /// of every page, so every later op layers above it.
    fn paint_bg(&mut self) {
        self.push(Op::FillRect {
            x: 0.0,
            y: 0.0,
            w: self.page_w,
            h: self.page_h,
            color: self.palette.bg,
        });
    }

    fn anchor_open(&mut self, kind: AnchorKind, x: f32, w: f32) {
        self.seg_anchor = Some(Anchor {
            page: self.page_idx,
            index: self.pages[self.page_idx].len(),
            y_start: self.y,
            x,
            w,
            kind,
        });
    }

    /// Inserts the segment covering `[a.y_start, y_end)` at the
    /// recorded index so the background keeps its z-order beneath the
    /// page's text.
    fn anchor_segment(&mut self, a: &Anchor, y_end: f32) {
        let h = y_end - a.y_start;
        if h <= 0.5 {
            return;
        }
        let Some(page) = self.pages.get_mut(a.page) else {
            return;
        };
        let idx = a.index.min(page.len());
        match a.kind {
            AnchorKind::CodeBox => {
                page.insert(
                    idx,
                    Op::FillRect {
                        x: a.x,
                        y: a.y_start,
                        w: a.w,
                        h,
                        color: self.palette.pre_bg,
                    },
                );
                page.insert(
                    idx + 1,
                    Op::StrokeRect {
                        x: a.x,
                        y: a.y_start,
                        w: a.w,
                        h,
                        color: self.palette.pre_border,
                        line_pt: PRE_BORDER_PT,
                    },
                );
            }
            AnchorKind::QuoteBar => {
                page.insert(
                    idx,
                    Op::FillRect {
                        x: a.x,
                        y: a.y_start,
                        w: a.w,
                        h,
                        color: self.palette.quote_bar,
                    },
                );
            }
        }
    }

    fn anchor_close(&mut self) {
        if let Some(anchor) = self.seg_anchor.take() {
            self.anchor_segment(&anchor, self.y);
        }
    }

    fn push(&mut self, op: Op) {
        if let Some(page) = self.pages.get_mut(self.page_idx) {
            page.push(op);
        }
    }

    // ----- block dispatch -----

    fn run(
        &mut self,
        blocks: &[Block],
        resolve: &mut dyn FnMut(DiagramKind, &str) -> DiagramOutcome,
    ) {
        self.pages.push(Vec::new());
        self.paint_bg();
        let ctx = Ctx {
            left: self.left,
            right: self.right,
            tight: false,
            ink: self.palette.ink,
        };
        for block in blocks {
            self.block(block, ctx, resolve);
        }
        let total = self.pages.len().max(1);
        if self.header_footer {
            self.finalize(total);
        }
    }

    fn block(
        &mut self,
        block: &Block,
        ctx: Ctx,
        resolve: &mut dyn FnMut(DiagramKind, &str) -> DiagramOutcome,
    ) {
        match block {
            Block::Paragraph { children, .. } => self.paragraph(children, ctx, resolve),
            Block::Heading {
                level, children, ..
            } => self.heading(*level, children, ctx, resolve),
            Block::CodeBlock { info, text, .. } => {
                if let Some(kind) = info_kind(info) {
                    self.diagram(kind, text, ctx, resolve);
                } else {
                    self.code_block(text, ctx);
                }
            }
            Block::BlockQuote { children, .. } => self.quote(children, ctx, resolve),
            Block::List {
                ordered,
                start,
                items,
                ..
            } => {
                self.list(*ordered, *start, items, ctx, resolve);
            }
            Block::Table { aligns, rows, .. } => self.table(aligns, rows, ctx, resolve),
            Block::Rule { .. } => {
                self.ensure(RULE_GAP);
                self.push(Op::Line {
                    x1: ctx.left,
                    y1: self.y + 2.0,
                    x2: ctx.right,
                    y2: self.y + 2.0,
                    color: self.palette.border,
                    line_pt: TABLE_GRID_PT,
                });
                self.y += RULE_GAP;
            }
            Block::HtmlBlock { text, .. } => self.dim_source(text, ctx),
            Block::MathBlock { text, .. } => {
                self.diagram(DiagramKind::MathDisplay, text, ctx, resolve);
            }
        }
    }

    // ----- text blocks -----

    fn collect(
        &mut self,
        inlines: &[Inline],
        style: SegStyle,
        ink: u32,
        resolve: &mut dyn FnMut(DiagramKind, &str) -> DiagramOutcome,
    ) -> Vec<Seg> {
        let mut segs = Vec::new();
        collect_inlines(
            inlines,
            style,
            self.palette,
            ink,
            &mut segs,
            &mut self.cache,
            resolve,
            self.base_dir.as_deref(),
            self.remote_images,
        );
        segs
    }

    /// Emits placed lines at the cursor, page-breaking between lines.
    fn emit_lines(&mut self, lines: &[PlacedLine], base: f32) {
        for line in lines {
            let h = line.height();
            self.ensure(h);
            let baseline = self.y + BASELINE * base;
            for item in &line.items {
                match item {
                    PlacedItem::Text {
                        x,
                        text,
                        key,
                        size,
                        color,
                        width,
                        underline,
                        strike,
                        chip,
                    } => {
                        self.push(Op::Text {
                            x: *x,
                            baseline,
                            size: *size,
                            color: *color,
                            key: *key,
                            text: text.clone(),
                            width: *width,
                            underline: *underline,
                            strike: *strike,
                            chip: *chip,
                        });
                    }
                    PlacedItem::Image { x, w, h, png } => {
                        // The image floats on the baseline with a small
                        // descender overhang.
                        self.push(Op::Image {
                            x: *x,
                            y: baseline - h + IMG_DESCENT * base,
                            w: *w,
                            h: *h,
                            png: png.clone(),
                        });
                    }
                    PlacedItem::Break => {}
                }
            }
            self.y += h;
        }
    }

    fn paragraph(
        &mut self,
        children: &[Inline],
        ctx: Ctx,
        resolve: &mut dyn FnMut(DiagramKind, &str) -> DiagramOutcome,
    ) {
        let segs = self.collect(children, plain_style(), ctx.ink, resolve);
        let lines = wrap_segs(&segs, ctx.left, ctx.right);
        self.emit_lines(&lines, BODY_PT);
        self.y += ctx.para_mb();
    }

    fn heading(
        &mut self,
        level: u32,
        children: &[Inline],
        ctx: Ctx,
        resolve: &mut dyn FnMut(DiagramKind, &str) -> DiagramOutcome,
    ) {
        let idx = (level.saturating_sub(1)).min(5) as usize;
        let size = HEAD_SIZES[idx];
        // Keep-with-next: the heading and the first line below it stay
        // on the same page.
        self.ensure(HEAD_MT[idx] + size * HEAD_LINE_H + HEAD_MB[idx] + BODY_PT * LINE_H);
        self.y += HEAD_MT[idx];
        let mut style = plain_style();
        style.bold = true;
        let mut segs = self.collect(children, style, ctx.ink, resolve);
        // Headings are bold regardless of source emphasis.
        for seg in &mut segs {
            seg.key = StyleKey::body(true, seg.key.italic);
            seg.size = size;
        }
        let lines = wrap_segs(&segs, ctx.left, ctx.right);
        self.emit_lines(&lines, size);
        self.y += HEAD_MB[idx];
    }

    fn code_block(&mut self, text: &str, ctx: Ctx) {
        let key = StyleKey::mono(false, false);
        let book = font_book();
        let line_h = MONO_PT * LINE_H;
        let inner_left = ctx.left + CODE_PAD;
        let inner_right = ctx.right - CODE_PAD;
        let raw_lines: Vec<&str> = if text.is_empty() {
            vec![""]
        } else {
            text.lines().collect()
        };
        let truncated: Vec<String> = raw_lines
            .iter()
            .map(|line| truncate_to(line, key, MONO_PT, inner_right - inner_left, book))
            .collect();

        // The first line must fit, or the whole box moves to a new
        // page; a box taller than a page still starts there.
        self.ensure(line_h + CODE_PAD);
        self.anchor_open(AnchorKind::CodeBox, ctx.left, ctx.right - ctx.left);
        self.y += CODE_PAD;
        for line in &truncated {
            self.ensure(line_h);
            let baseline = self.y + BASELINE * MONO_PT;
            let width = book.text_width(key, line, MONO_PT);
            if !line.is_empty() {
                self.push(Op::Text {
                    x: inner_left,
                    baseline,
                    size: MONO_PT,
                    color: self.palette.code_ink,
                    key,
                    text: line.clone(),
                    width,
                    underline: false,
                    strike: false,
                    chip: false,
                });
            }
            self.y += line_h;
        }
        self.y += CODE_PAD;
        self.anchor_close();
        self.y += ctx.para_mb();
    }

    fn quote(
        &mut self,
        children: &[Block],
        ctx: Ctx,
        resolve: &mut dyn FnMut(DiagramKind, &str) -> DiagramOutcome,
    ) {
        self.anchor_open(AnchorKind::QuoteBar, ctx.left + 2.0, QUOTE_BAR_PT);
        let inner = Ctx {
            left: ctx.left + QUOTE_INDENT,
            right: (ctx.right - QUOTE_INDENT).max(ctx.left + QUOTE_INDENT + 40.0),
            tight: ctx.tight,
            ink: self.palette.quote_ink,
        };
        for child in children {
            self.block(child, inner, resolve);
        }
        self.anchor_close();
        self.y += ctx.para_mb();
    }

    fn list(
        &mut self,
        ordered: bool,
        start: Option<u64>,
        items: &[ListItem],
        ctx: Ctx,
        resolve: &mut dyn FnMut(DiagramKind, &str) -> DiagramOutcome,
    ) {
        let book = font_book();
        let bullet_key = StyleKey::body(false, false);
        let has_bullet = book.has_glyph(bullet_key, '\u{2022}');
        let number = start.unwrap_or(1);
        for (i, item) in items.iter().enumerate() {
            let marker_x = ctx.left;
            let text_x = ctx.left + LIST_HANG;
            let (marker, marker_color) = match item.task {
                Some(true) => ("[x]".to_string(), self.palette.accent),
                Some(false) => ("[ ]".to_string(), self.palette.ink_dim),
                None if ordered => (format!("{}.", number + i as u64), self.palette.ink_dim),
                None if has_bullet => ("\u{2022}".to_string(), self.palette.ink_dim),
                None => ("-".to_string(), self.palette.ink_dim),
            };
            self.ensure(BODY_PT * LINE_H + TIGHT_MB);
            let baseline = self.y + BASELINE * BODY_PT;
            let marker_width = book.text_width(bullet_key, &marker, BODY_PT);
            self.push(Op::Text {
                x: marker_x,
                baseline,
                size: BODY_PT,
                color: marker_color,
                key: bullet_key,
                text: marker,
                width: marker_width,
                underline: false,
                strike: false,
                chip: false,
            });
            let inner = Ctx {
                left: text_x,
                right: ctx.right,
                tight: true,
                ink: ctx.ink,
            };
            for child in &item.blocks {
                self.block(child, inner, resolve);
            }
            self.y += TIGHT_MB;
        }
        self.y += ctx.para_mb();
    }

    fn table(
        &mut self,
        aligns: &[Align],
        rows: &[TableRow],
        ctx: Ctx,
        resolve: &mut dyn FnMut(DiagramKind, &str) -> DiagramOutcome,
    ) {
        let ncols = rows.iter().map(|r| r.cells.len()).max().unwrap_or(0).max(1);
        let col_w = (ctx.right - ctx.left) / ncols as f32;

        // Measure every cell first: rows are atomic, so the row height
        // must be known before drawing any of it.
        struct PlacedRow {
            header: bool,
            cells: Vec<Vec<PlacedLine>>,
            height: f32,
        }
        let mut placed_rows: Vec<PlacedRow> = Vec::new();
        for row in rows {
            let mut cells: Vec<Vec<PlacedLine>> = Vec::new();
            let mut max_lines = 1usize;
            for (c, cell) in row.cells.iter().enumerate() {
                let left = ctx.left + c as f32 * col_w + CELL_PAD;
                let right = (ctx.left + (c as f32 + 1.0) * col_w - CELL_PAD).max(left + 8.0);
                let mut style = plain_style();
                if row.header {
                    style.bold = true;
                }
                let segs = self.collect(&cell.inlines, style, ctx.ink, resolve);
                let lines = wrap_segs(&segs, left, right);
                max_lines = max_lines.max(lines.len());
                cells.push(lines);
            }
            let height = max_lines as f32 * BODY_PT * LINE_H + 2.0 * ROW_PAD;
            placed_rows.push(PlacedRow {
                header: row.header,
                cells,
                height,
            });
        }

        for placed in &placed_rows {
            self.ensure(placed.height.min(self.bottom - self.top));
            let top = self.y;
            if placed.header {
                self.push(Op::FillRect {
                    x: ctx.left,
                    y: top,
                    w: ctx.right - ctx.left,
                    h: placed.height,
                    color: self.palette.table_head_bg,
                });
            }
            for (c, lines) in placed.cells.iter().enumerate() {
                let left = ctx.left + c as f32 * col_w + CELL_PAD;
                let align = aligns.get(c).copied().unwrap_or(Align::None);
                for (li, line) in lines.iter().enumerate() {
                    // Column alignment shifts the whole line inside
                    // the cell's text box.
                    let shift = match align {
                        Align::Center | Align::Right => {
                            let span = line.right(left) - left;
                            let free = (col_w - 2.0 * CELL_PAD - span).max(0.0);
                            if align == Align::Center {
                                free / 2.0
                            } else {
                                free
                            }
                        }
                        Align::None | Align::Left => 0.0,
                    };
                    let baseline =
                        top + ROW_PAD + li as f32 * BODY_PT * LINE_H + BASELINE * BODY_PT;
                    for item in &line.items {
                        match item {
                            PlacedItem::Text {
                                x,
                                text,
                                key,
                                size,
                                color,
                                width,
                                underline,
                                strike,
                                chip,
                            } => {
                                self.push(Op::Text {
                                    x: *x + shift,
                                    baseline,
                                    size: *size,
                                    color: *color,
                                    key: *key,
                                    text: text.clone(),
                                    width: *width,
                                    underline: *underline,
                                    strike: *strike,
                                    chip: *chip,
                                });
                            }
                            PlacedItem::Image { x, w, h, png } => {
                                self.push(Op::Image {
                                    x: *x + shift,
                                    y: baseline - h + IMG_DESCENT * BODY_PT,
                                    w: *w,
                                    h: *h,
                                    png: png.clone(),
                                });
                            }
                            PlacedItem::Break => {}
                        }
                    }
                }
            }
            // The 1pt grid: every cell gets its own hairline rect, so
            // the table reads as a grid even when rows page-break.
            for c in 0..=ncols {
                let x = ctx.left + c as f32 * col_w;
                self.push(Op::Line {
                    x1: x,
                    y1: top,
                    x2: x,
                    y2: top + placed.height,
                    color: self.palette.border,
                    line_pt: TABLE_GRID_PT,
                });
            }
            self.push(Op::Line {
                x1: ctx.left,
                y1: top + placed.height,
                x2: ctx.right,
                y2: top + placed.height,
                color: self.palette.border,
                line_pt: TABLE_GRID_PT,
            });
            self.y = top + placed.height;
        }
        self.y += ctx.para_mb();
    }

    fn dim_source(&mut self, text: &str, ctx: Ctx) {
        let key = StyleKey::mono(false, false);
        let book = font_book();
        let line_h = MONO_PT * LINE_H;
        for line in text.lines() {
            let clipped = truncate_to(line, key, MONO_PT, ctx.right - ctx.left, book);
            let clipped_width = book.text_width(key, &clipped, MONO_PT);
            self.ensure(line_h);
            self.push(Op::Text {
                x: ctx.left,
                baseline: self.y + BASELINE * MONO_PT,
                size: MONO_PT,
                color: self.palette.ink_dim,
                key,
                text: clipped,
                width: clipped_width,
                underline: false,
                strike: false,
                chip: false,
            });
            self.y += line_h;
        }
        self.y += ctx.para_mb();
    }

    // ----- diagrams -----

    fn diagram(
        &mut self,
        kind: DiagramKind,
        source: &str,
        ctx: Ctx,
        resolve: &mut dyn FnMut(DiagramKind, &str) -> DiagramOutcome,
    ) {
        match self.cache.get(kind, source, resolve) {
            CachedDiagram::Png(decoded) => {
                let w_pt = (decoded.width.max(1) as f32) * IMG_PX_TO_PT;
                let h_pt = (decoded.height.max(1) as f32) * IMG_PX_TO_PT;
                let avail_w = ctx.right - ctx.left;
                // Fit the width first, then the height: page-break for
                // a tall image, and scale it down only when it is
                // taller than a full page.
                let mut scale = (1.0f32).min(avail_w / w_pt);
                self.ensure((h_pt * scale).min(self.bottom - self.top) + IMG_GAP);
                let avail_h = self.bottom - self.y;
                if h_pt * scale > avail_h && avail_h > 0.0 {
                    scale = avail_h / h_pt;
                }
                let (w, h) = (w_pt * scale, h_pt * scale);
                self.push(Op::Image {
                    x: ctx.left,
                    y: self.y,
                    w,
                    h,
                    png: decoded,
                });
                self.y += h + IMG_GAP;
            }
            CachedDiagram::Failed(reason) => self.failed_box(&reason, source, ctx),
        }
    }

    /// A failed diagram degrades in place: the source in a bordered
    /// box with the engine's reason line above it (AC: one bad diagram
    /// never aborts the export).
    fn failed_box(&mut self, reason: &str, source: &str, ctx: Ctx) {
        let key = StyleKey::mono(false, false);
        let book = font_book();
        let line_h = MONO_PT * LINE_H;
        let inner_left = ctx.left + CODE_PAD;
        let inner_right = ctx.right - CODE_PAD;

        let mut lines: Vec<(String, u32)> = Vec::new();
        for line in reason.lines() {
            lines.push((
                truncate_to(line, key, MONO_PT, inner_right - inner_left, book),
                self.palette.ink_dim,
            ));
        }
        lines.push((String::new(), self.palette.ink));
        for line in source.lines() {
            lines.push((
                truncate_to(line, key, MONO_PT, inner_right - inner_left, book),
                self.palette.ink,
            ));
        }

        self.ensure(line_h + CODE_PAD);
        self.anchor_open(AnchorKind::CodeBox, ctx.left, ctx.right - ctx.left);
        self.y += CODE_PAD;
        for (text, color) in &lines {
            self.ensure(line_h);
            if !text.is_empty() {
                self.push(Op::Text {
                    x: inner_left,
                    baseline: self.y + BASELINE * MONO_PT,
                    size: MONO_PT,
                    color: *color,
                    key,
                    text: text.clone(),
                    width: book.text_width(key, text, MONO_PT),
                    underline: false,
                    strike: false,
                    chip: false,
                });
            }
            self.y += line_h;
        }
        self.y += CODE_PAD;
        self.anchor_close();
        self.y += ctx.para_mb();
    }

    // ----- header / footer -----

    fn finalize(&mut self, total: usize) {
        let title = crate::pdf_options::ellipsize(&self.title, 90);
        let key = StyleKey::body(false, false);
        let book = font_book();
        for (i, page) in self.pages.iter_mut().enumerate() {
            // Filename header, top-left in the top margin.
            if !title.is_empty() {
                page.push(Op::Text {
                    x: self.left,
                    baseline: self.top - 10.0,
                    size: HF_PT,
                    color: self.palette.ink_dim,
                    key,
                    text: title.clone(),
                    width: book.text_width(key, &title, HF_PT),
                    underline: false,
                    strike: false,
                    chip: false,
                });
            }
            // "N / M" page footer, bottom-center.
            let footer = format!("{} / {}", i + 1, total);
            let width = book.text_width(key, &footer, HF_PT);
            page.push(Op::Text {
                x: (self.page_w - width) / 2.0,
                baseline: self.bottom + 16.0,
                size: HF_PT,
                color: self.palette.ink_dim,
                key,
                text: footer,
                width,
                underline: false,
                strike: false,
                chip: false,
            });
        }
    }
}

/// The diagram kind a fence info string selects (first-token match,
/// case-sensitive — the same rule as `surfaces::is_mermaid`).
fn info_kind(info: &Option<String>) -> Option<DiagramKind> {
    let first = info.as_deref()?.split_whitespace().next()?;
    match first {
        "mermaid" => Some(DiagramKind::Mermaid),
        "plantuml" => Some(DiagramKind::PlantUml),
        _ => None,
    }
}

/// Clips `text` to `max_w` points, dropping whole trailing characters
/// (PDF pages do not scroll, so overflow would bleed past the margin).
fn truncate_to(
    text: &str,
    key: StyleKey,
    size: f32,
    max_w: f32,
    book: &super::fonts::FontBook,
) -> String {
    if book.text_width(key, text, size) <= max_w {
        return text.to_string();
    }
    let mut out = String::new();
    let mut w = 0.0;
    for ch in text.chars() {
        let adv = book.advance(key, ch, size);
        if w + adv > max_w {
            break;
        }
        w += adv;
        out.push(ch);
    }
    out
}

/// Lays `blocks` out into per-page op lists. `margins` is
/// `[top, right, bottom, left]` in points; `title` feeds the optional
/// header. Diagram resolution is injected and memoized per
/// `(kind, source)`.
pub(crate) fn layout(
    blocks: &[Block],
    palette: &PdfPalette,
    page: (f32, f32),
    margins: [f32; 4],
    header_footer: bool,
    title: &str,
    resolve: &mut dyn FnMut(DiagramKind, &str) -> DiagramOutcome,
    base_dir: Option<&Path>,
    // Issue #170 (REQ-004): the `remote_images` setting — remote
    // image sources fetch only while it is on (the fetch runs on
    // the export worker thread).
    remote_images: bool,
) -> Vec<Vec<Op>> {
    let mut paginator = Paginator::new(
        palette,
        page,
        margins,
        header_footer,
        title,
        base_dir,
        remote_images,
    );
    paginator.run(blocks, resolve);
    paginator.pages
}

// ----- issue #141 regression tests -----

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(text: &str) -> Seg {
        Seg {
            text: text.to_string(),
            key: StyleKey::body(false, false),
            size: BODY_PT,
            color: 0x000000,
            underline: false,
            strike: false,
            chip: false,
            image: None,
            document_image: false,
        }
    }

    fn line_text(line: &PlacedLine) -> String {
        line.items
            .iter()
            .map(|item| match item {
                PlacedItem::Text { text, .. } => text.as_str(),
                _ => "",
            })
            .collect()
    }

    /// Issue #141 AC: a merged run's `width` must equal the sum of
    /// its characters' advances — it used to keep only the first
    /// character's width, shortening every underline, strikethrough,
    /// and inline-code chip rectangle.
    #[test]
    fn merged_run_width_accumulates() {
        let book = font_book();
        let lines = wrap_segs(&[seg("Hello world")], 0.0, 10_000.0);
        assert_eq!(lines.len(), 1);
        let expected = book.text_width(StyleKey::body(false, false), "Hello world", BODY_PT);
        let PlacedItem::Text { text, width, .. } = &lines[0].items[0] else {
            panic!("expected one merged text run");
        };
        assert_eq!(text, "Hello world");
        assert!(
            (width - expected).abs() < 0.01,
            "width {width} != text_width {expected}"
        );
    }

    /// Issue #141 AC: English words wrap at word boundaries, never
    /// mid-word ("Second" → "Seco/nd" is gone).
    #[test]
    fn latin_words_wrap_at_word_boundaries() {
        let book = font_book();
        let key = StyleKey::body(false, false);
        // A column wide enough for "alpha beta " but not for "gamma".
        let x1 = book.text_width(key, "alpha beta ", BODY_PT);
        let lines = wrap_segs(&[seg("alpha beta gamma")], 0.0, x1);
        assert!(lines.len() >= 2, "expected a wrap, got {}", lines.len());
        assert_eq!(line_text(&lines[0]), "alpha beta ");
        assert_eq!(line_text(&lines[1]), "gamma");
    }

    /// A single word wider than a full line still breaks — at
    /// character granularity, the documented fallback.
    #[test]
    fn overlong_word_falls_back_to_character_breaking() {
        let book = font_book();
        let key = StyleKey::body(false, false);
        let x1 = book.text_width(key, "super", BODY_PT);
        let lines = wrap_segs(&[seg("supercalifragilistic")], 0.0, x1);
        assert!(lines.len() >= 3, "got {} lines", lines.len());
        let joined: String = lines.iter().map(|l| line_text(l)).collect();
        assert_eq!(joined, "supercalifragilistic");
    }

    /// Issue #141 AC: CJK text keeps breaking at every character
    /// boundary (word buffering must not glue Hangul together).
    #[test]
    fn cjk_breaks_per_character() {
        let book = font_book();
        let key = StyleKey::body(false, false);
        let text = "한글입력테스트";
        // A column that fits exactly three CJK characters.
        let x1 = book.text_width(key, "한글입", BODY_PT);
        let lines = wrap_segs(&[seg(text)], 0.0, x1);
        assert!(lines.len() >= 3, "got {} lines", lines.len());
        for line in &lines {
            assert!(line_text(line).chars().count() <= 3);
        }
        let joined: String = lines.iter().map(|l| line_text(l)).collect();
        assert_eq!(joined, text);
    }

    /// Issue #141 AC: strikethrough segments carry `strike` only —
    /// the `text_seg` closure used to copy `strike` into `underline`,
    /// so `~~text~~` drew both rules.
    #[test]
    fn strikethrough_is_not_underline() {
        let palette = PdfPalette::light();
        let mut cache = DiagramCache::new();
        let mut resolve = |_kind: DiagramKind, _src: &str| DiagramOutcome::Failed("none".into());
        let mut out = Vec::new();
        collect_inlines(
            &[Inline::Strikethrough(vec![Inline::Text("gone".into())])],
            plain_style(),
            &palette,
            0x000000,
            &mut out,
            &mut cache,
            &mut resolve,
            None,
            false,
        );
        assert_eq!(out.len(), 1);
        assert!(out[0].strike, "strikethrough flag lost");
        assert!(!out[0].underline, "strikethrough must not underline");

        let mut out2 = Vec::new();
        collect_inlines(
            &[Inline::Text("plain".into())],
            plain_style(),
            &palette,
            0x000000,
            &mut out2,
            &mut cache,
            &mut resolve,
            None,
            false,
        );
        assert!(!out2[0].underline && !out2[0].strike);
    }

    /// Issue #141 AC: the layout-side advance fallback mirrors the
    /// emit-side routing — a character the body face lacks measures
    /// through the CJK (then symbol) face, never through `.notdef`
    /// while a covering face exists. This is the ~40–50% CJK
    /// under-measurement that overflowed the right margin.
    #[test]
    fn advance_falls_back_like_emit_routing() {
        let book = font_book();
        let body = StyleKey::body(false, false);
        let cjk = StyleKey::cjk(false, false);
        let symbol = StyleKey::symbol(false, false);
        for ch in ['한', '\u{1F9E0}', '\u{26A0}', '\u{4E2D}'] {
            if book.has_glyph(body, ch) {
                continue; // the primary face covers it — no fallback
            }
            let layout_adv = book.advance(body, ch, BODY_PT);
            if book.has_glyph(cjk, ch) {
                assert_eq!(
                    layout_adv,
                    book.advance(cjk, ch, BODY_PT),
                    "CJK fallback mismatch for {ch:?}"
                );
            } else if book.has_glyph(symbol, ch) {
                assert_eq!(
                    layout_adv,
                    book.advance(symbol, ch, BODY_PT),
                    "symbol fallback mismatch for {ch:?}"
                );
            }
            // Otherwise the notdef path: layout and emit agree by
            // construction (both fall back to the primary face).
        }
        // A covered character never falls back.
        assert_eq!(
            book.advance(body, 'A', BODY_PT),
            book.advance(StyleKey::body(false, false), 'A', BODY_PT)
        );
    }
}
