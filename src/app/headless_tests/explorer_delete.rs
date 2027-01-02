//! Issue #125: smart delete — OS trash, undo toast, folder-delete modal,
//! and New Folder input flows.

use super::explorer::leak_selector;
use super::explorer_context_menu::{pending_inline, right_click_probe, set_pending_input};
use super::file_menu::{choose, make_dirty, pending_close_kind};
use super::helpers::{click_center, draw_frame, editor_text, open_file, seed, unique_temp_dir};
use crate::app::{SlateApp, TOAST_UNDO_DISMISS, ToastAction};
use crate::close_flow::DialogChoice;
use gpui::TestAppContext;
use std::fs;
use std::time::Duration;

// ----- issue #125: smart delete — OS trash, undo toast, folder modal --

/// Issue #125: the file-delete flow — no confirmation: the file moves
/// to the OS trash, the tree refreshes, and the dark undo toast offers
/// `Undo` for 5s (design §5.3, decision #4). Clicking `Undo` writes
/// the buffered bytes back losslessly (the fixture is non-Markdown),
/// spends the toast and its buffer, and the tree refresh brings the
/// row back.
#[gpui::test]
fn delete_file_shows_undo_toast_and_restores_within_the_window(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws125-delete");
    fs::create_dir_all(&dir).unwrap();
    let note = dir.join("note.txt");
    fs::write(&note, "plain bytes\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    // Delete on the file row: immediate, and no modal for a file.
    let row = leak_selector(format!("file-row-{}", note.display()));
    right_click_probe(cx, row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-delete");
    cx.run_until_parked();
    draw_frame(&app, cx);

    assert!(!note.exists(), "the file moved to the OS trash");
    assert!(
        cx.debug_bounds("folder-delete-panel").is_none(),
        "a file delete raises no confirmation modal"
    );
    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    assert_eq!(toast.as_deref(), Some("\"note.txt\" deleted"));
    let action = cx.update(|_, app_cx| {
        app.read(app_cx)
            .toast
            .as_ref()
            .map(|notice| notice.action.clone())
    });
    assert_eq!(action, Some(Some(ToastAction::Undo)), "the undo action");
    assert!(
        cx.debug_bounds("toast-undo").is_some(),
        "the undo link rendered"
    );
    // The tree refreshed: the deleted row is gone from the frame.
    assert!(
        cx.debug_bounds(row).is_none(),
        "the tree refresh dropped the row"
    );

    // Undo within the 5s window restores the file from the buffer.
    click_center(cx, "toast-undo");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert_eq!(
        fs::read_to_string(&note).unwrap(),
        "plain bytes\n",
        "the buffered bytes restored losslessly"
    );
    assert!(
        cx.update(|_, app_cx| app.read(app_cx).toast.is_none()),
        "the undo spent the toast"
    );
    assert!(
        cx.update(|_, app_cx| app.read(app_cx).delete_undo.is_none()),
        "the buffer was consumed"
    );
    assert!(
        cx.debug_bounds(row).is_some(),
        "the tree refresh brought the row back"
    );

    fs::remove_dir_all(&dir).ok();
}

/// Issue #125 (decisions #4/#6): past the undo window the buffer
/// clears — the toast auto-dismisses after [`TOAST_UNDO_DISMISS`] and
/// the OS trash remains the only recovery path (the file stays gone).
#[gpui::test]
fn delete_undo_expires_after_the_window_and_clears_the_buffer(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws125-expire");
    fs::create_dir_all(&dir).unwrap();
    let md = dir.join("spec.md");
    fs::write(&md, "# spec\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    let row = leak_selector(format!("file-row-{}", md.display()));
    right_click_probe(cx, row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-delete");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(
        cx.update(|_, app_cx| app.read(app_cx).delete_undo.is_some()),
        "the buffer is armed inside the window"
    );

    // Past the 5s undo window: the toast and the buffer both clear.
    cx.background_executor
        .advance_clock(TOAST_UNDO_DISMISS + Duration::from_millis(100));
    cx.run_until_parked();
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert!(shell.toast.is_none(), "the undo toast expired");
        assert!(
            shell.delete_undo.is_none(),
            "the buffer cleared with the window"
        );
    });
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("toast-notice").is_none(),
        "the toast cleared from the frame"
    );
    assert!(
        !md.exists(),
        "the file stayed in the trash — expiry leaves no in-app restore"
    );

    fs::remove_dir_all(&dir).ok();
}

/// Issue #125 (decision #8): deleting the open document's file closes
/// the document; `Undo` restores the file and reopens the document
/// with its preserved content — the unsaved edits included (the dirty
/// flag derives from the saved/live pair).
#[gpui::test]
fn deleting_the_open_document_closes_it_and_undo_reopens_with_content(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws125-open-doc");
    fs::create_dir_all(&dir).unwrap();
    let md = dir.join("spec.md");
    fs::write(&md, "# spec\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);
    open_file(&app, cx, &md);
    // An unsaved edit: the live buffer diverges from the saved text.
    make_dirty(&app, cx);
    draw_frame(&app, cx);
    let live = editor_text(&app, cx);
    assert_eq!(live, "dirty buffer");
    assert!(
        cx.update(|_, app_cx| app.read(app_cx).is_dirty(app_cx)),
        "dirty before the delete"
    );

    // Delete through the context menu.
    let row = leak_selector(format!("file-row-{}", md.display()));
    right_click_probe(cx, row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-delete");
    cx.run_until_parked();
    draw_frame(&app, cx);

    assert!(!md.exists(), "the file moved to the trash");
    assert!(
        cx.update(|_, app_cx| app.read(app_cx).document.is_none()),
        "the open document closed with its file"
    );
    assert_eq!(
        editor_text(&app, cx),
        "",
        "the buffer cleared with the document"
    );

    // Undo reopens the document with its preserved content.
    click_center(cx, "toast-undo");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert_eq!(
        fs::read_to_string(&md).unwrap(),
        "# spec\n",
        "the file restored with its saved bytes"
    );
    let (reopened, doc_path, dirty_after) = cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        (
            shell.editor_state.read(app_cx).text().to_string(),
            shell.document.as_ref().map(|d| d.path.clone()),
            shell.is_dirty(app_cx),
        )
    });
    assert_eq!(
        doc_path,
        Some(md.clone()),
        "the document reopened at its path"
    );
    assert_eq!(
        reopened, live,
        "the unsaved edits survived the delete/undo round trip"
    );
    assert!(
        dirty_after,
        "the dirty flag derives from the preserved pair"
    );

    fs::remove_dir_all(&dir).ok();
}

/// Issue #125: the folder-delete flow — the confirm modal reports the
/// recursive visible-file count (hidden entries excluded); `Cancel`
/// and Escape dismiss without deleting; the red `Delete` moves the
/// folder to the OS trash, closes an open document that lived inside
/// it (decision #8), and prunes the `expanded`/`selected_folder`
/// bookkeeping under the vanished path.
#[gpui::test]
fn folder_delete_confirm_modal_counts_files_and_trashes_on_confirm(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws125-folder");
    let docs = dir.join("docs");
    fs::create_dir_all(docs.join("sub")).unwrap();
    fs::write(docs.join("a.md"), "# a\n").unwrap();
    fs::write(docs.join("sub/b.txt"), "b\n").unwrap();
    fs::write(docs.join(".hidden.md"), "h\n").unwrap();
    let inner = docs.join("inner.md");
    fs::write(&inner, "# inner\n").unwrap();
    // Visible recursive count: a.md + sub/b.txt + inner.md = 3; the
    // hidden fixture does not count.

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.set_workspace_root(dir.clone(), cx);
            this.expanded.insert(docs.clone());
        });
    });
    cx.run_until_parked();
    draw_frame(&app, cx);
    // The open document lives inside the folder about to be deleted.
    open_file(&app, cx, &inner);
    draw_frame(&app, cx);

    // Delete on the folder row raises the confirm modal.
    let row = leak_selector(format!("folder-row-{}", docs.display()));
    right_click_probe(cx, row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-delete");
    cx.run_until_parked();
    draw_frame(&app, cx);

    assert!(
        cx.debug_bounds("folder-delete-panel").is_some(),
        "the confirm modal raised"
    );
    assert!(
        cx.debug_bounds("folder-delete-cancel").is_some()
            && cx.debug_bounds("folder-delete-confirm").is_some(),
        "Cancel and the red Delete rendered"
    );
    let prompt = cx.update(|_, app_cx| {
        app.read(app_cx)
            .pending_folder_delete
            .as_ref()
            .map(|prompt| (prompt.name.clone(), prompt.file_count))
    });
    assert_eq!(prompt, Some(("docs".to_string(), 3)), "the modal's copy");

    // Escape dismisses without deleting.
    cx.simulate_keystrokes("escape");
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("folder-delete-panel").is_none(),
        "Escape dismissed the modal"
    );
    assert!(docs.exists(), "the folder survived the Escape dismissal");

    // Cancel dismisses without deleting.
    right_click_probe(cx, row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-delete");
    cx.run_until_parked();
    draw_frame(&app, cx);
    click_center(cx, "folder-delete-cancel");
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("folder-delete-panel").is_none(),
        "Cancel dismissed the modal"
    );
    assert!(docs.exists(), "the folder survived Cancel");

    // Confirm: the folder moves to the OS trash; the open document
    // inside closes; the bookkeeping under the path prunes; the tree
    // refreshes.
    right_click_probe(cx, row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-delete");
    cx.run_until_parked();
    draw_frame(&app, cx);
    click_center(cx, "folder-delete-confirm");
    cx.run_until_parked();
    draw_frame(&app, cx);

    assert!(!docs.exists(), "the folder moved to the OS trash");
    assert!(
        cx.debug_bounds("folder-delete-panel").is_none(),
        "the modal cleared with the confirm"
    );
    assert!(
        cx.update(|_, app_cx| app.read(app_cx).document.is_none()),
        "the open document inside the folder closed"
    );
    let (expanded_has, selection) = cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        (
            shell.expanded.contains(&docs),
            shell.selected_folder.clone(),
        )
    });
    assert!(!expanded_has, "the expanded entry pruned");
    assert_eq!(selection, None, "the selection left the vanished folder");
    assert!(
        cx.debug_bounds(row).is_none(),
        "the tree refresh dropped the row"
    );

    fs::remove_dir_all(&dir).ok();
}

/// Issue #125: the undo's safe-routing rule — when another document is
/// open at undo time, the reopen routes through `request_open_file` so
/// its dirty check keeps the user's place: a dirty other document
/// raises the unsaved-changes dialog instead of being replaced, and
/// confirming the switch reopens the restored file from disk.
#[gpui::test]
fn undo_with_another_dirty_document_open_routes_through_the_dialog(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws125-route");
    fs::create_dir_all(&dir).unwrap();
    let a_md = dir.join("a.md");
    let b_md = dir.join("b.md");
    fs::write(&a_md, "# a\n").unwrap();
    fs::write(&b_md, "# b\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    // Delete the file that is open, then open (and dirty) another.
    open_file(&app, cx, &a_md);
    draw_frame(&app, cx);
    let a_row = leak_selector(format!("file-row-{}", a_md.display()));
    right_click_probe(cx, a_row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-delete");
    cx.run_until_parked();
    draw_frame(&app, cx);
    open_file(&app, cx, &b_md);
    make_dirty(&app, cx);
    draw_frame(&app, cx);

    // Undo now: the reopen must not silently replace the dirty b.md.
    click_center(cx, "toast-undo");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(a_md.exists(), "the restored file is back on disk");
    assert_eq!(pending_close_kind(&app, cx), Some("switch-to"));
    assert!(
        cx.debug_bounds("close-dialog-panel").is_some(),
        "the unsaved-changes dialog raised"
    );
    assert_eq!(
        cx.update(|_, app_cx| { app.read(app_cx).document.as_ref().map(|d| d.path.clone()) }),
        Some(b_md.clone()),
        "the dirty document kept its place"
    );

    // Confirming the switch reopens the restored file from disk.
    choose(&app, cx, DialogChoice::Discard);
    draw_frame(&app, cx);
    assert_eq!(
        cx.update(|_, app_cx| { app.read(app_cx).document.as_ref().map(|d| d.path.clone()) }),
        Some(a_md.clone())
    );
    assert_eq!(editor_text(&app, cx), "# a\n");

    fs::remove_dir_all(&dir).ok();
}

/// Issue #124: the context menu's New Folder entry opens the focused
/// inline input under the target folder; Enter creates the folder on
/// disk, refreshes the tree, keeps the parent expanded, and selects
/// the new folder as `selected_folder` (design §5.2, decision #3).
#[gpui::test]
fn new_folder_entry_creates_and_selects_the_folder(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws124-newfolder");
    let docs = dir.join("docs");
    fs::create_dir_all(&docs).unwrap();
    fs::write(docs.join("keep.md"), "# keep\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    // Right-click the folder and take the New Folder entry.
    let docs_row = leak_selector(format!("folder-row-{}", docs.display()));
    right_click_probe(cx, docs_row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-new-folder");
    draw_frame(&app, cx);

    assert_eq!(
        pending_inline(&app, cx),
        Some(("new-folder".to_string(), Some(docs.clone()))),
        "the prompt targets the right-clicked folder"
    );
    assert!(
        cx.debug_bounds("explorer-new-file-input-row").is_some(),
        "the inline input row renders under the target folder"
    );

    // Type the name and commit with Enter — the real key path.
    set_pending_input(&app, cx, "reports");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    draw_frame(&app, cx);

    assert!(pending_inline(&app, cx).is_none(), "the input closed");
    assert!(
        cx.debug_bounds("explorer-new-file-input-row").is_none(),
        "the input row is gone after the commit"
    );

    let created = docs.join("reports");
    assert!(created.is_dir(), "the folder exists on disk");

    // Chained joins keep the Windows separator form in expectations.
    let (selected, expanded) = cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        (
            shell.selected_folder.clone(),
            shell.expanded.iter().cloned().collect::<Vec<_>>(),
        )
    });
    assert_eq!(
        selected,
        Some(created.clone()),
        "the new folder becomes the selection"
    );
    assert!(expanded.contains(&docs), "the parent folder stays expanded");

    // The rescan lists the new folder under its parent.
    let probe = leak_selector(format!("folder-row-{}", created.display()));
    assert!(
        cx.debug_bounds(probe).is_some(),
        "the tree lists the created folder"
    );

    fs::remove_dir_all(&dir).ok();
}

/// Issue #124: empty or whitespace-only input commits the default
/// `untitled folder` (unlike New File's cancel), and a sibling
/// collision appends the " 2"-style suffix — including the default
/// name's own collision series (`untitled folder 2`, `… 3`). The
/// prompt here targets the workspace root through a root file row.
#[gpui::test]
fn new_folder_empty_and_duplicate_names_resolve(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws124-dedup");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("a.md"), "# a\n").unwrap();
    // The default name is already taken — the empty-input commit must
    // land on "untitled folder 2".
    fs::create_dir_all(dir.join("untitled folder")).unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    // A root file row's New Folder entry scopes to the root itself.
    let a_row = leak_selector(format!("file-row-{}", dir.join("a.md").display()));
    right_click_probe(cx, a_row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-new-folder");
    draw_frame(&app, cx);
    assert_eq!(
        pending_inline(&app, cx),
        Some(("new-folder".to_string(), Some(dir.clone()))),
        "the prompt targets the file's parent folder (the root)"
    );

    // Empty input commits the default name, deduplicated against the
    // existing sibling.
    set_pending_input(&app, cx, "   ");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(pending_inline(&app, cx).is_none(), "the input closed");
    assert!(
        dir.join("untitled folder 2").is_dir(),
        "the empty input created the deduplicated default name"
    );

    // The typed default name collides twice: the suffix series walks
    // to "untitled folder 3".
    right_click_probe(cx, a_row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-new-folder");
    draw_frame(&app, cx);
    set_pending_input(&app, cx, "untitled folder");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(pending_inline(&app, cx).is_none(), "the input closed");
    assert!(
        dir.join("untitled folder 3").is_dir(),
        "the collision series walked to the free suffix"
    );
    assert!(
        dir.join("untitled folder").is_dir(),
        "the original sibling is untouched"
    );

    fs::remove_dir_all(&dir).ok();
}

/// Issue #124 (review G1): a new-folder name that is not a single
/// normal component falls back to the default name instead of
/// escaping the target folder — `Path::join` lets an absolute path
/// replace the base entirely (`create_dir` then succeeds *outside*
/// the folder) and `..` traverses upward.
#[gpui::test]
fn new_folder_separator_name_falls_back_to_default(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws124-sep");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("a.md"), "# a\n").unwrap();
    // An absolute path that does not exist yet: under the old
    // behavior `folder.join(escape_me)` replaced the target folder
    // and `create_dir` created this path at the temp root instead.
    let escape_me = std::env::temp_dir().join(format!("slate-md-ws124-abs-{}", std::process::id()));

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    let a_row = leak_selector(format!("file-row-{}", dir.join("a.md").display()));
    right_click_probe(cx, a_row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-new-folder");
    draw_frame(&app, cx);

    // The absolute-path name is rejected to the default, created
    // inside the target folder — not at the temp root.
    set_pending_input(&app, cx, &escape_me.display().to_string());
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(pending_inline(&app, cx).is_none(), "the input closed");
    assert!(
        dir.join("untitled folder").is_dir(),
        "the separator name created the default folder inside the target"
    );
    assert!(
        !escape_me.exists(),
        "the absolute-path name did not escape the target folder"
    );

    // A `..` name is rejected the same way; the default name is now
    // taken, so the fallback joins the dedup series.
    right_click_probe(cx, a_row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-new-folder");
    draw_frame(&app, cx);
    set_pending_input(&app, cx, "..");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(pending_inline(&app, cx).is_none(), "the input closed");
    assert!(
        dir.join("untitled folder 2").is_dir(),
        "the second fallback joined the dedup series"
    );

    fs::remove_dir_all(&dir).ok();
}

/// Issue #124: Escape cancels the new-folder input without creating
/// anything — not even the placeholder default name.
#[gpui::test]
fn escape_cancels_the_new_folder_input(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws124-escape");
    let docs = dir.join("docs");
    fs::create_dir_all(&docs).unwrap();
    fs::write(docs.join("keep.md"), "# keep\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    let docs_row = leak_selector(format!("folder-row-{}", docs.display()));
    right_click_probe(cx, docs_row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-new-folder");
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("explorer-new-file-input-row").is_some(),
        "the input is open"
    );

    // Escape cancels — no folder, not even the default name.
    cx.simulate_keystrokes("escape");
    draw_frame(&app, cx);
    assert!(pending_inline(&app, cx).is_none(), "the input cancelled");
    assert!(
        cx.debug_bounds("explorer-new-file-input-row").is_none(),
        "the input row is gone"
    );
    assert!(
        !docs.join("untitled folder").exists(),
        "the cancelled input created nothing"
    );
    assert!(docs.join("keep.md").exists(), "the fixture is untouched");

    fs::remove_dir_all(&dir).ok();
}

/// Issue #124: the single-pending-input guard (issue #66) — a New
/// File entry opened while a New Folder input is pending supersedes
/// it cleanly: the fresh prompt drives the commit (a file appears,
/// never the folder the superseded prompt would have created).
#[gpui::test]
fn new_folder_prompt_is_superseded_by_new_file(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws124-supersede");
    let docs = dir.join("docs");
    fs::create_dir_all(&docs).unwrap();
    fs::write(docs.join("keep.md"), "# keep\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    // Open the new-folder prompt under the folder…
    let docs_row = leak_selector(format!("folder-row-{}", docs.display()));
    right_click_probe(cx, docs_row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-new-folder");
    draw_frame(&app, cx);
    assert_eq!(
        pending_inline(&app, cx),
        Some(("new-folder".to_string(), Some(docs.clone()))),
        "the new-folder prompt is pending"
    );

    // …then take the New File entry on the same folder: it supersedes.
    right_click_probe(cx, docs_row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-new-file");
    draw_frame(&app, cx);
    assert_eq!(
        pending_inline(&app, cx),
        Some(("new-file".to_string(), Some(docs.clone()))),
        "the new-file prompt replaces the superseded one"
    );

    // The commit rides the fresh kind: a file, never a folder.
    set_pending_input(&app, cx, "note.md");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(pending_inline(&app, cx).is_none(), "the input closed");
    assert!(
        docs.join("note.md").is_file(),
        "the superseding prompt created the file"
    );
    assert!(
        !docs.join("note").exists(),
        "the superseded new-folder prompt created nothing"
    );

    fs::remove_dir_all(&dir).ok();
}
