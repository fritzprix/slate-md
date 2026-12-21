//! Renders the parsed document model into gpui elements (issue #2).
//!
//! Design alignment: design doc §5.3 (live rendered preview) and §6
//! (palette); mockup `preview-typography-option-a.html` (serif body
//! 16px/1.85, 68ch measure ≈ 544px, warm paper code blocks). The light
//! palette matches the mockup; the dark palette ships with #2 so the
//! preview follows the app theme.
//!
//! Typography notes:
//! - Body font: a serif family is *probed* (Georgia first, then common
//!   Linux serifs); when none is installed the app's UI font is
//!   inherited. gpui panics when laying out text in a family that does
//!   not exist, so families are checked through
//!   `TextSystem::resolve_font` before use — the same technique
//!   gpui-component applies to its monospace default.
//! - Code font: the theme's resolved `mono_font_family` (guaranteed
//!   installed by `gpui_component::init`).
//! - Inline runs are laid out as flex-wrap "chips" (gpui has no rich
//!   text runs inside a single element); a soft break is a space chip so
//!   paragraphs reflow within the measure (CommonMark), a hard break is
//!   a full-width zero-height spacer that forces the wrap.
//! - Fenced code blocks are syntax-highlighted with `syntect` (issue #2
//!   acceptance: a highlighter crate in `Cargo.toml`): the info
//!   string's first token selects a bundled syntax, colored runs render
//!   as monospace chips, and unknown languages fall back to plain text.
//! - Raw HTML renders as dimmed monospace source text; images render as
//!   a `[image: alt]` chip (no image pipeline is in #2's scope).

use std::sync::atomic::Ordering;

use gpui::prelude::*;
use gpui::*;
use gpui_component::Theme;

use crate::markdown::Block;
use crate::plantuml::Diagrams;
use crate::surfaces::Surfaces;

// ----- palette (design doc §6; mockup option A for light) -----

mod blocks;
mod code;
mod inlines;
mod palette;
#[cfg(test)]
mod tests;

pub use palette::Palette;
pub(crate) use blocks::*;
pub(crate) use code::*;
pub(crate) use inlines::*;
pub(crate) use palette::*;

/// Builds the scrollable rendered-preview pane for `blocks`.
///
/// The pane is a vertically scrolling surface holding the centered,
/// measure-capped [`column`] (mockup option A). Callers own the parse
/// cache; this function is a pure function of
/// `(blocks, palette, diagrams, surfaces, theme)`.
/// Full Rendered uses this standalone pane for an empty document and
/// the per-block edit rows otherwise (issue #10); Split Edit hosts
/// [`column`] inside its own scroll-synced surface (issue #8).
pub fn preview(
    blocks: &[Block],
    palette: &Palette,
    diagrams: &Diagrams,
    surfaces: &Surfaces,
    cx: &App,
) -> impl IntoElement {
    let root = div()
        .id("md-preview")
        .size_full()
        .overflow_y_scroll()
        .bg(rgb(palette.bg))
        .px(px(SIDE_PAD))
        .py(px(V_PAD))
        .flex()
        .flex_col()
        .items_center();
    root.child(column(blocks, palette, diagrams, surfaces, cx))
}

/// Reset per-frame code-block ids. Call once before rendering a set of
/// blocks individually (Full Rendered inline-edit rows, issue #10).
pub fn begin_render() {
    CODE_ID_SEQ.store(0, Ordering::Relaxed);
}

/// Empty measure-capped column with the confirmed body typography.
/// Full Rendered (issue #10) fills this with per-block edit rows.
pub fn measure_column(palette: &Palette, cx: &App) -> Stateful<Div> {
    let mut column = div()
        .id("md-column")
        .w_full()
        .max_w(px(COL_MAX))
        .flex()
        .flex_col()
        .text_color(rgb(palette.ink))
        .text_size(px(BASE_SIZE))
        .line_height(px(BASE_LH));
    // Serif body typography where the machine has a serif installed;
    // otherwise inherit the app's UI font (never name a missing family:
    // gpui panics on it).
    if let Some(serif) = serif_family(cx) {
        column = column.font_family(serif);
    }
    column
}

/// Render one top-level block with the same typography as [`column`].
/// Call [`begin_render`] once before a sequence of these.
pub fn render_block(
    block: &Block,
    palette: &Palette,
    diagrams: &Diagrams,
    surfaces: &Surfaces,
    cx: &App,
) -> AnyElement {
    let mono = Theme::global(cx).mono_font_family.clone();
    let ctx = Ctx {
        pal: palette,
        mono: &mono,
        diagrams,
        surfaces,
        tight: false,
    };
    block_element(block, &ctx)
}

/// The rendered document column: full-width up to the 68ch measure cap
/// (mockup option A — G3: a cap, not a fixed width, so narrow panes
/// cannot clip it) with the confirmed body typography (probed serif,
/// 16px / 1.85 leading, theme ink). Exposed so the Split Edit pane
/// (issue #8) can host the same column inside its scroll-synced
/// surface. Pure function of `(blocks, palette, diagrams, surfaces, theme)`.
pub fn column(
    blocks: &[Block],
    palette: &Palette,
    diagrams: &Diagrams,
    surfaces: &Surfaces,
    cx: &App,
) -> AnyElement {
    // Code-block scroll containers need unique element ids within the
    // frame; a per-render counter keeps them stable across frames for an
    // unchanged document (the render order is deterministic).
    begin_render();
    let mono = Theme::global(cx).mono_font_family.clone();
    let ctx = Ctx {
        pal: palette,
        mono: &mono,
        diagrams,
        surfaces,
        tight: false,
    };

    let mut column = measure_column(palette, cx);
    for block in blocks {
        column = column.child(block_element(block, &ctx));
    }
    column.into_any_element()
}
