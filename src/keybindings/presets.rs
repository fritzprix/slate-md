//! Built-in preset table (REQ-003), split out of `src/keybindings.rs`.

#![allow(dead_code)]

use super::{Binding, PresetId};

/// The binding table of a built-in preset (REQ-003).
///
/// - `Default` is deliberately *empty*: the gpui-base built-in map
///   stands alone (D3/F6 — zero regression; the M2 layer's startup
///   snapshot is the Default preset's binding set).
/// - `Eclipse` is the standardized IDE scheme, platform-neutral
///   (ADR-07): ctrl+arrow word motion and the ctrl clipboard/undo
///   family. Plain arrows, shift+arrow selection, and home/end are
///   already in every platform's built-in map and are deliberately not
///   re-declared. On Linux/Windows several entries duplicate built-in
///   bindings; the resolver reports those as [`crate::keybindings::Warning::DuplicateBinding`]
///   (kept: the preset entry) — the effective behavior is identical.
/// - `Emacs` is the readline-style scheme (SPEC REQ-003). On Linux and
///   Windows `ctrl-a`/`ctrl-f` are shadowed by `MoveHome`/`MoveRight`,
///   so `SelectAll`/`Search` get alternate bindings there (F7 —
///   overrides must not orphan actions). `ctrl-b`/`ctrl-n`/`ctrl-w`
///   intentionally shadow the app-level (context `None`)
///   `ToggleExplorer`/`NewFile`/`CloseFile` while the editor is focused
///   (the M2 collision probes verify that layering).
/// - `Vim` contributes no keymap entries: its modal keys run through
///   the `intercept_keystrokes` state machine (C3, M3; F3).
pub fn preset_bindings(preset: PresetId) -> Vec<Binding> {
    match preset {
        PresetId::Default => Vec::new(),
        PresetId::Eclipse => vec![
            Binding::new("ctrl-left", "MoveToPreviousWord"),
            Binding::new("ctrl-right", "MoveToNextWord"),
            Binding::new("ctrl-c", "Copy"),
            Binding::new("ctrl-x", "Cut"),
            Binding::new("ctrl-v", "Paste"),
            Binding::new("ctrl-z", "Undo"),
            Binding::new("ctrl-shift-z", "Redo"),
        ],
        PresetId::Emacs => {
            let mut bindings = vec![
                Binding::new("ctrl-b", "MoveLeft"),
                Binding::new("ctrl-f", "MoveRight"),
                Binding::new("ctrl-p", "MoveUp"),
                Binding::new("ctrl-n", "MoveDown"),
                Binding::new("ctrl-a", "MoveHome"),
                Binding::new("ctrl-e", "MoveEnd"),
                Binding::new("ctrl-d", "Delete"),
                Binding::new("ctrl-k", "DeleteToEndOfLine"),
                Binding::new("ctrl-w", "DeleteToPreviousWordStart"),
                Binding::new("ctrl-/", "Undo"),
            ];
            if !cfg!(target_os = "macos") {
                // F7 alternates: on Linux/Windows the emacs bindings
                // above shadow the built-in `ctrl-a` → `SelectAll` and
                // `ctrl-f` → `Search`, so both actions keep a second
                // home (SPEC REQ-003). The `Search` alternate is
                // `ctrl-shift-f`, not `ctrl-s`: the app-level `SaveFile`
                // owns `ctrl-s` and must keep working (REQ-004), while
                // `ctrl-shift-f` is unbound in the built-in map.
                bindings.push(Binding::new("ctrl-shift-a", "SelectAll"));
                bindings.push(Binding::new("ctrl-shift-f", "Search"));
            }
            bindings
        }
        PresetId::Vim => Vec::new(),
    }
}
