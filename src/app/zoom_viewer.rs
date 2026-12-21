use gpui::{
    div, img, px, rgb, AnyElement, ImageSource,
    InteractiveElement, IntoElement, ParentElement, Styled, Window,
};
use super::*;

// ----- diagram zoom viewer (issue #12; design doc §5.7, decision #6
// option A) -------------------------------------------------------------
//
// Mockup `diagram-zoom-option-a.html`: dimmed backdrop over the
// document column, centered 720px panel — bar with the diagram label,
// − / percentage / + zoom controls and ✕ Close; body with the PNG
// scaled to `zoom_pct` × the figure width. Escape and ✕ close; the
// backdrop is deliberately not click-dismissed (mockup notes: "one
// Escape/✕ to return").
/// Zoom backdrop: mockup `.overlay` gray-900 at 55% (`rgba` takes 0xRRGGBBAA).
pub(crate) const ZOOM_BACKDROP: u32 = 0x1118278C;
/// Modal bar background (mockup `.mbar`: `#f9fafb`).

/// Modal bar background (mockup `.mbar`: `#f9fafb`).
pub(crate) const ZOOM_BAR_BG: u32 = 0xf9fafb;
/// Modal panel: mockup `.modal` width 720px; the max height keeps the
/// panel on-screen at 400% zoom (the body scrolls instead).

/// Modal panel: mockup `.modal` width 720px; the max height keeps the
/// panel on-screen at 400% zoom (the body scrolls instead).
pub(crate) const ZOOM_PANEL_W: f32 = 720.0;

pub(crate) const ZOOM_PANEL_MAX_H: f32 = 600.0;
/// 100% zoom = the figure-card width diagrams render at in the document
/// column (`markdown_render` COL_MAX); steps of 25%, clamped 25–400%.

/// 100% zoom = the figure-card width diagrams render at in the document
/// column (`markdown_render` COL_MAX); steps of 25%, clamped 25–400%.
pub(crate) const ZOOM_BASE_PX: f32 = 544.0;

pub(crate) const ZOOM_STEP_PCT: u32 = 25;

pub(crate) const ZOOM_MIN_PCT: u32 = 25;

pub(crate) const ZOOM_MAX_PCT: u32 = 400;

pub(crate) const ZOOM_DEFAULT_PCT: u32 = 100;
/// Modal-bar label and control glyphs (mockup `.mbar`: title, `.z` −/+,
/// percentage readout, `.x` "✕ Close").

/// Modal-bar label and control glyphs (mockup `.mbar`: title, `.z` −/+,
/// percentage readout, `.x` "✕ Close").
pub(crate) const ZOOM_LABEL_PLANTUML: &str = "PlantUML diagram";

pub(crate) const ZOOM_LABEL_MERMAID: &str = "Mermaid diagram";

pub(crate) const ZOOM_OUT_GLYPH: &str = "−";

pub(crate) const ZOOM_IN_GLYPH: &str = "+";

pub(crate) const ZOOM_CLOSE_GLYPH: &str = "✕ Close";

/// Zoom percentage after one `dir` click (pure; unit-tested below):
/// ±[`ZOOM_STEP_PCT`] per click, clamped to [`ZOOM_MIN_PCT`]..=[`ZOOM_MAX_PCT`].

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

// ----- quiet empty-state copy + close-flow logic (pure, no GPUI) -------
//
// The constants and decision logic live in `close_flow` so their unit
// tests never expand against gpui's macro-heavy prelude.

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
    /// Current zoom percentage; 100 = [`ZOOM_BASE_PX`] figure width.
    zoom_pct: u32,
}

/// The root application view.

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
        let blocks = self.preview_blocks(cx);
        let block = blocks.get(i)?;
        let diagrams = self.plantuml.snapshot();
        let surfaces = self.surfaces.snapshot();
        Self::diagram_image(block, &diagrams, &surfaces)
    }

    /// Full Rendered row click: a diagram block with a ready PNG opens
    /// the zoom viewer (issue #12); everything else opens inline block
    /// editing (issue #10) — including diagram fences that are still
    /// rendering or failed, whose sources stay editable.
    pub(crate) fn on_block_click(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((label, image)) = self.current_diagram_image(i, cx) {
            self.zoom_viewer = Some(ZoomViewer {
                label,
                image,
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

    /// ✕ button / Escape: close the viewer. The document was never
    /// modified, so closing simply restores the previous view.
    pub(crate) fn close_zoom_viewer(&mut self, cx: &mut Context<Self>) {
        if self.zoom_viewer.take().is_some() {
            cx.notify();
        }
    }

    /// Diagram zoom viewer modal (issue #12, decision #6 option A;
    /// mockup `diagram-zoom-option-a.html`): a centered 720px panel —
    /// bar with the diagram label, − / percentage / + zoom controls and
    /// ✕ Close; the body shows the PNG at `zoom_pct` × the figure
    /// width, scrollable when it outgrows the panel. Escape and ✕
    /// close it; the backdrop is deliberately not click-dismissed.
    pub(crate) fn zoom_viewer_overlay(&self) -> AnyElement {
        let Some(viewer) = self.zoom_viewer.as_ref() else {
            return div().id("zoom-viewer-none").into_any_element();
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
                .border_color(rgb(CONTROL_BORDER))
                .bg(rgb(SURFACE))
                .text_sm()
                .text_color(rgb(INK))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(HOVER_WASH)))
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
                .px(px(8.))
                .py(px(1.))
                .rounded_sm()
                .border_1()
                .border_color(rgb(CONTROL_BORDER))
                .bg(rgb(SURFACE))
                .text_sm()
                .text_color(rgb(INK))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(HOVER_WASH)))
                .child(ZOOM_CLOSE_GLYPH)
                .on_click(move |_, _, cx| e.update(cx, |this, cx| this.close_zoom_viewer(cx)))
                .into_any_element()
        };

        div()
            .id("zoom-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(rgba(ZOOM_BACKDROP))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("zoom-modal")
                    .w(px(ZOOM_PANEL_W))
                    .max_h(px(ZOOM_PANEL_MAX_H))
                    .flex()
                    .flex_col()
                    .rounded(px(10.))
                    .shadow_2xl()
                    .border_1()
                    .border_color(rgb(HAIRLINE))
                    .bg(rgb(SURFACE))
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
                            .border_color(rgb(HAIRLINE))
                            .bg(rgb(ZOOM_BAR_BG))
                            .text_sm()
                            .text_color(rgb(INK))
                            .child(div().id("zoom-label").child(viewer.label))
                            .child(zoom_button("zoom-out", ZOOM_OUT_GLYPH, -1))
                            .child(
                                div()
                                    .id("zoom-pct")
                                    .child(format!("{}%", viewer.zoom_pct)),
                            )
                            .child(zoom_button("zoom-in", ZOOM_IN_GLYPH, 1))
                            .child(div().flex_1())
                            .child(close_button),
                    )
                    .child(
                        div()
                            .id("zoom-modal-body")
                            .flex_1()
                            .p(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgb(SURFACE))
                            .overflow_x_scroll()
                            .overflow_y_scroll()
                            .child(
                                img(ImageSource::Image(Arc::new(Image::from_bytes(
                                    ImageFormat::Png,
                                    viewer.image.to_vec(),
                                ))))
                                .w(px(ZOOM_BASE_PX * viewer.zoom_pct as f32 / 100.0)),
                            ),
                    )
                    .into_any_element(),
            )
            .into_any_element()
    }

}
