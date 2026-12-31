//! Issue #204: vim keystroke interception is bypassed during active IME
//! composition (jamo/Hangul input reaches the editor).

use super::helpers::{cleanup_temp_md, editor_text, seed};
use super::vim::{vim_key, vim_setup};
use crate::app::SlateApp;
use crate::app::vim_mode;
use gpui::EntityInputHandler;
use gpui::{Entity, TestAppContext, VisualTestContext};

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
        !cx.update(|_, app_cx| app.read(app_cx).editor_state.read(app_cx).is_composing()),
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
