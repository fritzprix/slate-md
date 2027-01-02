//! Issue #258: pure-logic support for the virtualized preview list.
//!
//! Opening a large document (hundreds of KB, thousands of blocks) used
//! to parse on the main thread and hand the whole block tree to one
//! scrollable column, so every frame laid out every block and the UI
//! froze until the first paint. The preview panes now render through a
//! [`gpui::List`], which measures and lays out only the viewport (plus
//! an overdraw band). This module holds the three pure pieces that
//! wiring needs — none of it touches gpui state:
//!
//! - [`LARGE_PARSE_THRESHOLD`]: the buffer size above which a fresh
//!   parse moves off the main thread (the preview keeps showing the
//!   stale tree plus a quiet loading chip until it lands);
//! - [`estimate_block_height`] / [`estimate_mean_height`]: a heuristic
//!   per-block height from the block's source range, used to seed the
//!   list's uniform size hints so the scrollbar thumb and far-item
//!   scroll targets are right from the first frame;
//! - [`heading_item_map`]: heading anchor id → top-level block index,
//!   walking the tree in exactly the order the heading renderer
//!   assigns its deduplicated ids, so a `#fragment` click can scroll
//!   the list to a heading that is not rendered this frame.

use std::collections::HashMap;

use crate::link_routing::AnchorIds;
use crate::markdown::Block;

/// Issue #258: buffer size (bytes) above which a fresh parse runs on a
/// background thread instead of the main one. Small documents stay
/// synchronous — a sub-64 KiB buffer parses in well under a frame, and
/// keeping them sync preserves the instant-update behavior the typing
/// tests and the debounce window depend on.
pub(crate) const LARGE_PARSE_THRESHOLD: usize = 64 * 1024;

/// Issue #258: paragraph bottom margin mirrored from the renderer's
/// [`crate::markdown_render::PARA_MB`] (kept as a local constant so the
/// estimator stays a pure function without reaching into the render
/// module's private constants).
const PARA_MB_EST: f32 = 20.0;

/// Issue #258: approximate wrapped line count of a block's source —
/// its hard line count, floored by the character count over an assumed
/// characters-per-line. The estimator does not know the column width
/// (it runs before layout), so a single 10 KB source line still gets
/// a tall hint; this is a heuristic band for the size hints, not a
/// measurement.
const CHARS_PER_LINE_EST: f32 = 60.0;

fn effective_lines(source: &str) -> f32 {
    let hard = source.lines().count().max(1) as f32;
    let chars = source.trim_end().chars().count() as f32;
    hard.max((chars / CHARS_PER_LINE_EST).ceil())
}

/// Issue #258: approximate rendered height of one top-level block, in
/// pixels, for the list's uniform size hints. The estimate only needs
/// to be close enough that the scrollbar thumb and `scroll_to` targets
/// are plausible before the real layout runs — every visible block is
/// measured exactly by the list itself. `line_px` is the theme's
/// resolved body line height; `text` is the parse source the block's
/// byte range points into.
pub(crate) fn estimate_block_height(text: &str, block: &Block, line_px: f32) -> f32 {
    let range = block.range();
    let source = text.get(range.clone()).unwrap_or("");
    match block {
        Block::Paragraph { .. } => effective_lines(source) * line_px + PARA_MB_EST,
        Block::Heading { level, .. } => {
            // The renderer's size ladder × its 1.3 line height, plus
            // the ladder's top/bottom margins (unscaled — the hint does
            // not need theme-exact accuracy).
            let (size, margins) = match level {
                1 => (30.0, 18.0),
                2 => (22.0, 46.0),
                3 => (18.0, 34.0),
                4 => (16.0, 28.0),
                5 => (14.0, 24.0),
                _ => (13.0, 22.0),
            };
            size * 1.3 + margins
        }
        Block::CodeBlock { text: code, .. } => {
            let code_lines = code.lines().count().max(1) as f32;
            // Monospace runs sit below the body line height; the chrome
            // adds padding, border and margin.
            code_lines * line_px * 0.72 + 50.0
        }
        Block::BlockQuote { children, .. } => {
            let inner: f32 = children
                .iter()
                .map(|child| estimate_block_height(text, child, line_px))
                .sum();
            inner + 8.0
        }
        Block::List { items, .. } => {
            let inner: f32 = items
                .iter()
                .map(|item| {
                    item.blocks
                        .iter()
                        .map(|child| estimate_block_height(text, child, line_px))
                        .sum::<f32>()
                })
                .sum();
            inner + 8.0
        }
        Block::Table { rows, .. } => rows.len() as f32 * (line_px + 8.0) + 24.0,
        Block::Rule { .. } => 25.0,
        Block::HtmlBlock { .. } => effective_lines(source) * 20.0 + PARA_MB_EST,
        Block::MathBlock { .. } => {
            // The rendered formula's height tracks its complexity more
            // than wrapping; the hard source-line count is the hint's
            // only cheap proxy.
            let lines = source.lines().count().max(1) as f32;
            lines * line_px + 60.0
        }
    }
}

/// Issue #258: the mean per-block estimate over `blocks` — the uniform
/// size hint the list is reset with when its item count changes, so the
/// scrollbar is correctly sized from the first frame. Clamped to a
/// sane band: an empty document or a degenerate block still yields a
/// usable hint, and no single pathological block can skew the thumb.
pub(crate) fn estimate_mean_height(text: &str, blocks: &[Block], line_px: f32) -> f32 {
    if blocks.is_empty() {
        return line_px.max(1.0);
    }
    let total: f32 = blocks
        .iter()
        .map(|block| estimate_block_height(text, block, line_px))
        .sum();
    (total / blocks.len() as f32).clamp(8.0, 4000.0)
}

/// Issue #258: heading anchor id → the **top-level** block index the
/// heading lives in, for the virtualized list's `scroll_to`. The walk
/// mirrors the heading renderer's registration order exactly — top-level
/// order, blockquote and list items recursed in place, ids assigned from
/// a fresh [`AnchorIds`] with the same dedup suffixes — so the map's
/// keys match the ids the renderer hands out for the same document.
/// Nested headings map to their containing top-level block (the list
/// item that renders them).
pub(crate) fn heading_item_map(blocks: &[Block]) -> HashMap<String, usize> {
    let mut map = HashMap::new();
    let mut ids = AnchorIds::new();
    for (ix, block) in blocks.iter().enumerate() {
        walk(block, ix, &mut ids, &mut map);
    }
    map
}

/// One arm of [`heading_item_map`]'s recursion: a heading registers its
/// id at the containing top-level index; containers recurse in place.
fn walk(
    block: &Block,
    top_ix: usize,
    ids: &mut AnchorIds,
    map: &mut HashMap<String, usize>,
) {
    match block {
        Block::Heading { children, .. } => {
            let id = ids.assign(&crate::link_routing::inline_text(children));
            // `assign` already deduplicates (intro, intro-1, …), so a
            // repeated heading text yields distinct ids; the map keeps
            // the first occurrence of any colliding key regardless.
            map.entry(id).or_insert(top_ix);
        }
        Block::BlockQuote { children, .. } => {
            for child in children {
                walk(child, top_ix, ids, map);
            }
        }
        Block::List { items, .. } => {
            for item in items {
                for child in &item.blocks {
                    walk(child, top_ix, ids, map);
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown;

    /// The estimator must grow with content and account for block type
    /// chrome — it seeds the list's size hints, so a flat estimate
    /// would misplace the scrollbar thumb and far-item scroll targets.
    #[test]
    fn estimate_grows_with_content_and_type() {
        let line_px = 29.6_f32;
        let short = markdown::parse("one line\n");
        let long = markdown::parse(&"word ".repeat(200));
        let short_h = estimate_block_height("one line\n", &short[0], line_px);
        let long_h = estimate_block_height(&"word ".repeat(200), &long[0], line_px);
        assert!(
            long_h > short_h,
            "a longer paragraph must estimate taller ({long_h} vs {short_h})"
        );
        assert!(short_h > 0.0, "estimates must be positive");

        let code = markdown::parse("```rust\nfn main() {}\n```\n");
        let code_h = estimate_block_height("```rust\nfn main() {}\n```\n", &code[0], line_px);
        assert!(
            code_h > line_px,
            "a code block must include its chrome (got {code_h})"
        );

        let heading = markdown::parse("# Title\n");
        let heading_h = estimate_block_height("# Title\n", &heading[0], line_px);
        assert!(
            heading_h > 30.0,
            "an h1 must exceed a single body line (got {heading_h})"
        );
    }

    /// The mean estimate is the per-block mean, clamped; the empty case
    /// still yields a usable hint.
    #[test]
    fn estimate_mean_is_sane() {
        let blocks = markdown::parse("a\n\nb\n\n```txt\nc\n```\n");
        let mean = estimate_mean_height("a\n\nb\n\n```txt\nc\n```\n", &blocks, 29.6);
        assert!(mean > 0.0 && mean < 4000.0, "mean in band, got {mean}");
        assert!(
            estimate_mean_height("", &[], 29.6) > 0.0,
            "empty document still hints"
        );
    }

    /// The walker must mirror the renderer's dedup sequence: duplicate
    /// heading texts get suffixed ids, and nested headings map to their
    /// containing top-level index.
    #[test]
    fn heading_map_mirrors_renderer_ids() {
        let source = "# Dup\n\n> # Dup\n\n- # Deep\n\n  - # Dup\n\n# End\n";
        let blocks = markdown::parse(source);
        let map = heading_item_map(&blocks);
        assert_eq!(
            map.get("dup").copied(),
            Some(0),
            "first Dup is top-level 0, got {map:?}"
        );
        assert_eq!(map.get("dup-1").copied(), Some(1), "blockquote Dup");
        assert_eq!(map.get("deep").copied(), Some(2), "list heading");
        assert_eq!(map.get("dup-2").copied(), Some(2), "nested Dup in list");
        assert_eq!(map.get("end").copied(), Some(3), "trailing heading");
        assert_eq!(map.len(), 5, "exactly one id per heading");
    }
}