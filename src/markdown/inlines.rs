use pulldown_cmark::{Event, Tag, TagEnd};
use std::ops::Range;

use super::*;

use super::blocks::{consume_end, end_same_kind, is_block_start};
use super::math::push_text_with_math;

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

pub(crate) fn push_text_merge(text: &str, out: &mut Vec<Inline>) {
    if text.is_empty() {
        return;
    }
    match out.last_mut() {
        Some(Inline::Text(last)) => last.push_str(text),
        _ => out.push(Inline::Text(text.to_string())),
    }
}

/// Parses inline runs until `stop` (left unconsumed) or the end.
pub(crate) fn parse_inlines(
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
