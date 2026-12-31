//! Issue #113: the in-window File menu (state, save/close guards, dirty
//! close confirm, recent-folder submenu).

use super::helpers::{
    cleanup_temp_md, draw_frame, editor_text, open_file, px_f32, seed, unique_temp_dir,
    write_temp_md,
};
use super::settings::click_probe;
use crate::app::SlateApp;
use crate::close_flow::{DialogChoice, PendingClose};
use crate::recent;
use crate::theme::VariantKind;
use crate::{CancelMenu, CloseFile};
use gpui::{Entity, Modifiers, Point, TestAppContext, VisualTestContext, px};
use std::fs;
use std::path::PathBuf;

// ----- issue #113: the in-window File menu ----------------------------
//
// Probe mechanics: the menu bar row (`menu-bar`), the `File` trigger
// (`file-menu-trigger`), the dropdown panel (`file-menu-panel`), and
// every entry row carry `.debug_selector(...)` (a no-op outside test
// builds), so the tests below click rows and read state exactly like
// the issue #99/#100 chrome tests. The outside-click point is derived
// from the window bounds so it never depends on a hardcoded size.

/// The File dropdown's open flags: `(file_menu_open, recent_submenu_open)`.
pub(super) fn file_menu_state(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> (bool, bool) {
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        (shell.file_menu_open, shell.recent_submenu_open)
    })
}

/// The pending dialog's variant as a static label, for assertions.
pub(super) fn pending_close_kind(
    app: &Entity<SlateApp>,
    cx: &mut VisualTestContext,
) -> Option<&'static str> {
    cx.update(|_, app_cx| match app.read(app_cx).pending_close {
        None => None,
        Some(PendingClose::SwitchTo(_)) => Some("switch-to"),
        Some(PendingClose::Quit) => Some("quit"),
        Some(PendingClose::CloseDocument) => Some("close-document"),
        Some(PendingClose::SwitchFolder(_)) => Some("switch-folder"),
    })
}

/// Answers the unsaved-changes dialog through the shell's real handler
/// (the dialog buttons dispatch the same choice).
pub(super) fn choose(app: &Entity<SlateApp>, cx: &mut VisualTestContext, choice: DialogChoice) {
    cx.update(|window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.on_dialog_choice(choice, window, shell_cx)
        })
    });
}

/// Makes the open document dirty the way typing does: replaces the
/// editor buffer, which `Document::is_dirty` compares against the
/// saved original.
pub(super) fn make_dirty(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.editor_state.update(shell_cx, |state, cx| {
                state.set_value("dirty buffer".to_string(), window, cx)
            });
        })
    });
}

/// Records recent folders through the shell's own list (the per-test
/// config isolation keeps the persistence write in the temp dir).
fn seed_recent(app: &Entity<SlateApp>, cx: &mut VisualTestContext, dirs: &[PathBuf]) {
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, _cx| {
            for dir in dirs {
                shell.recent.record(dir);
            }
            if let Some(config) = recent::config_dir() {
                let _ = shell.recent.save(&config);
            }
        })
    });
}

/// Expands the recent flyout through the shell's handler — hover is
/// not simulatable on the test platform, so the tests take the same
/// seam the issue #91/#92 picker tests use.
fn open_recent_submenu(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|_, app_cx| app.update(app_cx, |shell, cx| shell.open_recent_submenu(cx)));
}

/// Issue #113: the 30px menu bar renders with the `File` trigger, the
/// trigger opens the dropdown (all six entries), Escape and an outside
/// click dismiss it, and the bar survives the dark variant — the
/// chrome reads `ThemeColors`, never a hardcoded light palette.
#[gpui::test]
fn file_menu_opens_and_closes(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);

    // The menu bar: a 30px row with the trigger inside it.
    let bar = cx.debug_bounds("menu-bar").expect("menu-bar probe");
    assert!(
        (px_f32(bar.size.height) - 30.0).abs() <= 0.5,
        "menu bar is 30px, got {:?}",
        bar.size
    );
    let trigger = cx.debug_bounds("file-menu-trigger").expect("trigger probe");
    assert!(
        px_f32(trigger.origin.y) >= px_f32(bar.origin.y)
            && px_f32(trigger.origin.y) + px_f32(trigger.size.height)
                <= px_f32(bar.origin.y) + px_f32(bar.size.height),
        "the File trigger sits inside the menu bar: trigger={trigger:?} bar={bar:?}"
    );
    assert!(
        cx.debug_bounds("file-menu-panel").is_none(),
        "dropdown starts closed"
    );

    // The trigger opens the dropdown with every entry.
    click_probe(cx, "file-menu-trigger");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(file_menu_state(&app, cx).0, "trigger opens the dropdown");
    assert!(
        cx.debug_bounds("file-menu-panel").is_some(),
        "panel renders"
    );
    for selector in [
        "file-menu-new",
        "file-menu-open-folder",
        "file-menu-recent",
        "file-menu-save",
        "file-menu-close",
        "file-menu-quit",
    ] {
        assert!(cx.debug_bounds(selector).is_some(), "{selector} renders");
    }

    // Escape dismisses (the CancelMenu binding).
    cx.dispatch_action(CancelMenu);
    draw_frame(&app, cx);
    assert!(!file_menu_state(&app, cx).0, "Escape closes the dropdown");
    assert!(cx.debug_bounds("file-menu-panel").is_none());

    // Reopen, then click the far corner — outside the panel — and the
    // full-window catcher dismisses.
    click_probe(cx, "file-menu-trigger");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(file_menu_state(&app, cx).0, "menu reopened");
    let size = cx.update(|window, _| window.bounds().size);
    cx.simulate_click(
        Point::new(px(px_f32(size.width) - 24.), px(px_f32(size.height) - 24.)),
        Modifiers::none(),
    );
    draw_frame(&app, cx);
    assert!(!file_menu_state(&app, cx).0, "outside click closes");

    // The bar renders in the dark variant too (issue #113 acceptance:
    // Light and Dark, both through `ThemeColors`).
    cx.update(|_, app_cx| app.update(app_cx, |shell, cx| shell.set_variant(VariantKind::Dark, cx)));
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("menu-bar").is_some(),
        "menu bar survives the dark switch"
    );
}

/// Issue #113: with no document open, `Save` and `Close File` render
/// disabled — the rows still paint (probe-backed) but clicking them
/// changes nothing: no document, no dialog. The enabled path is
/// covered by the close test below.
#[gpui::test]
fn file_menu_save_and_close_disabled_without_document(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);

    click_probe(cx, "file-menu-trigger");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("file-menu-save").is_some() && cx.debug_bounds("file-menu-close").is_some(),
        "the disabled rows still render"
    );

    // Save without a document: a no-op. (The click also reaches the
    // catcher, which dismisses the menu — reopened below.)
    click_probe(cx, "file-menu-save");
    cx.run_until_parked();
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert!(
            shell.document.is_none(),
            "Save is a no-op without a document"
        );
        assert!(
            shell.pending_close.is_none(),
            "Save raises no dialog without a document"
        );
    });

    click_probe(cx, "file-menu-trigger");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(file_menu_state(&app, cx).0, "menu reopened");
    click_probe(cx, "file-menu-close");
    cx.run_until_parked();
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert!(
            shell.document.is_none(),
            "Close File is a no-op without a document"
        );
        assert!(
            shell.pending_close.is_none(),
            "Close File raises no dialog without a document"
        );
    });
}

/// Issue #113: `Close File` on a clean document — both the ⌘W action
/// and the menu row — returns to the empty state at once; a dirty
/// document confirms first (the extended decision #12): Don't Save
/// closes without writing, Save writes then closes.
#[gpui::test]
fn close_file_clean_closes_and_dirty_confirms(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md("close113.md", "# Keep\n");

    // Clean: the action (⌘W / Ctrl+W) closes at once.
    open_file(&app, cx, &file);
    cx.run_until_parked();
    cx.dispatch_action(CloseFile);
    cx.run_until_parked();
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert!(shell.document.is_none(), "clean document closes");
        assert!(
            shell.pending_close.is_none(),
            "no dialog for a clean document"
        );
    });
    assert_eq!(editor_text(&app, cx), "", "buffer cleared");

    // Dirty: the File menu's row confirms first.
    open_file(&app, cx, &file);
    make_dirty(&app, cx);
    click_probe(cx, "file-menu-trigger");
    cx.run_until_parked();
    draw_frame(&app, cx);
    click_probe(cx, "file-menu-close");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert_eq!(
        pending_close_kind(&app, cx).as_deref(),
        Some("close-document"),
        "dirty document confirms before closing"
    );
    cx.update(|_, app_cx| {
        assert!(
            app.read(app_cx).document.is_some(),
            "the document waits for the dialog"
        );
    });
    // Don't Save: closes without writing.
    choose(&app, cx, DialogChoice::Discard);
    cx.run_until_parked();
    cx.update(|_, app_cx| {
        assert!(app.read(app_cx).document.is_none(), "Discard closes");
    });
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "# Keep\n",
        "Discard did not write"
    );

    // Dirty again: Save writes, then closes.
    open_file(&app, cx, &file);
    make_dirty(&app, cx);
    cx.dispatch_action(CloseFile);
    cx.run_until_parked();
    assert_eq!(
        pending_close_kind(&app, cx).as_deref(),
        Some("close-document")
    );
    choose(&app, cx, DialogChoice::Save);
    cx.run_until_parked();
    cx.update(|_, app_cx| {
        assert!(app.read(app_cx).document.is_none(), "Save closes");
    });
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "dirty buffer",
        "Save wrote the buffer before closing"
    );
    cleanup_temp_md(&file);
}

/// Issue #113: `Open Recent ▸` lists the recent folders and selecting
/// one switches the workspace (clean state: at once; dirty document:
/// after the confirmation). Issue #142: the document closes with the
/// switch. A vanished folder is dropped from the list — the explorer
/// row's issue #63 contract.
#[gpui::test]
fn open_recent_lists_and_switches_workspace(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir_a = unique_temp_dir("slate-md-ws-a");
    let dir_b = unique_temp_dir("slate-md-ws-b");
    fs::create_dir_all(&dir_a).unwrap();
    fs::create_dir_all(&dir_b).unwrap();
    // Most recent first: b was recorded last.
    seed_recent(&app, cx, &[dir_a.clone(), dir_b.clone()]);

    click_probe(cx, "file-menu-trigger");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("file-menu-recent-row-0").is_none(),
        "submenu starts collapsed"
    );
    open_recent_submenu(&app, cx);
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(
        file_menu_state(&app, cx).1,
        "the flyout handler expands the recent list"
    );
    assert!(
        cx.debug_bounds("file-menu-recent-row-0").is_some(),
        "recent folders render"
    );

    // Clean state: selecting switches at once (row 0 = dir_b).
    click_probe(cx, "file-menu-recent-row-0");
    cx.run_until_parked();
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert_eq!(
            shell.workspace_root.as_deref(),
            Some(dir_b.as_path()),
            "the selected folder becomes the workspace"
        );
        assert!(shell.tree.is_some(), "the tree rescanned");
        assert!(!shell.file_menu_open, "the click dismissed the menu");
    });

    // Dirty document: the switch back to dir_a confirms first — and
    // the document closes with it (issue #142).
    let file = write_temp_md("recent113.md", "# Recent\n");
    open_file(&app, cx, &file);
    make_dirty(&app, cx);
    click_probe(cx, "file-menu-trigger");
    cx.run_until_parked();
    draw_frame(&app, cx);
    open_recent_submenu(&app, cx);
    cx.run_until_parked();
    draw_frame(&app, cx);
    click_probe(cx, "file-menu-recent-row-1");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert_eq!(
        pending_close_kind(&app, cx).as_deref(),
        Some("switch-folder"),
        "dirty document confirms before the switch"
    );
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert_eq!(
            shell.workspace_root.as_deref(),
            Some(dir_b.as_path()),
            "the switch waits for the dialog"
        );
        assert!(shell.document.is_some(), "the document stays open");
    });
    choose(&app, cx, DialogChoice::Discard);
    cx.run_until_parked();
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert_eq!(
            shell.workspace_root.as_deref(),
            Some(dir_a.as_path()),
            "Discard carries the switch out"
        );
        assert!(
            shell.document.is_none(),
            "the folder switch closes the document (issue #142)"
        );
    });

    // A vanished folder is dropped from the list instead of opening
    // (the explorer row's issue #63 contract). Note the recent order:
    // the phase above's `set_workspace_root(dir_a)` re-recorded dir_a
    // to the top, so the list now reads [dir_a, dir_b] — row 1 is the
    // folder about to vanish.
    let _ = fs::remove_dir_all(&dir_b);
    click_probe(cx, "file-menu-trigger");
    cx.run_until_parked();
    draw_frame(&app, cx);
    open_recent_submenu(&app, cx);
    cx.run_until_parked();
    draw_frame(&app, cx);
    click_probe(cx, "file-menu-recent-row-1");
    cx.run_until_parked();
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert_eq!(
            shell.recent.folders(),
            &[dir_a.clone()],
            "the vanished folder is dropped from the list"
        );
        assert_eq!(
            shell.workspace_root.as_deref(),
            Some(dir_a.as_path()),
            "no switch for a vanished folder"
        );
        assert!(!shell.file_menu_open, "the click dismissed the menu");
    });
    let saved =
        recent::RecentFolders::load(&recent::config_dir().expect("config dir under test override"));
    assert_eq!(saved.folders(), &[dir_a.clone()], "the drop persisted");

    cleanup_temp_md(&file);
    let _ = fs::remove_dir_all(&dir_a);
    let _ = fs::remove_dir_all(&dir_b);
}
