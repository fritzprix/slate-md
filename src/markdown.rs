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

use pulldown_cmark::{Alignment, Event, Options, Parser};
use std::ops::Range;

mod blocks;
mod inlines;
mod math;
#[cfg(test)]
mod tests;

use blocks::parse_blocks;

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
