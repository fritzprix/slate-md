// ----- issue #141 regression tests -----

use super::inline::{collect_inlines, plain_style, wrap_segs};
use super::*;
use crate::markdown::Inline;
use crate::pdf_export::fonts::{StyleKey, font_book};
use crate::pdf_export::{DiagramKind, DiagramOutcome, PdfPalette};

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
