//! Issue #148 (cont.): customizer accordion, reset, dirty-edits guard,
//! layered Escape, font picker, numeric steppers, color picker, and
//! syntax picker.

use super::customizer::{
    cancel_customizer, customizer_message, customizer_state, edit_theme_customizer,
    save_customizer, set_draft_color, set_draft_typography,
};
use super::helpers::{draw_frame, seed, write_user_theme};
use super::settings::{click_probe, select_settings_tab, settings_open};
use crate::CancelMenu;
use crate::app::{ActivePicker, ColorBlock, CustomizerSection, SlateApp};
use crate::theme::{self, VariantKind};
use gpui::TestAppContext;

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

fn field_preview_bg(state: &crate::app::CustomizerState) -> String {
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
