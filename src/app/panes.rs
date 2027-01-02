use super::*;
use gpui::{
    AnyElement, Entity, InteractiveElement, IntoElement, ParentElement, Styled, Window, div, px,
    rgb,
};
use std::cell::RefCell;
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
        let (blocks, diagrams, surf, rendered_list, parse_pending) =
            self.preview_view.update(cx, |pv, cx| {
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
                // Issue #258: the Full Rendered pane's virtualized list
                // state — owned by the preview view (which owns the
                // parse cache both panes share).
                pv.rendered_list.clone(),
                pv.parse_pending,
            )
        });
        if engines_done {
            cx.notify();
        }
        // Issue #64: one dispatcher and one per-frame anchor reset for
        // every row of this pane.
        let on_link = self.link_dispatch();
        self.rendered_store.reset_frame();
        // Issue #258: the heading id → block index map covers the full
        // tree (the list only renders the viewport), and the store
        // scrolls heading fragments through the list state.
        self.rendered_store.rebuild_heading_map(&blocks);
        *self.rendered_store.list.borrow_mut() = Some(rendered_list.clone());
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
        // Issue #258: the virtualized row list — [`RowOpts`] is the
        // per-frame snapshot the `'static` item closure renders from
        // (entity state must not be read during list layout).
        let inline_editor = if self.editing_block.is_some() {
            Some(self.inline_block_editor())
        } else {
            None
        };
        let opts = Arc::new(RowOpts {
            palette,
            typo: typo.clone(),
            width: self.reading_width,
            colors: self.theme_colors,
            editing: self.editing_block,
            hovered: self.hovered_block,
            entity: self.entity.clone(),
            blocks: Arc::new(blocks),
            diagrams: Arc::new(diagrams),
            surfaces: Arc::new(surf),
            on_link: on_link.clone(),
            store: self.rendered_store.clone(),
            inline_editor: RefCell::new(inline_editor),
        });
        let list = markdown_render::column_list(
            rendered_list,
            &palette,
            &typo,
            self.reading_width,
            cx,
            move |ix, _window, app_cx| rendered_row(ix, &opts, app_cx),
        );
        div()
            .id("md-preview")
            .size_full()
            .bg(rgb(palette.bg))
            .flex()
            .flex_col()
            // Issue #258: the quiet loading chip while a large parse
            // is in flight (this pane pumps the same parse cache).
            .children(parse_pending.then(|| super::preview_view::loading_chip(&palette)))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .px_4()
                    .py(px(PREVIEW_PADDING_Y))
                    .child(list),
            )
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
        // Issue #258: the split preview scrolls through its virtualized
        // list now; the scrollbar API speaks the same sign convention
        // the old `ScrollHandle` did (negative y = scrolled), so the
        // pure sync math is unchanged. Before the list's first layout
        // the max offset is zero, which makes this a no-op (the boot
        // observer relies on that).
        let list = self.preview_view.read(cx).preview_list.clone();
        let dst_y = f64::from(list.scroll_px_offset_for_scrollbar().y);
        let dst_max = f64::from(list.max_offset_for_scrollbar().y);
        match scroll_sync::synced_target(src_fraction, dst_y, dst_max) {
            Some(target) => {
                list.set_offset_from_scrollbar(point(px(0.), px(target as f32)));
                self.seen_preview_y = target;
                // Issue #71: notify the preview view — its cached
                // subtree is what must redraw at the new offset.
                self.preview_view.update(cx, |_, cx| cx.notify());
            }
            None => self.seen_preview_y = dst_y,
        }
    }

    /// Sync half 2 (preview → editor): fires from the preview list's
    /// scroll handler. Proportional mapping (decision #10): the
    /// preview's offset becomes a 0–1 fraction of its scrollable
    /// distance, and the editor moves to the same fraction of its own.
    pub(crate) fn sync_editor_from_preview(&mut self, cx: &mut Context<Self>) {
        // Issue #258: this runs from the list's scroll handler, which
        // fires *after* the scroll applied — the real offset is read
        // straight from the list state (no delta prediction needed),
        // and the `PIXEL_EPS` guard still absorbs the echo of the
        // mirrored editor→preview pass.
        let list = self.preview_view.read(cx).preview_list.clone();
        let preview_max = f64::from(list.max_offset_for_scrollbar().y);
        let new_y = f64::from(list.scroll_px_offset_for_scrollbar().y);
        let moved = (new_y - self.seen_preview_y).abs() > scroll_sync::PIXEL_EPS;
        self.seen_preview_y = new_y;

        if moved {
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
        }
        cx.notify();
    }

    // ----- diagram zoom viewer (issue #12) --------------------------------
}

// ----- Full Rendered rows (issue #10; virtualized by issue #258) -----------

/// Issue #258: the per-frame snapshot the virtualized row renderer
/// renders from. A `List` item closure must be `'static` and must not
/// read entity state during layout, so everything the old
/// `rendered_block_row` read from `&self` rides here — built once per
/// frame by [`SlateApp::full_rendered_pane`].
struct RowOpts {
    palette: markdown_render::Palette,
    typo: crate::theme::ResolvedTypography,
    width: markdown_render::ReadingWidth,
    colors: ThemeColors,
    /// The block index whose inline raw editor is open (issue #10).
    editing: Option<usize>,
    /// The block index under the pointer (the pencil gutter's reveal).
    hovered: Option<usize>,
    entity: Entity<SlateApp>,
    blocks: Arc<Vec<Block>>,
    diagrams: Arc<plantuml::Diagrams>,
    surfaces: Arc<surfaces::Surfaces>,
    on_link: markdown_render::LinkDispatcher,
    store: Arc<markdown_render::AnchorStore>,
    /// The prebuilt inline editor element for [`Self::editing`] — the
    /// editing row takes it once per frame (an [`AnyElement`] is not
    /// `Clone`, and a row renders at most once per frame).
    inline_editor: RefCell<Option<AnyElement>>,
}

/// Issue #258/#10: one Full Rendered block row — hovering reveals the
/// pencil in the left margin (fixed-width gutter, so the block text
/// never shifts); clicking swaps this row for the inline raw editor
/// (issue #10 acceptance). The free-function form of the old
/// `rendered_block_row` method: every piece of shell state rides the
/// per-frame [`RowOpts`] snapshot.
fn rendered_row(ix: usize, opts: &RowOpts, cx: &App) -> AnyElement {
    if opts.editing == Some(ix) {
        if let Some(editor) = opts.inline_editor.borrow_mut().take() {
            return editor;
        }
    }
    let Some(block) = opts.blocks.get(ix) else {
        return div().into_any_element();
    };
    let i = ix;
    let c = opts.colors;
    let hovered = opts.hovered == Some(ix);
    // Issue #12: a plantuml/mermaid block with a ready PNG opens
    // the zoom viewer instead of inline editing — and shows no
    // pencil, so the row never suggests an edit it won't perform.
    let diagram = SlateApp::diagram_image(block, &opts.diagrams, &opts.surfaces);
    let hover_entity = opts.entity.clone();
    let click_entity = opts.entity.clone();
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
                    &opts.palette,
                    &opts.typo,
                    opts.width,
                    &opts.diagrams,
                    &opts.surfaces,
                    &opts.on_link,
                    &opts.store,
                    cx,
                )),
        )
        .into_any_element()
}
