//! Keybinding decision core (issue #191, milestone M1 of
//! `docs/features/keybindings/{SPEC,DESIGN,MILESTONES}.md`): the binding
//! model and action catalog (REQ-001), the built-in preset tables
//! (REQ-003), the resolver with user > preset > built-in precedence
//! (D6), and the portable `keybindings.toml` loader/saver (REQ-002,
//! ADR-02) with the validation/degradation warning classes (REQ-007).
//!
//! Pure logic: no GPUI dependency at runtime, fully unit-testable — the
//! same convention as `workspace.rs`/`view_mode.rs` (DESIGN C1). The GPUI
//! shell (M2, the keymap layer) snapshots the built-in keymap from
//! `App::key_bindings()`, calls [`resolve`], and registers the result
//! after the app bindings (the issue #99 last-registration tie-break).
//! The only GPUI import in this file is inside `cfg(test)`: the catalog
//! fidelity guard pins every catalog ID against the registered gpui-base
//! actions (`gpui::generate_list_of_all_registered_actions`), following
//! the fidelity-guard precedent in `theme.rs`.
//!
//! # Catalog composition (verified against the pinned gpui-base 1.0.0)
//!
//! Action IDs are gpui-base action names verbatim (F1). The catalog is
//! the 39 keystroke-bound editor commands of `gpui_base::input`'s
//! `actions!(input, [...])` (gpui-base-1.0.0
//! `src/input/base/state.rs:88-138`) plus the four selection actions of
//! `gpui_base::actions` (`ui::` namespace, `src/actions.rs:13-27`).
//! Excluded, with reasons:
//!
//! - `ShowCharacterPalette` — DESIGN C1's named "non-keystroke item".
//! - `ActivateToken`, `ShowCompletions`, `ShowHover`, `GoToDefinition` —
//!   declared by gpui-base but bound to no keystroke on any platform
//!   (mouse/programmatic triggers; verified against the 1.0.0
//!   `init()` keymap sweep and gpui-component 1.0.0).
//! - `MoveToStartOfLine`, `MoveToEndOfLine` — declared but bound
//!   nowhere in gpui-base 1.0.0; the keystroke-reachable pair is
//!   `MoveHome`/`MoveEnd`.
//! - `DeleteToBeginningOfLine` — macOS-only built-in binding
//!   (`cmd-backspace`); no SPEC preset lists it, and including it would
//!   leave it unreachable under the empty Default preset on Linux and
//!   Windows (F7). Re-add together with a platform-conditional catalog.
//!
//! Registered action names are namespace-qualified (`input::Copy`,
//! `ui::SelectLeft`); the M2 layer resolves catalog IDs against the gpui
//! action registry by name suffix.

// M1 lands the pure core ahead of the M2 wiring (DESIGN C2): until the
// keymap layer consumes the API, every item below is intentionally
// unused by the binary. Drop this allow when M2 wires the module.
#![allow(dead_code)]

use std::borrow::Cow;
use std::fmt;

mod io;
mod presets;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub use io::{TEMPLATE, load};
pub use io::{ensure_template_file, load_with_validator, save_bindings, save_preset};
pub use presets::preset_bindings;

/// File name of the portable keybindings file inside the config
/// directory (REQ-002). The M2 layer passes `recent::config_dir()` in;
/// this module never touches the environment itself.
pub const FILE_NAME: &str = "keybindings.toml";

/// A catalog action ID. Catalog and preset entries are static strings
/// (the DESIGN's `&'static str`); user-file entries carry the validated
/// runtime spelling, hence the `Cow` — the minimal bridge that keeps the
/// static layers allocation-free (the type alias is otherwise verbatim).
pub type ActionId = Cow<'static, str>;

/// The v1 bindable action catalog (REQ-001): gpui-base `input` action
/// names verbatim (F1), then the `gpui_base::actions` selection actions.
/// The fidelity-guard test pins every ID against the registered
/// gpui-base actions, so a rename in the pinned dependency fails the
/// test suite (see the module doc for the exclusion list).
pub const CATALOG: &[&str] = &[
    // gpui_base::input (namespace `input`) — keystroke-bound commands.
    "AddCursorAbove",
    "AddCursorBelow",
    "Backspace",
    "Copy",
    "Cut",
    "Delete",
    "DeleteToEndOfLine",
    "DeleteToNextWordEnd",
    "DeleteToPreviousWordStart",
    "Escape",
    "Indent",
    "IndentInline",
    "MoveDown",
    "MoveEnd",
    "MoveHome",
    "MoveLeft",
    "MovePageDown",
    "MovePageUp",
    "MoveRight",
    "MoveToNextWord",
    "MoveToEnd",
    "MoveToPreviousWord",
    "MoveToStart",
    "MoveUp",
    "Outdent",
    "OutdentInline",
    "Paste",
    "Redo",
    "Replace",
    "Search",
    "SelectAll",
    "SelectToEnd",
    "SelectToEndOfLine",
    "SelectToNextWordEnd",
    "SelectToPreviousWordStart",
    "SelectToStart",
    "SelectToStartOfLine",
    "ToggleCodeActions",
    "Undo",
    // gpui_base::actions (namespace `ui`) — the four selection actions
    // the SPEC names explicitly (shift+arrows in the built-in map).
    "SelectDown",
    "SelectLeft",
    "SelectRight",
    "SelectUp",
];

/// The gpui keymap context a binding applies to. v1 has exactly one:
/// [`Context::Editor`], the gpui-base `"Input"` context
/// (gpui-base-1.0.0 `src/input/base/state.rs:168` `CONTEXT`) shared by
/// the document editor and every text input (D10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Context {
    Editor,
}

impl Context {
    /// The gpui context name this maps to at registration time (M2).
    pub fn as_str(self) -> &'static str {
        match self {
            Context::Editor => "Input",
        }
    }
}

/// One keys → action mapping (DESIGN C1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    /// Keystroke in gpui syntax: `"ctrl-k"`, `"cmd-left"`.
    pub keys: String,
    /// Catalog action ID.
    pub action: ActionId,
    /// Target keymap context (v1: always [`Context::Editor`]).
    pub context: Context,
}

impl Binding {
    /// Construct a binding for the editor context. Accepts both static
    /// IDs (preset tables, borrowed) and runtime strings (user file).
    pub fn new(keys: &str, action: impl Into<ActionId>) -> Self {
        Self {
            keys: keys.to_string(),
            action: action.into(),
            context: Context::Editor,
        }
    }
}

/// The built-in presets (REQ-003). `Vim` exists from M1 (the file
/// schema accepts it) but its keys run through the intercept-hook state
/// machine (C3, M3; F3), so [`preset_bindings`] is empty for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PresetId {
    #[default]
    Default,
    Eclipse,
    Emacs,
    Vim,
}

impl PresetId {
    /// All presets in settings-panel display order.
    pub const ALL: [PresetId; 4] = [
        PresetId::Default,
        PresetId::Eclipse,
        PresetId::Emacs,
        PresetId::Vim,
    ];

    /// The portable-file spelling (the `preset` value in
    /// `keybindings.toml`).
    pub fn as_str(self) -> &'static str {
        match self {
            PresetId::Default => "default",
            PresetId::Eclipse => "eclipse",
            PresetId::Emacs => "emacs",
            PresetId::Vim => "vim",
        }
    }

    /// Case-insensitive parse of a `preset` value (D8: the user file is
    /// one neutral table holding these four spellings).
    pub fn parse(value: &str) -> Option<PresetId> {
        PresetId::ALL
            .into_iter()
            .find(|preset| preset.as_str().eq_ignore_ascii_case(value))
    }
}

/// One validation/degradation warning (REQ-007). `Clone + PartialEq`
/// for tests (DESIGN "Warning surface"); [`Display`] renders the
/// one-line summary the settings panel shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Warning {
    /// A `[[binding]]` entry names an action outside [`CATALOG`]; the
    /// entry is skipped, the rest of the file still loads.
    UnknownAction { keys: String, action: String },
    /// A `[[binding]]` entry's `keys` failed keystroke validation; the
    /// entry is skipped.
    UnparseableKeys { keys: String },
    /// A lower-precedence duplicate of `(keys, context)`: the `kept`
    /// entry wins, the `skipped` one is dropped (REQ-001, D6). A user
    /// entry duplicating a preset key keeps the user entry — the preset
    /// entry is reported here, not as an error (SPEC edge cases).
    DuplicateBinding {
        keys: String,
        kept: Binding,
        skipped: Binding,
    },
    /// The `preset` field names an unknown preset; Default is used
    /// (REQ-007) and the bindings still load.
    UnknownPreset { value: String },
    /// The file could not be read or parsed; defaults are used.
    FileUnreadable,
    /// An unknown field was ignored; the rest of the file still loads
    /// (ADR-02 — the deliberate inversion of `ui-state.toml`'s strict
    /// `deny_unknown_fields`).
    FieldIgnored { field: String },
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Warning::UnknownAction { keys, action } => write!(
                f,
                "unknown action \"{action}\" for keys \"{keys}\" — entry skipped"
            ),
            Warning::UnparseableKeys { keys } => {
                write!(f, "unparseable keystroke \"{keys}\" — entry skipped")
            }
            Warning::DuplicateBinding {
                keys,
                kept,
                skipped,
            } => write!(
                f,
                "duplicate binding \"{keys}\": kept {}, skipped {}",
                kept.action, skipped.action
            ),
            Warning::UnknownPreset { value } => {
                write!(f, "unknown preset \"{value}\" — using default")
            }
            Warning::FileUnreadable => {
                write!(f, "{FILE_NAME} could not be read — using defaults")
            }
            Warning::FieldIgnored { field } => write!(f, "ignored unknown field \"{field}\""),
        }
    }
}

/// The outcome of [`resolve`]: the ordered registration list plus the
/// duplicate warnings.
#[derive(Debug, Default)]
pub struct ResolvedBindings {
    /// Kept bindings in registration order — built-in entries first,
    /// then preset, then user (DESIGN "Resolver output": registration
    /// order is the precedence semantics in gpui 0.3.0, the last
    /// registration of a keystroke wins — issue #99). Within a layer
    /// the input order is preserved.
    pub bindings: Vec<Binding>,
    /// One [`Warning::DuplicateBinding`] per skipped lower-precedence
    /// duplicate, in detection order (the losing layers are visited
    /// user first, then preset, then built-in).
    pub warnings: Vec<Warning>,
}

/// Resolve the effective binding set (REQ-001, D6): precedence
/// **user > preset > built-in**, duplicates on `(keys, context)`
/// first-wins, one warning per skipped lower-precedence duplicate.
///
/// `builtins` is the startup snapshot of the gpui-base built-in map —
/// the M2 layer takes it from `App::key_bindings()`; the pure module
/// itself never imports GPUI. Total over its inputs: no panics on any
/// combination, including empty layers, empty user files, and every
/// preset ID.
pub fn resolve(
    builtins: &[Binding],
    preset: PresetId,
    user_bindings: &[Binding],
) -> ResolvedBindings {
    let preset_table = preset_bindings(preset);

    // Layers in precedence order, highest first: the first occurrence
    // of a (keys, context) pair wins; later occurrences are skipped
    // with one warning each (REQ-001, D6).
    let layers: [(u8, &[Binding]); 3] = [(2, user_bindings), (1, &preset_table), (0, builtins)];

    let mut seen: Vec<(&str, Context)> = Vec::new();
    let mut winners: Vec<(u8, &Binding)> = Vec::new();
    let mut warnings: Vec<Warning> = Vec::new();

    for (rank, entries) in layers {
        for entry in entries {
            let key = (entry.keys.as_str(), entry.context);
            match seen
                .iter()
                .position(|(seen_keys, seen_context)| *seen_keys == key.0 && *seen_context == key.1)
            {
                // `seen` and `winners` are appended in lockstep, so the
                // position indexes the already-kept higher-precedence
                // entry.
                Some(position) => warnings.push(Warning::DuplicateBinding {
                    keys: entry.keys.clone(),
                    kept: winners[position].1.clone(),
                    skipped: entry.clone(),
                }),
                None => {
                    seen.push(key);
                    winners.push((rank, entry));
                }
            }
        }
    }

    // Registration order: built-ins (rank 0), then preset (1), then
    // user (2) — the exact order C2 registers (DESIGN contract).
    let mut bindings: Vec<Binding> = Vec::with_capacity(winners.len());
    for rank in [0u8, 1, 2] {
        bindings.extend(
            winners
                .iter()
                .filter(|(winner_rank, _)| *winner_rank == rank)
                .map(|(_, entry)| (*entry).clone()),
        );
    }

    ResolvedBindings { bindings, warnings }
}

/// The outcome of loading `keybindings.toml` (DESIGN C1). A missing
/// file degrades silently to [`LoadResult::default`]; every other
/// failure records a warning and still yields the parts that loaded
/// (REQ-002, REQ-007, F4 — never fatal, never blocks startup).
#[derive(Debug, Default)]
pub struct LoadResult {
    /// The active preset selection (the `preset` field; unknown values
    /// fall back to Default with a [`Warning::UnknownPreset`]).
    pub preset: PresetId,
    /// User override bindings that passed validation, in file order.
    pub user_bindings: Vec<Binding>,
    /// File-level warnings in file order. Duplicate detection is
    /// resolver-level: it needs the preset and built-in layers.
    pub warnings: Vec<Warning>,
}

/// The keystroke modifiers gpui 0.3.0's parser accepts, case-insensitively
/// (gpui-0.3.0 `src/platform/keystroke.rs:142-181`: `ctrl`, `alt`,
/// `shift`, `fn`, `secondary`, and `cmd`/`super`/`win` for platform).
const KEYSTROKE_MODIFIERS: &[&str] = &[
    "ctrl",
    "alt",
    "shift",
    "fn",
    "secondary",
    "cmd",
    "super",
    "win",
];

/// The conservative built-in keystroke-syntax stub (DESIGN C1: "unit
/// tests use a lightweight syntax stub").
///
/// Accepts the common forms of the gpui 0.3.0 grammar: a dash-separated
/// run of modifiers followed by exactly one key token (any non-empty
/// string — gpui validates keys by use, not by whitelist), or modifiers
/// alone (the parser accepts a bare modifier as the key itself, e.g.
/// `"ctrl"`). Whitespace is rejected: chords (`ctrl-x ctrl-s`) are
/// deferred (OQ-01/D7). The plain minus key `"-"` is accepted.
///
/// Deliberately conservative at the parser's edges — the trailing-dash
/// key forms (`"ctrl-"`, `"ctrl--"`, which gpui parses as key `-`) are
/// rejected here. M2 injects `gpui::Keystroke::parse` for exact parity;
/// until then this stub only needs to catch realistic garbage.
pub fn basic_keystroke_syntax(keys: &str) -> bool {
    if keys.is_empty() {
        return false;
    }
    if keys == "-" {
        return true;
    }
    if keys.chars().any(char::is_whitespace) {
        return false;
    }
    let mut components = keys.split('-');
    while let Some(component) = components.next() {
        if KEYSTROKE_MODIFIERS.contains(&component.to_ascii_lowercase().as_str()) {
            continue;
        }
        // The first non-modifier component is the key: it must be the
        // last one and non-empty.
        return components.next().is_none() && !component.is_empty();
    }
    // Modifier-only: the gpui parser accepts a bare modifier as the key.
    true
}
