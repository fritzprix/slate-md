//! Issue #142: the folder switch closes the open document (clean, dirty
//! dialog outcomes, open-folder prompt).

use super::file_menu::{choose, make_dirty, pending_close_kind};
use super::helpers::{
    cleanup_temp_md, editor_text, open_file, seed, unique_temp_dir, write_temp_md,
};
use crate::app::SlateApp;
use crate::close_flow::DialogChoice;
use gpui::{Entity, TestAppContext, VisualTestContext};
use std::fs;
use std::path::PathBuf;

// ----- issue #142: the folder switch closes the open document --------

/// Issue #142 harness: switches the workspace through the real
/// `request_switch_folder` path (window-bound since issue #142).
fn switch_folder(app: &Entity<SlateApp>, cx: &mut VisualTestContext, dir: PathBuf) {
    cx.update(|window, app_cx| {
        let dir = dir.clone();
        app.update(app_cx, |shell, shell_cx| {
            shell.request_switch_folder(dir, window, shell_cx)
        });
    });
}

/// Issue #142 harness: points the workspace at `dir` through
/// `set_workspace_root` directly — the "a folder is already open"
/// fixture, the same call the startup CLI target uses.
fn open_workspace(app: &Entity<SlateApp>, cx: &mut VisualTestContext, dir: PathBuf) {
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.set_workspace_root(dir, shell_cx)
        })
    });
}

/// Issue #142: a clean folder switch closes the open document — the
/// editor drops to the empty state, the document-bound overlays (PDF
/// export popover, queued fragment and line targets) are dismissed,
/// and the new workspace tree loads.
#[gpui::test]
fn folder_switch_closes_clean_document(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir_a = unique_temp_dir("slate-md-sw-a");
    let dir_b = unique_temp_dir("slate-md-sw-b");
    fs::create_dir_all(&dir_a).unwrap();
    fs::create_dir_all(&dir_b).unwrap();

    let file = write_temp_md("sw142.md", "# Clean\n");
    open_workspace(&app, cx, dir_a.clone());
    open_file(&app, cx, &file);
    // Document-bound overlays from the old workspace.
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, _cx| {
            shell.pdf_menu_open = true;
            shell.pending_fragment = Some((file.clone(), "frag".to_string()));
            shell.pending_line = Some((file.clone(), 2));
        })
    });

    switch_folder(&app, cx, dir_b.clone());
    cx.run_until_parked();
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert_eq!(
            shell.workspace_root.as_deref(),
            Some(dir_b.as_path()),
            "the selected folder becomes the workspace"
        );
        assert!(shell.tree.is_some(), "the new tree loads");
        assert!(shell.document.is_none(), "the clean document closes");
        assert!(!shell.pdf_menu_open, "the PDF export popover closes");
        assert!(
            shell.pending_fragment.is_none(),
            "the queued fragment is dropped"
        );
        assert!(shell.pending_line.is_none(), "the queued line is dropped");
        assert!(shell.zoom_viewer.is_none(), "the zoom viewer is dropped");
    });
    assert_eq!(
        editor_text(&app, cx),
        "",
        "the buffer clears to the empty state"
    );

    cleanup_temp_md(&file);
    let _ = fs::remove_dir_all(&dir_a);
    let _ = fs::remove_dir_all(&dir_b);
}

/// Issue #142: a dirty folder switch confirms first, and each dialog
/// choice resolves correctly — Cancel keeps workspace and document,
/// Don't Save closes the document without writing, Save writes the
/// buffer and closes it.
#[gpui::test]
fn dirty_folder_switch_dialog_outcomes(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir_a = unique_temp_dir("slate-md-dsw-a");
    let dir_b = unique_temp_dir("slate-md-dsw-b");
    fs::create_dir_all(&dir_a).unwrap();
    fs::create_dir_all(&dir_b).unwrap();

    let file = write_temp_md("dsw142.md", "# Original\n");
    open_workspace(&app, cx, dir_a.clone());
    open_file(&app, cx, &file);

    // Cancel keeps both the workspace and the document intact.
    make_dirty(&app, cx);
    switch_folder(&app, cx, dir_b.clone());
    assert_eq!(
        pending_close_kind(&app, cx).as_deref(),
        Some("switch-folder"),
        "dirty document confirms before the switch"
    );
    choose(&app, cx, DialogChoice::Cancel);
    cx.run_until_parked();
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert_eq!(
            shell.workspace_root.as_deref(),
            Some(dir_a.as_path()),
            "Cancel keeps the workspace"
        );
        assert!(shell.document.is_some(), "Cancel keeps the document");
    });
    assert_eq!(
        pending_close_kind(&app, cx),
        None,
        "Cancel clears the pending close"
    );
    assert_eq!(
        editor_text(&app, cx),
        "dirty buffer",
        "Cancel keeps the buffer"
    );

    // Don't Save closes the document and switches without writing.
    switch_folder(&app, cx, dir_b.clone());
    choose(&app, cx, DialogChoice::Discard);
    cx.run_until_parked();
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert_eq!(
            shell.workspace_root.as_deref(),
            Some(dir_b.as_path()),
            "Discard carries the switch out"
        );
        assert!(shell.document.is_none(), "Discard closes the document");
    });
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "# Original\n",
        "Don't Save leaves the file untouched"
    );

    // Save writes the buffer, then closes the document and switches.
    let file2 = write_temp_md("dsw142b.md", "# Second\n");
    open_file(&app, cx, &file2);
    make_dirty(&app, cx);
    switch_folder(&app, cx, dir_a.clone());
    choose(&app, cx, DialogChoice::Save);
    cx.run_until_parked();
    assert_eq!(
        fs::read_to_string(&file2).unwrap(),
        "dirty buffer",
        "Save wrote the buffer before closing"
    );
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert_eq!(
            shell.workspace_root.as_deref(),
            Some(dir_a.as_path()),
            "Save carries the switch out"
        );
        assert!(shell.document.is_none(), "Save closes the document");
    });

    cleanup_temp_md(&file);
    cleanup_temp_md(&file2);
    let _ = fs::remove_dir_all(&dir_a);
    let _ = fs::remove_dir_all(&dir_b);
}

/// Issue #142: an active inline block edit is folded into the buffer
/// before the dirty check — switching over a block-edited document
/// whose buffer is otherwise clean still confirms, and cancelling
/// leaves the folded (now dirty) buffer in place.
#[gpui::test]
fn active_block_edit_folds_before_folder_switch(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir_a = unique_temp_dir("slate-md-bsw-a");
    let dir_b = unique_temp_dir("slate-md-bsw-b");
    fs::create_dir_all(&dir_a).unwrap();
    fs::create_dir_all(&dir_b).unwrap();

    let file = write_temp_md("bsw142.md", "# One\n\nPara two\n");
    open_workspace(&app, cx, dir_a.clone());
    open_file(&app, cx, &file);
    // Open an inline block edit on the heading and change its text.
    // `set_value` emits no change event, so the *buffer* stays clean —
    // only the open edit carries the unsaved change.
    cx.update(|window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.start_block_edit(0, window, shell_cx);
        })
    });
    cx.update(|window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.block_editor.update(shell_cx, |editor, ed_cx| {
                editor.set_value("# One edited\n".to_string(), window, ed_cx);
            });
        })
    });

    // Without the fold-first contract the switch would proceed on the
    // clean buffer and drop the edit; it must confirm instead.
    switch_folder(&app, cx, dir_b.clone());
    assert_eq!(
        pending_close_kind(&app, cx).as_deref(),
        Some("switch-folder"),
        "the folded edit makes the switch dirty"
    );
    choose(&app, cx, DialogChoice::Cancel);
    cx.run_until_parked();
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert!(shell.document.is_some(), "Cancel keeps the document");
        assert_eq!(
            shell.workspace_root.as_deref(),
            Some(dir_a.as_path()),
            "Cancel keeps the workspace"
        );
        assert!(
            shell.is_dirty(app_cx),
            "the folded edit dirties the document"
        );
    });
    assert!(
        editor_text(&app, cx).contains("# One edited"),
        "the fold spliced the block edit into the buffer"
    );

    cleanup_temp_md(&file);
    let _ = fs::remove_dir_all(&dir_a);
    let _ = fs::remove_dir_all(&dir_b);
}

/// Issue #142: the `Open Folder…` OS prompt's asynchronous resolution
/// is window-bound — the chosen folder routes through the dirty guard
/// and closes the open document like every other switch path.
#[gpui::test]
fn open_folder_prompt_closes_document_on_switch(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir_a = unique_temp_dir("slate-md-psw-a");
    let dir_b = unique_temp_dir("slate-md-psw-b");
    fs::create_dir_all(&dir_a).unwrap();
    fs::create_dir_all(&dir_b).unwrap();

    let file = write_temp_md("psw142.md", "# Prompt\n");
    open_workspace(&app, cx, dir_a.clone());
    open_file(&app, cx, &file);

    // Open the prompt, then answer the platform's folder dialog with
    // dir_b and let the spawned resolution task run.
    cx.update(|window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.prompt_open_folder(window, shell_cx);
        })
    });
    cx.simulate_path_prompt_response(|_| Some(vec![dir_b.clone()]));
    cx.run_until_parked();

    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert_eq!(
            shell.workspace_root.as_deref(),
            Some(dir_b.as_path()),
            "the prompt's folder becomes the workspace"
        );
        assert!(shell.tree.is_some(), "the new tree loads");
        assert!(
            shell.document.is_none(),
            "the prompt path closes the document too"
        );
    });
    assert_eq!(editor_text(&app, cx), "", "the buffer clears");

    cleanup_temp_md(&file);
    let _ = fs::remove_dir_all(&dir_a);
    let _ = fs::remove_dir_all(&dir_b);
}
