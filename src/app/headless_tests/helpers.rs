//! Shared test harness for the headless suite: per-test config isolation
//! (#89), temp-file and theme fixtures (#91), render/frame probes (#95),
//! and the click-center probe. Every submodule imports from here by name.

use crate::app::SlateApp;
use crate::bundled_fonts;
use crate::editor_theme;
use crate::recent;
use crate::surfaces::{RenderView, SurfaceKind};
use crate::theme::{self, VariantKind};
use crate::theme_manage;
use crate::theme_state::ThemeState;
use crate::{
    CancelMenu, CloseFile, ExportPdf, ModeRaw, ModeRendered, ModeSplit, NewFile, OpenFolder,
    QuitApp, SaveFile,
};
use gpui::Focusable;
use gpui::{Entity, KeyBinding, Modifiers, Point, TestAppContext, VisualTestContext, px};
use gpui_component::{Theme, ThemeMode};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Unique suffix for per-test temp dirs.
static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

pub(super) fn unique_temp_dir(prefix: &str) -> PathBuf {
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
pub(super) struct ConfigIsolation {
    root: PathBuf,
}

impl ConfigIsolation {
    pub(super) fn install() -> Self {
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
pub(super) fn seed(cx: &TestAppContext) -> ConfigIsolation {
    let isolation = ConfigIsolation::install();
    seed_in(cx);
    isolation
}

/// The setup without the isolation install — tests that must write
/// `theme-state.toml` / user-theme fixtures *before* the restore step
/// (issue #91 test 7) install [`ConfigIsolation`] themselves, write the
/// fixtures, then call this.
pub(super) fn seed_in(cx: &TestAppContext) {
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
pub(super) fn write_temp_md(name: &str, text: &str) -> PathBuf {
    let dir = unique_temp_dir("slate-md-headless-file");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    fs::write(&path, text).unwrap();
    path
}

pub(super) fn cleanup_temp_md(path: &Path) {
    if let Some(parent) = path.parent() {
        let _ = fs::remove_dir_all(parent);
    }
}

/// Opens `path` through the shell's real `open_file` (the same entry
/// the explorer and link routing use).
pub(super) fn open_file(app: &Entity<SlateApp>, cx: &mut VisualTestContext, path: &Path) {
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
pub(super) fn focus_editor(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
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
pub(super) fn refresh_preview(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|_, app_cx| {
        let preview = app.read(app_cx).preview_view.clone();
        preview.update(app_cx, |pv, pv_cx| {
            pv.preview_blocks(pv_cx);
        });
    });
}

/// The text the parse cache holds, if any.
pub(super) fn parse_cache_text(
    app: &Entity<SlateApp>,
    cx: &mut VisualTestContext,
) -> Option<String> {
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
pub(super) fn editor_text(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> String {
    cx.update(|_, app_cx| {
        let editor = app.read(app_cx).editor_state.clone();
        editor.read(app_cx).text().to_string()
    })
}

// ── Issue #91: theme picker fixtures and helpers ─────────────────────

/// The themes subdir of the test config dir (created on demand).
pub(super) fn themes_dir() -> PathBuf {
    recent::config_dir()
        .expect("config dir under test override")
        .join("themes")
}

/// The TOML fixture text of a minimal valid user theme: one `[light]`
/// chrome accent override (issue #91 validation needs at least one of
/// `[light]`/`[dark]` and `#rrggbb` colors).
pub(super) fn theme_fixture(id: &str, name: &str, accent: &str) -> String {
    format!(
        "schema = 1\nid = \"{id}\"\nname = \"{name}\"\n\n[light]\n\n[light.chrome]\naccent = \"{accent}\"\n"
    )
}

/// Writes a user theme fixture into the test config dir's `themes`
/// subdir (creating it) and returns its path.
pub(super) fn write_user_theme(id: &str, name: &str, accent: &str) -> PathBuf {
    let dir = themes_dir();
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{id}{}", theme_manage::THEME_FILE_SUFFIX));
    fs::write(&path, theme_fixture(id, name, accent)).unwrap();
    path
}

/// Writes a theme fixture *outside* the config dir — an import source;
/// [`cleanup_temp_md`] removes it with its directory.
pub(super) fn write_theme_source(id: &str, name: &str, accent: &str) -> PathBuf {
    let dir = unique_temp_dir("slate-md-headless-theme-src");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{id}{}", theme_manage::THEME_FILE_SUFFIX));
    fs::write(&path, theme_fixture(id, name, accent)).unwrap();
    path
}

/// Writes an unparseable file outside the config dir — the import
/// failure fixture (issue #91 item 9: errors render, nothing changes).
pub(super) fn write_broken_theme_source() -> PathBuf {
    let dir = unique_temp_dir("slate-md-headless-theme-bad");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("broken{}", theme_manage::THEME_FILE_SUFFIX));
    fs::write(&path, "not toml [[[\n").unwrap();
    path
}

/// Opens the picker overlay state (rescans into fresh menu state).
pub(super) fn open_theme_menu(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|_, app_cx| app.update(app_cx, |shell, shell_cx| shell.open_theme_menu(shell_cx)));
}

/// The scanned user theme ids. Prefers the open picker; otherwise the
/// Settings list (issue #172 moved management feedback into Settings).
pub(super) fn menu_theme_ids(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> Vec<String> {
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
pub(super) fn menu_message(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> Option<String> {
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
pub(super) fn menu_invalid_count(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> usize {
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
pub(super) fn open_settings(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|_, app_cx| app.update(app_cx, |shell, shell_cx| shell.open_settings(shell_cx)));
}

/// Runs the real selection handler (`None` = the built-in).
pub(super) fn select_theme(app: &Entity<SlateApp>, id: Option<&str>, cx: &mut VisualTestContext) {
    cx.update(|_, app_cx| {
        let id = id.map(str::to_string);
        app.update(app_cx, |shell, shell_cx| shell.select_theme(id, shell_cx))
    });
}

/// Runs the real hover-preview handler (`None` = the built-in row;
/// issue #92 item 2).
pub(super) fn preview_theme(app: &Entity<SlateApp>, id: Option<&str>, cx: &mut VisualTestContext) {
    cx.update(|_, app_cx| {
        let id = id.map(str::to_string);
        app.update(app_cx, |shell, shell_cx| shell.preview_theme(id, shell_cx))
    });
}

/// Runs the real leave/close restore handler (issue #92 items 3–4).
pub(super) fn restore_committed_theme(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.restore_committed_theme(shell_cx)
        })
    });
}

/// Runs the real picker-close handler (catcher click / Escape / the
/// "Themes" button).
pub(super) fn close_theme_menu(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|_, app_cx| app.update(app_cx, |shell, shell_cx| shell.close_theme_menu(shell_cx)));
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
pub(super) const CARD_CHROME_PX: f32 = 26.0;

/// Card padding alone — the probed card's height overhead.
pub(super) const CARD_PADDING_PX: f32 = 24.0;

/// Full Rendered row: the 18px pencil gutter + 4px row gap between
/// the gutter and the block content cell.
pub(super) const ROW_GUTTER_GAP_PX: f32 = 22.0;

/// Forces one full window frame of the shell's root view. Notifying
/// the shell first guarantees the view tree rebuilds, so a figure
/// whose PNG just settled appears in this frame. The `PreviewView`
/// (Split Edit's pane) is a separate entity with its own cached render
/// output — notify it too, or its frame stays stale at the Pending
/// placeholder.
pub(super) fn draw_frame(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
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
pub(super) fn draw_until_figure_painted(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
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
pub(super) const SETTLE_LIMIT_ATTEMPTS: u32 = 18_000; // 180 s

#[cfg(not(windows))]
pub(super) const SETTLE_LIMIT_ATTEMPTS: u32 = 3_000; // 30 s

/// Drives the app's offline math engine until `source` resolves to
/// PNG bytes — the same pump `full_rendered_pane` runs every frame
/// (`ensure_requests` → `poll` → snapshot). The blocks are parsed
/// once (static while the file stays open), so each iteration only
/// pumps the engine instead of cloning the block tree.
pub(super) fn settle_math_png(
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
pub(super) fn png_size(bytes: &[u8]) -> (u32, u32) {
    assert!(bytes.len() > 24, "PNG too short");
    assert_eq!(&bytes[1..4], b"PNG", "not a PNG");
    (
        u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]),
        u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]),
    )
}

/// `Pixels` is opaque outside gpui; `f32::from` is its public accessor.
pub(super) fn px_f32(v: gpui::Pixels) -> f32 {
    f32::from(v)
}

/// Clicks the centre of whatever `selector` currently probes.
pub(super) fn click_center(cx: &mut VisualTestContext, selector: &'static str) {
    let b = cx.debug_bounds(selector).expect("selector probed");
    let center = Point::new(
        px(px_f32(b.origin.x) + px_f32(b.size.width) / 2.0),
        px(px_f32(b.origin.y) + px_f32(b.size.height) / 2.0),
    );
    cx.simulate_click(center, Modifiers::none());
}
