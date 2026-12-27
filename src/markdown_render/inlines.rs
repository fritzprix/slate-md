use crate::markdown::Inline;
use crate::surfaces::{ImageView, RenderView, SurfaceKind};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

/// Per-render sequence for unique link element ids (issue #64), reset
/// by `begin_render` alongside the code-block ids.
pub(crate) static LINK_ID_SEQ: AtomicUsize = AtomicUsize::new(0);

/// One highlighted run of a code block. `text` is verbatim source —
/// the runs concatenate back to the block's text, with line breaks as
/// their own `"\n"` runs so callers can rebuild per-line rows.
/// Issue #58 derives `Clone` so [`super::code::highlighted_runs`] can
/// cache and hand out runs without re-highlighting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// Hex color for the monospace chips (via [`gpui::rgb`]).
    pub color: u32,
    pub bold: bool,
    pub italic: bool,
    pub text: String,
}

/// A run of inline elements on one wrapping row. `fill` sizes the row to
/// the container (paragraphs, headings); fit-mode rows shrink to content
/// so table-cell alignment can center/end them.
pub(crate) fn inline_runs(children: &[Inline], ctx: &Ctx, fill: bool) -> Div {
    let mut row = div().flex().flex_row().flex_wrap().items_baseline();
    if fill {
        row = row.w_full();
    }
    for inline in children {
        row = row.child(inline_element(inline, ctx));
    }
    row
}

/// One inline run as a flex chip.
pub(crate) fn inline_element(inline: &Inline, ctx: &Ctx) -> AnyElement {
    match inline {
        // Issue #51: a flex item's automatic minimum is its min-content
        // width, so a single-line run wider than the pane would neither
        // shrink nor wrap; `min_w_0` lifts that minimum and `max_w_full`
        // caps the run at the parent width, letting gpui's text layout
        // wrap it inside the preview.
        Inline::Text(text) => div()
            .min_w_0()
            .max_w_full()
            .child(text.clone())
            .into_any_element(),
        Inline::Code(text) => div()
            .bg(rgb(ctx.pal.code_bg))
            .text_color(rgb(ctx.pal.code_ink))
            .font_family(ctx.mono.clone())
            .text_size(px(MONO_SIZE))
            .px(px(4.0))
            .rounded(px(4.0))
            .child(text.clone())
            .into_any_element(),
        // Issue #5: inline math renders as a small PNG pinned to the
        // body line height (gpui scales the width to the aspect
        // ratio); while it renders — or when the engine rejects it —
        // the raw `$src$` stays visible as a code-style chip. Issue
        // #24: a rejected formula also shows the engine's message
        // next to the chip, on the same inline row.
        Inline::Math(text) => {
            let chip = div()
                .bg(rgb(ctx.pal.code_bg))
                .text_color(rgb(ctx.pal.code_ink))
                .font_family(ctx.mono.clone())
                .text_size(px(MONO_SIZE))
                .px(px(4.0))
                .rounded(px(4.0))
                .child(format!("${text}$"));
            match ctx.surfaces.view(SurfaceKind::MathInline, text) {
                RenderView::Image(bytes) => img(ImageSource::Image(Arc::new(Image::from_bytes(
                    ImageFormat::Png,
                    bytes.to_vec(),
                ))))
                .h(px(24.0))
                .into_any_element(),
                RenderView::Pending => chip.into_any_element(),
                RenderView::Failed(msg) => div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .child(chip)
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(ctx.pal.ink_dim))
                            .child(msg),
                    )
                    .into_any_element(),
            }
        }
        // CommonMark: a soft break reflows as a space — the chip keeps
        // its width so neighbouring words never collide, and the flex
        // row can still wrap there. Only a hard break forces the line,
        // via the full-width zero-height spacer.
        Inline::SoftBreak => div().flex_shrink_0().child(" ").into_any_element(),
        Inline::HardBreak => div().w_full().into_any_element(),
        Inline::Emphasis(children) => inline_container(children, ctx).italic().into_any_element(),
        Inline::Strong(children) => inline_container(children, ctx)
            .font_weight(FontWeight::BOLD)
            .into_any_element(),
        Inline::Strikethrough(children) => inline_container(children, ctx)
            .line_through()
            .into_any_element(),
        Inline::Link { dest, children } => {
            // Issue #64: links are click targets — a unique per-frame
            // element id, a pointer cursor, and an `on_click` that
            // dispatches the resolved destination through the app layer
            // (open_url / anchor scroll / local file open) and stops
            // propagation, so the Full Rendered block row — which has
            // its own `on_click` for inline editing / diagram zoom —
            // does not react to a link click.
            let id = format!("link-{}", LINK_ID_SEQ.fetch_add(1, Ordering::Relaxed));
            let target = dest.clone();
            let on_link = ctx.on_link.clone();
            inline_container(children, ctx)
                .id(id)
                .text_color(rgb(ctx.pal.accent))
                .underline()
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    on_link(target.clone(), window, cx);
                    cx.stop_propagation();
                })
                .into_any_element()
        }
        Inline::Image { dest, alt } => image_inline(dest, alt, ctx),
        Inline::RawHtml(html) => div()
            .font_family(ctx.mono.clone())
            .text_size(px(12.5))
            .text_color(rgb(ctx.pal.ink_dim))
            .child(html.clone())
            .into_any_element(),
    }
}

/// An inline container (emphasis / strong / strike / link) around its
/// children. Issue #51: `min_w_0` lets the container shrink below its
/// min-content width, so a long emphasized run wraps through its text
/// children instead of overflowing the row. Issue #59: the container
/// also wraps its own children (`.flex_wrap`) and drops the default
/// cross-axis stretch for `.items_start` — without both, a wrapped
/// multi-line text run stretched sibling `Inline::Code` chips to the
/// full container height instead of keeping their single-line height.
pub(crate) fn inline_container(children: &[Inline], ctx: &Ctx) -> Div {
    let mut container = div().flex().flex_row().flex_wrap().items_start().min_w_0();
    for inline in children {
        container = container.child(inline_element(inline, ctx));
    }
    container
}

/// Issue #169: render a decoded inline image, or the chip plus reason.
fn image_inline(dest: &str, alt: &str, ctx: &Ctx) -> AnyElement {
    let label = if alt.is_empty() {
        "[image]".to_string()
    } else {
        format!("[image: {alt}]")
    };
    let chip = div().text_color(rgb(ctx.pal.ink_dim)).child(label);
    let preview_w = ctx.width.cap().unwrap_or(WIDE_MAX);
    match ctx.surfaces.image_view(dest) {
        ImageView::Ready(image) => {
            let scale = crate::image_surface::display_scale(preview_w, image.width as f32);
            let w = (image.width as f32) * scale;
            let h = (image.height as f32) * scale;
            // Issue #187: the worker built this handle once at decode
            // time; reuse it instead of swapping pixels and allocating
            // a new RenderImage (and ImageId) on every frame.
            img(ImageSource::Render(Arc::clone(&image.render_image)))
                .w(px(w.max(1.0)))
                .h(px(h.max(1.0)))
                .into_any_element()
        }
        ImageView::Pending => match ctx.surfaces.image_dimensions(dest) {
            // Issue #187: reserve the decoded box while a re-decode
            // is in flight — collapsing to the one-line chip shifted
            // every block below it.
            Some((w, h)) => {
                let scale = crate::image_surface::display_scale(preview_w, w as f32);
                div()
                    .w(px(((w as f32) * scale).max(1.0)))
                    .h(px(((h as f32) * scale).max(1.0)))
                    .into_any_element()
            }
            None => chip.into_any_element(),
        },
        ImageView::Failed(reason) => div()
            .flex()
            .flex_col()
            .child(chip)
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(ctx.pal.ink_dim))
                    .child(reason),
            )
            .into_any_element(),
    }
}
