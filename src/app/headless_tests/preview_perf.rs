//! Issue #258: virtualized large-document preview — opening a ~300 KB
//! document must not lay out every block (viewport-only layout via the
//! gpui list), rapid file switches must supersede in-flight parses, and
//! the quiet loading chip must track the parse state.

use super::helpers::{cleanup_temp_md, draw_frame, open_file, seed, write_temp_md};
use crate::app::SlateApp;
use gpui::{Entity, TestAppContext, VisualTestContext};
use std::time::Duration;

/// A large document of `paragraphs` blank-line-separated paragraphs,
/// each ~75 chars — `marker` tags the content so tests can tell which
/// document a parsed tree came from. 4200 paragraphs ≈ 300 KB / 8400
/// lines, the scale named in the issue.
fn big_document(paragraphs: usize, marker: &str) -> String {
    (0..paragraphs)
        .map(|i| {
            format!(
                "{marker} paragraph {i}: words for the virtualization probe keep the buffer long.\n\n"
            )
        })
        .collect()
}

/// Pumps frames until the async parse settles (or the attempt budget
/// runs out), mirroring the `settle_math_png` drain pattern: park, draw
/// (which drives [`SlateApp`]'s preview_blocks pipeline), then probe
/// `parse_pending` / `parse_cache` on the view.
fn drain_until_preview_settles(
    app: &Entity<SlateApp>,
    cx: &mut VisualTestContext,
    limit: usize,
) -> bool {
    for _ in 0..limit {
        cx.run_until_parked();
        draw_frame(app, cx);
        let settled = cx.update(|_window, app_cx| {
            app.update(app_cx, |shell, shell_cx| {
                shell.preview_view.update(shell_cx, |pv, _| {
                    !pv.parse_pending && pv.parse_cache.is_some()
                })
            })
        });
        if settled {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// Issue #258 acceptance: opening a ~300 KB document lays out only the
/// viewport — the first block is measured, a far block is not, and the
/// laid-out count stays bounded (viewport + overdraw), proving the
/// freeze-causing whole-document layout is gone.
#[gpui::test]
fn large_doc_lays_out_only_viewport(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let paragraphs = 4200;
    let doc = big_document(paragraphs, "VLIST");
    assert!(
        doc.len() >= 250 * 1024,
        "probe document must be large: {} bytes",
        doc.len()
    );
    let file = write_temp_md("big-vlist.md", &doc);

    open_file(&app, cx, &file);
    assert!(
        drain_until_preview_settles(&app, cx, 400),
        "the async parse must settle"
    );

    cx.update(|_window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.preview_view.update(shell_cx, |pv, _| {
                let list = pv.preview_list.clone();
                assert_eq!(
                    list.item_count(),
                    paragraphs,
                    "every block is a list item (virtualized, not dropped)"
                );
                assert!(
                    list.bounds_for_item(0).is_some(),
                    "the first block must be laid out"
                );
                let far = paragraphs - 1;
                assert!(
                    list.bounds_for_item(far).is_none(),
                    "a far block must NOT be laid out (virtualization)"
                );
                let laid = (0..paragraphs)
                    .filter(|ix| list.bounds_for_item(*ix).is_some())
                    .count();
                assert!(
                    laid < 300,
                    "only viewport + overdraw blocks are laid out, got {laid}"
                );
            });
        });
    });
    cleanup_temp_md(&file);
}

/// Issue #258 acceptance: rapid file switching supersedes in-flight
/// parses — whichever document ends up open, its tree is the one the
/// cache (and the preview) ends up with; a late landing from the
/// abandoned document can never overwrite it.
#[gpui::test]
fn rapid_switch_supersedes_stale_parse(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let doc_a = big_document(4200, "ALPHA-A");
    let doc_b = big_document(4200, "MARKER-B");
    let file_a = write_temp_md("big-a.md", &doc_a);
    let file_b = write_temp_md("big-b.md", &doc_b);

    open_file(&app, cx, &file_a);
    draw_frame(&app, cx); // starts A's async parse
    open_file(&app, cx, &file_b); // supersedes before A lands

    assert!(
        drain_until_preview_settles(&app, cx, 400),
        "the superseding parse must settle"
    );
    let cached = cx.update(|_window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.preview_view.update(shell_cx, |pv, _| {
                pv.parse_cache
                    .as_ref()
                    .map(|(text, _)| text.contains("MARKER-B"))
            })
        })
    });
    assert_eq!(
        cached,
        Some(true),
        "the cache must hold the last-opened document's tree"
    );
    cleanup_temp_md(&file_a);
    cleanup_temp_md(&file_b);
}

/// Issue #258: the quiet loading chip shows exactly while a large
/// parse is in flight — the `parse_pending` flag drives it (the async
/// pipeline itself is covered by the supersede test above).
#[gpui::test]
fn loading_chip_tracks_parse_pending(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md("chip.md", "# Chip\n\nsmall document\n");
    open_file(&app, cx, &file);
    assert!(
        drain_until_preview_settles(&app, cx, 100),
        "the small doc parses synchronously"
    );
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("preview-loading").is_none(),
        "no chip while settled"
    );

    cx.update(|_window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.preview_view.update(shell_cx, |pv, _| pv.parse_pending = true);
        });
    });
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("preview-loading").is_some(),
        "the chip shows while the parse is pending"
    );

    cx.update(|_window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.preview_view.update(shell_cx, |pv, _| pv.parse_pending = false);
        });
    });
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("preview-loading").is_none(),
        "the chip clears when the parse settles"
    );
    cleanup_temp_md(&file);
}

/// Issue #258: a `#fragment` jump reaches a heading far below the fold
/// — the list scrolls to the unrendered item via its size hints, and
/// the heading's block becomes the laid-out one.
#[gpui::test]
fn fragment_jump_reaches_far_heading(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let mut doc = big_document(3000, "FAR");
    doc.push_str("\n# Target\n");
    let file = write_temp_md("far-heading.md", &doc);
    open_file(&app, cx, &file);
    assert!(
        drain_until_preview_settles(&app, cx, 400),
        "the async parse must settle"
    );
    draw_frame(&app, cx); // heading map rebuilt for this frame

    let target_ix = 3000;
    cx.update(|window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.preview_view.update(shell_cx, |pv, cx| {
                pv.split_store.scroll_to("target", window, cx);
            });
        });
    });
    // Let the pending scroll apply and settle.
    for _ in 0..20 {
        cx.run_until_parked();
        draw_frame(&app, cx);
    }
    cx.update(|_window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.preview_view.update(shell_cx, |pv, _| {
                let list = pv.preview_list.clone();
                assert!(
                    list.bounds_for_item(target_ix).is_some(),
                    "the far heading must be laid out after the jump"
                );
                assert!(
                    list.bounds_for_item(0).is_none(),
                    "the document top must be scrolled away"
                );
            });
        });
    });
    cleanup_temp_md(&file);
}