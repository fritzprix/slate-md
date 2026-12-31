//! Issue #158: built-in presets in the Themes picker and the Settings panel.

use super::helpers::{
    ConfigIsolation, close_theme_menu, draw_frame, menu_message, menu_theme_ids, open_theme_menu,
    preview_theme, px_f32, restore_committed_theme, seed, seed_in, select_theme, themes_dir,
    unique_temp_dir, write_user_theme,
};
use super::settings::{click_probe, select_settings_tab};
use crate::app::{SlateApp, ThemeColors};
use crate::editor_theme;
use crate::recent;
use crate::theme::{self, VariantKind};
use crate::theme_manage;
use crate::theme_presets;
use crate::theme_state::{THEME_STATE_FILE, ThemeState};
use gpui::TestAppContext;
use std::fs;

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
