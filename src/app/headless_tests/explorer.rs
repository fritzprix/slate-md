//! Issues #99/#114: explorer collapse/expand and the all-files listing
//! with non-Markdown row toasts.

use super::helpers::{click_center, draw_frame, open_file, px_f32, seed, unique_temp_dir};
use crate::ToggleExplorer;
use crate::app::{SlateApp, TOAST_DISMISS};
use gpui::TestAppContext;
use std::fs;
use std::time::Duration;

// ----- issue #99: explorer collapse/expand ------------------------------
//
// Probe mechanics: the mode bar's toggle button, the explorer pane and
// the document column carry `.debug_selector(...)`, so
// `VisualTestContext::debug_bounds` reads their laid-out bounds after
// `draw_frame`. A collapsed panel never paints, so its selector is
// absent from the frame's per-frame bounds map — `debug_bounds`
// returning `None` *is* the hidden assertion. The window is the
// 1920×1080 test display: the explorer's default is 20% = 384 px.

/// Issue #99 (acceptance 2): the ☰ button hides the explorer and the
/// document column takes the freed width; a second click shows the
/// explorer again at its previous width (the hidden panel keeps its
/// preferred size in `ResizableState`).
#[gpui::test]
fn explorer_toggle_hides_and_restores(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);

    let pane = cx.debug_bounds("explorer-pane").expect("pane probed");
    let pane_w = px_f32(pane.size.width);
    assert!((pane_w - 384.0).abs() < 2.0, "default width {pane_w}");
    let col_before = px_f32(
        cx.debug_bounds("document-column")
            .expect("column probed")
            .size
            .width,
    );

    click_center(cx, "explorer-toggle");
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("explorer-pane").is_none(),
        "pane hidden after the toggle"
    );
    let col_after = px_f32(
        cx.debug_bounds("document-column")
            .expect("column probed")
            .size
            .width,
    );
    assert!(
        col_after > col_before + 300.0,
        "column widened: {col_before} -> {col_after}"
    );

    // Second click: back at the previous width.
    click_center(cx, "explorer-toggle");
    draw_frame(&app, cx);
    let pane2 = cx.debug_bounds("explorer-pane").expect("pane restored");
    let restored = px_f32(pane2.size.width);
    assert!(
        (restored - pane_w).abs() < 2.0,
        "restored {restored} vs {pane_w}"
    );
}

/// Issue #99 (acceptance 3 + test spec 2): both entry points toggle —
/// the ☰ button click and the `ToggleExplorer` action behind the
/// Ctrl/Cmd+B key bindings.
#[gpui::test]
fn explorer_toggle_button_and_shortcut(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("explorer-pane").is_some(),
        "pane starts shown"
    );

    // The shortcut: the Ctrl/Cmd+B bindings dispatch this action.
    cx.dispatch_action(ToggleExplorer);
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("explorer-pane").is_none(),
        "action hides the pane"
    );
    cx.dispatch_action(ToggleExplorer);
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("explorer-pane").is_some(),
        "second action shows it again"
    );

    // The button.
    click_center(cx, "explorer-toggle");
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("explorer-pane").is_none(),
        "button hides the pane"
    );
}

// ----- issue #114: explorer lists all files; non-Markdown rows toast ----
//
// Probe mechanics: every file row carries the `file-row-<path>`
// `debug_selector` (issue #114 added it to `file_row`), so
// `debug_bounds` / `click_center` reach the rows under a runtime temp
// dir. gpui's `debug_bounds` takes `&'static str` (gpui-0.3.0
// `src/app/test_context.rs:1063`), so the path-built selectors go
// through [`leak_selector`].

/// `VisualTestContext::debug_bounds` / [`click_center`] take `&'static
/// str`, but the issue #114 rows live under a runtime temp dir — leak
/// the selector string once per probe to satisfy the API (test-only,
/// bounded by the number of probes).
pub(super) fn leak_selector(selector: String) -> &'static str {
    Box::leak(selector.into_boxed_str())
}

/// Issue #114 (acceptance 1): the tree lists every non-hidden file —
/// `note.txt` next to `a.md` — while dotfiles (`.DS_Store`,
/// `.gitignore`, and even a dotfile with a Markdown extension) stay
/// hidden. Symlinks stay skipped too (unit-tested in `workspace.rs`).
#[gpui::test]
fn explorer_lists_non_markdown_files_and_hides_dotfiles(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws114-list");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("a.md"), "# hi\n").unwrap();
    fs::write(dir.join("note.txt"), "plain\n").unwrap();
    fs::write(dir.join(".DS_Store"), "x").unwrap();
    fs::write(dir.join(".gitignore"), "x\n").unwrap();
    fs::write(dir.join(".notes.md"), "# hidden\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    let row = |name: &str| leak_selector(format!("file-row-{}", dir.join(name).display()));
    assert!(
        cx.debug_bounds(row("a.md")).is_some(),
        "markdown row listed"
    );
    assert!(
        cx.debug_bounds(row("note.txt")).is_some(),
        "non-markdown row listed"
    );
    assert!(
        cx.debug_bounds(row(".DS_Store")).is_none(),
        "dotfile stays hidden"
    );
    assert!(
        cx.debug_bounds(row(".gitignore")).is_none(),
        "dotfile stays hidden"
    );
    assert!(
        cx.debug_bounds(row(".notes.md")).is_none(),
        "dotfile with a markdown extension stays hidden"
    );

    let files: Vec<String> = cx.update(|_, app_cx| {
        app.read(app_cx)
            .tree
            .as_ref()
            .expect("tree scanned")
            .files
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    });
    assert_eq!(files, vec!["a.md", "note.txt"]);

    fs::remove_dir_all(&dir).ok();
}

/// Issue #114 (acceptance 2 + 3): clicking a non-Markdown row leaves
/// the open document untouched and shows the shared toast with the
/// issue's copy verbatim, bottom-right; the auto-dismiss timer clears
/// it after [`TOAST_DISMISS`].
#[gpui::test]
fn clicking_non_markdown_row_shows_toast_and_keeps_document(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws114-toast");
    fs::create_dir_all(&dir).unwrap();
    let md = dir.join("a.md");
    let note = dir.join("note.txt");
    fs::write(&md, "# keep me\n").unwrap();
    fs::write(&note, "plain\n").unwrap();

    open_file(&app, cx, &md);
    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    click_center(cx, leak_selector(format!("file-row-{}", note.display())));
    draw_frame(&app, cx);

    // The document is exactly as it was: still `a.md`, buffer intact,
    // and the toast holds the issue's copy verbatim.
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert_eq!(
            shell.document.as_ref().map(|d| d.path.clone()),
            Some(md.clone())
        );
        assert_eq!(
            shell.editor_state.read(app_cx).text().to_string(),
            "# keep me\n"
        );
        assert_eq!(shell.toast.as_deref(), Some("Markdown-only editor"));
    });

    // The toast paints bottom-right (the test display is 1920×1080).
    let toast = cx.debug_bounds("toast-notice").expect("toast probed");
    assert!(px_f32(toast.origin.x) > 960.0, "toast right-anchored");
    assert!(px_f32(toast.origin.y) > 540.0, "toast bottom-anchored");

    // Past the dismiss window the toast is gone — state and frame.
    cx.background_executor
        .advance_clock(TOAST_DISMISS + Duration::from_millis(100));
    cx.run_until_parked();
    cx.update(|_, app_cx| {
        assert!(app.read(app_cx).toast.is_none(), "toast auto-dismissed");
    });
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("toast-notice").is_none(),
        "toast cleared from the frame"
    );

    fs::remove_dir_all(&dir).ok();
}

/// Opening a folder starts an asynchronous background scan and paints
/// the explorer loading UI immediately (never blocking the UI thread);
/// once the background scan settles, the loading UI disappears and the
/// scanned tree rows appear.
#[gpui::test]
fn opening_folder_shows_loading_ui_until_background_scan_settles(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws-loading-ui");
    fs::create_dir_all(dir.join("notes")).unwrap();
    fs::write(dir.join("readme.md"), "# hi\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    // Before the background scan runs, the explorer paints the loading
    // state and keeps the tree empty.
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("explorer-loading").is_some(),
        "loading UI renders while background scan is in flight"
    );
    assert!(
        cx.debug_bounds("explorer-loading-progress").is_some(),
        "progress subtitle renders while scanning"
    );
    assert!(
        cx.debug_bounds("explorer-loading-cancel").is_some(),
        "cancel action renders while scanning"
    );
    let row = leak_selector(format!("file-row-{}", dir.join("readme.md").display()));
    assert!(
        cx.debug_bounds(row).is_none(),
        "tree rows do not render before scan finishes"
    );

    // Once the background scan settles, the loading UI is replaced by
    // the scanned tree rows.
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("explorer-loading").is_none(),
        "loading UI clears once scan completes"
    );
    assert!(
        cx.debug_bounds(row).is_some(),
        "scanned file row renders after scan settles"
    );

    fs::remove_dir_all(&dir).ok();
}

/// Clicking Cancel while an initial folder scan is in flight stops the
/// scan and returns the explorer to the quiet empty state; even after
/// background tasks drain, the cancelled scan never installs a tree.
#[gpui::test]
fn cancelling_folder_loading_returns_to_empty_state(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws-loading-cancel");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("a.md"), "# a\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("explorer-loading-cancel").is_some(),
        "cancel link paints while scan is in flight"
    );

    // Invoke cancel directly before `run_until_parked` (simulating a
    // click while a large scan is still running on the background
    // thread — `simulate_click` drains background tasks between
    // mouse-down and mouse-up, which finishes a 1-file scan first).
    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.cancel_tree_scan(cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert!(shell.workspace_root.is_none(), "workspace root cleared");
        assert!(shell.tree.is_none(), "cancelled scan never installed tree");
        assert!(shell.tree_scan.is_none(), "scan handle dropped");
    });
    assert!(
        cx.debug_bounds("explorer-loading").is_none(),
        "loading UI dismissed"
    );

    fs::remove_dir_all(&dir).ok();
}

/// Switching to a second folder while the first folder's scan is still
/// in flight supersedes the first scan so only the second folder's
/// tree lands.
#[gpui::test]
fn switching_folder_mid_scan_supersedes_previous_scan(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir_a = unique_temp_dir("ws-loading-a");
    let dir_b = unique_temp_dir("ws-loading-b");
    fs::create_dir_all(&dir_a).unwrap();
    fs::create_dir_all(&dir_b).unwrap();
    fs::write(dir_a.join("old.md"), "# old\n").unwrap();
    fs::write(dir_b.join("new.md"), "# new\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.set_workspace_root(dir_a.clone(), cx);
            this.set_workspace_root(dir_b.clone(), cx);
        });
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert_eq!(shell.workspace_root.as_deref(), Some(dir_b.as_path()));
        let tree = shell.tree.as_ref().expect("second tree loaded");
        assert_eq!(tree.path, dir_b);
        assert_eq!(tree.files, vec![dir_b.join("new.md")]);
    });

    fs::remove_dir_all(&dir_a).ok();
    fs::remove_dir_all(&dir_b).ok();
}
