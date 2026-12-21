use super::*;
use super::inlines::plain_text;


/// Reparse the source slice of a block and check it yields one block
/// of the same kind — the byte-range invariant from the issue text.
fn assert_roundtrips(src: &str, blocks: &[Block]) {
    for block in blocks {
        let range = block.range();
        assert!(
            range.start <= range.end && range.end <= src.len(),
            "range out of bounds: {range:?} vs len {}",
            src.len()
        );
        let slice = &src[range.clone()];
        let reparsed = parse(slice);
        assert!(
            !reparsed.is_empty(),
            "reparse of {slice:?} yielded no blocks"
        );
        assert_eq!(
            std::mem::discriminant(&reparsed[0]),
            std::mem::discriminant(block),
            "reparse kind mismatch for {slice:?}"
        );
    }
}

#[test]
fn parses_heading_levels() {
    let src = "# One\n\n###### Six\n";
    let blocks = parse(src);
    assert_eq!(blocks.len(), 2);
    assert!(matches!(&blocks[0], Block::Heading { level: 1, .. }));
    assert!(matches!(&blocks[1], Block::Heading { level: 6, .. }));
    assert_eq!(plain_text(match &blocks[0] {
        Block::Heading { children, .. } => children,
        _ => unreachable!(),
    }), "One");
}

#[test]
fn parses_setext_heading() {
    let blocks = parse("Title\n=====\n");
    assert!(matches!(&blocks[0], Block::Heading { level: 1, .. }));
}

#[test]
fn parses_paragraph_with_inline_runs() {
    let src = "hello *world* and **bold** `code`\n";
    let blocks = parse(src);
    let children = match &blocks[0] {
        Block::Paragraph { children, .. } => children,
        _ => panic!("expected paragraph"),
    };
    assert!(matches!(&children[0], Inline::Text(t) if t == "hello "));
    assert!(matches!(&children[1], Inline::Emphasis(c) if plain_text(c) == "world"));
    assert!(matches!(&children[3], Inline::Strong(c) if plain_text(c) == "bold"));
    assert!(matches!(&children[5], Inline::Code(c) if c == "code"));
}

#[test]
fn parses_soft_and_hard_breaks() {
    let soft = parse("a\nb\n");
    let children = match &soft[0] {
        Block::Paragraph { children, .. } => children,
        _ => panic!(),
    };
    assert!(children.iter().any(|c| matches!(c, Inline::SoftBreak)));

    let hard = parse("a  \nb\n");
    let children = match &hard[0] {
        Block::Paragraph { children, .. } => children,
        _ => panic!(),
    };
    assert!(children.iter().any(|c| matches!(c, Inline::HardBreak)));
}

#[test]
fn parses_fenced_code_with_info_string() {
    let src = "```rust\nfn main() {}\n```\n";
    let blocks = parse(src);
    match &blocks[0] {
        Block::CodeBlock { info, text, .. } => {
            assert_eq!(info.as_deref(), Some("rust"));
            assert_eq!(text, "fn main() {}");
        }
        _ => panic!("expected code block"),
    }
}

#[test]
fn parses_indented_code() {
    let blocks = parse("    indented line\n");
    match &blocks[0] {
        Block::CodeBlock { info, text, .. } => {
            assert_eq!(info, &None);
            assert_eq!(text, "indented line");
        }
        _ => panic!("expected code block"),
    }
}

#[test]
fn parses_blockquote_nesting() {
    let src = "> outer\n> > inner\n";
    let blocks = parse(src);
    let Block::BlockQuote { children, .. } = &blocks[0] else {
        panic!("expected blockquote")
    };
    assert!(matches!(&children[0], Block::Paragraph { .. }));
    assert!(matches!(&children[1], Block::BlockQuote { .. }));
    assert_eq!(
        plain_text(match &children[0] {
            Block::Paragraph { children, .. } => children,
            _ => unreachable!(),
        }),
        "outer"
    );
}

#[test]
fn parses_unordered_and_ordered_lists() {
    let bullets = parse("- a\n- b\n");
    match &bullets[0] {
        Block::List {
            ordered, start, items, ..
        } => {
            assert!(!ordered);
            assert_eq!(start, &None);
            assert_eq!(items.len(), 2);
            assert_eq!(items[0].task, None);
        }
        _ => panic!("expected list"),
    }

    let numbered = parse("3. c\n4. d\n");
    match &numbered[0] {
        Block::List {
            ordered, start, ..
        } => {
            assert!(ordered);
            assert_eq!(*start, Some(3));
        }
        _ => panic!("expected list"),
    }
}

#[test]
fn parses_task_lists() {
    let blocks = parse("- [ ] todo\n- [x] done\n");
    let Block::List { items, .. } = &blocks[0] else {
        panic!("expected list")
    };
    assert_eq!(items[0].task, Some(false));
    assert_eq!(items[1].task, Some(true));
    let text = plain_text(match &items[0].blocks[0] {
        Block::Paragraph { children, .. } => children,
        _ => panic!(),
    });
    assert_eq!(text, "todo");
}

#[test]
fn parses_nested_list() {
    let blocks = parse("- a\n  - b\n");
    let Block::List { items, .. } = &blocks[0] else {
        panic!("expected list")
    };
    // The nested list lives inside the first item's blocks.
    assert!(items
        .iter()
        .any(|item| item.blocks.iter().any(|b| matches!(b, Block::List { .. }))));
}

#[test]
fn parses_gfm_table_with_alignment() {
    let src = "| a | b | c |\n|:--|:-:|--:|\n| 1 | 2 | 3 |\n";
    let blocks = parse(src);
    let Block::Table { aligns, rows, .. } = &blocks[0] else {
        panic!("expected table")
    };
    assert_eq!(
        aligns,
        &vec![Align::Left, Align::Center, Align::Right]
    );
    assert_eq!(rows.len(), 2);
    assert!(rows[0].header);
    assert_eq!(rows[0].cells.len(), 3);
    assert_eq!(plain_text(&rows[0].cells[0].inlines), "a");
    assert_eq!(plain_text(&rows[1].cells[2].inlines), "3");
}

#[test]
fn parses_rule() {
    let blocks = parse("para\n\n---\n\nmore\n");
    assert!(blocks.iter().any(|b| matches!(b, Block::Rule { .. })));
}

#[test]
fn parses_links_and_reference_links() {
    let blocks = parse("[label](https://example.com \"t\") and [ref][r]\n\n[r]: https://ref.example\n");
    let Block::Paragraph { children, .. } = &blocks[0] else {
        panic!("expected paragraph")
    };
    let inline_links: Vec<_> = children
        .iter()
        .filter(|c| matches!(c, Inline::Link { .. }))
        .collect();
    assert_eq!(inline_links.len(), 2);
    assert!(matches!(&inline_links[0], Inline::Link { dest, .. } if dest == "https://example.com"));
    assert!(matches!(&inline_links[1], Inline::Link { dest, .. } if dest == "https://ref.example"));
    assert_eq!(
        plain_text(match &inline_links[0] {
            Inline::Link { children, .. } => children,
            _ => unreachable!(),
        }),
        "label"
    );
}

#[test]
fn parses_image_with_flattened_alt() {
    let blocks = parse("![the *alt* text](img.png)\n");
    let Block::Paragraph { children, .. } = &blocks[0] else {
        panic!("expected paragraph")
    };
    assert_eq!(children.len(), 1);
    match &children[0] {
        Inline::Image { dest, alt } => {
            assert_eq!(dest, "img.png");
            assert_eq!(alt, "the alt text");
        }
        other => panic!("expected image, got {other:?}"),
    }
}

#[test]
fn parses_strikethrough() {
    let blocks = parse("~~gone~~\n");
    let Block::Paragraph { children, .. } = &blocks[0] else {
        panic!("expected paragraph")
    };
    match &children[0] {
        Inline::Strikethrough(c) => assert_eq!(plain_text(c), "gone"),
        other => panic!("expected strikethrough, got {other:?}"),
    }
}

#[test]
fn parses_html_block_verbatim() {
    let blocks = parse("<div>\nhi\n</div>\n");
    match &blocks[0] {
        Block::HtmlBlock { text, .. } => {
            assert!(text.contains("<div>"));
            assert!(text.contains("hi"));
        }
        _ => panic!("expected html block"),
    }
}

#[test]
fn inline_html_in_paragraph() {
    let blocks = parse("a <b>bold</b> c\n");
    let Block::Paragraph { children, .. } = &blocks[0] else {
        panic!()
    };
    assert!(children.iter().any(|c| matches!(c, Inline::RawHtml(h) if h == "<b>")));
}

#[test]
fn empty_input_yields_no_blocks() {
    assert!(parse("").is_empty());
    assert!(parse("\n\n  \n").is_empty());
}

#[test]
fn malformed_input_does_not_panic() {
    // Unclosed constructs, ragged tables, stray markers: the parser
    // must degrade gracefully (skip/flatten), never panic.
    let _ = parse("**unclosed *emphasis\n");
    let _ = parse("> \n> unclosed\n");
    let _ = parse("| a | b |\n|---|\n| 1 |\n");
    let _ = parse("- [ ]\n- x\n  - y\n");
    let _ = parse("```rust\nunclosed fence\n");
    let _ = parse("[link](\n");
    let _ = parse("&#not-an-entity; &copy;\n");
}

#[test]
fn byte_ranges_roundtrip_and_nest() {
    let src = "# Title\n\nA *para* with `code`.\n\n> quoted **text**\n\n- [x] task\n- item\n\n| h1 | h2 |\n|----|----|\n| a  | b  |\n\n---\n\n```py\nx = 1\n```\n";
    let blocks = parse(src);
    assert_roundtrips(src, &blocks);

    // Top-level ranges are ordered and non-overlapping.
    let mut previous_end = 0;
    for block in &blocks {
        let range = block.range();
        assert!(range.start >= previous_end, "top-level ranges overlap");
        previous_end = range.end;
    }

    // Nested ranges stay inside their parent (inclusive of the
    // exclusive end offset: `Range::contains` is half-open).
    let within =
        |parent: &Range<usize>, child: &Range<usize>| {
            parent.start <= child.start && child.end <= parent.end
        };
    for block in &blocks {
        if let Block::BlockQuote { children, range } = block {
            for child in children {
                assert!(within(range, child.range()), "quote child escapes parent");
            }
        }
        if let Block::List { items, range, .. } = block {
            for item in items {
                assert!(within(range, &item.range), "item escapes list");
                for child in &item.blocks {
                    assert!(within(&item.range, child.range()), "item block escapes item");
                }
            }
        }
        if let Block::Table { rows, range, .. } = block {
            for row in rows {
                for cell in &row.cells {
                    assert!(within(range, &cell.range), "cell escapes table");
                }
            }
        }
    }
}

#[test]
fn paragraph_range_covers_its_text() {
    let src = "first line\nsecond line\n";
    let blocks = parse(src);
    let range = blocks[0].range();
    assert_eq!(range.start, 0);
    assert_eq!(src[range.clone()].trim_end(), "first line\nsecond line");
}

#[test]
fn plain_text_flattens_all_runs() {
    let blocks = parse("a *b* **c** `d` [e](f) ![g](h) ~~i~~<br>\n");
    let Block::Paragraph { children, .. } = &blocks[0] else {
        panic!()
    };
    // RawHtml contributes its source verbatim to the flattened text.
    assert_eq!(plain_text(children), "a b c d e g i<br>");
}

// ----- issue #5: math spans -----

fn paragraph_inlines(src: &str) -> Vec<Inline> {
    let blocks = parse(src);
    let Block::Paragraph { children, .. } = &blocks[0] else {
        panic!("expected a paragraph, got {blocks:?}")
    };
    children.clone()
}

#[test]
fn dollar_amounts_stay_literal() {
    let inlines = paragraph_inlines("It costs $5 and $10 total.\n");
    assert!(!inlines.iter().any(|i| matches!(i, Inline::Math(_))));
    // The paragraph-terminating newline is not part of the runs.
    assert_eq!(plain_text(&inlines), "It costs $5 and $10 total.");
}

#[test]
fn inline_math_span_is_split_out() {
    let inlines = paragraph_inlines(r"Euler: $e^{i\pi}+1=0$ ok");
    assert_eq!(
        inlines,
        vec![
            Inline::Text("Euler: ".into()),
            Inline::Math(r"e^{i\pi}+1=0".into()),
            Inline::Text(" ok".into()),
        ]
    );
}

#[test]
fn multiple_inline_spans_in_one_paragraph() {
    let inlines = paragraph_inlines("$a$ and $b$\n");
    assert_eq!(
        inlines,
        vec![
            Inline::Math("a".into()),
            Inline::Text(" and ".into()),
            Inline::Math("b".into()),
        ]
    );
}

#[test]
fn inline_math_guards_keep_prose_literal() {
    // Opening `$` followed by space.
    assert!(!paragraph_inlines("$ x$ and more\n")
        .iter()
        .any(|i| matches!(i, Inline::Math(_))));
    // Closing `$` followed by a digit (currency).
    assert!(!paragraph_inlines("cost $5$5 total\n")
        .iter()
        .any(|i| matches!(i, Inline::Math(_))));
    // Unclosed span.
    assert!(!paragraph_inlines("a $b c\n")
        .iter()
        .any(|i| matches!(i, Inline::Math(_))));
    // `$$` display delimiters stay literal inside prose.
    assert!(!paragraph_inlines("see $$x$$ above\n")
        .iter()
        .any(|i| matches!(i, Inline::Math(_))));
}

#[test]
fn code_spans_are_never_math() {
    let inlines = paragraph_inlines("`$x$` code\n");
    assert!(!inlines.iter().any(|i| matches!(i, Inline::Math(_))));
    assert!(inlines
        .iter()
        .any(|i| matches!(i, Inline::Code(c) if c == "$x$")));
}

#[test]
fn display_math_paragraph() {
    let blocks = parse("$$\nx^2 + \\frac{1}{2}\n$$\n");
    assert_eq!(blocks.len(), 1);
    let Block::MathBlock { text, range } = &blocks[0] else {
        panic!("expected a math block")
    };
    assert_eq!(text, r"x^2 + \frac{1}{2}");
    assert_eq!(range.start, 0);
    assert!(range.end <= 24);
}

#[test]
fn display_math_single_line() {
    let blocks = parse("$$x^2$$\n");
    let Block::MathBlock { text, .. } = &blocks[0] else {
        panic!("expected a math block")
    };
    assert_eq!(text, "x^2");
}

#[test]
fn display_delimiters_with_words_stay_paragraph() {
    let blocks = parse("See $$x$$ above.\n");
    assert!(matches!(blocks[0], Block::Paragraph { .. }));
}

#[test]
fn math_in_headings_and_table_cells() {
    let blocks = parse("# Euler $e^{i\\pi}$\n");
    let Block::Heading { children, .. } = &blocks[0] else {
        panic!("expected a heading")
    };
    assert!(children
        .iter()
        .any(|c| matches!(c, Inline::Math(t) if t == r"e^{i\pi}")));

    let blocks = parse("| a | b |\n| --- | --- |\n| $x$ | y |\n");
    let Block::Table { rows, .. } = &blocks[0] else {
        panic!("expected a table")
    };
    let cell = &rows[1].cells[0];
    assert!(cell
        .inlines
        .iter()
        .any(|c| matches!(c, Inline::Math(t) if t == "x")));
}
