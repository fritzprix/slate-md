//! Unit tests for the issue #72 highlighter module — pure logic only
//! (parse, scope → name mapping, run resolution, edit shift, brace folds,
//! factory), no GPUI runtime. Issue #72's fallback path: the built-in's
//! runs are not readable from app tests (the component's factory and mode
//! accessors are `pub(crate)`, and its `test-support` feature is not
//! enabled), so parity with the current editor is structural — verbatim
//! port plus the same unified `two-face` `extra_newlines` `SyntaxSet`
//! instance — and these tests pin the resulting run table as a regression
//! guard.

use gpui_component::input::Point;

use super::*;

/// Resolver that colors exactly one name (`"title"`), so styled and
/// default runs are distinguishable in assertions.
struct TitleResolver;

impl HighlightStyleResolver for TitleResolver {
    fn style(&self, name: &str) -> Option<HighlightStyle> {
        (name == "title").then(|| HighlightStyle {
            color: Some(gpui::hsla(0.6, 0.8, 0.5, 1.0)),
            ..Default::default()
        })
    }
}

/// Resolve `highlights` over `range`, marking each run styled-or-default.
fn resolve_marks(highlights: &Highlights, range: Range<usize>) -> Vec<(Range<usize>, bool)> {
    resolve_styles(highlights, &range, &TitleResolver)
        .into_iter()
        .map(|(range, style)| (range, style.color.is_some()))
        .collect()
}

/// Parse `sample` with `language` and return `(name, text)` pairs.
fn parsed_pairs(language: &str, sample: &str) -> Vec<(&'static str, String)> {
    let syntax = find_syntax(language).expect("language should resolve to a syntax");
    parse(&syntax, sample)
        .into_iter()
        .map(|(range, name)| (name, sample[range].to_string()))
        .collect()
}

fn edit(start: usize, old_end: usize, new_end: usize) -> InputEdit {
    InputEdit {
        start_byte: start,
        old_end_byte: old_end,
        new_end_byte: new_end,
        start_position: Point::new(0, start),
        old_end_position: Point::new(0, old_end),
        new_end_position: Point::new(0, new_end),
    }
}

#[test]
fn markdown_sample_maps_to_builtin_names() {
    let sample = "# Title\n\n**bold** and *italic* and `code`.\n\n- item\n";
    let pairs = parsed_pairs("markdown", sample);
    // The run table is the color contract with the theme (issue #72): the
    // same scopes, names, and merges the built-in highlighter produces.
    assert_eq!(
        pairs,
        vec![
            ("punctuation", "#".to_string()),
            ("title", " Title\n".to_string()),
            ("punctuation", "**".to_string()),
            ("emphasis.strong", "bold".to_string()),
            ("punctuation", "**".to_string()),
            ("punctuation", "*".to_string()),
            ("emphasis", "italic".to_string()),
            ("punctuation", "*".to_string()),
            ("punctuation", "`".to_string()),
            ("text.literal", "code".to_string()),
            ("punctuation", "`".to_string()),
            ("punctuation", "-".to_string()),
            ("punctuation.list_marker", " item\n".to_string()),
        ]
    );
}

#[test]
fn rust_sample_maps_declaration_and_call_names() {
    let sample = "fn main() { let x = 42; }\n";
    let pairs = parsed_pairs("rust", sample);
    assert!(
        pairs.contains(&("keyword", "fn".to_string())),
        "`fn` is a declaration keyword; got {pairs:?}"
    );
    assert!(
        pairs.contains(&("function", "main".to_string())),
        "function name maps to function; got {pairs:?}"
    );
    assert!(
        pairs.contains(&("number", "42".to_string())),
        "numeric literal maps to number; got {pairs:?}"
    );
}

#[test]
fn parse_output_is_ordered_and_non_overlapping() {
    let syntax = find_syntax("markdown").expect("markdown resolves");
    let sample = "# Title\n\n**bold** and *italic* `code`\n\n- a\n- b\n";
    let highlights = parse(&syntax, sample);
    let mut last_end = 0;
    for (range, _) in &highlights {
        assert!(range.start >= last_end, "runs must not overlap");
        assert!(range.start < range.end, "runs must be non-empty");
        last_end = range.end;
    }
}

#[test]
fn text_language_has_no_syntax() {
    assert!(find_syntax("text").is_none());
    assert!(find_syntax("plain").is_none());
}

#[test]
fn language_aliases_normalize_like_the_builtin() {
    assert_eq!(language_name("md").as_ref(), "markdown");
    assert_eq!(language_name("rs").as_ref(), "rust");
    assert_eq!(language_name("PLAIN").as_ref(), "text");
    assert_eq!(language_name("Markdown-Inline").as_ref(), "markdown_inline");
    assert_eq!(language_name("js").as_ref(), "javascript");
    assert_eq!(language_name("ts").as_ref(), "typescript");
}

#[test]
fn factory_resolves_known_languages_and_rejects_plain_text() {
    let factory = factory();
    let highlighter = factory("markdown").expect("markdown resolves");
    assert_eq!(highlighter.language().as_ref(), "markdown");
    assert!(factory("markdown-inline").is_some(), "alias resolves");
    assert_eq!(
        factory("markdown-inline")
            .expect("alias")
            .language()
            .as_ref(),
        "markdown-inline",
        "the factory echoes the language it was asked for"
    );
    assert!(factory("text").is_none(), "plain text has no syntax");
    assert!(factory("no-such-language-xyz").is_none());
}

#[test]
fn resolve_styles_tiles_the_range_without_gaps() {
    let highlights: Highlights = vec![(0..4, "title"), (9..12, "string"), (25..28, "number")];
    let runs = resolve_marks(&highlights, 0..30);
    let mut cursor = 0;
    for (range, _) in &runs {
        assert_eq!(range.start, cursor, "runs must tile without gaps");
        cursor = range.end;
    }
    assert_eq!(cursor, 30, "runs must cover the whole requested range");
    // Only "title" is styled by the mock resolver.
    let styled: Vec<Range<usize>> = runs
        .iter()
        .filter(|(_, styled)| *styled)
        .map(|(range, _)| range.clone())
        .collect();
    assert_eq!(styled, vec![0..4]);
}

#[test]
fn resolve_styles_clips_highlights_outside_the_range() {
    let highlights: Highlights = vec![(5..50, "title")];
    assert_eq!(resolve_marks(&highlights, 10..20), vec![(10..20, true)]);
}

#[test]
fn resolve_styles_without_highlights_is_one_default_run() {
    assert_eq!(resolve_marks(&Highlights::new(), 0..7), vec![(0..7, false)]);
}

#[test]
fn shift_moves_untouched_runs_and_drops_touched_ones() {
    // Insert 3 bytes at offset 7: the run before the edit stays, the run
    // after shifts by the insertion length.
    let mut highlights: Highlights = vec![(0..5, "title"), (10..15, "string")];
    shift(&mut highlights, &edit(7, 7, 10));
    assert_eq!(highlights, vec![(0..5, "title"), (13..18, "string")]);

    // Delete bytes 3..12: runs straddling or inside the edit are dropped,
    // the run after it shifts back by the deletion length.
    let mut highlights: Highlights = vec![(0..5, "title"), (10..15, "string"), (20..25, "number")];
    shift(&mut highlights, &edit(3, 12, 3));
    assert_eq!(highlights, vec![(11..16, "number")]);
}

#[test]
fn shifted_highlights_still_tile_after_a_background_parse_lag() {
    // What the editor sees between keystrokes: shifted highlights over an
    // unchanged range still resolve gap-free, with the dropped run's span
    // falling back to default.
    let mut highlights: Highlights = vec![(0..5, "title"), (10..15, "string")];
    shift(&mut highlights, &edit(12, 13, 13)); // replace byte 12..13, same length
    let runs = resolve_marks(&highlights, 0..20);
    let mut cursor = 0;
    for (range, _) in &runs {
        assert_eq!(range.start, cursor);
        cursor = range.end;
    }
    assert_eq!(cursor, 20);
}

#[test]
fn brace_folds_span_at_least_two_lines() {
    let text = "fn main() {\n    if x {\n        y();\n    } // done\n}\n";
    let folds = brace_fold_ranges(text);
    let lines: Vec<(usize, usize)> = folds.iter().map(|f| (f.start_line, f.end_line)).collect();
    assert_eq!(
        lines,
        vec![(0, 4), (1, 3)],
        "nested, multi-line blocks fold"
    );

    // A single-line span is not a fold candidate.
    assert!(brace_fold_ranges("a {\n}\nb\n").is_empty());
    // Braces inside strings and after `#`/`//` do not open folds.
    assert!(brace_fold_ranges("let s = \"{\";\nlet t = '{';\nx\n").is_empty());
    assert!(brace_fold_ranges("# not a brace {\n}\n").is_empty());
}

#[test]
fn highlighter_styles_and_folds_serve_seeded_state() {
    let syntax = find_syntax("markdown").expect("markdown resolves");
    let highlighter = EditorHighlighter::new("markdown", syntax);
    let sample = "# Title\n\n**bold** text here that is long enough.\n";
    let len = sample.len();
    *highlighter.highlights.borrow_mut() = parse(&syntax, sample);

    let runs = highlighter.styles(&(0..len), &TitleResolver);
    let mut cursor = 0;
    for (range, _) in &runs {
        assert_eq!(range.start, cursor, "served runs tile the requested range");
        cursor = range.end;
    }
    assert_eq!(cursor, len);

    *highlighter.folds.borrow_mut() = vec![FoldRange::new(0, 2)];
    assert_eq!(
        highlighter.fold_ranges(&Rope::from("")),
        vec![FoldRange::new(0, 2)]
    );
}

#[test]
fn parse_debounce_matches_the_builtin_large_document_value() {
    assert_eq!(PARSE_DEBOUNCE, Duration::from_millis(150));
}
