//! Issue #200: keybindings M2 — the effective-binding table and inline
//! capture (conflicts, Escape cancel, restore, search filter).

use super::file_menu::make_dirty;
use super::github_install::scroll_probe_into_panel;
use super::helpers::{cleanup_temp_md, draw_frame, open_file, seed, write_temp_md};
use super::keybindings_section::select_preset;
use super::settings::{click_probe, select_settings_tab, settings_open};
use crate::app::SlateApp;
use crate::keybindings::PresetId;
use crate::{CancelMenu, SaveFile};
use gpui::{Entity, TestAppContext, VisualTestContext};
use std::fs;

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
pub(super) fn recording_action(
    app: &Entity<SlateApp>,
    cx: &mut VisualTestContext,
) -> Option<String> {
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
