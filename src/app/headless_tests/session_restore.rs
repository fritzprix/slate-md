//! Issue #253 (M1): headless session-restore tests — a no-arg boot
//! restores the persisted workspace/file with silent degradation
//! (SPEC REQ-002), the CLI target overrides and persists (REQ-003),
//! and `CloseFile` clears `open_file` while keeping `workspace_root`
//! (REQ-004). The pure wire-format and validation gates are
//! unit-tested in `src/session.rs`; these tests drive the real
//! `SlateApp::new_with_target` boot path under config isolation.

use super::helpers::{draw_frame, editor_text, seed, unique_temp_dir};
use crate::app::SlateApp;
use crate::cli::CliTarget;
use crate::recent;
use crate::session::{SESSION_FILE, SessionState};
use crate::CloseFile;
use gpui::TestAppContext;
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