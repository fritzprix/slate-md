//! Issue #89: headless structural UI tests for the app shell.
//!
//! `#[gpui::test]` + `TestAppContext` run the real `SlateApp` on gpui's
//! test platform — `NoopTextSystem`, no renderer, no OS window server —
//! so boot, typing, the preview debounce, mode switches, theme switches,
//! and file open are verified without a display server (no Xvfb on CI).
//!
//! Config isolation: [`recent::set_config_dir_override`] redirects
//! `config_dir()` to a fresh temp dir per test, so `theme-state.toml`
//! and recent-folder writes never touch the real user config directory.
//! [`ConfigIsolation`] removes the dir and clears the override on drop —
//! even on panic, so a later test on the same thread never inherits a
//! stale override.
//!
//! Every import here is by name — no `use super::*;`, no `use gpui::*;`.
//! gpui re-exports the `test` attribute macro, so a glob import would
//! make the `#[test]` that `#[gpui::test]` generates resolve back to
//! `#[gpui::test]` ("recursion limit reached while expanding `#[test]`").

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gpui::{Entity, Focusable, KeyBinding, TestAppContext, VisualTestContext};
use gpui_component::{Theme, ThemeMode};

use crate::editor_theme;
use crate::recent;
use crate::theme::VariantKind;
use crate::theme_state::{THEME_STATE_FILE, ThemeState};
use crate::view_mode::ViewMode;
use crate::{CancelMenu, ModeRaw, ModeRendered, ModeSplit, NewFile, OpenFolder, QuitApp, SaveFile};

use super::{SlateApp, ThemeColors};

/// Unique suffix for per-test temp dirs.
static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(prefix: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "{prefix}-{}-{}",
        std::process::id(),
        TEST_SEQ.fetch_add(1, Ordering::SeqCst)
    ))
}

/// Per-test config isolation (issue #89): redirects
/// [`recent::config_dir`] to a fresh `<temp>/<unique>/slate-md` dir —
/// the same leaf name as the production layout — and removes it (plus
/// the override) on drop.
struct ConfigIsolation {
    root: PathBuf,
}

impl ConfigIsolation {
    fn install() -> Self {
        let root = unique_temp_dir("slate-md-headless");
        let dir = root.join("slate-md");
        fs::create_dir_all(&dir).expect("create temp config dir");
        recent::set_config_dir_override(Some(dir));
        ConfigIsolation { root }
    }
}

impl Drop for ConfigIsolation {
    fn drop(&mut self) {
        recent::set_config_dir_override(None);
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Runs `main`'s pre-window setup against the test context (mirrors
/// `src/main.rs:53-96`): component init, restore-or-Light variant,
/// editor-theme overlay, and the app's key bindings. The caller opens
/// the window itself so the `VisualTestContext` borrow stays local.
fn seed(cx: &TestAppContext) -> ConfigIsolation {
    let isolation = ConfigIsolation::install();
    cx.update(|app| gpui_component::init(app));
    let restored = recent::config_dir().and_then(|dir| ThemeState::load(&dir));
    let mode = match restored.map(|state| state.variant) {
        Some(VariantKind::Dark) => ThemeMode::Dark,
        _ => ThemeMode::Light,
    };
    cx.update(|app| {
        Theme::change(mode, None, app);
        editor_theme::apply_active_editor_theme(app);
    });
    cx.update(|app| {
        app.bind_keys([
            KeyBinding::new("ctrl-o", OpenFolder, None),
            KeyBinding::new("cmd-o", OpenFolder, None),
            KeyBinding::new("ctrl-n", NewFile, None),
            KeyBinding::new("cmd-n", NewFile, None),
            KeyBinding::new("ctrl-s", SaveFile, None),
            KeyBinding::new("cmd-s", SaveFile, None),
            KeyBinding::new("ctrl-1", ModeSplit, None),
            KeyBinding::new("cmd-1", ModeSplit, None),
            KeyBinding::new("ctrl-2", ModeRaw, None),
            KeyBinding::new("cmd-2", ModeRaw, None),
            KeyBinding::new("ctrl-3", ModeRendered, None),
            KeyBinding::new("cmd-3", ModeRendered, None),
            KeyBinding::new("cmd-q", QuitApp, None),
            KeyBinding::new("ctrl-q", QuitApp, None),
            KeyBinding::new("escape", CancelMenu, None),
        ]);
    });
    isolation
}

/// Writes a temp `.md` fixture; [`cleanup_temp_md`] removes it with
/// its directory when the test ends.
fn write_temp_md(name: &str, text: &str) -> PathBuf {
    let dir = unique_temp_dir("slate-md-headless-file");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    fs::write(&path, text).unwrap();
    path
}

fn cleanup_temp_md(path: &Path) {
    if let Some(parent) = path.parent() {
        let _ = fs::remove_dir_all(parent);
    }
}

/// Opens `path` through the shell's real `open_file` (the same entry
/// the explorer and link routing use).
fn open_file(app: &Entity<SlateApp>, cx: &mut VisualTestContext, path: &Path) {
    cx.update(|window, app_cx| {
        let path = path.to_path_buf();
        app.update(app_cx, |shell, shell_cx| {
            shell.open_file(path, window, shell_cx)
        });
    });
}

/// Focuses the editor's focus handle so `simulate_input` reaches the
/// buffer — the shell focuses its own handle at startup, and the issue
/// #89 spike showed typed text never lands until the editor is focused.
fn focus_editor(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|window, app_cx| {
        let handle = app
            .read(app_cx)
            .editor_state
            .read(app_cx)
            .focus_handle(app_cx);
        window.focus(&handle, app_cx);
    });
}

/// Refreshes the preview's parse cache without a frame: calls
/// `PreviewView::preview_blocks` directly (the harness contract).
fn refresh_preview(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|_, app_cx| {
        let preview = app.read(app_cx).preview_view.clone();
        preview.update(app_cx, |pv, pv_cx| {
            pv.preview_blocks(pv_cx);
        });
    });
}

/// The text the parse cache holds, if any.
fn parse_cache_text(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, app_cx| {
        let preview = app.read(app_cx).preview_view.clone();
        preview
            .read(app_cx)
            .parse_cache
            .as_ref()
            .map(|(text, _)| text.clone())
    })
}

/// The editor buffer's current text.
fn editor_text(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, app_cx| {
        let editor = app.read(app_cx).editor_state.clone();
        editor.read(app_cx).text().to_string()
    })
}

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
