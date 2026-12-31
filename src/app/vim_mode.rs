//! Issue #193 — keybindings M3: the small modal Vim preset (REQ-006,
//! DESIGN C3/D9/D10, ADR-05).
//!
//! # Design
//!
//! The Vim preset ships **no keymap bindings** (`preset_bindings(Vim)`
//! is empty by design): vim is modal, and a flat keymap cannot express
//! modal state. Instead this module installs one **keystroke
//! interceptor** (`App::intercept_keystrokes`, gpui 0.3.0 `src/app.rs`
//! ~2983) that fires before every keymap dispatch. The interceptor:
//!
//! 1. is **inert unless every C3 guard holds** — the Vim preset is the
//!    active keymap layer, a document is open, the document-pane editor
//!    holds focus, and no overlay (settings, file/theme/pdf menus,
//!    context menu, zoom viewer, close dialog) is up. Inert keystrokes
//!    propagate untouched, so rename/search/block-edit inputs and the
//!    overlay `Escape` → `CancelMenu` path keep their plain behavior
//!    (D10), and disarming on a preset switch is automatic (the preset
//!    check resets the state machine).
//! 2. when active, consumes the small-vim key table (below) with
//!    `cx.stop_propagation()` and drives the editor through two
//!    mechanisms:
//!    - **programmatic selection** — every motion/operator target is a
//!      UTF-8 byte offset computed by the pure functions at the bottom
//!      of this file, applied with `EditorState::set_selected_range`
//!      (gpui-base 1.0.0 `src/input/base/state.rs` ~4404). Selection
//!      moves are not undoable edits, mirroring the built-in `Move*`
//!      actions.
//!    - **deferred action dispatch** — the edit operations that must
//!      integrate with the undo manager and the system clipboard are
//!      the built-in `Delete` / `Copy` / `Paste` / `Enter` actions,
//!      dispatched through `Window::dispatch_action` (deferred to the
//!      end of the effect cycle, gpui 0.3.0 `src/window.rs` ~3208).
//!      `Delete` never touches the clipboard (gpui-base
//!      `delete_selections`), so `d`/`x` do not clobber it, while `y`
//!      copies through the built-in `Copy` handler.
//!
//! Inside an interceptor the window is taken out of `cx.windows`
//! (gpui 0.3.0 `src/app.rs` `update_window_erased`), so entity
//! `read`/`update` and `window.dispatch_action` are the only safe
//! channels — never `cx.dispatch_action` or `handle.read`.
//!
//! The `SlateApp` entity is not capturable at registration time
//! (`keymap_layer::init` runs before the window opens), so `render`
//! stores it (and the document-top-bar chip state, D9) in the
//! thread-locals below each frame.
//!
//! # Small-vim key table (issue #193 scope)
//!
//! - Normal: motions `h j k l w b e 0 $ gg G` (+ arrows; space is
//!   `l`), operators `d c y` + any motion and `dd` / `yy` / `cc`
//!   (`i a A I o x p` clear a pending operator), entry `i a o A I`,
//!   `x` delete char, `p` paste, `v` visual, `Esc` → Normal.
//! - Visual: motions extend the selection from the anchor; `y d c x`
//!   act on the selection and collapse to the selection start (the
//!   min of anchor and head); `v`/`Esc` → Normal.
//! - Insert: everything types through; only `Esc` is consumed
//!   (→ Normal). ADR-05: opening a document starts in Normal.
//!
//! Deferred (OQ-04): text objects, macros, registers, `/` search,
//! counts, and `.` repeat. Unknown single characters in modal modes
//! are swallowed (vim-like); unknown modified/named keys propagate.
//! Multi-byte-safe: all offsets are UTF-8 byte offsets snapped to
//! character boundaries.

use std::cell::RefCell;
use std::ops::Range;
use std::path::PathBuf;

use gpui::{App, Context, Entity, Focusable, KeystrokeEvent, Subscription, Window};
use gpui_component::input::{Copy, Delete, Enter, Paste};

use super::SlateApp;
use crate::keybindings::PresetId;
use crate::keymap_layer;

mod motion;

#[cfg(test)]
mod tests;

// The pure motion core and its unit tests moved to submodules (issue
// #233, move-only split). These re-imports keep the retained keystroke
// handlers (and the tests, through this module's namespace) resolving
// the motion names exactly as before; `is_word_char` stays motion-
// private and is reached by the tests via `super::motion`.
use motion::{
    append_target, line_delete_range, line_end, line_start, move_down, move_up, next_char,
    next_word_end, next_word_start, prev_char, prev_word_start,
};

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

/// The three small-vim modes (DESIGN C3). ADR-05: a fresh session —
/// and every disarm — lands in [`VimMode::Normal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum VimMode {
    #[default]
    Normal,
    Insert,
    Visual,
}

impl VimMode {
    /// The document-top-bar chip label (D9).
    pub(crate) fn chip_label(self) -> &'static str {
        match self {
            VimMode::Normal => "NORMAL",
            VimMode::Insert => "INSERT",
            VimMode::Visual => "VISUAL",
        }
    }
}

/// A pending operator waiting for its motion (`dw`, `c$`, `yiw`-style
/// compositions; text objects are OQ-04).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VimOperator {
    Delete,
    Change,
    Yank,
}

/// The modal state machine. One instance per app session, held in a
/// thread-local (the interceptor closure is `'static` and the entity
/// is not available at registration time).
#[derive(Debug, Default)]
pub(crate) struct VimState {
    pub(crate) mode: VimMode,
    pub(crate) pending_op: Option<VimOperator>,
    /// First half of `gg` (DESIGN: `gg` = document start, matching the
    /// built-in `MoveToStart`).
    pub(crate) pending_g: bool,
    /// The visual-mode anchor offset; the selection is always rebuilt
    /// as `anchor..motion_target`, never accumulated.
    pub(crate) visual_anchor: Option<usize>,
}

impl VimState {
    fn to_normal(&mut self) {
        self.mode = VimMode::Normal;
        self.pending_op = None;
        self.pending_g = false;
        self.visual_anchor = None;
    }
}

thread_local! {
    /// The `SlateApp` entity, refreshed every frame by [`sync`].
    static APP: RefCell<Option<Entity<SlateApp>>> = RefCell::new(None);
    /// The modal state (see [`VimState`]).
    static VIM: RefCell<VimState> = RefCell::new(VimState::default());
    /// The document-top-bar chip state, refreshed every frame by
    /// [`sync`] and read by `SlateApp::doc_bar` (D9).
    static CHIP: RefCell<Option<VimMode>> = RefCell::new(None);
    /// Keeps the interceptor [`Subscription`] alive — dropping it
    /// unsubscribes (gpui 0.3.0 `src/app.rs` ~2983).
    static SUB: RefCell<Option<Subscription>> = RefCell::new(None);
    /// The last document path seen by [`sync`]; a change (or closing
    /// the document) resets [`VIM`].
    static LAST_DOC: RefCell<Option<PathBuf>> = RefCell::new(None);
}

/// Register the keystroke interceptor. Called from
/// [`crate::keymap_layer::init`] — the single startup hook both
/// `main.rs` and the headless `seed_in` mirror run — so every app
/// start (and every test) gets exactly one registration on a clean
/// state.
pub(crate) fn register(cx: &mut App) {
    // Thread-locals outlive individual apps on the same thread (the
    // headless harness runs many apps per process); reset here so a
    // fresh app never inherits a stale mode, anchor, or entity.
    VIM.with(|v| *v.borrow_mut() = VimState::default());
    CHIP.with(|c| *c.borrow_mut() = None);
    LAST_DOC.with(|l| *l.borrow_mut() = None);
    APP.with(|a| *a.borrow_mut() = None);
    let subscription = cx.intercept_keystrokes(handle_keystroke);
    SUB.with(|s| *s.borrow_mut() = Some(subscription));
}

/// Per-frame snapshot from `SlateApp::render`: stores the app entity
/// for the interceptor, resets [`VIM`] when the document changed, and
/// computes the top-bar chip state (D9).
pub(crate) fn sync(app: &SlateApp, window: &Window, cx: &Context<SlateApp>) {
    APP.with(|a| *a.borrow_mut() = Some(cx.entity()));

    // A document swap (or close) invalidates every stored offset.
    let path = app.document.as_ref().map(|doc| doc.path.clone());
    let changed = LAST_DOC.with(|last| {
        let mut last = last.borrow_mut();
        let same = match (&*last, path.as_ref()) {
            (None, None) => true,
            (Some(a), Some(b)) => a == b,
            _ => false,
        };
        if !same {
            *last = path;
        }
        !same
    });
    if changed {
        VIM.with(|v| *v.borrow_mut() = VimState::default());
    }

    // The chip shows only when the vim mode is actually live: Vim
    // preset + document open + no overlay + editor focused.
    let chip = if keymap_layer::active_preset() == PresetId::Vim
        && app.document.is_some()
        && !overlay_open(app, cx)
        && app
            .editor_state
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
    {
        Some(VIM.with(|v| v.borrow().mode))
    } else {
        None
    };
    CHIP.with(|c| *c.borrow_mut() = chip);
}

/// The chip label for [`SlateApp::doc_bar`], or `None` when the chip
/// is hidden this frame.
pub(crate) fn chip_mode() -> Option<&'static str> {
    CHIP.with(|c| c.borrow().map(VimMode::chip_label))
}

/// The current modal mode (test probe — the headless suite asserts
/// mode transitions through this rather than through pixels).
#[cfg(test)]
pub(crate) fn mode() -> VimMode {
    VIM.with(|v| v.borrow().mode)
}

/// The C3 overlay set: while any of these is up the vim mode is inert
/// and keystrokes (including `Escape` → `CancelMenu`) keep their
/// plain behavior. The rename/block-edit inputs need no entry here —
/// they take focus away from the document editor, which the focus
/// guard already excludes (D10). The editor search panel (issue #213)
/// is the exception: clicking a search match returns focus to the
/// document editor while the panel stays open, so the focus guard no
/// longer excludes it — an open search session joins the overlay set
/// and its `Escape` reaches `CancelMenu`, whose handler closes the
/// panel (`on_cancel_menu`), instead of the vim state machine
/// consuming it. Note: DESIGN C3 names the theme menu
/// `theme_menu_open`; the real field is `theme_menu: Option<…>`
/// (app.rs).
fn overlay_open(app: &SlateApp, cx: &App) -> bool {
    app.zoom_viewer.is_some()
        || app.settings_open
        || app.pending_close.is_some()
        || app.context_menu.is_some()
        || app.theme_menu.is_some()
        || app.file_menu_open
        || app.pdf_menu_open
        || app.editor_state.read(cx).search_session().open
}

// ---------------------------------------------------------------------------
// The keystroke state machine
// ---------------------------------------------------------------------------

fn handle_keystroke(event: &KeystrokeEvent, window: &mut Window, cx: &mut App) {
    // Disarm cleanly when the Vim preset is not the active layer: the
    // guard check doubles as the preset-switch reset (issue #193 DoD).
    if keymap_layer::active_preset() != PresetId::Vim {
        VIM.with(|v| *v.borrow_mut() = VimState::default());
        return;
    }
    let Some(app) = APP.with(|a| a.borrow().clone()) else {
        return; // No app rendered yet — nothing to intercept.
    };

    // Live C3 guards: document open + document-pane editor focused +
    // no overlay. Inert keystrokes propagate untouched.
    let guard_holds = {
        let shell = app.read(cx);
        shell.document.is_some()
            && !overlay_open(shell, cx)
            && shell
                .editor_state
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
    };
    if !guard_holds {
        VIM.with(|v| *v.borrow_mut() = VimState::default());
        return;
    }

    // Issue #204: while an IME composition is active, the jamo
    // keystrokes must reach the editor untouched — the Hangul jamo
    // layout shares nearly every letter with the Vim motion/command
    // table, so consuming them corrupts both the composition and the
    // vim state. Two signals, either suffices:
    // - `Keystroke::is_ime_in_progress` — the macOS heuristic (no
    //   `key_char`); it stays false on Linux, where XKB populates
    //   `key_char` even mid-composition, so it cannot be the only
    //   check;
    // - the focused editor's own marked-text state (`is_composing`,
    //   backed by `ime_marked_range`) — the reliable Linux signal.
    // The vim state is left untouched (no transition, no reset): the
    // composition happens inside an ongoing mode session.
    let ime_active =
        event.keystroke.is_ime_in_progress() || app.read(cx).editor_state.read(cx).is_composing();
    if ime_active {
        return;
    }

    // Modified combos (ctrl-c, cmd-v, alt-…, F-keys) are not vim keys —
    // let them reach the keymap. Shift alone selects the uppercase
    // command (`G`, `A`, `I`).
    let mods = event.keystroke.modifiers;
    if mods.control || mods.alt || mods.platform || mods.function {
        return;
    }

    let key = event.keystroke.key.as_str();
    let mode_before = VIM.with(|v| v.borrow().mode);
    let consumed = VIM.with(|v| {
        let mut vim = v.borrow_mut();
        match vim.mode {
            VimMode::Insert => {
                // Insert mode types through; only Escape is consumed.
                if key.eq_ignore_ascii_case("escape") {
                    vim.to_normal();
                    true
                } else {
                    false
                }
            }
            VimMode::Normal | VimMode::Visual => {
                modal_key(&mut vim, key, mods.shift, &app, window, cx)
            }
        }
    });
    if consumed {
        cx.stop_propagation();
        // A mode transition touches no `editor_state`, so nothing else
        // repaints the D9 chip — notify the app explicitly (the entity
        // `update` channel is interceptor-safe, module docs).
        if VIM.with(|v| v.borrow().mode) != mode_before {
            app.update(cx, |_, cx| cx.notify());
        }
    }
}

/// Escape the mode-independent keys, then dispatch to the mode table.
fn modal_key(
    vim: &mut VimState,
    key: &str,
    shift: bool,
    app: &Entity<SlateApp>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    if key.eq_ignore_ascii_case("escape") {
        // Esc collapses a visual selection to its anchor and returns
        // to Normal; with no overlay up it is consumed here (the
        // overlay case never reaches this function — the guard let it
        // propagate to `CancelMenu`).
        if vim.mode == VimMode::Visual {
            if let Some(anchor) = vim.visual_anchor {
                set_selection(app, cx, anchor..anchor);
            }
        }
        vim.to_normal();
        return true;
    }

    let (cursor, text) = editor_snapshot(app, cx);
    let cmd = normalize_cmd(key, shift);
    if vim.mode == VimMode::Visual {
        visual_key(vim, &cmd, cursor, &text, app, window, cx)
    } else {
        normal_key(vim, &cmd, cursor, &text, app, window, cx)
    }
}

/// Uppercase single ASCII letters when Shift is held; everything else
/// (digits, `$`, named keys) passes through verbatim.
fn normalize_cmd(key: &str, shift: bool) -> String {
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_alphabetic() => {
            if shift {
                c.to_ascii_uppercase().to_string()
            } else {
                c.to_lowercase().to_string()
            }
        }
        _ => key.to_string(),
    }
}

/// The Normal-mode key table. Returns whether the keystroke was
/// consumed (vim-owned) or must propagate.
fn normal_key(
    vim: &mut VimState,
    cmd: &str,
    cursor: usize,
    text: &str,
    app: &Entity<SlateApp>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    // Second half of `gg`.
    if vim.pending_g {
        vim.pending_g = false;
        if cmd == "g" {
            // Routed through the operator path so `dgg`/`ygg`/`cgg`
            // compose (REQ-006: `d c y` + every motion).
            return operator_or_motion(vim, cursor, text, |_, _| 0, app, window, cx);
        }
        // Otherwise the pending `g` is cancelled and this key is
        // handled as itself below.
    }
    match cmd {
        // Every simple motion composes with a pending operator
        // (REQ-006); space is vim's `l` (move right).
        "h" | "left" => {
            operator_or_motion(vim, cursor, text, |t, o| prev_char(t, o), app, window, cx)
        }
        "l" | "right" | " " => {
            operator_or_motion(vim, cursor, text, |t, o| next_char(t, o), app, window, cx)
        }
        "j" | "down" => {
            operator_or_motion(vim, cursor, text, |t, o| move_down(t, o), app, window, cx)
        }
        "k" | "up" => operator_or_motion(vim, cursor, text, |t, o| move_up(t, o), app, window, cx),
        "w" => operator_or_motion(
            vim,
            cursor,
            text,
            |t, o| next_word_start(t, o),
            app,
            window,
            cx,
        ),
        "b" => operator_or_motion(
            vim,
            cursor,
            text,
            |t, o| prev_word_start(t, o),
            app,
            window,
            cx,
        ),
        "e" => operator_or_motion(
            vim,
            cursor,
            text,
            |t, o| next_word_end(t, o),
            app,
            window,
            cx,
        ),
        "0" => operator_or_motion(vim, cursor, text, |t, o| line_start(t, o), app, window, cx),
        "$" => operator_or_motion(vim, cursor, text, |t, o| line_end(t, o), app, window, cx),
        "G" => operator_or_motion(vim, cursor, text, |_t, _o| text.len(), app, window, cx),
        "g" => {
            vim.pending_g = true;
            true
        }
        "d" => operator_key(vim, VimOperator::Delete, cursor, text, app, window, cx),
        "c" => operator_key(vim, VimOperator::Change, cursor, text, app, window, cx),
        "y" => operator_key(vim, VimOperator::Yank, cursor, text, app, window, cx),
        "x" => {
            // Delete the character under the cursor — through the
            // built-in `Delete` action, which never touches the system
            // clipboard (gpui-base `delete_selections`). `x` is not a
            // motion: a pending operator is cleared, not composed.
            vim.pending_op = None;
            set_selection(app, cx, cursor..next_char(text, cursor));
            window.dispatch_action(Box::new(Delete), cx);
            true
        }
        "i" => {
            vim.pending_op = None;
            vim.mode = VimMode::Insert;
            true
        }
        "a" => {
            vim.pending_op = None;
            set_selection(
                app,
                cx,
                append_target(text, cursor)..append_target(text, cursor),
            );
            vim.mode = VimMode::Insert;
            true
        }
        "A" => {
            vim.pending_op = None;
            set_selection(app, cx, line_end(text, cursor)..line_end(text, cursor));
            vim.mode = VimMode::Insert;
            true
        }
        "I" => {
            vim.pending_op = None;
            set_selection(app, cx, line_start(text, cursor)..line_start(text, cursor));
            vim.mode = VimMode::Insert;
            true
        }
        "o" => {
            // Open the line below: park the cursor at the line end,
            // then the built-in `Enter` (deferred) inserts the newline;
            // insert mode is entered immediately.
            vim.pending_op = None;
            set_selection(app, cx, line_end(text, cursor)..line_end(text, cursor));
            window.dispatch_action(
                Box::new(Enter {
                    secondary: false,
                    shift: false,
                }),
                cx,
            );
            vim.mode = VimMode::Insert;
            true
        }
        "p" => {
            vim.pending_op = None;
            window.dispatch_action(Box::new(Paste), cx);
            true
        }
        "v" => {
            vim.mode = VimMode::Visual;
            vim.visual_anchor = Some(cursor);
            vim.pending_op = None;
            true
        }
        _ => {
            // Unknown single characters are swallowed in modal modes
            // (vim-like); named keys and anything else propagate.
            if cmd.chars().count() == 1 {
                vim.pending_op = None;
                vim.pending_g = false;
                true
            } else {
                false
            }
        }
    }
}

/// The Visual-mode key table.
fn visual_key(
    vim: &mut VimState,
    cmd: &str,
    cursor: usize,
    text: &str,
    app: &Entity<SlateApp>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let anchor = vim.visual_anchor.unwrap_or(cursor);
    if vim.pending_g {
        vim.pending_g = false;
        if cmd == "g" {
            extend_selection(app, cx, anchor, 0);
            return true;
        }
    }
    match cmd {
        "h" | "left" => extend_selection(app, cx, anchor, prev_char(text, cursor)),
        // Space is vim's `l` (move right) in visual mode too.
        "l" | "right" | " " => extend_selection(app, cx, anchor, next_char(text, cursor)),
        "j" | "down" => extend_selection(app, cx, anchor, move_down(text, cursor)),
        "k" | "up" => extend_selection(app, cx, anchor, move_up(text, cursor)),
        "w" => extend_selection(app, cx, anchor, next_word_start(text, cursor)),
        "b" => extend_selection(app, cx, anchor, prev_word_start(text, cursor)),
        "e" => extend_selection(app, cx, anchor, next_word_end(text, cursor)),
        "0" => extend_selection(app, cx, anchor, line_start(text, cursor)),
        "$" => extend_selection(app, cx, anchor, line_end(text, cursor)),
        "G" => extend_selection(app, cx, anchor, text.len()),
        "g" => {
            vim.pending_g = true;
            true
        }
        "y" => {
            // Copy the selection through the built-in `Copy`, then
            // collapse to the selection start once the deferred copy
            // ran — a backwards selection must not land past it.
            window.dispatch_action(Box::new(Copy), cx);
            defer_collapse(app.clone(), window, cx, selection_start(app, cx));
            vim.to_normal();
            true
        }
        "d" | "x" => {
            window.dispatch_action(Box::new(Delete), cx);
            defer_collapse(app.clone(), window, cx, selection_start(app, cx));
            vim.to_normal();
            true
        }
        "c" | "s" => {
            window.dispatch_action(Box::new(Delete), cx);
            defer_collapse(app.clone(), window, cx, selection_start(app, cx));
            vim.mode = VimMode::Insert;
            true
        }
        "v" => {
            set_selection(app, cx, anchor..anchor);
            vim.to_normal();
            true
        }
        _ => {
            if cmd.chars().count() == 1 {
                vim.pending_g = false;
                true
            } else {
                false
            }
        }
    }
}

/// `d`/`c`/`y` as a standalone key arms the operator; pressed again it
/// applies to the whole line (`dd`, `cc`, `yy`).
fn operator_key(
    vim: &mut VimState,
    op: VimOperator,
    cursor: usize,
    text: &str,
    app: &Entity<SlateApp>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    if vim.pending_op == Some(op) {
        vim.pending_op = None;
        let range = line_delete_range(text, cursor);
        set_selection(app, cx, range.clone());
        match op {
            VimOperator::Delete => {
                window.dispatch_action(Box::new(Delete), cx);
            }
            VimOperator::Yank => {
                window.dispatch_action(Box::new(Copy), cx);
                defer_collapse(app.clone(), window, cx, range.start);
            }
            VimOperator::Change => {
                window.dispatch_action(Box::new(Delete), cx);
                defer_collapse(app.clone(), window, cx, range.start);
                vim.mode = VimMode::Insert;
            }
        }
        return true;
    }
    vim.pending_op = Some(op);
    vim.pending_g = false;
    true
}

/// An operator+motion composition (`dw`, `c$`, `y0`, …) or, without a
/// pending operator, the bare motion.
fn operator_or_motion(
    vim: &mut VimState,
    cursor: usize,
    text: &str,
    target: impl Fn(&str, usize) -> usize,
    app: &Entity<SlateApp>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let t = target(text, cursor);
    if let Some(op) = vim.pending_op.take() {
        let range = cursor.min(t)..cursor.max(t);
        set_selection(app, cx, range.clone());
        match op {
            VimOperator::Delete => {
                window.dispatch_action(Box::new(Delete), cx);
            }
            VimOperator::Yank => {
                window.dispatch_action(Box::new(Copy), cx);
                defer_collapse(app.clone(), window, cx, range.start);
            }
            VimOperator::Change => {
                window.dispatch_action(Box::new(Delete), cx);
                defer_collapse(app.clone(), window, cx, range.start);
                vim.mode = VimMode::Insert;
            }
        }
        true
    } else {
        motion(app, cx, t)
    }
}

// ---------------------------------------------------------------------------
// Editor effect helpers
// ---------------------------------------------------------------------------

/// The active cursor offset and the full buffer text (UTF-8 byte
/// offsets throughout).
fn editor_snapshot(app: &Entity<SlateApp>, cx: &App) -> (usize, String) {
    let shell = app.read(cx);
    let editor = shell.editor_state.read(cx);
    (editor.cursor(), editor.text().to_string())
}

/// The active selection's start offset (the min of anchor and head).
/// `editor.cursor()` is the selection *end* (gpui-base
/// `CursorSelection::cursor_offset`, state.rs ~4227), so `anchor.min`
/// with it degenerates to the anchor — a backwards selection must read
/// the start from the selection itself (`selected_range().start`).
fn selection_start(app: &Entity<SlateApp>, cx: &App) -> usize {
    app.read(cx).editor_state.read(cx).selected_range().start
}

/// Collapse the selection to `offset` (a cursor move — not an undoable
/// edit), mirroring the built-in `Move*` actions.
fn motion(app: &Entity<SlateApp>, cx: &mut App, offset: usize) -> bool {
    set_selection(app, cx, offset..offset)
}

fn set_selection(app: &Entity<SlateApp>, cx: &mut App, range: Range<usize>) -> bool {
    let editor = app.read(cx).editor_state.clone();
    editor.update(cx, |state, state_cx| {
        state.set_selected_range(range, state_cx);
    });
    true
}

/// Rebuild the visual selection as `anchor..target` (the head lands on
/// `target`, so repeated motions extend from there).
fn extend_selection(app: &Entity<SlateApp>, cx: &mut App, anchor: usize, target: usize) -> bool {
    set_selection(app, cx, anchor.min(target)..anchor.max(target))
}

/// Collapse to `offset` (the selection start) after a deferred
/// `Copy`/`Delete` consumed the selection — deferred so it runs after
/// the queued edit (the `cx.defer` queue is FIFO).
fn defer_collapse(app: Entity<SlateApp>, window: &mut Window, cx: &mut App, offset: usize) {
    window.defer(cx, move |_, cx| {
        let editor = app.read(cx).editor_state.clone();
        editor.update(cx, |state, state_cx| {
            state.set_selected_range(offset..offset, state_cx);
        });
    });
}
