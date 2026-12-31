//! Issue #192: keybindings M2 — the runtime keymap layer and the
//! Settings Keybindings section (presets, overrides, warnings).

use super::github_install::scroll_probe_into_panel;
use super::helpers::{
    ConfigIsolation, cleanup_temp_md, draw_frame, editor_text, focus_editor, open_file,
    open_settings, seed, seed_in, write_temp_md,
};
use super::settings::{click_probe, select_settings_tab};
use crate::app::{SlateApp, clear_recorded_opens, recorded_opens};
use crate::keybindings::{self, PresetId, Warning};
use crate::recent;
use gpui::{Entity, Keystroke, TestAppContext, VisualTestContext};
use std::fs;
use std::path::PathBuf;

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
pub(super) fn keybindings_toml_path() -> PathBuf {
    recent::config_dir()
        .expect("the config dir override is installed")
        .join(keybindings::FILE_NAME)
}

/// Write `keybindings.toml` into the per-test config dir. Startup-path
/// tests write after [`ConfigIsolation::install`] and before [`seed_in`];
/// reload-path tests write any time after the seed.
pub(super) fn write_keybindings_toml(contents: &str) {
    let dir = recent::config_dir().expect("the config dir override is installed");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(keybindings::FILE_NAME), contents).unwrap();
}

/// Issue #192 (C2 probes): dispatch one keystroke through the real
/// window pipeline — interceptors, keymap resolution against the
/// current context stack, and action dispatch (gpui
/// `Window::dispatch_keystroke`). Call [`draw_frame`] first so the
/// dispatch tree carries the focus contexts.
pub(super) fn simulate_keystrokes(cx: &mut VisualTestContext, keys: &str) {
    cx.update(|window, app_cx| {
        let keystroke = Keystroke::parse_with_os(keys, app_cx.platform_info().os)
            .unwrap_or_else(|_| panic!("the test keystroke {keys:?} must parse"));
        window.dispatch_keystroke(keystroke, app_cx);
    });
}

/// The editor's active cursor offset (UTF-8 bytes).
pub(super) fn editor_cursor(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> usize {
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
pub(super) fn focus_shell(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|window, app_cx| {
        let handle = app.read(app_cx).focus_handle.clone();
        window.focus(&handle, app_cx);
    });
}

/// Apply a preset through the real Settings handler (the preset-row
/// path): live keymap switch + best-effort file persistence.
pub(super) fn select_preset(app: &Entity<SlateApp>, cx: &mut VisualTestContext, preset: PresetId) {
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
    scroll_probe_into_panel(
        &app,
        cx,
        "settings-overlay",
        "settings-keybindings-warning-0",
    );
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
    scroll_probe_into_panel(
        &app,
        cx,
        "settings-overlay",
        "settings-keybindings-open-file",
    );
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
