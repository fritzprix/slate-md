use super::*;
use gpui::{
    AnyElement, ImageSource, InteractiveElement, IntoElement, ParentElement, Styled, Window, div,
    img, px, rgb,
};

// ----- diagram zoom viewer (issue #12; design doc §5.7, decision #6
// option A; reworked by issue #98) ----------------------------------
//
// Mockup `diagram-zoom-option-a.html`: dimmed backdrop over the
// document column. Issue #98 replaced the mockup's centered 720×600
// panel with a modal that fills the document column with a 32px inset
// on each side: bar with the diagram label, − / percentage / + zoom
// controls and ✕ Close; body with the PNG **fitted to the body at
// 100%** (aspect kept, scaled up when the diagram is small),
// scrollable in both directions when it outgrows the body — the image
// wrapper's auto margins center it while it fits and collapse to zero
// when it overflows, so the top and left edges stay reachable. A
// backdrop click, Escape and ✕ close it; the modal occludes the
// backdrop, so a click inside never dismisses.
/// Zoom backdrop (light): mockup `.overlay` gray-900 at 55% (`rgba`
/// takes 0xRRGGBBAA). Issue #80: stays built-in, like `BACKDROP` — not
/// one of the 13 themed chrome keys. The modal bar's former
/// `ZOOM_BAR_BG` constant is gone: the bar reads the resolved
/// `keycap_bg` (the mockup `.mbar` gives both the same `#f9fafb` in
/// light). Issue #133 added the dark sibling [`ZOOM_BACKDROP_DARK`].
pub(crate) const ZOOM_BACKDROP: u32 = 0x1118278C;
/// Issue #133 (design §5.3): the dark-variant scrim — the mockup's
/// `rgba(10, 12, 16, 0.72)`, darker than the light scrim so the dimmed
/// column keeps its contrast on dark surfaces. Selected from the active
/// variant by [`zoom_backdrop`]; like [`ZOOM_BACKDROP`] it stays
/// built-in chrome (issue #80), not one of the themed keys.
pub(crate) const ZOOM_BACKDROP_DARK: u32 = 0x0A0C10B8;
/// Issue #98: the backdrop insets the modal by this much on each side —
/// the modal fills the document column instead of the mockup's fixed
/// 720×600 panel (whose `ZOOM_PANEL_W`/`ZOOM_PANEL_MAX_H` constants are
/// deleted with it).
pub(crate) const ZOOM_BACKDROP_INSET_PX: f32 = 32.0;
/// The modal body's own padding; `zoom_body_fit` reserves it on every
/// side, so the two may never drift apart.
const ZOOM_BODY_PADDING_PX: f32 = 24.0;
/// Conservative reserve for the modal bar's height in
/// `zoom_body_fit`: the bar is `py(8)` + a `text_sm` row + a 1px border
/// + button chrome, and the row height rides platform font metrics.
/// 56px is never reached by a 14px `text_sm` row on any bundled font —
/// an over-reserve only makes the fit smaller, so the diagram always
/// fits the real body.
const ZOOM_BAR_RESERVE_PX: f32 = 56.0;
/// Degenerate fallback: the image width used when a diagram's PNG
/// header cannot be read (the render engines only emit valid PNGs —
/// this is paranoia, not policy). Issue #98: 100% zoom no longer means
/// this width; it means "the diagram fitted to the modal body".
pub(crate) const ZOOM_BASE_PX: f32 = 544.0;

pub(crate) const ZOOM_STEP_PCT: u32 = 25;

pub(crate) const ZOOM_MIN_PCT: u32 = 25;

pub(crate) const ZOOM_MAX_PCT: u32 = 400;

pub(crate) const ZOOM_DEFAULT_PCT: u32 = 100;
/// Modal-bar label and control glyphs (mockup `.mbar`: title, `.z` −/+,
/// percentage readout, `.x` "✕ Close").
pub(crate) const ZOOM_LABEL_PLANTUML: &str = "PlantUML diagram";

pub(crate) const ZOOM_LABEL_MERMAID: &str = "Mermaid diagram";

pub(crate) const ZOOM_OUT_GLYPH: &str = "−";

pub(crate) const ZOOM_IN_GLYPH: &str = "+";

pub(crate) const ZOOM_CLOSE_GLYPH: &str = "✕ Close";

/// Zoom percentage after one `dir` click (pure; unit-tested below):
/// ±[`ZOOM_STEP_PCT`] per click, clamped to [`ZOOM_MIN_PCT`]..=[`ZOOM_MAX_PCT`].
pub(crate) fn zoom_step(pct: u32, dir: i32) -> u32 {
    let delta = dir.unsigned_abs() * ZOOM_STEP_PCT;
    if dir < 0 {
        pct.saturating_sub(delta).max(ZOOM_MIN_PCT)
    } else {
        pct.saturating_add(delta).min(ZOOM_MAX_PCT)
    }
}

/// Issue #133 (design §5.3): the backdrop scrim for a variant (pure;
/// unit-tested in `app/tests.rs`) — light keeps the mockup's gray-900
/// at 55% ([`ZOOM_BACKDROP`]); dark uses the mockup's darker
/// `rgba(10, 12, 16, 0.72)` ([`ZOOM_BACKDROP_DARK`]).
pub(crate) fn zoom_backdrop(variant: VariantKind) -> u32 {
    match variant {
        VariantKind::Dark => ZOOM_BACKDROP_DARK,
        VariantKind::Light => ZOOM_BACKDROP,
    }
}

/// Intrinsic (width, height) from a PNG's IHDR header (bytes 16..24) —
/// the same read the headless `png_size` helper does. `None` for input
/// that is not a PNG; callers fall back instead of panicking (UI paths
/// never panic).
pub(crate) fn png_dims(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() <= 24 || &bytes[1..4] != b"PNG" {
        return None;
    }
    Some((
        u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]),
        u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]),
    ))
}

/// The zoom modal body's content box for a window (issue #98): the
/// document column (window minus [`MODE_BAR_H`] and the explorer pane
/// from [`explorer_width`]) inset by the 32px backdrop padding, minus
/// the modal's 1px border and the body's [`ZOOM_BODY_PADDING_PX`] on
/// every side, minus the conservative [`ZOOM_BAR_RESERVE_PX`] for the
/// modal bar. The reserve only ever makes the fit smaller than the
/// real body, so a diagram fitted to this box always fits.
pub(crate) fn zoom_body_fit(window_w: f32, window_h: f32) -> Size<f32> {
    let column_w = window_w - explorer_width(window_w);
    let column_h = window_h - MODE_BAR_H;
    let chrome = 2.0 * (ZOOM_BACKDROP_INSET_PX + 1.0 + ZOOM_BODY_PADDING_PX);
    Size {
        width: (column_w - chrome).max(1.0),
        height: (column_h - chrome - ZOOM_BAR_RESERVE_PX).max(1.0),
    }
}

/// The open diagram zoom viewer (issue #12, decision #6 option A): the
/// rendered PNG snapshot plus the current zoom percentage. The overlay
/// covers the document column; ✕ / Escape close it — the document
/// itself is never touched, so closing restores the previous view by
/// construction.
pub(crate) struct ZoomViewer {
    /// Modal-bar label ("PlantUML diagram" / "Mermaid diagram").
    label: &'static str,
    /// Rendered PNG bytes shown in the modal (frame-snapshot clone).
    image: Arc<[u8]>,
    /// The modal body's content box when the viewer opened (issue
    /// #98, [`zoom_body_fit`]): 100% zoom shows the diagram scaled to
    /// fit this box with its aspect ratio kept.
    fit: Size<f32>,
    /// Current zoom percentage; 100 = fitted to [`Self::fit`].
    zoom_pct: u32,
}

impl SlateApp {
    /// The zoomable diagram this block renders, if any: a
    /// `plantuml`/`mermaid` fence whose PNG is ready in the frame's
    /// snapshots. `None` for every other block — and for diagram fences
    /// still rendering or failed, which keep the issue #10
    /// click-to-edit behavior.
    pub(crate) fn diagram_image(
        block: &Block,
        diagrams: &plantuml::Diagrams,
        surfaces: &surfaces::Surfaces,
    ) -> Option<(&'static str, Arc<[u8]>)> {
        let Block::CodeBlock { info, text, .. } = block else {
            return None;
        };
        if plantuml::is_plantuml(info.as_deref()) {
            return match diagrams.view(text) {
                plantuml::DiagramView::Image(bytes) => Some((ZOOM_LABEL_PLANTUML, bytes)),
                _ => None,
            };
        }
        if surfaces::is_mermaid(info.as_deref()) {
            return match surfaces.view(surfaces::SurfaceKind::Mermaid, text) {
                surfaces::RenderView::Image(bytes) => Some((ZOOM_LABEL_MERMAID, bytes)),
                _ => None,
            };
        }
        None
    }

    /// Fresh diagram lookup for the click path: re-parse the buffer and
    /// take fresh engine snapshots, so a diagram that finished rendering
    /// since the last frame is zoomable immediately.
    pub(crate) fn current_diagram_image(
        &mut self,
        i: usize,
        cx: &mut Context<Self>,
    ) -> Option<(&'static str, Arc<[u8]>)> {
        // Issue #71: the parse cache and the engine snapshots live in
        // the preview view; one update takes the fresh blocks and both
        // snapshots together.
        // Issue #170: the remote-images setting rides the snapshot —
        // the same value the render path reads per frame.
        let remote_images = self.remote_images;
        let (blocks, diagrams, surfaces) = self.preview_view.update(cx, |pv, cx| {
            let blocks = pv.preview_blocks(cx);
            // Issue #131: fresh engine snapshots under the frame's
            // theme — the click path must resolve the same cache keys
            // the render path wrote.
            let theme = pv.diagram_theme(cx);
            let base_dir = pv.document_base_dir(cx);
            (
                blocks,
                pv.plantuml.snapshot(&theme),
                pv.surfaces
                    .snapshot(&theme, base_dir.as_deref(), remote_images),
            )
        });
        let block = blocks.get(i)?;
        Self::diagram_image(block, &diagrams, &surfaces)
    }

    /// Full Rendered row click: a diagram block with a ready PNG opens
    /// the zoom viewer (issue #12; fitted to the modal body, issue
    /// #98); everything else opens inline block editing (issue #10) —
    /// including diagram fences that are still rendering or failed,
    /// whose sources stay editable.
    pub(crate) fn on_block_click(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((label, image)) = self.current_diagram_image(i, cx) {
            // Issue #98: 100% zoom means "fitted to the modal body",
            // so the open computes the body's content box from the
            // window geometry — the shared explorer/mode-bar sources
            // keep that computation in sync with the real layout.
            let bounds = window.bounds().size;
            let fit = zoom_body_fit(f32::from(bounds.width), f32::from(bounds.height));
            self.zoom_viewer = Some(ZoomViewer {
                label,
                image,
                fit,
                zoom_pct: ZOOM_DEFAULT_PCT,
            });
            cx.notify();
            return;
        }
        self.start_block_edit(i, window, cx);
    }

    /// − button: step the zoom percentage down ([`zoom_step`]).
    pub(crate) fn zoom_out(&mut self, cx: &mut Context<Self>) {
        if let Some(viewer) = &mut self.zoom_viewer {
            viewer.zoom_pct = zoom_step(viewer.zoom_pct, -1);
            cx.notify();
        }
    }

    /// + button: step the zoom percentage up ([`zoom_step`]).
    pub(crate) fn zoom_in(&mut self, cx: &mut Context<Self>) {
        if let Some(viewer) = &mut self.zoom_viewer {
            viewer.zoom_pct = zoom_step(viewer.zoom_pct, 1);
            cx.notify();
        }
    }

    /// ✕ button / Escape / backdrop click: close the viewer (issue
    /// #98 added the backdrop click; the modal's `occlude` keeps a
    /// click inside from reaching it). The document was never
    /// modified, so closing simply restores the previous view.
    pub(crate) fn close_zoom_viewer(&mut self, cx: &mut Context<Self>) {
        if self.zoom_viewer.take().is_some() {
            cx.notify();
        }
    }

    /// Diagram zoom viewer modal (issue #12, decision #6 option A;
    /// reworked by issue #98): a modal that fills the document column
    /// with a 32px inset — bar with the diagram label, − / percentage /
    /// + zoom controls and ✕ Close; the body shows the PNG fitted to
    /// the body at 100% (aspect kept, scaled up when small),
    /// scrollable in both directions when it outgrows the body. A
    /// backdrop click, Escape and ✕ close it; the modal occludes the
    /// backdrop, so a click inside never dismisses. Issue #133 (design
    /// §5.3): the body's canvas paints the active preview palette's
    /// `bg` and the scrim is selected from the active variant — both
    /// read per frame from the `preview_palette` snapshot, so the
    /// viewer carries no theme state.
    pub(crate) fn zoom_viewer_overlay(&self) -> AnyElement {
        let Some(viewer) = self.zoom_viewer.as_ref() else {
            return div().id("zoom-viewer-none").into_any_element();
        };
        let c = self.theme_colors;
        // Issue #133 (design §5.3): the modal body's canvas paints the
        // active preview palette's `bg` — the same expression the
        // inline `figure_card()` card face paints (#132) — so themed
        // transparent PNGs match the inline rendering identically,
        // custom themes included (a custom theme's `preview.bg` can
        // differ from its chrome `surface`). The scrim is variant-aware;
        // `Palette.dark` is exactly the active `VariantKind` (the
        // resolved theme's kind). Both read the per-frame snapshot
        // refreshed in `Render::render`, so the viewer carries no theme
        // state: a flip while it is closed makes the next open render
        // in the new theme.
        let variant = if self.preview_palette.dark {
            VariantKind::Dark
        } else {
            VariantKind::Light
        };
        let entity = self.entity.clone();

        let zoom_button = |id: &'static str, glyph: &'static str, dir: i32| {
            let e = entity.clone();
            div()
                .id(id)
                .px(px(8.))
                .py(px(1.))
                .rounded_sm()
                .border_1()
                .border_color(rgb(c.control_border))
                .bg(rgb(c.surface))
                .text_sm()
                .text_color(rgb(c.ink))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(c.hover_wash)))
                .child(glyph)
                .on_click(move |_, _, cx| {
                    e.update(cx, |this, cx| {
                        if dir < 0 {
                            this.zoom_out(cx)
                        } else {
                            this.zoom_in(cx)
                        }
                    })
                })
                .into_any_element()
        };
        let close_button = {
            let e = entity.clone();
            div()
                .id("zoom-close")
                // Issue #98: test-build probe for the ✕-click test.
                .debug_selector(|| "zoom-close".to_string())
                .px(px(8.))
                .py(px(1.))
                .rounded_sm()
                .border_1()
                .border_color(rgb(c.control_border))
                .bg(rgb(c.surface))
                .text_sm()
                .text_color(rgb(c.ink))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(c.hover_wash)))
                .child(ZOOM_CLOSE_GLYPH)
                .on_click(move |_, _, cx| e.update(cx, |this, cx| this.close_zoom_viewer(cx)))
                .into_any_element()
        };

        // Issue #98: 100% means "fitted to the modal body" — the
        // diagram scales to the body box computed when the viewer
        // opened (aspect kept, scaled up when small); +/− step that
        // fit size by 25% within the 25–400% limits. Both dimensions
        // are set explicitly: an `img` element measures from its
        // decoded texture, which a headless test window never has —
        // an explicit aspect-matched box renders identically in the
        // real window and stays measurable in tests.
        let (fit_w, fit_h) = match png_dims(&viewer.image) {
            Some((w, h)) if w > 0 && h > 0 => {
                let scale = (viewer.fit.width / w as f32).min(viewer.fit.height / h as f32);
                (w as f32 * scale, h as f32 * scale)
            }
            // Defensive: a PNG we could not read a size from. A
            // square box keeps the modal sane; the viewer only ever
            // opens with bytes plantuml actually rendered.
            _ => (ZOOM_BASE_PX, ZOOM_BASE_PX),
        };
        let image_width = (fit_w * viewer.zoom_pct as f32 / 100.0).max(1.0);
        let image_height = (fit_h * viewer.zoom_pct as f32 / 100.0).max(1.0);

        // Issue #98: center the image only while it fits the body.
        // Taffy does not collapse auto margins on overflow — it
        // centers the overflowing item anyway, pushing the top/left
        // edges out of scroll reach. An overflowing wrapper sits at
        // the content's start corner instead (the body is
        // `items_start`, so nothing stretches it), where scrolling
        // reaches every edge.
        let fits_body = image_width <= viewer.fit.width && image_height <= viewer.fit.height;
        let mut image_wrap = div()
            .id("zoom-image-wrap")
            // Issue #98: test-build probe — the wrapper shrink-wraps
            // the image, so its bounds are the image's bounds.
            .debug_selector(|| "zoom-image".to_string());
        if fits_body {
            image_wrap = image_wrap.m_auto();
        }
        let image_wrap = image_wrap.child(
            img(ImageSource::Image(Arc::new(Image::from_bytes(
                ImageFormat::Png,
                viewer.image.to_vec(),
            ))))
            .w(px(image_width))
            .h(px(image_height)),
        );

        div()
            .id("zoom-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            // Issue #133: the scrim follows the active variant — dark
            // gets the mockup's darker `rgba(10, 12, 16, 0.72)`.
            .bg(rgba(zoom_backdrop(variant)))
            // Issue #98: the modal fills the column with a 32px inset;
            // the backdrop occludes so a dismissing click never also
            // reaches the document behind it.
            .p(px(ZOOM_BACKDROP_INSET_PX))
            .occlude()
            .on_click({
                let e = entity.clone();
                move |_, _, cx| e.update(cx, |this, cx| this.close_zoom_viewer(cx))
            })
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("zoom-modal")
                    .debug_selector(|| "zoom-modal".to_string())
                    .size_full()
                    // Issue #98: the modal occludes the backdrop, so a
                    // click inside it never dismisses (the theme
                    // picker's pattern — gpui's hit test stops
                    // collecting behind an occluding element).
                    .occlude()
                    .flex()
                    .flex_col()
                    .rounded(px(10.))
                    .shadow_2xl()
                    .border_1()
                    .border_color(rgb(c.hairline))
                    .bg(rgb(c.surface))
                    .overflow_hidden()
                    .child(
                        div()
                            .id("zoom-modal-bar")
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .px(px(12.))
                            .py(px(8.))
                            .border_b_1()
                            .border_color(rgb(c.hairline))
                            // Issue #80: the modal bar reads the resolved
                            // `keycap_bg` (the former light-only
                            // `ZOOM_BAR_BG` constant is deleted; the
                            // mockup gives bar and keycap the same value).
                            .bg(rgb(c.keycap_bg))
                            .text_sm()
                            .text_color(rgb(c.ink))
                            .child(div().id("zoom-label").child(viewer.label))
                            .child(zoom_button("zoom-out", ZOOM_OUT_GLYPH, -1))
                            .child(div().id("zoom-pct").child(format!("{}%", viewer.zoom_pct)))
                            .child(zoom_button("zoom-in", ZOOM_IN_GLYPH, 1))
                            .child(div().flex_1())
                            .child(close_button),
                    )
                    .child(
                        div()
                            .id("zoom-modal-body")
                            .debug_selector(|| "zoom-modal-body".to_string())
                            .flex_1()
                            .p(px(ZOOM_BODY_PADDING_PX))
                            // Issue #98: items_start (not center) —
                            // an overflowing image keeps its top and
                            // left edges at the content corner, where
                            // scrolling can reach them; the wrapper's
                            // auto margins (applied only while it
                            // fits) do the centering.
                            .flex()
                            .items_start()
                            // Issue #133: the canvas is the preview
                            // palette's `bg` — identical to the inline
                            // `figure_card()` card face, so the themed
                            // transparent PNG blends into it in both
                            // themes (design §5.3).
                            .bg(rgb(self.preview_palette.bg))
                            .overflow_x_scroll()
                            .overflow_y_scroll()
                            .child(image_wrap),
                    )
                    .into_any_element(),
            )
            .into_any_element()
    }
}
