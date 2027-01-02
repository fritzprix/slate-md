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
//! - Code font: the theme's resolved `[typography]` `mono_font` when
//!   installed, else the global `mono_font_family` (guaranteed
//!   installed by `gpui_component::init`).
//! - Theme typography (issue #146): the active theme's resolved
//!   `[typography]` (`crate::theme::active_typography`) scales the body
//!   size and line height and names the body / heading / mono families.
//!   Every family is probed through [`family_is_installed`] before use,
//!   and an omitted or missing one keeps the built-in default above, so
//!   a theme without `[typography]` renders exactly as before.
//! - Inline runs are laid out as flex-wrap "chips" (gpui has no rich
//!   text runs inside a single element); a soft break is a space chip so
//!   paragraphs reflow within the measure (CommonMark), a hard break is
//!   a full-width zero-height spacer that forces the wrap.
//! - Fenced code blocks are syntax-highlighted with `syntect` (issue #2
//!   acceptance: a highlighter crate in `Cargo.toml`): the info
//!   string's first token selects a bundled syntax, colored runs render
//!   as monospace chips, and unknown languages fall back to plain text.
//! - Raw HTML renders as dimmed monospace source text; images render
//!   from the issue #169 surface pipeline (decoded PNG/JPEG) or degrade
//!   to the `[image: alt]` chip plus a one-line reason.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use gpui::prelude::*;
use gpui::*;

use crate::link_routing::AnchorIds;
use crate::markdown::Block;
use crate::plantuml::Diagrams;
use crate::surfaces::Surfaces;
use crate::theme::ResolvedTypography;

// ----- palette (design doc §6; mockup option A for light) -----

mod blocks;
mod code;
mod inlines;
mod palette;
mod vlist;
#[cfg(test)]
mod tests;

pub use palette::{Palette, ReadingWidth};
pub(crate) use blocks::*;
pub(crate) use code::*;
pub(crate) use inlines::*;
pub(crate) use palette::*;
pub(crate) use vlist::*;

/// Issue #64: the link-click dispatcher handed to the render layer —
/// one resolved destination, plus the window/app handles the dispatch
/// needs. The app layer builds it per frame from a weak `SlateApp`
/// handle; routing itself lives in `SlateApp::route_link_click`.
pub type LinkDispatcher = Arc<dyn Fn(String, &mut Window, &mut App)>;

/// Issue #64: per-mode heading anchor store for the rendered preview.
/// The heading renderer registers one `ScrollAnchor` per heading each
/// frame, keyed by its deduplicated anchor id; a `#fragment` link click
/// looks the id up here and scrolls the tracked [`ScrollHandle`] to it.
/// Split Edit wraps the synced preview pane's handle; Full Rendered
/// wraps `#md-preview`'s.
pub struct AnchorStore {
    /// The scrollable container's handle (`track_scroll`-tracked).
    pub handle: ScrollHandle,
    /// Issue #258: the virtualized list state this store's pane renders
    /// through (`Some` once the pane hosts a [`List`]); heading scrolls
    /// go through it so a `#fragment` can reach a heading the list is
    /// not rendering this frame. `None` keeps the legacy
    /// `ScrollHandle`/`ScrollAnchor` path. Interior-mutable because the
    /// store is shared behind an `Arc` with the per-frame render
    /// closures; each pane binds its (stable) list state once per frame.
    pub list: RefCell<Option<ListState>>,
    /// Issue #258: heading anchor id → top-level block index, rebuilt
    /// every frame by [`Self::rebuild_heading_map`] from the full block
    /// tree — independent of what the list happens to render.
    pub heading_items: RefCell<HashMap<String, usize>>,
    /// Anchor id → this frame's anchor; re-registered every frame.
    pub anchors: RefCell<HashMap<String, ScrollAnchor>>,
    /// Per-frame heading-id dedup state (first `intro` → `intro`,
    /// later duplicates → `intro-1`, `intro-2`, …).
    pub ids: RefCell<AnchorIds>,
}

impl AnchorStore {
    pub fn new(handle: ScrollHandle) -> Self {
        Self {
            handle,
            list: RefCell::new(None),
            heading_items: RefCell::new(HashMap::new()),
            anchors: RefCell::new(HashMap::new()),
            ids: RefCell::new(AnchorIds::new()),
        }
    }

    /// Clear the per-frame state. Callers invoke this exactly once per
    /// frame, before the frame's blocks are rendered (the assignment
    /// order is deterministic, so ids stay stable across frames for an
    /// unchanged document).
    pub fn reset_frame(&self) {
        self.ids.borrow_mut().clear();
        self.anchors.borrow_mut().clear();
        self.heading_items.borrow_mut().clear();
    }

    /// Issue #258: rebuild the heading id → top-level block index map
    /// from the full block tree. Callers invoke this once per frame,
    /// right after [`Self::reset_frame`]; the walk mirrors the heading
    /// renderer's id-assignment order, so the keys match the ids the
    /// renderer hands out. The virtualized list's `scroll_to` uses the
    /// map to reach headings the list is not rendering this frame.
    pub fn rebuild_heading_map(&self, blocks: &[Block]) {
        *self.heading_items.borrow_mut() = vlist::heading_item_map(blocks);
    }

    /// Scroll to the heading with anchor `id`, if it rendered this
    /// frame; a missing id (a fragment the document does not have)
    /// does nothing (issue #64).
    pub fn scroll_to(&self, id: &str, window: &mut Window, cx: &mut App) {
        // Issue #258: list-backed panes scroll through the list state —
        // the map reaches headings the list is not rendering this frame
        // (size hints place unmeasured items), and the pending scroll
        // applies on the list's next layout.
        if let Some(list) = self.list.borrow().as_ref()
            && let Some(&ix) = self.heading_items.borrow().get(id)
        {
            list.scroll_to(ListOffset {
                item_ix: ix,
                offset_in_item: px(0.),
            });
            return;
        }
        if let Some(anchor) = self.anchors.borrow().get(id) {
            anchor.scroll_to(window, cx);
        }
    }
}

/// Builds the scrollable rendered-preview pane for `blocks`.
///
/// The pane is a vertically scrolling surface holding the centered,
/// measure-capped column (mockup option A). Callers own the parse
/// cache; this function is a pure function of
/// `(blocks, palette, typo, diagrams, surfaces, theme)`.
/// Full Rendered uses this standalone pane for an empty document (no
/// blocks means no list to virtualize — issue #258 kept the simple
/// surface for that case).
pub fn preview(
    blocks: &[Block],
    palette: &Palette,
    typo: &ResolvedTypography,
    width: ReadingWidth,
    diagrams: &Diagrams,
    surfaces: &Surfaces,
    on_link: &LinkDispatcher,
    store: &AnchorStore,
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
    // Issue #258: the old shared `column()` builder moved its body here
    // (the Split Edit and Full Rendered panes now virtualize through
    // [`column_list`]); an empty document renders the bare column.
    begin_render();
    let mono = mono_font_family(cx, typo);
    let heading_font = heading_font_family(cx, typo);
    let ctx = Ctx {
        pal: palette,
        mono: &mono,
        typo,
        heading_font: &heading_font,
        width,
        diagrams,
        surfaces,
        tight: false,
        on_link: on_link.clone(),
        store,
    };

    let mut column = measure_column(palette, typo, width, cx);
    for block in blocks {
        column = column.child(block_element(block, &ctx));
    }
    root.child(column.into_any_element())
}

/// Issue #258: the virtualized measure-capped column — a [`List`]
/// inside the div carrying the same identity, debug selector, width
/// cap and body typography the old eager [`measure_column`] had, so
/// headless layout probes (`md-column`) and the theme ladder keep
/// working while only the viewport's blocks are laid out per frame.
/// `render_item` renders one top-level block per index;
/// [`begin_render`] runs here, once per frame, before the list is
/// handed to the window.
pub fn column_list(
    state: ListState,
    palette: &Palette,
    typo: &ResolvedTypography,
    width: ReadingWidth,
    cx: &App,
    render_item: impl FnMut(usize, &mut Window, &mut App) -> AnyElement + 'static,
) -> AnyElement {
    begin_render();
    let list = list(state, render_item).w_full().flex_1();
    let mut column = div()
        .id("md-column")
        // Issue #95: headless layout tests read this column's bounds via
        // `VisualTestContext::debug_bounds`; a no-op outside test builds.
        .debug_selector(|| "md-column".to_string())
        .w_full()
        .flex_1()
        .flex()
        .flex_col()
        .text_color(rgb(palette.ink))
        // Issue #146: the theme's resolved body size × line-height
        // multiplier, applied to every item through style inheritance.
        .text_size(px(typo.body_size_px))
        .line_height(px(body_line_height_px(typo)));
    // Issue #97: the preset's pixel cap; `Full` (cap `None`) keeps the
    // bare `.w_full()` above.
    if let Some(cap) = width.cap() {
        column = column.max_w(px(cap));
    }
    // Issue #146: the theme's body font where installed, else the
    // built-in serif probe; when neither is available inherit the app's
    // UI font (never name a missing family: gpui panics on it).
    if let Some(family) = body_font_family(cx, typo) {
        column = column.font_family(family);
    }
    column.child(list).into_any_element()
}

/// Reset per-frame code-block and link ids. Call once before rendering
/// a set of blocks individually (Full Rendered inline-edit rows,
/// issue #10; issue #64 link ids).
pub fn begin_render() {
    CODE_ID_SEQ.store(0, Ordering::Relaxed);
    LINK_ID_SEQ.store(0, Ordering::Relaxed);
}

/// Empty measure-capped column with the confirmed body typography.
/// The virtualized Full Rendered / Split Edit columns carry the same
/// identity and styling through [`column_list`] (issue #258); this
/// builder serves the bare (empty-document) [`preview`] surface.
/// Issue #97: the cap follows the `ReadingWidth` preset — `Full`
/// leaves it off so the column fills the pane inside the padding.
/// Issue #146: the body size / line height and the body font family
/// come from the theme's resolved `[typography]` (`typo`).
pub fn measure_column(
    palette: &Palette,
    typo: &ResolvedTypography,
    width: ReadingWidth,
    cx: &App,
) -> Stateful<Div> {
    let mut column = div()
        .id("md-column")
        // Issue #95: headless layout tests read this column's bounds via
        // `VisualTestContext::debug_bounds`; a no-op outside test builds.
        .debug_selector(|| "md-column".to_string())
        .w_full()
        .flex()
        .flex_col()
        .text_color(rgb(palette.ink))
        // Issue #146: the theme's resolved body size × line-height
        // multiplier; the built-in defaults (16px / 1.85 = 29.6px)
        // reproduce `BASE_SIZE`'s mockup body exactly, so an omitted
        // `[typography]` renders it unchanged.
        .text_size(px(typo.body_size_px))
        .line_height(px(body_line_height_px(typo)));
    // Issue #97: the preset's pixel cap; `Full` (cap `None`) keeps the
    // bare `.w_full()` above.
    if let Some(cap) = width.cap() {
        column = column.max_w(px(cap));
    }
    // Issue #146: the theme's body font where installed, else the
    // built-in serif probe; when neither is available inherit the app's
    // UI font (never name a missing family: gpui panics on it).
    if let Some(body) = body_font_family(cx, typo) {
        column = column.font_family(body);
    }
    column
}

/// Render one top-level block with the same typography as [`column`].
/// Call [`begin_render`] once before a sequence of these. Issue #97:
/// `width` feeds the [`Ctx`] the figure cards read their cap from.
/// Issue #146: `typo` is the active theme's resolved `[typography]`;
/// the mono and heading families are probed here so the element tree
/// never names a missing family.
pub fn render_block(
    block: &Block,
    palette: &Palette,
    typo: &ResolvedTypography,
    width: ReadingWidth,
    diagrams: &Diagrams,
    surfaces: &Surfaces,
    on_link: &LinkDispatcher,
    store: &AnchorStore,
    cx: &App,
) -> AnyElement {
    let mono = mono_font_family(cx, typo);
    let heading_font = heading_font_family(cx, typo);
    let ctx = Ctx {
        pal: palette,
        mono: &mono,
        typo,
        heading_font: &heading_font,
        width,
        diagrams,
        surfaces,
        tight: false,
        on_link: on_link.clone(),
        store,
    };
    block_element(block, &ctx)
}

// Issue #258: the eager whole-document `column()` builder this module
// used to expose is gone — both preview panes render through
// [`column_list`] (a [`List`] that lays out only the viewport), and
// the empty-document [`preview`] surface inlines the old body.
