use std::sync::Arc;
use gpui::{
    div, px, rgb, AnyElement, Entity,
    InteractiveElement, IntoElement, ParentElement, Styled, Window,
};
use super::*;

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

    /// The right half of the 1:1 Split Edit split (design doc §5.3):
    /// the live rendered preview (issue #2) hosted in the scroll-synced
    /// surface from issue #8. The buffer is parsed through
    /// [`markdown::parse`] (cached by buffer text — see
    /// [`Self::preview_blocks`]) and rendered as the measure-capped,
    /// mockup-option-A typography column ([`markdown_render::column`]);
    /// re-parsing rides the existing `InputEvent` → notify
    /// subscription, so the preview stays frame-aligned with the buffer.
    ///
    /// Scroll sync (decision #10, proportional): the pane tracks
    /// [`Self::preview_scroll`] and listens for scroll events; user
    /// scrolls map through the shared 0–100% fraction axis onto the
    /// editor (see [`Self::sync_editor_from_preview`]), and editor-side
    /// scrolls arrive via the `cx.observe` subscription installed in
    /// [`Self::new`] (see [`Self::sync_preview_from_editor`]).
    pub(crate) fn preview_pane(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let blocks = self.preview_blocks(cx);
        let dark = gpui_component::Theme::global(cx).mode.is_dark();
        let palette = markdown_render::Palette::for_theme(dark);
        // Issue #4: feed the local PlantUML daemon, fold finished
        // renders into the cache, and wake exactly one extra frame
        // when new images (or failures) landed.
        self.plantuml.ensure_requests(&blocks);
        self.plantuml.poll();
        if self.plantuml.take_done() {
            cx.notify();
        }
        let diagrams = self.plantuml.snapshot();
        // Issue #5: the same feed pattern for the offline math and
        // Mermaid surfaces (pure-Rust worker, SHA-256 cache).
        self.surfaces.ensure_requests(&blocks);
        self.surfaces.poll();
        if self.surfaces.take_done() {
            cx.notify();
        }
        let surf = self.surfaces.snapshot();
        let weak = self.entity.downgrade();
        // Issue #64: per-frame link dispatch and heading anchors for
        // the split preview; the store wraps `preview_scroll`, the
        // handle this pane tracks below.
        let on_link = self.link_dispatch();
        self.split_store.reset_frame();
        let column = markdown_render::column(
            &blocks,
            &palette,
            &diagrams,
            &surf,
            &on_link,
            &self.split_store,
            cx,
        );
        div()
            .id("preview-pane")
            .flex_1()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.preview_scroll)
            .bg(rgb(palette.bg))
            .on_scroll(move |event: &ScrollEvent, window: &mut Window, app_cx: &mut App| {
                // Convert the delta exactly like the pane's internal
                // scroll listener does (lines × window line height), so
                // the predicted offset matches the one the pane applies.
                let delta_y = f64::from(event.delta.pixel_delta(window.line_height()).y);
                let Some(app) = weak.upgrade() else {
                    return;
                };
                app.update(app_cx, |this, cx| this.sync_editor_from_preview(delta_y, cx));
            })
            .child(
                div()
                    .id("preview-surface")
                    .flex()
                    .flex_col()
                    .items_center()
                    .pt(px(PREVIEW_PADDING_Y))
                    .pb(px(PREVIEW_PADDING_Y))
                    .px_4()
                    .child(column),
            )
            .into_any_element()
    }

    /// The Full Rendered pane: the live rendered preview (issue #2) with
    /// issue #10 inline block editing. Hovering a top-level block reveals
    /// a pencil in the left margin; clicking replaces only that block
    /// with an in-place raw editor. No scroll sync: the editor is not
    /// on screen in this mode, so there is nothing to mirror against.
    pub(crate) fn full_rendered_pane(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let blocks = self.preview_blocks(cx);
        let dark = gpui_component::Theme::global(cx).mode.is_dark();
        let palette = markdown_render::Palette::for_theme(dark);
        // Issue #4: same daemon feed as the Split Edit preview, so
        // diagram blocks also render and refresh in Full Rendered mode.
        self.plantuml.ensure_requests(&blocks);
        self.plantuml.poll();
        if self.plantuml.take_done() {
            cx.notify();
        }
        let diagrams = self.plantuml.snapshot();
        // Issue #5: same surface feed as the Split Edit preview.
        self.surfaces.ensure_requests(&blocks);
        self.surfaces.poll();
        if self.surfaces.take_done() {
            cx.notify();
        }
        let surf = self.surfaces.snapshot();
        // Issue #64: one dispatcher and one per-frame anchor reset for
        // every row of this pane; the store wraps the handle `#md-preview`
        // tracks below.
        let on_link = self.link_dispatch();
        self.rendered_store.reset_frame();
        if blocks.is_empty() {
            return markdown_render::preview(
                &blocks,
                &palette,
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
        let mut column = markdown_render::measure_column(&palette, cx);
        for (i, block) in blocks.iter().enumerate() {
            column = column.child(self.rendered_block_row(
                i,
                block,
                &palette,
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

    /// The buffer's parsed block tree, cached by buffer text (issue #2):
    /// the document re-parses only when the text changed; otherwise the
    /// cached tree is reused (cloned for the renderer). Issue #58 adds a
    /// trailing debounce on top: while editor events are still flowing
    /// (`last_edit_at` within [`PREVIEW_DEBOUNCE`]), a *changed* buffer
    /// keeps rendering the stale cached tree instead of re-parsing per
    /// keystroke; the wake scheduled by [`Self::mark_preview_edit`]
    /// re-renders after the pause, when the window has elapsed and the
    /// fresh parse runs.
    pub(crate) fn preview_blocks(&mut self, cx: &mut Context<Self>) -> Vec<Block> {
        let text = self.editor_text(cx);
        let cached = self.parse_cache.take();
        match cached {
            Some((cached_text, blocks)) if cached_text == text => {
                self.parse_cache = Some((cached_text, blocks.clone()));
                blocks
            }
            Some((cached_text, blocks))
                if self
                    .last_edit_at
                    .is_some_and(|at| at.elapsed() < PREVIEW_DEBOUNCE) =>
            {
                // Issue #58: edits are flowing — show the stale tree
                // rather than re-parse; the debounced wake re-renders.
                self.parse_cache = Some((cached_text, blocks.clone()));
                blocks
            }
            _ => {
                let blocks = markdown::parse(&text);
                self.parse_cache = Some((text, blocks.clone()));
                blocks
            }
        }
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
        let dst_y = f64::from(self.preview_scroll.offset().y);
        let dst_max = f64::from(self.preview_scroll.max_offset().y);
        match scroll_sync::synced_target(src_fraction, dst_y, dst_max) {
            Some(target) => {
                self.preview_scroll.set_offset(point(px(0.), px(target as f32)));
                self.seen_preview_y = target;
                cx.notify();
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
        let preview_max = f64::from(self.preview_scroll.max_offset().y);
        let handle_y = f64::from(self.preview_scroll.offset().y);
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
            .when(hovered, |this| this.bg(rgb(HOVER_WASH)))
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
                        this.child(div().text_color(rgb(MUTED)).child("✎"))
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .child(markdown_render::render_block(
                        block,
                        palette,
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
