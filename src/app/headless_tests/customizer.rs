//! Issue #148: the live Theme Customizer panel (draft edits, save/
//! cancel, variant switch, validation, syntax keys) with the #150
//! hot-reload and conflict-banner tests.

use super::helpers::{
    open_theme_menu, seed, select_theme, theme_fixture, themes_dir, write_user_theme,
};
use crate::app::{
    ColorBlock, SlateApp, ThemeColors, clear_recorded_opens, recorded_opens, sha256_hex,
};
use crate::recent;
use crate::theme::{self, VariantKind};
use crate::theme_manage;
use crate::theme_state::{THEME_STATE_FILE, ThemeState};
use crate::theme_watch::{WATCH_DEBOUNCE, WatchEvent, WatchEventKind};
use gpui::{Entity, TestAppContext, VisualTestContext};
use gpui_component::Theme;
use std::fs;
use std::time::Duration;

// ---------------------------------------------------------------------------
// Issue #148: the live Theme Customizer panel (REQ-003/REQ-004/REQ-010).
// The handlers are the test seam (the theme_menu.rs contract): every
// flow below calls the real handler the UI button would.
// ---------------------------------------------------------------------------

/// The customizer's `(theme_id, dirty)` when open.
pub(super) fn customizer_state(
    app: &Entity<SlateApp>,
    cx: &mut VisualTestContext,
) -> Option<(String, bool)> {
    cx.update(|_, app_cx| {
        app.read(app_cx)
            .theme_customizer
            .as_ref()
            .map(|state| (state.theme_id.clone(), state.dirty))
    })
}

/// The customizer's inline message line.
pub(super) fn customizer_message(
    app: &Entity<SlateApp>,
    cx: &mut VisualTestContext,
) -> Option<String> {
    cx.update(|_, app_cx| {
        app.read(app_cx)
            .theme_customizer
            .as_ref()
            .and_then(|state| state.message.clone())
    })
}

/// Runs the real `Edit` entry point on a user theme.
pub(super) fn edit_theme_customizer(app: &Entity<SlateApp>, id: &str, cx: &mut VisualTestContext) {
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
pub(super) fn cancel_customizer(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|_, app_cx| app.update(app_cx, |shell, shell_cx| shell.cancel_customizer(shell_cx)));
}

/// Runs the real Save path.
pub(super) fn save_customizer(
    app: &Entity<SlateApp>,
    cx: &mut VisualTestContext,
) -> Result<(), String> {
    cx.update(|_, app_cx| app.update(app_cx, |shell, shell_cx| shell.save_customizer(shell_cx)))
}

/// Runs one color edit through the real apply path.
pub(super) fn set_draft_color(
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
pub(super) fn set_draft_typography(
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
pub(super) fn slot_accent(cx: &mut VisualTestContext) -> Option<String> {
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
