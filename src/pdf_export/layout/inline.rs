//! Inline-run logic: run collection, greedy line breaking (issue
//! #141), and document/inline image fitting (split out of the `layout`
//! module root).

use super::*;
use crate::markdown::Inline;
use crate::pdf_export::fonts::{StyleKey, font_book};
use crate::pdf_export::png::DecodedPng;
use crate::pdf_export::{DiagramKind, DiagramOutcome, PdfPalette};
use std::path::Path;
use std::sync::Arc;

pub(super) fn plain_style() -> SegStyle {
    SegStyle {
        bold: false,
        italic: false,
        strike: false,
    }
}

/// Flattens inline AST runs into styled [`Seg`]s. The recursion
/// composes bold / italic / strike flags exactly like the preview's
/// `inline_runs`; inline math resolves through the memoized cache.
pub(super) fn collect_inlines(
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
pub(super) fn wrap_segs(segs: &[Seg], x0: f32, x1: f32) -> Vec<PlacedLine> {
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
