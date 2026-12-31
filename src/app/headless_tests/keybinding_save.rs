//! Issue #201 (M3): explicit save, dirty state, and the Save / Discard
//! prompt surfaces (scrim, dirty close/reload).

use super::file_menu::make_dirty;
use super::github_install::scroll_probe_into_panel;
use super::helpers::{
    ConfigIsolation, cleanup_temp_md, draw_frame, open_file, open_settings, px_f32, seed, seed_in,
    write_temp_md,
};
use super::keybinding_editor::recording_action;
use super::keybindings_section::{keybindings_toml_path, write_keybindings_toml};
use super::settings::{click_probe, select_settings_tab, settings_open};
use crate::app::SlateApp;
use crate::{CancelMenu, SaveFile};
use gpui::{Modifiers, Point, TestAppContext, px};
use std::fs;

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
    assert!(
        contents.contains("ctrl-k") && contents.contains("Copy"),
        "{contents}"
    );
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
    scroll_probe_into_panel(
        &app,
        cx,
        "settings-content",
        "keybinding-restore-MoveToNextWord",
    );
    click_probe(cx, "keybinding-restore-MoveToNextWord");
    cx.run_until_parked();
    draw_frame(&app, cx);

    let user = cx.update(|_, _| crate::keymap_layer::active_user_bindings());
    assert!(
        !user.iter().any(|b| b.action.as_ref() == "MoveToNextWord"),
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
    assert!(
        contents.contains("# keep me"),
        "comments survive: {contents}"
    );
    assert!(
        contents.contains("ctrl-k") && contents.contains("Copy"),
        "{contents}"
    );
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
    let contents =
        fs::read_to_string(keybindings_toml_path()).expect("Ctrl-S saved the keybindings");
    assert!(
        contents.contains("ctrl-k") && contents.contains("Copy"),
        "{contents}"
    );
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
    assert!(
        contents.contains("ctrl-k") && contents.contains("Copy"),
        "{contents}"
    );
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
    let overlay = cx.debug_bounds("settings-overlay").expect("overlay probe");
    let point = Point::new(
        px(px_f32(overlay.origin.x) / 2.0),
        px(px_f32(overlay.origin.y) + px_f32(overlay.size.height) / 2.0),
    );
    cx.simulate_click(point, Modifiers::none());
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(
        settings_open(&app, cx),
        "G2: the dirty scrim close is guarded"
    );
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
    cx.update(|_, app_cx| app.update(app_cx, |shell, shell_cx| shell.toggle_settings(shell_cx)));
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(settings_open(&app, cx), "the dirty toggle is guarded");

    scroll_probe_into_panel(&app, cx, "settings-content", "keybinding-discard-save");
    click_probe(cx, "keybinding-discard-save");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(!settings_open(&app, cx), "Save then closes Settings");
    let contents = fs::read_to_string(keybindings_toml_path()).expect("the save wrote the file");
    assert!(
        contents.contains("ctrl-k") && contents.contains("Copy"),
        "{contents}"
    );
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
    assert!(
        settings_open(&app, cx),
        "the reload resolution keeps Settings open"
    );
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
