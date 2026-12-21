use pulldown_cmark::{CodeBlockKind, Event, Tag, TagEnd};
use std::ops::Range;

use super::*;

use super::inlines::{parse_inlines, plain_text};
use super::math::display_math_inner;

/// Parses a sequence of blocks until `stop` (the matching `End` event is
/// left unconsumed for the caller) or the end of the event list.
pub(crate) fn parse_blocks(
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
pub(crate) fn parse_cell(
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

/// Consumes the expected `End` event at the cursor (skipping anything
/// unexpected) and returns its end offset; on a malformed stream the
/// cursor's current end is used instead.
pub(crate) fn consume_end(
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
pub(crate) fn end_same_kind(a: &TagEnd, b: &TagEnd) -> bool {
    std::mem::discriminant(a) == std::mem::discriminant(b)
}

/// Whether `event` opens a *block*-level construct. List items in tight
/// lists carry raw inline events (no `Paragraph` wrapper), so the item
/// scanner uses this to tell "inline run to synthesize a paragraph from"
/// apart from "block to hand to [`parse_blocks`]".
pub(crate) fn is_block_start(event: &Event) -> bool {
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
