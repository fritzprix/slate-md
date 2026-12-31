//! Issue #89: boot state, document open/typing debounce, mode and theme
//! switching — plus the #117 CLI startup target.

use super::helpers::{
    cleanup_temp_md, draw_frame, editor_text, focus_editor, open_file, parse_cache_text,
    refresh_preview, seed, unique_temp_dir, write_temp_md,
};
use crate::ModeRendered;
use crate::app::{SlateApp, ThemeColors};
use crate::bundled_fonts;
use crate::cli;
use crate::editor_theme;
use crate::recent;
use crate::theme::VariantKind;
use crate::theme_state::{THEME_STATE_FILE, ThemeState};
use crate::view_mode::ViewMode;
use gpui::TestAppContext;
use std::ffi::OsString;
use std::fs;
use std::time::Duration;

/// Test 1 (issue #89): boot state — no document, empty editor, no parse
/// cache, Split Edit mode, Light variant (first run: the temp config dir
/// has no `theme-state.toml`).
#[gpui::test]
fn boot_state_is_light_split_with_empty_document(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert!(shell.document.is_none());
        assert_eq!(shell.mode, ViewMode::SplitEdit);
        assert!(shell.preview_view.read(app_cx).parse_cache.is_none());
        assert_eq!(editor_theme::active_variant(app_cx), VariantKind::Light);
    });
    assert_eq!(editor_text(&app, cx), "");
}

/// Issue #156 (M1): the bundled-font registration step wired into
/// `seed_in` (and `main.rs`) succeeds against the headless text system.
/// The headless platform uses gpui's `NoopTextSystem` — `add_fonts`
/// reports success without indexing, and `font_id` always resolves — so
/// this test verifies the wiring only; the embedded binaries' validity
/// is covered by the fontdb tests in `src/bundled_fonts.rs`.
#[gpui::test]
fn bundled_fonts_register_without_error(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    cx.update(|app| {
        bundled_fonts::register_bundled_fonts(app)
            .expect("bundled font registration must succeed headlessly");
    });
}

/// Test 2 (issue #89): file open loads the buffer and, on the next
/// refresh, the parse cache (`open_file` sets `parse_now`, so no clock
/// advance is needed).
#[gpui::test]
fn open_file_loads_buffer_and_parse_cache(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let text = "# Title\n\nBody **text**.\n";
    let file = write_temp_md("doc.md", text);

    open_file(&app, cx, &file);
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert!(shell.document.is_some());
        assert_eq!(shell.editor_state.read(app_cx).text().to_string(), text);
    });
    refresh_preview(&app, cx);
    assert_eq!(parse_cache_text(&app, cx).as_deref(), Some(text));
    cleanup_temp_md(&file);
}

/// Test 3 (issue #89): typing keeps the stale parse tree inside the
/// debounce window; after advancing the scheduler clock past the
/// highlight parse (150 ms) + the preview debounce (180 ms) with a
/// margin, the typed text lands in the cache — no real sleep. The clock
/// advances in two stages so the highlight-parse re-stamp (it fires
/// ~150 ms after the edit and restarts the debounce) settles inside the
/// window.
#[gpui::test]
fn typing_settles_parse_cache_after_debounce(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let text = "hello\n";
    let file = write_temp_md("doc.md", text);

    open_file(&app, cx, &file);
    focus_editor(&app, cx);
    refresh_preview(&app, cx);
    assert_eq!(parse_cache_text(&app, cx).as_deref(), Some(text));

    cx.simulate_input("!");
    let typed = editor_text(&app, cx);
    assert_ne!(typed, text);

    // Inside the debounce window: a refresh keeps the stale tree.
    refresh_preview(&app, cx);
    assert_eq!(parse_cache_text(&app, cx).as_deref(), Some(text));

    // Past 150 ms + 180 ms + margin, in stages.
    cx.background_executor
        .advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
    cx.background_executor
        .advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
    refresh_preview(&app, cx);
    assert_eq!(parse_cache_text(&app, cx).as_deref(), Some(typed.as_str()));
    cleanup_temp_md(&file);
}

/// Test 4 (issue #89): a mode switch clears the debounce window
/// (`set_mode` resets `last_edit_at`), so the next refresh parses
/// immediately — no clock advance.
#[gpui::test]
fn mode_switch_refreshes_parse_cache_immediately(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let text = "hello\n";
    let file = write_temp_md("doc.md", text);

    open_file(&app, cx, &file);
    focus_editor(&app, cx);
    refresh_preview(&app, cx);

    cx.simulate_input("!");
    let typed = editor_text(&app, cx);
    refresh_preview(&app, cx);
    // Still inside the debounce window: the stale tree is kept.
    assert_eq!(parse_cache_text(&app, cx).as_deref(), Some(text));

    cx.dispatch_action(ModeRendered);
    refresh_preview(&app, cx);
    assert_eq!(parse_cache_text(&app, cx).as_deref(), Some(typed.as_str()));
    cleanup_temp_md(&file);
}

/// Test 5 (issue #89): the theme switch updates the active variant and
/// the resolved chrome colors (issue #80's single-source contract), and
/// persists the new variant to `theme-state.toml`.
#[gpui::test]
fn theme_switch_updates_variant_and_chrome_colors(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));

    let (before_variant, before_colors) = cx.update(|_, app_cx| {
        (
            editor_theme::active_variant(app_cx),
            ThemeColors::active(app_cx),
        )
    });
    assert_eq!(before_variant, VariantKind::Light);

    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.set_variant(VariantKind::Dark, shell_cx)
        });
    });

    cx.update(|_, app_cx| {
        assert_eq!(editor_theme::active_variant(app_cx), VariantKind::Dark);
        assert_ne!(ThemeColors::active(app_cx), before_colors);
    });

    let dir = recent::config_dir().expect("config dir under test override");
    let state = ThemeState::load(&dir).expect("theme-state.toml saved");
    assert_eq!(state.variant, VariantKind::Dark);
}

/// Test 6 (issue #89): isolation — after the theme switch, the temp
/// config dir holds `theme-state.toml` with the new variant, and the
/// dir is a per-test temp root, never the real user config path.
#[gpui::test]
fn theme_switch_persists_only_to_temp_config_dir(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));

    // The override is active for the whole test: every persistence
    // write resolves to this temp dir.
    let dir = recent::config_dir().expect("config dir under test override");
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.set_variant(VariantKind::Dark, shell_cx)
        });
    });

    assert!(
        dir.join(THEME_STATE_FILE).is_file(),
        "theme-state.toml must land in the temp config dir"
    );
    let state = ThemeState::load(&dir).expect("loads from temp config dir");
    assert_eq!(state.variant, VariantKind::Dark);
    assert!(dir.starts_with(std::env::temp_dir()));
    assert_eq!(
        dir.file_name().and_then(|name| name.to_str()),
        Some("slate-md")
    );
}

// ----- issue #117: CLI startup target ----------------------------------
//
// The parser itself is unit-tested in `src/cli.rs`; this startup test
// drives the real `parse_args` → `SlateApp::new_with_target` path: the
// validated Markdown file resolves to `{ parent root, file }`, and the
// constructor applies it — explorer root + `RecentFolders` record +
// document pane.

/// Issue #117 (acceptance 2 + 3): `slate-md <file.md>` startup — the
/// canonical parent directory becomes the explorer root (recorded in
/// `RecentFolders`) and the file loads into the document pane.
#[gpui::test]
fn cli_target_startup_opens_root_and_document(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let dir = unique_temp_dir("cli117");
    fs::create_dir_all(&dir).unwrap();
    let md = dir.join("doc.md");
    fs::write(&md, "# cli\n").unwrap();

    // The real parser resolves the path (canonical root + file)...
    let action = cli::parse_args(&[OsString::from(md.as_os_str())]);
    let target = match action {
        cli::CliAction::Run {
            target: Some(target),
            ignored,
        } => {
            assert!(ignored.is_empty());
            target
        }
        other => panic!("expected a run target, got {other:?}"),
    };

    let (app, cx) =
        cx.add_window_view(move |window, cx| SlateApp::new_with_target(window, cx, Some(target)));
    draw_frame(&app, cx);

    let root = fs::canonicalize(&dir).unwrap();
    // `Document.path` holds the parser's canonical file path — on Windows
    // that is a verbatim `\\?\` path, so compare canonical forms on both
    // sides (canonicalize of the same input is idempotent).
    let md_canonical = fs::canonicalize(&md).unwrap();
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert_eq!(shell.workspace_root.as_deref(), Some(root.as_path()));
        assert_eq!(
            shell.document.as_ref().map(|d| d.path.clone()),
            Some(md_canonical)
        );
        assert!(
            shell.recent.folders().contains(&root),
            "root recorded in RecentFolders"
        );
    });
    assert_eq!(editor_text(&app, cx), "# cli\n");

    fs::remove_dir_all(&dir).ok();
}
