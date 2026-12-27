use std::sync::atomic::Ordering;
use std::sync::Arc;
use crate::link_routing;
use crate::markdown::{Align, Block, Inline, ListItem};
use crate::plantuml::{DiagramView, is_plantuml};
use crate::surfaces::{RenderView, SurfaceKind, is_mermaid};

use super::*;

/// One block-level element.
pub(crate) fn block_element(block: &Block, ctx: &Ctx) -> AnyElement {
    match block {
        Block::Paragraph { children, .. } => {
            let mb = if ctx.tight { TIGHT_MB } else { PARA_MB };
            inline_runs(children, ctx, true).mb(px(mb)).into_any_element()
        }
        Block::Heading { level, children, .. } => heading(*level, children, ctx),
        Block::CodeBlock { info, text, .. } => code_block(info.as_deref(), text, ctx),
        Block::BlockQuote { children, .. } => blockquote(children, ctx),
        Block::List { .. } => list_element(block, ctx),
        Block::Table { .. } => table_element(block, ctx),
        Block::Rule { .. } => {
            let my = if ctx.tight { 12.0 } else { 24.0 };
            div()
                .my(px(my))
                .h(px(1.0))
                .w_full()
                .bg(rgb(ctx.pal.border))
                .into_any_element()
        }
        Block::MathBlock { text, .. } => math_block(text, ctx),
        Block::HtmlBlock { text, .. } => {
            let mb = if ctx.tight { TIGHT_MB } else { PARA_MB };
            div()
                .mb(px(mb))
                .font_family(ctx.mono.clone())
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(rgb(ctx.pal.ink_dim))
                .child(text.clone())
                .into_any_element()
        }
    }
}

/// Heading with the mockup's size/measure ladder (1.3 line-height, the
/// margins from `preview-typography-option-a.html`; halved inside lists).
/// Issue #146: the size ladder scales proportionally with the theme's
/// resolved `body_size_px` ([`scaled_px`]; the built-in 16px default is
/// the identity) and the family follows the theme's probed heading font
/// ([`Ctx::heading_font`], `None` = inherit the column's body font).
pub(crate) fn heading(level: u32, children: &[Inline], ctx: &Ctx) -> AnyElement {
    let (size, mt, mb) = match (level, ctx.tight) {
        (1, false) => (30.0, 0.0, 18.0),
        (2, false) => (22.0, 34.0, 12.0),
        (3, false) => (18.0, 26.0, 8.0),
        (4, false) => (16.0, 20.0, 8.0),
        (5, false) => (14.0, 18.0, 6.0),
        (_, false) => (13.0, 16.0, 6.0),
        (1, true) => (22.0, 0.0, 6.0),
        (2, true) => (18.0, 12.0, 4.0),
        (3, true) => (16.0, 10.0, 4.0),
        (_, true) => (14.0, 8.0, 4.0),
    };
    // Issue #146: scale the ladder with the theme's body size; the
    // line height keeps the mockup's 1.3 ratio of the scaled size.
    let size = scaled_px(size, ctx.typo);
    // Issue #64: render the heading as a scroll target for `#fragment`
    // links — a stable, deduplicated anchor id derived from its text,
    // plus a `ScrollAnchor` bound to the mode's tracked handle and
    // registered in the store so a link click can scroll here.
    let anchor_id = ctx
        .store
        .ids
        .borrow_mut()
        .assign(&link_routing::inline_text(children));
    let anchor = ScrollAnchor::for_handle(ctx.store.handle.clone());
    ctx.store
        .anchors
        .borrow_mut()
        .insert(anchor_id.clone(), anchor.clone());
    let mut heading = div()
        .id(anchor_id)
        .anchor_scroll(Some(anchor))
        .mt(px(mt))
        .mb(px(mb))
        .text_size(px(size))
        .line_height(px(size * 1.3))
        .font_weight(FontWeight::BOLD);
    // Issue #146: the theme's heading font when one is installed
    // (probed in `column` / `render_block`); `None` inherits the
    // column's resolved body font.
    if let Some(family) = ctx.heading_font {
        heading = heading.font_family(family.clone());
    }
    heading
        .child(inline_runs(children, ctx, true))
        .into_any_element()
}

/// Fenced/indented code block: warm paper surface with a hairline border
/// (1px border via the background-padding trick), horizontally
/// scrollable, and syntax-highlighted through [`highlighted_runs`]
/// (issue #2 acceptance). `info` is the fence's info string; indented
/// blocks carry `None` and render plain.
pub(crate) fn code_block(info: Option<&str>, text: &str, ctx: &Ctx) -> AnyElement {
    // Issue #4: `plantuml` fences route to the local daemon pipeline;
    // issue #5: `mermaid` fences route to the offline pure-Rust
    // renderer. Every other language keeps the highlighted source.
    if is_plantuml(info) {
        return plantuml_block(text, ctx);
    }
    if is_mermaid(info) {
        return mermaid_block(text, ctx);
    }
    let mb = if ctx.tight { 12.0 } else { PARA_MB };
    div()
        .mb(px(mb))
        .child(code_chrome(info, text, ctx))
        .into_any_element()
}

/// The bordered, scrollable, highlighted source surface shared by
/// plain code blocks and preserved `plantuml` sources. No outer
/// margin: callers own spacing.
pub(crate) fn code_chrome(info: Option<&str>, text: &str, ctx: &Ctx) -> AnyElement {
    let scroll_id = format!("md-code-{}", CODE_ID_SEQ.fetch_add(1, Ordering::Relaxed));
    div()
        .bg(rgb(ctx.pal.pre_border))
        .p(px(1.0))
        .rounded(px(8.0))
        .child(
            div()
                .bg(rgb(ctx.pal.pre_bg))
                .rounded(px(7.0))
                .px(px(16.0))
                .py(px(12.0))
                .child(
                    div()
                        .id(scroll_id)
                        .overflow_x_scroll()
                        .font_family(ctx.mono.clone())
                        .text_size(px(MONO_SIZE))
                        .line_height(px(MONO_LH))
                        .text_color(rgb(ctx.pal.code_ink))
                        .child(code_surface(info, text, ctx))
                        .into_any_element(),
                )
                .into_any_element(),
        )
        .into_any_element()
}

/// Fenced `plantuml` block (issue #4): the locally rendered PNG from
/// the daemon's SHA-256 cache on a figure card (issue #24), or — while
/// it renders or when it cannot — the preserved source with a
/// one-line status chip. Never
/// blocks the UI thread; never sends diagram source anywhere.
pub(crate) fn plantuml_block(text: &str, ctx: &Ctx) -> AnyElement {
    let mb = if ctx.tight { 12.0 } else { PARA_MB };
    match ctx.diagrams.view(text) {
        // Issue #24: the same figure card as Mermaid and display math.
        DiagramView::Image(bytes) => figure_card(&bytes, ctx, mb),
        DiagramView::Pending => {
            status_block(text, "Rendering PlantUML diagram…", ctx, mb)
        }
        DiagramView::Unavailable(un) => status_block(text, &un.hint(), ctx, mb),
    }
}

/// Fenced `mermaid` block (issue #5): the locally rendered PNG from
/// the pure-Rust engine's SHA-256 cache, or — while it renders or when
/// the engine rejects it — the preserved source with the engine's
/// message. Never blocks the UI thread; never sends diagram source
/// anywhere.
pub(crate) fn mermaid_block(text: &str, ctx: &Ctx) -> AnyElement {
    let mb = if ctx.tight { TIGHT_MB } else { PARA_MB };
    match ctx.surfaces.view(SurfaceKind::Mermaid, text) {
        RenderView::Image(bytes) => figure_card(&bytes, ctx, mb),
        RenderView::Pending => {
            status_block(text, "Rendering Mermaid diagram…", ctx, mb)
        }
        RenderView::Failed(msg) => status_block(text, &msg, ctx, mb),
    }
}

/// `$$ … $$` display math (issue #5): the locally rendered PNG on a
/// figure card, or — while it renders or when the engine rejects it —
/// the preserved `$$ … $$` source with a status line.
pub(crate) fn math_block(text: &str, ctx: &Ctx) -> AnyElement {
    let mb = if ctx.tight { TIGHT_MB } else { PARA_MB };
    let source = format!("$${text}$$");
    match ctx.surfaces.view(SurfaceKind::MathDisplay, text) {
        RenderView::Image(bytes) => figure_card(&bytes, ctx, mb),
        RenderView::Pending => status_block(&source, "Rendering math…", ctx, mb),
        RenderView::Failed(msg) => status_block(&source, &msg, ctx, mb),
    }
}

/// A rendered figure on a themed card (issue #132, design §5.2): the
/// engines emit theme-following transparent PNGs (issue #131 — the
/// variant is part of the render cache key), so the card background
/// follows the active palette's `bg` via `Palette::for_variant`. The
/// light card is byte-identical to the old hardcoded white; the dark
/// card is seamless with the page — no white flash on load or theme
/// switch. The 1px border uses the same background-padding trick as
/// [`code_chrome`]. The geometry, the `ReadingWidth` cap (#97), and
/// the `debug_selector` / `img.max_w_full()` mechanics (#95) are
/// unchanged.
pub(crate) fn figure_card(bytes: &Arc<[u8]>, ctx: &Ctx, mb: f32) -> AnyElement {
    // Issue #97: the figure card's cap follows the active reading
    // width preset — under `Wide` it stops at the 960px column, under
    // `Full` the cap comes off (`max_w_full`) so the card grows to
    // the column. The `debug_selector` and the `img` cap below are
    // the issue #95 mechanics and stay unchanged.
    let mut card = div()
        .bg(rgb(ctx.pal.bg))
        .rounded(px(7.0))
        .p(px(12.0))
        // Issue #95: headless layout tests read the card's
        // bounds via `debug_bounds` (tests keep one figure
        // per document; last write wins on duplicates).
        // No-op outside test builds.
        .debug_selector(|| "figure-card".to_string());
    if let Some(cap) = ctx.width.cap() {
        card = card.max_w(px(cap));
    } else {
        card = card.max_w_full();
    }
    div()
        .mb(px(mb))
        .child(
            div()
                .bg(rgb(ctx.pal.border))
                .p(px(1.0))
                .rounded(px(8.0))
                .child(
                    card.child(
                        img(ImageSource::Image(Arc::new(Image::from_bytes(
                            ImageFormat::Png,
                            bytes.to_vec(),
                        ))))
                        // Issue #95: cap the image at the card's
                        // content width so a wide Mermaid/PlantUML/
                        // math PNG scales down inside the card
                        // (aspect ratio preserved) instead of
                        // overflowing at its intrinsic size. Never
                        // `w_full`: that would also stretch the
                        // height and distort narrow figures.
                        .max_w_full(),
                    )
                    .into_any_element(),
                )
                .into_any_element(),
        )
        .into_any_element()
}

/// Preserved source + dimmed status chip (rendering / degraded).
pub(crate) fn status_block(text: &str, chip: &str, ctx: &Ctx, mb: f32) -> AnyElement {
    div()
        .mb(px(mb))
        .child(code_chrome(None, text, ctx))
        .child(
            div()
                .pt(px(4.0))
                .text_size(px(12.5))
                .text_color(rgb(ctx.pal.ink_dim))
                .child(chip.to_string()),
        )
        .into_any_element()
}

/// Blockquote: 3px bar + indented content column (bar via a fixed-width
/// flex child, no border API needed).
pub(crate) fn blockquote(children: &[Block], ctx: &Ctx) -> AnyElement {
    let inner = Ctx {
        pal: ctx.pal,
        mono: ctx.mono,
        typo: ctx.typo,
        heading_font: ctx.heading_font,
        width: ctx.width,
        diagrams: ctx.diagrams,
        surfaces: ctx.surfaces,
        tight: false,
        on_link: ctx.on_link.clone(),
        store: ctx.store,
    };
    // Issue #59: `min_w_0` lifts the content column's automatic
    // min-content minimum so long blockquote lines wrap inside the
    // pane instead of clipping at the right edge (same technique as
    // `Inline::Text` and the list-item content column).
    let mut column = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .pl(px(16.0))
        .text_color(rgb(ctx.pal.quote_ink));
    for block in children {
        column = column.child(block_element(block, &inner));
    }
    div()
        .mb(px(PARA_MB))
        .flex()
        .flex_row()
        .child(
            div()
                .w(px(3.0))
                .flex_none()
                .bg(rgb(ctx.pal.quote_bar))
                .rounded(px(2.0)),
        )
        .child(column.into_any_element())
        .into_any_element()
}

/// List: marker column (bullet / number / task checkbox) + content
/// column per item; nested lists recurse through the item content.
pub(crate) fn list_element(list: &Block, ctx: &Ctx) -> AnyElement {
    let Block::List {
        ordered,
        start,
        items,
        ..
    } = list
    else {
        return div().into_any_element();
    };
    let tight_ctx = Ctx {
        pal: ctx.pal,
        mono: ctx.mono,
        typo: ctx.typo,
        heading_font: ctx.heading_font,
        width: ctx.width,
        diagrams: ctx.diagrams,
        surfaces: ctx.surfaces,
        tight: true,
        on_link: ctx.on_link.clone(),
        store: ctx.store,
    };
    let mut column = div().flex().flex_col();
    for (index, item) in items.iter().enumerate() {
        column = column.child(list_item_row(item, *ordered, *start, index, &tight_ctx));
    }
    let mb = if ctx.tight { 12.0 } else { PARA_MB };
    column.mb(px(mb)).into_any_element()
}

/// One list item row: marker + content blocks.
pub(crate) fn list_item_row(
    item: &ListItem,
    ordered: bool,
    start: Option<u64>,
    index: usize,
    ctx: &Ctx,
) -> AnyElement {
    // Issue #59: `items_baseline` aligns the marker to the *bottom* of
    // a multi-line item in GPUI; `items_start` keeps the bullet (or
    // task checkbox) on the item's first line.
    let mut row = div().flex().flex_row().items_start();
    match item.task {
        Some(checked) => {
            row = row.child(task_checkbox(checked, ctx).mt(px(7.0)).mr(px(8.0)));
        }
        None => {
            let marker = if ordered {
                format!("{}.", start.unwrap_or(1) + index as u64)
            } else {
                "\u{2022}".to_string() // •
            };
            row = row
                .child(div().text_color(rgb(ctx.pal.ink_dim)).mr(px(8.0)).child(marker));
        }
    }
    // Issue #51: lift the content column's automatic min-content
    // minimum so a long single-line item wraps inside the pane.
    let mut content = div().flex_1().min_w_0().flex().flex_col();
    for block in &item.blocks {
        content = content.child(block_element(block, ctx));
    }
    row.child(content.into_any_element()).into_any_element()
}

/// GFM task checkbox: a 15px square with a 1px border (background-padding
/// trick) and an accent check mark when checked.
pub(crate) fn task_checkbox(checked: bool, ctx: &Ctx) -> Div {
    let inner = if checked {
        div()
            .w_full()
            .h_full()
            .bg(rgb(ctx.pal.bg))
            .rounded(px(2.0))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(ctx.pal.accent))
                    .font_weight(FontWeight::BOLD)
                    .child("\u{2713}"), // ✓
            )
    } else {
        div()
            .w_full()
            .h_full()
            .bg(rgb(ctx.pal.bg))
            .rounded(px(2.0))
    };
    div()
        .w(px(15.0))
        .h(px(15.0))
        .bg(rgb(ctx.pal.quote_bar))
        .p(px(1.0))
        .rounded(px(3.0))
        .flex_none()
        .child(inner)
}

/// GFM table: equal-width cells on a hairline grid (1px gaps over the
/// border color), header row bold on a subtle wash, per-column alignment
/// from the delimiter row.
pub(crate) fn table_element(table: &Block, ctx: &Ctx) -> AnyElement {
    let Block::Table { aligns, rows, .. } = table else {
        return div().into_any_element();
    };
    let mb = if ctx.tight { 12.0 } else { PARA_MB };
    let mut grid = div()
        .mb(px(mb))
        .bg(rgb(ctx.pal.border))
        .p(px(1.0))
        .rounded(px(6.0))
        .flex()
        .flex_col();
    for row in rows {
        let mut row_div = div().flex().flex_row().w_full().mb(px(1.0));
        for (column, cell) in row.cells.iter().enumerate() {
            let align = aligns.get(column).copied().unwrap_or(Align::None);
            let mut cell_div = div()
                .flex_1()
                .flex()
                .flex_col()
                .px(px(12.0))
                .py(px(8.0))
                .bg(if row.header {
                    rgb(ctx.pal.table_head_bg)
                } else {
                    rgb(ctx.pal.bg)
                });
            cell_div = match align {
                Align::Center => cell_div.items_center(),
                Align::Right => cell_div.items_end(),
                Align::None | Align::Left => cell_div.items_start(),
            };
            if row.header {
                cell_div = cell_div.font_weight(FontWeight::BOLD);
            }
            let content: AnyElement = if !cell.blocks.is_empty() {
                let mut column_div = div().w_full().flex().flex_col();
                for block in &cell.blocks {
                    column_div = column_div.child(block_element(block, ctx));
                }
                column_div.into_any_element()
            } else {
                inline_runs(&cell.inlines, ctx, false).into_any_element()
            };
            cell_div = cell_div.child(content);
            row_div = row_div.child(cell_div.into_any_element());
        }
        grid = grid.child(row_div.into_any_element());
    }
    grid.into_any_element()
}

// ----- inlines -----
