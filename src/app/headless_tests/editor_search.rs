//! Issue #213: Escape closes the editor search panel (CancelMenu), with
//! the review G1 guard against closing alongside a higher overlay.

use super::helpers::{
    cleanup_temp_md, draw_frame, focus_editor, open_file, open_settings, seed, write_temp_md,
};
use super::settings::settings_open;
use super::vim::{vim_key, vim_setup};
use crate::CancelMenu;
use crate::app::SlateApp;
use gpui::Focusable;
use gpui::{Entity, TestAppContext, VisualTestContext};

// ---------------------------------------------------------------------------
// Issue #213 — Escape closes the editor search panel (CancelMenu).
// ---------------------------------------------------------------------------

/// Opens the document editor's search session — the same call the
/// `Search` action (Ctrl+F / Cmd+F in the editor's "Input" context)
/// reaches; the built-in `SearchPanel` shows over the document on the
/// next frame's overlay sync.
fn open_editor_search(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.editor_state.update(shell_cx, |state, state_cx| {
                state.open_search(false, state_cx)
            })
        });
    });
}

/// The editor search session's panel-open flag — the condition the
/// overlay host renders the `SearchPanel` over.
fn editor_search_open(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> bool {
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        shell.editor_state.read(app_cx).search_session().open
    })
}

/// Whether the document editor's focus handle holds focus.
fn editor_focused(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> bool {
    cx.update(|window, app_cx| {
        let shell = app.read(app_cx);
        shell
            .editor_state
            .read(app_cx)
            .focus_handle(app_cx)
            .is_focused(window)
    })
}

/// Issue #213: Escape (`CancelMenu`) closes the open editor search
/// panel and returns focus to the editor. The panel's own `Escape`
/// listener never gets the key — `main.rs` registers `CancelMenu` for
/// `escape` after `gpui_component::init` registered the base `Escape`
/// binding, and same-depth keymap ties resolve to the later
/// registration — so `on_cancel_menu` must end the session itself
/// (the panel's hide-path contract: close the session, focus the
/// editor). The regression covers the reported dead path: the session
/// is open with the document editor focused (clicking a match moved
/// focus out of the panel's input).
#[gpui::test]
fn escape_closes_editor_search_session(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = write_temp_md("search-escape.md", "alpha beta alpha\n");
    open_file(&app, &mut cx, &path);
    focus_editor(&app, &mut cx);
    draw_frame(&app, &mut cx);

    open_editor_search(&app, &mut cx);
    draw_frame(&app, &mut cx);
    assert!(editor_search_open(&app, &mut cx), "the session opens first");

    // Escape rides the real key-event path — the keymap resolves it to
    // `CancelMenu`, exactly as in production.
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    draw_frame(&app, &mut cx);

    assert!(
        !editor_search_open(&app, &mut cx),
        "Escape closes the editor search session"
    );
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        let session = shell.editor_state.read(app_cx).search_session();
        assert!(
            !session.is_active(),
            "the session deactivates — the match highlights clear"
        );
    });
    assert!(editor_focused(&app, &mut cx), "focus returns to the editor");
    cleanup_temp_md(&path);
}

/// Issue #213 / C3: while the editor search panel is open the vim mode
/// is inert even with the document editor focused — the open session
/// joins the `overlay_open` set, so Escape reaches `CancelMenu` (which
/// closes the panel) instead of the vim state machine consuming it as
/// a mode change.
#[gpui::test]
fn vim_escape_closes_open_search_panel(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = vim_setup(&app, &mut cx, "alpha beta alpha\n", "vim-search-escape.md");
    draw_frame(&app, &mut cx);

    open_editor_search(&app, &mut cx);
    draw_frame(&app, &mut cx);
    // The G1 state: the panel is open and focus has returned to the
    // document editor (clicking a match moves it out of the panel).
    focus_editor(&app, &mut cx);
    draw_frame(&app, &mut cx);
    assert!(
        editor_search_open(&app, &mut cx),
        "precondition: panel open"
    );
    assert!(
        editor_focused(&app, &mut cx),
        "precondition: editor focused"
    );

    vim_key(&mut cx, "escape");
    assert!(
        !editor_search_open(&app, &mut cx),
        "Escape closes the search panel while vim is inert (C3)"
    );
    cleanup_temp_md(&path);
}

// ---------------------------------------------------------------------------
// Issue #213 review G1 — the search close must not run alongside a
// higher-priority overlay: one Escape dismisses only the topmost layer.
// ---------------------------------------------------------------------------

/// Issue #213 review G1: Settings open over an open search panel (clean
/// draft) — the Escape closes Settings, and the search panel survives
/// for the next one. The pre-fix tail of `on_cancel_menu` ran the search
/// close unconditionally after the Settings/menu sweep (none of them
/// early-return), closing the panel and stealing focus to the editor
/// while the higher-priority overlay was still being dismissed.
#[gpui::test]
fn escape_with_settings_open_keeps_search_panel(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = write_temp_md("search-escape-settings.md", "alpha beta alpha\n");
    open_file(&app, &mut cx, &path);
    focus_editor(&app, &mut cx);
    draw_frame(&app, &mut cx);

    open_editor_search(&app, &mut cx);
    open_settings(&app, &mut cx);
    draw_frame(&app, &mut cx);
    assert!(
        editor_search_open(&app, &mut cx),
        "precondition: panel open"
    );
    assert!(settings_open(&app, cx), "precondition: Settings open");
    assert!(
        !cx.update(|_, _| crate::keymap_layer::is_dirty()),
        "precondition: clean draft — Escape closes Settings directly"
    );

    // The action `escape` resolves to in production (the keymap path
    // itself is covered by `escape_closes_editor_search_session`).
    cx.dispatch_action(CancelMenu);
    cx.run_until_parked();
    draw_frame(&app, &mut cx);

    assert!(!settings_open(&app, cx), "Escape closes Settings");
    assert!(
        editor_search_open(&app, &mut cx),
        "G1: the search panel survives the Settings dismissal"
    );
    cleanup_temp_md(&path);
}

/// Issue #213 review G1 (dirty-draft arm): when the close is guarded,
/// `request_close_settings` keeps Settings open behind the Save /
/// Discard prompt — Settings still consumed the Escape, so the search
/// panel must survive too. Discarding then closes Settings; the panel
/// is still open for the next (unburdened) Escape.
#[gpui::test]
fn escape_dirty_settings_prompt_keeps_search_panel(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, mut cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let path = write_temp_md("search-escape-dirty.md", "alpha beta alpha\n");
    open_file(&app, &mut cx, &path);
    focus_editor(&app, &mut cx);
    draw_frame(&app, &mut cx);

    open_editor_search(&app, &mut cx);
    // Dirty the keybinding draft without the capture UI — the same
    // draft write the capture path performs.
    cx.update(|_, app_cx| crate::keymap_layer::apply_user_binding("Copy", "ctrl-k", app_cx));
    open_settings(&app, &mut cx);
    draw_frame(&app, &mut cx);
    assert!(
        editor_search_open(&app, &mut cx),
        "precondition: panel open"
    );
    assert!(settings_open(&app, cx), "precondition: Settings open");
    assert!(
        cx.update(|_, _| crate::keymap_layer::is_dirty()),
        "precondition: dirty draft — the close prompts"
    );

    cx.dispatch_action(CancelMenu);
    cx.run_until_parked();
    draw_frame(&app, &mut cx);

    assert!(settings_open(&app, cx), "the dirty close is guarded");
    cx.update(|_, app_cx| {
        assert!(
            app.read(app_cx).keybinding_prompt.is_some(),
            "the Save / Discard prompt is up"
        );
    });
    assert!(
        editor_search_open(&app, &mut cx),
        "G1: the search panel survives the guarded close"
    );

    // Discard resolves the guard and closes Settings; the panel is
    // still open — a clean Escape (no higher overlay) then closes it.
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.resolve_keybinding_prompt(false, shell_cx)
        })
    });
    cx.run_until_parked();
    draw_frame(&app, &mut cx);
    assert!(!settings_open(&app, cx), "Discard then closes Settings");
    assert!(
        editor_search_open(&app, &mut cx),
        "the panel survives the whole Settings episode"
    );
    cleanup_temp_md(&path);
}
