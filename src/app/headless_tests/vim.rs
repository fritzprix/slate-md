//! Issue #193: keybindings M3 — the small modal vim preset (modes,
//! motions, operators, clipboard, chips).

use super::helpers::{
    cleanup_temp_md, draw_frame, editor_text, focus_editor, open_file, open_settings, seed,
    write_temp_md,
};
use super::keybindings_section::{editor_cursor, focus_shell, select_preset, simulate_keystrokes};
use crate::app::SlateApp;
use crate::app::vim_mode;
use crate::keybindings::PresetId;
use gpui::{ClipboardItem, Entity, TestAppContext, VisualTestContext};
use gpui_component::input::Undo;
use std::path::PathBuf;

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
pub(super) fn vim_setup(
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
pub(super) fn vim_key(cx: &mut VisualTestContext, key: &str) {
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
