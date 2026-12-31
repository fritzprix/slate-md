//! Issue #98: the diagram zoom viewer (completion wake, fit/scale,
//! edge reachability, backdrop click).

use super::helpers::{
    SETTLE_LIMIT_ATTEMPTS, cleanup_temp_md, draw_frame, open_file, png_size, px_f32, seed,
    write_temp_md,
};
use crate::app::SlateApp;
use crate::app::preview_view::RENDER_WAKE_POLL;
use crate::plantuml::DiagramView;
use crate::surfaces::{RenderView, SurfaceKind};
use crate::{CancelMenu, ModeRendered};
use gpui::{Entity, Modifiers, Point, Size, TestAppContext, VisualTestContext, px};
use std::sync::Arc;
use std::time::Duration;

// ----- issue #98: diagram zoom viewer ------------------------------------
//
// Probe mechanics: the overlay tags the modal, the scroll body and the
// diagram image wrapper with `.debug_selector(...)` (and
// `document_column` tags the column itself), so
// `VisualTestContext::debug_bounds` reads their laid-out bounds after
// `draw_frame`. The viewer opens through the real Full Rendered
// row-click path (`on_block_click`) against a native PlantUML sequence
// diagram — plantuml-core renders it without a JVM (issue #47), so the
// settle pump works on every CI platform.

/// A minimal sequence diagram — one of the families plantuml-core
/// renders natively, and small enough that the modal's fit scales it
/// up (issue #98's readability requirement). The engine keys on this
/// exact source string; the markdown parser strips the trailing
/// newline, so [`open_zoom_viewer`] must keep the fence content
/// byte-identical to this constant.
pub(super) const ZOOM_SRC: &str = "@startuml\nA->B\n@enduml";

/// Issue #151: a plantuml completion that lands after the submitting
/// frame must reach the cached Split Edit preview through the render
/// wake alone. The loop below never calls the engine's `poll()`
/// itself — the manual pump [`settle_plantuml_png`] uses is exactly
/// what masked the bug: one real `draw_frame` submits the job and
/// arms the wake, then only the executor clock advances until the
/// wake's own poll settles the render and repaints.
#[gpui::test]
fn plantuml_completion_wakes_preview_without_manual_poll(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md("wake151.md", &format!("```plantuml\n{ZOOM_SRC}\n```\n"));
    open_file(&app, cx, &file);

    // One real frame: `PreviewView::render` (the default Split Edit
    // mode) feeds the engine and arms the render wake.
    draw_frame(&app, cx);
    let pending_after_submit = cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell
                .preview_view
                .update(shell_cx, |pv, _| pv.plantuml.has_pending())
        })
    });
    assert!(
        pending_after_submit,
        "the plantuml job must be in flight after the submitting frame"
    );

    // No further frames and no manual `poll()`: only the wake task —
    // fired by advancing the executor clock — can drain the engine.
    let mut settled = false;
    for _ in 0..SETTLE_LIMIT_ATTEMPTS {
        cx.background_executor
            .advance_clock(RENDER_WAKE_POLL + Duration::from_millis(10));
        cx.run_until_parked();
        let image = cx.update(|_, app_cx| {
            app.update(app_cx, |shell, shell_cx| {
                shell.preview_view.update(shell_cx, |pv, pv_cx| {
                    let theme = pv.diagram_theme(pv_cx);
                    matches!(
                        pv.plantuml.snapshot(&theme).view(ZOOM_SRC),
                        DiagramView::Image(_)
                    )
                })
            })
        });
        if image {
            settled = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        settled,
        "the plantuml render never reached the preview through the wake"
    );

    // One final wake tick: whichever ordering produced the settle —
    // the wake's own poll drained the engine, or a repaint's inline
    // pump got there first — the wake now observes the drained
    // engines, disarms (a stale `Some` would block re-arming for the
    // next submission), and exits. A subsequent real frame then
    // repaints the settled image without panic.
    cx.background_executor
        .advance_clock(RENDER_WAKE_POLL + Duration::from_millis(10));
    cx.run_until_parked();
    let state = cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.preview_view.update(shell_cx, |pv, _| {
                (
                    pv.render_wake.is_none(),
                    pv.plantuml.has_pending(),
                    pv.surfaces.has_pending(),
                )
            })
        })
    });
    assert!(
        state.0,
        "the render wake must disarm itself once nothing is pending"
    );
    assert!(
        !state.1 && !state.2,
        "both engines must be drained after settling"
    );
    draw_frame(&app, cx);
    cx.run_until_parked();

    cleanup_temp_md(&file);
}

/// Issue #151 (surfaces side): the same wake-driven settle for the
/// offline math engine — no manual `poll()` anywhere, so the render
/// wake alone must deliver the completion to the cached preview.
#[gpui::test]
fn math_completion_wakes_preview_without_manual_poll(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    // Issue #234 (CI hardening): the payload must still be in flight
    // across the submitting frame when the math engine is warm — an
    // earlier test in the same process pays latex-rust's one-time init,
    // after which `x^2` rendered in ~1 ms and could settle inside the
    // frame's second paint pass, before this assert. A long polynomial
    // (same `^`/digit syntax family, so parse and render behavior are
    // proven) keeps the job far beyond the paint window on every
    // runner; the settle loop below is unchanged.
    let source =
        "x^{10} + 2x^{9} - 3x^{8} + 4x^{7} - 5x^{6} + 6x^{5} - 7x^{4} + 8x^{3} - 9x^{2} + 10x - 11";
    let file = write_temp_md("wake151-math.md", &format!("$${source}$$\n"));
    open_file(&app, cx, &file);

    draw_frame(&app, cx);
    let pending_after_submit = cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell
                .preview_view
                .update(shell_cx, |pv, _| pv.surfaces.has_pending())
        })
    });
    assert!(
        pending_after_submit,
        "the math job must be in flight after the submitting frame"
    );

    let mut settled = false;
    for _ in 0..SETTLE_LIMIT_ATTEMPTS {
        cx.background_executor
            .advance_clock(RENDER_WAKE_POLL + Duration::from_millis(10));
        cx.run_until_parked();
        let image = cx.update(|_, app_cx| {
            app.update(app_cx, |shell, shell_cx| {
                let remote_images = shell.remote_images;
                shell.preview_view.update(shell_cx, |pv, pv_cx| {
                    let theme = pv.diagram_theme(pv_cx);
                    let base_dir = pv.document_base_dir(pv_cx);
                    matches!(
                        pv.surfaces
                            .snapshot(&theme, base_dir.as_deref(), remote_images)
                            .view(SurfaceKind::MathDisplay, source),
                        RenderView::Image(_)
                    )
                })
            })
        });
        if image {
            settled = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        settled,
        "the math render never reached the preview through the wake"
    );

    // One final wake tick (same ordering argument as the plantuml
    // test), then the wake must be disarmed and both engines drained.
    cx.background_executor
        .advance_clock(RENDER_WAKE_POLL + Duration::from_millis(10));
    cx.run_until_parked();
    let state = cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.preview_view.update(shell_cx, |pv, _| {
                (
                    pv.render_wake.is_none(),
                    pv.plantuml.has_pending(),
                    pv.surfaces.has_pending(),
                )
            })
        })
    });
    assert!(
        state.0,
        "the render wake must disarm itself once nothing is pending"
    );
    assert!(
        !state.1 && !state.2,
        "both engines must be drained after settling"
    );

    cleanup_temp_md(&file);
}

/// Drives the app's PlantUML engine until `source` resolves to PNG
/// bytes — the same `ensure_requests` → `poll` → `snapshot` pump
/// `PreviewView::render` runs every frame, mirroring
/// [`settle_math_png`].
pub(super) fn settle_plantuml_png(
    app: &Entity<SlateApp>,
    cx: &mut VisualTestContext,
    source: &str,
) -> Arc<[u8]> {
    let blocks = cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell
                .preview_view
                .update(shell_cx, |pv, pv_cx| pv.preview_blocks(pv_cx))
        })
    });
    for attempt in 0..SETTLE_LIMIT_ATTEMPTS {
        let view = cx.update(|_, app_cx| {
            app.update(app_cx, |shell, shell_cx| {
                shell.preview_view.update(shell_cx, |pv, pv_cx| {
                    let theme = pv.diagram_theme(pv_cx);
                    pv.plantuml.ensure_requests(&blocks, &theme);
                    pv.plantuml.poll();
                    pv.plantuml.snapshot(&theme).view(source)
                })
            })
        });
        match view {
            DiagramView::Image(bytes) => return bytes,
            DiagramView::Pending => {}
            DiagramView::Unavailable(unavailable) => {
                panic!("plantuml engine unavailable: {}", unavailable.hint())
            }
        }
        if attempt % 50 == 49 {
            cx.run_until_parked();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!(
        "plantuml did not settle within {} s",
        SETTLE_LIMIT_ATTEMPTS / 100
    );
}

/// Opens the zoom viewer through the real path: a temp document with
/// one diagram fence, Full Rendered mode, the native engine settled,
/// then the block-row click — followed by one drawn frame so the
/// overlay's probed bounds exist. Returns the settled PNG.
pub(super) fn open_zoom_viewer(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> Arc<[u8]> {
    let file = write_temp_md("zoom98.md", &format!("```plantuml\n{ZOOM_SRC}\n```\n"));
    open_file(app, cx, &file);
    cx.dispatch_action(ModeRendered);
    let png = settle_plantuml_png(app, cx, ZOOM_SRC);
    cx.update(|window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.on_block_click(0, window, shell_cx)
        })
    });
    draw_frame(app, cx);
    cleanup_temp_md(&file);
    png
}

/// The viewer's open state, read through the shell's field (this test
/// module is a descendant of `app`, where the field is declared).
pub(super) fn viewer_open(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> bool {
    cx.update(|_, app_cx| app.read(app_cx).zoom_viewer.is_some())
}

/// Issue #98 (acceptance 1): the zoom modal fills the document column
/// with about 32px of inset on each side — and follows a window
/// resize.
#[gpui::test]
fn zoom_modal_fills_document_column(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    open_zoom_viewer(&app, cx);

    let assert_inset = |cx: &mut VisualTestContext| {
        let column = cx.debug_bounds("document-column").expect("column probed");
        let modal = cx.debug_bounds("zoom-modal").expect("modal probed");
        let (cw, ch) = (px_f32(column.size.width), px_f32(column.size.height));
        let (mw, mh) = (px_f32(modal.size.width), px_f32(modal.size.height));
        assert!((cw - mw - 64.0).abs() < 1.5, "column {cw} vs modal {mw}");
        assert!((ch - mh - 64.0).abs() < 1.5, "column {ch} vs modal {mh}");
        let ox = px_f32(modal.origin.x) - px_f32(column.origin.x);
        let oy = px_f32(modal.origin.y) - px_f32(column.origin.y);
        assert!((ox - 32.0).abs() < 1.5, "left inset {ox}");
        assert!((oy - 32.0).abs() < 1.5, "top inset {oy}");
    };
    assert_inset(cx);

    // The modal follows the window: resize and re-probe.
    cx.simulate_resize(Size {
        width: px(1440.),
        height: px(900.),
    });
    draw_frame(&app, cx);
    assert_inset(cx);
}

/// Issue #98 (acceptance 2): on open the diagram is fitted to the
/// modal body with its aspect ratio kept — and scaled up, so a small
/// diagram stays readable (the old 544px base is gone). The auto
/// margins center it while it fits (the issue's layout hypothesis,
/// confirmed by taffy 0.16.1's cross-axis auto-margin resolution).
#[gpui::test]
fn zoom_opens_fitted_and_scales_up(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let png = open_zoom_viewer(&app, cx);
    let (iw, ih) = png_size(&png);
    assert!(iw > 0 && ih > 0, "PNG header: {iw}x{ih}");

    let body = cx.debug_bounds("zoom-modal-body").expect("body probed");
    let image = cx.debug_bounds("zoom-image").expect("image probed");
    let (bx, by) = (px_f32(body.origin.x), px_f32(body.origin.y));
    let (bw, bh) = (px_f32(body.size.width), px_f32(body.size.height));
    let (ix, iy) = (px_f32(image.origin.x), px_f32(image.origin.y));
    let (sw, sh) = (px_f32(image.size.width), px_f32(image.size.height));

    // The test display is maximized (1920×1080), so the fitted body
    // is far wider than the old 544px base — this documents the
    // assumption the scale-up assertion below rests on.
    assert!(bw > 544.0 + 48.0, "body width {bw}");

    // Fits inside the body on all four sides (±2px).
    assert!(
        ix >= bx - 2.0 && iy >= by - 2.0,
        "origin ({ix},{iy}) vs body ({bx},{by})"
    );
    assert!(
        ix + sw <= bx + bw + 2.0 && iy + sh <= by + bh + 2.0,
        "extent ({ix},{iy},{sw},{sh}) vs body ({bx},{by},{bw},{bh})"
    );

    // Scaled up: far wider than the 544px figure base it replaced.
    assert!(sw > 544.0, "fit should scale a small diagram up, got {sw}");

    // Aspect ratio kept (the wrapper shrink-wraps the image).
    let scale = sw / iw as f32;
    assert!(
        (sh - ih as f32 * scale).abs() < 2.5,
        "aspect: {sw}x{sh} vs {iw}x{ih}"
    );

    // Auto-margin centering: the image's center coincides with the
    // body's center. The vertical tolerance carries the fit's
    // conservative bar reserve (a few px of slack), the horizontal
    // one is exact math.
    let dx = ((ix + sw / 2.0) - (bx + bw / 2.0)).abs();
    let dy = ((iy + sh / 2.0) - (by + bh / 2.0)).abs();
    assert!(dx < 4.0, "horizontal centering off by {dx}");
    assert!(dy < 16.0, "vertical centering off by {dy}");
}

/// Issue #98 (acceptance 4): zoomed past the body, the diagram's top
/// and left edges stay reachable at scroll offset zero — the image
/// wrapper carries auto margins only while it fits; an overflowing
/// wrapper sits at the content's start corner under the body's
/// `items_start` (taffy does not collapse auto margins on overflow —
/// it centers the overflowing item off-screen, the way the old
/// `items_center`/`justify_center` clipped the start edges). Right
/// and bottom edges are reachable by the same scroll range: the
/// body's scrollable extent is the content.
#[gpui::test]
fn zoomed_edges_stay_reachable(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    open_zoom_viewer(&app, cx);

    // 20 clicks × 25% clamp at the 400% cap — the fit size ×4.
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            for _ in 0..20 {
                shell.zoom_in(shell_cx);
            }
        })
    });
    draw_frame(&app, cx);

    let body = cx.debug_bounds("zoom-modal-body").expect("body probed");
    let image = cx.debug_bounds("zoom-image").expect("image probed");
    let bw = px_f32(body.size.width);
    let bh = px_f32(body.size.height);
    let sw = px_f32(image.size.width);
    let sh = px_f32(image.size.height);
    // The content overflows the body on at least one axis.
    assert!(sw > bw || sh > bh, "image {sw}x{sh} vs body {bw}x{bh}");
    // At scroll offset zero the top and left edges sit at or inside
    // the body's edges — the scroll container can reach them.
    let ix = px_f32(image.origin.x);
    let iy = px_f32(image.origin.y);
    assert!(
        ix >= px_f32(body.origin.x) - 2.0,
        "left edge clipped at {ix}"
    );
    assert!(
        iy >= px_f32(body.origin.y) - 2.0,
        "top edge clipped at {iy}"
    );
}

/// Issue #98 (acceptance 5): a backdrop click dismisses the viewer; a
/// click inside the modal does not; Escape and ✕ Close still do. The
/// ring click also proves the backdrop's `occlude` — a dismissing
/// click never also reaches the document behind it.
#[gpui::test]
fn backdrop_click_closes_and_modal_click_does_not(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    open_zoom_viewer(&app, cx);
    assert!(viewer_open(&app, cx), "viewer open after the row click");

    // A click in the 32px backdrop ring (left of the modal, mid
    // column height) dismisses.
    let column = cx.debug_bounds("document-column").expect("column probed");
    let ring = Point::new(
        px(px_f32(column.origin.x) + 16.0),
        px(px_f32(column.origin.y) + px_f32(column.size.height) / 2.0),
    );
    cx.simulate_click(ring, Modifiers::none());
    assert!(!viewer_open(&app, cx), "backdrop click closes");

    // Re-open; a click inside the modal (body center, over the
    // image) must not dismiss — the modal occludes the backdrop.
    open_zoom_viewer(&app, cx);
    assert!(viewer_open(&app, cx));
    let modal = cx.debug_bounds("zoom-modal").expect("modal probed");
    let inside = Point::new(
        px(px_f32(modal.origin.x) + px_f32(modal.size.width) / 2.0),
        px(px_f32(modal.origin.y) + px_f32(modal.size.height) / 2.0),
    );
    cx.simulate_click(inside, Modifiers::none());
    assert!(
        viewer_open(&app, cx),
        "click inside the modal does not close"
    );

    // ✕ Close still closes.
    let close = cx.debug_bounds("zoom-close").expect("close probed");
    let target = Point::new(
        px(px_f32(close.origin.x) + px_f32(close.size.width) / 2.0),
        px(px_f32(close.origin.y) + px_f32(close.size.height) / 2.0),
    );
    cx.simulate_click(target, Modifiers::none());
    assert!(!viewer_open(&app, cx), "✕ Close closes");

    // Escape still closes.
    open_zoom_viewer(&app, cx);
    cx.dispatch_action(CancelMenu);
    assert!(!viewer_open(&app, cx), "Escape closes");
}
