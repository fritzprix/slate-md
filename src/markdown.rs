//! CommonMark/GFM parsing for slate-md (issue #2).
//!
//! A pure, gpui-free document model on top of `pulldown-cmark` 0.13:
//! [`parse`] turns Markdown source into a [`Block`] tree in which every
//! block carries the **source byte range** it was parsed from, so later
//! issues can map rendered output back to the buffer (scroll sync, find,
//! outline) without re-lexing.
//!
//! GFM surface enabled here (design doc §5.3): tables, strikethrough and
//! task lists on top of the CommonMark core. Blockquote alert kinds
//! (`> [!NOTE]`), footnotes, definition lists, metadata blocks, math and
//! super/subscript stay off — they are not part of the issue #2 scope and
//! their events are skipped defensively if they ever appear.
//!
//! The event stream from `pulldown-cmark` is balanced (`Start`/`End`), so
//! the conversion below is a small recursive descent over the collected
//! `(Event, Range<usize>)` pairs; ranges come from the same iterator, which
//! is what guarantees the byte-range invariants asserted in the tests.

use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

/// Cell alignment as reported by a GFM table's delimiter row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    /// No explicit alignment (`---`).
    #[default]
    None,
    Left,
    Center,
    Right,
}

impl From<Alignment> for Align {
    fn from(value: Alignment) -> Self {
        match value {
            Alignment::None => Align::None,
            Alignment::Left => Align::Left,
            Alignment::Center => Align::Center,
            Alignment::Right => Align::Right,
        }
    }
}

/// An inline-level run inside a paragraph, heading, table cell, or link.
#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    /// Plain text, verbatim from the source (whitespace included).
    Text(String),
    /// An inline code span (backticks); newlines inside are preserved.
    Code(String),
    /// An inline `$ … $` math span (issue #5); the content is the raw
    /// LaTeX between the delimiters.
    Math(String),
    /// A soft line break inside a paragraph (renders as a space or wrap).
    SoftBreak,
    /// A hard line break (two trailing spaces or a backslash).
    HardBreak,
    /// `*emphasis*` / `_emphasis_`.
    Emphasis(Vec<Inline>),
    /// `**strong**` / `__strong__`.
    Strong(Vec<Inline>),
    /// `~~strikethrough~~` (GFM).
    Strikethrough(Vec<Inline>),
    /// `[label](dest "title")` or a reference link; `children` is the label.
    Link {
        /// Resolved destination URL (reference links resolved too).
        dest: String,
        /// The link label runs.
        children: Vec<Inline>,
    },
    /// `![alt](dest)`; `alt` is flattened to plain text for display.
    Image {
        /// Resolved destination URL.
        dest: String,
        /// The alt text, flattened (images never nest blocks).
        alt: String,
    },
    /// Raw inline HTML (`<b>`, comments, autolinks-as-HTML). Rendered as
    /// dimmed source text in v1; a sanitizer/renderer is out of scope.
    RawHtml(String),
}

/// One table cell: inline runs plus (defensively) any block content the
/// parser wrapped inside the cell.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TableCell {
    /// Inline runs directly inside the cell (the normal GFM case).
    pub inlines: Vec<Inline>,
    /// Block content, if the cell turned out to wrap blocks.
    pub blocks: Vec<Block>,
    /// Source byte range of the cell.
    pub range: Range<usize>,
}

/// One list item; `task` is `Some(checked)` when the item started with a
/// GFM task-list marker (`- [ ]` / `- [x]`).
#[derive(Debug, Clone, PartialEq)]
pub struct ListItem {
    /// Task-list checkbox state, if any.
    pub task: Option<bool>,
    /// The item's content blocks (paragraphs, nested lists, ...).
    pub blocks: Vec<Block>,
    /// Source byte range of the whole item.
    pub range: Range<usize>,
}

/// A block-level node. Every variant carries the source byte range of the
/// *whole* block (from the opening event to the closing event inclusive).
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// A paragraph; `children` are its inline runs.
    Paragraph {
        children: Vec<Inline>,
        range: Range<usize>,
    },
    /// An ATX or setext heading, level 1..=6.
    Heading {
        level: u32,
        children: Vec<Inline>,
        range: Range<usize>,
    },
    /// A fenced or indented code block. `info` is the fenced info string
    /// (language hint), `None` for indented blocks; `text` is the raw
    /// content without the trailing newline.
    CodeBlock {
        info: Option<String>,
        text: String,
        range: Range<usize>,
    },
    /// A blockquote; `children` are the nested blocks (quotes nest).
    BlockQuote { children: Vec<Block>, range: Range<usize> },
    /// A list. `start` is the first number of an ordered list (`None` for
    /// unordered); `items` keep source order.
    List {
        ordered: bool,
        start: Option<u64>,
        items: Vec<ListItem>,
        range: Range<usize>,
    },
    /// A GFM table. `aligns` come from the delimiter row; the first entry
    /// of `rows` with `header == true` is the header row; body rows
    /// follow in source order.
    Table {
        aligns: Vec<Align>,
        rows: Vec<TableRow>,
        range: Range<usize>,
    },
    /// A thematic break (`---`, `***`, `___`).
    Rule { range: Range<usize> },
    /// A raw HTML block, kept verbatim (v1 renders it as dimmed source).
    HtmlBlock { text: String, range: Range<usize> },
    /// A `$$ … $$` display-math paragraph (issue #5); `text` is the raw
    /// LaTeX inside the delimiters.
    MathBlock { text: String, range: Range<usize> },
}

/// One rendered table row.
#[derive(Debug, Clone, PartialEq)]
pub struct TableRow {
    /// `true` for the header row (between `TableHead` markers).
    pub header: bool,
    /// Cells in source order.
    pub cells: Vec<TableCell>,
}

impl Block {
    /// The source byte range of this block. Issue #10 uses it to splice
    /// an inline-edited block back into the buffer; later issues map
    /// rendered output to the source (scroll sync, find, outline).
    pub fn range(&self) -> &Range<usize> {
        match self {
            Block::Paragraph { range, .. }
            | Block::Heading { range, .. }
            | Block::CodeBlock { range, .. }
            | Block::BlockQuote { range, .. }
            | Block::List { range, .. }
            | Block::Table { range, .. }
            | Block::Rule { range }
            | Block::HtmlBlock { range, .. }
            | Block::MathBlock { range, .. } => range,
        }
    }
}

/// Flattens inline runs to their plain text (link labels, image alt,
/// tests). Code spans contribute their content verbatim.
pub fn plain_text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(text) | Inline::Code(text) | Inline::Math(text) => {
                out.push_str(text)
            }
            Inline::SoftBreak | Inline::HardBreak => out.push('\n'),
            Inline::Emphasis(children)
            | Inline::Strong(children)
            | Inline::Strikethrough(children) => {
                out.push_str(&plain_text(children));
            }
            Inline::Link { children, .. } => out.push_str(&plain_text(children)),
            Inline::Image { alt, .. } => out.push_str(alt),
            Inline::RawHtml(html) => out.push_str(html),
        }
    }
    out
}

/// Issue #5: the inner text of `flat` when it is exactly one
/// `$$ … $$` display-math span, else `None`. The delimiters must hug
/// the trimmed text (no surrounding words), the content must be
/// non-empty, and it must not contain a nested `$$`.
fn display_math_inner(flat: &str) -> Option<&str> {
    let trimmed = flat.trim();
    let inner = trimmed.strip_prefix("$$")?.strip_suffix("$$")?;
    if inner.trim().is_empty() || inner.contains("$$") {
        return None;
    }
    Some(inner.trim())
}

/// Issue #5: push a raw text chunk, splitting out `$ … $` inline math
/// spans. Plain runs merge with a preceding text run (the flex-chip
/// rule); a math span always ends the previous text run.
fn push_text_with_math(chunk: &str, out: &mut Vec<Inline>) {
    let mut from = 0;
    while let Some((open, close)) = find_math_span(chunk, from) {
        push_text_merge(&chunk[from..open], out);
        out.push(Inline::Math(chunk[open + 1..close].to_string()));
        from = close + 1;
    }
    push_text_merge(&chunk[from..], out);
}

fn push_text_merge(text: &str, out: &mut Vec<Inline>) {
    if text.is_empty() {
        return;
    }
    match out.last_mut() {
        Some(Inline::Text(last)) => last.push_str(text),
        _ => out.push(Inline::Text(text.to_string())),
    }
}

/// Issue #5: locate the next `$ … $` inline math span at or after
/// `from`, as byte indices of the two `$` characters. A span opens
/// with `$` followed by a non-space, non-`$` character and closes at
/// the *first* later `$` that is preceded by a non-space and not
/// followed by a digit or `$` — the guard that keeps `$5 and $10`
/// prose literal. `$` pairs never nest: if the first closing
/// candidate fails the guard, this opening is invalid and the scan
/// resumes at the next byte.
fn find_math_span(chunk: &str, from: usize) -> Option<(usize, usize)> {
    let bytes = chunk.as_bytes();
    let mut i = from;
    while i < bytes.len() {
        if bytes[i] != b'$' {
            i += 1;
            continue;
        }
        // Opening guard: the next character must exist and not be
        // space or `$` (the latter keeps `$$` display delimiters
        // literal for the paragraph-level check).
        let Some(next) = bytes.get(i + 1).copied() else {
            i += 1;
            continue;
        };
        if next.is_ascii_whitespace() || next == b'$' {
            i += 1;
            continue;
        }
        // Closing scan: the first `$` after the opening decides.
        let mut j = i + 2;
        let mut found = None;
        while j < bytes.len() {
            if bytes[j] == b'$' {
                let prev = bytes[j - 1];
                let after_ok = !bytes
                    .get(j + 1)
                    .is_some_and(|c| c.is_ascii_digit() || *c == b'$');
                if !prev.is_ascii_whitespace() && prev != b'$' && after_ok {
                    found = Some((i, j));
                }
                break;
            }
            j += 1;
        }
        if let Some(span) = found {
            return Some(span);
        }
        i += 1;
    }
    None
}

/// Parses Markdown source into the block model (issue #2).
///
/// Enabled GFM features: tables, strikethrough, task lists. Every block
/// carries its source byte range; the ranges are guaranteed to satisfy:
///
/// - `0 <= range.start <= range.end <= src.len()` for every block,
/// - top-level blocks appear in source order with non-overlapping ranges,
/// - nested ranges (quote contents, list items, cells) lie inside their
///   parent's range.
pub fn parse(src: &str) -> Vec<Block> {
    let mut options = Options::empty();
    options.insert(
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS,
    );
    let parser = Parser::new_ext(src, options);
    let events: Vec<(Event, Range<usize>)> = parser.into_offset_iter().collect();

    let mut pos = 0usize;
    let mut out = Vec::new();
    parse_blocks(&events, &mut pos, None, &mut out);
    out
}

/// Parses a sequence of blocks until `stop` (the matching `End` event is
/// left unconsumed for the caller) or the end of the event list.
fn parse_blocks(
    evts: &[(Event, Range<usize>)],
    pos: &mut usize,
    stop: Option<TagEnd>,
    out: &mut Vec<Block>,
) {
    while *pos < evts.len() {
        if let Some(stop) = stop {
            if matches!(&evts[*pos].0, Event::End(end) if end_same_kind(end, &stop)) {
                return;
            }
        }
        match &evts[*pos].0 {
            Event::Start(Tag::Paragraph) => {
                let start = evts[*pos].1.start;
                *pos += 1;
                let mut children = Vec::new();
                parse_inlines(evts, pos, Some(TagEnd::Paragraph), &mut children);
                let end = consume_end(evts, pos, &TagEnd::Paragraph);
                // Issue #5: a paragraph whose whole text is one
                // `$$ … $$` span is display math, not prose. The inline
                // splitter below deliberately leaves `$$` literal (an
                // opening `$` may not be followed by `$`), so the
                // delimiters are still visible in the flattened text.
                let flat = plain_text(&children);
                if let Some(math) = display_math_inner(&flat) {
                    out.push(Block::MathBlock {
                        text: math.to_string(),
                        range: start..end,
                    });
                } else {
                    out.push(Block::Paragraph {
                        children,
                        range: start..end,
                    });
                }
            }
            Event::Start(Tag::Heading { level, .. }) => {
                let start = evts[*pos].1.start;
                let heading_level = *level;
                let level = heading_level as u32;
                *pos += 1;
                let mut children = Vec::new();
                parse_inlines(
                    evts,
                    pos,
                    Some(TagEnd::Heading(heading_level)),
                    &mut children,
                );
                let end = consume_end(evts, pos, &TagEnd::Heading(heading_level));
                out.push(Block::Heading {
                    level,
                    children,
                    range: start..end,
                });
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                let start = evts[*pos].1.start;
                let info = match kind {
                    CodeBlockKind::Fenced(lang) => Some(lang.to_string()),
                    CodeBlockKind::Indented => None,
                };
                *pos += 1;
                let mut text = String::new();
                let mut end = start;
                while *pos < evts.len() {
                    match &evts[*pos].0 {
                        Event::Text(chunk) => {
                            text.push_str(chunk);
                            *pos += 1;
                        }
                        Event::Code(chunk) => {
                            // Defensive: code spans never appear here, but
                            // keep the content instead of dropping it.
                            text.push_str(chunk);
                            *pos += 1;
                        }
                        Event::End(TagEnd::CodeBlock) => {
                            end = evts[*pos].1.end;
                            *pos += 1;
                            break;
                        }
                        _ => *pos += 1,
                    }
                }
                // The parser includes the final newline of the block in the
                // content; rendering re-adds layout, so trim exactly one.
                if text.ends_with('\n') {
                    text.pop();
                }
                out.push(Block::CodeBlock {
                    info,
                    text,
                    range: start..end,
                });
            }
            Event::Start(Tag::BlockQuote(_)) => {
                let start = evts[*pos].1.start;
                *pos += 1;
                let mut children = Vec::new();
                parse_blocks(evts, pos, Some(TagEnd::BlockQuote(None)), &mut children);
                let end = consume_end(evts, pos, &TagEnd::BlockQuote(None));
                out.push(Block::BlockQuote {
                    children,
                    range: start..end,
                });
            }
            Event::Start(Tag::List(start_num)) => {
                let start = evts[*pos].1.start;
                let ordered = start_num.is_some();
                *pos += 1;
                let mut items = Vec::new();
                let mut end = start;
                while *pos < evts.len() {
                    match &evts[*pos].0 {
                        Event::Start(Tag::Item) => {
                            let item_start = evts[*pos].1.start;
                            *pos += 1;
                            let mut task = None;
                            let mut blocks = Vec::new();
                            // Task markers arrive directly inside the item,
                            // before its content. Tight items carry raw
                            // inline events (no `Paragraph` wrapper), so
                            // inline runs are synthesized into paragraphs
                            // here; block constructs go to `parse_blocks`.
                            while *pos < evts.len() {
                                if matches!(&evts[*pos].0, Event::End(TagEnd::Item)) {
                                    break;
                                }
                                if let Event::TaskListMarker(checked) = &evts[*pos].0 {
                                    task = Some(*checked);
                                    *pos += 1;
                                    continue;
                                }
                                if is_block_start(&evts[*pos].0) {
                                    parse_blocks(evts, pos, Some(TagEnd::Item), &mut blocks);
                                    continue;
                                }
                                let run_start = evts[*pos].1.start;
                                let mut run = Vec::new();
                                parse_inlines(evts, pos, Some(TagEnd::Item), &mut run);
                                let run_end = evts[*pos - 1].1.end;
                                if !run.is_empty() {
                                    blocks.push(Block::Paragraph {
                                        children: run,
                                        range: run_start..run_end,
                                    });
                                }
                            }
                            let item_end = consume_end(evts, pos, &TagEnd::Item);
                            items.push(ListItem {
                                task,
                                blocks,
                                range: item_start..item_end,
                            });
                        }
                        Event::End(TagEnd::List(_)) => {
                            end = evts[*pos].1.end;
                            *pos += 1;
                            break;
                        }
                        _ => *pos += 1,
                    }
                }
                out.push(Block::List {
                    ordered,
                    start: *start_num,
                    items,
                    range: start..end,
                });
            }
            Event::Start(Tag::Table(aligns)) => {
                let start = evts[*pos].1.start;
                let aligns: Vec<Align> = aligns.iter().copied().map(Align::from).collect();
                *pos += 1;
                let mut rows: Vec<TableRow> = Vec::new();
                let mut header_cells: Vec<TableCell> = Vec::new();
                let mut in_head = false;
                let mut end = start;
                while *pos < evts.len() {
                    match &evts[*pos].0 {
                        Event::Start(Tag::TableHead) => {
                            in_head = true;
                            *pos += 1;
                        }
                        Event::End(TagEnd::TableHead) => {
                            in_head = false;
                            // 0.13 emits header cells directly under
                            // `TableHead` (no `TableRow` wrapper), while
                            // body rows arrive wrapped — collect both.
                            rows.push(TableRow {
                                header: true,
                                cells: std::mem::take(&mut header_cells),
                            });
                            *pos += 1;
                        }
                        Event::Start(Tag::TableCell) if in_head => {
                            let cell_start = evts[*pos].1.start;
                            *pos += 1;
                            let cell = parse_cell(evts, pos, cell_start);
                            header_cells.push(cell);
                        }
                        Event::Start(Tag::TableRow) => {
                            *pos += 1;
                            let mut cells = Vec::new();
                            while *pos < evts.len()
                                && !matches!(&evts[*pos].0, Event::End(TagEnd::TableRow))
                            {
                                if let Event::Start(Tag::TableCell) = &evts[*pos].0 {
                                    let cell_start = evts[*pos].1.start;
                                    *pos += 1;
                                    let cell = parse_cell(evts, pos, cell_start);
                                    cells.push(cell);
                                } else {
                                    *pos += 1;
                                }
                            }
                            consume_end(evts, pos, &TagEnd::TableRow);
                            rows.push(TableRow {
                                header: in_head,
                                cells,
                            });
                        }
                        Event::End(TagEnd::Table) => {
                            end = evts[*pos].1.end;
                            *pos += 1;
                            break;
                        }
                        _ => *pos += 1,
                    }
                }
                out.push(Block::Table {
                    aligns,
                    rows,
                    range: start..end,
                });
            }
            Event::Start(Tag::HtmlBlock) => {
                let start = evts[*pos].1.start;
                *pos += 1;
                let mut text = String::new();
                while *pos < evts.len() && !matches!(&evts[*pos].0, Event::End(TagEnd::HtmlBlock))
                {
                    // HTML block content arrives as `Event::Html` lines
                    // (each including its trailing newline); `Text` is
                    // collected defensively.
                    match &evts[*pos].0 {
                        Event::Text(chunk) | Event::Html(chunk) => text.push_str(chunk),
                        _ => {}
                    }
                    *pos += 1;
                }
                let end = consume_end(evts, pos, &TagEnd::HtmlBlock);
                if text.ends_with('\n') {
                    text.pop();
                }
                out.push(Block::HtmlBlock { text, range: start..end });
            }
            Event::Rule => {
                let range = evts[*pos].1.clone();
                *pos += 1;
                out.push(Block::Rule { range });
            }
            // Stray inlines outside any block, or constructs outside the
            // enabled feature set (footnotes, definition lists, math, ...):
            // skip defensively rather than panic or mis-nest.
            _ => *pos += 1,
        }
    }
}

/// Parses one table cell (the cursor sits just after `Start(TableCell)`).
/// Cells normally contain inline runs only; block wrappers are collected
/// into [`TableCell::blocks`] defensively.
fn parse_cell(
    evts: &[(Event, Range<usize>)],
    pos: &mut usize,
    cell_start: usize,
) -> TableCell {
    let mut inlines = Vec::new();
    let mut blocks = Vec::new();
    while *pos < evts.len() && !matches!(&evts[*pos].0, Event::End(TagEnd::TableCell)) {
        match &evts[*pos].0 {
            Event::Start(Tag::Paragraph)
            | Event::Start(Tag::Heading { .. })
            | Event::Start(Tag::CodeBlock(_))
            | Event::Start(Tag::List(_)) => {
                parse_blocks(evts, pos, Some(TagEnd::TableCell), &mut blocks);
            }
            _ => {
                parse_inlines(evts, pos, Some(TagEnd::TableCell), &mut inlines);
            }
        }
    }
    let cell_end = consume_end(evts, pos, &TagEnd::TableCell);
    TableCell {
        inlines,
        blocks,
        range: cell_start..cell_end,
    }
}

/// Parses inline runs until `stop` (left unconsumed) or the end.
fn parse_inlines(
    evts: &[(Event, Range<usize>)],
    pos: &mut usize,
    stop: Option<TagEnd>,
    out: &mut Vec<Inline>,
) {
    while *pos < evts.len() {
        if let Some(stop) = stop {
            if matches!(&evts[*pos].0, Event::End(end) if end_same_kind(end, &stop)) {
                return;
            }
        }
        // A block-level construct ends the inline run (tight list items
        // interleave raw inlines with nested blocks): leave it to the
        // block scanner instead of skipping it.
        if is_block_start(&evts[*pos].0) {
            return;
        }
        match &evts[*pos].0 {
            Event::Text(chunk) => {
                // Issue #5: split `$ … $` math spans out of the chunk;
                // the remaining plain runs still merge so each flex
                // chip holds one contiguous span (boundary whitespace
                // stays intact).
                push_text_with_math(chunk, out);
                *pos += 1;
            }
            Event::Code(chunk) => {
                out.push(Inline::Code(chunk.to_string()));
                *pos += 1;
            }
            Event::SoftBreak => {
                out.push(Inline::SoftBreak);
                *pos += 1;
            }
            Event::HardBreak => {
                out.push(Inline::HardBreak);
                *pos += 1;
            }
            Event::Start(Tag::Emphasis) => {
                *pos += 1;
                let mut children = Vec::new();
                parse_inlines(evts, pos, Some(TagEnd::Emphasis), &mut children);
                consume_end(evts, pos, &TagEnd::Emphasis);
                out.push(Inline::Emphasis(children));
            }
            Event::Start(Tag::Strong) => {
                *pos += 1;
                let mut children = Vec::new();
                parse_inlines(evts, pos, Some(TagEnd::Strong), &mut children);
                consume_end(evts, pos, &TagEnd::Strong);
                out.push(Inline::Strong(children));
            }
            Event::Start(Tag::Strikethrough) => {
                *pos += 1;
                let mut children = Vec::new();
                parse_inlines(evts, pos, Some(TagEnd::Strikethrough), &mut children);
                consume_end(evts, pos, &TagEnd::Strikethrough);
                out.push(Inline::Strikethrough(children));
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                let dest = dest_url.to_string();
                *pos += 1;
                let mut children = Vec::new();
                parse_inlines(evts, pos, Some(TagEnd::Link), &mut children);
                consume_end(evts, pos, &TagEnd::Link);
                out.push(Inline::Link { dest, children });
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                let dest = dest_url.to_string();
                *pos += 1;
                let mut children = Vec::new();
                parse_inlines(evts, pos, Some(TagEnd::Image), &mut children);
                consume_end(evts, pos, &TagEnd::Image);
                out.push(Inline::Image {
                    dest,
                    alt: plain_text(&children),
                });
            }
            Event::Html(chunk) | Event::InlineHtml(chunk) => {
                out.push(Inline::RawHtml(chunk.to_string()));
                *pos += 1;
            }
            // Footnote references and other disabled constructs: skip.
            _ => *pos += 1,
        }
    }
}

/// Consumes the expected `End` event at the cursor (skipping anything
/// unexpected) and returns its end offset; on a malformed stream the
/// cursor's current end is used instead.
fn consume_end(
    evts: &[(Event, Range<usize>)],
    pos: &mut usize,
    expected: &TagEnd,
) -> usize {
    while *pos < evts.len() {
        if let Event::End(end) = &evts[*pos].0 {
            if end_same_kind(end, expected) {
                let end_offset = evts[*pos].1.end;
                *pos += 1;
                return end_offset;
            }
        }
        *pos += 1;
    }
    evts.last().map_or(0, |(_, range)| range.end)
}

/// Kind equality for `TagEnd`, ignoring payloads (`BlockQuote(None)` vs
/// `BlockQuote(Some(Note))`, heading levels, ordered-list flags). A free
/// function because inherent impls on foreign types are not allowed;
/// discriminant comparison keeps it exhaustive across all variants.
fn end_same_kind(a: &TagEnd, b: &TagEnd) -> bool {
    std::mem::discriminant(a) == std::mem::discriminant(b)
}

/// Whether `event` opens a *block*-level construct. List items in tight
/// lists carry raw inline events (no `Paragraph` wrapper), so the item
/// scanner uses this to tell "inline run to synthesize a paragraph from"
/// apart from "block to hand to [`parse_blocks`]".
fn is_block_start(event: &Event) -> bool {
    use Tag::*;
    matches!(
        event,
        Event::Start(
            Paragraph
                | Heading { .. }
                | CodeBlock(_)
                | BlockQuote(_)
                | List(_)
                | Table(_)
                | TableHead
                | TableRow
                | TableCell
                | HtmlBlock
                | FootnoteDefinition(_)
                | DefinitionList
                | DefinitionListTitle
                | DefinitionListDefinition
        ) | Event::Rule
    )
}

#[cfg(test)]
mod tests {
    use super::*;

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
}