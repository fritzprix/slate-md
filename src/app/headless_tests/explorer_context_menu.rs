//! Issue #123: the unified explorer context menu (five entries, rename
//! flows, inline input, Escape cancel).

use super::dnd_external::probe_center;
use super::explorer::leak_selector;
use super::file_menu::make_dirty;
use super::helpers::{
    click_center, draw_frame, editor_text, open_file, px_f32, seed, unique_temp_dir,
};
use crate::app::{ContextMenuTarget, InlineInputKind, SlateApp, TOAST_NAME_EXISTS};
use gpui::{Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, px};
use std::fs;
use std::path::PathBuf;

// ===================================================================
// Issue #123 — the unified explorer context menu.
// ===================================================================
//
// Right-click on a folder row, a file row, empty tree space, or the
// explorer header opens the five-entry menu (decision #7): New File,
// New Folder, Rename, Delete, Search. The entries scope to the
// target (design §5.1): creation and search act on a folder (a file
// row scopes to its parent), rename and delete act on the clicked
// item, and on empty space/header Rename + Delete grey out. New
// File dispatches to the existing inline prompt (#66); Rename opens
// the in-row inline input; New Folder/Delete/Search are the dispatch
// hooks #124–#126 own (no-op stubs in this issue).

/// Simulates a right-click at `at`: the MouseDown records the
/// pending press on the hovered element (arming its aux-click
/// listeners), and the MouseUp fires the hovered element's
/// `on_aux_click` listener on the bubble phase
/// (`src/elements/div.rs:3204-3250`). gpui dispatches only
/// left-button clicks to `on_click`, so the right button reaches
/// exclusively the aux listeners.
pub(super) fn simulate_right_click(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
}

/// Right-clicks the centre of whatever `selector` currently probes —
/// the right-button companion of [`click_center`].
pub(super) fn right_click_probe(cx: &mut VisualTestContext, selector: &'static str) {
    let at = probe_center(cx, selector);
    simulate_right_click(cx, at);
}

/// The open context menu's target as a stable pair — a kind label and
/// the scoped path (`None` for empty space/header) — or `None` when
/// the menu is closed.
fn context_menu_target(
    app: &Entity<SlateApp>,
    cx: &mut VisualTestContext,
) -> Option<(String, Option<PathBuf>)> {
    cx.update(|_, app_cx| {
        app.read(app_cx)
            .context_menu
            .as_ref()
            .map(|menu| match &menu.target {
                ContextMenuTarget::Folder(dir) => ("folder".to_string(), Some(dir.clone())),
                ContextMenuTarget::File(path) => ("file".to_string(), Some(path.clone())),
                ContextMenuTarget::Empty => ("empty".to_string(), None),
            })
    })
}

/// The pending inline explorer input as a stable pair — its kind
/// label and target path — or `None` when no input is open.
pub(super) fn pending_inline(
    app: &Entity<SlateApp>,
    cx: &mut VisualTestContext,
) -> Option<(String, Option<PathBuf>)> {
    cx.update(|_, app_cx| {
        app.read(app_cx)
            .pending_inline_input
            .as_ref()
            .map(|pending| match &pending.kind {
                InlineInputKind::NewFile { folder } => {
                    ("new-file".to_string(), Some(folder.clone()))
                }
                InlineInputKind::NewFolder { folder } => {
                    ("new-folder".to_string(), Some(folder.clone()))
                }
                InlineInputKind::Rename { path } => ("rename".to_string(), Some(path.clone())),
            })
    })
}

/// Sets the pending inline input's text through the real state — the
/// same seam [`make_dirty`] uses for the editor: the headless platform
/// has no IME, so programmatic value writes stand in for typing. The
/// commit itself rides the real Enter path (`simulate_keystrokes`).
pub(super) fn set_pending_input(app: &Entity<SlateApp>, cx: &mut VisualTestContext, value: &str) {
    cx.update(|window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            let input = shell
                .pending_inline_input
                .as_ref()
                .expect("an inline input is pending")
                .input
                .clone();
            input.update(shell_cx, |state, state_cx| {
                state.set_value(value.to_string(), window, state_cx)
            });
        })
    });
}

/// Right-clicking a folder row opens the five-entry menu scoped to
/// that folder (issue #123, decision #7): every entry renders with
/// its probe, and none carries the disabled suffix.
#[gpui::test]
fn folder_row_right_click_opens_the_five_entry_menu(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws123-menu");
    fs::create_dir_all(dir.join("docs")).unwrap();
    fs::write(dir.join("docs/keep.md"), "# keep\n").unwrap();
    fs::write(dir.join("a.md"), "# a\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    let row = leak_selector(format!("folder-row-{}", dir.join("docs").display()));
    right_click_probe(cx, row);
    draw_frame(&app, cx);

    for selector in [
        "context-menu-new-file",
        "context-menu-new-folder",
        "context-menu-rename",
        "context-menu-delete",
        "context-menu-search",
    ] {
        assert!(
            cx.debug_bounds(selector).is_some(),
            "{selector} renders on a folder row"
        );
    }
    for selector in [
        "context-menu-rename-disabled",
        "context-menu-delete-disabled",
    ] {
        assert!(
            cx.debug_bounds(selector).is_none(),
            "{selector} stays absent while an item is targeted"
        );
    }
    assert_eq!(
        context_menu_target(&app, cx),
        Some(("folder".to_string(), Some(dir.join("docs")))),
        "the menu scopes to the right-clicked folder"
    );

    fs::remove_dir_all(&dir).ok();
}

/// Right-clicking a file row opens the same five entries scoped to
/// the file; the New File entry then places the inline input under
/// the file's parent folder (design §5.1 scoping).
#[gpui::test]
fn file_row_right_click_scopes_new_file_to_the_parent(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws123-filemenu");
    fs::create_dir_all(dir.join("docs")).unwrap();
    fs::write(dir.join("docs/keep.md"), "# keep\n").unwrap();
    fs::write(dir.join("a.md"), "# a\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    let row = leak_selector(format!("file-row-{}", dir.join("a.md").display()));
    right_click_probe(cx, row);
    draw_frame(&app, cx);

    for selector in [
        "context-menu-new-file",
        "context-menu-new-folder",
        "context-menu-rename",
        "context-menu-delete",
        "context-menu-search",
    ] {
        assert!(cx.debug_bounds(selector).is_some(), "{selector} renders");
    }
    assert_eq!(
        context_menu_target(&app, cx),
        Some(("file".to_string(), Some(dir.join("a.md")))),
        "the menu scopes to the right-clicked file"
    );

    // The New File entry closes the menu and opens the inline prompt
    // under the file's parent folder — the root here.
    click_center(cx, "context-menu-new-file");
    draw_frame(&app, cx);
    assert_eq!(
        pending_inline(&app, cx),
        Some(("new-file".to_string(), Some(dir.clone()))),
        "the prompt targets the file's parent folder"
    );
    assert!(
        cx.debug_bounds("explorer-new-file-input-row").is_some(),
        "the inline input row renders under the parent folder"
    );

    fs::remove_dir_all(&dir).ok();
}

/// On empty tree space and on the explorer header the menu opens with
/// Rename and Delete greyed out (design §5.1): their probes carry the
/// `-disabled` suffix, the enabled probes are absent, and clicking a
/// greyed entry only dismisses the menu (no input, no state change).
#[gpui::test]
fn empty_space_and_header_disable_rename_and_delete(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws123-empty");
    fs::create_dir_all(dir.join("docs")).unwrap();
    fs::write(dir.join("docs/keep.md"), "# keep\n").unwrap();
    fs::write(dir.join("a.md"), "# a\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    // A point inside the tree container, below every row.
    let row = cx
        .debug_bounds(leak_selector(format!(
            "folder-row-{}",
            dir.join("docs").display()
        )))
        .expect("folder row probed");
    let empty = Point::new(
        px(px_f32(row.origin.x) + 20.0),
        px(px_f32(row.origin.y) + px_f32(row.size.height) + 60.0),
    );
    simulate_right_click(cx, empty);
    draw_frame(&app, cx);

    assert_eq!(
        context_menu_target(&app, cx),
        Some(("empty".to_string(), None)),
        "empty tree space targets the workspace root scope"
    );
    for selector in [
        "context-menu-rename-disabled",
        "context-menu-delete-disabled",
        "context-menu-new-file",
        "context-menu-new-folder",
        "context-menu-search",
    ] {
        assert!(cx.debug_bounds(selector).is_some(), "{selector} renders");
    }
    for selector in ["context-menu-rename", "context-menu-delete"] {
        assert!(
            cx.debug_bounds(selector).is_none(),
            "{selector} stays absent on empty space"
        );
    }

    // The greyed Rename entry has no click listener: the click falls
    // through to the menu's catcher, which dismisses the menu — and
    // nothing else changes.
    click_center(cx, "context-menu-rename-disabled");
    draw_frame(&app, cx);
    assert!(
        context_menu_target(&app, cx).is_none(),
        "the menu dismissed"
    );
    assert!(pending_inline(&app, cx).is_none(), "no input opened");
    assert!(
        cx.debug_bounds("rename-input").is_none(),
        "no rename input rendered"
    );

    // The explorer header behaves the same way.
    let header = cx.debug_bounds("explorer-header").expect("header probed");
    simulate_right_click(
        cx,
        Point::new(
            px(px_f32(header.origin.x) + px_f32(header.size.width) / 4.0),
            px(px_f32(header.origin.y) + px_f32(header.size.height) / 2.0),
        ),
    );
    draw_frame(&app, cx);
    assert_eq!(
        context_menu_target(&app, cx),
        Some(("empty".to_string(), None)),
        "the header targets the root scope"
    );
    assert!(
        cx.debug_bounds("context-menu-rename-disabled").is_some(),
        "Rename greys out on the header"
    );
    assert!(
        cx.debug_bounds("context-menu-delete-disabled").is_some(),
        "Delete greys out on the header"
    );

    fs::remove_dir_all(&dir).ok();
}

/// The New Folder / Delete / Search entries are the #124–#126
/// dispatch hooks: each closes the menu. Issue #124 implemented New
/// Folder — it opens the inline new-folder input under the target
/// folder (cancelled here so the sections below start clean); issue
/// #125 implements Delete — on a file row it moves the file to the OS
/// trash and, since this test's open document *is* that file, closes
/// the document and shows the undo toast (decision #8). Search stays
/// a stub; the #124 and #125 tests own the full input/undo coverage.
#[gpui::test]
fn new_folder_delete_and_search_close_the_menu_without_side_effects(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws123-stubs");
    fs::create_dir_all(dir.join("docs")).unwrap();
    fs::write(dir.join("docs/keep.md"), "# keep\n").unwrap();
    let a_md = dir.join("a.md");
    fs::write(&a_md, "# a\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);
    open_file(&app, cx, &a_md);
    draw_frame(&app, cx);

    // New Folder on a folder row — the #124 input opens on the target.
    let docs = leak_selector(format!("folder-row-{}", dir.join("docs").display()));
    right_click_probe(cx, docs);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-new-folder");
    draw_frame(&app, cx);
    assert!(context_menu_target(&app, cx).is_none(), "the menu closed");
    assert_eq!(
        pending_inline(&app, cx),
        Some(("new-folder".to_string(), Some(dir.join("docs")))),
        "the new-folder input opened on the target folder"
    );
    assert!(
        cx.debug_bounds("explorer-new-file-input-row").is_some(),
        "the prompt row rendered"
    );

    // Cancel so the stub sections below start from a clean state.
    cx.simulate_keystrokes("escape");
    draw_frame(&app, cx);
    assert!(pending_inline(&app, cx).is_none(), "the input cancelled");

    // Delete on a file row — issue #125: the file moves to the OS
    // trash; the open document *is* the deleted file, so it closes
    // (decision #8) and the dark undo toast takes over.
    let a_row = leak_selector(format!("file-row-{}", a_md.display()));
    right_click_probe(cx, a_row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-delete");
    draw_frame(&app, cx);
    assert!(context_menu_target(&app, cx).is_none(), "the menu closed");
    assert!(!a_md.exists(), "the file moved to the OS trash");
    assert_eq!(
        cx.update(|_, app_cx| { app.read(app_cx).document.as_ref().map(|d| d.path.clone()) }),
        None,
        "the open document closed with its file"
    );
    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    assert_eq!(toast.as_deref(), Some("\"a.md\" deleted"));
    assert!(
        cx.debug_bounds("toast-undo").is_some(),
        "the undo action rendered"
    );

    // Search on a folder row — the menu closes, nothing else changes.
    right_click_probe(cx, docs);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-search");
    draw_frame(&app, cx);
    assert!(context_menu_target(&app, cx).is_none(), "the menu closed");
    assert!(pending_inline(&app, cx).is_none(), "no input opened");

    fs::remove_dir_all(&dir).ok();
}

/// The rename commit: Enter on the in-row input renames the file on
/// disk, refreshes the tree, and re-points the open document at the
/// new path — the buffer and its dirty state survive (the #116
/// `move_internal_item` contract).
#[gpui::test]
fn rename_commit_renames_disk_tree_and_open_document(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws123-rename");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("a.md"), "# a\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);
    let a_md = dir.join("a.md");
    open_file(&app, cx, &a_md);
    make_dirty(&app, cx);
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("docbar-dirty-dot").is_some(),
        "the dirty dot shows before the rename"
    );

    // Right-click the open file's row and start the rename.
    let row = leak_selector(format!("file-row-{}", a_md.display()));
    right_click_probe(cx, row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-rename");
    draw_frame(&app, cx);

    assert_eq!(
        pending_inline(&app, cx),
        Some(("rename".to_string(), Some(a_md.clone()))),
        "the in-row rename input targets the file"
    );
    assert!(
        cx.debug_bounds("rename-input").is_some(),
        "the rename input renders in the row"
    );
    assert!(
        cx.debug_bounds("explorer-new-file-input-row").is_none(),
        "the rename does not place a dedicated input row"
    );

    // Type the new name and commit with Enter — the real key path.
    set_pending_input(&app, cx, "b.md");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    draw_frame(&app, cx);

    assert!(pending_inline(&app, cx).is_none(), "the input closed");
    assert!(
        cx.debug_bounds("rename-input").is_none(),
        "the row shows its label again"
    );
    assert!(
        fs::read_to_string(dir.join("b.md")).unwrap() == "# a\n",
        "the disk file carries its content"
    );
    assert!(!dir.join("a.md").exists(), "the old path is gone");

    let b_row = leak_selector(format!("file-row-{}", dir.join("b.md").display()));
    let old_row = leak_selector(format!("file-row-{}", a_md.display()));
    assert!(
        cx.debug_bounds(b_row).is_some(),
        "the rescan lists the new name"
    );
    assert!(
        cx.debug_bounds(old_row).is_none(),
        "the old name is gone from the tree"
    );

    let buffer = editor_text(&app, cx);
    let (path, saved, dirty) = cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        let doc = shell.document.as_ref().expect("the document survives");
        (
            doc.path.clone(),
            doc.saved_text.clone(),
            shell.is_dirty(app_cx),
        )
    });
    // Chained joins keep the row's separator form on Windows.
    assert_eq!(path, dir.join("b.md"), "the document follows the rename");
    assert_eq!(saved, "# a\n", "the saved text is untouched");
    assert!(dirty, "the document stays dirty");
    assert_eq!(buffer, "dirty buffer", "the buffer is untouched");
    assert!(
        cx.debug_bounds("docbar-dirty-dot").is_some(),
        "the dirty dot survives the rename"
    );

    fs::remove_dir_all(&dir).ok();
}

/// A sibling collision keeps the rename input open and toasts the
/// shared `"name already exists"` copy (design §5.1 adopted default —
/// no overwrite, no auto-rename); the disk stays untouched.
#[gpui::test]
fn rename_collision_keeps_the_input_open_and_toasts(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws123-clash");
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

    let row = leak_selector(format!("file-row-{}", a_md.display()));
    right_click_probe(cx, row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-rename");
    draw_frame(&app, cx);

    set_pending_input(&app, cx, "b.md");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    draw_frame(&app, cx);

    assert_eq!(
        pending_inline(&app, cx),
        Some(("rename".to_string(), Some(a_md.clone()))),
        "the input stays open for correction"
    );
    assert!(
        cx.debug_bounds("rename-input").is_some(),
        "the rename input still renders in the row"
    );
    cx.update(|_, app_cx| {
        assert_eq!(
            app.read(app_cx).toast.as_deref(),
            Some(TOAST_NAME_EXISTS),
            "the collision toasts the shared copy"
        );
    });
    assert_eq!(fs::read_to_string(&a_md).unwrap(), "# a\n", "a.md survives");
    assert_eq!(fs::read_to_string(&b_md).unwrap(), "# b\n", "b.md is kept");

    fs::remove_dir_all(&dir).ok();
}

/// An invalid name (path separators) is rejected with the input left
/// open, and an unchanged or empty name cancels silently — in both
/// cases the disk stays untouched and no toast appears.
#[gpui::test]
fn rename_invalid_and_unchanged_names_are_handled(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws123-invalid");
    fs::create_dir_all(&dir).unwrap();
    let a_md = dir.join("a.md");
    fs::write(&a_md, "# a\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    let row = leak_selector(format!("file-row-{}", a_md.display()));
    right_click_probe(cx, row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-rename");
    draw_frame(&app, cx);

    // Invalid: a separator makes the name a path — rejected, input open.
    set_pending_input(&app, cx, "sub/x.md");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert_eq!(
        pending_inline(&app, cx),
        Some(("rename".to_string(), Some(a_md.clone()))),
        "the invalid name keeps the input open"
    );
    assert!(
        !dir.join("sub").exists(),
        "the separator does not create folders"
    );
    assert!(a_md.exists(), "the file is untouched");

    // Unchanged: the same name cancels silently.
    set_pending_input(&app, cx, "a.md");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(
        pending_inline(&app, cx).is_none(),
        "the unchanged name cancels"
    );
    assert!(a_md.exists(), "the file is untouched");

    // Empty: whitespace-only cancels silently too.
    let row = leak_selector(format!("file-row-{}", a_md.display()));
    right_click_probe(cx, row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-rename");
    draw_frame(&app, cx);
    set_pending_input(&app, cx, "   ");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(pending_inline(&app, cx).is_none(), "the empty name cancels");
    cx.update(|_, app_cx| {
        assert!(app.read(app_cx).toast.is_none(), "no toast on cancel");
    });

    fs::remove_dir_all(&dir).ok();
}

/// Escape cancels the inline rename input first (the `on_cancel_menu`
/// order, extended by issue #123), and dismisses an open context menu
/// when no input is pending.
#[gpui::test]
fn escape_cancels_the_rename_input_and_the_menu(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws123-escape");
    fs::create_dir_all(&dir).unwrap();
    let a_md = dir.join("a.md");
    fs::write(&a_md, "# a\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    let row = leak_selector(format!("file-row-{}", a_md.display()));
    right_click_probe(cx, row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-rename");
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("rename-input").is_some(),
        "the rename input is open"
    );

    // Escape cancels the input — the row shows its label again.
    cx.simulate_keystrokes("escape");
    draw_frame(&app, cx);
    assert!(pending_inline(&app, cx).is_none(), "the input cancelled");
    assert!(
        cx.debug_bounds("rename-input").is_none(),
        "the row shows its label again"
    );
    assert!(a_md.exists(), "the file is untouched");

    // With no input pending, Escape dismisses an open menu.
    right_click_probe(cx, row);
    draw_frame(&app, cx);
    assert!(context_menu_target(&app, cx).is_some(), "the menu is open");
    cx.simulate_keystrokes("escape");
    draw_frame(&app, cx);
    assert!(
        context_menu_target(&app, cx).is_none(),
        "the menu dismissed"
    );

    fs::remove_dir_all(&dir).ok();
}

/// Renaming a folder re-points every textual reference: the `expanded`
/// set, `selected_folder`, and an open document inside the folder —
/// and the tree rescan lists the folder's content under the new path.
#[gpui::test]
fn folder_rename_repoints_expansion_selection_and_open_document(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws123-folder");
    let docs = dir.join("docs");
    fs::create_dir_all(&docs).unwrap();
    let keep = docs.join("keep.md");
    fs::write(&keep, "# keep\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    // Expand and select the folder through its real row click.
    click_center(cx, leak_selector(format!("folder-row-{}", docs.display())));
    draw_frame(&app, cx);
    let keep_row = leak_selector(format!("file-row-{}", keep.display()));
    assert!(
        cx.debug_bounds(keep_row).is_some(),
        "the expanded folder lists its file"
    );
    open_file(&app, cx, &keep);
    draw_frame(&app, cx);

    // Rename the folder in place.
    let docs_row = leak_selector(format!("folder-row-{}", docs.display()));
    right_click_probe(cx, docs_row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-rename");
    draw_frame(&app, cx);
    set_pending_input(&app, cx, "renamed");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    draw_frame(&app, cx);

    assert!(pending_inline(&app, cx).is_none(), "the input closed");
    let renamed = dir.join("renamed");
    assert!(
        fs::read_to_string(renamed.join("keep.md")).is_ok(),
        "the folder and its content moved on disk"
    );
    assert!(!docs.exists(), "the old folder path is gone");

    // Chained joins keep the Windows separator form in expectations.
    let new_keep = renamed.join("keep.md");
    let (path, expanded, selected) = cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        (
            shell
                .document
                .as_ref()
                .expect("the document survives")
                .path
                .clone(),
            shell.expanded.iter().cloned().collect::<Vec<_>>(),
            shell.selected_folder.clone(),
        )
    });
    assert_eq!(path, new_keep, "the open document follows the folder");
    assert!(
        expanded.contains(&renamed),
        "the expanded set re-points at the new path"
    );
    assert!(!expanded.contains(&docs), "the old expanded entry is gone");
    assert_eq!(selected, Some(renamed.clone()), "the selection follows");

    // The rescan lists the content under the new path, and the tree
    // still shows it expanded.
    let probe = leak_selector(format!("file-row-{}", new_keep.display()));
    assert!(
        cx.debug_bounds(probe).is_some(),
        "the tree lists the file under the new path"
    );

    fs::remove_dir_all(&dir).ok();
}

/// Review G1 (PR #127): renaming an ancestor folder re-points a
/// `selected_folder` that targets a *descendant* — the nested folder
/// an open file inside it selected — so the header [+ New File]
/// button never targets the stale pre-rename path. The document and
/// the selection both follow the rename into the nested folder.
#[gpui::test]
fn selected_folder_repoints_when_an_ancestor_is_renamed(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws123-ancestor");
    // Chained joins keep the separator form consistent on Windows.
    let deep = dir.join("sub").join("deep");
    fs::create_dir_all(&deep).unwrap();
    let x_md = deep.join("x.md");
    fs::write(&x_md, "# x\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    // Opening a file inside the nested folder selects its parent
    // (`sub/deep`) as the header [+ New File] target (issue #7).
    open_file(&app, cx, &x_md);
    draw_frame(&app, cx);
    let (selection, doc_path) = cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        (
            shell.selected_folder.clone(),
            shell.document.as_ref().map(|d| d.path.clone()),
        )
    });
    assert_eq!(
        selection,
        Some(deep.clone()),
        "the nested folder is the selected target"
    );
    assert_eq!(doc_path, Some(x_md.clone()));

    // Rename the ancestor `sub`.
    let sub_row = leak_selector(format!("folder-row-{}", dir.join("sub").display()));
    right_click_probe(cx, sub_row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-rename");
    draw_frame(&app, cx);
    set_pending_input(&app, cx, "sub2");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    draw_frame(&app, cx);

    let renamed_deep = dir.join("sub2").join("deep");
    let (selection, doc_path) = cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        (
            shell.selected_folder.clone(),
            shell.document.as_ref().map(|d| d.path.clone()),
        )
    });
    assert_eq!(
        selection,
        Some(renamed_deep.clone()),
        "the descendant selection follows the ancestor rename"
    );
    assert_eq!(
        doc_path,
        Some(renamed_deep.join("x.md")),
        "the open document follows the ancestor rename"
    );
    assert!(
        fs::read_to_string(renamed_deep.join("x.md")).is_ok(),
        "the content moved on disk"
    );

    fs::remove_dir_all(&dir).ok();
}
