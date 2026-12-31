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

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    ClipboardItem, Entity, EntityInputHandler, ExternalPaths, FileDropEvent, Focusable, KeyBinding,
    Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, ScrollDelta, ScrollEvent, ScrollSource, Size, TestAppContext, TouchPhase,
    VisualTestContext, px,
};
use gpui_component::input::Undo;
use gpui_component::{Theme, ThemeMode};

use crate::bundled_fonts;
use crate::cli;
use crate::close_flow::{DialogChoice, PendingClose};
use crate::editor_theme;
use crate::keybindings::{self, PresetId, Warning};
use crate::markdown_render::ReadingWidth;
use crate::pdf_options::{PaperSize, PdfMargins, PdfOptions, PdfTheme};
use crate::plantuml::DiagramView;
use crate::recent;
use crate::surfaces::{RenderView, SurfaceKind};
use crate::theme::{self, VariantKind};
use crate::theme_github::{GitHubError, HttpResponse, HttpTransport};
use crate::theme_manage;
use crate::theme_presets;
use crate::theme_state::{THEME_STATE_FILE, ThemeState};
use crate::theme_watch::{WATCH_DEBOUNCE, WatchEvent, WatchEventKind};
use crate::ui_state::{UI_STATE_FILE, UiState};
use crate::view_mode::ViewMode;
use crate::{
    CancelMenu, CloseFile, ExportPdf, ModeRaw, ModeRendered, ModeSplit, NewFile, OpenFolder,
    QuitApp, SaveFile, ToggleExplorer,
};

use super::preview_view::RENDER_WAKE_POLL;
use super::vim_mode;
use super::{
    ActivePicker, ColorBlock, ContextMenuTarget, CustomizerSection, EXTERNAL_DROP_EXPAND_DWELL,
    GithubInstallPhase, InlineInputKind, SEARCH_SCAN_DEBOUNCE, SlateApp, TOAST_DISMISS,
    TOAST_NAME_EXISTS, TOAST_UNDO_DISMISS, ThemeColors, ToastAction, ToastMark,
    clear_recorded_opens, recorded_opens, sha256_hex,
};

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
        // Issue #91: the user-theme slot is thread-local like the config
        // override — start every test on the built-in theme.
        theme::set_active_user_theme(None);
        ConfigIsolation { root }
    }
}

impl Drop for ConfigIsolation {
    fn drop(&mut self) {
        recent::set_config_dir_override(None);
        theme::set_active_user_theme(None);
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Runs `main`'s pre-window setup against the test context (mirrors
/// `src/main.rs:53-100`): component init, restore-or-Light variant,
/// the issue #91 theme-restore step, editor-theme overlay, and the
/// app's key bindings. The caller opens the window itself so the
/// `VisualTestContext` borrow stays local.
fn seed(cx: &TestAppContext) -> ConfigIsolation {
    let isolation = ConfigIsolation::install();
    seed_in(cx);
    isolation
}

/// The setup without the isolation install — tests that must write
/// `theme-state.toml` / user-theme fixtures *before* the restore step
/// (issue #91 test 7) install [`ConfigIsolation`] themselves, write the
/// fixtures, then call this.
fn seed_in(cx: &TestAppContext) {
    cx.update(|app| gpui_component::init(app));
    // Issue #156: mirror main.rs — register the bundled OFL font
    // families so preset typography resolves in headless tests too.
    // The test platform's text system is a noop, so this only proves
    // the call path succeeds; the font binaries themselves are
    // verified by the fontdb tests in `src/bundled_fonts.rs`.
    cx.update(|app| {
        let _ = bundled_fonts::register_bundled_fonts(app);
    });
    let restored = recent::config_dir().and_then(|dir| ThemeState::load(&dir));
    let mode = match restored.as_ref().map(|state| state.variant) {
        Some(VariantKind::Dark) => ThemeMode::Dark,
        _ => ThemeMode::Light,
    };
    cx.update(|app| Theme::change(mode, None, app));
    // Issue #91: mirror main.rs — restore the selected user theme into
    // the slot before the editor-theme overlay, so tests see the same
    // active-theme state a real boot produces.
    if let Some(user_theme) = restored
        .as_ref()
        .and_then(|state| theme_manage::restore_selected_theme(&state.theme_id))
    {
        theme::set_active_user_theme(Some(user_theme));
    }
    cx.update(|app| editor_theme::apply_active_editor_theme(app));
    cx.update(|app| {
        app.bind_keys([
            KeyBinding::new("ctrl-o", OpenFolder, None),
            KeyBinding::new("cmd-o", OpenFolder, None),
            KeyBinding::new("ctrl-n", NewFile, None),
            KeyBinding::new("cmd-n", NewFile, None),
            KeyBinding::new("ctrl-s", SaveFile, None),
            KeyBinding::new("cmd-s", SaveFile, None),
            KeyBinding::new("cmd-w", CloseFile, None),
            KeyBinding::new("ctrl-w", CloseFile, None),
            KeyBinding::new("ctrl-1", ModeSplit, None),
            KeyBinding::new("cmd-1", ModeSplit, None),
            KeyBinding::new("ctrl-2", ModeRaw, None),
            KeyBinding::new("cmd-2", ModeRaw, None),
            KeyBinding::new("ctrl-3", ModeRendered, None),
            KeyBinding::new("cmd-3", ModeRendered, None),
            KeyBinding::new("cmd-q", QuitApp, None),
            KeyBinding::new("ctrl-q", QuitApp, None),
            // Issue #134: mirror main.rs — ⇧⌘E / Ctrl+Shift+E toggles
            // the PDF export popover.
            KeyBinding::new("shift-cmd-e", ExportPdf, None),
            KeyBinding::new("shift-ctrl-e", ExportPdf, None),
            KeyBinding::new("escape", CancelMenu, None),
        ]);
    });
    // Issue #192: mirror main.rs — snapshot the keymap and layer the
    // resolved `keybindings.toml` state on top (first run: no file, so
    // the silent Default preset registers nothing — F6).
    cx.update(|app| crate::keymap_layer::init(app));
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
// ── Issue #91: theme picker fixtures and helpers ─────────────────────

/// The themes subdir of the test config dir (created on demand).
fn themes_dir() -> PathBuf {
    recent::config_dir()
        .expect("config dir under test override")
        .join("themes")
}

/// The TOML fixture text of a minimal valid user theme: one `[light]`
/// chrome accent override (issue #91 validation needs at least one of
/// `[light]`/`[dark]` and `#rrggbb` colors).
fn theme_fixture(id: &str, name: &str, accent: &str) -> String {
    format!(
        "schema = 1\nid = \"{id}\"\nname = \"{name}\"\n\n[light]\n\n[light.chrome]\naccent = \"{accent}\"\n"
    )
}

/// Writes a user theme fixture into the test config dir's `themes`
/// subdir (creating it) and returns its path.
fn write_user_theme(id: &str, name: &str, accent: &str) -> PathBuf {
    let dir = themes_dir();
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{id}{}", theme_manage::THEME_FILE_SUFFIX));
    fs::write(&path, theme_fixture(id, name, accent)).unwrap();
    path
}

/// Writes a theme fixture *outside* the config dir — an import source;
/// [`cleanup_temp_md`] removes it with its directory.
fn write_theme_source(id: &str, name: &str, accent: &str) -> PathBuf {
    let dir = unique_temp_dir("slate-md-headless-theme-src");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{id}{}", theme_manage::THEME_FILE_SUFFIX));
    fs::write(&path, theme_fixture(id, name, accent)).unwrap();
    path
}

/// Writes an unparseable file outside the config dir — the import
/// failure fixture (issue #91 item 9: errors render, nothing changes).
fn write_broken_theme_source() -> PathBuf {
    let dir = unique_temp_dir("slate-md-headless-theme-bad");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("broken{}", theme_manage::THEME_FILE_SUFFIX));
    fs::write(&path, "not toml [[[\n").unwrap();
    path
}

/// Opens the picker overlay state (rescans into fresh menu state).
fn open_theme_menu(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|_, app_cx| app.update(app_cx, |shell, shell_cx| shell.open_theme_menu(shell_cx)));
}

/// The scanned user theme ids. Prefers the open picker; otherwise the
/// Settings list (issue #172 moved management feedback into Settings).
fn menu_theme_ids(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        if let Some(menu) = shell.theme_menu.as_ref() {
            menu.themes.iter().map(|theme| theme.id.clone()).collect()
        } else {
            shell
                .settings_themes
                .iter()
                .map(|theme| theme.id.clone())
                .collect()
        }
    })
}

/// The last operation message from the picker or Settings.
fn menu_message(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        shell
            .theme_menu
            .as_ref()
            .and_then(|menu| menu.message.clone())
            .or_else(|| shell.settings_message.clone())
    })
}

/// The invalid-file count from the picker or Settings.
fn menu_invalid_count(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> usize {
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        shell
            .theme_menu
            .as_ref()
            .map(|menu| menu.invalid.len())
            .unwrap_or(shell.settings_invalid.len())
    })
}

/// Opens Settings through the real handler (issue #172).
fn open_settings(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|_, app_cx| app.update(app_cx, |shell, shell_cx| shell.open_settings(shell_cx)));
}

/// Runs the real selection handler (`None` = the built-in).
fn select_theme(app: &Entity<SlateApp>, id: Option<&str>, cx: &mut VisualTestContext) {
    cx.update(|_, app_cx| {
        let id = id.map(str::to_string);
        app.update(app_cx, |shell, shell_cx| shell.select_theme(id, shell_cx))
    });
}

/// Runs the real hover-preview handler (`None` = the built-in row;
/// issue #92 item 2).
fn preview_theme(app: &Entity<SlateApp>, id: Option<&str>, cx: &mut VisualTestContext) {
    cx.update(|_, app_cx| {
        let id = id.map(str::to_string);
        app.update(app_cx, |shell, shell_cx| shell.preview_theme(id, shell_cx))
    });
}

/// Runs the real leave/close restore handler (issue #92 items 3–4).
fn restore_committed_theme(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.restore_committed_theme(shell_cx)
        })
    });
}

/// Runs the real picker-close handler (catcher click / Escape / the
/// "Themes" button).
fn close_theme_menu(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|_, app_cx| app.update(app_cx, |shell, shell_cx| shell.close_theme_menu(shell_cx)));
}

/// Issue #91 test 1: the picker lists the scanned user themes sorted by
/// file name; invalid files land in the error list, not the theme list.
/// No user theme is selected, so the "Built-in" row is the active one
/// (`active_user_theme()` is `None`).
#[gpui::test]
fn theme_picker_lists_user_themes(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#2e3440");
    write_user_theme("zebra", "Zebra", "#111111");
    fs::write(
        themes_dir().join(format!("broken{}", theme_manage::THEME_FILE_SUFFIX)),
        "not toml [[[\n",
    )
    .unwrap();

    open_theme_menu(&app, cx);
    assert_eq!(
        menu_theme_ids(&app, cx),
        vec!["nord".to_string(), "zebra".to_string()]
    );
    assert_eq!(menu_invalid_count(&app, cx), 1);
    cx.update(|_, _| assert!(theme::active_user_theme().is_none()));
}

/// Issue #91 test 2: `select_theme` swaps the active theme — the colors
/// follow the user theme's accent, the active id follows the slot, and
/// `theme-state.toml` records the id + variant.
#[gpui::test]
fn select_theme_updates_colors_id_and_state(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#ff0000");
    let builtin = cx.update(|_, app_cx| ThemeColors::active(app_cx));

    select_theme(&app, Some("nord"), cx);

    cx.update(|_, app_cx| {
        assert_eq!(theme::active_theme_id(VariantKind::Light), "nord");
        let after = ThemeColors::active(app_cx);
        assert_ne!(after, builtin);
        assert_eq!(after.accent, 0xff0000);
    });
    let dir = recent::config_dir().expect("config dir under test override");
    let state = ThemeState::load(&dir).expect("theme-state.toml saved");
    assert_eq!(state.theme_id, "nord");
    assert_eq!(state.variant, VariantKind::Light);
}

/// Issue #91 test 3: a valid import lands in the themes dir and the
/// list; an invalid source shows its errors, writes nothing, and the
/// list stays unchanged (item 9: errors render, nothing changes).
#[gpui::test]
fn import_theme_valid_adds_invalid_errors(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    open_theme_menu(&app, cx);

    let source = write_theme_source("nord", "Nord", "#2e3440");
    cx.update(|_, app_cx| {
        let source = source.clone();
        app.update(app_cx, |shell, shell_cx| {
            shell.import_theme(source, shell_cx)
        })
    });
    assert_eq!(menu_theme_ids(&app, cx), vec!["nord".to_string()]);
    let message = menu_message(&app, cx).unwrap_or_default();
    assert!(message.contains("Imported nord"), "message: {message}");
    assert!(
        themes_dir()
            .join(format!("nord{}", theme_manage::THEME_FILE_SUFFIX))
            .is_file()
    );

    let broken = write_broken_theme_source();
    let before = fs::read_dir(themes_dir()).unwrap().count();
    cx.update(|_, app_cx| {
        let broken = broken.clone();
        app.update(app_cx, |shell, shell_cx| {
            shell.import_theme(broken, shell_cx)
        })
    });
    let message = menu_message(&app, cx).unwrap_or_default();
    assert!(message.contains("invalid theme"), "message: {message}");
    assert_eq!(fs::read_dir(themes_dir()).unwrap().count(), before);
    assert_eq!(menu_theme_ids(&app, cx), vec!["nord".to_string()]);
    cleanup_temp_md(&source);
    cleanup_temp_md(&broken);
}

/// Issue #91 test 4: duplicating a built-in writes the editable user
/// copy (first duplicate keeps the `builtin-light` id) and the list
/// picks it up.
#[gpui::test]
fn duplicate_builtin_adds_user_copy(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    open_theme_menu(&app, cx);

    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.duplicate_builtin_theme(VariantKind::Light, shell_cx)
        })
    });
    assert_eq!(menu_theme_ids(&app, cx), vec!["builtin-light".to_string()]);
    assert!(
        themes_dir()
            .join(format!("builtin-light{}", theme_manage::THEME_FILE_SUFFIX))
            .is_file()
    );
    let message = menu_message(&app, cx).unwrap_or_default();
    assert!(message.contains("Duplicated"), "message: {message}");
}

/// Issue #91 test 5: export copies the theme file verbatim to the
/// destination the save dialog would have produced.
#[gpui::test]
fn export_theme_writes_destination_file(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    open_theme_menu(&app, cx);
    write_user_theme("nord", "Nord", "#2e3440");

    let dest_dir = unique_temp_dir("slate-md-headless-export");
    fs::create_dir_all(&dest_dir).unwrap();
    let dest = dest_dir.join("nord-backup.toml");
    cx.update(|_, app_cx| {
        let dest = dest.clone();
        app.update(app_cx, |shell, shell_cx| {
            shell.export_theme("nord".to_string(), dest, shell_cx)
        })
    });
    assert!(dest.is_file(), "export must write the destination file");
    let source =
        fs::read_to_string(themes_dir().join(format!("nord{}", theme_manage::THEME_FILE_SUFFIX)))
            .unwrap();
    assert_eq!(fs::read_to_string(&dest).unwrap(), source);
    let message = menu_message(&app, cx).unwrap_or_default();
    assert!(message.contains("Exported nord"), "message: {message}");
    cleanup_temp_md(&dest);
}

/// Issue #91 test 6: deleting the active user theme falls back to the
/// built-in through the same steps as selection — slot cleared, colors
/// restored, the list and message updated, and the state file records
/// the built-in id.
#[gpui::test]
fn delete_active_theme_falls_back_to_builtin(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    open_theme_menu(&app, cx);
    write_user_theme("nord", "Nord", "#ff0000");
    let builtin = cx.update(|_, app_cx| ThemeColors::active(app_cx));
    select_theme(&app, Some("nord"), cx);
    cx.update(|_, _| {
        assert_eq!(theme::active_theme_id(VariantKind::Light), "nord");
    });

    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.delete_theme("nord".to_string(), shell_cx)
        })
    });
    cx.update(|_, app_cx| {
        assert!(theme::active_user_theme().is_none());
        assert_eq!(theme::active_theme_id(VariantKind::Light), "builtin-light");
        assert_eq!(ThemeColors::active(app_cx), builtin);
    });
    let dir = recent::config_dir().expect("config dir under test override");
    let state = ThemeState::load(&dir).expect("theme-state.toml saved");
    assert_eq!(state.theme_id, "builtin-light");
    assert!(menu_theme_ids(&app, cx).is_empty());
    let message = menu_message(&app, cx).unwrap_or_default();
    assert!(message.contains("Deleted nord"), "message: {message}");
    assert!(
        !themes_dir()
            .join(format!("nord{}", theme_manage::THEME_FILE_SUFFIX))
            .exists()
    );
}

/// Issue #91 test 7a: startup with a `theme-state.toml` naming a valid
/// user theme applies it — slot, id, and colors follow; startup never
/// rewrites the state file. No window needed: the restore is pre-window
/// setup, exactly as `main.rs` runs it.
#[gpui::test]
fn startup_applies_stored_user_theme(cx: &mut TestAppContext) {
    let isolation = ConfigIsolation::install();
    write_user_theme("nord", "Nord", "#ff0000");
    let dir = recent::config_dir().expect("config dir under test override");
    ThemeState::new("nord".to_string(), VariantKind::Light)
        .save(&dir)
        .unwrap();

    seed_in(cx);

    cx.update(|app_cx| {
        assert_eq!(theme::active_theme_id(VariantKind::Light), "nord");
        assert_eq!(
            theme::active_user_theme().map(|t| t.id).as_deref(),
            Some("nord")
        );
        assert_eq!(ThemeColors::active(app_cx).accent, 0xff0000);
    });
    let state = ThemeState::load(&dir).unwrap();
    assert_eq!(state.theme_id, "nord");
    drop(isolation);
}

/// Issue #91 test 7b: startup with a state file naming a missing user
/// theme applies the built-in and leaves the state file untouched.
#[gpui::test]
fn startup_with_missing_user_theme_applies_builtin(cx: &mut TestAppContext) {
    let isolation = ConfigIsolation::install();
    let dir = recent::config_dir().expect("config dir under test override");
    ThemeState::new("ghost".to_string(), VariantKind::Light)
        .save(&dir)
        .unwrap();

    seed_in(cx);

    cx.update(|app_cx| {
        assert!(theme::active_user_theme().is_none());
        assert_eq!(theme::active_theme_id(VariantKind::Light), "builtin-light");
        assert_eq!(ThemeColors::active(app_cx).accent, 0x2563eb);
    });
    let state = ThemeState::load(&dir).unwrap();
    assert_eq!(state.theme_id, "ghost", "startup must not rewrite state");
    drop(isolation);
}

/// Issue #91 test 8: switching the variant keeps the selected user
/// theme — the slot survives, the new variant's colors resolve from it,
/// and the state file records the new variant with the same id.
#[gpui::test]
fn set_variant_keeps_selected_user_theme(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#ff0000");
    select_theme(&app, Some("nord"), cx);

    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.set_variant(VariantKind::Dark, shell_cx)
        })
    });
    cx.update(|_, _| {
        assert_eq!(
            theme::active_user_theme().map(|t| t.id).as_deref(),
            Some("nord")
        );
        assert_eq!(theme::active_theme_id(VariantKind::Dark), "nord");
    });
    let dir = recent::config_dir().expect("config dir under test override");
    let state = ThemeState::load(&dir).expect("theme-state.toml saved");
    assert_eq!(state.theme_id, "nord");
    assert_eq!(state.variant, VariantKind::Dark);
}

// ── Issue #146: theme typography wiring ──────────────────────────────

/// Issue #146: a `schema = 2` theme's `[typography]` rescales the
/// rendered column immediately. `NoopTextSystem` lays text out at a
/// size-proportional advance, so the column height tracks the body
/// size × line height on every platform while the font families (all
/// reported missing under the noop text system) cannot interfere.
/// Switching back to the built-in — and to a `schema = 2` theme
/// without `[typography]` — restores the identical built-in layout,
/// the omission-identity criterion.
#[gpui::test]
fn typography_theme_rescales_the_preview_column(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md(
        "typography.md",
        "# Title\n\nFirst paragraph of body text.\n\nSecond paragraph.\n",
    );
    open_file(&app, cx, &file);
    draw_frame(&app, cx);
    let base = f32::from(
        cx.debug_bounds("md-column")
            .expect("column probed")
            .size
            .height,
    );
    assert!(base > 0.0, "the built-in column must have height: {base}");

    // The production apply contract (repaint_theme): slot swap,
    // `Theme::change` refresh, editor overlay, notify.
    let apply = |app: &Entity<SlateApp>, cx: &mut VisualTestContext, theme| {
        cx.update(|_, app_cx| {
            theme::set_active_user_theme(theme);
            Theme::change(ThemeMode::Light, None, app_cx);
            editor_theme::apply_active_editor_theme(app_cx);
            app.update(app_cx, |shell, shell_cx| {
                shell.preview_view.update(shell_cx, |_, cx| cx.notify());
                shell_cx.notify();
            });
        });
    };

    let big = theme::Theme::from_toml(
        "schema = 2\nid = \"big\"\nname = \"Big\"\n[typography]\nbody_size_px = 24.0\nline_height = 2.0\n[light]\n",
    )
    .expect("valid schema-2 theme");
    apply(&app, cx, Some(big));
    draw_frame(&app, cx);
    let scaled = f32::from(
        cx.debug_bounds("md-column")
            .expect("column probed")
            .size
            .height,
    );
    assert!(
        scaled > base * 1.2,
        "the column must grow with body_size_px/line_height: {base} -> {scaled}"
    );

    // Back to the built-in: the identical built-in layout.
    apply(&app, cx, None);
    draw_frame(&app, cx);
    let restored = f32::from(
        cx.debug_bounds("md-column")
            .expect("column probed")
            .size
            .height,
    );
    assert!(
        (restored - base).abs() < 0.5,
        "omitting [typography] must restore the built-in layout: {base} -> {restored}"
    );

    // A schema-2 theme without `[typography]` renders identically too.
    let plain = theme::Theme::from_toml("schema = 2\nid = \"plain\"\nname = \"Plain\"\n[light]\n")
        .expect("valid schema-2 theme");
    apply(&app, cx, Some(plain));
    draw_frame(&app, cx);
    let plain_height = f32::from(
        cx.debug_bounds("md-column")
            .expect("column probed")
            .size
            .height,
    );
    assert!(
        (plain_height - base).abs() < 0.5,
        "a theme without [typography] must render the built-in layout: {base} -> {plain_height}"
    );
    cleanup_temp_md(&file);
}

/// Issue #146: the editor's mono size follows an explicit
/// `body_size_px` through `apply_active_editor_theme` (the editor
/// renders the global theme's mono per frame), and an omitted size —
/// or an omitted `[typography]` — restores the gpui-component default,
/// so a theme without typography edits exactly as before. The family
/// probe keeps the component default when the theme's `mono_font` is
/// not installed (under `NoopTextSystem` no family ever is).
#[gpui::test]
fn editor_theme_reflects_the_typography_size(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (_app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));

    let baseline = cx.update(|_, app_cx| {
        let theme = Theme::global(app_cx);
        (theme.mono_font_size, theme.mono_font_family.to_string())
    });

    let apply = |cx: &mut VisualTestContext, theme| {
        cx.update(|_, app_cx| {
            theme::set_active_user_theme(theme);
            Theme::change(ThemeMode::Light, None, app_cx);
            editor_theme::apply_active_editor_theme(app_cx);
        });
    };

    let sized = theme::Theme::from_toml(
        "schema = 2\nid = \"sized\"\nname = \"Sized\"\n[typography]\nbody_size_px = 22.0\nmono_font = \"ZzMono-Zz\"\n[light]\n",
    )
    .expect("valid schema-2 theme");
    apply(cx, Some(sized));
    let (scaled_size, scaled_family) = cx.update(|_, app_cx| {
        let theme = Theme::global(app_cx);
        (theme.mono_font_size, theme.mono_font_family.to_string())
    });
    assert_eq!(
        scaled_size,
        px(22.0),
        "an explicit body_size_px must scale the editor mono"
    );
    // The noop text system reports every family missing, so the probe
    // keeps the component default (resolved, never the missing name).
    assert_eq!(scaled_family, baseline.1);

    // An omitted `[typography]` restores the component default.
    let plain = theme::Theme::from_toml("schema = 2\nid = \"plain2\"\nname = \"Plain\"\n[light]\n")
        .expect("valid schema-2 theme");
    apply(cx, Some(plain));
    let restored = cx.update(|_, app_cx| {
        let theme = Theme::global(app_cx);
        (theme.mono_font_size, theme.mono_font_family.to_string())
    });
    assert_eq!(
        restored.0, baseline.0,
        "an omitted size must restore the default"
    );
    assert_eq!(restored.1, baseline.1);
}

/// Issue #146: a theme naming families the machine lacks degrades
/// cleanly — the built-in defaults serve (no panic, the column still
/// renders) and the shared bottom-right toast names the font that fell
/// back, once per theme change.
#[gpui::test]
fn missing_theme_font_surfaces_a_fallback_notice(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md("fonts.md", "# Title\n\nBody text.\n");
    open_file(&app, cx, &file);

    let themed = theme::Theme::from_toml(
        "schema = 2\nid = \"themed\"\nname = \"Themed\"\n[typography]\nbody_font = \"ZzNoSuch-Zz\"\nheading_font = \"ZzNope-Zz\"\nmono_font = \"ZzMono-Zz\"\n[light]\n",
    )
    .expect("valid schema-2 theme");
    cx.update(|_, app_cx| {
        theme::set_active_user_theme(Some(themed));
        Theme::change(ThemeMode::Light, None, app_cx);
        editor_theme::apply_active_editor_theme(app_cx);
        app.update(app_cx, |shell, shell_cx| {
            shell.preview_view.update(shell_cx, |_, cx| cx.notify());
            shell_cx.notify();
        });
    });
    draw_frame(&app, cx);

    // No panic, and the column still renders on the fallback fonts...
    assert!(
        cx.debug_bounds("md-column").is_some(),
        "the preview must still render with the fallback fonts"
    );
    // ...and the notice names the first missing font.
    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    let message = toast.as_deref().unwrap_or_default().to_string();
    assert!(
        message.contains("ZzNoSuch-Zz"),
        "the toast must name the missing font, got: {message:?}"
    );
    assert!(
        message.contains("not installed"),
        "the toast must explain the fallback, got: {message:?}"
    );
    cleanup_temp_md(&file);
}

/// Issue #92 item 2 (test 1): hovering a row previews the theme at
/// once — the slot and the resolved colors follow the hovered theme —
/// while `theme-state.toml` keeps the committed id (no write) and the
/// menu's committed id stays put.
#[gpui::test]
fn hover_preview_shows_theme_without_writing_state(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#ff0000");
    write_user_theme("zebra", "Zebra", "#00ff00");
    open_theme_menu(&app, cx);
    select_theme(&app, Some("nord"), cx);

    preview_theme(&app, Some("zebra"), cx);

    cx.update(|_, app_cx| {
        assert_eq!(theme::active_theme_id(VariantKind::Light), "zebra");
        assert_eq!(ThemeColors::active(app_cx).accent, 0x00ff00);
        let menu = app.read(app_cx).theme_menu.as_ref().expect("menu open");
        assert_eq!(menu.committed_id, "nord");
        assert!(menu.previewing);
        assert_eq!(menu.preview_id.as_deref(), Some("zebra"));
    });
    let dir = recent::config_dir().expect("config dir under test override");
    let state = ThemeState::load(&dir).expect("theme-state.toml saved");
    assert_eq!(state.theme_id, "nord", "preview must not write state");
}

/// Issue #92 items 2–3 (test 2): previewing the built-in row and then
/// leaving the list restores the committed user theme — colors and id
/// follow, still with no state write.
#[gpui::test]
fn leave_list_restores_committed_theme(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#ff0000");
    open_theme_menu(&app, cx);
    select_theme(&app, Some("nord"), cx);
    let committed = cx.update(|_, app_cx| ThemeColors::active(app_cx));

    preview_theme(&app, None, cx);
    cx.update(|_, app_cx| {
        assert!(theme::active_user_theme().is_none());
        assert_eq!(ThemeColors::active(app_cx).accent, 0x2563eb);
    });

    restore_committed_theme(&app, cx);

    cx.update(|_, app_cx| {
        assert_eq!(theme::active_theme_id(VariantKind::Light), "nord");
        assert_eq!(ThemeColors::active(app_cx), committed);
        let menu = app.read(app_cx).theme_menu.as_ref().expect("menu open");
        assert!(!menu.previewing);
    });
    let dir = recent::config_dir().expect("config dir under test override");
    let state = ThemeState::load(&dir).expect("theme-state.toml saved");
    assert_eq!(state.theme_id, "nord", "restore must not write state");
}

/// Issue #92 item 4 (test 3): closing the picker mid-preview shows the
/// committed theme again and clears the menu — the catcher, Escape,
/// and the "Themes" button all route through this handler.
#[gpui::test]
fn close_menu_restores_committed_theme(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#ff0000");
    write_user_theme("zebra", "Zebra", "#00ff00");
    open_theme_menu(&app, cx);
    select_theme(&app, Some("nord"), cx);

    preview_theme(&app, Some("zebra"), cx);
    close_theme_menu(&app, cx);

    cx.update(|_, app_cx| {
        assert!(app.read(app_cx).theme_menu.is_none());
        assert_eq!(theme::active_theme_id(VariantKind::Light), "nord");
        assert_eq!(ThemeColors::active(app_cx).accent, 0xff0000);
    });
    let dir = recent::config_dir().expect("config dir under test override");
    let state = ThemeState::load(&dir).expect("theme-state.toml saved");
    assert_eq!(state.theme_id, "nord", "close must not write state");
}

/// Issue #92 item 5 (test 4): a selection click commits — the state
/// file records the clicked theme and the menu's committed id follows;
/// a later hover preview restores to that new committed theme on close.
#[gpui::test]
fn click_commit_writes_state_and_committed_follows(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#ff0000");
    write_user_theme("zebra", "Zebra", "#00ff00");
    open_theme_menu(&app, cx);

    preview_theme(&app, Some("zebra"), cx);
    select_theme(&app, Some("zebra"), cx);

    cx.update(|_, app_cx| {
        let menu = app.read(app_cx).theme_menu.as_ref().expect("menu open");
        assert_eq!(menu.committed_id, "zebra");
        assert!(!menu.previewing, "a commit ends the preview");
    });
    let dir = recent::config_dir().expect("config dir under test override");
    assert_eq!(ThemeState::load(&dir).expect("saved").theme_id, "zebra");

    // A later hover previews nord; closing restores the new commit.
    preview_theme(&app, Some("nord"), cx);
    cx.update(|_, app_cx| {
        assert_eq!(ThemeColors::active(app_cx).accent, 0xff0000);
    });
    close_theme_menu(&app, cx);
    cx.update(|_, app_cx| {
        assert_eq!(theme::active_theme_id(VariantKind::Light), "zebra");
        assert_eq!(ThemeColors::active(app_cx).accent, 0x00ff00);
    });
    let state = ThemeState::load(&dir).expect("saved");
    assert_eq!(state.theme_id, "zebra", "close must not rewrite state");
}

/// Review (G2) regression: deleting a theme that was only hover-previewed
/// (never committed) keeps the committed theme — the slot, id, and colors
/// stay on the commit, `theme-state.toml` is untouched, and the picker's
/// committed id does not move.
#[gpui::test]
fn delete_previewed_theme_keeps_committed(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#ff0000");
    write_user_theme("zebra", "Zebra", "#00ff00");
    open_theme_menu(&app, cx);
    select_theme(&app, Some("nord"), cx);

    // Hover zebra (preview only), then delete it from its row.
    preview_theme(&app, Some("zebra"), cx);
    cx.update(|_, app_cx| {
        let id = "zebra".to_string();
        app.update(app_cx, |shell, shell_cx| shell.delete_theme(id, shell_cx))
    });

    cx.update(|_, app_cx| {
        // The committed theme survives: slot, id, and colors unchanged.
        assert_eq!(theme::active_theme_id(VariantKind::Light), "nord");
        assert_eq!(ThemeColors::active(app_cx).accent, 0xff0000);
        let menu = app.read(app_cx).theme_menu.as_ref().expect("menu open");
        assert_eq!(menu.committed_id, "nord");
        assert!(!menu.previewing);
        let ids: Vec<String> = menu.themes.iter().map(|t| t.id.clone()).collect();
        assert_eq!(ids, vec!["nord".to_string()]);
    });
    let dir = recent::config_dir().expect("config dir under test override");
    let state = ThemeState::load(&dir).expect("theme-state.toml saved");
    assert_eq!(
        state.theme_id, "nord",
        "deleting a previewed theme must not write state"
    );
    let message = menu_message(&app, cx).unwrap_or_default();
    assert!(message.contains("Deleted zebra"), "message: {message}");
}

// ── Issue #158: presets in the Themes picker and the Settings panel ──
//
// REQ-008/REQ-009: the picker organizes its rows into `Built-in` /
// `Presets` / `User Themes` sections; the four compiled-in presets
// (Nord, Catppuccin, Gruvbox, Solarized) select, hover-preview,
// duplicate, and export like any theme; the `⚙ Settings` panel lists
// them beside the built-in and user themes; startup restores a
// persisted `preset-*` id; and a fresh install stays on Built-in
// Light. The structural assertions use the `debug_selector` probes
// (the issue #95/#100 pattern) and the handler seams the #91/#92
// tests established.

/// Issue #158 test 1 / issue #172 REQ-001: the picker renders the three
/// section headers in order, the built-in row, every preset row, and
/// the user theme rows. Management actions are gone; the footer is
/// `Manage & Customize Themes…`.
#[gpui::test]
fn theme_picker_renders_sections_and_preset_rows(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("zebra", "Zebra", "#111111");

    click_probe(cx, "theme-button");
    cx.run_until_parked();
    draw_frame(&app, cx);

    // The section headers and the rows under them exist, and the
    // sections render top-down in the documented order.
    for selector in [
        "theme-menu-section-builtin",
        "theme-menu-section-presets",
        "theme-menu-section-user",
        "theme-menu-builtin",
        "theme-row-preset-nord",
        "theme-row-preset-catppuccin",
        "theme-row-preset-gruvbox",
        "theme-row-preset-solarized",
        "theme-row-zebra",
        "theme-menu-manage",
    ] {
        assert!(
            cx.debug_bounds(selector).is_some(),
            "missing picker probe {selector:?}"
        );
    }
    let mut section_y =
        |selector: &'static str| px_f32(cx.debug_bounds(selector).expect("section probe").origin.y);
    let builtin_y = section_y("theme-menu-section-builtin");
    let presets_y = section_y("theme-menu-section-presets");
    let user_y = section_y("theme-menu-section-user");
    assert!(
        builtin_y < presets_y && presets_y < user_y,
        "sections render Built-in → Presets → User Themes, got y {builtin_y}/{presets_y}/{user_y}"
    );

    // Issue #172: row-level and bottom management actions left the picker.
    for selector in [
        "theme-duplicate-preset-nord",
        "theme-export-preset-nord",
        "theme-menu-builtin-duplicate-edit",
        "theme-edit-zebra",
        "theme-export-zebra",
        "theme-delete-zebra",
        "theme-menu-import",
        "theme-menu-github-install",
        "theme-menu-dup-light",
        "theme-menu-open-folder",
        "theme-menu-rescan",
    ] {
        assert!(
            cx.debug_bounds(selector).is_none(),
            "picker must not offer {selector:?}"
        );
    }
}

/// Issue #158 test 2: clicking a preset row in the picker commits it —
/// the slot, the active id, the resolved colors, and the resolved
/// typography follow the registry preset, and `theme-state.toml`
/// records the `preset-*` id (design §5's selection contract).
#[gpui::test]
fn click_preset_row_commits_and_persists(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));

    click_probe(cx, "theme-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    click_probe(cx, "theme-name-preset-nord");
    cx.run_until_parked();
    draw_frame(&app, cx);

    cx.update(|_, app_cx| {
        assert_eq!(theme::active_theme_id(VariantKind::Light), "preset-nord");
        let slot = theme::active_user_theme().expect("the slot holds the preset");
        assert_eq!(slot.id, "preset-nord");
        assert_eq!(slot.name, "Nord");
        // The colors follow the preset (its light accent is not the
        // built-in blue).
        let after = ThemeColors::active(app_cx);
        assert_ne!(after.accent, 0x2563eb, "the preset's accent applies");
        // The typography commits too (REQ-008: colors + typography
        // switch together) — compared against the registry's own
        // resolved table, so the assertion tracks the asset.
        let preset = theme_presets::builtin_preset_by_id("preset-nord").unwrap();
        let expected = preset.resolve_typography();
        assert!(!expected.body_font.is_empty());
        let typo = theme::active_typography(VariantKind::Light);
        assert_eq!(typo.body_font, expected.body_font);
        assert_eq!(typo.mono_font, expected.mono_font);
        assert_eq!(typo.body_size_px, expected.body_size_px);
        assert_eq!(typo.line_height, expected.line_height);
    });
    let dir = recent::config_dir().expect("config dir under test override");
    let state = ThemeState::load(&dir).expect("theme-state.toml saved");
    assert_eq!(state.theme_id, "preset-nord");
    assert_eq!(state.variant, VariantKind::Light);
}

/// Issue #158 test 3 (REQ-008): the `⚙ Settings` panel lists the
/// built-in, the four presets, and user themes; clicking a preset row
/// applies it at once and persists the `preset-*` id.
#[gpui::test]
fn settings_panel_preset_rows_apply_and_persist(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("zebra", "Zebra", "#00ff00");
    draw_frame(&app, cx);

    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);

    // Issue #199: the theme rows live in the Appearance tab.
    select_settings_tab(&app, cx, "settings-tab-appearance");
    for selector in [
        "settings-theme-builtin",
        "settings-theme-preset-nord",
        "settings-theme-preset-catppuccin",
        "settings-theme-preset-gruvbox",
        "settings-theme-preset-solarized",
        "settings-theme-zebra",
    ] {
        assert!(
            cx.debug_bounds(selector).is_some(),
            "missing settings row {selector:?}"
        );
    }

    click_probe(cx, "settings-theme-preset-gruvbox-name");
    cx.run_until_parked();
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        assert_eq!(theme::active_theme_id(VariantKind::Light), "preset-gruvbox");
        assert_eq!(
            theme::active_user_theme().map(|t| t.id).as_deref(),
            Some("preset-gruvbox")
        );
        let after = ThemeColors::active(app_cx);
        assert_ne!(after.accent, 0x2563eb, "the preset's accent applies");
    });
    let dir = recent::config_dir().expect("config dir under test override");
    let state = ThemeState::load(&dir).expect("theme-state.toml saved");
    assert_eq!(state.theme_id, "preset-gruvbox");
    assert_eq!(state.variant, VariantKind::Light);
}

/// Issue #158 test 4: hovering a preset previews its colors and
/// typography with no `theme-state.toml` write; leaving the list and
/// closing the picker both restore the committed theme (design §5's
/// preview contract, extended to presets).
#[gpui::test]
fn hover_preview_preset_writes_no_state_and_restores(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("zebra", "Zebra", "#00ff00");
    open_theme_menu(&app, cx);
    select_theme(&app, Some("zebra"), cx);
    let committed = cx.update(|_, app_cx| ThemeColors::active(app_cx));

    // Hover the Nord preset: colors + typography follow, no write.
    preview_theme(&app, Some("preset-nord"), cx);
    cx.update(|_, app_cx| {
        assert_eq!(theme::active_theme_id(VariantKind::Light), "preset-nord");
        assert_ne!(ThemeColors::active(app_cx), committed);
        let preset = theme_presets::builtin_preset_by_id("preset-nord").unwrap();
        let expected = preset.resolve_typography();
        let typo = theme::active_typography(VariantKind::Light);
        assert_eq!(typo.body_font, expected.body_font);
        let menu = app.read(app_cx).theme_menu.as_ref().expect("menu open");
        assert!(menu.previewing);
        assert_eq!(menu.preview_id.as_deref(), Some("preset-nord"));
        assert_eq!(menu.committed_id, "zebra");
    });
    let dir = recent::config_dir().expect("config dir under test override");
    assert_eq!(
        ThemeState::load(&dir).expect("saved").theme_id,
        "zebra",
        "preview must not write state"
    );

    // Leaving the list restores the committed theme — no write.
    restore_committed_theme(&app, cx);
    cx.update(|_, app_cx| {
        assert_eq!(theme::active_theme_id(VariantKind::Light), "zebra");
        assert_eq!(ThemeColors::active(app_cx), committed);
        let menu = app.read(app_cx).theme_menu.as_ref().expect("menu open");
        assert!(!menu.previewing);
    });
    let state = ThemeState::load(&dir).expect("saved");
    assert_eq!(state.theme_id, "zebra", "restore must not write state");

    // Closing the picker mid-preview restores the same way.
    preview_theme(&app, Some("preset-solarized"), cx);
    close_theme_menu(&app, cx);
    cx.update(|_, app_cx| {
        assert!(app.read(app_cx).theme_menu.is_none());
        assert_eq!(theme::active_theme_id(VariantKind::Light), "zebra");
        assert_eq!(ThemeColors::active(app_cx), committed);
    });
    let state = ThemeState::load(&dir).expect("saved");
    assert_eq!(state.theme_id, "zebra", "close must not write state");
}

/// Issue #158 test 5: startup restores a persisted `preset-*` id —
/// the light variant — through the same pre-window restore step
/// `main.rs` runs (design §3's restore order), and never rewrites the
/// state file.
#[gpui::test]
fn startup_restores_persisted_preset_light(cx: &mut TestAppContext) {
    let isolation = ConfigIsolation::install();
    let dir = recent::config_dir().expect("config dir under test override");
    ThemeState::new("preset-solarized".to_string(), VariantKind::Light)
        .save(&dir)
        .unwrap();

    seed_in(cx);

    cx.update(|app_cx| {
        assert_eq!(editor_theme::active_variant(app_cx), VariantKind::Light);
        assert_eq!(
            theme::active_theme_id(VariantKind::Light),
            "preset-solarized"
        );
        assert_eq!(
            theme::active_user_theme().map(|t| t.id).as_deref(),
            Some("preset-solarized")
        );
        // The preset's typography is live at startup too.
        let preset = theme_presets::builtin_preset_by_id("preset-solarized").unwrap();
        let expected = preset.resolve_typography();
        let typo = theme::active_typography(VariantKind::Light);
        assert_eq!(typo.body_font, expected.body_font);
        assert_eq!(typo.mono_font, expected.mono_font);
    });
    let state = ThemeState::load(&dir).unwrap();
    assert_eq!(
        state.theme_id, "preset-solarized",
        "startup must not rewrite state"
    );
    drop(isolation);
}

/// Issue #158 test 6: the dark variant restores the same way — the
/// persisted variant applies and the `preset-*` id lands in the slot.
#[gpui::test]
fn startup_restores_persisted_preset_dark(cx: &mut TestAppContext) {
    let isolation = ConfigIsolation::install();
    let dir = recent::config_dir().expect("config dir under test override");
    ThemeState::new("preset-catppuccin".to_string(), VariantKind::Dark)
        .save(&dir)
        .unwrap();

    seed_in(cx);

    cx.update(|app_cx| {
        assert_eq!(editor_theme::active_variant(app_cx), VariantKind::Dark);
        assert_eq!(
            theme::active_theme_id(VariantKind::Dark),
            "preset-catppuccin"
        );
        assert_eq!(
            theme::active_user_theme().map(|t| t.id).as_deref(),
            Some("preset-catppuccin")
        );
    });
    let state = ThemeState::load(&dir).unwrap();
    assert_eq!(state.theme_id, "preset-catppuccin");
    assert_eq!(state.variant, VariantKind::Dark);
    drop(isolation);
}

/// Issue #158 test 7: a fresh install (no `theme-state.toml`, no
/// themes dir) starts on the built-in Light and persists nothing —
/// the presets change no default (SPEC non-goal: fresh installs
/// remain on `Built-in` (Light)).
#[gpui::test]
fn fresh_install_starts_on_builtin_light(cx: &mut TestAppContext) {
    let isolation = ConfigIsolation::install();

    seed_in(cx);

    cx.update(|app_cx| {
        assert!(theme::active_user_theme().is_none());
        assert_eq!(theme::active_theme_id(VariantKind::Light), "builtin-light");
        assert_eq!(editor_theme::active_variant(app_cx), VariantKind::Light);
        assert_eq!(ThemeColors::active(app_cx).accent, 0x2563eb);
    });
    let dir = recent::config_dir().expect("config dir under test override");
    assert!(
        !dir.join(THEME_STATE_FILE).exists(),
        "a fresh install persists no theme state until the user switches"
    );
    drop(isolation);
}

/// Issue #158 test 8 (REQ-007/REQ-008): the preset `Duplicate` and
/// `Export` handlers work end-to-end — duplicate strips the
/// `preset-` prefix into a user file that the rescan lists (and a
/// second duplicate collision-suffixes `nord-2`), export copies the
/// registry manifest verbatim, and both surface their message.
#[gpui::test]
fn duplicate_and_export_preset_handlers(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    open_theme_menu(&app, cx);

    // Duplicate: `preset-nord` → user file `nord`, listed after rescan.
    cx.update(|_, app_cx| {
        let id = "preset-nord".to_string();
        app.update(app_cx, |shell, shell_cx| {
            shell.duplicate_preset_theme(id, shell_cx)
        })
    });
    assert_eq!(menu_theme_ids(&app, cx), vec!["nord".to_string()]);
    let dup_path = themes_dir().join(format!("nord{}", theme_manage::THEME_FILE_SUFFIX));
    assert!(dup_path.is_file(), "the duplicate lands in the themes dir");
    let dup =
        theme::Theme::from_toml(&fs::read_to_string(&dup_path).unwrap()).expect("valid theme");
    assert_eq!(dup.id, "nord");
    assert_eq!(dup.name, "Nord");
    let message = menu_message(&app, cx).unwrap_or_default();
    assert!(message.contains("Duplicated"), "message: {message}");

    // A second duplicate collision-suffixes the copy. (The rescan
    // sorts by file name, and `nord-2.slate-theme.toml` sorts before
    // `nord.slate-theme.toml` — `-` precedes `.`.)
    cx.update(|_, app_cx| {
        let id = "preset-nord".to_string();
        app.update(app_cx, |shell, shell_cx| {
            shell.duplicate_preset_theme(id, shell_cx)
        })
    });
    assert_eq!(
        menu_theme_ids(&app, cx),
        vec!["nord-2".to_string(), "nord".to_string()]
    );

    // Export: the registry manifest lands verbatim at `dest`.
    let dest_root = unique_temp_dir("slate-md-headless-preset-export");
    fs::create_dir_all(&dest_root).unwrap();
    let dest = dest_root.join("out.slate-theme.toml");
    cx.update(|_, app_cx| {
        let id = "preset-solarized".to_string();
        app.update(app_cx, |shell, shell_cx| {
            shell.export_preset_theme(id, dest.clone(), shell_cx)
        })
    });
    let exported = fs::read_to_string(&dest).unwrap();
    let manifest = theme_presets::builtin_preset_toml("preset-solarized").unwrap();
    assert_eq!(exported, manifest, "export copies the manifest verbatim");
    let message = menu_message(&app, cx).unwrap_or_default();
    assert!(message.contains("Exported"), "message: {message}");
    let _ = fs::remove_dir_all(&dest_root);
}
// ----- issue #95: Full Rendered wrapping + figure-card fitting -------
//
// Probe mechanics: the render layer tags three elements with
// `.debug_selector(...)` (a no-op outside test builds): the measure
// column (`md-column`), each Full Rendered block content cell
// (`rendered-cell-{i}`), and the figure card (`figure-card`).
// `Window::draw` paints the shell's root view and promotes the
// recorded bounds into `rendered_frame`, which
// `VisualTestContext::debug_bounds` reads.

/// The figure card's chrome around the image: the 1px border wrapper
/// (2px total) plus the card's 12px padding (24px total). The probed
/// `figure-card` bounds are the white card itself, so its height is
/// the (possibly scaled) image height + 24.
const CARD_CHROME_PX: f32 = 26.0;
/// Card padding alone — the probed card's height overhead.
const CARD_PADDING_PX: f32 = 24.0;
/// Full Rendered row: the 18px pencil gutter + 4px row gap between
/// the gutter and the block content cell.
const ROW_GUTTER_GAP_PX: f32 = 22.0;

/// Forces one full window frame of the shell's root view. Notifying
/// the shell first guarantees the view tree rebuilds, so a figure
/// whose PNG just settled appears in this frame. The `PreviewView`
/// (Split Edit's pane) is a separate entity with its own cached render
/// output — notify it too, or its frame stays stale at the Pending
/// placeholder.
fn draw_frame(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|window, app_cx| {
        app.update(app_cx, |shell, cx| {
            cx.notify();
            shell.preview_view.update(cx, |_, cx| cx.notify());
        });
        // `clear` drains the element arena after the frame (gpui's own
        // draw sites use the same `draw(cx).clear(cx)` pattern).
        window.draw(app_cx).clear(app_cx);
    });
}

/// Pumps frames until the figure's image is decoded and painted.
/// gpui decodes `img` sources through the image cache on a background
/// task, so the first frames after a settle show a zero-height image
/// and a card that is padding-only. Bounded; the caller's assertions
/// report whatever state the pump ended in.
fn draw_until_figure_painted(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    for _ in 0..200 {
        cx.run_until_parked();
        draw_frame(app, cx);
        if let Some(card) = cx.debug_bounds("figure-card") {
            if f32::from(card.size.height) > CARD_PADDING_PX + 0.5 {
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The settle bound for [`settle_math_png`], mirroring the
/// platform-conditional bound in `surfaces::tests` (PR #75: the first
/// Windows CI run failed three tests at the previous uniform 30 s
/// bound). The bound only caps the wait: tests unblock as soon as the
/// engine settles, so the larger Windows figure costs nothing on fast
/// machines.
#[cfg(windows)]
const SETTLE_LIMIT_ATTEMPTS: u32 = 18_000; // 180 s
#[cfg(not(windows))]
const SETTLE_LIMIT_ATTEMPTS: u32 = 3_000; // 30 s

/// Drives the app's offline math engine until `source` resolves to
/// PNG bytes — the same pump `full_rendered_pane` runs every frame
/// (`ensure_requests` → `poll` → snapshot). The blocks are parsed
/// once (static while the file stays open), so each iteration only
/// pumps the engine instead of cloning the block tree.
fn settle_math_png(app: &Entity<SlateApp>, cx: &mut VisualTestContext, source: &str) -> Arc<[u8]> {
    let blocks = cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell
                .preview_view
                .update(shell_cx, |pv, pv_cx| pv.preview_blocks(pv_cx))
        })
    });
    for attempt in 0..SETTLE_LIMIT_ATTEMPTS {
        let view = cx.update(|_, app_cx| {
            app.update(app_cx, |shell, shell_cx| {
                // Issue #170: the remote-images setting rides the
                // production-mirroring pump (this helper is math-only,
                // so the value never gates a job here — it keeps the
                // pump identical to the frame path).
                let remote_images = shell.remote_images;
                shell.preview_view.update(shell_cx, |pv, pv_cx| {
                    let theme = pv.diagram_theme(pv_cx);
                    let base_dir = pv.document_base_dir(pv_cx);
                    pv.surfaces.ensure_requests(
                        &blocks,
                        &theme,
                        base_dir.as_deref(),
                        remote_images,
                    );
                    pv.surfaces.poll();
                    pv.surfaces
                        .snapshot(&theme, base_dir.as_deref(), remote_images)
                        .view(SurfaceKind::MathDisplay, source)
                })
            })
        });
        match view {
            RenderView::Image(bytes) => return bytes,
            RenderView::Failed(message) => panic!("math engine rejected {source:?}: {message}"),
            RenderView::Pending => {}
        }
        if attempt % 50 == 49 {
            cx.run_until_parked();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!(
        "display math did not settle within {} s",
        SETTLE_LIMIT_ATTEMPTS / 100
    );
}

/// Intrinsic (width, height) from a PNG's IHDR header — the engine's
/// figure size the layout must respect.
fn png_size(bytes: &[u8]) -> (u32, u32) {
    assert!(bytes.len() > 24, "PNG too short");
    assert_eq!(&bytes[1..4], b"PNG", "not a PNG");
    (
        u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]),
        u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]),
    )
}

/// `Pixels` is opaque outside gpui; `f32::from` is its public accessor.
fn px_f32(v: gpui::Pixels) -> f32 {
    f32::from(v)
}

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
fn leak_selector(selector: String) -> &'static str {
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

/// Clicks the centre of whatever `selector` currently probes.
fn click_center(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx.debug_bounds(selector).expect("selector probed");
    let center = Point::new(
        px(px_f32(b.origin.x) + px_f32(b.size.width) / 2.0),
        px(px_f32(b.origin.y) + px_f32(b.size.height) / 2.0),
    );
    cx.simulate_click(center, Modifiers::none());
}

/// A display-math source whose engine PNG is far wider than the 544px
/// measure column: 150 `a_i` terms joined by `+` (thousands of px at
/// the engine's math size), so an unscaled `img` overflows the figure
/// card unless the card caps it (issue #95). A `\sum` would NOT do:
/// display-style limits render above/below the sigma, keeping it
/// compact (the first probe measured 377×71 for four 40-term sums).
fn wide_math_source() -> String {
    (1..=150)
        .map(|i| format!("a_{i}"))
        .collect::<Vec<_>>()
        .join(" + ")
}

/// Issue #95: Full Rendered headings and paragraphs wrap inside the
/// centered column. Before the fix, the block content cell (a `flex_1`
/// flex item without `min_w_0`) grew to the text's max-content width —
/// the issue's probe measured a 2093px cell inside a 544px column —
/// so long lines overflowed instead of wrapping.
#[gpui::test]
fn full_rendered_text_wraps_inside_column(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let heading = "# Heading With Several Long Words That Must Wrap Inside The Centered Column";
    let paragraph = "The quick brown fox jumps over the lazy dog while the preview pane \
                     measures the available width and lays out every block inside the \
                     centered column, so that long documents stay readable without \
                     horizontal scrolling or overflow beyond the measure width; this \
                     paragraph exists to prove that a long line of ordinary prose wraps \
                     onto several lines inside the column instead of stretching the \
                     block content cell to its max-content width and overflowing.";
    let file = write_temp_md("wrap95.md", &format!("{heading}\n\n{paragraph}\n"));

    open_file(&app, cx, &file);
    cx.dispatch_action(ModeRendered);
    cx.run_until_parked();
    draw_frame(&app, cx);

    let column = cx.debug_bounds("md-column").expect("column bounds");
    let heading_cell = cx
        .debug_bounds("rendered-cell-0")
        .expect("heading cell bounds");
    let para_cell = cx
        .debug_bounds("rendered-cell-1")
        .expect("paragraph cell bounds");
    let max_cell = px_f32(column.size.width) - ROW_GUTTER_GAP_PX + 1.0;
    assert!(
        (px_f32(column.size.width) - 960.0).abs() <= 1.0,
        "column should be the 960px default (Wide) column, got {:?}",
        column.size
    );
    assert!(
        px_f32(heading_cell.size.width) <= max_cell,
        "heading cell must stay inside the column beside the gutter, got {:?} (max {max_cell})",
        heading_cell.size
    );
    assert!(
        px_f32(para_cell.size.width) <= max_cell,
        "paragraph cell must stay inside the column beside the gutter, got {:?} (max {max_cell})",
        para_cell.size
    );
    assert!(
        px_f32(para_cell.size.height) > 30.0,
        "paragraph should wrap onto multiple lines, got {:?}",
        para_cell.size
    );
    cleanup_temp_md(&file);
}

/// Issue #95 (Full Rendered): a wide display-math figure is scaled
/// down inside its card — the card height follows the scaled image
/// height (aspect ratio preserved), not the engine's intrinsic height.
/// Fails on the unfixed `img` (no `max_w_full`): the card then keeps
/// the intrinsic image height and the unscaled image overflows it.
#[gpui::test]
fn wide_display_math_fits_figure_card_full_rendered(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let source = wide_math_source();
    let file = write_temp_md("wide95.md", &format!("$${source}$$\n"));

    open_file(&app, cx, &file);
    cx.dispatch_action(ModeRendered);
    cx.run_until_parked();
    let png = settle_math_png(&app, cx, &source);
    let (iw, ih) = png_size(&png);
    assert!(
        iw > 700,
        "test needs a wide engine PNG to overflow the column, got {iw}x{ih}"
    );
    draw_until_figure_painted(&app, cx);

    let column = cx.debug_bounds("md-column").expect("column bounds");
    let card = cx.debug_bounds("figure-card").expect("figure card bounds");
    // The card's content width caps the image; the card height must
    // follow the scaled image (aspect ratio preserved), not the
    // engine's intrinsic height — the `max_w_full` half of the fix.
    let content_w = (px_f32(column.size.width) - ROW_GUTTER_GAP_PX - CARD_CHROME_PX).min(iw as f32);
    let expected_h = content_w * ih as f32 / iw as f32 + CARD_PADDING_PX;
    assert!(
        (px_f32(card.size.height) - expected_h).abs() <= 3.0,
        "card height must follow the scaled image: expected ≈{expected_h:.1}, got {:?}",
        card.size
    );
    assert!(
        px_f32(card.size.height) < ih as f32 + CARD_PADDING_PX - 1.0,
        "a wide figure must be scaled down, got card {:?}",
        card.size
    );
    assert!(
        px_f32(card.size.width) <= 961.0,
        "figure card must stay within the 960px default column, got {:?}",
        card.size
    );
    // The cell fits the column beside the pencil gutter — the `min_w_0`
    // half of the fix.
    let cell = cx
        .debug_bounds("rendered-cell-0")
        .expect("figure cell bounds");
    let max_cell = px_f32(column.size.width) - ROW_GUTTER_GAP_PX + 1.0;
    assert!(
        px_f32(cell.size.width) <= max_cell,
        "figure cell must stay inside the column, got {:?} (max {max_cell})",
        cell.size
    );
    cleanup_temp_md(&file);
}

/// Issue #95 (Split Edit): the same wide figure is scaled inside its
/// card in Split Edit mode, where the card sits directly in the
/// column (no row gutter).
#[gpui::test]
fn wide_display_math_fits_figure_card_split_edit(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let source = wide_math_source();
    let file = write_temp_md("wide95se.md", &format!("$${source}$$\n"));

    open_file(&app, cx, &file);
    cx.run_until_parked();
    let png = settle_math_png(&app, cx, &source);
    let (iw, ih) = png_size(&png);
    assert!(
        iw > 700,
        "test needs a wide engine PNG to overflow the column, got {iw}x{ih}"
    );
    draw_until_figure_painted(&app, cx);

    let column = cx.debug_bounds("md-column").expect("column bounds");
    let card = cx.debug_bounds("figure-card").expect("figure card bounds");
    let content_w = (px_f32(column.size.width) - CARD_CHROME_PX).min(iw as f32);
    let expected_h = content_w * ih as f32 / iw as f32 + CARD_PADDING_PX;
    assert!(
        (px_f32(card.size.height) - expected_h).abs() <= 3.0,
        "card height must follow the scaled image: expected ≈{expected_h:.1}, got {:?}",
        card.size
    );
    assert!(
        px_f32(card.size.height) < ih as f32 + CARD_PADDING_PX - 1.0,
        "a wide figure must be scaled down, got card {:?}",
        card.size
    );
    assert!(
        px_f32(card.size.width) <= px_f32(column.size.width) + 0.5,
        "figure card must stay within the split preview column, got {:?} (column {:?})",
        card.size,
        column.size
    );
    cleanup_temp_md(&file);
}

/// Issue #95 regression guard: a narrow figure keeps its intrinsic
/// size — `max_w_full` caps the width but never scales a small image
/// up (or its card down). Passes before and after the fix by design.
#[gpui::test]
fn narrow_display_math_keeps_intrinsic_size(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let source = "a+b";
    let file = write_temp_md("narrow95.md", &format!("$${source}$$\n"));

    open_file(&app, cx, &file);
    cx.dispatch_action(ModeRendered);
    cx.run_until_parked();
    let png = settle_math_png(&app, cx, source);
    let (iw, ih) = png_size(&png);
    assert!(iw < 400, "test needs a narrow engine PNG, got {iw}x{ih}");
    draw_until_figure_painted(&app, cx);

    let column = cx.debug_bounds("md-column").expect("column bounds");
    let card = cx.debug_bounds("figure-card").expect("figure card bounds");
    let content_w = px_f32(column.size.width) - ROW_GUTTER_GAP_PX - CARD_CHROME_PX;
    assert!(
        content_w > iw as f32,
        "test figure must be narrower than the card content ({content_w} vs {iw})"
    );
    let expected_h = ih as f32 + CARD_PADDING_PX;
    assert!(
        (px_f32(card.size.height) - expected_h).abs() <= 3.0,
        "narrow figure keeps its intrinsic size: expected ≈{expected_h:.1}, got {:?}",
        card.size
    );
    cleanup_temp_md(&file);
}

// ── Issue #97: reading width presets ─────────────────────────────────

/// Issue #97: the default Full Rendered column is the 960px `Wide`
/// preset (no `ui-state.toml`), every preset caps the column at its
/// value, and `Full` removes the cap — the 1920px test window gives
/// the pane a content width well over 960px. The bounds change after
/// a bare setter call (no document edit between frames) also proves
/// the Full Rendered pane redraws at once.
#[gpui::test]
fn reading_width_presets_set_full_rendered_column(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md("width97.md", "# Heading\n\nParagraph text.\n");
    open_file(&app, cx, &file);
    cx.dispatch_action(ModeRendered);
    cx.run_until_parked();

    // No `ui-state.toml` in the isolated config dir → the `Wide` pin.
    assert_eq!(
        cx.update(|_, app_cx| app.read(app_cx).reading_width),
        ReadingWidth::Wide
    );

    for (preset, expected) in [
        (ReadingWidth::Compact, 544.0),
        (ReadingWidth::Comfortable, 760.0),
        (ReadingWidth::Wide, 960.0),
    ] {
        cx.update(|_, app_cx| {
            app.update(app_cx, |shell, shell_cx| {
                shell.set_reading_width(preset, shell_cx)
            })
        });
        cx.run_until_parked();
        draw_frame(&app, cx);
        let column = cx.debug_bounds("md-column").expect("column bounds");
        assert!(
            (px_f32(column.size.width) - expected).abs() <= 1.0,
            "{preset:?} should give the {expected}px column, got {:?}",
            column.size
        );
    }

    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.set_reading_width(ReadingWidth::Full, shell_cx)
        })
    });
    cx.run_until_parked();
    draw_frame(&app, cx);
    let column = cx.debug_bounds("md-column").expect("column bounds");
    assert!(
        px_f32(column.size.width) > 960.0,
        "Full should remove the cap and fill the pane, got {:?}",
        column.size
    );
    cleanup_temp_md(&file);
}

/// Issue #97: the presets apply to the Split Edit column too. The
/// split preview pane is narrower than the Full Rendered pane, so a
/// cap only binds below the pane's content width: `Full` first
/// measures that width `A`, then every preset must give `min(cap, A)`.
/// The bounds change after a bare setter call (no document edit) also
/// proves the *cached* `PreviewView` rebuilds at once.
#[gpui::test]
fn reading_width_presets_set_split_edit_column(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md("width97se.md", "# Heading\n\nParagraph text.\n");
    open_file(&app, cx, &file);
    cx.run_until_parked();

    // Split Edit is the default mode; `Full` exposes the pane width.
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.set_reading_width(ReadingWidth::Full, shell_cx)
        })
    });
    cx.run_until_parked();
    draw_frame(&app, cx);
    let column = cx.debug_bounds("md-column").expect("column bounds");
    let available = px_f32(column.size.width);
    assert!(
        available > 544.0,
        "the test pane must be wider than Compact to test the min(), got {available}"
    );

    for (preset, cap) in [
        (ReadingWidth::Compact, 544.0f32),
        (ReadingWidth::Comfortable, 760.0f32),
        (ReadingWidth::Wide, 960.0f32),
    ] {
        cx.update(|_, app_cx| {
            app.update(app_cx, |shell, shell_cx| {
                shell.set_reading_width(preset, shell_cx)
            })
        });
        cx.run_until_parked();
        draw_frame(&app, cx);
        let column = cx.debug_bounds("md-column").expect("column bounds");
        let expected: f32 = cap.min(available);
        assert!(
            (px_f32(column.size.width) - expected).abs() <= 1.5,
            "{preset:?} should give the {expected}px column in Split Edit, got {:?}",
            column.size
        );
    }
    cleanup_temp_md(&file);
}

/// Issue #97: the figure card's cap follows the preset — under
/// `Wide` the card stops at the 960px column (clearly wider than the
/// old 544px cap), under `Full` the cap comes off and the card grows
/// to the pane-filling column. The image stays inside the card at its
/// aspect ratio throughout (the issue #95 mechanics).
#[gpui::test]
fn figure_card_follows_reading_width(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let source = wide_math_source();
    let file = write_temp_md("figure97.md", &format!("$${source}$$\n"));
    open_file(&app, cx, &file);
    cx.dispatch_action(ModeRendered);
    cx.run_until_parked();
    let png = settle_math_png(&app, cx, &source);
    let (iw, _) = png_size(&png);
    assert!(
        iw > 1000,
        "test needs a wide engine PNG to reach the cap, got {iw}"
    );
    draw_until_figure_painted(&app, cx);

    // `Wide` (the default): the card follows the 960px column — the
    // block row leaves the pencil gutter, so the card sits a little
    // under the column but far above the old 544px cap.
    let column = cx.debug_bounds("md-column").expect("column bounds");
    let card = cx.debug_bounds("figure-card").expect("figure card bounds");
    assert!(
        (px_f32(column.size.width) - 960.0).abs() <= 1.0,
        "Wide column should be the 960px default, got {:?}",
        column.size
    );
    assert!(
        px_f32(card.size.width) <= 961.0,
        "Wide card must stop at the 960px column, got {:?}",
        card.size
    );
    assert!(
        px_f32(card.size.width) > 800.0,
        "Wide card must follow the 960px column, not the old 544px cap, got {:?}",
        card.size
    );

    // `Full`: the cap is gone — the card grows to the pane-filling
    // column, past the old 960px limit. The image is already decoded
    // (same source), so the pump returns at once.
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.set_reading_width(ReadingWidth::Full, shell_cx)
        })
    });
    cx.run_until_parked();
    draw_until_figure_painted(&app, cx);
    let column = cx.debug_bounds("md-column").expect("column bounds");
    let card = cx.debug_bounds("figure-card").expect("figure card bounds");
    assert!(
        px_f32(column.size.width) > 960.0,
        "Full column must fill the pane, got {:?}",
        column.size
    );
    assert!(
        px_f32(card.size.width) > 960.0
            && px_f32(card.size.width) <= px_f32(column.size.width) + 0.5,
        "Full card must grow to the column inside the pane, got {:?} vs column {:?}",
        card.size,
        column.size
    );
    cleanup_temp_md(&file);
}

/// Issue #97: startup restores the persisted reading width from
/// `ui-state.toml` in the (test-override) config dir — the fixture is
/// written before the app is created, exactly like the theme restore
/// (issue #91 test 7a). Startup never rewrites the file.
#[gpui::test]
fn startup_restores_persisted_reading_width(cx: &mut TestAppContext) {
    let isolation = ConfigIsolation::install();
    let dir = recent::config_dir().expect("config dir under test override");
    fs::write(dir.join(UI_STATE_FILE), "reading_width = \"compact\"\n").unwrap();

    seed_in(cx);

    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    assert_eq!(
        cx.update(|_, app_cx| app.read(app_cx).reading_width),
        ReadingWidth::Compact
    );
    assert_eq!(
        UiState::load(&dir).map(|state| state.reading_width),
        Some(ReadingWidth::Compact),
        "startup must not rewrite state"
    );
    drop(isolation);
}

/// Issue #97: an invalid `ui-state.toml` (unknown preset) falls back
/// to the `Wide` default — the `theme-state.toml` best-effort
/// contract. A missing file gives `Wide` too (asserted in
/// `reading_width_presets_set_full_rendered_column`).
#[gpui::test]
fn invalid_ui_state_falls_back_to_wide(cx: &mut TestAppContext) {
    let isolation = ConfigIsolation::install();
    let dir = recent::config_dir().expect("config dir under test override");
    fs::write(dir.join(UI_STATE_FILE), "reading_width = \"ultra\"\n").unwrap();

    seed_in(cx);

    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    assert_eq!(
        cx.update(|_, app_cx| app.read(app_cx).reading_width),
        ReadingWidth::Wide
    );
    drop(isolation);
}

/// Issue #97: the setter persists the preset to `ui-state.toml` in
/// the test-override config dir — never the real user config — and
/// the file round-trips through [`UiState::load`].
#[gpui::test]
fn reading_width_setter_persists_to_temp_config_dir(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = recent::config_dir().expect("config dir under test override");

    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.set_reading_width(ReadingWidth::Comfortable, shell_cx)
        })
    });

    assert!(
        dir.join(UI_STATE_FILE).is_file(),
        "ui-state.toml must land in the temp config dir"
    );
    let state = UiState::load(&dir).expect("loads from temp config dir");
    assert_eq!(state.reading_width, ReadingWidth::Comfortable);
    assert!(dir.starts_with(std::env::temp_dir()));
    assert_eq!(
        dir.file_name().and_then(|name| name.to_str()),
        Some("slate-md")
    );
}

/// Issue #170 (REQ-004 acceptance): the setting starts off
/// (offline-first, ADR-01) and the Settings panel's Remote images
/// rows flip it through the `set_remote_images` contract — the value
/// updates at once and persists to `ui-state.toml` in the
/// test-override config dir (the
/// `reading_width_setter_persists_to_temp_config_dir` pattern).
#[gpui::test]
fn settings_remote_images_toggle_persists(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    assert!(
        !cx.update(|_, app_cx| app.read(app_cx).remote_images),
        "the default must be offline-first"
    );

    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);

    click_probe(cx, "settings-remote-enabled");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(
        cx.update(|_, app_cx| app.read(app_cx).remote_images),
        "the Enabled row must flip the setting"
    );

    let dir = recent::config_dir().expect("config dir under test override");
    let state = UiState::load(&dir).expect("ui-state.toml saved");
    assert!(state.remote_images, "the toggle must persist");

    // The Disabled row flips back — and persists again.
    click_probe(cx, "settings-remote-disabled");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(!cx.update(|_, app_cx| app.read(app_cx).remote_images));
    let state = UiState::load(&dir).expect("ui-state.toml saved");
    assert!(!state.remote_images);
}

/// Issue #170 (REQ-004 acceptance): the setting restores at startup —
/// a persisted `remote_images = true` loads into the shell (the
/// reading-width restore pattern,
/// `startup_restores_persisted_reading_width`). Startup never
/// rewrites the file.
#[gpui::test]
fn startup_restores_persisted_remote_images(cx: &mut TestAppContext) {
    let isolation = ConfigIsolation::install();
    let dir = recent::config_dir().expect("config dir under test override");
    fs::write(
        dir.join(UI_STATE_FILE),
        "reading_width = \"wide\"\nremote_images = true\n",
    )
    .unwrap();

    seed_in(cx);

    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    assert!(
        cx.update(|_, app_cx| app.read(app_cx).remote_images),
        "the persisted value must load into the shell"
    );
    assert_eq!(
        UiState::load(&dir).map(|state| state.remote_images),
        Some(true),
        "startup must not rewrite state"
    );
    drop(isolation);
}
// ----- issue #98: diagram zoom viewer ------------------------------------
//
// Probe mechanics: the overlay tags the modal, the scroll body and the
// diagram image wrapper with `.debug_selector(...)` (and
// `document_column` tags the column itself), so
// `VisualTestContext::debug_bounds` reads their laid-out bounds after
// `draw_frame`. The viewer opens through the real Full Rendered
// row-click path (`on_block_click`) against a native PlantUML sequence
// diagram — plantuml-core renders it without a JVM (issue #47), so the
// settle pump works on every CI platform.

/// A minimal sequence diagram — one of the families plantuml-core
/// renders natively, and small enough that the modal's fit scales it
/// up (issue #98's readability requirement). The engine keys on this
/// exact source string; the markdown parser strips the trailing
/// newline, so [`open_zoom_viewer`] must keep the fence content
/// byte-identical to this constant.
const ZOOM_SRC: &str = "@startuml\nA->B\n@enduml";

/// Issue #151: a plantuml completion that lands after the submitting
/// frame must reach the cached Split Edit preview through the render
/// wake alone. The loop below never calls the engine's `poll()`
/// itself — the manual pump [`settle_plantuml_png`] uses is exactly
/// what masked the bug: one real `draw_frame` submits the job and
/// arms the wake, then only the executor clock advances until the
/// wake's own poll settles the render and repaints.
#[gpui::test]
fn plantuml_completion_wakes_preview_without_manual_poll(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md("wake151.md", &format!("```plantuml\n{ZOOM_SRC}\n```\n"));
    open_file(&app, cx, &file);

    // One real frame: `PreviewView::render` (the default Split Edit
    // mode) feeds the engine and arms the render wake.
    draw_frame(&app, cx);
    let pending_after_submit = cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell
                .preview_view
                .update(shell_cx, |pv, _| pv.plantuml.has_pending())
        })
    });
    assert!(
        pending_after_submit,
        "the plantuml job must be in flight after the submitting frame"
    );

    // No further frames and no manual `poll()`: only the wake task —
    // fired by advancing the executor clock — can drain the engine.
    let mut settled = false;
    for _ in 0..SETTLE_LIMIT_ATTEMPTS {
        cx.background_executor
            .advance_clock(RENDER_WAKE_POLL + Duration::from_millis(10));
        cx.run_until_parked();
        let image = cx.update(|_, app_cx| {
            app.update(app_cx, |shell, shell_cx| {
                shell.preview_view.update(shell_cx, |pv, pv_cx| {
                    let theme = pv.diagram_theme(pv_cx);
                    matches!(
                        pv.plantuml.snapshot(&theme).view(ZOOM_SRC),
                        DiagramView::Image(_)
                    )
                })
            })
        });
        if image {
            settled = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        settled,
        "the plantuml render never reached the preview through the wake"
    );

    // One final wake tick: whichever ordering produced the settle —
    // the wake's own poll drained the engine, or a repaint's inline
    // pump got there first — the wake now observes the drained
    // engines, disarms (a stale `Some` would block re-arming for the
    // next submission), and exits. A subsequent real frame then
    // repaints the settled image without panic.
    cx.background_executor
        .advance_clock(RENDER_WAKE_POLL + Duration::from_millis(10));
    cx.run_until_parked();
    let state = cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.preview_view.update(shell_cx, |pv, _| {
                (
                    pv.render_wake.is_none(),
                    pv.plantuml.has_pending(),
                    pv.surfaces.has_pending(),
                )
            })
        })
    });
    assert!(
        state.0,
        "the render wake must disarm itself once nothing is pending"
    );
    assert!(
        !state.1 && !state.2,
        "both engines must be drained after settling"
    );
    draw_frame(&app, cx);
    cx.run_until_parked();

    cleanup_temp_md(&file);
}

/// Issue #151 (surfaces side): the same wake-driven settle for the
/// offline math engine — no manual `poll()` anywhere, so the render
/// wake alone must deliver the completion to the cached preview.
#[gpui::test]
fn math_completion_wakes_preview_without_manual_poll(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let source = "x^2";
    let file = write_temp_md("wake151-math.md", &format!("$${source}$$\n"));
    open_file(&app, cx, &file);

    draw_frame(&app, cx);
    let pending_after_submit = cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell
                .preview_view
                .update(shell_cx, |pv, _| pv.surfaces.has_pending())
        })
    });
    assert!(
        pending_after_submit,
        "the math job must be in flight after the submitting frame"
    );

    let mut settled = false;
    for _ in 0..SETTLE_LIMIT_ATTEMPTS {
        cx.background_executor
            .advance_clock(RENDER_WAKE_POLL + Duration::from_millis(10));
        cx.run_until_parked();
        let image = cx.update(|_, app_cx| {
            app.update(app_cx, |shell, shell_cx| {
                let remote_images = shell.remote_images;
                shell.preview_view.update(shell_cx, |pv, pv_cx| {
                    let theme = pv.diagram_theme(pv_cx);
                    let base_dir = pv.document_base_dir(pv_cx);
                    matches!(
                        pv.surfaces
                            .snapshot(&theme, base_dir.as_deref(), remote_images)
                            .view(SurfaceKind::MathDisplay, source),
                        RenderView::Image(_)
                    )
                })
            })
        });
        if image {
            settled = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        settled,
        "the math render never reached the preview through the wake"
    );

    // One final wake tick (same ordering argument as the plantuml
    // test), then the wake must be disarmed and both engines drained.
    cx.background_executor
        .advance_clock(RENDER_WAKE_POLL + Duration::from_millis(10));
    cx.run_until_parked();
    let state = cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.preview_view.update(shell_cx, |pv, _| {
                (
                    pv.render_wake.is_none(),
                    pv.plantuml.has_pending(),
                    pv.surfaces.has_pending(),
                )
            })
        })
    });
    assert!(
        state.0,
        "the render wake must disarm itself once nothing is pending"
    );
    assert!(
        !state.1 && !state.2,
        "both engines must be drained after settling"
    );

    cleanup_temp_md(&file);
}

/// Drives the app's PlantUML engine until `source` resolves to PNG
/// bytes — the same `ensure_requests` → `poll` → `snapshot` pump
/// `PreviewView::render` runs every frame, mirroring
/// [`settle_math_png`].
fn settle_plantuml_png(
    app: &Entity<SlateApp>,
    cx: &mut VisualTestContext,
    source: &str,
) -> Arc<[u8]> {
    let blocks = cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell
                .preview_view
                .update(shell_cx, |pv, pv_cx| pv.preview_blocks(pv_cx))
        })
    });
    for attempt in 0..SETTLE_LIMIT_ATTEMPTS {
        let view = cx.update(|_, app_cx| {
            app.update(app_cx, |shell, shell_cx| {
                shell.preview_view.update(shell_cx, |pv, pv_cx| {
                    let theme = pv.diagram_theme(pv_cx);
                    pv.plantuml.ensure_requests(&blocks, &theme);
                    pv.plantuml.poll();
                    pv.plantuml.snapshot(&theme).view(source)
                })
            })
        });
        match view {
            DiagramView::Image(bytes) => return bytes,
            DiagramView::Pending => {}
            DiagramView::Unavailable(unavailable) => {
                panic!("plantuml engine unavailable: {}", unavailable.hint())
            }
        }
        if attempt % 50 == 49 {
            cx.run_until_parked();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!(
        "plantuml did not settle within {} s",
        SETTLE_LIMIT_ATTEMPTS / 100
    );
}

/// Opens the zoom viewer through the real path: a temp document with
/// one diagram fence, Full Rendered mode, the native engine settled,
/// then the block-row click — followed by one drawn frame so the
/// overlay's probed bounds exist. Returns the settled PNG.
fn open_zoom_viewer(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> Arc<[u8]> {
    let file = write_temp_md("zoom98.md", &format!("```plantuml\n{ZOOM_SRC}\n```\n"));
    open_file(app, cx, &file);
    cx.dispatch_action(ModeRendered);
    let png = settle_plantuml_png(app, cx, ZOOM_SRC);
    cx.update(|window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.on_block_click(0, window, shell_cx)
        })
    });
    draw_frame(app, cx);
    cleanup_temp_md(&file);
    png
}

/// The viewer's open state, read through the shell's field (this test
/// module is a descendant of `app`, where the field is declared).
fn viewer_open(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> bool {
    cx.update(|_, app_cx| app.read(app_cx).zoom_viewer.is_some())
}

/// Issue #98 (acceptance 1): the zoom modal fills the document column
/// with about 32px of inset on each side — and follows a window
/// resize.
#[gpui::test]
fn zoom_modal_fills_document_column(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    open_zoom_viewer(&app, cx);

    let assert_inset = |cx: &mut VisualTestContext| {
        let column = cx.debug_bounds("document-column").expect("column probed");
        let modal = cx.debug_bounds("zoom-modal").expect("modal probed");
        let (cw, ch) = (px_f32(column.size.width), px_f32(column.size.height));
        let (mw, mh) = (px_f32(modal.size.width), px_f32(modal.size.height));
        assert!((cw - mw - 64.0).abs() < 1.5, "column {cw} vs modal {mw}");
        assert!((ch - mh - 64.0).abs() < 1.5, "column {ch} vs modal {mh}");
        let ox = px_f32(modal.origin.x) - px_f32(column.origin.x);
        let oy = px_f32(modal.origin.y) - px_f32(column.origin.y);
        assert!((ox - 32.0).abs() < 1.5, "left inset {ox}");
        assert!((oy - 32.0).abs() < 1.5, "top inset {oy}");
    };
    assert_inset(cx);

    // The modal follows the window: resize and re-probe.
    cx.simulate_resize(Size {
        width: px(1440.),
        height: px(900.),
    });
    draw_frame(&app, cx);
    assert_inset(cx);
}

/// Issue #98 (acceptance 2): on open the diagram is fitted to the
/// modal body with its aspect ratio kept — and scaled up, so a small
/// diagram stays readable (the old 544px base is gone). The auto
/// margins center it while it fits (the issue's layout hypothesis,
/// confirmed by taffy 0.16.1's cross-axis auto-margin resolution).
#[gpui::test]
fn zoom_opens_fitted_and_scales_up(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let png = open_zoom_viewer(&app, cx);
    let (iw, ih) = png_size(&png);
    assert!(iw > 0 && ih > 0, "PNG header: {iw}x{ih}");

    let body = cx.debug_bounds("zoom-modal-body").expect("body probed");
    let image = cx.debug_bounds("zoom-image").expect("image probed");
    let (bx, by) = (px_f32(body.origin.x), px_f32(body.origin.y));
    let (bw, bh) = (px_f32(body.size.width), px_f32(body.size.height));
    let (ix, iy) = (px_f32(image.origin.x), px_f32(image.origin.y));
    let (sw, sh) = (px_f32(image.size.width), px_f32(image.size.height));

    // The test display is maximized (1920×1080), so the fitted body
    // is far wider than the old 544px base — this documents the
    // assumption the scale-up assertion below rests on.
    assert!(bw > 544.0 + 48.0, "body width {bw}");

    // Fits inside the body on all four sides (±2px).
    assert!(
        ix >= bx - 2.0 && iy >= by - 2.0,
        "origin ({ix},{iy}) vs body ({bx},{by})"
    );
    assert!(
        ix + sw <= bx + bw + 2.0 && iy + sh <= by + bh + 2.0,
        "extent ({ix},{iy},{sw},{sh}) vs body ({bx},{by},{bw},{bh})"
    );

    // Scaled up: far wider than the 544px figure base it replaced.
    assert!(sw > 544.0, "fit should scale a small diagram up, got {sw}");

    // Aspect ratio kept (the wrapper shrink-wraps the image).
    let scale = sw / iw as f32;
    assert!(
        (sh - ih as f32 * scale).abs() < 2.5,
        "aspect: {sw}x{sh} vs {iw}x{ih}"
    );

    // Auto-margin centering: the image's center coincides with the
    // body's center. The vertical tolerance carries the fit's
    // conservative bar reserve (a few px of slack), the horizontal
    // one is exact math.
    let dx = ((ix + sw / 2.0) - (bx + bw / 2.0)).abs();
    let dy = ((iy + sh / 2.0) - (by + bh / 2.0)).abs();
    assert!(dx < 4.0, "horizontal centering off by {dx}");
    assert!(dy < 16.0, "vertical centering off by {dy}");
}

/// Issue #98 (acceptance 4): zoomed past the body, the diagram's top
/// and left edges stay reachable at scroll offset zero — the image
/// wrapper carries auto margins only while it fits; an overflowing
/// wrapper sits at the content's start corner under the body's
/// `items_start` (taffy does not collapse auto margins on overflow —
/// it centers the overflowing item off-screen, the way the old
/// `items_center`/`justify_center` clipped the start edges). Right
/// and bottom edges are reachable by the same scroll range: the
/// body's scrollable extent is the content.
#[gpui::test]
fn zoomed_edges_stay_reachable(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    open_zoom_viewer(&app, cx);

    // 20 clicks × 25% clamp at the 400% cap — the fit size ×4.
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            for _ in 0..20 {
                shell.zoom_in(shell_cx);
            }
        })
    });
    draw_frame(&app, cx);

    let body = cx.debug_bounds("zoom-modal-body").expect("body probed");
    let image = cx.debug_bounds("zoom-image").expect("image probed");
    let bw = px_f32(body.size.width);
    let bh = px_f32(body.size.height);
    let sw = px_f32(image.size.width);
    let sh = px_f32(image.size.height);
    // The content overflows the body on at least one axis.
    assert!(sw > bw || sh > bh, "image {sw}x{sh} vs body {bw}x{bh}");
    // At scroll offset zero the top and left edges sit at or inside
    // the body's edges — the scroll container can reach them.
    let ix = px_f32(image.origin.x);
    let iy = px_f32(image.origin.y);
    assert!(
        ix >= px_f32(body.origin.x) - 2.0,
        "left edge clipped at {ix}"
    );
    assert!(
        iy >= px_f32(body.origin.y) - 2.0,
        "top edge clipped at {iy}"
    );
}

/// Issue #98 (acceptance 5): a backdrop click dismisses the viewer; a
/// click inside the modal does not; Escape and ✕ Close still do. The
/// ring click also proves the backdrop's `occlude` — a dismissing
/// click never also reaches the document behind it.
#[gpui::test]
fn backdrop_click_closes_and_modal_click_does_not(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    open_zoom_viewer(&app, cx);
    assert!(viewer_open(&app, cx), "viewer open after the row click");

    // A click in the 32px backdrop ring (left of the modal, mid
    // column height) dismisses.
    let column = cx.debug_bounds("document-column").expect("column probed");
    let ring = Point::new(
        px(px_f32(column.origin.x) + 16.0),
        px(px_f32(column.origin.y) + px_f32(column.size.height) / 2.0),
    );
    cx.simulate_click(ring, Modifiers::none());
    assert!(!viewer_open(&app, cx), "backdrop click closes");

    // Re-open; a click inside the modal (body center, over the
    // image) must not dismiss — the modal occludes the backdrop.
    open_zoom_viewer(&app, cx);
    assert!(viewer_open(&app, cx));
    let modal = cx.debug_bounds("zoom-modal").expect("modal probed");
    let inside = Point::new(
        px(px_f32(modal.origin.x) + px_f32(modal.size.width) / 2.0),
        px(px_f32(modal.origin.y) + px_f32(modal.size.height) / 2.0),
    );
    cx.simulate_click(inside, Modifiers::none());
    assert!(
        viewer_open(&app, cx),
        "click inside the modal does not close"
    );

    // ✕ Close still closes.
    let close = cx.debug_bounds("zoom-close").expect("close probed");
    let target = Point::new(
        px(px_f32(close.origin.x) + px_f32(close.size.width) / 2.0),
        px(px_f32(close.origin.y) + px_f32(close.size.height) / 2.0),
    );
    cx.simulate_click(target, Modifiers::none());
    assert!(!viewer_open(&app, cx), "✕ Close closes");

    // Escape still closes.
    open_zoom_viewer(&app, cx);
    cx.dispatch_action(CancelMenu);
    assert!(!viewer_open(&app, cx), "Escape closes");
}

// ----- Issue #100: the right-side Settings panel -----------------------

/// Clicks the element carrying `selector`'s debug probe (its bounds'
/// center). Issue #199: the Settings rows live inside the overlay
/// window (its scrim stops propagation outside the window), so a
/// bounds click on a laid-out row is the real interaction.
fn click_probe(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("no probe for {selector:?}"));
    let center = Point::new(
        px(px_f32(bounds.origin.x) + px_f32(bounds.size.width) / 2.0),
        px(px_f32(bounds.origin.y) + px_f32(bounds.size.height) / 2.0),
    );
    cx.simulate_click(center, Modifiers::none());
}

/// Issue #199: switch the Settings overlay's nav to `tab` and redraw —
/// each tab's rows are laid out only while its tab is active.
fn select_settings_tab(app: &Entity<SlateApp>, cx: &mut VisualTestContext, tab: &'static str) {
    click_probe(cx, tab);
    cx.run_until_parked();
    draw_frame(app, cx);
}

/// The Settings panel's open flag.
fn settings_open(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> bool {
    cx.update(|_, app_cx| app.read(app_cx).settings_open)
}

/// Issue #199: the `⚙` button opens the Settings overlay and a second
/// click closes it. The overlay is a centered, viewport-clamped window
/// over the body area; the dimmed scrim covers the body only, so the
/// mode bar's `⚙` stays clickable, and the document column keeps its
/// full width behind the scrim.
#[gpui::test]
fn settings_button_opens_and_closes_panel(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);

    assert!(!settings_open(&app, cx), "closed at startup");
    assert!(
        cx.debug_bounds("settings-overlay").is_none(),
        "no panel probe while closed"
    );
    let column_closed = cx
        .debug_bounds("document-column")
        .expect("document column");

    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(settings_open(&app, cx), "⚙ opens the overlay");
    let panel = cx.debug_bounds("settings-overlay").expect("overlay probe");
    // Issue #199: the overlay clamps to min(920, viewport-48) wide.
    let w = px_f32(panel.size.width);
    assert!(w > 320.0 && w <= 920.5, "overlay width clamped, got {w}");
    assert!(
        cx.debug_bounds("settings-overlay-backdrop").is_some(),
        "the dimmed scrim paints"
    );
    for tab in [
        "settings-tab-general",
        "settings-tab-appearance",
        "settings-tab-keybindings",
        "settings-tab-files",
    ] {
        assert!(cx.debug_bounds(tab).is_some(), "missing nav probe {tab:?}");
    }
    // Issue #199: the document column keeps its full width behind the
    // scrim — the old rail squeezed it by 300px; the overlay does not.
    let column = cx.debug_bounds("document-column").expect("document column");
    assert!(
        (px_f32(column.size.width) - px_f32(column_closed.size.width)).abs() <= 2.5,
        "the overlay must not squeeze the document column: {:?} vs {:?}",
        column.size,
        column_closed.size
    );
    // The top bar keeps [Themes] [Light | Dark] next to the ⚙ — the
    // Themes button is probe-backed (this PR adds it so the picker's
    // entry point stays clickable in tests); the segment's own
    // behavior is covered by the issue #82/#91 tests.
    assert!(cx.debug_bounds("theme-button").is_some(), "Themes stays");

    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(!settings_open(&app, cx), "a second click closes");
    assert!(cx.debug_bounds("settings-overlay").is_none());
}

/// Issue #199 (design §5.1 focus trap): while the overlay is open the
/// editor receives no keystrokes — opening takes keyboard focus to the
/// shell, so typed keys land nowhere; closing restores the editor
/// focus exactly when the editor held it at open time.
#[gpui::test]
fn settings_overlay_blocks_editor_keystrokes(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md("settings-keystroke.md", "hello\n");
    open_file(&app, cx, &file);
    draw_frame(&app, cx);
    // Focus the editor the way a user click into the document would.
    cx.update(|window, app_cx| {
        let handle = app
            .read(app_cx)
            .editor_state
            .read(app_cx)
            .focus_handle(app_cx)
            .clone();
        window.focus(&handle, app_cx);
    });
    draw_frame(&app, cx);

    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(settings_open(&app, cx), "the overlay is open");

    cx.simulate_keystrokes("xyz");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert_eq!(
        editor_text(&app, &mut cx),
        "hello\n",
        "keystrokes must not leak to the editor behind the scrim"
    );

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(!settings_open(&app, cx), "Escape closes the overlay");
    // The editor focus is restored: typing edits the document again
    // (the caret position is whatever the editor kept, so the exact
    // text depends on it — the contract is that keys land again).
    cx.simulate_keystrokes("abc");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert_ne!(
        editor_text(&app, &mut cx),
        "hello\n",
        "closing the overlay restores the editor focus"
    );
    cleanup_temp_md(&file);
}

/// Issue #199: clicking the dimmed scrim (outside the overlay window)
/// closes the overlay; the mode bar's `⚙` above the scrim still toggles
/// it (covered by `settings_button_opens_and_closes_panel`).
#[gpui::test]
fn settings_overlay_scrim_click_closes(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);

    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    let overlay = cx
        .debug_bounds("settings-overlay")
        .expect("overlay probe");
    // A point in the scrim left of the overlay window — the overlay is
    // centered, so half of its origin x is always scrim.
    let point = Point::new(
        px(px_f32(overlay.origin.x) / 2.0),
        px(px_f32(overlay.origin.y) + px_f32(overlay.size.height) / 2.0),
    );
    cx.simulate_click(point, Modifiers::none());
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(!settings_open(&app, cx), "a scrim click closes the overlay");
    assert!(cx.debug_bounds("settings-overlay").is_none());
}

/// Issue #205: the XIM environment diagnostic surfaces as a muted row
/// (`settings-ime-warning`) in the General tab — the surfacing path;
/// the environment detection itself is covered by the pure unit tests
/// in `src/ime_env.rs`. The field is set directly (not through the
/// process env) so the test never depends on the CI machine's session
/// type.
#[gpui::test]
fn settings_renders_the_ime_env_warning_row(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);

    open_settings(&app, cx);
    cx.run_until_parked();
    draw_frame(&app, cx);

    // The quiet state renders no row.
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, _| shell.ime_env_warning = None);
    });
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("settings-ime-warning").is_none(),
        "a None diagnostic renders no row"
    );

    // A present warning renders its row in the General tab.
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, _| {
            shell.ime_env_warning = Some("XMODIFIERS probe warning".to_string());
        });
    });
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("settings-ime-warning").is_some(),
        "the diagnostic row renders in the General tab"
    );
}

/// Issue #100 item 5: a Reading width row in the panel changes the
/// rendered column at once — and persists through the issue #97
/// setter (`ui-state.toml`).
#[gpui::test]
fn settings_reading_width_choice_updates_column(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md("settings100.md", "# Heading\n\nParagraph text.\n");
    open_file(&app, cx, &file);
    cx.dispatch_action(ModeRendered);
    cx.run_until_parked();
    draw_frame(&app, cx);

    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);

    click_probe(cx, "settings-width-compact");
    cx.run_until_parked();
    draw_frame(&app, cx);
    let column = cx.debug_bounds("md-column").expect("column bounds");
    assert!(
        (px_f32(column.size.width) - 544.0).abs() <= 1.0,
        "Compact should give the 544px column, got {:?}",
        column.size
    );

    let dir = recent::config_dir().expect("config dir under test override");
    let state = UiState::load(&dir).expect("ui-state.toml saved");
    assert_eq!(state.reading_width, ReadingWidth::Compact);
    cleanup_temp_md(&file);
}

/// Issue #100 item 5: a theme row (from the picker's rescan, taken at
/// open) and a Light/Dark row apply at once and persist as before —
/// the issue #91 selection contract and the issue #82 switch contract.
#[gpui::test]
fn settings_theme_and_variant_choices_apply(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#2e3440");
    draw_frame(&app, cx);

    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    // Issue #199: the theme rows live in the Appearance tab.
    select_settings_tab(&app, cx, "settings-tab-appearance");
    assert!(
        cx.debug_bounds("settings-theme-nord").is_some(),
        "the scanned user theme gets a row"
    );
    assert!(
        cx.debug_bounds("settings-theme-builtin").is_some(),
        "the built-in row exists"
    );

    click_probe(cx, "settings-theme-nord-name");
    cx.run_until_parked();
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        assert_eq!(theme::active_theme_id(VariantKind::Light), "nord");
        assert_eq!(
            theme::active_user_theme().map(|t| t.id).as_deref(),
            Some("nord")
        );
        assert_eq!(ThemeColors::active(app_cx).accent, 0x2e3440);
    });

    assert!(
        cx.debug_bounds("settings-variant-dark").is_none(),
        "Light/Dark left the Settings panel"
    );
    click_probe(cx, "variant-cell-dark");
    cx.run_until_parked();
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        assert_eq!(editor_theme::active_variant(app_cx), VariantKind::Dark);
    });
    let dir = recent::config_dir().expect("config dir under test override");
    let state = ThemeState::load(&dir).expect("theme-state.toml saved");
    assert_eq!(state.theme_id, "nord");
    assert_eq!(state.variant, VariantKind::Dark);
}

/// Issue #100 item 5: Escape (`CancelMenu`) closes the open panel —
/// after the earlier items (the new-file input and the zoom viewer,
/// covered by their own tests) had their turn.
#[gpui::test]
fn escape_closes_settings_panel(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);

    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(settings_open(&app, cx));

    cx.dispatch_action(CancelMenu);
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(!settings_open(&app, cx), "Escape closes the panel");
    assert!(cx.debug_bounds("settings-overlay").is_none());
}

/// Issue #100 item 5: the `Themes` button still opens the theme
/// picker — the panel work leaves the issue #91 entry point untouched.
/// Closing goes through Escape (the documented dismiss): while the
/// picker is open its full-window catcher is the frontmost hit target
/// at the button's position, so a second button click runs the
/// catcher's close and the button's open-toggle in sequence and the
/// picker re-opens — pre-existing issue #91/#92 overlay behavior that
/// issue #100 puts out of scope ("no changes to the Themes picker").
#[gpui::test]
fn themes_button_still_opens_picker(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);

    click_probe(cx, "theme-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        assert!(app.read(app_cx).theme_menu.is_some(), "the picker opens");
    });
    assert!(!settings_open(&app, cx), "the ⚙ panel stays closed");

    cx.dispatch_action(CancelMenu);
    cx.run_until_parked();
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        assert!(
            app.read(app_cx).theme_menu.is_none(),
            "Escape closes the picker"
        );
    });
}

/// Issue #172 REQ-001: `Manage & Customize Themes…` closes the picker
/// (restoring a hover preview) and opens Settings.
#[gpui::test]
fn manage_themes_footer_opens_settings(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#ff0000");
    write_user_theme("zebra", "Zebra", "#00ff00");
    open_theme_menu(&app, cx);
    select_theme(&app, Some("nord"), cx);
    preview_theme(&app, Some("zebra"), cx);
    draw_frame(&app, cx);

    click_probe(cx, "theme-menu-manage");
    cx.run_until_parked();
    draw_frame(&app, cx);

    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert!(shell.theme_menu.is_none(), "the picker closed");
        assert!(shell.settings_open, "Settings opened");
        assert_eq!(theme::active_theme_id(VariantKind::Light), "nord");
        assert_eq!(ThemeColors::active(app_cx).accent, 0xff0000);
    });
    assert!(cx.debug_bounds("settings-overlay").is_some());
    assert!(cx.debug_bounds("settings-section-reading").is_some());
    // Issue #199: Themes moved to the Appearance tab.
    select_settings_tab(&app, cx, "settings-tab-appearance");
    assert!(cx.debug_bounds("settings-section-themes").is_some());
}

/// Issue #172 REQ-002/REQ-003: Settings drops Light/Dark, separates
/// Reading and Themes, and hosts management actions plus the
/// collapsible Theme Files & Import subsection.
#[gpui::test]
fn settings_hosts_theme_management(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("zebra", "Zebra", "#111111");
    draw_frame(&app, cx);

    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);

    // Issue #199: the General tab is the default — its sections and
    // rows are laid out on open.
    for selector in ["settings-section-reading", "settings-width-compact"] {
        assert!(
            cx.debug_bounds(selector).is_some(),
            "missing settings probe {selector:?}"
        );
    }
    assert!(cx.debug_bounds("settings-variant-light").is_none());
    assert!(cx.debug_bounds("settings-variant-dark").is_none());

    // The Themes rows live in the Appearance tab; a closed tab's rows
    // are not laid out.
    assert!(
        cx.debug_bounds("settings-section-themes").is_none(),
        "the Appearance pane is not laid out on the General tab"
    );
    select_settings_tab(&app, cx, "settings-tab-appearance");
    for selector in [
        "settings-section-themes",
        "settings-theme-new",
        "settings-theme-builtin",
        "settings-theme-builtin-duplicate-edit",
        "settings-theme-preset-nord",
        "settings-duplicate-preset-nord",
        "settings-theme-zebra",
        "settings-edit-zebra",
        "settings-export-zebra",
        "settings-delete-zebra",
    ] {
        assert!(
            cx.debug_bounds(selector).is_some(),
            "missing settings probe {selector:?}"
        );
    }

    // Issue #199: the `Theme Files & Import` fold became the dedicated
    // Files & Import tab — its rows appear on tab switch.
    assert!(
        cx.debug_bounds("settings-import").is_none(),
        "the Files & Import pane is not laid out on the Appearance tab"
    );
    select_settings_tab(&app, cx, "settings-tab-files");
    for selector in [
        "settings-section-files",
        "settings-import",
        "settings-github-install",
        "settings-open-folder",
        "settings-open-external",
        "settings-rescan",
    ] {
        // Rows can sit below the fold depending on platform row metrics
        // (issue #193 CI): scroll each into view first.
        scroll_probe_into_panel(&app, cx, "settings-overlay", selector);
        assert!(
            cx.debug_bounds(selector).is_some(),
            "missing file action {selector:?}"
        );
    }
}

/// Issue #172 REQ-003: `+ New Theme` duplicates the active theme and
/// opens the copy in the customizer, replacing Settings in the slot.
#[gpui::test]
fn settings_new_theme_opens_customizer(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#2e3440");
    select_theme(&app, Some("nord"), cx);
    draw_frame(&app, cx);

    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    // Issue #199: the theme rows live in the Appearance tab.
    select_settings_tab(&app, cx, "settings-tab-appearance");
    click_probe(cx, "settings-theme-new");
    cx.run_until_parked();
    draw_frame(&app, cx);

    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert!(!shell.settings_open, "Settings yielded the slot");
        assert!(shell.theme_customizer.is_some(), "the customizer opened");
    });
    assert!(cx.debug_bounds("settings-overlay").is_none());
    assert!(cx.debug_bounds("theme-customizer-panel").is_some());
    assert!(
        themes_dir()
            .join(format!("nord-2{}", theme_manage::THEME_FILE_SUFFIX))
            .is_file(),
        "the active user theme was duplicated"
    );
}

/// Issue #172 REQ-004: opening the customizer replaces Settings, and
/// `⚙` while the customizer is open does not discard it.
#[gpui::test]
fn customizer_replaces_settings_slot(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#2e3440");
    draw_frame(&app, cx);

    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(cx.debug_bounds("settings-overlay").is_some());

    // Issue #199: the theme rows live in the Appearance tab.
    select_settings_tab(&app, cx, "settings-tab-appearance");
    click_probe(cx, "settings-edit-nord");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(cx.debug_bounds("theme-customizer-panel").is_some());
    assert!(
        cx.debug_bounds("settings-overlay").is_none(),
        "Settings and the customizer never share the row"
    );

    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert!(
            shell.theme_customizer.is_some(),
            "⚙ must not discard the open customizer"
        );
        assert!(!shell.settings_open);
    });
    assert!(cx.debug_bounds("theme-customizer-panel").is_some());
    assert!(cx.debug_bounds("settings-overlay").is_none());
}

/// Gatekeeper G1 on issue #172, issue #199 shape: Themes-tab actions
/// (`Delete`, `Export…`, `Update`) write `settings_message`, which
/// renders in the overlay-level footer regardless of the active tab.
#[gpui::test]
fn settings_theme_action_message_visible_when_files_collapsed(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("zebra", "Zebra", "#111111");
    draw_frame(&app, cx);

    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);

    assert!(
        cx.debug_bounds("settings-import").is_none(),
        "the Files & Import pane is not laid out on the General tab"
    );
    assert!(cx.debug_bounds("settings-message").is_none());

    // Issue #199: the theme rows live in the Appearance tab; the status
    // message footer is overlay-level, so it renders regardless of tab.
    select_settings_tab(&app, cx, "settings-tab-appearance");
    click_probe(cx, "settings-delete-zebra");
    cx.run_until_parked();
    draw_frame(&app, cx);

    let message = menu_message(&app, cx).unwrap_or_default();
    assert!(message.contains("Deleted zebra"), "message: {message}");
    assert!(
        cx.debug_bounds("settings-message").is_some(),
        "Themes-tab feedback renders in the overlay-level footer"
    );
    assert!(
        cx.debug_bounds("settings-import").is_none(),
        "the Files & Import pane stays closed on the Appearance tab"
    );
}
// ----- issue #113: the in-window File menu ----------------------------
//
// Probe mechanics: the menu bar row (`menu-bar`), the `File` trigger
// (`file-menu-trigger`), the dropdown panel (`file-menu-panel`), and
// every entry row carry `.debug_selector(...)` (a no-op outside test
// builds), so the tests below click rows and read state exactly like
// the issue #99/#100 chrome tests. The outside-click point is derived
// from the window bounds so it never depends on a hardcoded size.

/// The File dropdown's open flags: `(file_menu_open, recent_submenu_open)`.
fn file_menu_state(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> (bool, bool) {
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        (shell.file_menu_open, shell.recent_submenu_open)
    })
}

/// The pending dialog's variant as a static label, for assertions.
fn pending_close_kind(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> Option<&'static str> {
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
fn choose(app: &Entity<SlateApp>, cx: &mut VisualTestContext, choice: DialogChoice) {
    cx.update(|window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.on_dialog_choice(choice, window, shell_cx)
        })
    });
}

/// Makes the open document dirty the way typing does: replaces the
/// editor buffer, which `Document::is_dirty` compares against the
/// saved original.
fn make_dirty(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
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

// ----- issue #115: external drag-and-drop copy onto explorer targets ----
//
// Probe mechanics: `folder_row` carries the `folder-row-<path>`
// `debug_selector` and `explorer_header` the static `explorer-header`
// probe (issue #115), so `debug_bounds` reaches the drop targets under
// a runtime temp dir (row selectors go through [`leak_selector`], the
// issue #114 helper). External drags are simulated with the real
// platform events: `FileDropEvent::Entered` arms gpui's internal drag
// (`active_drag` carrying the `ExternalPaths` value, gpui-0.3.0
// `src/window.rs:6671-6688`) and `FileDropEvent::Submit` completes it
// as a MouseUp that gpui dispatches to the hovered element's
// `on_drop::<ExternalPaths>` listener (`src/elements/div.rs:3019-3056`).

/// The centre point of whatever `selector` currently probes.
fn probe_center(cx: &mut VisualTestContext, selector: &'static str) -> Point<Pixels> {
    let b = cx.debug_bounds(selector).expect("selector probed");
    Point::new(
        px(px_f32(b.origin.x) + px_f32(b.size.width) / 2.0),
        px(px_f32(b.origin.y) + px_f32(b.size.height) / 2.0),
    )
}

/// Simulates an external drag: the drag enters the window at
/// `position` carrying `paths` (arming the internal drag and the
/// drag-hovered mouse move), then submits there — the MouseUp that
/// fires the hovered element's `on_drop::<ExternalPaths>`.
fn simulate_external_drop(
    cx: &mut VisualTestContext,
    position: Point<Pixels>,
    paths: Vec<PathBuf>,
) {
    cx.simulate_event(FileDropEvent::Entered {
        position,
        paths: ExternalPaths(paths.into_iter().collect()),
    });
    cx.simulate_event(FileDropEvent::Submit { position });
}

/// The workspace fixture shared by the drop tests: `dir` holds one
/// collapsed `docs` subfolder (with `keep.md`) plus `a.md`; `outside`
/// holds the source `note.txt` dragged onto the targets.
struct DropFixture {
    dir: PathBuf,
    docs: PathBuf,
    outside: PathBuf,
}

impl DropFixture {
    fn new(tag: &str) -> Self {
        let dir = unique_temp_dir(&format!("ws{tag}-drop"));
        fs::create_dir_all(dir.join("docs")).unwrap();
        fs::write(dir.join("docs/keep.md"), "# keep\n").unwrap();
        fs::write(dir.join("a.md"), "# a\n").unwrap();
        let outside = unique_temp_dir(&format!("ws{tag}-src"));
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("note.txt"), "note\n").unwrap();
        DropFixture {
            docs: dir.join("docs"),
            dir,
            outside,
        }
    }

    fn note(&self) -> PathBuf {
        self.outside.join("note.txt")
    }

    fn cleanup(self) {
        fs::remove_dir_all(&self.dir).ok();
        fs::remove_dir_all(&self.outside).ok();
    }
}

/// Issue #115 (acceptance 1): dropping an external file onto a folder
/// row copies it into that folder — the source stays put (copy, not
/// move), the in-place rescan lists the new file, the shared toast
/// reports `1 copied`, and the drag highlight clears.
#[gpui::test]
fn dropping_external_file_on_folder_row_copies_into_it(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let fx = DropFixture::new("115a");

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.set_workspace_root(fx.dir.clone(), cx)
        });
    });
    draw_frame(&app, cx);

    let docs_center = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", fx.docs.display())),
    );
    simulate_external_drop(cx, docs_center, vec![fx.note()]);
    draw_frame(&app, cx);

    // The file landed in the folder; the source is untouched.
    assert_eq!(
        fs::read_to_string(fx.docs.join("note.txt")).unwrap(),
        "note\n"
    );
    assert!(fx.note().exists(), "a copy, not a move");

    // The rescan lists the new file inside the `docs` node.
    let listed: Vec<String> = cx.update(|_, app_cx| {
        app.read(app_cx)
            .tree
            .as_ref()
            .expect("tree rescanned")
            .subdirs
            .iter()
            .find(|node| node.path == fx.docs)
            .expect("the docs node")
            .files
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    });
    assert_eq!(listed, vec!["keep.md".to_string(), "note.txt".to_string()]);

    // The shared toast reports the outcome, on state and in the frame.
    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    assert_eq!(toast.as_deref(), Some("1 copied"));
    assert!(cx.debug_bounds("toast-notice").is_some(), "toast painted");

    // The drag is over: no stale highlight.
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert!(hover.is_none(), "highlight cleared on drop");

    fx.cleanup();
}

/// Issue #115 (acceptance 1): dropping onto the explorer header copies
/// into the workspace root (the header represents the root).
#[gpui::test]
fn dropping_on_explorer_header_copies_into_workspace_root(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let fx = DropFixture::new("115b");

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.set_workspace_root(fx.dir.clone(), cx)
        });
    });
    draw_frame(&app, cx);

    let header_center = probe_center(cx, "explorer-header");
    simulate_external_drop(cx, header_center, vec![fx.note()]);
    draw_frame(&app, cx);

    assert_eq!(
        fs::read_to_string(fx.dir.join("note.txt")).unwrap(),
        "note\n"
    );
    assert!(fx.note().exists(), "a copy, not a move");
    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    assert_eq!(toast.as_deref(), Some("1 copied"));
    // The header hover highlighted the root while dragging, and the
    // drop cleared it.
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert!(hover.is_none());

    fx.cleanup();
}

/// Issue #115 (acceptance 2): dropping onto a file row is rejected —
/// nothing changes on disk (no copy lands in the workspace, the source
/// stays put) and no toast fires: the row carries no drop listener.
#[gpui::test]
fn dropping_on_file_row_is_rejected_without_touching_disk(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let fx = DropFixture::new("115c");

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.set_workspace_root(fx.dir.clone(), cx)
        });
    });
    draw_frame(&app, cx);

    let row_center = probe_center(
        cx,
        leak_selector(format!("file-row-{}", fx.dir.join("a.md").display())),
    );
    simulate_external_drop(cx, row_center, vec![fx.note()]);
    draw_frame(&app, cx);

    // The workspace gained nothing; the root listing is unchanged.
    assert!(!fx.dir.join("note.txt").exists(), "no copy landed");
    assert!(fx.note().exists(), "the source is untouched");
    let files: Vec<String> = cx.update(|_, app_cx| {
        app.read(app_cx)
            .tree
            .as_ref()
            .expect("tree")
            .files
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    });
    assert_eq!(files, vec!["a.md".to_string()]);
    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    assert!(toast.is_none(), "a rejected drop stays silent");

    fx.cleanup();
}

/// Issue #115 (acceptance 3): a drag hovering a collapsed folder row
/// auto-expands it after ~0.6 s ([`EXTERNAL_DROP_EXPAND_DWELL`]) — and
/// not before. The hover highlight is active meanwhile.
#[gpui::test]
fn drag_hover_expands_collapsed_folder_after_dwell(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let fx = DropFixture::new("115d");

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.set_workspace_root(fx.dir.clone(), cx)
        });
    });
    draw_frame(&app, cx);

    let center = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", fx.docs.display())),
    );
    cx.simulate_event(FileDropEvent::Entered {
        position: center,
        paths: ExternalPaths([fx.note()].into_iter().collect()),
    });

    // Before the dwell elapses the folder stays collapsed.
    cx.background_executor
        .advance_clock(EXTERNAL_DROP_EXPAND_DWELL - Duration::from_millis(200));
    cx.run_until_parked();
    let expanded_early = cx.update(|_, app_cx| app.read(app_cx).expanded.contains(&fx.docs));
    assert!(!expanded_early, "not expanded before the dwell");

    // Past the dwell the folder expands and its child row paints.
    cx.background_executor
        .advance_clock(Duration::from_millis(400));
    cx.run_until_parked();
    draw_frame(&app, cx);
    let expanded = cx.update(|_, app_cx| app.read(app_cx).expanded.contains(&fx.docs));
    assert!(expanded, "expanded after the dwell");
    assert!(
        cx.debug_bounds(leak_selector(format!(
            "file-row-{}",
            fx.docs.join("keep.md").display()
        )))
        .is_some(),
        "the child row is visible"
    );
    // The hover highlight is on the folder row.
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert_eq!(hover.as_ref(), Some(&fx.docs));

    // End the drag; the highlight sweeps away on the next frame.
    cx.simulate_event(FileDropEvent::Exited);
    draw_frame(&app, cx);
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert!(hover.is_none(), "highlight cleared when the drag ended");

    fx.cleanup();
}

/// Issue #115: moving the drag to another collapsed folder replaces the
/// pending expansion — only the folder hovered at the dwell end expands.
#[gpui::test]
fn moving_the_drag_away_cancels_the_pending_expansion(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws115-move");
    fs::create_dir_all(dir.join("alpha")).unwrap();
    fs::write(dir.join("alpha/x.md"), "x\n").unwrap();
    fs::create_dir_all(dir.join("beta")).unwrap();
    fs::write(dir.join("beta/y.md"), "y\n").unwrap();
    let outside = unique_temp_dir("ws115-move-src");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("note.txt"), "note\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    draw_frame(&app, cx);

    let alpha = dir.join("alpha");
    let beta = dir.join("beta");
    let drag = |position: Point<Pixels>| FileDropEvent::Entered {
        position,
        paths: ExternalPaths([outside.join("note.txt")].into_iter().collect()),
    };

    // Hover `alpha`, then move to `beta` before either dwell elapses.
    let alpha_center = probe_center(cx, leak_selector(format!("folder-row-{}", alpha.display())));
    cx.simulate_event(drag(alpha_center));
    cx.background_executor
        .advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    let beta_center = probe_center(cx, leak_selector(format!("folder-row-{}", beta.display())));
    cx.simulate_event(drag(beta_center));

    // Past both dwells: only the folder hovered at the end expands.
    cx.background_executor
        .advance_clock(EXTERNAL_DROP_EXPAND_DWELL + Duration::from_millis(200));
    cx.run_until_parked();
    let (alpha_open, beta_open) = cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        (
            shell.expanded.contains(&alpha),
            shell.expanded.contains(&beta),
        )
    });
    assert!(!alpha_open, "the abandoned folder stays collapsed");
    assert!(beta_open, "the hovered folder expanded");
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert_eq!(hover.as_ref(), Some(&beta));

    cx.simulate_event(FileDropEvent::Exited);
    draw_frame(&app, cx);
    fs::remove_dir_all(&dir).ok();
    fs::remove_dir_all(&outside).ok();
}

/// Issue #115: a drag that ends without dropping (`Exited`) clears the
/// highlight on the next render — and cancels its pending auto-expand
/// wake with it (the render-time sweep in `SlateApp::render`).
#[gpui::test]
fn drag_exit_clears_highlight_and_pending_expansion(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let fx = DropFixture::new("115e");

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.set_workspace_root(fx.dir.clone(), cx)
        });
    });
    draw_frame(&app, cx);

    let center = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", fx.docs.display())),
    );
    cx.simulate_event(FileDropEvent::Entered {
        position: center,
        paths: ExternalPaths([fx.note()].into_iter().collect()),
    });
    // The hover is live and the expansion wake is pending.
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert_eq!(hover.as_ref(), Some(&fx.docs));

    // The drag leaves without dropping: gpui clears the internal drag
    // and refreshes; the sweep clears the highlight in that render.
    cx.simulate_event(FileDropEvent::Exited);
    draw_frame(&app, cx);
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert!(hover.is_none(), "highlight swept when the drag ended");

    // Even past the dwell, the cancelled wake expands nothing.
    cx.background_executor
        .advance_clock(EXTERNAL_DROP_EXPAND_DWELL + Duration::from_millis(200));
    cx.run_until_parked();
    draw_frame(&app, cx);
    let expanded = cx.update(|_, app_cx| app.read(app_cx).expanded.contains(&fx.docs));
    assert!(!expanded, "the cancelled wake never fired");

    fx.cleanup();
}

/// Gatekeeper G2 (PR #121): an ordinary held-button mouse drag — no
/// platform drag armed, `active_drag` is None — must not set
/// `drop_hover`. Before the fix the move listeners armed the highlight
/// on any held-button move and the render sweep cleared it again on the
/// next frame, churning re-renders on splitter/selection drags across
/// the explorer.
#[gpui::test]
fn held_button_move_without_an_active_drag_does_not_highlight(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let fx = DropFixture::new("115g2");

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.set_workspace_root(fx.dir.clone(), cx)
        });
    });
    draw_frame(&app, cx);

    let center = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", fx.docs.display())),
    );
    // A left-button-held move with no platform drag behind it.
    cx.simulate_event(MouseMoveEvent {
        position: center,
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::default(),
    });
    // The state is read before any render: the sweep would clear the
    // highlight on the next frame, so only an immediate read can tell
    // "never set" from "set and swept".
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert!(
        hover.is_none(),
        "an ordinary drag must not arm the drop highlight"
    );

    // Control: the same position with a platform drag armed does
    // highlight — the G2 gate keeps the issue #115 behavior.
    cx.simulate_event(FileDropEvent::Entered {
        position: center,
        paths: ExternalPaths([fx.note()].into_iter().collect()),
    });
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert_eq!(
        hover.as_ref(),
        Some(&fx.docs),
        "the armed drag still highlights"
    );

    cx.simulate_event(FileDropEvent::Exited);
    draw_frame(&app, cx);
    fx.cleanup();
}

/// Gatekeeper G3 (PR #121): an active drag moving off a folder row onto
/// a rejected explorer area — a file row, then the empty space below
/// the tree — clears the highlight and cancels the pending auto-expand
/// wake. gpui keeps `active_drag` armed while the drag stays inside the
/// window, so the render-time sweep never fires for this case.
#[gpui::test]
fn drag_over_rejected_explorer_areas_clears_highlight_and_wake(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let fx = DropFixture::new("115g3");

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.set_workspace_root(fx.dir.clone(), cx)
        });
    });
    draw_frame(&app, cx);

    let drag = |position: Point<Pixels>| FileDropEvent::Entered {
        position,
        paths: ExternalPaths([fx.note()].into_iter().collect()),
    };

    // Hover the collapsed `docs` row: highlight + pending wake.
    let row = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", fx.docs.display())),
    );
    cx.simulate_event(drag(row));
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert_eq!(hover.as_ref(), Some(&fx.docs));

    // Move onto a file row — a rejected target inside the tree.
    let file = probe_center(
        cx,
        leak_selector(format!("file-row-{}", fx.dir.join("a.md").display())),
    );
    cx.simulate_event(drag(file));
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert!(hover.is_none(), "a file row clears the stale highlight");

    // Move onto the empty space below the tree — the pane's remaining
    // area is covered by the flex-filled tree container.
    let pane = cx.debug_bounds("explorer-pane").expect("pane probed");
    let empty = Point::new(
        px(px_f32(pane.origin.x) + px_f32(pane.size.width) / 2.0),
        px(px_f32(pane.origin.y) + px_f32(pane.size.height) - 4.0),
    );
    cx.simulate_event(drag(empty));
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert!(hover.is_none(), "the empty tree space clears the highlight");

    // Past both dwells: the cancelled wakes expanded nothing.
    cx.background_executor
        .advance_clock(EXTERNAL_DROP_EXPAND_DWELL + Duration::from_millis(200));
    cx.run_until_parked();
    draw_frame(&app, cx);
    let expanded = cx.update(|_, app_cx| app.read(app_cx).expanded.contains(&fx.docs));
    assert!(!expanded, "the cancelled wake never fired");

    // Control: re-hovering the folder row re-arms highlight and wake.
    cx.simulate_event(drag(row));
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert_eq!(
        hover.as_ref(),
        Some(&fx.docs),
        "re-hover re-arms the highlight"
    );

    cx.simulate_event(FileDropEvent::Exited);
    draw_frame(&app, cx);
    fx.cleanup();
}

// ---------------------------------------------------------------------------
// Issue #116 — internal drag-and-drop: moving tree items within the
// explorer. Internal drags ride gpui's `on_drag` machinery instead of the
// platform file-drop path: a `MouseDownEvent` on the row records the
// pending press, and a `MouseMoveEvent` past gpui's 2px
// `DRAG_THRESHOLD` (`src/elements/div.rs:51`) turns the row's `on_drag`
// listener into an `active_drag` carrying the row's `PathBuf` payload
// (`src/elements/div.rs:3095-3130`); a later `MouseUpEvent` on the
// hovered target fires its `on_drop::<PathBuf>` listener
// (`src/elements/div.rs:3027-3056`). A release over a target without a
// listener merely cancels the drag — gpui clears `active_drag` on every
// `MouseUpEvent` (`src/window.rs:6993-6997`).

/// Simulates an internal explorer drag: press the left button on the
/// source row, move past gpui's drag threshold to arm the internal drag
/// (the row's `on_drag` listener becomes the `active_drag` carrying the
/// `PathBuf` payload), move onto the target row — the held-button move
/// that arms the drop-target highlight — then release on the target,
/// the MouseUp that fires its `on_drop::<PathBuf>` listener.
fn simulate_internal_drag(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    cx.simulate_event(MouseDownEvent {
        position: from,
        button: MouseButton::Left,
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    });
    // Past `DRAG_THRESHOLD` (2px) the pending mouse down turns into the
    // internal drag; the offset stays small so the arming move reads as
    // the start of a drag, not a jump.
    let armed = Point::new(px(px_f32(from.x) + 4.0), px(px_f32(from.y) + 1.0));
    cx.simulate_event(MouseMoveEvent {
        position: armed,
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::default(),
    });
    // Hover the drop target while the drag is in flight.
    cx.simulate_event(MouseMoveEvent {
        position: to,
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::default(),
    });
    // Release on the target: the MouseUp dispatches the drop.
    cx.simulate_event(MouseUpEvent {
        position: to,
        button: MouseButton::Left,
        modifiers: Modifiers::default(),
        click_count: 1,
    });
}

/// Issue #116 (acceptance 1): dragging a file row onto a folder row
/// moves the file on disk — the old path is gone, the content lands in
/// the folder, the rescan lists it there, and the toast reports the
/// move. The drag must not degenerate into a click: no document opens.
#[gpui::test]
fn dragging_a_file_row_onto_a_folder_row_moves_it(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws116-file");
    fs::create_dir_all(dir.join("docs")).unwrap();
    fs::write(dir.join("docs/keep.md"), "# keep\n").unwrap();
    fs::write(dir.join("a.md"), "# a\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    draw_frame(&app, cx);

    let from = probe_center(
        cx,
        leak_selector(format!("file-row-{}", dir.join("a.md").display())),
    );
    let to = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", dir.join("docs").display())),
    );
    simulate_internal_drag(cx, from, to);
    draw_frame(&app, cx);

    // The file moved: gone from its old home, content intact in `docs`.
    assert!(!dir.join("a.md").exists(), "the source is gone");
    assert_eq!(fs::read_to_string(dir.join("docs/a.md")).unwrap(), "# a\n");

    // The rescan lists it inside the `docs` node (sorted by name).
    let listed: Vec<String> = cx.update(|_, app_cx| {
        app.read(app_cx)
            .tree
            .as_ref()
            .expect("tree rescanned")
            .subdirs
            .iter()
            .find(|node| node.path == dir.join("docs"))
            .expect("the docs node")
            .files
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    });
    assert_eq!(listed, vec!["a.md".to_string(), "keep.md".to_string()]);

    // The shared toast reports the move, and the drag highlight cleared.
    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    assert_eq!(toast.as_deref(), Some("moved a.md into docs"));
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert!(hover.is_none(), "the highlight cleared on drop");
    // The drag suppressed the row's click — nothing opened.
    let opened = cx.update(|_, app_cx| app.read(app_cx).document.is_some());
    assert!(!opened, "a drag must not degenerate into a click");

    fs::remove_dir_all(&dir).ok();
}

/// Issue #116 (acceptance 1): dragging a folder row onto another folder
/// row moves the whole subtree on disk and the rescan re-parents it.
#[gpui::test]
fn dragging_a_folder_row_moves_the_whole_subtree(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws116-dir");
    fs::create_dir_all(dir.join("docs/nested")).unwrap();
    fs::write(dir.join("docs/nested/deep.md"), "# deep\n").unwrap();
    fs::create_dir_all(dir.join("archive")).unwrap();
    fs::write(dir.join("archive/z.md"), "# z\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    draw_frame(&app, cx);

    let from = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", dir.join("docs").display())),
    );
    let to = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", dir.join("archive").display())),
    );
    simulate_internal_drag(cx, from, to);
    draw_frame(&app, cx);

    // The subtree moved under `archive`, intact.
    assert!(!dir.join("docs").exists(), "the old folder is gone");
    assert_eq!(
        fs::read_to_string(dir.join("archive/docs/nested/deep.md")).unwrap(),
        "# deep\n"
    );
    assert_eq!(
        fs::read_to_string(dir.join("archive/z.md")).unwrap(),
        "# z\n"
    );

    // The rescan re-parents: `docs` now sits inside `archive`.
    let (root_subdirs, archive_subdirs): (Vec<String>, Vec<String>) = cx.update(|_, app_cx| {
        let tree = app.read(app_cx).tree.as_ref().expect("tree").clone();
        let names = |nodes: &Vec<crate::workspace::DirNode>| {
            nodes
                .iter()
                .map(|n| n.name.clone())
                .collect::<Vec<String>>()
        };
        (
            names(&tree.subdirs),
            names(
                &tree
                    .subdirs
                    .iter()
                    .find(|n| n.name == "archive")
                    .expect("the archive node")
                    .subdirs,
            ),
        )
    });
    assert_eq!(root_subdirs, vec!["archive".to_string()]);
    assert_eq!(archive_subdirs, vec!["docs".to_string()]);

    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    assert_eq!(toast.as_deref(), Some("moved docs into archive"));

    fs::remove_dir_all(&dir).ok();
}

/// Issue #116 (acceptance 2): dropping an item onto its own parent —
/// the header represents the root — is a silent no-op: the disk is
/// untouched and no toast fires.
#[gpui::test]
fn dropping_an_item_on_its_own_parent_is_a_silent_noop(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws116-noop");
    fs::create_dir_all(dir.join("docs")).unwrap();
    fs::write(dir.join("docs/keep.md"), "# keep\n").unwrap();
    fs::write(dir.join("a.md"), "# a\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    draw_frame(&app, cx);

    let header = probe_center(cx, "explorer-header");

    // The file's current parent is the root (= the header).
    let from = probe_center(
        cx,
        leak_selector(format!("file-row-{}", dir.join("a.md").display())),
    );
    simulate_internal_drag(cx, from, header);
    draw_frame(&app, cx);
    assert!(dir.join("a.md").exists(), "the file stayed put");
    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    assert!(toast.is_none(), "a no-op stays silent");

    // The folder's current parent is the root too.
    let from = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", dir.join("docs").display())),
    );
    simulate_internal_drag(cx, from, header);
    draw_frame(&app, cx);
    assert!(dir.join("docs/keep.md").exists(), "the folder stayed put");
    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    assert!(toast.is_none(), "a no-op stays silent");
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert!(hover.is_none(), "the highlight cleared");

    fs::remove_dir_all(&dir).ok();
}

/// Issue #116 (acceptance 3): a name clash at the destination blocks
/// the move — a notice toast explains, and neither item is overwritten
/// or auto-renamed.
#[gpui::test]
fn a_name_clash_blocks_the_move_with_a_toast(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws116-clash");
    fs::create_dir_all(dir.join("docs")).unwrap();
    fs::write(dir.join("a.md"), "root\n").unwrap();
    fs::write(dir.join("docs/a.md"), "docs copy\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    draw_frame(&app, cx);

    let from = probe_center(
        cx,
        leak_selector(format!("file-row-{}", dir.join("a.md").display())),
    );
    let to = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", dir.join("docs").display())),
    );
    simulate_internal_drag(cx, from, to);
    draw_frame(&app, cx);

    // Both items keep their place and content; no `" (2)"` appears.
    assert_eq!(fs::read_to_string(dir.join("a.md")).unwrap(), "root\n");
    assert_eq!(
        fs::read_to_string(dir.join("docs/a.md")).unwrap(),
        "docs copy\n"
    );
    assert!(!dir.join("docs/a (2).md").exists(), "no auto-rename");

    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    assert_eq!(toast.as_deref(), Some("move blocked: a.md already exists"));
    assert!(
        cx.debug_bounds("toast-notice").is_some(),
        "the notice is painted"
    );

    fs::remove_dir_all(&dir).ok();
}

/// Issue #116 (acceptance 4): moving a folder into one of its own
/// descendants is blocked with a notice toast; the tree stays intact.
#[gpui::test]
fn moving_a_folder_into_its_descendant_is_blocked(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws116-descendant");
    fs::create_dir_all(dir.join("docs/sub")).unwrap();
    fs::write(dir.join("docs/sub/x.md"), "# x\n").unwrap();
    fs::write(dir.join("docs/a.md"), "# a\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.set_workspace_root(dir.clone(), cx);
            // Expose `docs/sub` as a drop target row.
            this.expanded.insert(dir.join("docs"));
        });
    });
    draw_frame(&app, cx);

    let from = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", dir.join("docs").display())),
    );
    // Chained joins: `join("docs/sub")` keeps a `/` mid-path on Windows,
    // which never matches the row's backslash separator form.
    let to = probe_center(
        cx,
        leak_selector(format!(
            "folder-row-{}",
            dir.join("docs").join("sub").display()
        )),
    );
    simulate_internal_drag(cx, from, to);
    draw_frame(&app, cx);

    // The tree is untouched on disk.
    assert_eq!(
        fs::read_to_string(dir.join("docs/sub/x.md")).unwrap(),
        "# x\n"
    );
    assert_eq!(fs::read_to_string(dir.join("docs/a.md")).unwrap(), "# a\n");
    assert!(!dir.join("docs/sub/docs").exists());

    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    assert_eq!(
        toast.as_deref(),
        Some("move blocked: docs contains the target")
    );

    fs::remove_dir_all(&dir).ok();
}

/// Issue #116 (acceptance 5): an open document follows the move — the
/// moved file itself remaps to its new path, and a document inside a
/// moved folder is re-rooted under the new parent. The buffer and the
/// dirty state ride along through both moves, and the document bar
/// keeps painting its dirty dot.
#[gpui::test]
fn an_open_document_follows_a_moved_file_and_stays_dirty(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws116-doc");
    fs::create_dir_all(dir.join("docs")).unwrap();
    fs::write(dir.join("docs/keep.md"), "# keep\n").unwrap();
    fs::create_dir_all(dir.join("archive")).unwrap();
    fs::write(dir.join("archive/z.md"), "# z\n").unwrap();
    fs::write(dir.join("a.md"), "# a\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    draw_frame(&app, cx);
    open_file(&app, cx, &dir.join("a.md"));
    make_dirty(&app, cx);
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("docbar-dirty-dot").is_some(),
        "the dirty dot shows before the move"
    );

    // Move the open file into `docs`.
    let from = probe_center(
        cx,
        leak_selector(format!("file-row-{}", dir.join("a.md").display())),
    );
    let to = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", dir.join("docs").display())),
    );
    simulate_internal_drag(cx, from, to);
    draw_frame(&app, cx);

    // The buffer is untouched by the move — read it outside the state
    // update (the closure may not re-borrow `cx`).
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
    // Chained joins keep the row's separator form on Windows (the read
    // below is a plain fs lookup, so its `/` form resolves the same).
    assert_eq!(
        path,
        dir.join("docs").join("a.md"),
        "the path remaps to the new home"
    );
    assert_eq!(saved, "# a\n", "the saved text is untouched");
    assert!(dirty, "the document stays dirty");
    assert_eq!(buffer, "dirty buffer", "the buffer is untouched");
    assert_eq!(
        fs::read_to_string(dir.join("docs/a.md")).unwrap(),
        "# a\n",
        "the move carries the disk content, not the buffer"
    );
    assert!(
        cx.debug_bounds("docbar-dirty-dot").is_some(),
        "the dirty dot survives the move"
    );

    // Move the folder that now holds the open document.
    let from = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", dir.join("docs").display())),
    );
    let to = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", dir.join("archive").display())),
    );
    simulate_internal_drag(cx, from, to);
    draw_frame(&app, cx);

    let buffer = editor_text(&app, cx);
    let (path, dirty) = cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        let doc = shell.document.as_ref().expect("the document survives");
        (doc.path.clone(), shell.is_dirty(app_cx))
    });
    assert_eq!(
        path,
        dir.join("archive").join("docs").join("a.md"),
        "a document inside a moved folder is re-rooted"
    );
    assert!(dirty, "still dirty after the folder move");
    assert_eq!(buffer, "dirty buffer");

    fs::remove_dir_all(&dir).ok();
}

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
fn simulate_right_click(cx: &mut VisualTestContext, at: Point<Pixels>) {
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
}

/// Right-clicks the centre of whatever `selector` currently probes —
/// the right-button companion of [`click_center`].
fn right_click_probe(cx: &mut VisualTestContext, selector: &'static str) {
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
fn pending_inline(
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
fn set_pending_input(app: &Entity<SlateApp>, cx: &mut VisualTestContext, value: &str) {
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
    draw_frame(&app, cx);

    let row = leak_selector(format!("file-row-{}", a_md.display()));
    right_click_probe(cx, row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-rename");
    draw_frame(&app, cx);

    set_pending_input(&app, cx, "b.md");
    cx.simulate_keystrokes("enter");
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
    draw_frame(&app, cx);

    let row = leak_selector(format!("file-row-{}", a_md.display()));
    right_click_probe(cx, row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-rename");
    draw_frame(&app, cx);

    // Invalid: a separator makes the name a path — rejected, input open.
    set_pending_input(&app, cx, "sub/x.md");
    cx.simulate_keystrokes("enter");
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
    draw_frame(&app, cx);

    // Delete on the file row: immediate, and no modal for a file.
    let row = leak_selector(format!("file-row-{}", note.display()));
    right_click_probe(cx, row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-delete");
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
    draw_frame(&app, cx);

    let row = leak_selector(format!("file-row-{}", md.display()));
    right_click_probe(cx, row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-delete");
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
    draw_frame(&app, cx);
    // The open document lives inside the folder about to be deleted.
    open_file(&app, cx, &inner);
    draw_frame(&app, cx);

    // Delete on the folder row raises the confirm modal.
    let row = leak_selector(format!("folder-row-{}", docs.display()));
    right_click_probe(cx, row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-delete");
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
    draw_frame(&app, cx);
    click_center(cx, "folder-delete-confirm");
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
    draw_frame(&app, cx);

    // Delete the file that is open, then open (and dirty) another.
    open_file(&app, cx, &a_md);
    draw_frame(&app, cx);
    let a_row = leak_selector(format!("file-row-{}", a_md.display()));
    right_click_probe(cx, a_row);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-delete");
    draw_frame(&app, cx);
    open_file(&app, cx, &b_md);
    make_dirty(&app, cx);
    draw_frame(&app, cx);

    // Undo now: the reopen must not silently replace the dirty b.md.
    click_center(cx, "toast-undo");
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

// ---------------------------------------------------------------------------
// Issue #126: the explorer inline search (design §5.4, decision #5) —
// the context menu's Search entry opens a filter input; typing prunes
// the tree to name matches (folders containing matches auto-expand)
// and scans Markdown contents for the "matches in files" section.
// Clicking a hit opens the file and moves the caret to the line.
// Escape closes the filter and restores the pre-search expansion.
// ---------------------------------------------------------------------------

/// The shared issue #126 fixture: `spec.md` (name + content match),
/// `other.md` (no match), and `docs/inner-spec.md` (a name match
/// inside a folder that starts collapsed, plus a content match).
fn seed_search_workspace(dir: &Path) {
    fs::create_dir_all(dir.join("docs")).unwrap();
    fs::write(dir.join("spec.md"), "alpha\nspec beta\n").unwrap();
    fs::write(dir.join("other.md"), "gamma\n").unwrap();
    fs::write(dir.join("docs/inner-spec.md"), "delta\nspec inside\n").unwrap();
}

/// Sets the workspace root through the shell's real entry point.
fn set_root(app: &Entity<SlateApp>, cx: &mut VisualTestContext, dir: &Path) {
    cx.update(|_, app_cx| {
        let target = dir.to_path_buf();
        app.update(app_cx, |this, cx| this.set_workspace_root(target, cx));
    });
}

/// Opens the search through the real context-menu path: right-click
/// `row_selector`, then click the Search entry. The menu's Search
/// scope is the clicked folder (file rows act on their parent).
fn open_search_via_menu(
    app: &Entity<SlateApp>,
    cx: &mut VisualTestContext,
    row_selector: &'static str,
) {
    right_click_probe(cx, row_selector);
    draw_frame(app, cx);
    click_center(cx, "context-menu-search");
    draw_frame(app, cx);
}

/// Advances past the scan debounce and lets the wake land.
fn settle_search_scan(cx: &mut VisualTestContext) {
    cx.background_executor
        .advance_clock(SEARCH_SCAN_DEBOUNCE + Duration::from_millis(50));
    cx.run_until_parked();
}

/// The Search entry opens the filter row scoped to the clicked folder,
/// with the pre-search expansion snapshot captured (only the root
/// starts expanded — issue #7) and an empty query.
#[gpui::test]
fn search_entry_opens_the_filter_scoped_to_the_clicked_folder(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(SlateApp::new);
    let dir = unique_temp_dir("ws126-open");
    seed_search_workspace(&dir);
    set_root(&app, cx, &dir);
    draw_frame(&app, cx);

    let docs = leak_selector(format!("folder-row-{}", dir.join("docs").display()));
    right_click_probe(cx, docs);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-search");
    draw_frame(&app, cx);

    assert!(
        cx.debug_bounds("explorer-search-input-row").is_some(),
        "the filter row opened"
    );
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        let search = shell.explorer_search.as_ref().expect("search is open");
        assert_eq!(
            search.scope,
            dir.join("docs"),
            "the clicked folder scopes it"
        );
        assert_eq!(
            search.expanded_snapshot.len(),
            1,
            "the snapshot is captured"
        );
        assert!(search.expanded_snapshot.contains(&dir));
        assert!(search.query.is_empty());
        assert!(search.hits.is_empty());
        assert!(!search.scanning);
    });

    fs::remove_dir_all(&dir).ok();
}

/// Typing prunes the tree to name matches — the folder holding a name
/// match auto-expands over the snapshot — and the debounced content
/// scan lists one hit per matching line, subdirectory files before the
/// root's own (display order), capped per file and in total.
#[gpui::test]
fn search_filter_prunes_the_tree_and_scans_file_contents(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(SlateApp::new);
    let dir = unique_temp_dir("ws126-filter");
    seed_search_workspace(&dir);
    set_root(&app, cx, &dir);
    draw_frame(&app, cx);

    // Right-clicking a file row scopes Search to its parent folder —
    // here the workspace root, so the whole tree is in scope.
    let spec_row = leak_selector(format!("file-row-{}", dir.join("spec.md").display()));
    open_search_via_menu(&app, cx, spec_row);
    assert!(
        cx.debug_bounds("explorer-search-input-row").is_some(),
        "the filter row opened"
    );
    cx.update(|_, app_cx| {
        assert_eq!(
            app.read(app_cx).explorer_search.as_ref().unwrap().scope,
            dir,
            "a file row's Search scopes to its parent folder"
        );
    });

    // Typing prunes the tree: name matches stay, everything else goes,
    // and the folder holding a name match auto-expands. While the scan
    // debounces, the section shows its loading row.
    cx.simulate_input("spec");
    draw_frame(&app, cx);
    let inner_row = leak_selector(format!(
        "file-row-{}",
        dir.join("docs").join("inner-spec.md").display()
    ));
    let other_row = leak_selector(format!("file-row-{}", dir.join("other.md").display()));
    let spec_file_row = leak_selector(format!("file-row-{}", dir.join("spec.md").display()));
    assert!(cx.debug_bounds(spec_file_row).is_some(), "spec.md stays");
    assert!(cx.debug_bounds(other_row).is_none(), "other.md is pruned");
    assert!(
        cx.debug_bounds(inner_row).is_some(),
        "the folder holding a name match auto-expands"
    );
    assert!(cx.debug_bounds("search-matches-header").is_some());
    assert!(cx.debug_bounds("search-scan-loading").is_some());

    // Past the debounce the content scan lands.
    settle_search_scan(cx);
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("search-matches-header").is_some(),
        "the section header shows"
    );
    let hit0 = leak_selector("search-hit-0".to_string());
    let hit1 = leak_selector("search-hit-1".to_string());
    let hit2 = leak_selector("search-hit-2".to_string());
    assert!(cx.debug_bounds(hit0).is_some(), "the first hit renders");
    assert!(cx.debug_bounds(hit1).is_some(), "the second hit renders");
    assert!(cx.debug_bounds(hit2).is_none(), "exactly two hits here");
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        let search = shell.explorer_search.as_ref().unwrap();
        assert!(!search.scanning, "the scan settled");
        assert_eq!(search.hits.len(), 2);
        // Subdirectory files come first — the tree's display order.
        assert_eq!(search.hits[0].path, dir.join("docs").join("inner-spec.md"));
        assert_eq!(search.hits[0].line, 2);
        assert_eq!(search.hits[0].context, "spec inside");
        assert_eq!(search.hits[1].path, dir.join("spec.md"));
        assert_eq!(search.hits[1].line, 2);
        assert_eq!(search.hits[1].context, "spec beta");
        // The auto-expansion covers the snapshot, never replaces it.
        assert!(shell.expanded.contains(&dir.join("docs")));
        assert!(shell.expanded.contains(&dir));
    });

    fs::remove_dir_all(&dir).ok();
}

/// Clearing the filter query restores the pre-search expansion
/// snapshot verbatim (issue #126: "clearing the query ... restores
/// the original tree and expansion state"): the auto-expanded folder
/// collapses again, the unfiltered tree renders over the user's
/// chevrons, and the matches section goes idle.
#[gpui::test]
fn clearing_the_filter_restores_the_expansion_snapshot(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(SlateApp::new);
    let dir = unique_temp_dir("ws126-clear");
    seed_search_workspace(&dir);
    set_root(&app, cx, &dir);
    draw_frame(&app, cx);

    // Right-clicking a file row scopes Search to its parent folder —
    // here the workspace root, so the whole tree is in scope.
    let spec_row = leak_selector(format!("file-row-{}", dir.join("spec.md").display()));
    open_search_via_menu(&app, cx, spec_row);

    // Typing prunes the tree; the folder holding a name match
    // auto-expands over the snapshot (only the root starts expanded).
    cx.simulate_input("spec");
    settle_search_scan(cx);
    draw_frame(&app, cx);
    let inner_row = leak_selector(format!(
        "file-row-{}",
        dir.join("docs").join("inner-spec.md").display()
    ));
    assert!(
        cx.debug_bounds(inner_row).is_some(),
        "the auto-expanded folder shows its match"
    );
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert!(
            shell.expanded.contains(&dir.join("docs")),
            "the auto-expansion is live"
        );
    });

    // Clearing the query through the real keystroke path.
    cx.simulate_keystrokes("backspace backspace backspace backspace");
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        let search = shell.explorer_search.as_ref().expect("search stays open");
        assert!(search.query.is_empty(), "the filter is cleared");
        assert!(search.hits.is_empty(), "the stale hits are cleared");
        assert!(!search.scanning);
        // The expansion state is the pre-search snapshot verbatim:
        // only the root — the auto-expanded folder collapsed.
        assert_eq!(shell.expanded.len(), 1, "the snapshot is restored");
        assert!(shell.expanded.contains(&dir));
        assert!(!shell.expanded.contains(&dir.join("docs")));
    });
    draw_frame(&app, cx);
    let other_row = leak_selector(format!("file-row-{}", dir.join("other.md").display()));
    assert!(
        cx.debug_bounds(inner_row).is_none(),
        "the collapsed folder hides its children"
    );
    assert!(
        cx.debug_bounds(other_row).is_some(),
        "the unfiltered tree is back"
    );
    assert!(
        cx.debug_bounds("explorer-search-section-idle").is_some(),
        "the matches section goes idle"
    );

    fs::remove_dir_all(&dir).ok();
}

/// Clicking a hit opens its file and moves the editor caret to the
/// matching line; a hit opened from Full Rendered switches to Split
/// Edit first so the caret is on screen. The search stays open for
/// further hits.
#[gpui::test]
fn search_hit_opens_the_file_and_moves_the_caret(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(SlateApp::new);
    let dir = unique_temp_dir("ws126-hit");
    seed_search_workspace(&dir);
    set_root(&app, cx, &dir);
    draw_frame(&app, cx);

    let spec_row = leak_selector(format!("file-row-{}", dir.join("spec.md").display()));
    open_search_via_menu(&app, cx, spec_row);
    cx.simulate_input("spec");
    draw_frame(&app, cx);
    settle_search_scan(cx);
    draw_frame(&app, cx);

    // Start in Full Rendered — the editor caret is not on screen there.
    cx.dispatch_action(ModeRendered);
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        assert_eq!(app.read(app_cx).mode, ViewMode::FullRendered);
    });

    // The second hit is `spec.md:2` (subdirectory files come first).
    let hit1 = leak_selector("search-hit-1".to_string());
    click_center(cx, hit1);
    draw_frame(&app, cx);

    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert_eq!(
            shell.document.as_ref().map(|d| d.path.clone()),
            Some(dir.join("spec.md")),
            "the hit's file is open"
        );
        assert_eq!(
            shell.mode,
            ViewMode::SplitEdit,
            "Split Edit shows the caret"
        );
        assert_eq!(
            shell.editor_state.read(app_cx).cursor_position().line,
            1,
            "the caret sits on the 1-based line 2 (0-based)"
        );
        assert!(shell.pending_line.is_none(), "the queue is consumed");
        assert!(
            shell.explorer_search.is_some(),
            "the search stays open for further hits"
        );
    });

    fs::remove_dir_all(&dir).ok();
}

/// Escape closes the search: the filter row is gone, the expansion set
/// is back to the pre-search snapshot (the auto-expanded folder
/// collapses), and the pending scan wake is dropped.
#[gpui::test]
fn escape_closes_the_search_and_restores_the_expansion(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(SlateApp::new);
    let dir = unique_temp_dir("ws126-escape");
    seed_search_workspace(&dir);
    set_root(&app, cx, &dir);
    draw_frame(&app, cx);

    let spec_row = leak_selector(format!("file-row-{}", dir.join("spec.md").display()));
    open_search_via_menu(&app, cx, spec_row);
    cx.simulate_input("spec");
    draw_frame(&app, cx);
    settle_search_scan(cx);
    draw_frame(&app, cx);

    let inner_row = leak_selector(format!(
        "file-row-{}",
        dir.join("docs").join("inner-spec.md").display()
    ));
    assert!(
        cx.debug_bounds(inner_row).is_some(),
        "the folder is auto-expanded during the search"
    );

    cx.simulate_keystrokes("escape");
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("explorer-search-input-row").is_none(),
        "the filter row closed"
    );
    assert!(
        cx.debug_bounds(inner_row).is_none(),
        "the auto-expanded folder collapsed again"
    );
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert!(shell.explorer_search.is_none(), "the search state is gone");
        assert!(shell.search_scan_task.is_none(), "the wake is dropped");
        assert_eq!(shell.expanded.len(), 1, "the snapshot is restored");
        assert!(shell.expanded.contains(&dir));
        assert!(!shell.expanded.contains(&dir.join("docs")));
    });

    fs::remove_dir_all(&dir).ok();
}

/// A workspace switch cannot leave the search behind — its scope and
/// filter target the old workspace's paths.
#[gpui::test]
fn workspace_switch_closes_the_search(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(SlateApp::new);
    let dir = unique_temp_dir("ws126-switch-a");
    seed_search_workspace(&dir);
    let dir_b = unique_temp_dir("ws126-switch-b");
    fs::create_dir_all(&dir_b).unwrap();
    fs::write(dir_b.join("other.md"), "gamma\n").unwrap();
    set_root(&app, cx, &dir);
    draw_frame(&app, cx);

    let spec_row = leak_selector(format!("file-row-{}", dir.join("spec.md").display()));
    open_search_via_menu(&app, cx, spec_row);
    assert!(
        cx.debug_bounds("explorer-search-input-row").is_some(),
        "the search is open in the first workspace"
    );

    set_root(&app, cx, &dir_b);
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("explorer-search-input-row").is_none(),
        "the filter row closed with the old workspace"
    );
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert!(shell.explorer_search.is_none());
        assert!(shell.search_scan_task.is_none());
    });

    fs::remove_dir_all(&dir).ok();
    fs::remove_dir_all(&dir_b).ok();
}

/// A query that matches nothing in any file name or content reports
/// "no matches" — the pruned tree is empty and the section says so
/// instead of rendering a bare header.
#[gpui::test]
fn search_query_without_matches_reports_no_matches(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(SlateApp::new);
    let dir = unique_temp_dir("ws126-empty");
    seed_search_workspace(&dir);
    set_root(&app, cx, &dir);
    draw_frame(&app, cx);

    let spec_row = leak_selector(format!("file-row-{}", dir.join("spec.md").display()));
    open_search_via_menu(&app, cx, spec_row);
    cx.simulate_input("zzz");
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("search-scan-loading").is_some(),
        "the scan debounces like any other query"
    );

    settle_search_scan(cx);
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("search-no-matches").is_some(),
        "the section reports the empty result"
    );
    assert!(cx.debug_bounds("search-hit-0").is_none());
    let spec_file_row = leak_selector(format!("file-row-{}", dir.join("spec.md").display()));
    assert!(
        cx.debug_bounds(spec_file_row).is_none(),
        "every tree row is pruned"
    );

    fs::remove_dir_all(&dir).ok();
}
// ----- Issue #134: the PDF export popover (design §5.4) -------------------

/// The PDF popover's (open, in-flight export, options) snapshot —
/// mirrors `file_menu_state`.
fn pdf_menu_state(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> (bool, bool, PdfOptions) {
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        (shell.pdf_menu_open, shell.pdf_exporting, shell.pdf_options)
    })
}

/// Issue #134: the `PDF ▾` button opens the popover — header, all
/// three chip groups, the save button, and the caption render
/// (probe-backed) — and every documented dismissal path works: the
/// button again (the issue-#92 toggle contract), Escape
/// (`CancelMenu`), and the outside-click catcher (the File
/// dropdown's pattern).
#[gpui::test]
fn pdf_menu_opens_toggles_and_dismisses(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md("pdf134.md", "# PDF export\n");
    open_file(&app, cx, &file);
    draw_frame(&app, cx);

    click_probe(cx, "pdf-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(pdf_menu_state(&app, cx).0, "the button opens the popover");
    for selector in [
        "pdf-menu-panel",
        "pdf-menu-header",
        "pdf-menu-title",
        "pdf-menu-file",
        "pdf-menu-theme-group",
        "pdf-menu-paper-group",
        "pdf-menu-margins-group",
        "pdf-chip-theme-light",
        "pdf-chip-theme-active",
        "pdf-chip-paper-a4",
        "pdf-chip-paper-letter",
        "pdf-chip-margins-narrow",
        "pdf-chip-margins-normal",
        "pdf-chip-margins-wide",
        "pdf-save-button",
        "pdf-menu-caption",
    ] {
        assert!(cx.debug_bounds(selector).is_some(), "{selector} renders");
    }

    // The button again closes it. While the popover is open the
    // catcher covers the button, so the click reaches the catcher —
    // the toggle branch keeps the state machine correct either way.
    click_probe(cx, "pdf-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(!pdf_menu_state(&app, cx).0, "the button toggles it closed");
    assert!(
        cx.debug_bounds("pdf-menu-panel").is_none(),
        "the panel is gone"
    );

    // Escape dismisses (the CancelMenu binding) — reopen first.
    click_probe(cx, "pdf-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(pdf_menu_state(&app, cx).0, "reopened");
    cx.dispatch_action(CancelMenu);
    draw_frame(&app, cx);
    assert!(!pdf_menu_state(&app, cx).0, "Escape closes the popover");

    // Reopen, then click the far corner — outside the panel — and
    // the full-window catcher dismisses.
    click_probe(cx, "pdf-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(pdf_menu_state(&app, cx).0, "reopened again");
    let size = cx.update(|window, _| window.bounds().size);
    cx.simulate_click(
        Point::new(px(px_f32(size.width) - 24.), px(px_f32(size.height) - 24.)),
        Modifiers::none(),
    );
    draw_frame(&app, cx);
    assert!(!pdf_menu_state(&app, cx).0, "outside click closes");

    cleanup_temp_md(&file);
}

/// Issue #134: clicking an option chip updates the options in memory
/// and persists them to `<config>/ui-state.toml` (the best-effort
/// `set_reading_width` contract), and the popover stays open for the
/// next chip — the occluded panel's hitbox (the theme picker's G1
/// fix). Clicking the selected chip again is a no-op.
#[gpui::test]
fn pdf_menu_chips_update_and_persist(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md("pdf134-chips.md", "# PDF export\n");
    open_file(&app, cx, &file);
    draw_frame(&app, cx);

    click_probe(cx, "pdf-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    let (_, _, defaults) = pdf_menu_state(&app, cx);
    assert_eq!(defaults, PdfOptions::default(), "the design defaults load");

    click_probe(cx, "pdf-chip-theme-active");
    cx.run_until_parked();
    draw_frame(&app, cx);
    let (open, _, options) = pdf_menu_state(&app, cx);
    assert!(open, "a chip click keeps the popover open");
    assert_eq!(options.theme, PdfTheme::ActiveTheme);

    click_probe(cx, "pdf-chip-paper-letter");
    cx.run_until_parked();
    click_probe(cx, "pdf-chip-margins-wide");
    cx.run_until_parked();
    draw_frame(&app, cx);
    let (_, _, options) = pdf_menu_state(&app, cx);
    assert_eq!(options.paper, PaperSize::Letter);
    assert_eq!(options.margins, PdfMargins::Wide);
    assert_eq!(
        options.theme,
        PdfTheme::ActiveTheme,
        "later chips keep earlier ones"
    );

    // The change persisted to the isolated config dir's ui-state.toml.
    let dir = recent::config_dir().expect("config dir override");
    let saved = UiState::load(&dir).expect("the chip change persisted");
    assert_eq!(saved.pdf, options);

    // A click on the already-selected chip changes nothing.
    click_probe(cx, "pdf-chip-paper-letter");
    cx.run_until_parked();
    draw_frame(&app, cx);
    let (_, _, options) = pdf_menu_state(&app, cx);
    assert_eq!(options, saved.pdf);

    cleanup_temp_md(&file);
}

/// Issue #134 (design §5.4): the popover and the File dropdown /
/// theme picker are mutually exclusive — opening one closes the
/// other, in both directions (the explicit-close contract the File
/// dropdown documents, not just the click catchers). The
/// File ▸ Export PDF… row routes to the same popover.
#[gpui::test]
fn pdf_menu_is_mutually_exclusive_with_other_menus(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md("pdf134-exclusive.md", "# PDF export\n");
    open_file(&app, cx, &file);
    draw_frame(&app, cx);

    // File dropdown → popover: the dropdown closes.
    click_probe(cx, "file-menu-trigger");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(file_menu_state(&app, cx).0, "the dropdown opened");
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, cx| shell.open_pdf_menu(cx));
    });
    draw_frame(&app, cx);
    assert!(pdf_menu_state(&app, cx).0, "the popover opened");
    assert!(
        !file_menu_state(&app, cx).0,
        "opening it closed the dropdown"
    );

    // Popover → File dropdown: the popover closes.
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, cx| shell.open_file_menu(cx));
    });
    draw_frame(&app, cx);
    assert!(file_menu_state(&app, cx).0, "the dropdown reopened");
    assert!(
        !pdf_menu_state(&app, cx).0,
        "reopening it closed the popover"
    );

    // Theme picker: opening it closes the popover, both directions.
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, cx| shell.open_pdf_menu(cx));
    });
    assert!(pdf_menu_state(&app, cx).0, "the popover reopened");
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, cx| shell.open_theme_menu(cx));
    });
    draw_frame(&app, cx);
    assert!(
        cx.update(|_, app_cx| app.read(app_cx).theme_menu.is_some()),
        "the theme picker opened"
    );
    assert!(
        !pdf_menu_state(&app, cx).0,
        "opening the picker closed the popover"
    );

    // The File ▸ Export PDF… row opens the popover and closes the
    // dropdown (decision #2 option C — the row is the shortcut's twin).
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, cx| shell.close_theme_menu(cx));
    });
    click_probe(cx, "file-menu-trigger");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(file_menu_state(&app, cx).0, "the dropdown opened");
    click_probe(cx, "file-menu-export-pdf");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(pdf_menu_state(&app, cx).0, "the row opens the popover");
    assert!(!file_menu_state(&app, cx).0, "and closes the dropdown");

    cleanup_temp_md(&file);
}

/// Issue #134: without a document every entry point is disabled —
/// the `PDF ▾` button renders (probe-backed) with no click handler,
/// the File ▸ Export PDF… row renders disabled like Save/Close, and
/// ⇧⌘E is a no-op.
#[gpui::test]
fn pdf_entry_points_disabled_without_document(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);

    // The button still renders — muted, no handler.
    assert!(
        cx.debug_bounds("pdf-button").is_some(),
        "the button renders"
    );
    click_probe(cx, "pdf-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(!pdf_menu_state(&app, cx).0, "clicking it does nothing");

    // The File dropdown's row renders disabled — the click passes
    // through to the catcher, which dismisses the dropdown.
    click_probe(cx, "file-menu-trigger");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("file-menu-export-pdf").is_some(),
        "the disabled row still renders"
    );
    click_probe(cx, "file-menu-export-pdf");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(!pdf_menu_state(&app, cx).0, "the disabled row does nothing");

    // The shortcut is a no-op.
    cx.dispatch_action(ExportPdf);
    draw_frame(&app, cx);
    assert!(
        !pdf_menu_state(&app, cx).0,
        "⇧⌘E is a no-op without a document"
    );
}

/// Issue #134 seam, re-pinned by issue #135: a `Save PDF…` click opens
/// the save dialog (the in-flight state rises with it), the ⇧⌘E action
/// still toggles the popover, and the worker's landing resets the state
/// and raises the toast. The headless TestPlatform *queues*
/// `prompt_for_new_path` for a manual answer, so the test answers it
/// with a cancel through `simulate_new_path_selection` — exercising
/// the real cancel branch: no in-flight residue, no toast, popover
/// untouched. The success landing is driven directly through
/// `complete_pdf_export` — the same code path the background worker
/// takes.
#[gpui::test]
fn export_pdf_seam_opens_the_dialog_and_lands_through_toasts(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md("pdf135-export.md", "# PDF export\n");
    open_file(&app, cx, &file);
    draw_frame(&app, cx);

    click_probe(cx, "pdf-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    click_probe(cx, "pdf-save-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    // The headless TestPlatform queues the save dialog instead of
    // answering it: while the dialog is pending, the in-flight state
    // must be up (the button renders `Exporting…` behind it).
    let (_, pending_exporting, _) = pdf_menu_state(&app, cx);
    assert!(
        pending_exporting,
        "the in-flight state covers the pending dialog"
    );

    // Answer the dialog with a cancel — the real auto-cancel branch.
    cx.simulate_new_path_selection(|_| None);
    cx.run_until_parked();
    draw_frame(&app, cx);
    let (open, exporting, _) = pdf_menu_state(&app, cx);
    assert!(open, "the popover stays open through the dialog");
    assert!(
        !exporting,
        "the cancelled dialog leaves no in-flight residue"
    );
    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    assert!(toast.is_none(), "a cancelled dialog raises no toast");

    // The shortcut still toggles the popover shut.
    cx.dispatch_action(ExportPdf);
    draw_frame(&app, cx);
    assert!(!pdf_menu_state(&app, cx).0, "⇧⌘E toggles it shut");

    // The worker's success landing: the in-flight state resets and the
    // dark success pill renders with its reveal link.
    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.complete_pdf_export(
                PathBuf::from("/tmp/pdf135-export.pdf"),
                Ok(crate::pdf_export::PdfExport {
                    bytes: Vec::new(),
                    pages: 3,
                }),
                cx,
            );
        });
    });
    draw_frame(&app, cx);
    assert!(!pdf_menu_state(&app, cx).1, "the landing resets the state");
    assert!(
        cx.debug_bounds("toast-show-in-folder").is_some(),
        "the reveal link rendered"
    );

    cleanup_temp_md(&file);
}

/// Issue #135: the toast contract itself — the success pill's exact
/// message (with the singular `(1 page)` form), its reveal action and
/// green mark with the 5s window armed; the error pill's persistent
/// (no wake armed) red-marked dismiss action; and the `Dismiss` link
/// clearing the toast on click.
#[gpui::test]
fn pdf_export_toasts_match_the_mockup_contract(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));

    // Success: message, action, mark, armed dismiss wake.
    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.show_pdf_exported_toast(Path::new("/tmp/out/architecture.pdf"), 3, cx);
        });
    });
    let (message, action, mark, task) = cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        (
            shell.toast.as_ref().map(|notice| notice.message.clone()),
            shell
                .toast
                .as_ref()
                .and_then(|notice| notice.action.clone()),
            shell.toast.as_ref().and_then(|notice| notice.mark),
            shell.toast_task.is_some(),
        )
    });
    assert_eq!(
        message.as_deref(),
        Some("Exported architecture.pdf (3 pages)")
    );
    assert_eq!(
        action,
        Some(ToastAction::ShowInFolder(PathBuf::from(
            "/tmp/out/architecture.pdf"
        )))
    );
    assert_eq!(mark, Some(ToastMark::Success));
    assert!(task, "the 5s dismiss window is armed");

    // The singular page form.
    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.show_pdf_exported_toast(Path::new("/tmp/out/one.pdf"), 1, cx);
        });
    });
    let message = cx.update(|_, app_cx| {
        app.read(app_cx)
            .toast
            .as_ref()
            .map(|notice| notice.message.clone())
    });
    assert_eq!(message.as_deref(), Some("Exported one.pdf (1 page)"));

    // Error: persistent — no wake armed — red mark, dismiss action.
    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.show_pdf_error_toast("render engine exploded", cx);
        });
    });
    let (message, action, mark, task) = cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        (
            shell.toast.as_ref().map(|notice| notice.message.clone()),
            shell
                .toast
                .as_ref()
                .and_then(|notice| notice.action.clone()),
            shell.toast.as_ref().and_then(|notice| notice.mark),
            shell.toast_task.is_some(),
        )
    });
    assert_eq!(
        message.as_deref(),
        Some("PDF export failed: render engine exploded")
    );
    assert_eq!(action, Some(ToastAction::Dismiss));
    assert_eq!(mark, Some(ToastMark::Error));
    assert!(!task, "the error toast stays until dismissed");

    // The Dismiss link renders and clears the toast.
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("toast-dismiss").is_some(),
        "the dismiss link rendered"
    );
    click_probe(cx, "toast-dismiss");
    cx.run_until_parked();
    draw_frame(&app, cx);
    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    assert!(toast.is_none(), "Dismiss clears the toast");
    assert!(
        cx.debug_bounds("toast-dismiss").is_none(),
        "the pill leaves the frame"
    );
}

// ── Issue #132: themed figure card background (design §5.2) ─────────

/// Issue #132: the figure card survives a Light→Dark flip — the card
/// background follows `Palette.bg` (`0xffffff` light, `0x1a1c22`
/// dark), so the dark card is seamless with the page and no white
/// flash appears. The test platform records bounds, not colors; the
/// color contract itself is pinned by the
/// `figure_card_background_contract` unit test in
/// `markdown_render/palette.rs`. This headless test proves the card
/// re-renders through the flipped render cache (issue #131 re-keys
/// it) with the same `figure-card` probe and an intact reading-width
/// cap — the #95/#97 geometry mechanics unchanged across the flip.
#[gpui::test]
fn figure_card_survives_dark_variant_flip(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let source = wide_math_source();
    let file = write_temp_md("dark132.md", &format!("$${source}$$\n"));

    open_file(&app, cx, &file);
    cx.dispatch_action(ModeRendered);
    cx.run_until_parked();
    let png = settle_math_png(&app, cx, &source);
    let (iw, ih) = png_size(&png);
    assert!(
        iw > 700,
        "test needs a wide engine PNG to exercise the cap, got {iw}x{ih}"
    );
    draw_until_figure_painted(&app, cx);

    let before = cx.debug_bounds("figure-card").expect("card renders light");
    assert!(
        px_f32(before.size.height) > CARD_PADDING_PX,
        "the light card must be painted, got {:?}",
        before.size
    );
    assert!(
        px_f32(before.size.width) <= 961.0,
        "the light card stays within the 960px column, got {:?}",
        before.size
    );

    // The flip re-keys the render cache (issue #131): the card goes
    // back to pending, the dark PNG renders, and the card must come
    // back within the same cap — seamless dark face, no geometry
    // drift, no white flash.
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.set_variant(VariantKind::Dark, shell_cx)
        });
    });
    let dark_png = settle_math_png(&app, cx, &source);
    assert_ne!(
        dark_png, png,
        "the flip must re-key the render cache (issue #131)"
    );
    assert_eq!(
        png_size(&dark_png),
        (iw, ih),
        "the theme follows the ink, not the layout"
    );
    draw_until_figure_painted(&app, cx);

    let after = cx.debug_bounds("figure-card").expect("card renders dark");
    assert!(
        (px_f32(after.size.height) - px_f32(before.size.height)).abs() <= 3.0,
        "the variant flip must not change the card geometry: {:?} → {:?}",
        before.size,
        after.size
    );
    assert!(
        px_f32(after.size.width) <= 961.0,
        "the reading-width cap survives the flip, got {:?}",
        after.size
    );
    cx.update(|_, app_cx| {
        assert!(
            editor_theme::active_variant(app_cx) == VariantKind::Dark,
            "the flip actually happened"
        );
    });

    cleanup_temp_md(&file);
}

// ── Issue #133: theme-following zoom viewer (design §5.3) ───────────

/// Issue #133: the zoom viewer carries no theme state — a variant flip
/// while it is closed makes the next open render in the new theme: the
/// modal body paints the live `Palette.bg` (the `preview_palette`
/// snapshot refreshed every frame) and the scrim is chosen from the
/// active variant. The color contracts themselves are pinned by
/// `zoom_backdrop_follows_the_active_variant` and
/// `zoom_body_canvas_matches_the_inline_figure_card` in `app/tests.rs`;
/// this headless test proves the reopen through the real click path
/// works after the flip — the render cache re-keyed (#131), the dark
/// PNG settled — with the modal geometry unchanged (#98).
#[gpui::test]
fn zoom_viewer_reopens_in_the_new_theme(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md("zoom133.md", &format!("```plantuml\n{ZOOM_SRC}\n```\n"));
    open_file(&app, cx, &file);
    cx.dispatch_action(ModeRendered);
    settle_plantuml_png(&app, cx, ZOOM_SRC);

    let click_block = |app: &Entity<SlateApp>, cx: &mut VisualTestContext| {
        cx.update(|window, app_cx| {
            app.update(app_cx, |shell, shell_cx| {
                shell.on_block_click(0, window, shell_cx)
            })
        });
        draw_frame(&app, cx);
    };

    click_block(&app, cx);
    assert!(viewer_open(&app, cx), "the light open works");
    let modal_light = cx.debug_bounds("zoom-modal").expect("modal probed light");
    let body_light = cx
        .debug_bounds("zoom-modal-body")
        .expect("body probed light");

    // Close through the ✕ path, then flip the theme while closed.
    cx.update(|_, app_cx| app.update(app_cx, |shell, shell_cx| shell.close_zoom_viewer(shell_cx)));
    draw_frame(&app, cx);
    assert!(!viewer_open(&app, cx), "the close path works");
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.set_variant(VariantKind::Dark, shell_cx)
        })
    });
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        assert!(
            editor_theme::active_variant(app_cx) == VariantKind::Dark,
            "the flip actually happened"
        );
    });

    // The flip re-keys the render cache (#131): settle the dark PNG,
    // then reopen through the same click path.
    settle_plantuml_png(&app, cx, ZOOM_SRC);
    click_block(&app, cx);
    assert!(viewer_open(&app, cx), "the dark reopen works");
    let modal_dark = cx.debug_bounds("zoom-modal").expect("modal probed dark");
    let body_dark = cx
        .debug_bounds("zoom-modal-body")
        .expect("body probed dark");

    // The geometry is variant-independent: the modal fills the column
    // with the 32px inset (#98) and the body keeps its probes.
    assert!(
        (px_f32(modal_dark.size.width) - px_f32(modal_light.size.width)).abs() < 1.5
            && (px_f32(modal_dark.size.height) - px_f32(modal_light.size.height)).abs() < 1.5,
        "the modal geometry survives the flip: {:?} → {:?}",
        modal_light.size,
        modal_dark.size
    );
    assert!(
        (px_f32(body_dark.size.width) - px_f32(body_light.size.width)).abs() < 1.5
            && (px_f32(body_dark.size.height) - px_f32(body_light.size.height)).abs() < 1.5,
        "the body geometry survives the flip: {:?} → {:?}",
        body_light.size,
        body_dark.size
    );

    cleanup_temp_md(&file);
}
// ---------------------------------------------------------------------------
// Issue #148: the live Theme Customizer panel (REQ-003/REQ-004/REQ-010).
// The handlers are the test seam (the theme_menu.rs contract): every
// flow below calls the real handler the UI button would.
// ---------------------------------------------------------------------------

/// The customizer's `(theme_id, dirty)` when open.
fn customizer_state(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> Option<(String, bool)> {
    cx.update(|_, app_cx| {
        app.read(app_cx)
            .theme_customizer
            .as_ref()
            .map(|state| (state.theme_id.clone(), state.dirty))
    })
}

/// The customizer's inline message line.
fn customizer_message(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, app_cx| {
        app.read(app_cx)
            .theme_customizer
            .as_ref()
            .and_then(|state| state.message.clone())
    })
}

/// Runs the real `Edit` entry point on a user theme.
fn edit_theme_customizer(app: &Entity<SlateApp>, id: &str, cx: &mut VisualTestContext) {
    cx.update(|window, app_cx| {
        let id = id.to_string();
        app.update(app_cx, |shell, shell_cx| {
            shell.edit_theme(id, window, shell_cx)
        })
    });
}

/// Runs the real Settings-panel `Customize…` entry point.
fn customize_active_theme(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.customize_active_theme(window, shell_cx)
        })
    });
}

/// Runs the real Cancel path.
fn cancel_customizer(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|_, app_cx| app.update(app_cx, |shell, shell_cx| shell.cancel_customizer(shell_cx)));
}

/// Runs the real Save path.
fn save_customizer(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> Result<(), String> {
    cx.update(|_, app_cx| app.update(app_cx, |shell, shell_cx| shell.save_customizer(shell_cx)))
}

/// Runs one color edit through the real apply path.
fn set_draft_color(
    app: &Entity<SlateApp>,
    block: ColorBlock,
    key: &str,
    raw: &str,
    cx: &mut VisualTestContext,
) -> Result<(), String> {
    cx.update(|_, app_cx| {
        let key = key.to_string();
        let raw = raw.to_string();
        app.update(app_cx, move |shell, shell_cx| {
            shell.set_draft_color(block, &key, &raw, shell_cx)
        })
    })
}

/// Runs one `[typography]` edit through the real apply path.
fn set_draft_typography(
    app: &Entity<SlateApp>,
    field: &str,
    raw: &str,
    cx: &mut VisualTestContext,
) -> Result<(), String> {
    cx.update(|_, app_cx| {
        let field = field.to_string();
        let raw = raw.to_string();
        app.update(app_cx, move |shell, shell_cx| {
            shell.set_draft_typography(&field, &raw, shell_cx)
        })
    })
}

/// Runs one `[meta]` edit through the real apply path.
fn set_draft_meta(
    app: &Entity<SlateApp>,
    field: &str,
    raw: &str,
    cx: &mut VisualTestContext,
) -> Result<(), String> {
    cx.update(|_, app_cx| {
        let field = field.to_string();
        let raw = raw.to_string();
        app.update(app_cx, move |shell, shell_cx| {
            shell.set_draft_meta(&field, &raw, shell_cx)
        })
    })
}

/// Runs one theme-name edit through the real apply path.
fn set_draft_name(
    app: &Entity<SlateApp>,
    raw: &str,
    cx: &mut VisualTestContext,
) -> Result<(), String> {
    cx.update(|_, app_cx| {
        let raw = raw.to_string();
        app.update(app_cx, move |shell, shell_cx| {
            shell.set_draft_name(&raw, shell_cx)
        })
    })
}

/// Runs the real in-panel variant switcher.
fn set_edit_variant(app: &Entity<SlateApp>, kind: VariantKind, cx: &mut VisualTestContext) {
    cx.update(|window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.set_edit_variant(kind, window, shell_cx)
        })
    });
}

// ----- Issue #150 helpers: hot-reload & conflict (design §3) ----------

/// Issue #150: the customizer's conflict-banner presence.
fn customizer_conflict(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> Option<bool> {
    cx.update(|_, app_cx| {
        app.read(app_cx)
            .theme_customizer
            .as_ref()
            .map(|state| state.external_conflict.is_some())
    })
}

/// Issue #150: the customizer draft's light chrome accent.
fn customizer_draft_accent(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, app_cx| {
        app.read(app_cx)
            .theme_customizer
            .as_ref()
            .and_then(|state| state.draft.light.as_ref())
            .and_then(|variant| variant.chrome.as_ref())
            .and_then(|chrome| chrome.accent.clone())
    })
}

/// Issue #150: the active user-theme slot's light chrome accent.
fn slot_accent(cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, _| theme::active_user_theme())
        .and_then(|slot| slot.light)
        .and_then(|variant| variant.chrome)
        .and_then(|chrome| chrome.accent)
}

/// Issue #150: inject one watcher event through the test seam.
fn inject_watch_event(app: &Entity<SlateApp>, event: WatchEvent, cx: &mut VisualTestContext) {
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, _shell_cx| {
            shell.inject_theme_watch_event(event)
        })
    });
}

/// Issue #150: advance past the pump's debounce window twice — the
/// first pass processes the queued events, the second proves a
/// coalesced burst does not loop (an empty channel changes nothing).
fn pump_theme_watch(cx: &mut VisualTestContext) {
    cx.background_executor
        .advance_clock(WATCH_DEBOUNCE + Duration::from_millis(50));
    cx.run_until_parked();
    cx.background_executor
        .advance_clock(WATCH_DEBOUNCE + Duration::from_millis(50));
    cx.run_until_parked();
}

/// Issue #150: run the real **Keep My Edits** handler.
fn keep_my_edits(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|_, app_cx| app.update(app_cx, |shell, shell_cx| shell.keep_my_edits(shell_cx)));
}

/// Issue #150: run the real **Reload from Disk** handler.
fn reload_from_disk(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.reload_from_disk(window, shell_cx)
        })
    });
}

/// Issue #150 / REQ-005: an external edit to the active theme file
/// hot-reloads the running app — and not before the debounce window
/// has passed.
#[gpui::test]
fn theme_watch_external_edit_hot_reloads_active_theme_after_debounce(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let path = write_user_theme("nord", "Nord", "#2e3440");
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    // The user theme serves the active slot.
    let original = theme::Theme::from_toml(&fs::read_to_string(&path).unwrap()).unwrap();
    cx.update(|_, _| theme::set_active_user_theme(Some(original)));
    assert_eq!(slot_accent(cx), Some("#2e3440".to_string()));

    // An external editor saves new content; the watcher reports it.
    fs::write(&path, theme_fixture("nord", "Nord", "#88c0d0")).unwrap();
    inject_watch_event(
        &app,
        WatchEvent {
            kind: WatchEventKind::Changed,
            path: path.clone(),
        },
        cx,
    );

    // Inside the debounce window: nothing has happened yet.
    cx.background_executor
        .advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    assert_eq!(slot_accent(cx), Some("#2e3440".to_string()));

    // Past the window: the new content is applied and repainted.
    cx.background_executor
        .advance_clock(WATCH_DEBOUNCE + Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(slot_accent(cx), Some("#88c0d0".to_string()));
    assert!(
        cx.update(|_, app_cx| app.read(app_cx).toast.clone())
            .is_none(),
        "a valid external edit toasts nothing"
    );
}

/// Issue #150 / REQ-005: saving from the in-app customizer never
/// triggers a false conflict banner or a reload loop — the app's own
/// write echoes back as watcher events and the self-write filter
/// absorbs them.
#[gpui::test]
fn theme_watch_customizer_save_never_raises_a_false_conflict(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let path = write_user_theme("nord", "Nord", "#2e3440");
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    edit_theme_customizer(&app, "nord", cx);
    set_draft_color(&app, ColorBlock::Chrome, "accent", "#88c0d0", cx).unwrap();
    assert_eq!(customizer_state(&app, cx), Some(("nord".to_string(), true)));

    save_customizer(&app, cx).expect("the save commits");

    // The app's own write reaches the watcher as an event — twice,
    // since one save can produce modify + attribute events.
    let event = WatchEvent {
        kind: WatchEventKind::Changed,
        path: path.clone(),
    };
    inject_watch_event(&app, event.clone(), cx);
    inject_watch_event(&app, event, cx);
    pump_theme_watch(cx);

    assert_eq!(
        customizer_conflict(&app, cx),
        Some(false),
        "no false conflict banner"
    );
    assert_eq!(
        customizer_state(&app, cx),
        Some(("nord".to_string(), false)),
        "the draft stayed clean — no reload loop"
    );
    assert_eq!(
        customizer_draft_accent(&app, cx),
        Some("#88c0d0".to_string())
    );
    assert!(
        fs::read_to_string(&path).unwrap().contains("#88c0d0"),
        "the save landed on disk"
    );
}

/// Issue #150 / REQ-005: an externally introduced syntax/schema error
/// keeps the last valid theme rendered and toasts the parser's
/// field/line details — the UI never blanks.
#[gpui::test]
fn theme_watch_invalid_external_edit_keeps_last_valid_and_toasts(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let path = write_user_theme("nord", "Nord", "#2e3440");
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let original = theme::Theme::from_toml(&fs::read_to_string(&path).unwrap()).unwrap();
    cx.update(|_, _| theme::set_active_user_theme(Some(original)));

    // A broken edit lands on disk.
    fs::write(&path, "schema = 1\nid = \"nord\"\n[light\nbroken = =\n").unwrap();
    inject_watch_event(
        &app,
        WatchEvent {
            kind: WatchEventKind::Changed,
            path: path.clone(),
        },
        cx,
    );
    pump_theme_watch(cx);

    // The last valid theme stays applied.
    assert_eq!(slot_accent(cx), Some("#2e3440".to_string()));
    // The non-blocking toast carries the parser's details.
    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    let message = toast.as_deref().unwrap_or_default().to_string();
    assert!(
        message.contains("did not validate"),
        "unexpected toast: {message:?}"
    );
    assert!(
        message.contains("nord"),
        "the toast names the theme: {message:?}"
    );
}

/// Issue #150 / REQ-005: deleting the active theme file externally
/// falls back to the built-in cleanly and explains why.
#[gpui::test]
fn theme_watch_removed_active_file_falls_back_to_builtin(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let path = write_user_theme("nord", "Nord", "#2e3440");
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let original = theme::Theme::from_toml(&fs::read_to_string(&path).unwrap()).unwrap();
    cx.update(|_, _| theme::set_active_user_theme(Some(original)));

    fs::remove_file(&path).unwrap();
    inject_watch_event(
        &app,
        WatchEvent {
            kind: WatchEventKind::Removed,
            path: path.clone(),
        },
        cx,
    );
    pump_theme_watch(cx);

    assert!(
        cx.update(|_, _| theme::active_user_theme()).is_none(),
        "the slot fell back to the built-in"
    );
    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    let message = toast.as_deref().unwrap_or_default().to_string();
    assert!(message.contains("deleted"), "unexpected toast: {message:?}");
}

/// Issue #150 / REQ-006: an external edit while the customizer holds
/// unsaved changes raises the conflict banner and preserves the draft;
/// **Keep My Edits** dismisses it (the draft stays dirty), and
/// **Reload from Disk** replaces the draft with the disk version.
#[gpui::test]
fn theme_watch_dirty_customizer_conflict_banner_both_choices(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let path = write_user_theme("nord", "Nord", "#2e3440");
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    edit_theme_customizer(&app, "nord", cx);
    set_draft_color(&app, ColorBlock::Chrome, "accent", "#88c0d0", cx).unwrap();
    assert_eq!(customizer_state(&app, cx), Some(("nord".to_string(), true)));

    // The external editor saves over the file.
    fs::write(&path, theme_fixture("nord", "Nord", "#a3be8c")).unwrap();
    inject_watch_event(
        &app,
        WatchEvent {
            kind: WatchEventKind::Changed,
            path: path.clone(),
        },
        cx,
    );
    pump_theme_watch(cx);

    // The banner is up and the draft survived untouched.
    assert_eq!(customizer_conflict(&app, cx), Some(true));
    assert_eq!(
        customizer_draft_accent(&app, cx),
        Some("#88c0d0".to_string())
    );

    // Keep My Edits: the banner goes away, the draft stays dirty.
    keep_my_edits(&app, cx);
    assert_eq!(customizer_conflict(&app, cx), Some(false));
    assert_eq!(customizer_state(&app, cx), Some(("nord".to_string(), true)));
    assert_eq!(
        customizer_draft_accent(&app, cx),
        Some("#88c0d0".to_string())
    );

    // Another external edit re-raises the banner.
    fs::write(&path, theme_fixture("nord", "Nord", "#b48ead")).unwrap();
    inject_watch_event(
        &app,
        WatchEvent {
            kind: WatchEventKind::Changed,
            path: path.clone(),
        },
        cx,
    );
    pump_theme_watch(cx);
    assert_eq!(customizer_conflict(&app, cx), Some(true));

    // Reload from Disk: the draft becomes the disk version, the banner
    // and the dirty flag clear, and the live preview follows.
    reload_from_disk(&app, cx);
    assert_eq!(customizer_conflict(&app, cx), Some(false));
    assert_eq!(
        customizer_state(&app, cx),
        Some(("nord".to_string(), false))
    );
    assert_eq!(
        customizer_draft_accent(&app, cx),
        Some("#b48ead".to_string())
    );
    assert_eq!(slot_accent(cx), Some("#b48ead".to_string()));
}

/// Issue #150 / REQ-006 + design §3: an external edit while the
/// customizer holds the file with no unsaved changes reloads cleanly —
/// no banner, and the draft follows the disk.
#[gpui::test]
fn theme_watch_clean_customizer_reloads_without_banner(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let path = write_user_theme("nord", "Nord", "#2e3440");
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    edit_theme_customizer(&app, "nord", cx);
    assert_eq!(
        customizer_state(&app, cx),
        Some(("nord".to_string(), false))
    );

    fs::write(&path, theme_fixture("nord", "Nord", "#a3be8c")).unwrap();
    inject_watch_event(
        &app,
        WatchEvent {
            kind: WatchEventKind::Changed,
            path: path.clone(),
        },
        cx,
    );
    pump_theme_watch(cx);

    assert_eq!(
        customizer_conflict(&app, cx),
        Some(false),
        "the clean path shows no banner"
    );
    assert_eq!(
        customizer_state(&app, cx),
        Some(("nord".to_string(), false))
    );
    assert_eq!(
        customizer_draft_accent(&app, cx),
        Some("#a3be8c".to_string())
    );
    assert_eq!(
        customizer_message(&app, cx).as_deref(),
        Some("Reloaded nord from disk")
    );
}

/// Issue #148 entry point 1: `Edit` on a user theme opens the panel and
/// closes the mutually exclusive menus (Themes, File, PDF, context).
#[gpui::test]
fn customizer_edit_entry_opens_panel_and_closes_menus(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#2e3440");

    open_theme_menu(&app, cx);
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.open_file_menu(shell_cx);
            shell.pdf_menu_open = true;
        })
    });

    edit_theme_customizer(&app, "nord", cx);

    let (theme_id, dirty) = customizer_state(&app, cx).expect("the panel opened");
    assert_eq!(theme_id, "nord");
    assert!(!dirty);
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert!(shell.theme_menu.is_none(), "the picker closed");
        assert!(!shell.file_menu_open, "the File dropdown closed");
        assert!(!shell.pdf_menu_open, "the PDF popover closed");
    });
    // The live preview holds the edited theme from the first frame.
    let slot = cx.update(|_, _| theme::active_user_theme());
    assert_eq!(slot.map(|theme| theme.id).as_deref(), Some("nord"));
}

/// Issue #148 entry point 2: the Settings panel's `Customize…` opens
/// the committed user theme directly; the built-in goes through
/// `Duplicate & Edit` into a unique user copy.
#[gpui::test]
fn customizer_settings_entry_points(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));

    // Built-in committed → a fresh `builtin-light` copy opens.
    cx.update(|_, app_cx| app.update(app_cx, |shell, shell_cx| shell.toggle_settings(shell_cx)));
    customize_active_theme(&app, cx);
    let (theme_id, _) = customizer_state(&app, cx).expect("the panel opened");
    assert_eq!(theme_id, "builtin-light");
    cx.update(|_, app_cx| {
        assert!(
            !app.read(app_cx).settings_open,
            "the customizer replaced Settings in the right-side slot"
        );
    });
    assert!(
        themes_dir()
            .join(format!("builtin-light{}", theme_manage::THEME_FILE_SUFFIX))
            .is_file(),
        "the duplicate's file exists"
    );

    // Cancel, then commit a user theme → `Customize…` opens it directly.
    cancel_customizer(&app, cx);
    assert!(customizer_state(&app, cx).is_none());
    write_user_theme("nord", "Nord", "#2e3440");
    select_theme(&app, Some("nord"), cx);
    customize_active_theme(&app, cx);
    let (theme_id, _) = customizer_state(&app, cx).expect("the panel opened");
    assert_eq!(theme_id, "nord");
}

/// Issue #148 live preview: every edit swaps the theme slot and
/// repaints the chrome without touching the theme file or
/// `theme-state.toml`.
#[gpui::test]
fn customizer_live_preview_writes_nothing(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#2e3440");
    let file = themes_dir().join(format!("nord{}", theme_manage::THEME_FILE_SUFFIX));
    let before = fs::read(&file).unwrap();

    edit_theme_customizer(&app, "nord", cx);
    let result = set_draft_color(&app, ColorBlock::Chrome, "accent", "#ff0000", cx);
    assert!(result.is_ok(), "{:?}", result);

    let (theme_id, dirty) = customizer_state(&app, cx).unwrap();
    assert_eq!(theme_id, "nord");
    assert!(dirty, "the edit marked the draft dirty");
    // The chrome follows the draft immediately.
    cx.update(|_, app_cx| {
        let colors = ThemeColors::active(app_cx);
        assert_eq!(colors.accent, 0xff0000);
    });
    // Zero disk writes: the file and the state file are untouched.
    assert_eq!(fs::read(&file).unwrap(), before);
    let dir = recent::config_dir().expect("config dir under test override");
    assert!(!dir.join(THEME_STATE_FILE).exists());
}

/// Issue #148 Save: validates, upgrades `schema = 1` → `2` when v2
/// fields are present, writes atomically, records the hash, and
/// persists the active theme through `theme-state.toml`.
#[gpui::test]
fn customizer_save_upgrades_schema_and_persists(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#2e3440");
    let file = themes_dir().join(format!("nord{}", theme_manage::THEME_FILE_SUFFIX));

    edit_theme_customizer(&app, "nord", cx);
    set_draft_typography(&app, "body_size_px", "18", cx).unwrap();
    set_draft_meta(&app, "author", "Slate User", cx).unwrap();
    set_draft_name(&app, "Nord Edited", cx).unwrap();
    let result = save_customizer(&app, cx);
    assert!(result.is_ok(), "{:?}", result);

    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("schema = 2"), "the v2 upgrade landed: {text}");
    assert!(text.contains("body_size_px = 18.0"), "{text}");
    assert!(text.contains("name = \"Nord Edited\""), "{text}");
    assert!(text.contains("author = \"Slate User\""), "{text}");
    // The hash records the written bytes; the draft is clean.
    let hash = sha256_hex(&fs::read(&file).unwrap());
    cx.update(|_, app_cx| {
        let state = app.read(app_cx).theme_customizer.as_ref().expect("open");
        assert_eq!(state.last_saved_hash, Some(hash));
        assert!(!state.dirty);
        assert_eq!(state.original, state.draft);
    });
    // The #91 commit contract: `theme-state.toml` records the theme.
    let dir = recent::config_dir().expect("config dir under test override");
    let state = ThemeState::load(&dir).expect("theme-state.toml saved");
    assert_eq!(state.theme_id, "nord");
    assert_eq!(state.variant, VariantKind::Light);
}

/// Issue #148 Cancel: the slot and the mode return to their open-time
/// state with zero file and `theme-state.toml` writes.
#[gpui::test]
fn customizer_cancel_restores_without_writes(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#2e3440");
    let file = themes_dir().join(format!("nord{}", theme_manage::THEME_FILE_SUFFIX));
    let before = fs::read(&file).unwrap();

    // The built-in is committed: the slot starts `None`.
    edit_theme_customizer(&app, "nord", cx);
    set_draft_color(&app, ColorBlock::Chrome, "accent", "#ff0000", cx).unwrap();
    set_edit_variant(&app, VariantKind::Dark, cx);
    set_draft_color(&app, ColorBlock::Chrome, "accent", "#00ff00", cx).unwrap();

    cancel_customizer(&app, cx);

    assert!(customizer_state(&app, cx).is_none(), "the panel closed");
    let slot = cx.update(|_, _| theme::active_user_theme());
    assert!(slot.is_none(), "the slot returned to the built-in");
    cx.update(|_, app_cx| {
        assert!(
            !Theme::global(app_cx).mode.is_dark(),
            "the mode returned to Light"
        );
        let colors = ThemeColors::active(app_cx);
        assert_ne!(colors.accent, 0x00ff00, "the dark draft is gone");
    });
    assert_eq!(fs::read(&file).unwrap(), before);
    let dir = recent::config_dir().expect("config dir under test override");
    assert!(!dir.join(THEME_STATE_FILE).exists());
}

/// Issue #148 variant switcher: editing the second mood adds its
/// override cleanly — Save keeps both variants' blocks intact.
#[gpui::test]
fn customizer_variant_switch_keeps_both_variants(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#2e3440");
    let file = themes_dir().join(format!("nord{}", theme_manage::THEME_FILE_SUFFIX));

    edit_theme_customizer(&app, "nord", cx);
    set_edit_variant(&app, VariantKind::Dark, cx);
    set_draft_color(&app, ColorBlock::Chrome, "accent", "#00ff00", cx).unwrap();
    save_customizer(&app, cx).unwrap();

    let reloaded = theme::Theme::from_toml(&fs::read_to_string(&file).unwrap()).expect("valid");
    let dark = reloaded.dark.expect("the dark override landed");
    let dark_chrome = dark.chrome.expect("dark chrome block");
    assert_eq!(dark_chrome.accent.as_deref(), Some("#00ff00"));
    let light = reloaded.light.expect("the light variant survived");
    let light_chrome = light.chrome.expect("light chrome block");
    assert_eq!(light_chrome.accent.as_deref(), Some("#2e3440"));
}

/// Issue #148 diagnostics (REQ-010): the WCAG AA contrast warnings and
/// the validation errors render live, and contrast never blocks Save.
#[gpui::test]
fn customizer_contrast_warnings_are_non_blocking(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#2e3440");

    edit_theme_customizer(&app, "nord", cx);
    set_draft_color(&app, ColorBlock::Preview, "bg", "#ffffff", cx).unwrap();
    set_draft_color(&app, ColorBlock::Preview, "ink", "#eeeeee", cx).unwrap();

    let (contrast, errors) = cx.update(|_, app_cx| {
        let state = app.read(app_cx).theme_customizer.as_ref().expect("open");
        (state.contrast_warnings(), state.validation_errors())
    });
    assert!(
        !contrast.is_empty(),
        "the near-identical ink/bg pair warns: {contrast:?}"
    );
    assert!(
        errors.is_empty(),
        "contrast is a warning, not an error: {errors:?}"
    );
    assert!(
        save_customizer(&app, cx).is_ok(),
        "the warnings never block Save"
    );
}

/// Issue #148 diagnostics: an out-of-range numeric value blocks Save
/// with an inline message; fixing it lets the next Save through.
#[gpui::test]
fn customizer_validation_error_blocks_save(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#2e3440");
    let file = themes_dir().join(format!("nord{}", theme_manage::THEME_FILE_SUFFIX));
    let before = fs::read(&file).unwrap();

    edit_theme_customizer(&app, "nord", cx);
    set_draft_typography(&app, "body_size_px", "99", cx).unwrap();
    let result = save_customizer(&app, cx);
    assert!(result.is_err(), "99px is outside 11..=28");
    let message = customizer_message(&app, cx).unwrap_or_default();
    assert!(
        message.contains("body_size_px"),
        "the error names the field: {message}"
    );
    assert_eq!(
        fs::read(&file).unwrap(),
        before,
        "the blocked Save wrote nothing"
    );

    set_draft_typography(&app, "body_size_px", "16", cx).unwrap();
    assert!(save_customizer(&app, cx).is_ok());
    assert!(
        fs::read_to_string(&file)
            .unwrap()
            .contains("body_size_px = 16.0")
    );
}

/// Issue #148 REQ-004: `Open Themes Folder` creates the directory when
/// absent; `Open in External Editor` opens the committed theme's file —
/// the built-in goes through the duplicate first. PR #159 finding G1:
/// under `#[cfg(test)]` the OS launcher records instead of spawning, so
/// the test asserts the recorded paths and no desktop process starts.
#[gpui::test]
fn customizer_open_folder_and_external_editor(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = themes_dir();
    // Issue #150: the startup theme watcher creates the themes dir —
    // the isolation seed still does not.
    assert!(
        dir.is_dir(),
        "the startup theme watcher creates the themes dir"
    );
    assert!(
        dir.read_dir().unwrap().next().is_none(),
        "the startup watcher creates the themes dir empty"
    );
    clear_recorded_opens();

    cx.update(|_, app_cx| app.update(app_cx, |shell, shell_cx| shell.open_themes_folder(shell_cx)));
    assert!(dir.is_dir(), "the folder action created the themes dir");
    assert_eq!(
        recorded_opens(),
        vec![dir.clone()],
        "Open Themes Folder recorded the themes dir instead of spawning"
    );

    // The built-in is committed → the duplicate's copy opens.
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.open_theme_file_externally(shell_cx)
        })
    });
    let builtin_copy = dir.join(format!("builtin-light{}", theme_manage::THEME_FILE_SUFFIX));
    assert!(
        builtin_copy.is_file(),
        "the built-in duplicate landed for the external editor"
    );
    assert_eq!(
        recorded_opens(),
        vec![dir.clone(), builtin_copy.clone()],
        "the external-editor open recorded the duplicate's file"
    );

    // A committed user theme opens its own file (no new file created).
    select_theme(&app, Some("builtin-light"), cx);
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.open_theme_file_externally(shell_cx)
        })
    });
    let count = fs::read_dir(&dir).unwrap().count();
    assert_eq!(count, 1, "the user-theme path creates nothing new");
    assert_eq!(
        recorded_opens(),
        vec![dir.clone(), builtin_copy.clone(), builtin_copy],
        "the committed theme's own file was recorded, untouched"
    );
}

/// Issue #148: the syntax section's add row writes an override into
/// the draft and clears both inputs.
#[gpui::test]
fn customizer_adds_syntax_key(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#2e3440");

    edit_theme_customizer(&app, "nord", cx);
    cx.update(|window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            let (key_input, value_input) = {
                let state = shell.theme_customizer.as_ref().expect("open");
                (
                    state.syntax_key_input.clone(),
                    state.syntax_value_input.clone(),
                )
            };
            key_input.update(shell_cx, |input, input_cx| {
                input.set_value("keyword".to_string(), window, input_cx)
            });
            value_input.update(shell_cx, |input, input_cx| {
                input.set_value("#abcdef".to_string(), window, input_cx)
            });
            shell.commit_syntax_add(window, shell_cx);
        })
    });

    let keyword = cx.update(|_, app_cx| {
        app.read(app_cx)
            .theme_customizer
            .as_ref()
            .and_then(|state| state.draft.light.as_ref())
            .and_then(|variant| variant.syntax.as_ref())
            .and_then(|syntax| syntax.0.get("keyword").cloned())
    });
    assert_eq!(keyword.as_deref(), Some("#abcdef"));
    let cleared = cx.update(|_, app_cx| {
        let state = app.read(app_cx).theme_customizer.as_ref().expect("open");
        (
            state.syntax_key_input.read(app_cx).value().to_string(),
            state.syntax_value_input.read(app_cx).value().to_string(),
        )
    });
    assert_eq!(
        cleared,
        (String::new(), String::new()),
        "the inputs cleared"
    );
}

/// Issue #173 REQ-005: Typography and Preview Colors start expanded;
/// the other four sections start collapsed. Toggling a header keeps
/// field values and dirty state.
#[gpui::test]
fn customizer_accordion_defaults_and_toggle_preserve_edits(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#2e3440");
    edit_theme_customizer(&app, "nord", cx);
    draw_frame(&app, cx);

    assert!(
        cx.debug_bounds("theme-customizer-section-typography")
            .is_some()
    );
    assert!(
        cx.debug_bounds("theme-customizer-section-preview")
            .is_some()
    );
    assert!(cx.debug_bounds("theme-customizer-section-chrome").is_some());
    assert!(
        cx.debug_bounds("theme-customizer-section-body-typography")
            .is_some()
    );
    assert!(
        cx.debug_bounds("theme-customizer-section-body-preview")
            .is_some()
    );
    assert!(
        cx.debug_bounds("theme-customizer-section-body-chrome")
            .is_none()
    );
    assert!(
        cx.debug_bounds("theme-customizer-section-body-editor")
            .is_none()
    );
    assert!(
        cx.debug_bounds("theme-customizer-section-body-syntax")
            .is_none()
    );
    assert!(
        cx.debug_bounds("theme-customizer-section-body-details")
            .is_none()
    );
    assert!(
        cx.debug_bounds("theme-customizer-row-typography:body_font")
            .is_some()
    );
    assert!(
        cx.debug_bounds("theme-customizer-row-chrome:accent")
            .is_none()
    );

    set_draft_typography(&app, "body_font", "Inter", cx).unwrap();
    assert_eq!(customizer_state(&app, cx), Some(("nord".to_string(), true)));

    click_probe(cx, "theme-customizer-section-typography");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("theme-customizer-section-body-typography")
            .is_none()
    );
    assert_eq!(customizer_state(&app, cx), Some(("nord".to_string(), true)));
    let body_font = cx.update(|_, app_cx| {
        app.read(app_cx)
            .theme_customizer
            .as_ref()
            .and_then(|state| state.draft.typography.as_ref())
            .and_then(|typography| typography.body_font.clone())
    });
    assert_eq!(body_font.as_deref(), Some("Inter"));

    click_probe(cx, "theme-customizer-section-typography");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("theme-customizer-section-body-typography")
            .is_some()
    );
    assert!(
        cx.debug_bounds("theme-customizer-row-typography:body_font")
            .is_some()
    );
}

/// Issue #173 REQ-006: Reset clears an override and live-previews the
/// resolved default.
#[gpui::test]
fn customizer_reset_clears_override_and_previews(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#2e3440");
    edit_theme_customizer(&app, "nord", cx);
    set_draft_typography(&app, "body_font", "Inter", cx).unwrap();
    draw_frame(&app, cx);

    assert!(
        cx.debug_bounds("theme-customizer-reset-typography:body_font")
            .is_some()
    );
    click_probe(cx, "theme-customizer-reset-typography:body_font");
    cx.run_until_parked();
    draw_frame(&app, cx);

    let (body_font, dirty, slot_font) = cx.update(|_, app_cx| {
        let state = app.read(app_cx).theme_customizer.as_ref().expect("open");
        let body_font = state
            .draft
            .typography
            .as_ref()
            .and_then(|typography| typography.body_font.clone());
        let slot_font = theme::active_user_theme()
            .and_then(|theme| theme.typography)
            .and_then(|typography| typography.body_font);
        (body_font, state.dirty, slot_font)
    });
    assert_eq!(body_font, None);
    assert!(dirty, "Reset marks the draft dirty");
    assert_eq!(slot_font, None, "the live preview dropped the override");
    assert!(
        cx.debug_bounds("theme-customizer-reset-typography:body_font")
            .is_none(),
        "Reset hides once the field is no longer overridden"
    );

    cx.update(|window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.toggle_customizer_section(CustomizerSection::Chrome, shell_cx);
            shell.reset_customizer_field("chrome:accent", window, shell_cx);
        })
    });
    let chrome_accent = cx.update(|_, app_cx| {
        app.read(app_cx)
            .theme_customizer
            .as_ref()
            .and_then(|state| state.draft.light.as_ref())
            .and_then(|variant| variant.chrome.as_ref())
            .and_then(|chrome| chrome.accent.clone())
    });
    assert_eq!(chrome_accent, None);
    let preview_accent = cx.update(|_, _| {
        theme::active_user_theme()
            .map(|theme| theme.resolve(VariantKind::Light).chrome.accent)
            .flatten()
    });
    assert_eq!(preview_accent.as_deref(), Some("#2563eb"));
}

/// Issue #173 REQ-004: `← Settings` returns cleanly, and a dirty draft
/// asks before discarding.
#[gpui::test]
fn customizer_back_to_settings_guards_dirty_edits(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#2e3440");
    draw_frame(&app, cx);

    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    // Issue #199: the theme rows live in the Appearance tab; the tab
    // selection persists, so the customizer's return path lands here too.
    select_settings_tab(&app, cx, "settings-tab-appearance");
    click_probe(cx, "settings-edit-nord");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(cx.debug_bounds("theme-customizer-back").is_some());

    click_probe(cx, "theme-customizer-back");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(customizer_state(&app, cx).is_none());
    assert!(settings_open(&app, cx));
    assert!(cx.debug_bounds("settings-overlay").is_some());
    assert!(cx.debug_bounds("theme-customizer-panel").is_none());

    click_probe(cx, "settings-edit-nord");
    cx.run_until_parked();
    draw_frame(&app, cx);
    set_draft_color(&app, ColorBlock::Chrome, "accent", "#ff0000", cx).unwrap();
    draw_frame(&app, cx);
    click_probe(cx, "theme-customizer-back");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(
        customizer_state(&app, cx).is_some(),
        "dirty edits stay open"
    );
    assert!(!settings_open(&app, cx));
    assert!(cx.debug_bounds("theme-customizer-return-confirm").is_some());

    click_probe(cx, "theme-customizer-return-keep");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(cx.debug_bounds("theme-customizer-return-confirm").is_none());
    assert_eq!(customizer_state(&app, cx), Some(("nord".to_string(), true)));

    click_probe(cx, "theme-customizer-back");
    cx.run_until_parked();
    draw_frame(&app, cx);
    click_probe(cx, "theme-customizer-return-discard");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(customizer_state(&app, cx).is_none());
    assert!(settings_open(&app, cx));
    let slot = cx.update(|_, _| theme::active_user_theme());
    assert!(
        slot.is_none(),
        "discard restored the open-time built-in slot"
    );
}

/// Issue #173 REQ-006: Escape closes an inner popover first, leaves the
/// customizer open, and still closes Settings when the customizer is shut.
#[gpui::test]
fn customizer_layered_escape(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#2e3440");
    edit_theme_customizer(&app, "nord", cx);
    set_draft_color(&app, ColorBlock::Chrome, "accent", "#ff0000", cx).unwrap();
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.open_customizer_popover(
                ActivePicker::Font {
                    field_id: "typography:body_font".to_string(),
                },
                shell_cx,
            )
        })
    });
    draw_frame(&app, cx);
    assert!(cx.debug_bounds("theme-customizer-popover").is_some());

    cx.dispatch_action(CancelMenu);
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("theme-customizer-popover").is_none(),
        "Escape closed the inner popover"
    );
    assert!(
        customizer_state(&app, cx).is_some(),
        "the customizer stayed open"
    );
    assert_eq!(customizer_state(&app, cx), Some(("nord".to_string(), true)));

    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.open_customizer_popover(ActivePicker::SyntaxKey, shell_cx)
        })
    });
    draw_frame(&app, cx);
    cx.dispatch_action(CancelMenu);
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(cx.debug_bounds("theme-customizer-popover").is_none());
    assert!(customizer_state(&app, cx).is_some());

    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.open_customizer_popover(
                ActivePicker::Color {
                    field_id: "chrome:accent".to_string(),
                },
                shell_cx,
            )
        })
    });
    draw_frame(&app, cx);
    cx.dispatch_action(CancelMenu);
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(cx.debug_bounds("theme-customizer-popover").is_none());
    assert!(customizer_state(&app, cx).is_some());

    cx.dispatch_action(CancelMenu);
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(
        customizer_state(&app, cx).is_some(),
        "Escape does not close the customizer"
    );
    let slot_accent = cx.update(|_, _| {
        theme::active_user_theme()
            .map(|theme| theme.resolve(VariantKind::Light).chrome.accent)
            .flatten()
    });
    assert_eq!(slot_accent.as_deref(), Some("#ff0000"));

    cancel_customizer(&app, cx);
    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(settings_open(&app, cx));
    cx.dispatch_action(CancelMenu);
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(!settings_open(&app, cx), "Escape closes Settings");
}

/// Issue #174 REQ-007: the font picker lists Default + Bundled, degrades
/// when the headless text system reports no system fonts, and applying
/// a bundled family live-previews. The OS-install hint stays visible.
#[gpui::test]
fn customizer_font_picker_selects_bundled_and_default(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#2e3440");
    edit_theme_customizer(&app, "nord", cx);
    draw_frame(&app, cx);

    assert!(
        cx.debug_bounds("theme-customizer-font-hint").is_some(),
        "the Typography section explains OS font installation"
    );
    click_probe(cx, "theme-customizer-font-pick-typography:body_font");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(cx.debug_bounds("theme-customizer-popover").is_some());
    assert!(cx.debug_bounds("theme-customizer-font-default").is_some());
    assert!(
        cx.debug_bounds("theme-customizer-font-bundled-inter")
            .is_some()
    );
    assert!(
        cx.debug_bounds("theme-customizer-font-bundled-jetbrains-mono")
            .is_some()
    );

    click_probe(cx, "theme-customizer-font-bundled-inter");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(cx.debug_bounds("theme-customizer-popover").is_none());
    let body_font = cx.update(|_, app_cx| {
        app.read(app_cx)
            .theme_customizer
            .as_ref()
            .and_then(|state| state.draft.typography.as_ref())
            .and_then(|typography| typography.body_font.clone())
    });
    assert_eq!(body_font.as_deref(), Some("Inter"));
    let slot_font = cx.update(|_, _| {
        theme::active_user_theme()
            .map(|theme| theme.resolve_typography().body_font)
            .unwrap_or_default()
    });
    assert_eq!(slot_font, "Inter");

    click_probe(cx, "theme-customizer-font-pick-typography:body_font");
    cx.run_until_parked();
    draw_frame(&app, cx);
    click_probe(cx, "theme-customizer-font-default");
    cx.run_until_parked();
    draw_frame(&app, cx);
    let cleared = cx.update(|_, app_cx| {
        app.read(app_cx)
            .theme_customizer
            .as_ref()
            .and_then(|state| state.draft.typography.as_ref())
            .and_then(|typography| typography.body_font.clone())
    });
    assert_eq!(cleared, None);
}

/// Issue #174 REQ-008: steppers clamp and preview; a typed out-of-range
/// value keeps the last valid preview and blocks Save.
#[gpui::test]
fn customizer_numeric_steppers_and_typed_range_error(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#2e3440");
    edit_theme_customizer(&app, "nord", cx);
    draw_frame(&app, cx);

    assert!(
        cx.debug_bounds("theme-customizer-hint-typography:body_size_px")
            .is_some()
    );
    assert!(
        cx.debug_bounds("theme-customizer-hint-typography:line_height")
            .is_some()
    );

    click_probe(cx, "theme-customizer-step-typography:body_size_px-inc");
    cx.run_until_parked();
    draw_frame(&app, cx);
    let size = cx.update(|_, app_cx| {
        app.read(app_cx)
            .theme_customizer
            .as_ref()
            .and_then(|state| state.draft.typography.as_ref())
            .and_then(|typography| typography.body_size_px)
    });
    assert_eq!(size, Some(17.0));

    click_probe(cx, "theme-customizer-step-typography:line_height-inc");
    cx.run_until_parked();
    let line_height = cx.update(|_, app_cx| {
        app.read(app_cx)
            .theme_customizer
            .as_ref()
            .and_then(|state| state.draft.typography.as_ref())
            .and_then(|typography| typography.line_height)
    });
    assert_eq!(line_height, Some(1.90));

    cx.update(|window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            let input = shell
                .theme_customizer
                .as_ref()
                .expect("open")
                .inputs
                .get("typography:body_size_px")
                .cloned()
                .expect("size input");
            input.update(shell_cx, |state, state_cx| {
                state.set_value("99".to_string(), window, state_cx)
            });
        })
    });
    cx.run_until_parked();
    let kept = cx.update(|_, app_cx| {
        app.read(app_cx)
            .theme_customizer
            .as_ref()
            .and_then(|state| state.draft.typography.as_ref())
            .and_then(|typography| typography.body_size_px)
    });
    assert_eq!(
        kept,
        Some(17.0),
        "out-of-range typing keeps the last valid preview"
    );
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("theme-customizer-message").is_some(),
        "typed 99 reports the range immediately"
    );
    assert!(
        save_customizer(&app, cx).is_err(),
        "Save stays blocked while the typed value is out of range"
    );
    let message = customizer_message(&app, cx).unwrap_or_default();
    assert!(
        message.contains("body_size_px"),
        "the blocked Save names the field: {message}"
    );
}

/// Issue #174 REQ-009: clicking a swatch opens the color picker; a
/// palette click updates the hex field and live preview. Invalid hex
/// keeps the last valid preview.
#[gpui::test]
fn customizer_color_picker_syncs_hex_and_preview(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#2e3440");
    edit_theme_customizer(&app, "nord", cx);
    draw_frame(&app, cx);

    click_probe(cx, "theme-customizer-swatch-preview:bg");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(cx.debug_bounds("theme-customizer-popover").is_some());
    assert!(cx.debug_bounds("theme-customizer-color-picker").is_some());
    assert!(cx.debug_bounds("theme-customizer-palette-0").is_some());

    click_probe(cx, "theme-customizer-hsl-hue-inc");
    cx.run_until_parked();
    draw_frame(&app, cx);
    let after_hue = cx.update(|_, app_cx| {
        app.read(app_cx)
            .theme_customizer
            .as_ref()
            .map(|state| field_preview_bg(state))
            .unwrap_or_default()
    });
    assert!(
        after_hue.starts_with('#'),
        "HSL adjustment writes a hex preview: {after_hue}"
    );

    click_probe(cx, "theme-customizer-palette-0");
    cx.run_until_parked();
    draw_frame(&app, cx);
    let picked = cx.update(|_, app_cx| {
        let state = app.read(app_cx).theme_customizer.as_ref().expect("open");
        let draft = field_preview_bg(state);
        let input = state
            .inputs
            .get("preview:bg")
            .map(|input| input.read(app_cx).value().to_string())
            .unwrap_or_default();
        (draft, input)
    });
    assert_eq!(picked.0, picked.1, "picker and hex input stay in sync");
    let slot_bg = cx.update(|_, _| {
        theme::active_user_theme()
            .map(|theme| theme.resolve(VariantKind::Light).preview.bg)
            .flatten()
    });
    assert_eq!(slot_bg.as_deref(), Some(picked.0.as_str()));

    let last_valid = picked.0.clone();
    cx.update(|window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            let input = shell
                .theme_customizer
                .as_ref()
                .expect("open")
                .inputs
                .get("preview:bg")
                .cloned()
                .expect("bg input");
            input.update(shell_cx, |state, state_cx| {
                state.set_value("not-a-color".to_string(), window, state_cx)
            });
        })
    });
    cx.run_until_parked();
    let kept = cx.update(|_, app_cx| {
        field_preview_bg(app.read(app_cx).theme_customizer.as_ref().expect("open"))
    });
    assert_eq!(kept, last_valid, "invalid hex keeps the last valid preview");
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("theme-customizer-message").is_some(),
        "invalid hex reports immediately"
    );
    assert!(
        save_customizer(&app, cx).is_err(),
        "Save stays blocked while the hex is invalid"
    );
    let message = customizer_message(&app, cx).unwrap_or_default();
    assert!(
        message.contains("invalid color"),
        "the blocked Save names the invalid color: {message}"
    );
}

fn field_preview_bg(state: &super::CustomizerState) -> String {
    state
        .draft
        .light
        .as_ref()
        .and_then(|variant| variant.preview.as_ref())
        .and_then(|preview| preview.bg.clone())
        .unwrap_or_default()
}

/// Issue #174 REQ-010: the syntax-key picker fills the add field; Add
/// writes the override. Dotted sub-keys remain typeable.
#[gpui::test]
fn customizer_syntax_picker_adds_named_key(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#2e3440");
    edit_theme_customizer(&app, "nord", cx);
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.toggle_customizer_section(CustomizerSection::Syntax, shell_cx)
        })
    });
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("theme-customizer-syntax-pick").is_some(),
        "expanding Syntax Colors reveals the key picker"
    );

    // The Syntax add row sits below the fold of the 360px panel, so the
    // picker is opened through the same handler the Keys button calls.
    cx.update(|window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.open_syntax_picker(window, shell_cx)
        })
    });
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(cx.debug_bounds("theme-customizer-popover").is_some());
    assert!(
        cx.debug_bounds("theme-customizer-syntax-option-keyword")
            .is_some()
    );

    click_probe(cx, "theme-customizer-syntax-option-keyword");
    cx.run_until_parked();
    draw_frame(&app, cx);
    let key = cx.update(|_, app_cx| {
        app.read(app_cx)
            .theme_customizer
            .as_ref()
            .map(|state| state.syntax_key_input.read(app_cx).value().to_string())
            .unwrap_or_default()
    });
    assert_eq!(key, "keyword");

    cx.update(|window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            let value_input = shell
                .theme_customizer
                .as_ref()
                .expect("open")
                .syntax_value_input
                .clone();
            value_input.update(shell_cx, |input, input_cx| {
                input.set_value("#abcdef".to_string(), window, input_cx)
            });
            shell.commit_syntax_add(window, shell_cx);
        })
    });
    let keyword = cx.update(|_, app_cx| {
        app.read(app_cx)
            .theme_customizer
            .as_ref()
            .and_then(|state| state.draft.light.as_ref())
            .and_then(|variant| variant.syntax.as_ref())
            .and_then(|syntax| syntax.0.get("keyword").cloned())
    });
    assert_eq!(keyword.as_deref(), Some("#abcdef"));

    cx.update(|window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            let (key_input, value_input) = {
                let state = shell.theme_customizer.as_ref().expect("open");
                (
                    state.syntax_key_input.clone(),
                    state.syntax_value_input.clone(),
                )
            };
            key_input.update(shell_cx, |input, input_cx| {
                input.set_value("keyword.control".to_string(), window, input_cx)
            });
            value_input.update(shell_cx, |input, input_cx| {
                input.set_value("#112233".to_string(), window, input_cx)
            });
            shell.commit_syntax_add(window, shell_cx);
        })
    });
    let dotted = cx.update(|_, app_cx| {
        app.read(app_cx)
            .theme_customizer
            .as_ref()
            .and_then(|state| state.draft.light.as_ref())
            .and_then(|variant| variant.syntax.as_ref())
            .and_then(|syntax| syntax.0.get("keyword.control").cloned())
    });
    assert_eq!(dotted.as_deref(), Some("#112233"));
}

// ---------------------------------------------------------------------------
// Issue #149: the `Install from GitHub…` flow and the manual `Update`
// action — headless UI tests over a scripted mock `HttpTransport`
// (design §4 "HTTP testability": every GitHub flow runs 100% offline;
// the transport injection is the acceptance seam).
// ---------------------------------------------------------------------------

/// Issue #149: a scripted [`HttpTransport`] — every URL is answered by
/// the handler and recorded, so the tests can assert both the flows and
/// the REQ-009 opt-in boundary (zero calls outside explicit clicks).
struct GithubMockTransport {
    handler: Arc<dyn Fn(&str) -> Result<HttpResponse, GitHubError> + Send + Sync>,
    calls: Mutex<Vec<String>>,
}

impl GithubMockTransport {
    fn new(
        handler: impl Fn(&str) -> Result<HttpResponse, GitHubError> + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            handler: Arc::new(handler),
            calls: Mutex::new(Vec::new()),
        })
    }

    fn call_count(&self) -> usize {
        self.calls.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    fn urls(&self) -> Vec<String> {
        self.calls.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl HttpTransport for GithubMockTransport {
    fn get(
        &self,
        url: &str,
        _max_bytes: usize,
        _timeout: Duration,
    ) -> Result<HttpResponse, GitHubError> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(url.to_string());
        (self.handler)(url)
    }
}

fn mock_http(status: u16, retry_after: Option<u64>, body: &[u8]) -> HttpResponse {
    HttpResponse {
        status,
        location: None,
        retry_after,
        body: body.to_vec(),
    }
}

/// A Contents API JSON listing of one manifest file entry.
fn contents_json(name: &str) -> HttpResponse {
    mock_http(
        200,
        None,
        format!(r#"[{{"name":"{name}","path":"{name}","type":"file"}}]"#).as_bytes(),
    )
}

/// A Contents API JSON listing of several manifest file entries.
fn contents_json_multi(names: &[&str]) -> HttpResponse {
    let entries: Vec<String> = names
        .iter()
        .map(|name| format!(r#"{{"name":"{name}","path":"{name}","type":"file"}}"#))
        .collect();
    mock_http(200, None, format!("[{}]", entries.join(",")).as_bytes())
}

/// The repository API response carrying `default_branch`.
fn repo_json(branch: &str) -> HttpResponse {
    mock_http(
        200,
        None,
        format!(r#"{{"default_branch":"{branch}"}}"#).as_bytes(),
    )
}

/// A raw manifest response (the fixture theme — schema 1, one accent).
fn theme_http_response(id: &str, name: &str, accent: &str) -> HttpResponse {
    mock_http(200, None, theme_fixture(id, name, accent).as_bytes())
}

/// Inject the mock as the app's GitHub transport (design §4's seam).
fn inject_github_transport(
    app: &Entity<SlateApp>,
    transport: Arc<GithubMockTransport>,
    cx: &mut VisualTestContext,
) {
    cx.update(|_, app_cx| app.update(app_cx, |shell, _| shell.github_transport = transport));
}

/// Open the install form and set its input text through the real state
/// (the [`set_pending_input`] seam — the headless platform has no IME,
/// so programmatic value writes stand in for typing).
fn open_github_form_and_type(app: &Entity<SlateApp>, value: &str, cx: &mut VisualTestContext) {
    cx.update(|window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.open_github_install(window, shell_cx);
            let input = shell
                .github_install
                .as_ref()
                .expect("the install form is open")
                .input
                .clone();
            input.update(shell_cx, |state, state_cx| {
                state.set_value(value.to_string(), window, state_cx)
            });
        })
    });
}

/// Submit the install form through the real handler (the Enter path's
/// landing point).
fn submit_github_form(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.submit_github_install(shell_cx)
        })
    });
}

/// The install form's phase as a test-facing string (`None` = closed).
fn gh_phase(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, app_cx| {
        app.read(app_cx)
            .github_install
            .as_ref()
            .map(|install| match &install.phase {
                GithubInstallPhase::Form => "form".to_string(),
                GithubInstallPhase::Fetching => "fetching".to_string(),
                GithubInstallPhase::Selection { themes, .. } => {
                    format!("selection:{}", themes.len())
                }
            })
    })
}

/// The in-flight update's theme id (`None` = idle).
fn gh_updating(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, app_cx| app.read(app_cx).theme_updating.clone())
}

/// Issue #149: park until `done` holds — the GitHub workers complete on
/// the background executor, so a single park can return before the
/// foreground completion lands. Bounded: 200 × (park + 5 ms).
fn park_until_done(
    cx: &mut VisualTestContext,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    for _ in 0..200 {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Issue #149 (REQ-007/REQ-009): `owner/repo` with one manifest
/// installs directly after validation — the `[source]` provenance is
/// recorded (including the resolved default-branch ref), the theme
/// shows in the picker immediately with an activation hint, the form
/// closes, and the opt-in boundary holds: startup, picker open, and
/// theme selection make zero transport calls before the explicit
/// submit.
#[gpui::test]
fn github_install_single_theme_records_source_and_lists(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let transport = GithubMockTransport::new(|url| {
        if url.starts_with("https://api.github.com/repos/o/r/contents") {
            Ok(contents_json("frost.slate-theme.toml"))
        } else if url.starts_with("https://api.github.com/repos/o/r") {
            Ok(repo_json("main"))
        } else if url
            .starts_with("https://raw.githubusercontent.com/o/r/main/frost.slate-theme.toml")
        {
            Ok(theme_http_response("frost", "Frost", "#aabbcc"))
        } else {
            Err(GitHubError::NotFound(url.to_string()))
        }
    });
    inject_github_transport(&app, transport.clone(), cx);

    open_settings(&app, cx);
    select_theme(&app, None, cx);
    // REQ-009: zero background network calls on startup/open/selection.
    assert_eq!(transport.call_count(), 0);

    open_github_form_and_type(&app, "o/r", cx);
    submit_github_form(&app, cx);
    park_until_done(cx, |cx| {
        menu_message(&app, cx).is_some_and(|message| message.contains("Installed"))
    });

    let path = themes_dir().join(format!("frost{}", theme_manage::THEME_FILE_SUFFIX));
    let text = fs::read_to_string(&path).expect("the installed theme file");
    // REQ-008: the install records the `[source]` provenance.
    assert!(text.contains("provider = \"github\""), "{text}");
    assert!(text.contains("repo = \"o/r\""), "{text}");
    assert!(text.contains("ref = \"main\""), "{text}");
    assert!(text.contains("path = \"frost.slate-theme.toml\""), "{text}");
    // REQ-007: the theme shows in the picker immediately; the form closed.
    assert_eq!(gh_phase(&app, cx), None);
    assert_eq!(menu_theme_ids(&app, cx), vec!["frost".to_string()]);
    let message = menu_message(&app, cx).expect("the install message");
    assert!(message.contains("Installed Frost"), "{message}");
    assert!(message.contains("activate"), "{message}");
}

/// Issue #149 (REQ-007): a multi-theme repository presents the
/// selection list before any file is written; the chosen candidate
/// installs and the unchosen one stays out until picked.
#[gpui::test]
fn github_install_multi_theme_presents_selection_list(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let transport = GithubMockTransport::new(|url| {
        if url.starts_with("https://api.github.com/repos/o/r/contents") {
            Ok(contents_json_multi(&[
                "aurora.slate-theme.toml",
                "frost.slate-theme.toml",
            ]))
        } else if url.starts_with("https://api.github.com/repos/o/r") {
            Ok(repo_json("main"))
        } else if url.contains("raw.githubusercontent.com") {
            if url.contains("frost") {
                Ok(theme_http_response("frost", "Frost", "#aabbcc"))
            } else {
                Ok(theme_http_response("aurora", "Aurora", "#ddeeff"))
            }
        } else {
            Err(GitHubError::NotFound(url.to_string()))
        }
    });
    inject_github_transport(&app, transport.clone(), cx);

    open_settings(&app, cx);
    open_github_form_and_type(&app, "o/r", cx);
    submit_github_form(&app, cx);
    park_until_done(cx, |cx| {
        gh_phase(&app, cx).as_deref() == Some("selection:2")
    });
    assert_eq!(gh_phase(&app, cx).as_deref(), Some("selection:2"));
    // REQ-007: nothing is written before the user picks.
    assert!(
        !themes_dir()
            .join(format!("aurora{}", theme_manage::THEME_FILE_SUFFIX))
            .exists()
    );
    assert!(
        !themes_dir()
            .join(format!("frost{}", theme_manage::THEME_FILE_SUFFIX))
            .exists()
    );

    // The discovery sorts by path: aurora = 0, frost = 1. Pick frost.
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.install_selected_github_theme(1, shell_cx)
        })
    });
    park_until_done(cx, |cx| {
        menu_message(&app, cx).is_some_and(|message| message.contains("Installed Frost"))
    });

    let text =
        fs::read_to_string(themes_dir().join(format!("frost{}", theme_manage::THEME_FILE_SUFFIX)))
            .expect("the installed theme file");
    assert!(text.contains("repo = \"o/r\""), "{text}");
    assert_eq!(menu_theme_ids(&app, cx), vec!["frost".to_string()]);
    // The unchosen candidate stays out.
    assert!(
        !themes_dir()
            .join(format!("aurora{}", theme_manage::THEME_FILE_SUFFIX))
            .exists()
    );
}

/// Issue #149 (REQ-008): the manual `Update` re-fetches the recorded
/// `[source]` (pinned ref → exactly one raw call), replaces the local
/// file in place with the id preserved, and a failed update leaves the
/// existing file byte-for-byte intact with an actionable error.
#[gpui::test]
fn github_update_refreshes_in_place_and_preserves_on_failure(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    // A GitHub-installed theme: schema 2 with [source] pinned to v1.0.0.
    let dir = themes_dir();
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("nord{}", theme_manage::THEME_FILE_SUFFIX));
    fs::write(
        &path,
        "schema = 2\nid = \"nord\"\nname = \"Nord\"\n\n[source]\nprovider = \"github\"\nrepo = \"janedoe/nord\"\nref = \"v1.0.0\"\npath = \"nord.slate-theme.toml\"\n\n[light]\n\n[light.chrome]\naccent = \"#111111\"\n",
    )
    .unwrap();

    open_settings(&app, cx);
    assert_eq!(menu_theme_ids(&app, cx), vec!["nord".to_string()]);
    // Review G1: commit the theme first so the update lands on the
    // active slot — the repaint reads the slot, and the stale
    // pre-update theme must not survive the update.
    select_theme(&app, Some("nord"), cx);

    // Success: the pinned ref resolves without a default-branch call.
    let ok = GithubMockTransport::new(|url| {
        if url.starts_with(
            "https://raw.githubusercontent.com/janedoe/nord/v1.0.0/nord.slate-theme.toml",
        ) {
            Ok(theme_http_response("nord", "Nord", "#222222"))
        } else {
            Err(GitHubError::NotFound(url.to_string()))
        }
    });
    inject_github_transport(&app, ok.clone(), cx);
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.update_theme("nord".to_string(), shell_cx)
        })
    });
    park_until_done(cx, |cx| {
        menu_message(&app, cx).is_some_and(|message| message.contains("Updated"))
    });
    let updated = fs::read_to_string(&path).expect("the theme file");
    assert!(updated.contains("#222222"), "{updated}");
    assert!(updated.contains("id = \"nord\""), "{updated}");
    assert!(updated.contains("provider = \"github\""), "{updated}");
    assert_eq!(
        ok.urls(),
        vec![
            "https://raw.githubusercontent.com/janedoe/nord/v1.0.0/nord.slate-theme.toml"
                .to_string()
        ]
    );
    assert_eq!(gh_updating(&app, cx), None);
    // Review G1: the committed slot holds the UPDATED theme — a stale
    // pre-update theme would keep the old colors on screen.
    let slot = theme::active_user_theme().expect("the active theme slot");
    assert_eq!(slot.id, "nord");
    assert_eq!(
        slot.light
            .as_ref()
            .and_then(|variant| variant.chrome.as_ref())
            .and_then(|chrome| chrome.accent.as_deref()),
        Some("#222222"),
        "the slot reflects the updated theme's content"
    );

    // Failure: the file stays byte-for-byte intact; the error surfaces.
    let failing = GithubMockTransport::new(|url| Err(GitHubError::NotFound(url.to_string())));
    inject_github_transport(&app, failing.clone(), cx);
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.set_theme_menu_message("idle".to_string(), shell_cx);
            shell.update_theme("nord".to_string(), shell_cx)
        })
    });
    park_until_done(cx, |cx| {
        menu_message(&app, cx).is_some_and(|message| message.contains("Update failed"))
    });
    let after = fs::read_to_string(&path).expect("the theme file");
    assert_eq!(updated, after, "the failed update left the file intact");
    assert_eq!(gh_updating(&app, cx), None);
}

/// Issue #149 (REQ-010): invalid input, a 404, and a rate limit each
/// render a distinct actionable message; the rate-limit message carries
/// the raw-URL workaround hint (M4's deferred-risk mitigation); an
/// invalid spec makes zero transport calls; a failed fetch returns the
/// form to `Form` so the input survives for a retry.
#[gpui::test]
fn github_install_error_states_render_actionable_messages(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));

    open_settings(&app, cx);

    // Invalid spec — parse fails on the UI thread; no network at all.
    let transport = GithubMockTransport::new(|url| Err(GitHubError::NotFound(url.to_string())));
    inject_github_transport(&app, transport.clone(), cx);
    open_github_form_and_type(&app, "not a spec", cx);
    submit_github_form(&app, cx);
    cx.run_until_parked();
    let message = menu_message(&app, cx).expect("the invalid-spec message");
    assert!(message.contains("invalid GitHub theme input"), "{message}");
    assert_eq!(transport.call_count(), 0);

    // 404 from the Contents API.
    open_github_form_and_type(&app, "o/r", cx);
    submit_github_form(&app, cx);
    park_until_done(cx, |cx| {
        menu_message(&app, cx).is_some_and(|message| message.contains("not found"))
    });
    let message = menu_message(&app, cx).expect("the 404 message");
    assert!(message.contains("not found"), "{message}");
    assert_eq!(gh_phase(&app, cx).as_deref(), Some("form"));

    // Rate limit — the message carries the raw-URL workaround hint.
    let limited = GithubMockTransport::new(|url| {
        if url.starts_with("https://api.github.com") {
            Ok(mock_http(403, Some(30), b"{}"))
        } else {
            Err(GitHubError::NotFound(url.to_string()))
        }
    });
    inject_github_transport(&app, limited.clone(), cx);
    open_github_form_and_type(&app, "o/r", cx);
    submit_github_form(&app, cx);
    park_until_done(cx, |cx| {
        menu_message(&app, cx).is_some_and(|message| message.contains("rate limit"))
    });
    let message = menu_message(&app, cx).expect("the rate-limit message");
    assert!(message.contains("rate limit"), "{message}");
    assert!(
        message.contains("raw.githubusercontent.com"),
        "the rate-limit message must carry the raw-URL workaround hint: {message}"
    );
    assert_eq!(gh_phase(&app, cx).as_deref(), Some("form"));
}

/// Issue #175 (REQ-011): deleting the active user theme from the
/// Settings Themes row falls back to the built-in, restores colors,
/// and records `builtin-light` in `theme-state.toml`.
#[gpui::test]
fn settings_delete_active_theme_falls_back_to_builtin(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#ff0000");
    let builtin = cx.update(|_, app_cx| ThemeColors::active(app_cx));
    select_theme(&app, Some("nord"), cx);
    draw_frame(&app, cx);

    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    // Issue #199: the theme rows live in the Appearance tab.
    select_settings_tab(&app, cx, "settings-tab-appearance");
    click_probe(cx, "settings-delete-nord");
    cx.run_until_parked();
    draw_frame(&app, cx);

    cx.update(|_, app_cx| {
        assert!(theme::active_user_theme().is_none());
        assert_eq!(theme::active_theme_id(VariantKind::Light), "builtin-light");
        assert_eq!(ThemeColors::active(app_cx), builtin);
        assert!(app.read(app_cx).settings_open, "Settings stays open");
    });
    let dir = recent::config_dir().expect("config dir under test override");
    let state = ThemeState::load(&dir).expect("theme-state.toml saved");
    assert_eq!(state.theme_id, "builtin-light");
    assert!(
        !themes_dir()
            .join(format!("nord{}", theme_manage::THEME_FILE_SUFFIX))
            .exists(),
        "the deleted theme file is gone"
    );
    let message = menu_message(&app, cx).unwrap_or_default();
    assert!(message.contains("Deleted nord"), "message: {message}");
}

/// Issue #175 (REQ-011): a short window keeps the Settings (300px) and
/// Customizer (360px) panels at their fixed widths, and the lower
/// sections stay reachable through the panels' vertical scroll.
#[gpui::test]
fn narrow_window_keeps_settings_and_customizer_scrollable(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#2e3440");
    draw_frame(&app, cx);

    open_settings(&app, cx);
    cx.run_until_parked();
    draw_frame(&app, cx);

    cx.simulate_resize(Size {
        width: px(720.),
        height: px(360.),
    });
    draw_frame(&app, cx);

    let settings = cx
        .debug_bounds("settings-overlay")
        .expect("settings overlay probed");
    // Issue #199: the overlay clamps to min(920, 720-48)=672 wide on the
    // narrow window.
    assert!(
        (px_f32(settings.size.width) - 672.0).abs() <= 2.5,
        "Settings clamps to the narrow window, got {:?}",
        settings.size.width
    );
    assert!(
        px_f32(settings.size.height) <= 360.0,
        "Settings is clipped to the short window, got {:?}",
        settings.size.height
    );
    // Issue #199: the Files & Import tab replaces the fold — its rows
    // appear on tab switch and stay reachable by scrolling. A 360px-tall
    // window hides rows below the fold; "still reachable" means
    // scroll-into-view works (issue #193 CI).
    click_probe(cx, "settings-tab-files");
    cx.run_until_parked();
    draw_frame(&app, cx);
    scroll_probe_into_panel(&app, cx, "settings-overlay", "settings-import");
    assert!(
        cx.debug_bounds("settings-import").is_some(),
        "the Files & Import rows remain reachable in a short window"
    );

    // Issue #199: the theme rows live in the Appearance tab.
    click_probe(cx, "settings-tab-appearance");
    cx.run_until_parked();
    draw_frame(&app, cx);
    scroll_probe_into_panel(&app, cx, "settings-overlay", "settings-edit-nord");
    click_probe(cx, "settings-edit-nord");
    cx.run_until_parked();
    draw_frame(&app, cx);

    let customizer = cx
        .debug_bounds("theme-customizer-panel")
        .expect("customizer panel probed");
    assert!(
        (px_f32(customizer.size.width) - 360.0).abs() <= 2.5,
        "Customizer stays ~360px wide, got {:?}",
        customizer.size.width
    );
    assert!(
        px_f32(customizer.size.height) <= 360.0,
        "Customizer is clipped to the short window, got {:?}",
        customizer.size.height
    );
    for selector in [
        "theme-customizer-section-typography",
        "theme-customizer-section-preview",
        "theme-customizer-section-details",
        "theme-customizer-actions",
    ] {
        assert!(
            cx.debug_bounds(selector).is_some(),
            "customizer probe {selector:?} stays laid out for scrolling"
        );
    }
    scroll_probe_into_panel(
        &app,
        cx,
        "theme-customizer-panel",
        "theme-customizer-section-details",
    );
}

/// Scroll `panel` until `selector` sits inside the panel's visible
/// bounds. A short window clips the lower Settings / Customizer rows;
/// overflow_y_scroll is what keeps them reachable.
fn scroll_probe_into_panel(
    app: &Entity<SlateApp>,
    cx: &mut VisualTestContext,
    panel: &'static str,
    selector: &'static str,
) {
    // The scroll budget covers the tallest Keybindings-section layout
    // (issue #201: the save row + wrapped long-action rows pushed the
    // bottom probes past the old 24×80px budget).
    for _ in 0..48 {
        draw_frame(app, cx);
        let panel_bounds = cx
            .debug_bounds(panel)
            .unwrap_or_else(|| panic!("no panel probe for {panel:?}"));
        let panel_top = px_f32(panel_bounds.origin.y);
        let panel_bottom = panel_top + px_f32(panel_bounds.size.height);
        let center = Point::new(
            px(px_f32(panel_bounds.origin.x) + px_f32(panel_bounds.size.width) / 2.0),
            px(panel_top + px_f32(panel_bounds.size.height) / 2.0),
        );
        let Some(target) = cx.debug_bounds(selector) else {
            // Not laid out yet — below the fold or inside a collapsed
            // section. Scroll down and retry; the post-loop panic covers
            // exhaustion.
            cx.simulate_event(ScrollEvent {
                position: center,
                delta: ScrollDelta::Pixels(Point::new(px(0.), px(-80.))),
                modifiers: Modifiers::none(),
                touch_phase: TouchPhase::Moved,
                source: ScrollSource::Pointer,
            });
            cx.run_until_parked();
            continue;
        };
        let target_top = px_f32(target.origin.y);
        let target_bottom = target_top + px_f32(target.size.height);
        // Require FULL visibility: click_probe fires at the bounds centre,
        // and a row that is only partially clipped can put that centre
        // under the panel's clipped edge, where the click misses. Row
        // metrics differ per platform, so the fold boundary is not a
        // stable contract (issue #193 — CI failures on ubuntu and
        // windows). Rows taller than the panel fall back to centre
        // visibility, which is the best a click can do for them.
        let fully_visible = target_top >= panel_top - 2.0 && target_bottom <= panel_bottom + 2.0;
        let taller_than_panel = px_f32(target.size.height) >= px_f32(panel_bounds.size.height);
        let centre_visible = target_bottom > panel_top && target_top < panel_bottom;
        if fully_visible || (taller_than_panel && centre_visible) {
            return;
        }
        // Scroll toward the target: down when it sits below the fold or is
        // clipped at the bottom, up when it is above or clipped at the top.
        let delta_y = if target_bottom > panel_bottom || target_top >= panel_bottom {
            px(-80.)
        } else {
            px(80.)
        };
        cx.simulate_event(ScrollEvent {
            position: center,
            delta: ScrollDelta::Pixels(Point::new(px(0.), delta_y)),
            modifiers: Modifiers::none(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
        cx.run_until_parked();
    }
    panic!("{selector:?} never scrolled into {panel:?}");
}
// ----- Issue #192: keybindings M2 — the runtime keymap layer (C2) and
// the Settings Keybindings section (C4) ----------------------------------
//
// The C2 probes dispatch real keystrokes through `Window::
// dispatch_keystroke` (interceptors → keymap resolution against the
// current context stack → action dispatch), so the issue #99 tie-break
// and the preset/user layers are verified through the same pipeline
// production uses. The C4 probes click the Settings rows like the rest
// of the panel tests.

/// The config-dir path of `keybindings.toml` under the test override.
fn keybindings_toml_path() -> PathBuf {
    recent::config_dir()
        .expect("the config dir override is installed")
        .join(keybindings::FILE_NAME)
}

/// Write `keybindings.toml` into the per-test config dir. Startup-path
/// tests write after [`ConfigIsolation::install`] and before [`seed_in`];
/// reload-path tests write any time after the seed.
fn write_keybindings_toml(contents: &str) {
    let dir = recent::config_dir().expect("the config dir override is installed");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(keybindings::FILE_NAME), contents).unwrap();
}

/// Issue #192 (C2 probes): dispatch one keystroke through the real
/// window pipeline — interceptors, keymap resolution against the
/// current context stack, and action dispatch (gpui
/// `Window::dispatch_keystroke`). Call [`draw_frame`] first so the
/// dispatch tree carries the focus contexts.
fn simulate_keystrokes(cx: &mut VisualTestContext, keys: &str) {
    cx.update(|window, app_cx| {
        let keystroke = Keystroke::parse_with_os(keys, app_cx.platform_info().os)
            .unwrap_or_else(|_| panic!("the test keystroke {keys:?} must parse"));
        window.dispatch_keystroke(keystroke, app_cx);
    });
}

/// The editor's active cursor offset (UTF-8 bytes).
fn editor_cursor(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> usize {
    cx.update(|_, app_cx| {
        let editor = app.read(app_cx).editor_state.clone();
        editor.read(app_cx).cursor()
    })
}

/// The number of keymap bindings in the editor (`"Input"`) context —
/// the context space the keybindings feature owns (D10).
fn editor_context_binding_count(cx: &mut VisualTestContext) -> usize {
    cx.update(|_, app_cx| {
        app_cx
            .key_bindings()
            .borrow()
            .bindings()
            .filter(|binding| {
                binding
                    .predicate()
                    .map(|predicate| predicate.to_string())
                    .is_some_and(|predicate| predicate == keybindings::Context::Editor.as_str())
            })
            .count()
    })
}

/// Focus the shell's own root handle — the editor-context bindings must
/// stop matching while the document editor is not the focused surface.
fn focus_shell(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|window, app_cx| {
        let handle = app.read(app_cx).focus_handle.clone();
        window.focus(&handle, app_cx);
    });
}

/// Apply a preset through the real Settings handler (the preset-row
/// path): live keymap switch + best-effort file persistence.
fn select_preset(app: &Entity<SlateApp>, cx: &mut VisualTestContext, preset: PresetId) {
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.select_keybinding_preset(preset, shell_cx)
        })
    });
}

/// Issue #192 / F6: the first run without `keybindings.toml` is silent
/// — the Default preset is active, no warnings, and startup never
/// creates the file.
#[gpui::test]
fn keybindings_first_run_is_silent_default(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let (preset, warnings) = cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        (shell.keybinding_preset, shell.keybinding_warnings.clone())
    });
    assert_eq!(preset, PresetId::Default);
    assert!(
        warnings.is_empty(),
        "the first run must be silent: {warnings:?}"
    );
    assert!(
        !keybindings_toml_path().exists(),
        "startup must not create the file"
    );
}

/// C2: the emacs preset is live at the keymap level — ctrl-k deletes to
/// the end of the line in the document editor.
#[gpui::test]
fn emacs_preset_ctrl_k_deletes_to_end_of_line(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    select_preset(&app, cx, PresetId::Emacs);
    let file = write_temp_md("doc.md", "hello world\nsecond line\n");
    open_file(&app, cx, &file);
    focus_editor(&app, cx);
    draw_frame(&app, cx);
    assert_eq!(editor_cursor(&app, cx), 0);
    simulate_keystrokes(cx, "ctrl-k");
    assert_eq!(editor_text(&app, cx), "\nsecond line\n");
    cleanup_temp_md(&file);
}

/// C2: the eclipse preset is live — ctrl-right moves a whole word (not
/// one character: a plain `right`/MoveRight would land at offset 1).
#[gpui::test]
fn eclipse_preset_ctrl_right_moves_a_word(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    select_preset(&app, cx, PresetId::Eclipse);
    let file = write_temp_md("doc.md", "hello world\nsecond line\n");
    open_file(&app, cx, &file);
    focus_editor(&app, cx);
    draw_frame(&app, cx);
    assert_eq!(editor_cursor(&app, cx), 0);
    let text_before = editor_text(&app, cx);
    simulate_keystrokes(cx, "ctrl-right");
    let cursor = editor_cursor(&app, cx);
    assert!(
        cursor > 1,
        "ctrl-right must move a whole word, got {cursor}"
    );
    assert_eq!(editor_text(&app, cx), text_before);
    cleanup_temp_md(&file);
}

/// C2 + REQ-007: a user override in the file beats the active preset —
/// and the shadowed preset entry surfaces as a [`Warning::DuplicateBinding`].
#[gpui::test]
fn user_override_beats_the_active_preset(cx: &mut TestAppContext) {
    let _isolation = ConfigIsolation::install();
    write_keybindings_toml(
        "preset = \"eclipse\"\n\n[[binding]]\nkeys = \"ctrl-right\"\naction = \"MoveToPreviousWord\"\n",
    );
    seed_in(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let (preset, warnings) = cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        (shell.keybinding_preset, shell.keybinding_warnings.clone())
    });
    assert_eq!(preset, PresetId::Eclipse);
    assert!(
        warnings.iter().any(|warning| matches!(
            warning,
            Warning::DuplicateBinding { keys, .. } if keys == "ctrl-right"
        )),
        "the shadowed preset entry must warn: {warnings:?}"
    );

    let file = write_temp_md("doc.md", "hello world\nsecond line\n");
    open_file(&app, cx, &file);
    focus_editor(&app, cx);
    draw_frame(&app, cx);
    assert_eq!(editor_cursor(&app, cx), 0);
    // The preset binds ctrl-right to MoveToNextWord (the cursor would
    // move); the user override binds it to MoveToPreviousWord — a no-op
    // at offset 0, proving the user layer won the tie.
    simulate_keystrokes(cx, "ctrl-right");
    assert_eq!(editor_cursor(&app, cx), 0);
    cleanup_temp_md(&file);
}

/// C2 collision behavior (the #99 lesson, verified not assumed): the
/// editor-context binding wins while the editor is focused; the
/// app-level binding wins outside editor focus.
#[gpui::test]
fn editor_context_binding_wins_on_focused_editor_only(cx: &mut TestAppContext) {
    let _isolation = ConfigIsolation::install();
    write_keybindings_toml(
        "preset = \"default\"\n\n[[binding]]\nkeys = \"ctrl-o\"\naction = \"MoveToNextWord\"\n",
    );
    seed_in(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md("doc.md", "hello world\nsecond line\n");
    open_file(&app, cx, &file);
    focus_editor(&app, cx);
    draw_frame(&app, cx);
    // Focused editor: the editor-context ctrl-o (MoveToNextWord) beats
    // the app-level ctrl-o (OpenFolder) — the cursor moves.
    simulate_keystrokes(cx, "ctrl-o");
    let moved = editor_cursor(&app, cx);
    assert!(moved > 0, "the focused editor binding must win the tie");
    // Outside editor focus: the app-level ctrl-o (OpenFolder) wins —
    // MoveToNextWord no longer dispatches, so the cursor stands still.
    focus_shell(&app, cx);
    draw_frame(&app, cx);
    simulate_keystrokes(cx, "ctrl-o");
    assert_eq!(editor_cursor(&app, cx), moved);
    cleanup_temp_md(&file);
}

/// C2 (F2 convergence): two consecutive preset switches (and back)
/// converge — the keymap holds no stale or duplicated bindings, and the
/// final preset is fully live.
#[gpui::test]
fn double_preset_switch_converges(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);
    let baseline = editor_context_binding_count(cx);

    select_preset(&app, cx, PresetId::Emacs);
    let emacs = editor_context_binding_count(cx);
    select_preset(&app, cx, PresetId::Default);
    let default_again = editor_context_binding_count(cx);
    select_preset(&app, cx, PresetId::Emacs);
    let emacs_again = editor_context_binding_count(cx);

    assert!(
        emacs > baseline,
        "the emacs preset must add editor bindings"
    );
    assert_eq!(
        default_again, baseline,
        "switching back to Default converges to the startup keymap"
    );
    assert_eq!(
        emacs_again, emacs,
        "switching twice converges — no stale bindings"
    );

    // The final emacs state is live: ctrl-k still kills the line.
    let file = write_temp_md("doc.md", "hello world\nsecond line\n");
    open_file(&app, cx, &file);
    focus_editor(&app, cx);
    draw_frame(&app, cx);
    simulate_keystrokes(cx, "ctrl-k");
    assert_eq!(editor_text(&app, cx), "\nsecond line\n");
    cleanup_temp_md(&file);
}

/// REQ-007: a corrupt `keybindings.toml` boots with the Default preset
/// active and the FileUnreadable warning listed in the Settings row.
#[gpui::test]
fn corrupt_file_boots_default_with_a_warning_row(cx: &mut TestAppContext) {
    let _isolation = ConfigIsolation::install();
    write_keybindings_toml("preset = \"emacs\"\n[[binding\nkeys = \"ctrl-k\"\n");
    seed_in(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let (preset, warnings) = cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        (shell.keybinding_preset, shell.keybinding_warnings.clone())
    });
    assert_eq!(preset, PresetId::Default);
    assert_eq!(warnings, vec![Warning::FileUnreadable]);
    open_settings(&app, cx);
    draw_frame(&app, cx);
    // Issue #199: the Keybindings tab hosts the warning rows — switch
    // to it, then scroll the warning row into view before asserting it
    // is laid out.
    select_settings_tab(&app, cx, "settings-tab-keybindings");
    scroll_probe_into_panel(&app, cx, "settings-overlay", "settings-keybindings-warning-0");
    assert!(
        cx.debug_bounds("settings-keybindings-warning-0").is_some(),
        "the corrupt-file warning must render in the Settings row"
    );
}

/// C4: the Keybindings section renders the four preset rows, the
/// path row, and both action rows (the Vim row lands with issue #193
/// M3 — it was inert-until-M3 in the original M2 assertion).
#[gpui::test]
fn keybindings_section_renders_the_m2_rows(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    open_settings(&app, cx);
    draw_frame(&app, cx);
    // Issue #199: the binding rows live in the Keybindings tab.
    select_settings_tab(&app, cx, "settings-tab-keybindings");
    for selector in [
        "settings-section-keybindings",
        "settings-keybinding-preset-default",
        "settings-keybinding-preset-eclipse",
        "settings-keybinding-preset-emacs",
        "settings-keybinding-preset-vim",
        "settings-keybindings-path",
        "settings-keybindings-open-file",
        "settings-keybindings-reload",
    ] {
        // The Keybindings section sits last in the panel (issue #193), so
        // each probe must be scrolled into view before it is asserted.
        scroll_probe_into_panel(&app, cx, "settings-overlay", selector);
        assert!(
            cx.debug_bounds(selector).is_some(),
            "the {selector:?} probe must be laid out"
        );
    }
}

/// C4: clicking a preset row applies the preset live and patches only
/// the file's `preset` field — comments and `[[binding]]` entries
/// survive — and the user override from the file stays live.
#[gpui::test]
fn preset_row_click_applies_live_and_preserves_comments(cx: &mut TestAppContext) {
    let _isolation = ConfigIsolation::install();
    write_keybindings_toml(
        "# my carefully kept comment\npreset = \"default\"\n\n[[binding]]\nkeys = \"ctrl-alt-right\"\naction = \"MoveToNextWord\"\n",
    );
    seed_in(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    open_settings(&app, cx);
    draw_frame(&app, cx);
    // Issue #199: the binding rows live in the Keybindings tab.
    select_settings_tab(&app, cx, "settings-tab-keybindings");
    scroll_probe_into_panel(
        &app,
        cx,
        "settings-overlay",
        "settings-keybinding-preset-eclipse",
    );
    click_probe(cx, "settings-keybinding-preset-eclipse");
    cx.run_until_parked();
    draw_frame(&app, cx);

    let preset = cx.update(|_, app_cx| app.read(app_cx).keybinding_preset);
    assert_eq!(preset, PresetId::Eclipse);
    let contents = fs::read_to_string(keybindings_toml_path()).expect("the file persists");
    assert!(
        contents.contains("# my carefully kept comment"),
        "the comment must survive: {contents}"
    );
    assert!(
        contents.contains("preset = \"eclipse\""),
        "the preset field must be patched: {contents}"
    );
    assert!(
        contents.contains("ctrl-alt-right"),
        "the user entry must survive: {contents}"
    );

    // Live: the file's user override still works after the rebuild.
    let file = write_temp_md("doc.md", "hello world\nsecond line\n");
    open_file(&app, cx, &file);
    focus_editor(&app, cx);
    draw_frame(&app, cx);
    simulate_keystrokes(cx, "ctrl-alt-right");
    assert!(editor_cursor(&app, cx) > 0, "the override must stay live");
    cleanup_temp_md(&file);
}

/// C4 + REQ-005: the "Open file" row creates the starter template when
/// missing and hands the path to the OS default handler (recorded under
/// `#[cfg(test)]`).
#[gpui::test]
fn open_file_row_creates_the_template_and_records_the_open(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    assert!(!keybindings_toml_path().exists());
    open_settings(&app, cx);
    draw_frame(&app, cx);
    // Issue #199: the binding rows live in the Keybindings tab.
    select_settings_tab(&app, cx, "settings-tab-keybindings");
    scroll_probe_into_panel(&app, cx, "settings-overlay", "settings-keybindings-open-file");
    clear_recorded_opens();
    click_probe(cx, "settings-keybindings-open-file");
    cx.run_until_parked();

    let contents = fs::read_to_string(keybindings_toml_path()).expect("the template exists");
    assert!(
        contents.starts_with("# slate-md keybindings"),
        "the starter template was written: {}",
        contents.lines().next().unwrap_or_default()
    );
    assert!(
        recorded_opens().contains(&keybindings_toml_path()),
        "the open was recorded: {:?}",
        recorded_opens()
    );
}

/// C4 + REQ-005: the "Reload" row re-reads a hand-edited file — an
/// entry added while the app runs takes effect without a restart.
#[gpui::test]
fn reload_row_rereads_the_hand_edited_file(cx: &mut TestAppContext) {
    let _isolation = ConfigIsolation::install();
    write_keybindings_toml("preset = \"default\"\n");
    seed_in(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md("doc.md", "hello world\nsecond line\n");
    open_file(&app, cx, &file);
    focus_editor(&app, cx);
    draw_frame(&app, cx);
    // Dead before the hand edit: nothing binds ctrl-alt-right yet.
    simulate_keystrokes(cx, "ctrl-alt-right");
    assert_eq!(editor_cursor(&app, cx), 0);

    // Hand-edit the file, then the Reload row re-reads it.
    write_keybindings_toml(
        "# hand-edited while the app was running\npreset = \"default\"\n\n[[binding]]\nkeys = \"ctrl-alt-right\"\naction = \"MoveToNextWord\"\n",
    );
    open_settings(&app, cx);
    draw_frame(&app, cx);
    // Issue #199: the binding rows live in the Keybindings tab.
    select_settings_tab(&app, cx, "settings-tab-keybindings");
    scroll_probe_into_panel(&app, cx, "settings-overlay", "settings-keybindings-reload");
    click_probe(cx, "settings-keybindings-reload");
    cx.run_until_parked();
    draw_frame(&app, cx);
    focus_editor(&app, cx);
    draw_frame(&app, cx);
    simulate_keystrokes(cx, "ctrl-alt-right");
    assert!(
        editor_cursor(&app, cx) > 0,
        "the reload must apply the new entry"
    );
    cleanup_temp_md(&file);
}

/// REQ-007: per-entry warnings — an unknown action, an unparseable key
/// sequence, and an ignored unknown field each surface exactly one
/// typed warning (in file order), and the valid entry around the
/// broken ones stays live.
#[gpui::test]
fn warnings_list_per_entry_problems_and_keep_valid_entries(cx: &mut TestAppContext) {
    let _isolation = ConfigIsolation::install();
    write_keybindings_toml(
        "preset = \"default\"\n\n[[binding]]\nkeys = \"ctrl-k\"\naction = \"NoSuchAction\"\n\n[[binding]]\nkeys = \"ctrl k\"\naction = \"Copy\"\n\n[[binding]]\nkeys = \"ctrl-alt-right\"\naction = \"MoveToNextWord\"\nextra = 1\n",
    );
    seed_in(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let warnings = cx.update(|_, app_cx| app.read(app_cx).keybinding_warnings.clone());
    assert_eq!(
        warnings,
        vec![
            Warning::UnknownAction {
                keys: "ctrl-k".into(),
                action: "NoSuchAction".into(),
            },
            Warning::UnparseableKeys {
                keys: "ctrl k".into(),
            },
            Warning::FieldIgnored {
                field: "binding.extra".into(),
            },
        ],
    );

    // The valid entry around the broken ones stays live.
    let file = write_temp_md("doc.md", "hello world\nsecond line\n");
    open_file(&app, cx, &file);
    focus_editor(&app, cx);
    draw_frame(&app, cx);
    simulate_keystrokes(cx, "ctrl-alt-right");
    assert!(
        editor_cursor(&app, cx) > 0,
        "the valid entry must stay live"
    );
    cleanup_temp_md(&file);
}
// ---------------------------------------------------------------------------
// Issue #193 — keybindings M3: the small modal vim preset (REQ-006).
//
// These tests drive the real key-event path (`simulate_keystrokes` →
// `window.dispatch_keystroke`), so the keystroke interceptor registered
// by `keymap_layer::init` sees every key exactly as production does.
// Each vim key is followed by a flush because the interceptor queues
// its edit actions through `Window::dispatch_action`, which defers to
// the end of the effect cycle.
// ---------------------------------------------------------------------------

/// The M3 precondition: an open fixture document with `text`, the
/// document editor focused, and the Vim preset applied through the
/// real Settings handler. Returns the fixture path for cleanup.
fn vim_setup(
    app: &Entity<SlateApp>,
    cx: &mut VisualTestContext,
    text: &str,
    name: &str,
) -> PathBuf {
    let path = write_temp_md(name, text);
    open_file(app, cx, &path);
    focus_editor(app, cx);
    select_preset(app, cx, PresetId::Vim);
    cx.run_until_parked();
    path
}

/// One vim keystroke through the real key-event path, then a flush of
/// the deferred action dispatches the interceptor queued.
fn vim_key(cx: &mut VisualTestContext, key: &str) {
    simulate_keystrokes(cx, key);
    cx.run_until_parked();
}

/// The system clipboard text, if any.
fn clipboard_text(cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, app_cx| app_cx.read_from_clipboard().and_then(|item| item.text()))
}

/// Seeds the system clipboard with a sentinel so delete-path tests can
/// prove `d`/`x` never clobber it.
fn seed_clipboard(cx: &mut VisualTestContext, text: &str) {
    cx.update(|_, app_cx| {
        app_cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
    });
}

/// The document's dirty flag (buffer vs disk).
fn editor_dirty(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> bool {
    cx.update(|_, app_cx| app.read(app_cx).is_dirty(app_cx))
}

/// Undo through the built-in action path (the same handler `ctrl-z`
/// reaches).
fn undo_last(cx: &mut VisualTestContext) {
    cx.update(|window, app_cx| {
        window.dispatch_action(Box::new(Undo), app_cx);
    });
    cx.run_until_parked();
}

/// C3/D9: with the Vim preset live — document open, editor focused —
/// the document top bar renders the mode chip, and the session starts
/// in Normal (ADR-05).
#[gpui::test]
fn vim_preset_renders_the_mode_chip(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = vim_setup(&app, &mut cx, "hello world\n", "vim-chip.md");
    draw_frame(&app, &mut cx);
    assert!(
        cx.debug_bounds("vim-mode-chip").is_some(),
        "the vim mode chip must render next to the filename"
    );
    assert_eq!(vim_mode::mode(), vim_mode::VimMode::Normal);
    cleanup_temp_md(&path);
}

/// The chip is hidden when the Vim preset is not the active layer.
#[gpui::test]
fn vim_chip_hidden_without_the_vim_preset(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = write_temp_md("doc.md", "hello world\n");
    open_file(&app, &mut cx, &path);
    focus_editor(&app, &mut cx);
    select_preset(&app, &mut cx, PresetId::Default);
    cx.run_until_parked();
    draw_frame(&app, &mut cx);
    assert!(
        cx.debug_bounds("vim-mode-chip").is_none(),
        "the chip must stay hidden outside the Vim preset"
    );
    cleanup_temp_md(&path);
}

/// The chip is hidden while no document is open.
#[gpui::test]
fn vim_chip_hidden_without_a_document(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    focus_editor(&app, &mut cx);
    select_preset(&app, &mut cx, PresetId::Vim);
    cx.run_until_parked();
    draw_frame(&app, &mut cx);
    assert!(
        cx.debug_bounds("vim-mode-chip").is_none(),
        "the chip needs an open document"
    );
}

/// Insert mode types through; Escape returns to Normal.
#[gpui::test]
fn vim_insert_types_and_escape_returns_to_normal(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = vim_setup(&app, &mut cx, "hello world\n", "vim-insert.md");
    vim_key(&mut cx, "i");
    assert_eq!(vim_mode::mode(), vim_mode::VimMode::Insert);
    vim_key(&mut cx, "z");
    vim_key(&mut cx, "x");
    assert!(
        editor_text(&app, &mut cx).starts_with("zxhello"),
        "insert-mode typing must reach the buffer, got {:?}",
        editor_text(&app, &mut cx)
    );
    vim_key(&mut cx, "escape");
    assert_eq!(vim_mode::mode(), vim_mode::VimMode::Normal);
    cleanup_temp_md(&path);
}

/// The small-vim motion table moves the cursor to the documented
/// offsets (pure-core semantics verified end-to-end).
#[gpui::test]
fn vim_motions_move_the_cursor(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = vim_setup(
        &app,
        &mut cx,
        "hello world\nsecond line\n",
        "vim-motions.md",
    );
    vim_key(&mut cx, "w");
    assert_eq!(editor_cursor(&app, &mut cx), 6, "w → next word start");
    vim_key(&mut cx, "0");
    assert_eq!(editor_cursor(&app, &mut cx), 0, "0 → line start");
    vim_key(&mut cx, "$");
    assert_eq!(editor_cursor(&app, &mut cx), 11, "$ → line end");
    vim_key(&mut cx, "G");
    assert_eq!(
        editor_cursor(&app, &mut cx),
        editor_text(&app, &mut cx).len(),
        "G → document end"
    );
    vim_key(&mut cx, "g");
    vim_key(&mut cx, "g");
    assert_eq!(editor_cursor(&app, &mut cx), 0, "gg → document start");
    vim_key(&mut cx, "j");
    assert_eq!(editor_cursor(&app, &mut cx), 12, "j → one line down");
    vim_key(&mut cx, "k");
    assert_eq!(editor_cursor(&app, &mut cx), 0, "k → one line up");
    vim_key(&mut cx, "e");
    assert_eq!(editor_cursor(&app, &mut cx), 4, "e → word end");
    vim_key(&mut cx, "b");
    assert_eq!(editor_cursor(&app, &mut cx), 0, "b → previous word start");
    cleanup_temp_md(&path);
}

/// G2 regression (REQ-006): every motion composes with a pending
/// operator — `dj` deletes down to the next line instead of leaving
/// the operator armed while the cursor merely moves.
#[gpui::test]
fn vim_dj_composes_operator_with_motion(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = vim_setup(&app, &mut cx, "hello world\nsecond line\n", "vim-dj.md");
    vim_key(&mut cx, "d");
    vim_key(&mut cx, "j");
    assert_eq!(
        editor_text(&app, &mut cx),
        "second line\n",
        "dj deletes to the line below"
    );
    assert_eq!(vim_mode::mode(), vim_mode::VimMode::Normal);
    cleanup_temp_md(&path);
}

/// G4 regression: space is vim's `l` (move right), not `h`.
#[gpui::test]
fn vim_space_moves_right(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = vim_setup(&app, &mut cx, "hello\n", "vim-space.md");
    vim_key(&mut cx, "space");
    assert_eq!(editor_cursor(&app, &mut cx), 1, "space → next char (l)");
    cleanup_temp_md(&path);
}

/// G3 regression: a backwards visual selection collapses to the
/// selection start (min of anchor and head), not to the anchor — the
/// old collapse landed past the deleted text.
#[gpui::test]
fn vim_backward_visual_delete_collapses_to_start(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = vim_setup(&app, &mut cx, "hello world\nsecond line\n", "vim-vbd.md");
    vim_key(&mut cx, "w"); // cursor → 6 (word start)
    vim_key(&mut cx, "v"); // anchor = 6
    vim_key(&mut cx, "b"); // head → 0 (backwards selection 0..6)
    vim_key(&mut cx, "d");
    assert_eq!(
        editor_text(&app, &mut cx),
        "world\nsecond line\n",
        "the backwards selection is deleted"
    );
    assert_eq!(
        editor_cursor(&app, &mut cx),
        0,
        "the collapse lands on the selection start, not the anchor (6)"
    );
    cleanup_temp_md(&path);
}

/// `dw` removes the word, leaves the system clipboard untouched, and
/// the undo/dirty flows behave like the built-in keys.
#[gpui::test]
fn vim_dw_deletes_word_and_undo_restores(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = vim_setup(&app, &mut cx, "hello world\nsecond line\n", "vim-dw.md");
    seed_clipboard(&mut cx, "SENTINEL");
    assert!(!editor_dirty(&app, &mut cx), "a fresh file is clean");
    vim_key(&mut cx, "d");
    vim_key(&mut cx, "w");
    assert_eq!(
        editor_text(&app, &mut cx),
        "world\nsecond line\n",
        "dw removes the word"
    );
    assert!(editor_dirty(&app, &mut cx), "the edit dirties the document");
    assert_eq!(
        clipboard_text(&mut cx).as_deref(),
        Some("SENTINEL"),
        "d must not clobber the system clipboard"
    );
    undo_last(&mut cx);
    assert_eq!(editor_text(&app, &mut cx), "hello world\nsecond line\n");
    assert!(
        !editor_dirty(&app, &mut cx),
        "undo restores the clean state"
    );
    cleanup_temp_md(&path);
}

/// `dd` deletes the whole line (dirty dot appears), undo restores it.
#[gpui::test]
fn vim_dd_deletes_line_and_undo_restores(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = vim_setup(&app, &mut cx, "hello world\nsecond line\n", "vim-dd.md");
    vim_key(&mut cx, "d");
    vim_key(&mut cx, "d");
    assert_eq!(
        editor_text(&app, &mut cx),
        "second line\n",
        "dd deletes the line"
    );
    draw_frame(&app, &mut cx);
    assert!(
        cx.debug_bounds("docbar-dirty-dot").is_some(),
        "the dirty dot must appear after an edit"
    );
    undo_last(&mut cx);
    assert_eq!(editor_text(&app, &mut cx), "hello world\nsecond line\n");
    draw_frame(&app, &mut cx);
    assert!(
        cx.debug_bounds("docbar-dirty-dot").is_none(),
        "undo must restore the clean state (dirty dot gone)"
    );
    cleanup_temp_md(&path);
}

/// `y` + motion copies through the built-in Copy, collapses to the
/// anchor, and `p` pastes from the system clipboard.
#[gpui::test]
fn vim_yank_then_paste_round_trip(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = vim_setup(&app, &mut cx, "hello world\n", "vim-yp.md");
    vim_key(&mut cx, "y");
    vim_key(&mut cx, "w");
    assert_eq!(
        clipboard_text(&mut cx).as_deref(),
        Some("hello "),
        "y+motion copies the selected range"
    );
    assert_eq!(vim_mode::mode(), vim_mode::VimMode::Normal);
    assert_eq!(
        editor_cursor(&app, &mut cx),
        0,
        "the yank collapses to the anchor"
    );
    vim_key(&mut cx, "p");
    assert_eq!(
        editor_text(&app, &mut cx),
        "hello hello world\n",
        "p pastes at the cursor"
    );
    cleanup_temp_md(&path);
}

/// `yy` copies the whole line and returns to Normal.
#[gpui::test]
fn vim_yy_copies_the_line(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = vim_setup(&app, &mut cx, "hello world\nsecond line\n", "vim-yy.md");
    vim_key(&mut cx, "y");
    vim_key(&mut cx, "y");
    assert_eq!(
        clipboard_text(&mut cx).as_deref(),
        Some("hello world\n"),
        "yy copies the full line"
    );
    assert_eq!(vim_mode::mode(), vim_mode::VimMode::Normal);
    assert_eq!(editor_text(&app, &mut cx), "hello world\nsecond line\n");
    cleanup_temp_md(&path);
}

/// Visual mode: `v j` extends the selection, `y` copies it, and the
/// selection collapses to the anchor in Normal.
#[gpui::test]
fn vim_visual_y_copies_and_collapses(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = vim_setup(&app, &mut cx, "hello world\nsecond line\n", "vim-vy.md");
    vim_key(&mut cx, "v");
    assert_eq!(vim_mode::mode(), vim_mode::VimMode::Visual);
    vim_key(&mut cx, "j");
    vim_key(&mut cx, "y");
    assert_eq!(vim_mode::mode(), vim_mode::VimMode::Normal);
    assert_eq!(
        clipboard_text(&mut cx).as_deref(),
        Some("hello world\n"),
        "visual y copies the anchor..target selection"
    );
    assert_eq!(editor_text(&app, &mut cx), "hello world\nsecond line\n");
    assert_eq!(
        editor_cursor(&app, &mut cx),
        0,
        "the selection collapses to the anchor"
    );
    cleanup_temp_md(&path);
}

/// Visual `d` deletes the selection.
#[gpui::test]
fn vim_visual_d_deletes_selection(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = vim_setup(&app, &mut cx, "hello world\nsecond line\n", "vim-vd.md");
    vim_key(&mut cx, "v");
    vim_key(&mut cx, "j");
    vim_key(&mut cx, "d");
    assert_eq!(vim_mode::mode(), vim_mode::VimMode::Normal);
    assert_eq!(editor_text(&app, &mut cx), "second line\n");
    cleanup_temp_md(&path);
}

/// `x` deletes the character under the cursor without touching the
/// system clipboard.
#[gpui::test]
fn vim_x_deletes_char_without_clipboard(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = vim_setup(&app, &mut cx, "hello\n", "vim-x.md");
    seed_clipboard(&mut cx, "SENTINEL");
    vim_key(&mut cx, "x");
    assert_eq!(editor_text(&app, &mut cx), "ello\n");
    assert_eq!(
        clipboard_text(&mut cx).as_deref(),
        Some("SENTINEL"),
        "x must not clobber the system clipboard"
    );
    cleanup_temp_md(&path);
}

/// `o` opens the line below and enters Insert mode; typing lands on
/// the new line.
#[gpui::test]
fn vim_o_opens_line_below_in_insert(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = vim_setup(&app, &mut cx, "first\nsecond\n", "vim-o.md");
    vim_key(&mut cx, "o");
    assert_eq!(vim_mode::mode(), vim_mode::VimMode::Insert);
    vim_key(&mut cx, "z");
    assert_eq!(
        editor_text(&app, &mut cx),
        "first\nz\nsecond\n",
        "o opens the line below and insert typing lands there"
    );
    cleanup_temp_md(&path);
}

/// C3/D10: while an overlay is up the vim mode is inert — Escape
/// dismisses the overlay (CancelMenu) instead of touching the mode,
/// and the chip hides.
#[gpui::test]
fn vim_overlay_escape_closes_overlay_not_vim(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = vim_setup(&app, &mut cx, "hello world\n", "vim-overlay.md");
    open_settings(&app, &mut cx);
    cx.run_until_parked();
    draw_frame(&app, &mut cx);
    assert!(
        cx.debug_bounds("vim-mode-chip").is_none(),
        "the chip hides while the settings overlay is up"
    );
    vim_key(&mut cx, "escape");
    let settings_open = cx.update(|_, app_cx| app.read(app_cx).settings_open);
    assert!(!settings_open, "Escape must dismiss the overlay");
    assert_eq!(vim_mode::mode(), vim_mode::VimMode::Normal);
    draw_frame(&app, &mut cx);
    assert!(
        cx.debug_bounds("vim-mode-chip").is_some(),
        "the chip returns once the overlay closes"
    );
    cleanup_temp_md(&path);
}

/// C3: with the document editor unfocused (shell focus) the vim mode
/// is inert — keystrokes keep their plain behavior and the chip hides.
#[gpui::test]
fn vim_inert_when_editor_unfocused(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = vim_setup(&app, &mut cx, "hello world\n", "vim-inert.md");
    focus_shell(&app, &mut cx);
    vim_key(&mut cx, "d");
    vim_key(&mut cx, "w");
    assert_eq!(
        editor_text(&app, &mut cx),
        "hello world\n",
        "vim must stay inert while the editor is unfocused"
    );
    assert_eq!(vim_mode::mode(), vim_mode::VimMode::Normal);
    draw_frame(&app, &mut cx);
    assert!(cx.debug_bounds("vim-mode-chip").is_none());
    cleanup_temp_md(&path);
}

/// Disarm on preset switch: the modal state resets and the keys stop
/// being consumed; re-arming starts from Normal.
#[gpui::test]
fn vim_preset_switch_disarms(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = vim_setup(&app, &mut cx, "hello world\n", "vim-disarm.md");
    vim_key(&mut cx, "i");
    assert_eq!(vim_mode::mode(), vim_mode::VimMode::Insert);
    select_preset(&app, &mut cx, PresetId::Default);
    cx.run_until_parked();
    draw_frame(&app, &mut cx);
    assert!(
        cx.debug_bounds("vim-mode-chip").is_none(),
        "the chip hides on disarm"
    );
    // Under the Default preset the key reaches the keymap/typing path
    // (the interceptor resets the state and lets it propagate).
    vim_key(&mut cx, "x");
    assert_eq!(
        vim_mode::mode(),
        vim_mode::VimMode::Normal,
        "the state machine resets on disarm"
    );
    assert!(
        editor_text(&app, &mut cx).starts_with('x'),
        "the disarmed keystroke must type through, got {:?}",
        editor_text(&app, &mut cx)
    );
    select_preset(&app, &mut cx, PresetId::Vim);
    cx.run_until_parked();
    draw_frame(&app, &mut cx);
    assert!(
        cx.debug_bounds("vim-mode-chip").is_some(),
        "re-arming shows the chip again"
    );
    assert_eq!(vim_mode::mode(), vim_mode::VimMode::Normal);
    cleanup_temp_md(&path);
}
// ----- Issue #200: keybindings M2 — effective table + inline capture ---

/// Issue #200 acceptance: with Settings open, every one of the 43
/// catalog actions renders a `keybinding-row-<action>` row probe with
/// its `keybinding-capture-<action>` / `keybinding-restore-<action>`
/// affordances (the full-visibility centre-click contract via
/// `scroll_probe_into_panel`), plus the `keybinding-search` filter.
#[gpui::test]
fn keybinding_table_renders_every_catalog_action(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);
    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    select_settings_tab(&app, cx, "settings-tab-keybindings");

    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-search");
    assert!(
        cx.debug_bounds("keybinding-search").is_some(),
        "the search filter probe renders"
    );

    for action in crate::keybindings::CATALOG {
        let row = Box::leak(format!("keybinding-row-{action}").into_boxed_str());
        scroll_probe_into_panel(&app, cx, "settings-content", row);
        assert!(cx.debug_bounds(row).is_some(), "missing row probe {row:?}");
        let capture = Box::leak(format!("keybinding-capture-{action}").into_boxed_str());
        assert!(
            cx.debug_bounds(capture).is_some(),
            "missing capture probe {capture:?}"
        );
        let restore = Box::leak(format!("keybinding-restore-{action}").into_boxed_str());
        assert!(
            cx.debug_bounds(restore).is_some(),
            "missing restore probe {restore:?}"
        );
    }
}

/// The recording state the capture probes drive — read straight off
/// the shell so the tests assert state, not pixels.
fn recording_action(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, app_cx| {
        app.read(app_cx)
            .keybinding_capture
            .recording()
            .map(str::to_string)
    })
}

/// Issue #200 acceptance: click a key cell → `Recording…`; a chord
/// owned by another action is rejected inline (the row keeps
/// recording); a free chord is captured, written into the live
/// in-memory draft, and rebuilt into the running keymap.
#[gpui::test]
fn keybinding_capture_conflict_then_free_chord_applies_live(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);
    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    select_settings_tab(&app, cx, "settings-tab-keybindings");

    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-capture-Copy");
    click_probe(cx, "keybinding-capture-Copy");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert_eq!(
        recording_action(&app, cx),
        Some("Copy".to_string()),
        "the Copy row records"
    );

    // `ctrl-v` is Paste's built-in chord: rejected inline, recording
    // continues (Decision 4).
    cx.simulate_keystrokes("ctrl-v");
    cx.run_until_parked();
    draw_frame(&app, cx);
    let hint = cx.update(|_, app_cx| app.read(app_cx).keybinding_capture_hint.clone());
    assert_eq!(
        hint.as_deref(),
        Some("이 키는 이미 Paste가 사용 중"),
        "the inline conflict hint names the owning action"
    );
    assert_eq!(
        recording_action(&app, cx),
        Some("Copy".to_string()),
        "the row keeps recording after a rejected chord"
    );

    // A free chord is captured, applied live to the draft, and the
    // running keymap answers `ctrl-k` with Copy while the editor
    // context is registered.
    cx.simulate_keystrokes("ctrl-k");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert_eq!(
        recording_action(&app, cx),
        None,
        "the accepted chord exits the recording state"
    );
    let user = cx.update(|_, _| crate::keymap_layer::active_user_bindings());
    assert!(
        user.iter()
            .any(|b| b.keys == "ctrl-k" && b.action.as_ref() == "Copy"),
        "the draft carries the captured override: {user:?}"
    );
    let registered = cx.update(|_, app_cx| {
        app_cx
            .key_bindings()
            .borrow()
            .bindings()
            .filter(|b| {
                b.predicate().map(|p| p.to_string()).as_deref() == Some("Input")
                    && b.keystrokes()
                        .iter()
                        .any(|k| crate::keymap_layer::keystroke_to_string(k.inner()) == "ctrl-k")
            })
            .map(|b| b.action().name().to_string())
            .collect::<Vec<_>>()
    });
    assert!(
        registered.iter().any(|n| n.ends_with("::Copy")),
        "the live keymap rebuilt: {registered:?}"
    );
}

/// Issue #200 / DESIGN §5.2: one Escape cancels the capture and keeps
/// the Settings panel open; a second Escape closes it.
#[gpui::test]
fn escape_cancels_capture_without_closing_settings(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);
    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    select_settings_tab(&app, cx, "settings-tab-keybindings");

    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-capture-Copy");
    click_probe(cx, "keybinding-capture-Copy");
    cx.run_until_parked();
    assert_eq!(recording_action(&app, cx), Some("Copy".to_string()));

    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert_eq!(
        recording_action(&app, cx),
        None,
        "the first Escape cancels the capture"
    );
    assert!(
        settings_open(&app, cx),
        "the first Escape does not close Settings"
    );

    // The second Escape (now idle) closes the panel. Headless key
    // events with no focused dispatch path do not reach the
    // `CancelMenu` keybinding — the existing settings suite models the
    // close through the action dispatch (issue #100 item 5 test); the
    // production key path rides the same handler.
    cx.dispatch_action(CancelMenu);
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(
        !settings_open(&app, cx),
        "the second Escape closes the Settings panel"
    );
}

/// Issue #200: per-action Restore drops the action's in-memory user
/// overrides; the shadowed chord falls back to the built-in layer and
/// the live keymap rebuilds.
#[gpui::test]
fn restore_keybinding_drops_the_user_override(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);
    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    select_settings_tab(&app, cx, "settings-tab-keybindings");

    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-capture-Copy");
    click_probe(cx, "keybinding-capture-Copy");
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-k");
    cx.run_until_parked();
    draw_frame(&app, cx);
    let user = cx.update(|_, _| crate::keymap_layer::active_user_bindings());
    assert!(
        user.iter()
            .any(|b| b.keys == "ctrl-k" && b.action.as_ref() == "Copy"),
        "precondition: the override is in the draft"
    );

    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-restore-Copy");
    click_probe(cx, "keybinding-restore-Copy");
    cx.run_until_parked();
    draw_frame(&app, cx);
    let user = cx.update(|_, _| crate::keymap_layer::active_user_bindings());
    assert!(
        !user.iter().any(|b| b.action.as_ref() == "Copy"),
        "Restore removed the Copy overrides: {user:?}"
    );
    let rows = cx.update(|_, _| crate::keymap_layer::effective_rows());
    let copy = rows.iter().find(|r| r.action == "Copy").expect("Copy row");
    assert!(
        copy.chords
            .iter()
            .any(|c| c.keys == "ctrl-c" && c.source == crate::keybinding_editor::Source::BuiltIn),
        "the built-in chord returned: {copy:?}"
    );
}

/// Issue #200 / Decision 5: under the Vim preset the table shows the
/// read-only banner and the key cells stop recording.
#[gpui::test]
fn vim_preset_shows_read_only_banner_and_blocks_capture(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);
    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    select_settings_tab(&app, cx, "settings-tab-keybindings");

    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, cx| {
            shell.select_keybinding_preset(crate::keybindings::PresetId::Vim, cx)
        })
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-vim-banner");
    assert!(
        cx.debug_bounds("keybinding-vim-banner").is_some(),
        "the Vim banner renders"
    );

    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-capture-Copy");
    click_probe(cx, "keybinding-capture-Copy");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert_eq!(
        recording_action(&app, cx),
        None,
        "rows stay read-only under the Vim preset"
    );
}

/// Issue #200: the search filter input prunes the table live — typing
/// into `keybinding-search` leaves only matching action rows.
#[gpui::test]
fn keybinding_search_filter_prunes_rows(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);
    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    select_settings_tab(&app, cx, "settings-tab-keybindings");

    let input = cx.update(|_, app_cx| app.read(app_cx).keybinding_search_input.clone());
    let Some(input) = input else {
        panic!("the search input entity exists");
    };
    cx.update(|window, app_cx| {
        input.update(app_cx, |state, state_cx| state.focus(window, state_cx));
    });
    cx.simulate_keystrokes("past");
    cx.run_until_parked();
    draw_frame(&app, cx);

    let filter = cx.update(|_, app_cx| app.read(app_cx).keybinding_search.clone());
    assert_eq!(filter, "past", "the input mirrors into the filter field");
    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-row-Paste");
    assert!(
        cx.debug_bounds("keybinding-row-Paste").is_some(),
        "the matching row stays"
    );
    assert!(
        cx.debug_bounds("keybinding-row-Copy").is_none(),
        "non-matching rows are pruned"
    );
}

/// Review G1 (PR #208): a keystroke consumed by the capture state
/// machine must not also fire its editor action. `ctrl-w` is
/// CloseFile's built-in chord — while a row records, the capture
/// interceptor stops propagation for every outcome, so the document
/// stays open whether the chord conflicts or is accepted.
#[gpui::test]
fn captured_chord_does_not_fire_close_file(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);

    let file = write_temp_md("g1-capture.md", "# g1\n");
    open_file(&app, cx, &file);
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(
        cx.update(|_, app_cx| app.read(app_cx).document.is_some()),
        "precondition: the document is open"
    );

    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    select_settings_tab(&app, cx, "settings-tab-keybindings");

    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-capture-Copy");
    click_probe(cx, "keybinding-capture-Copy");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert_eq!(recording_action(&app, cx), Some("Copy".to_string()));

    cx.simulate_keystrokes("ctrl-w");
    cx.run_until_parked();
    draw_frame(&app, cx);

    assert!(
        cx.update(|_, app_cx| app.read(app_cx).document.is_some()),
        "G1: CloseFile must not fire for a keystroke consumed by capture"
    );
    cleanup_temp_md(&file);
}

/// Review G2 (PR #208): closing the Settings overlay cancels an
/// in-flight capture — a stale Recording state must not survive the
/// close (it would silently block Ctrl-S and repaint its row
/// highlight on the next open).
#[gpui::test]
fn closing_settings_cancels_inflight_capture(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);
    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    select_settings_tab(&app, cx, "settings-tab-keybindings");

    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-capture-Copy");
    click_probe(cx, "keybinding-capture-Copy");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert_eq!(recording_action(&app, cx), Some("Copy".to_string()));

    // The `⚙` toggle closes the overlay through `close_settings`.
    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(!settings_open(&app, cx), "the ⚙ click closes the overlay");
    assert_eq!(
        recording_action(&app, cx),
        None,
        "G2: close_settings cancels the in-flight capture"
    );
}

/// Review G2 (PR #208): switching the preset to Vim cancels an
/// in-flight capture — under Vim the rows are read-only and the
/// interceptor idles, so a surviving Recording state would freeze
/// (stale highlight + the Ctrl-S guard).
#[gpui::test]
fn switching_to_vim_cancels_inflight_capture(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);
    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    select_settings_tab(&app, cx, "settings-tab-keybindings");

    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-capture-Copy");
    click_probe(cx, "keybinding-capture-Copy");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert_eq!(recording_action(&app, cx), Some("Copy".to_string()));

    select_preset(&app, cx, PresetId::Vim);
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert_eq!(
        recording_action(&app, cx),
        None,
        "G2: the Vim switch cancels the in-flight capture"
    );
}

/// Review G2 (PR #208): the Ctrl-S recording guard only applies while
/// Settings is open — a stale Recording state must never silently
/// swallow a document save once the overlay has closed.
#[gpui::test]
fn save_guard_ignores_stale_recording_when_settings_closed(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);

    let file = write_temp_md("g2-save.md", "# g2\n");
    open_file(&app, cx, &file);
    make_dirty(&app, cx);
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(
        cx.update(|_, app_cx| app.read(app_cx).is_dirty(app_cx)),
        "precondition: the document is dirty"
    );

    // A stale recording state left behind by a closed overlay.
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, _| {
            shell.keybinding_capture =
                crate::keybinding_editor::CaptureState::Recording("Copy".to_string());
        })
    });
    cx.dispatch_action(SaveFile);
    cx.run_until_parked();
    draw_frame(&app, cx);

    assert!(
        !cx.update(|_, app_cx| app.read(app_cx).is_dirty(app_cx)),
        "G2: Ctrl-S saves the document despite the stale recording state"
    );
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "dirty buffer",
        "the saved text landed on disk"
    );
    cleanup_temp_md(&file);
}

// ---------------------------------------------------------------------------
// Issue #201 (M3): explicit save, dirty state, and the Save / Discard
// prompt. The capture / Restore edits stay in memory (Decision 3) —
// the file is written only by the Save button, Ctrl-S / Cmd-S while
// Settings is open, or the prompt's Save arm.
// ---------------------------------------------------------------------------

/// Issue #201 acceptance: a captured override shows the
/// `keybinding-dirty-badge` + an actionable `keybinding-save-button`;
/// clicking Save writes the draft + preset to `keybindings.toml`,
/// clears the dirty state (the badge disappears), and shows the saved
/// indicator in the panel footer.
#[gpui::test]
fn keybinding_save_button_writes_file_and_clears_dirty(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);
    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    select_settings_tab(&app, cx, "settings-tab-keybindings");

    // Capture a free chord: the draft goes dirty, nothing touches
    // the disk yet.
    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-capture-Copy");
    click_probe(cx, "keybinding-capture-Copy");
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-k");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(
        cx.update(|_, _| crate::keymap_layer::is_dirty()),
        "the captured override marks the draft dirty"
    );
    assert!(
        !keybindings_toml_path().exists(),
        "no file write before the explicit save"
    );

    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-dirty-badge");
    assert!(
        cx.debug_bounds("keybinding-dirty-badge").is_some(),
        "the dirty badge renders while dirty"
    );
    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-save-button");
    click_probe(cx, "keybinding-save-button");
    cx.run_until_parked();
    draw_frame(&app, cx);

    let contents = fs::read_to_string(keybindings_toml_path()).expect("the save writes the file");
    assert!(contents.contains("ctrl-k") && contents.contains("Copy"), "{contents}");
    assert!(
        !cx.update(|_, _| crate::keymap_layer::is_dirty()),
        "the save advances the baseline (dirty → clean)"
    );
    assert!(
        cx.debug_bounds("keybinding-dirty-badge").is_none(),
        "the badge disappears once clean"
    );
    assert!(
        cx.debug_bounds("settings-message").is_some(),
        "the saved indicator renders in the panel footer"
    );
}

/// Issue #201 acceptance: capture and Restore edits never write the
/// file — only the explicit Save does. Seeded with one file entry, the
/// test captures a second override, Restores the seeded action, then
/// saves: the file keeps its comments, carries only the captured
/// entry, and drops the restored one.
#[gpui::test]
fn capture_then_restore_write_no_file_until_save(cx: &mut TestAppContext) {
    let _isolation = ConfigIsolation::install();
    write_keybindings_toml(
        "# keep me\npreset = \"default\"\n[[binding]]\nkeys = \"ctrl-alt-right\"\naction = \"MoveToNextWord\"\n",
    );
    seed_in(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);
    open_settings(&app, cx);
    draw_frame(&app, cx);
    select_settings_tab(&app, cx, "settings-tab-keybindings");

    // Capture a second override (dirty), then Restore the seeded
    // action — both edit the draft only.
    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-capture-Copy");
    click_probe(cx, "keybinding-capture-Copy");
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-k");
    cx.run_until_parked();
    draw_frame(&app, cx);
    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-restore-MoveToNextWord");
    click_probe(cx, "keybinding-restore-MoveToNextWord");
    cx.run_until_parked();
    draw_frame(&app, cx);

    let user = cx.update(|_, _| crate::keymap_layer::active_user_bindings());
    assert!(
        !user.iter()
            .any(|b| b.action.as_ref() == "MoveToNextWord"),
        "the Restore removed the seeded entry live: {user:?}"
    );
    assert!(
        user.iter()
            .any(|b| b.keys == "ctrl-k" && b.action.as_ref() == "Copy"),
        "the captured override stays in the draft: {user:?}"
    );

    assert!(
        cx.update(|_, _| crate::keymap_layer::is_dirty()),
        "capture + Restore leave the draft dirty"
    );
    let contents = fs::read_to_string(keybindings_toml_path()).unwrap();
    assert_eq!(
        contents,
        "# keep me\npreset = \"default\"\n[[binding]]\nkeys = \"ctrl-alt-right\"\naction = \"MoveToNextWord\"\n",
        "no file write before the explicit save"
    );

    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-save-button");
    click_probe(cx, "keybinding-save-button");
    cx.run_until_parked();
    draw_frame(&app, cx);

    let contents = fs::read_to_string(keybindings_toml_path()).unwrap();
    assert!(contents.contains("# keep me"), "comments survive: {contents}");
    assert!(contents.contains("ctrl-k") && contents.contains("Copy"), "{contents}");
    assert!(
        !contents.contains("ctrl-alt-right"),
        "the restored entry is gone from the draft: {contents}"
    );
}

/// Issue #201 acceptance: while Settings is open, `Ctrl-S` / `Cmd-S`
/// (`SaveFile`) saves the keybindings, not the Markdown document —
/// and while a row records, `SaveFile` is consumed by the capture
/// guard and never writes anything.
#[gpui::test]
fn save_file_action_saves_keybindings_while_settings_open(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);
    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    select_settings_tab(&app, cx, "settings-tab-keybindings");

    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-capture-Copy");
    click_probe(cx, "keybinding-capture-Copy");
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-k");
    cx.run_until_parked();
    draw_frame(&app, cx);

    // Ctrl-S with Settings open (not recording): the keybindings
    // save — the document path never runs.
    cx.dispatch_action(SaveFile);
    cx.run_until_parked();
    draw_frame(&app, cx);
    let contents = fs::read_to_string(keybindings_toml_path()).expect("Ctrl-S saved the keybindings");
    assert!(contents.contains("ctrl-k") && contents.contains("Copy"), "{contents}");
    assert!(
        settings_open(&app, cx),
        "the keybindings save does not close Settings"
    );

    // Recording again: Ctrl-S is the capture's reserved chord — the
    // SaveFile action is dropped by the recording guard and the file
    // stays exactly as it was.
    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-capture-Paste");
    click_probe(cx, "keybinding-capture-Paste");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert_eq!(recording_action(&app, cx), Some("Paste".to_string()));
    cx.dispatch_action(SaveFile);
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert_eq!(
        fs::read_to_string(keybindings_toml_path()).unwrap(),
        contents,
        "SaveFile during Recording… writes nothing"
    );
    cx.dispatch_action(CancelMenu);
    cx.run_until_parked();
}

/// Review G1 (PR #209): `SaveFile` is the keybindings save only while
/// the Keybindings tab is active — on any other Settings tab it keeps
/// its document meaning (issue #201 acceptance scopes the shortcut to
/// the active tab).
#[gpui::test]
fn save_file_action_on_other_tabs_keeps_the_document_save(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);
    let file = write_temp_md("g1-tab-routing.md", "# g1\n");
    open_file(&app, cx, &file);
    make_dirty(&app, cx);
    cx.run_until_parked();
    draw_frame(&app, cx);

    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    // Stage a keybinding override on the Keybindings tab, then move
    // back to General — the draft stays dirty.
    select_settings_tab(&app, cx, "settings-tab-keybindings");
    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-capture-Copy");
    click_probe(cx, "keybinding-capture-Copy");
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-k");
    cx.run_until_parked();
    draw_frame(&app, cx);
    select_settings_tab(&app, cx, "settings-tab-general");
    cx.run_until_parked();
    draw_frame(&app, cx);

    // Ctrl-S on the General tab: the document save — the keybindings
    // draft stays dirty and no keybindings file appears.
    cx.dispatch_action(SaveFile);
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(
        !cx.update(|_, app_cx| app.read(app_cx).is_dirty(app_cx)),
        "G1: the document saved on a non-Keybindings tab"
    );
    assert!(
        cx.update(|_, _| crate::keymap_layer::is_dirty()),
        "the keybindings draft was left untouched"
    );
    assert!(
        !keybindings_toml_path().exists(),
        "no keybindings write outside the Keybindings tab"
    );

    // The Keybindings tab keeps the keybindings save.
    select_settings_tab(&app, cx, "settings-tab-keybindings");
    cx.run_until_parked();
    draw_frame(&app, cx);
    cx.dispatch_action(SaveFile);
    cx.run_until_parked();
    draw_frame(&app, cx);
    let contents = fs::read_to_string(keybindings_toml_path()).expect("the keybindings save");
    assert!(contents.contains("ctrl-k") && contents.contains("Copy"), "{contents}");
    cleanup_temp_md(&file);
}

/// Review G2/G3 (PR #209): a scrim click while the keybinding draft
/// is dirty routes through `request_close_settings` — the Save /
/// Discard prompt guards the close, and the prompt is visible from
/// any tab (the dirty close switches to the Keybindings tab).
#[gpui::test]
fn scrim_click_while_dirty_prompts_and_switches_tab(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);
    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    select_settings_tab(&app, cx, "settings-tab-keybindings");

    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-capture-Copy");
    click_probe(cx, "keybinding-capture-Copy");
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-k");
    cx.run_until_parked();
    draw_frame(&app, cx);

    // Move away from the Keybindings tab: a dirty close from here
    // used to drop the staged edits (scrim) or hide the prompt (G3).
    select_settings_tab(&app, cx, "settings-tab-general");
    cx.run_until_parked();
    draw_frame(&app, cx);

    // A scrim click outside the centered overlay.
    let overlay = cx
        .debug_bounds("settings-overlay")
        .expect("overlay probe");
    let point = Point::new(
        px(px_f32(overlay.origin.x) / 2.0),
        px(px_f32(overlay.origin.y) + px_f32(overlay.size.height) / 2.0),
    );
    cx.simulate_click(point, Modifiers::none());
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(settings_open(&app, cx), "G2: the dirty scrim close is guarded");
    assert_eq!(
        cx.update(|_, app_cx| format!("{:?}", app.read(app_cx).settings_tab)),
        "Keybindings",
        "G3: the close prompt switches to the Keybindings tab"
    );
    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-discard-prompt");
    assert!(
        cx.debug_bounds("keybinding-discard-prompt").is_some(),
        "the Save / Discard prompt renders after the tab switch"
    );

    // Discard resolves the guard and closes.
    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-discard-discard");
    click_probe(cx, "keybinding-discard-discard");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(!settings_open(&app, cx), "Discard then closes Settings");
}

/// Issue #201 acceptance: closing Settings (Escape) while the draft is
/// dirty shows the Save / Discard prompt instead of closing; Discard
/// reverts the live draft to the last saved/loaded state and then
/// closes.
#[gpui::test]
fn dirty_close_prompts_and_discard_reverts(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);
    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    select_settings_tab(&app, cx, "settings-tab-keybindings");

    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-capture-Copy");
    click_probe(cx, "keybinding-capture-Copy");
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-k");
    cx.run_until_parked();
    draw_frame(&app, cx);

    // Escape (the `CancelMenu` close path) prompts instead of closing.
    cx.dispatch_action(CancelMenu);
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(settings_open(&app, cx), "the dirty close is guarded");
    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-discard-prompt");
    assert!(
        cx.debug_bounds("keybinding-discard-prompt").is_some(),
        "the Save / Discard prompt renders"
    );

    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-discard-discard");
    click_probe(cx, "keybinding-discard-discard");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(!settings_open(&app, cx), "Discard then closes Settings");
    assert!(
        !cx.update(|_, _| crate::keymap_layer::is_dirty()),
        "Discard clears the dirty state"
    );
    let user = cx.update(|_, _| crate::keymap_layer::active_user_bindings());
    assert!(
        !user.iter().any(|b| b.keys == "ctrl-k"),
        "the staged override is reverted: {user:?}"
    );
    assert!(
        !keybindings_toml_path().exists(),
        "Discard never writes the file"
    );
}

/// Issue #201 acceptance: the prompt's Save arm writes the draft and
/// then closes Settings.
#[gpui::test]
fn dirty_close_prompt_save_arm_writes_and_closes(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);
    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    select_settings_tab(&app, cx, "settings-tab-keybindings");

    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-capture-Copy");
    click_probe(cx, "keybinding-capture-Copy");
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-k");
    cx.run_until_parked();
    draw_frame(&app, cx);

    // The `⚙` toggle path guards the same way.
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| shell.toggle_settings(shell_cx))
    });
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(settings_open(&app, cx), "the dirty toggle is guarded");

    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-discard-save");
    click_probe(cx, "keybinding-discard-save");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(!settings_open(&app, cx), "Save then closes Settings");
    let contents = fs::read_to_string(keybindings_toml_path()).expect("the save wrote the file");
    assert!(contents.contains("ctrl-k") && contents.contains("Copy"), "{contents}");
    assert!(
        !cx.update(|_, _| crate::keymap_layer::is_dirty()),
        "the save clears the dirty state"
    );
}

/// Issue #201 acceptance: clicking `Reload` while the draft is dirty
/// prompts Save / Discard before the re-read; Discard reverts the
/// draft, re-reads the file, and keeps Settings open.
#[gpui::test]
fn dirty_reload_prompts_before_rereading(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);
    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    select_settings_tab(&app, cx, "settings-tab-keybindings");

    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-capture-Copy");
    click_probe(cx, "keybinding-capture-Copy");
    cx.run_until_parked();
    cx.simulate_keystrokes("ctrl-k");
    cx.run_until_parked();
    draw_frame(&app, cx);

    scroll_probe_into_panel(&app, cx, "settings-content", "settings-keybindings-reload");
    click_probe(cx, "settings-keybindings-reload");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(settings_open(&app, cx), "the dirty reload is guarded");
    assert!(
        cx.update(|_, _| crate::keymap_layer::is_dirty()),
        "the reload prompt does not drop the staged edits yet"
    );
    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-discard-prompt");
    assert!(
        cx.debug_bounds("keybinding-discard-prompt").is_some(),
        "the Save / Discard prompt renders"
    );

    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-discard-discard");
    click_probe(cx, "keybinding-discard-discard");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(settings_open(&app, cx), "the reload resolution keeps Settings open");
    assert!(
        !cx.update(|_, _| crate::keymap_layer::is_dirty()),
        "Discard + reload leaves a clean state"
    );
    let user = cx.update(|_, _| crate::keymap_layer::active_user_bindings());
    assert!(
        !user.iter().any(|b| b.keys == "ctrl-k"),
        "the re-read dropped the staged override: {user:?}"
    );
}

/// Starts an IME composition in the document editor: the marked
/// (preedit) range is the state XIM/IME input sets on Linux — the
/// signal issue #204's vim bypass keys off (the keystroke-side
/// `is_ime_in_progress` heuristic stays false there, where XKB
/// populates `key_char` even mid-composition).
fn start_ime_composition(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|window, app_cx| {
        let state = app.read(app_cx).editor_state.clone();
        state.update(app_cx, |state, cx| {
            state.replace_and_mark_text_in_range(None, "ㅂ", None, window, cx);
        });
    });
    cx.run_until_parked();
}

/// Commits and clears the preedit — the editor's replace path removes
/// the marked range, so the composition ends.
fn end_ime_composition(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|window, app_cx| {
        let state = app.read(app_cx).editor_state.clone();
        state.update(app_cx, |state, cx| {
            state.replace_text_in_range(None, "", window, cx);
        });
    });
    cx.run_until_parked();
}

/// Issue #204: with an active IME composition (the editor's marked
/// preedit range), jamo-layout keystrokes bypass the vim interceptor
/// entirely — they reach the editor instead of the motion/command
/// table, and the vim mode never transitions. Without the bypass the
/// same keys move the cursor (Normal `j`) or extend the selection
/// (Visual `j`) with the buffer untouched.
#[gpui::test]
fn vim_lets_ime_composition_keys_through(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = vim_setup(&app, &mut cx, "hello world\nsecond line\n", "vim-ime.md");
    assert_eq!(vim_mode::mode(), vim_mode::VimMode::Normal);

    // ----- Normal mode: `j` must type through, not move the cursor ---
    start_ime_composition(&app, &mut cx);
    let before = editor_text(&app, &mut cx);
    vim_key(&mut cx, "j");
    assert_eq!(
        vim_mode::mode(),
        vim_mode::VimMode::Normal,
        "#204: a composing keystroke never transitions the vim mode"
    );
    assert_ne!(
        editor_text(&app, &mut cx),
        before,
        "#204: the key reaches the editor instead of vim's motion table"
    );

    // ----- Visual mode: same bypass, the mode stays Visual -----------
    end_ime_composition(&app, &mut cx);
    assert!(
        !cx.update(|_, app_cx| app
            .read(app_cx)
            .editor_state
            .read(app_cx)
            .is_composing()),
        "precondition: the composition ended"
    );
    vim_key(&mut cx, "v");
    assert_eq!(vim_mode::mode(), vim_mode::VimMode::Visual);

    start_ime_composition(&app, &mut cx);
    let before = editor_text(&app, &mut cx);
    vim_key(&mut cx, "j");
    assert_eq!(
        vim_mode::mode(),
        vim_mode::VimMode::Visual,
        "#204: a composing keystroke never leaves Visual mode"
    );
    assert_ne!(
        editor_text(&app, &mut cx),
        before,
        "#204: the composing key edits the buffer instead of extending the selection"
    );
    end_ime_composition(&app, &mut cx);
    cleanup_temp_md(&path);
}
// ---------------------------------------------------------------------------
// Issue #213 — Escape closes the editor search panel (CancelMenu).
// ---------------------------------------------------------------------------

/// Opens the document editor's search session — the same call the
/// `Search` action (Ctrl+F / Cmd+F in the editor's "Input" context)
/// reaches; the built-in `SearchPanel` shows over the document on the
/// next frame's overlay sync.
fn open_editor_search(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell
                .editor_state
                .update(shell_cx, |state, state_cx| state.open_search(false, state_cx))
        });
    });
}

/// The editor search session's panel-open flag — the condition the
/// overlay host renders the `SearchPanel` over.
fn editor_search_open(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> bool {
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        shell
            .editor_state
            .read(app_cx)
            .search_session()
            .open
    })
}

/// Whether the document editor's focus handle holds focus.
fn editor_focused(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, app_cx| {
        let shell = app.read(app_cx);
        shell
            .editor_state
            .read(app_cx)
            .focus_handle(app_cx)
            .is_focused(window)
    })
}

/// Issue #213: Escape (`CancelMenu`) closes the open editor search
/// panel and returns focus to the editor. The panel's own `Escape`
/// listener never gets the key — `main.rs` registers `CancelMenu` for
/// `escape` after `gpui_component::init` registered the base `Escape`
/// binding, and same-depth keymap ties resolve to the later
/// registration — so `on_cancel_menu` must end the session itself
/// (the panel's hide-path contract: close the session, focus the
/// editor). The regression covers the reported dead path: the session
/// is open with the document editor focused (clicking a match moved
/// focus out of the panel's input).
#[gpui::test]
fn escape_closes_editor_search_session(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = write_temp_md("search-escape.md", "alpha beta alpha\n");
    open_file(&app, &mut cx, &path);
    focus_editor(&app, &mut cx);
    draw_frame(&app, &mut cx);

    open_editor_search(&app, &mut cx);
    draw_frame(&app, &mut cx);
    assert!(editor_search_open(&app, &mut cx), "the session opens first");

    // Escape rides the real key-event path — the keymap resolves it to
    // `CancelMenu`, exactly as in production.
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    draw_frame(&app, &mut cx);

    assert!(
        !editor_search_open(&app, &mut cx),
        "Escape closes the editor search session"
    );
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        let session = shell.editor_state.read(app_cx).search_session();
        assert!(
            !session.is_active(),
            "the session deactivates — the match highlights clear"
        );
    });
    assert!(editor_focused(&app, &mut cx), "focus returns to the editor");
    cleanup_temp_md(&path);
}

/// Issue #213 / C3: while the editor search panel is open the vim mode
/// is inert even with the document editor focused — the open session
/// joins the `overlay_open` set, so Escape reaches `CancelMenu` (which
/// closes the panel) instead of the vim state machine consuming it as
/// a mode change.
#[gpui::test]
fn vim_escape_closes_open_search_panel(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = vim_setup(&app, &mut cx, "alpha beta alpha\n", "vim-search-escape.md");
    draw_frame(&app, &mut cx);

    open_editor_search(&app, &mut cx);
    draw_frame(&app, &mut cx);
    // The G1 state: the panel is open and focus has returned to the
    // document editor (clicking a match moves it out of the panel).
    focus_editor(&app, &mut cx);
    draw_frame(&app, &mut cx);
    assert!(editor_search_open(&app, &mut cx), "precondition: panel open");
    assert!(editor_focused(&app, &mut cx), "precondition: editor focused");

    vim_key(&mut cx, "escape");
    assert!(
        !editor_search_open(&app, &mut cx),
        "Escape closes the search panel while vim is inert (C3)"
    );
    cleanup_temp_md(&path);
}

// ---------------------------------------------------------------------------
// Issue #213 review G1 — the search close must not run alongside a
// higher-priority overlay: one Escape dismisses only the topmost layer.
// ---------------------------------------------------------------------------

/// Issue #213 review G1: Settings open over an open search panel (clean
/// draft) — the Escape closes Settings, and the search panel survives
/// for the next one. The pre-fix tail of `on_cancel_menu` ran the search
/// close unconditionally after the Settings/menu sweep (none of them
/// early-return), closing the panel and stealing focus to the editor
/// while the higher-priority overlay was still being dismissed.
#[gpui::test]
fn escape_with_settings_open_keeps_search_panel(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = write_temp_md("search-escape-settings.md", "alpha beta alpha\n");
    open_file(&app, &mut cx, &path);
    focus_editor(&app, &mut cx);
    draw_frame(&app, &mut cx);

    open_editor_search(&app, &mut cx);
    open_settings(&app, &mut cx);
    draw_frame(&app, &mut cx);
    assert!(editor_search_open(&app, &mut cx), "precondition: panel open");
    assert!(settings_open(&app, cx), "precondition: Settings open");
    assert!(
        !cx.update(|_, _| crate::keymap_layer::is_dirty()),
        "precondition: clean draft — Escape closes Settings directly"
    );

    // The action `escape` resolves to in production (the keymap path
    // itself is covered by `escape_closes_editor_search_session`).
    cx.dispatch_action(CancelMenu);
    cx.run_until_parked();
    draw_frame(&app, &mut cx);

    assert!(!settings_open(&app, cx), "Escape closes Settings");
    assert!(
        editor_search_open(&app, &mut cx),
        "G1: the search panel survives the Settings dismissal"
    );
    cleanup_temp_md(&path);
}

/// Issue #213 review G1 (dirty-draft arm): when the close is guarded,
/// `request_close_settings` keeps Settings open behind the Save /
/// Discard prompt — Settings still consumed the Escape, so the search
/// panel must survive too. Discarding then closes Settings; the panel
/// is still open for the next (unburdened) Escape.
#[gpui::test]
fn escape_dirty_settings_prompt_keeps_search_panel(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = write_temp_md("search-escape-dirty.md", "alpha beta alpha\n");
    open_file(&app, &mut cx, &path);
    focus_editor(&app, &mut cx);
    draw_frame(&app, &mut cx);

    open_editor_search(&app, &mut cx);
    // Dirty the keybinding draft without the capture UI — the same
    // draft write the capture path performs.
    cx.update(|_, app_cx| crate::keymap_layer::apply_user_binding("Copy", "ctrl-k", app_cx));
    open_settings(&app, &mut cx);
    draw_frame(&app, &mut cx);
    assert!(editor_search_open(&app, &mut cx), "precondition: panel open");
    assert!(settings_open(&app, cx), "precondition: Settings open");
    assert!(
        cx.update(|_, _| crate::keymap_layer::is_dirty()),
        "precondition: dirty draft — the close prompts"
    );

    cx.dispatch_action(CancelMenu);
    cx.run_until_parked();
    draw_frame(&app, &mut cx);

    assert!(settings_open(&app, cx), "the dirty close is guarded");
    cx.update(|_, app_cx| {
        assert!(
            app.read(app_cx).keybinding_prompt.is_some(),
            "the Save / Discard prompt is up"
        );
    });
    assert!(
        editor_search_open(&app, &mut cx),
        "G1: the search panel survives the guarded close"
    );

    // Discard resolves the guard and closes Settings; the panel is
    // still open — a clean Escape (no higher overlay) then closes it.
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.resolve_keybinding_prompt(false, shell_cx)
        })
    });
    cx.run_until_parked();
    draw_frame(&app, &mut cx);
    assert!(!settings_open(&app, cx), "Discard then closes Settings");
    assert!(
        editor_search_open(&app, &mut cx),
        "the panel survives the whole Settings episode"
    );
    cleanup_temp_md(&path);
}