use super::*;
use gpui::{
    AnyElement, Entity, InteractiveElement, IntoElement, ParentElement, Styled, Window, div, px,
    rgb,
};
use std::sync::Arc;

/// Syntax-highlighting language of the source editors (issue #9; design
/// doc §5.4): the Markdown grammar of gpui-component's highlighter, colored
/// through the app theme's highlight names. One language for every editor
/// surface (Raw Markdown and the Split Edit editor half) because the
/// editing state — and with it the buffer — is shared.
pub(crate) const EDITOR_LANGUAGE: &str = "markdown";

impl SlateApp {
    /// Issue #64: the per-frame link dispatcher handed to the render
    /// layer — upgrades the weak `SlateApp` handle inside the click
    /// closure (the same pattern the block rows' `on_click` uses) and
    /// routes the destination through [`Self::route_link_click`].
    pub(crate) fn link_dispatch(&self) -> markdown_render::LinkDispatcher {
        let weak = self.entity.downgrade();
        Arc::new(move |dest: String, window: &mut Window, app_cx: &mut App| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let _ = app.update(app_cx, |this, cx| this.route_link_click(dest, window, cx));
        })
    }

    /// The Full Rendered pane: the live rendered preview (issue #2) with
    /// issue #10 inline block editing. Hovering a top-level block reveals
    /// a pencil in the left margin; clicking replaces only that block
    /// with an in-place raw editor. No scroll sync: the editor is not
    /// on screen in this mode, so there is nothing to mirror against.
    pub(crate) fn full_rendered_pane(&mut self, cx: &mut Context<Self>) -> AnyElement {
        // Issue #80: the resolved preview block of the active variant,
        // read from the live theme mode every frame (same source and
        // repaint contract as `PreviewView::render`).
        let variant = active_variant(cx);
        let palette = markdown_render::Palette::for_variant(variant);
        // Issue #146: the theme's resolved typography — the same
        // per-frame theme read as the palette, passed to every block
        // render below.
        let typo = crate::theme::active_typography(variant);
        // Issue #4/#5/#71: the parse cache and the render engines live
        // in the preview view; pump them from here exactly like the
        // Split Edit pane does, and notify this view when a render
        // landed (the Full Rendered pane belongs to the shell).
        let mut engines_done = false;
        // Issue #170: the remote-images setting is read off the shell
        // before the view update borrows it (the same value the
        // Split Edit pane's render reads per frame).
        let remote_images = self.remote_images;
        let (blocks, diagrams, surf) = self.preview_view.update(cx, |pv, cx| {
            let blocks = pv.preview_blocks(cx);
            // Issue #131: the theme follows the same resolved palette
            // as the render path — one source of truth per frame.
            let theme = pv.diagram_theme(cx);
            pv.plantuml.ensure_requests(&blocks, &theme);
            pv.plantuml.poll();
            let done = pv.plantuml.take_done();
            let base_dir = pv.document_base_dir(cx);
            pv.surfaces
                .ensure_requests(&blocks, &theme, base_dir.as_deref(), remote_images);
            pv.surfaces.poll();
            let done2 = pv.surfaces.take_done();
            engines_done = done || done2;
            // Issue #151: arm the render wake — the engines are pumped
            // from here rather than from the preview view's render, so
            // a completion that lands between frames must also wake
            // the shell; otherwise this pane keeps its "Rendering…"
            // placeholder until an unrelated notify repaints.
            pv.ensure_render_wake(cx);
            (
                blocks,
                pv.plantuml.snapshot(&theme),
                pv.surfaces
                    .snapshot(&theme, base_dir.as_deref(), remote_images),
            )
        });
        if engines_done {
            cx.notify();
        }
        // Issue #64: one dispatcher and one per-frame anchor reset for
        // every row of this pane; the store wraps the handle `#md-preview`
        // tracks below.
        let on_link = self.link_dispatch();
        self.rendered_store.reset_frame();
        if blocks.is_empty() {
            return markdown_render::preview(
                &blocks,
                &palette,
                &typo,
                self.reading_width,
                &diagrams,
                &surf,
                &on_link,
                &self.rendered_store,
                cx,
            )
            .into_any_element();
        }
        markdown_render::begin_render();
        let entity = self.entity.clone();
        let mut column = markdown_render::measure_column(&palette, &typo, self.reading_width, cx);
        for (i, block) in blocks.iter().enumerate() {
            column = column.child(self.rendered_block_row(
                i,
                block,
                &palette,
                &typo,
                &entity,
                &diagrams,
                &surf,
                &on_link,
                &self.rendered_store,
                cx,
            ));
        }
        div()
            .id("md-preview")
            .size_full()
            .overflow_y_scroll()
            // Issue #64: track the pane so heading `ScrollAnchor`s
            // registered in `rendered_store` can scroll it.
            .track_scroll(&self.rendered_store.handle)
            .bg(rgb(palette.bg))
            .px_4()
            .py(px(PREVIEW_PADDING_Y))
            .flex()
            .flex_col()
            .items_center()
            .child(column)
            .into_any_element()
    }

    /// Editor-side scroll metrics for the sync: the current offset
    /// (<= 0) and the scrollable distance (content height − viewport
    /// height). Both come from the shared editing engine, which keeps
    /// them authoritative across mode switches.
    pub(crate) fn editor_scroll_metrics(&self, cx: &mut Context<Self>) -> (f64, f64) {
        self.editor_state.update(cx, |state, _| {
            (
                f64::from(state.scroll_y_f64()),
                scroll_sync::max_scroll(
                    state.content_height_f64(),
                    f64::from(state.input_bounds().size.height),
                ),
            )
        })
    }

    /// Sync half 1 (editor → preview): fires on every editor-state
    /// notification — wheel scrolls, programmatic writes, and edits.
    /// The fraction comparison in [`scroll_sync::synced_target`] makes
    /// it a no-op unless the halves actually disagree, which is also
    /// the echo guard against ping-ponging.
    pub(crate) fn sync_preview_from_editor(&mut self, cx: &mut Context<Self>) {
        let (editor_y, editor_max) = self.editor_scroll_metrics(cx);
        let src_fraction = scroll_sync::scroll_fraction(editor_y, editor_max);
        // Issue #71: the preview view owns the scroll handle now; the
        // clone shares its underlying state, so this reads and writes
        // the same handle the pane tracks.
        let preview_scroll = self.preview_view.read(cx).preview_scroll.clone();
        let dst_y = f64::from(preview_scroll.offset().y);
        let dst_max = f64::from(preview_scroll.max_offset().y);
        match scroll_sync::synced_target(src_fraction, dst_y, dst_max) {
            Some(target) => {
                preview_scroll.set_offset(point(px(0.), px(target as f32)));
                self.seen_preview_y = target;
                // Issue #71: notify the preview view — its cached
                // subtree is what must redraw at the new offset.
                self.preview_view.update(cx, |_, cx| cx.notify());
            }
            None => self.seen_preview_y = dst_y,
        }
    }

    /// Sync half 2 (preview → editor): fires from the preview pane's
    /// `on_scroll` listener with the event's pixel delta. Proportional
    /// mapping (decision #10): the preview's new offset becomes a 0–1
    /// fraction of its scrollable distance, and the editor moves to the
    /// same fraction of its own.
    pub(crate) fn sync_editor_from_preview(&mut self, delta_y: f64, cx: &mut Context<Self>) {
        // Issue #71: the preview view owns the scroll handle now; the
        // clone shares its state, so the echo guard reads the same
        // offset the pane's `on_scroll` event just moved.
        let preview_scroll = self.preview_view.read(cx).preview_scroll.clone();
        let preview_max = f64::from(preview_scroll.max_offset().y);
        let handle_y = f64::from(preview_scroll.offset().y);
        // The pane's internal scroll listener applies this event's delta
        // during the same bubble dispatch. When the handle has not moved
        // yet, predict with the delta — that keeps the last notch of a
        // gesture correct; otherwise adopt the handle, which also covers
        // scrollbar drags and other external movement.
        let new_y = if (handle_y - self.seen_preview_y).abs() <= scroll_sync::PIXEL_EPS {
            (handle_y + delta_y).clamp(-preview_max, 0.0)
        } else {
            handle_y
        };
        self.seen_preview_y = new_y;

        let src_fraction = scroll_sync::scroll_fraction(new_y, preview_max);
        let (editor_y, editor_max) = self.editor_scroll_metrics(cx);
        let editor_target = scroll_sync::offset_for_fraction(src_fraction, editor_max);
        let delta = editor_target - editor_y;
        if delta.abs() > scroll_sync::PIXEL_EPS {
            // `scroll_by_y_f64` applies immediately (handle + f64 field)
            // and notifies, so the mirrored editor→preview pass reads a
            // consistent offset and its fraction guard stops the bounce.
            let editor_state = self.editor_state.clone();
            editor_state.update(cx, |state, cx| state.scroll_by_y_f64(delta, cx));
        }
        cx.notify();
    }

    // ----- Full Rendered pane (issue #10) -----------------------------------

    /// One block row: hovering reveals the pencil in the left margin
    /// (fixed-width gutter, so the block text never shifts); clicking
    /// swaps this row for the inline raw editor (issue #10 acceptance).
    pub(crate) fn rendered_block_row(
        &self,
        i: usize,
        block: &Block,
        palette: &markdown_render::Palette,
        typo: &crate::theme::ResolvedTypography,
        entity: &Entity<Self>,
        diagrams: &plantuml::Diagrams,
        surfaces: &surfaces::Surfaces,
        on_link: &markdown_render::LinkDispatcher,
        store: &markdown_render::AnchorStore,
        cx: &App,
    ) -> AnyElement {
        if self.editing_block == Some(i) {
            return self.inline_block_editor();
        }
        let c = self.theme_colors;
        let hovered = self.hovered_block == Some(i);
        // Issue #12: a plantuml/mermaid block with a ready PNG opens
        // the zoom viewer instead of inline editing — and shows no
        // pencil, so the row never suggests an edit it won't perform.
        let diagram = Self::diagram_image(block, diagrams, surfaces);
        let hover_entity = entity.clone();
        let click_entity = entity.clone();
        div()
            .id(format!("rendered-block-{i}"))
            .flex()
            .flex_row()
            .items_start()
            .gap_1()
            .w_full()
            .cursor_pointer()
            .when(hovered, |this| this.bg(rgb(c.hover_wash)))
            .on_hover(move |hovered, _window, cx| {
                hover_entity.update(cx, |this, cx| {
                    // Only act on the row's own hover transitions, so an
                    // A→B block handoff never clears B's pencil.
                    let changed = if *hovered {
                        this.hovered_block != Some(i)
                    } else {
                        this.hovered_block == Some(i)
                    };
                    if changed {
                        this.hovered_block = if *hovered { Some(i) } else { None };
                        cx.notify();
                    }
                });
            })
            .on_click(move |_, window, cx| {
                click_entity.update(cx, |this, cx| {
                    // Issue #12: diagram rows with a ready PNG open the
                    // zoom viewer; everything else edits in place.
                    this.on_block_click(i, window, cx)
                })
            })
            // Left-margin pencil gutter (issue #10): fixed width so the
            // block text never shifts when the pencil appears.
            .child(
                div()
                    .id(format!("block-pencil-gutter-{i}"))
                    .w(px(18.))
                    .flex_shrink_0()
                    .pt(px(2.))
                    // Issue #12: no pencil on zoomable diagram rows —
                    // their click opens the viewer, not the editor.
                    .when(hovered && diagram.is_none(), |this| {
                        this.child(div().text_color(rgb(c.muted)).child("✎"))
                    }),
            )
            .child(
                div()
                    .flex_1()
                    // Issue #95: without `min_w_0` this flex item refuses
                    // to shrink below its content's max-content width, so
                    // long headings/paragraphs overflow the column instead
                    // of wrapping (the inline text's own `min_w_0` cannot
                    // help while the cell itself stays at max-content).
                    .min_w_0()
                    // Issue #95: headless layout tests read the content
                    // cell's bounds via `debug_bounds`; no-op in production.
                    .debug_selector(move || format!("rendered-cell-{i}"))
                    .child(markdown_render::render_block(
                        block,
                        palette,
                        typo,
                        self.reading_width,
                        diagrams,
                        surfaces,
                        on_link,
                        store,
                        cx,
                    )),
            )
            .into_any_element()
    }

    // ----- diagram zoom viewer (issue #12) --------------------------------
}
