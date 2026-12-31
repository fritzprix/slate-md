//! Issue #100: the right-side Settings panel (open/close, scrim, Escape,
//! tabs, IME warning row, theme/variant/reading-width choices).

use super::github_install::scroll_probe_into_panel;
use super::helpers::{
    cleanup_temp_md, draw_frame, editor_text, menu_message, open_file, open_settings,
    open_theme_menu, preview_theme, px_f32, seed, select_theme, themes_dir, write_temp_md,
    write_user_theme,
};
use crate::app::{SlateApp, ThemeColors};
use crate::editor_theme;
use crate::markdown_render::ReadingWidth;
use crate::recent;
use crate::theme::{self, VariantKind};
use crate::theme_manage;
use crate::theme_state::ThemeState;
use crate::ui_state::UiState;
use crate::{CancelMenu, ModeRendered};
use gpui::Focusable;
use gpui::{Entity, Modifiers, Point, TestAppContext, VisualTestContext, px};

// ----- Issue #100: the right-side Settings panel -----------------------

/// Clicks the element carrying `selector`'s debug probe (its bounds'
/// center). Issue #199: the Settings rows live inside the overlay
/// window (its scrim stops propagation outside the window), so a
/// bounds click on a laid-out row is the real interaction.
pub(super) fn click_probe(cx: &mut VisualTestContext, selector: &'static str) {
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
pub(super) fn select_settings_tab(
    app: &Entity<SlateApp>,
    cx: &mut VisualTestContext,
    tab: &'static str,
) {
    click_probe(cx, tab);
    cx.run_until_parked();
    draw_frame(app, cx);
}

/// The Settings panel's open flag.
pub(super) fn settings_open(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> bool {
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
    let column_closed = cx.debug_bounds("document-column").expect("document column");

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
    let overlay = cx.debug_bounds("settings-overlay").expect("overlay probe");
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
