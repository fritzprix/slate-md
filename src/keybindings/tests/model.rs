//! Tests split out of `src/keybindings.rs` (issue #223).

use super::*;

#[test]
fn basic_keystroke_syntax_accepts_gpui_forms() {
    for valid in [
        "ctrl-k",
        "cmd-left",
        "ctrl-shift-z",
        "ctrl-/",
        "secondary-a",
        "CTRL-K",
        "K",
        "ctrl",
        "shift",
        "-",
        "f12",
        "alt-shift-right",
    ] {
        assert!(basic_keystroke_syntax(valid), "should accept {valid:?}");
    }
}

#[test]
fn basic_keystroke_syntax_rejects_garbage() {
    for invalid in [
        "",
        "   ",
        "ctrl-k ctrl-j",
        "foo-bar",
        "ctrl-",
        "ctrl--",
        "--",
        "ctrl-k-",
    ] {
        assert!(
            !basic_keystroke_syntax(invalid),
            "should reject {invalid:?}"
        );
    }
}

#[test]
fn context_maps_to_the_gpui_input_context() {
    assert_eq!(Context::Editor.as_str(), "Input");
}
