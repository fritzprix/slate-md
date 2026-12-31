//! Unit tests for the keybindings core (issue #191): shared helpers
//! plus the per-area group modules.

use std::fs;
use std::path::Path;

use super::*;

mod catalog;
mod io;
mod model;
mod presets;
mod resolver;

/// Build a binding from static parts (test convenience).
fn binding(keys: &str, action: &'static str) -> Binding {
    Binding::new(keys, action)
}

/// The gpui-base 1.0.0 built-in `"Input"`-context map, transcribed
/// from `gpui-base-1.0.0/src/input/base/state.rs`
/// `input::base::state::init` (the `KeyBinding::new` sweep) for the
/// F7 spot-check and the Default-preset equivalence probe.
///
/// Test-only: the M2 layer snapshots the real map from
/// `App::key_bindings()` at runtime; this mirror exists so the pure
/// module's tests can reason about "built-in" without GPUI. The
/// `Enter` entries carry the struct action's bare name (it is not a
/// catalog ID). If gpui-base is ever upgraded, re-verify against
/// the new `init`.
fn builtin_baseline() -> Vec<Binding> {
    let mut bindings: Vec<Binding> = Vec::new();
    let mut push = |keys: &str, action: &'static str| bindings.push(binding(keys, action));
    push("backspace", "Backspace");
    push("shift-backspace", "Backspace");
    if cfg!(target_os = "macos") {
        push("ctrl-h", "Backspace");
        push("ctrl-backspace", "Backspace");
    }
    push("delete", "Delete");
    push("shift-delete", "Delete");
    if cfg!(target_os = "macos") {
        push("cmd-backspace", "DeleteToBeginningOfLine");
        push("ctrl-k", "DeleteToEndOfLine");
        push("cmd-delete", "DeleteToEndOfLine");
        push("alt-backspace", "DeleteToPreviousWordStart");
    } else {
        push("ctrl-backspace", "DeleteToPreviousWordStart");
    }
    if cfg!(target_os = "macos") {
        push("alt-delete", "DeleteToNextWordEnd");
    } else {
        push("ctrl-delete", "DeleteToNextWordEnd");
    }
    push("enter", "Enter");
    push("shift-enter", "Enter");
    if cfg!(target_os = "macos") {
        push("cmd-enter", "Enter");
    } else {
        push("ctrl-enter", "Enter");
    }
    push("escape", "Escape");
    push("up", "MoveUp");
    push("down", "MoveDown");
    if cfg!(target_os = "macos") {
        push("ctrl-b", "MoveLeft");
    }
    push("left", "MoveLeft");
    if cfg!(target_os = "macos") {
        push("ctrl-f", "MoveRight");
    }
    push("right", "MoveRight");
    push("pageup", "MovePageUp");
    push("pagedown", "MovePageDown");
    push("tab", "IndentInline");
    push("shift-tab", "OutdentInline");
    if cfg!(target_os = "macos") {
        push("cmd-]", "Indent");
    } else {
        push("ctrl-]", "Indent");
    }
    if cfg!(target_os = "macos") {
        push("cmd-[", "Outdent");
    } else {
        push("ctrl-[", "Outdent");
    }
    push("shift-left", "SelectLeft");
    push("shift-right", "SelectRight");
    push("shift-up", "SelectUp");
    push("shift-down", "SelectDown");
    if cfg!(not(any(target_os = "macos", target_os = "linux"))) {
        // Windows-only alternates (the Linux desktops reserve
        // ctrl+alt+arrows upstream).
        push("shift-alt-left", "SelectLeft");
        push("shift-alt-right", "SelectRight");
    }
    if cfg!(target_os = "macos") {
        push("cmd-alt-up", "AddCursorAbove");
        push("cmd-alt-down", "AddCursorBelow");
    } else if cfg!(target_os = "windows") {
        push("ctrl-alt-up", "AddCursorAbove");
        push("ctrl-alt-down", "AddCursorBelow");
    } else {
        push("shift-alt-up", "AddCursorAbove");
        push("shift-alt-down", "AddCursorBelow");
    }
    push("home", "MoveHome");
    push("end", "MoveEnd");
    if !cfg!(target_os = "macos") {
        push("ctrl-home", "MoveToStart");
        push("ctrl-end", "MoveToEnd");
        push("ctrl-shift-home", "SelectToStart");
        push("ctrl-shift-end", "SelectToEnd");
    }
    push("shift-home", "SelectToStartOfLine");
    push("shift-end", "SelectToEndOfLine");
    if cfg!(target_os = "macos") {
        push("ctrl-shift-a", "SelectToStartOfLine");
        push("ctrl-shift-e", "SelectToEndOfLine");
        push("shift-cmd-left", "SelectToStartOfLine");
        push("shift-cmd-right", "SelectToEndOfLine");
    }
    if cfg!(any(target_os = "macos", target_os = "linux")) {
        push("alt-shift-left", "SelectToPreviousWordStart");
        push("alt-shift-right", "SelectToNextWordEnd");
    }
    if !cfg!(target_os = "macos") {
        push("ctrl-shift-left", "SelectToPreviousWordStart");
        push("ctrl-shift-right", "SelectToNextWordEnd");
    }
    if cfg!(target_os = "macos") {
        push("ctrl-cmd-space", "ShowCharacterPalette");
        push("cmd-a", "SelectAll");
    } else {
        push("ctrl-a", "SelectAll");
    }
    if cfg!(target_os = "macos") {
        push("cmd-c", "Copy");
    } else {
        push("ctrl-c", "Copy");
    }
    if cfg!(target_os = "macos") {
        push("cmd-x", "Cut");
    } else {
        push("ctrl-x", "Cut");
    }
    if cfg!(target_os = "macos") {
        push("cmd-v", "Paste");
    } else {
        push("ctrl-v", "Paste");
    }
    if cfg!(target_os = "macos") {
        push("ctrl-a", "MoveHome");
        push("cmd-left", "MoveHome");
        push("ctrl-e", "MoveEnd");
        push("cmd-right", "MoveEnd");
        push("cmd-z", "Undo");
        push("cmd-shift-z", "Redo");
        push("cmd-up", "MoveToStart");
        push("cmd-down", "MoveToEnd");
        push("alt-left", "MoveToPreviousWord");
        push("alt-right", "MoveToNextWord");
    } else {
        push("ctrl-left", "MoveToPreviousWord");
        push("ctrl-right", "MoveToNextWord");
    }
    if cfg!(target_os = "macos") {
        push("cmd-shift-up", "SelectToStart");
        push("cmd-shift-down", "SelectToEnd");
    } else {
        push("ctrl-z", "Undo");
        push("ctrl-y", "Redo");
    }
    if cfg!(target_os = "macos") {
        push("cmd-.", "ToggleCodeActions");
    } else {
        push("ctrl-.", "ToggleCodeActions");
    }
    if cfg!(target_os = "macos") {
        push("cmd-f", "Search");
    } else {
        push("ctrl-f", "Search");
    }
    if cfg!(target_os = "macos") {
        push("cmd-shift-f", "Replace");
    } else {
        push("ctrl-h", "Replace");
    }
    bindings
}

fn write_file(dir: &Path, contents: &str) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join(FILE_NAME), contents).unwrap();
}

fn assert_key(table: &[Binding], keys: &str, action: &str) {
    assert!(
        table.iter().any(|b| b.keys == keys && b.action == action),
        "expected {keys:?} → {action:?} in the preset table"
    );
}
