//! Issue #253 (M1): headless session-restore tests — a no-arg boot
//! restores the persisted workspace/file with silent degradation
//! (SPEC REQ-002), the CLI target overrides and persists (REQ-003),
//! and `CloseFile` clears `open_file` while keeping `workspace_root`
//! (REQ-004). Issue #254 (M2): the layout fields restore too —
//! `mode`, `explorer_collapsed`, and the `expanded` set through
//! [`filter_expanded`](crate::session::filter_expanded) (REQ-004/
//! REQ-005) — with eager persistence on mode switch, sidebar toggle,
//! and folder expand/collapse, and the CLI branch never inheriting
//! stale expansion entries. The pure wire-format and validation
//! gates are unit-tested in `src/session.rs`; these tests drive the
//! real `SlateApp::new_with_target` boot path under config isolation.

use super::helpers::{draw_frame, editor_text, seed, unique_temp_dir};
use crate::app::SlateApp;
use crate::cli::CliTarget;
use crate::recent;
use crate::session::{SESSION_FILE, SessionState};
use crate::view_mode::ViewMode;
use crate::{CloseFile, ModeSplit, ToggleExplorer};
use gpui::TestAppContext;
use std::collections::HashSet;
use std::fs;

/// Seed `<config_dir>/session.toml` with the two M1-restored fields
/// and return the isolated config dir the boot will read.
fn seed_session(
    config: &std::path::Path,
    workspace_root: Option<std::path::PathBuf>,
    open_file: Option<std::path::PathBuf>,
) {
    SessionState {
        workspace_root,
        open_file,
        ..SessionState::default()
    }
    .save(config)
    .expect("session save into the isolated config dir");
}

/// SPEC REQ-002 (acceptance 1): a no-arg launch with a valid
/// `session.toml` restores both `workspace_root` and `open_file` —
/// the explorer root, the document pane, and the editor buffer — and
/// never raises a toast.
#[gpui::test]
fn no_arg_boot_restores_workspace_and_file(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let config = recent::config_dir().expect("isolated config dir");
    let dir = unique_temp_dir("session-restore");
    fs::create_dir_all(&dir).unwrap();
    let md = dir.join("doc.md");
    fs::write(&md, "# restored\n").unwrap();
    let root = fs::canonicalize(&dir).unwrap();
    let md_canonical = fs::canonicalize(&md).unwrap();
    seed_session(
        &config,
        Some(root.clone()),
        Some(md_canonical.clone()),
    );

    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new_with_target(window, cx, None));
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert_eq!(shell.workspace_root.as_deref(), Some(root.as_path()));
        assert_eq!(
            shell.document.as_ref().map(|d| d.path.clone()),
            Some(md_canonical)
        );
        assert!(shell.toast.is_none(), "a clean restore never toasts");
    });
    assert_eq!(editor_text(&app, cx), "# restored\n", "buffer restored");

    fs::remove_dir_all(&dir).ok();
}

/// SPEC REQ-002 (acceptance 2): a deleted `open_file` restores the
/// `workspace_root` with an empty document pane — silently, no toast.
#[gpui::test]
fn missing_open_file_restores_workspace_without_toast(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let config = recent::config_dir().expect("isolated config dir");
    let dir = unique_temp_dir("session-nofile");
    fs::create_dir_all(&dir).unwrap();
    let root = fs::canonicalize(&dir).unwrap();
    let gone = dir.join("gone.md");
    seed_session(&config, Some(root.clone()), Some(gone));

    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new_with_target(window, cx, None));
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert_eq!(
            shell.workspace_root.as_deref(),
            Some(root.as_path()),
            "workspace still restores"
        );
        assert!(shell.document.is_none(), "empty document pane");
        assert!(shell.toast.is_none(), "silent degradation — no toast");
    });

    fs::remove_dir_all(&dir).ok();
}

/// SPEC REQ-002 (acceptance 3, first half): a deleted `workspace_root`
/// boots into the empty state entirely — an `open_file` without a
/// valid workspace never opens (REQ-002 third bullet) — and no toast.
#[gpui::test]
fn missing_workspace_boots_empty_without_toast(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let config = recent::config_dir().expect("isolated config dir");
    // The file exists on disk; the workspace root does not.
    let dir = unique_temp_dir("session-orphan");
    fs::create_dir_all(&dir).unwrap();
    let md = dir.join("doc.md");
    fs::write(&md, "# orphan\n").unwrap();
    let md_canonical = fs::canonicalize(&md).unwrap();
    let gone_root = unique_temp_dir("session-gone-root");
    seed_session(&config, Some(gone_root), Some(md_canonical));

    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new_with_target(window, cx, None));
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert!(shell.workspace_root.is_none(), "empty state");
        assert!(shell.document.is_none(), "file not opened without a workspace");
        assert!(shell.toast.is_none(), "silent degradation — no toast");
    });

    fs::remove_dir_all(&dir).ok();
}

/// SPEC REQ-002 (acceptance 3, second half): a corrupt `session.toml`
/// boots into the empty state — silently, no toast.
#[gpui::test]
fn corrupt_session_file_boots_empty_without_toast(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let config = recent::config_dir().expect("isolated config dir");
    fs::write(config.join(SESSION_FILE), "not valid toml = [").unwrap();

    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new_with_target(window, cx, None));
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert!(shell.workspace_root.is_none(), "empty state");
        assert!(shell.document.is_none(), "empty document pane");
        assert!(shell.toast.is_none(), "silent degradation — no toast");
    });
}

/// SPEC REQ-003 (both acceptances): a validated `CliTarget` beats a
/// pre-populated `session.toml`, and after the launch the file on disk
/// reflects the CLI target's `workspace_root` and `open_file` — a
/// subsequent no-arg launch resumes from the CLI workspace.
#[gpui::test]
fn cli_target_overrides_session_and_persists(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let config = recent::config_dir().expect("isolated config dir");
    // Pre-seed the session pointing at workspace A...
    let old_root = unique_temp_dir("session-old");
    fs::create_dir_all(&old_root).unwrap();
    let old_root = fs::canonicalize(&old_root).unwrap();
    seed_session(&config, Some(old_root.clone()), None);
    // ...and launch with a distinct CLI target (workspace B + file).
    let dir = unique_temp_dir("session-cli");
    fs::create_dir_all(&dir).unwrap();
    let md = dir.join("doc.md");
    fs::write(&md, "# cli wins\n").unwrap();
    let root = fs::canonicalize(&dir).unwrap();
    let md_canonical = fs::canonicalize(&md).unwrap();
    let target = CliTarget {
        root: root.clone(),
        file: Some(md_canonical.clone()),
    };

    let (app, cx) =
        cx.add_window_view(move |window, cx| SlateApp::new_with_target(window, cx, Some(target)));
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert_eq!(
            shell.workspace_root.as_deref(),
            Some(root.as_path()),
            "CLI workspace wins over the saved session"
        );
        assert_eq!(
            shell.document.as_ref().map(|d| d.path.clone()),
            Some(md_canonical.clone())
        );
    });

    // REQ-003: `session.toml` now holds the CLI target's workspace/file.
    let persisted = SessionState::load(&config).expect("CLI target persisted");
    assert_eq!(persisted.workspace_root.as_deref(), Some(root.as_path()));
    assert_eq!(persisted.open_file.as_deref(), Some(md_canonical.as_path()));

    fs::remove_dir_all(&old_root).ok();
    fs::remove_dir_all(&dir).ok();
}

/// SPEC REQ-004: `CloseFile` on the restored document clears
/// `open_file` while `workspace_root` stays — the eager save records
/// both, so the next no-arg launch resumes the workspace with an
/// empty document pane.
#[gpui::test]
fn close_file_clears_open_file_and_keeps_workspace(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let config = recent::config_dir().expect("isolated config dir");
    let dir = unique_temp_dir("session-close");
    fs::create_dir_all(&dir).unwrap();
    let md = dir.join("doc.md");
    fs::write(&md, "# keep the root\n").unwrap();
    let root = fs::canonicalize(&dir).unwrap();
    let md_canonical = fs::canonicalize(&md).unwrap();
    seed_session(&config, Some(root.clone()), Some(md_canonical.clone()));

    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new_with_target(window, cx, None));
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert!(shell.document.is_some(), "restored with the file open");
    });

    // Clean document: the action closes at once (decision #12).
    cx.dispatch_action(CloseFile);
    cx.run_until_parked();
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert!(shell.document.is_none(), "document closed");
    });

    // The eager save recorded both fields (REQ-004).
    let persisted = SessionState::load(&config).expect("session persisted");
    assert_eq!(
        persisted.workspace_root.as_deref(),
        Some(root.as_path()),
        "workspace kept"
    );
    assert_eq!(persisted.open_file, None, "open_file cleared");

    fs::remove_dir_all(&dir).ok();
}

/// Issue #254 (M2, REQ-004): a no-arg boot restores the layout
/// fields — `mode`, `explorer_collapsed`, and the `expanded` set —
/// and each eager hook re-persists: a mode switch, a sidebar toggle,
/// and a folder collapse all land in `session.toml`.
#[gpui::test]
fn layout_restores_on_boot_and_persists_on_toggle(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let config = recent::config_dir().expect("isolated config dir");
    let dir = unique_temp_dir("session-layout");
    fs::create_dir_all(&dir).unwrap();
    let sub = dir.join("journal");
    fs::create_dir_all(&sub).unwrap();
    let md = dir.join("doc.md");
    fs::write(&md, "# layout\n").unwrap();
    let root = fs::canonicalize(&dir).unwrap();
    let sub_canonical = fs::canonicalize(&sub).unwrap();
    let md_canonical = fs::canonicalize(&md).unwrap();
    SessionState {
        workspace_root: Some(root.clone()),
        open_file: Some(md_canonical.clone()),
        expanded: vec![root.clone(), sub_canonical.clone()],
        mode: ViewMode::FullRendered,
        explorer_collapsed: true,
    }
    .save(&config)
    .expect("session save into the isolated config dir");

    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new_with_target(window, cx, None));
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert_eq!(shell.mode, ViewMode::FullRendered, "mode restores");
        assert!(shell.explorer_collapsed, "sidebar collapse restores");
        assert_eq!(
            shell.expanded,
            HashSet::from([root.clone(), sub_canonical.clone()]),
            "expansion set restores"
        );
    });

    // Mode switch persists eagerly (REQ-004).
    cx.dispatch_action(ModeSplit);
    cx.run_until_parked();
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert_eq!(shell.mode, ViewMode::SplitEdit, "mode switched");
    });
    let persisted = SessionState::load(&config).expect("mode switch persisted");
    assert_eq!(persisted.mode, ViewMode::SplitEdit);

    // Sidebar toggle persists eagerly (REQ-004).
    cx.dispatch_action(ToggleExplorer);
    cx.run_until_parked();
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert!(!shell.explorer_collapsed, "sidebar expanded again");
    });
    let persisted = SessionState::load(&config).expect("sidebar toggle persisted");
    assert!(!persisted.explorer_collapsed);

    // Folder collapse persists eagerly (REQ-004).
    cx.update(|_, app_cx| {
        let sub = sub_canonical.clone();
        app.update(app_cx, |shell, shell_cx| shell.toggle_folder(sub, shell_cx));
    });
    cx.run_until_parked();
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert!(
            !shell.expanded.contains(&sub_canonical),
            "collapsed folder leaves the expansion set"
        );
    });
    let persisted = SessionState::load(&config).expect("folder collapse persisted");
    assert_eq!(
        persisted.expanded,
        vec![root],
        "only the root stays expanded on disk"
    );

    fs::remove_dir_all(&dir).ok();
}

/// Issue #254 (M2, REQ-005): stale `expanded` entries never survive
/// a boot — deleted paths, non-directories, and out-of-tree
/// directories are dropped by `filter_expanded`, leaving only the
/// valid in-tree directory (canonicalized).
#[gpui::test]
fn stale_expanded_entries_dropped_on_boot(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let config = recent::config_dir().expect("isolated config dir");
    let dir = unique_temp_dir("session-stale");
    fs::create_dir_all(&dir).unwrap();
    let sub = dir.join("journal");
    fs::create_dir_all(&sub).unwrap();
    let file = dir.join("notes.txt");
    fs::write(&file, "x").unwrap();
    let outside = unique_temp_dir("session-stale-outside");
    let root = fs::canonicalize(&dir).unwrap();
    SessionState {
        workspace_root: Some(root.clone()),
        open_file: None,
        // One valid directory + deleted + non-directory + out-of-tree.
        expanded: vec![sub.clone(), dir.join("deleted"), file.clone(), outside.clone()],
        ..SessionState::default()
    }
    .save(&config)
    .expect("session save into the isolated config dir");

    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new_with_target(window, cx, None));
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert_eq!(shell.workspace_root.as_deref(), Some(root.as_path()));
        assert_eq!(
            shell.expanded,
            HashSet::from([fs::canonicalize(&sub).unwrap()]),
            "only the valid in-tree directory survives"
        );
    });

    // Gatekeeper G1 (PR #256): with `open_file: None` the boot's final
    // save must leave the filtered set on disk — the stale entries are
    // self-healed away and the valid one survives an early exit.
    let persisted = SessionState::load(&config).expect("boot re-persisted");
    assert_eq!(
        persisted.expanded,
        vec![fs::canonicalize(&sub).unwrap()],
        "session.toml holds only the filtered entry after boot"
    );

    fs::remove_dir_all(&dir).ok();
    fs::remove_dir_all(&outside).ok();
}

/// Issue #254 (M2, DESIGN §Data Flow): a CLI launch into workspace B
/// ignores the stale `expanded` set of session A — the tree boots
/// with only the CLI workspace root expanded, and the persisted file
/// reflects workspace B.
#[gpui::test]
fn cli_boot_does_not_apply_stale_expanded(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let config = recent::config_dir().expect("isolated config dir");
    // Session A: workspace root + an expanded subdir...
    let old_root = unique_temp_dir("session-stale-a");
    fs::create_dir_all(&old_root).unwrap();
    let old_sub = old_root.join("journal");
    fs::create_dir_all(&old_sub).unwrap();
    let old_root = fs::canonicalize(&old_root).unwrap();
    SessionState {
        workspace_root: Some(old_root.clone()),
        open_file: None,
        expanded: vec![old_root.clone(), fs::canonicalize(&old_sub).unwrap()],
        ..SessionState::default()
    }
    .save(&config)
    .expect("session save into the isolated config dir");
    // ...and the CLI opens a different workspace B.
    let dir = unique_temp_dir("session-cli-b");
    fs::create_dir_all(&dir).unwrap();
    let root_b = fs::canonicalize(&dir).unwrap();
    let target = CliTarget {
        root: root_b.clone(),
        file: None,
    };

    let (app, cx) =
        cx.add_window_view(move |window, cx| SlateApp::new_with_target(window, cx, Some(target)));
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert_eq!(shell.workspace_root.as_deref(), Some(root_b.as_path()));
        assert_eq!(
            shell.expanded,
            HashSet::from([root_b.clone()]),
            "only the CLI workspace root is expanded — no stale entries"
        );
    });

    let persisted = SessionState::load(&config).expect("CLI boot persisted");
    assert_eq!(persisted.workspace_root.as_deref(), Some(root_b.as_path()));
    assert_eq!(
        persisted.expanded,
        vec![root_b],
        "persisted expansion is the CLI root only"
    );

    fs::remove_dir_all(&old_root).ok();
    fs::remove_dir_all(&dir).ok();
}