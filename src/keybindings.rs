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
use std::fs;
use std::path::Path;

use toml_edit::DocumentMut;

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
///   bindings; the resolver reports those as [`Warning::DuplicateBinding`]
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

/// Load `<dir>/keybindings.toml` with the conservative built-in
/// keystroke-syntax stub ([`basic_keystroke_syntax`]).
///
/// M2 (C2) calls [`load_with_validator`] with `gpui::Keystroke::parse`
/// for exact parity with the runtime; the stub keeps this module
/// GPUI-free until then (DESIGN C1).
pub fn load(dir: &Path) -> LoadResult {
    load_with_validator(dir, basic_keystroke_syntax)
}

/// Load `<dir>/keybindings.toml` (REQ-002), validating every `keys`
/// value with `is_valid_keystroke` (C2 injects `gpui::Keystroke::parse`;
/// M1 tests and the stub use a lightweight syntax check).
///
/// Best-effort, never fatal (REQ-007, F4):
/// - missing file → silent defaults;
/// - read or parse failure → [`Warning::FileUnreadable`] + defaults;
/// - unknown top-level fields → [`Warning::FieldIgnored`], the rest
///   still loads (ADR-02);
/// - unknown `preset` value → [`Warning::UnknownPreset`], Default is
///   used, the bindings still load;
/// - per-entry problems (invalid keys, unknown action, unknown entry
///   fields) skip just that entry or that field.
pub fn load_with_validator(dir: &Path, is_valid_keystroke: impl Fn(&str) -> bool) -> LoadResult {
    let path = dir.join(FILE_NAME);
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        // First run: no file yet, nothing to warn about (REQ-002).
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return LoadResult::default(),
        Err(_) => return unreadable(),
    };
    let document: DocumentMut = match raw.parse() {
        Ok(document) => document,
        Err(_) => return unreadable(),
    };

    let mut result = LoadResult::default();
    // Walk the root table in document order (toml_edit preserves it via
    // indexmap) so the warnings come out in file order (DESIGN: "in
    // file order"). `toml::Value`'s map is key-sorted, so it cannot
    // carry the file order — hence toml_edit here and in the saver.
    for (field, item) in document.iter() {
        match field {
            "preset" => match item.as_value().and_then(toml_edit::Value::as_str) {
                Some(spelling) => match PresetId::parse(spelling) {
                    Some(preset) => result.preset = preset,
                    None => result.warnings.push(Warning::UnknownPreset {
                        value: spelling.to_string(),
                    }),
                },
                // A non-string `preset` cannot name a preset; report the
                // rendered value and fall back to Default.
                None => result.warnings.push(Warning::UnknownPreset {
                    value: item
                        .as_value()
                        .map(toml_edit::Value::to_string)
                        .unwrap_or_default(),
                }),
            },
            "binding" => load_binding_field(item, &is_valid_keystroke, &mut result),
            _ => result.warnings.push(Warning::FieldIgnored {
                field: field.to_string(),
            }),
        }
    }
    result
}

fn unreadable() -> LoadResult {
    LoadResult {
        warnings: vec![Warning::FileUnreadable],
        ..LoadResult::default()
    }
}

/// Process the `binding` field: the canonical `[[binding]]` form (array
/// of tables) and the inline `binding = [ { ... } ]` form; anything
/// else is reported and ignored, and the rest of the file still loads
/// (ADR-02).
fn load_binding_field(
    item: &toml_edit::Item,
    is_valid_keystroke: &impl Fn(&str) -> bool,
    result: &mut LoadResult,
) {
    if let Some(tables) = item.as_array_of_tables() {
        for table in tables.iter() {
            let fields = table
                .iter()
                .map(|(field, entry)| {
                    (
                        field.to_string(),
                        entry
                            .as_value()
                            .and_then(toml_edit::Value::as_str)
                            .map(str::to_string),
                    )
                })
                .collect();
            load_binding_entry(fields, is_valid_keystroke, result);
        }
        return;
    }
    if let Some(array) = item.as_array() {
        for value in array.iter() {
            match value.as_inline_table() {
                Some(inline) => {
                    let fields = inline
                        .iter()
                        .map(|(field, entry)| {
                            (field.to_string(), entry.as_str().map(str::to_string))
                        })
                        .collect();
                    load_binding_entry(fields, is_valid_keystroke, result);
                }
                None => result.warnings.push(Warning::FieldIgnored {
                    field: "binding".to_string(),
                }),
            }
        }
        return;
    }
    // `binding = "x"` and friends: the whole field is unusable; report
    // it and keep whatever else loaded.
    result.warnings.push(Warning::FieldIgnored {
        field: "binding".to_string(),
    });
}

/// Validate and convert one `[[binding]]` entry (DESIGN data contract):
/// unknown entry fields are ignored with a warning (ADR-02), invalid
/// keys or an unknown action skip just this entry, and the rest of the
/// file still loads (D6). `fields` are the entry's `(field, string
/// value)` pairs in document order; a non-string value reads as absent.
fn load_binding_entry(
    fields: Vec<(String, Option<String>)>,
    is_valid_keystroke: &impl Fn(&str) -> bool,
    result: &mut LoadResult,
) {
    let mut keys: Option<String> = None;
    let mut action: Option<String> = None;
    for (field, value) in &fields {
        match field.as_str() {
            "keys" => keys = value.clone(),
            "action" => action = value.clone(),
            // DESIGN's `keybindings.toml` contract: `context` is
            // optional and `"editor"` in v1 (every binding targets
            // `Context::Editor`). Accept it silently; only an
            // unsupported value degrades to a warning (ADR-02), and
            // the entry still loads.
            "context"
                if value
                    .as_deref()
                    .is_some_and(|v| v.eq_ignore_ascii_case("editor")) => {}
            "context" => result.warnings.push(Warning::FieldIgnored {
                field: "binding.context".to_string(),
            }),
            _ => result.warnings.push(Warning::FieldIgnored {
                field: format!("binding.{field}"),
            }),
        }
    }
    let keys = keys.unwrap_or_default();
    let action = action.unwrap_or_default();
    if !is_valid_keystroke(&keys) {
        result.warnings.push(Warning::UnparseableKeys { keys });
        return;
    }
    if !CATALOG.contains(&action.as_str()) {
        result
            .warnings
            .push(Warning::UnknownAction { keys, action });
        return;
    }
    result.user_bindings.push(Binding::new(&keys, action));
}

/// The commented starter template [`ensure_template_file`] writes when
/// no `keybindings.toml` exists (the settings "Open file" action,
/// REQ-005).
pub const TEMPLATE: &str = r#"# slate-md keybindings — portable user configuration (issue #191).
#
# One file migrates the whole setup across machines and OSes: copy it
# to the config directory as keybindings.toml. No absolute paths, no
# per-OS sections (D8).
#
# preset selects the built-in scheme: "default" | "eclipse" | "emacs"
# | "vim". The vim preset's modal layer arrives with M3.
preset = "default"

# User overrides. Precedence: this file > preset > built-in; on a
# duplicate (same keys + context) the first occurrence wins and a
# warning is recorded. `keys` uses gpui keystroke syntax ("ctrl-k",
# "cmd-left"); `action` is a catalog ID ("DeleteToEndOfLine",
# "SelectLeft", ... — see CATALOG in src/keybindings.rs).
#
# [[binding]]
# keys = "ctrl-k"
# action = "DeleteToEndOfLine"
"#;

/// Create `<dir>/keybindings.toml` from [`TEMPLATE`] when missing; an
/// existing file is never touched (REQ-005 "Open file" first-run).
pub fn ensure_template_file(dir: &Path) -> Result<(), String> {
    let path = dir.join(FILE_NAME);
    if path.exists() {
        return Ok(());
    }
    fs::create_dir_all(dir).map_err(|err| format!("could not create {}: {err}", dir.display()))?;
    fs::write(&path, TEMPLATE).map_err(|err| format!("could not write {}: {err}", path.display()))
}

/// Patch only the `preset` field of `<dir>/keybindings.toml` via
/// `toml_edit`, preserving user comments, formatting, and manual
/// `[[binding]]` entries (REQ-005). A missing file gets the commented
/// template first ([`ensure_template_file`]), so a first-run switch
/// still leaves a documented file behind.
///
/// Best-effort (F4): an `Err` never panics and never blocks the
/// in-session preset switch — the M2 layer applies the switch regardless
/// and surfaces the error. A corrupt file is reported, not overwritten
/// (its contents stay recoverable by hand).
pub fn save_preset(dir: &Path, preset: PresetId) -> Result<(), String> {
    let path = dir.join(FILE_NAME);
    let mut document = match fs::read_to_string(&path) {
        Ok(raw) => parse_document(&raw)?,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            ensure_template_file(dir)?;
            let raw = fs::read_to_string(&path)
                .map_err(|err| format!("could not read {}: {err}", path.display()))?;
            parse_document(&raw)?
        }
        Err(err) => {
            return Err(format!("could not read {}: {err}", path.display()));
        }
    };
    document["preset"] = toml_edit::Item::Value(toml_edit::Value::from(preset.as_str()));
    fs::create_dir_all(dir).map_err(|err| format!("could not create {}: {err}", dir.display()))?;
    fs::write(&path, document.to_string())
        .map_err(|err| format!("could not write {}: {err}", path.display()))
}

/// Issue #201 (M3, DESIGN Decision 3): the explicit-save write — patch
/// the `preset` field **and** replace the user `[[binding]]` entries
/// with `user` (in draft order) via `toml_edit`, preserving the
/// document's comments, key order, and formatting exactly like
/// [`save_preset`]. An existing `binding` key keeps its document
/// position (the replacement value swaps in place); when the file has
/// no `binding` key the entries are appended after the other fields.
/// An empty `user` removes the `binding` key entirely — the committed
/// per-action Restore (the file then carries no stale override).
///
/// A missing file gets the commented template first
/// ([`ensure_template_file`]); a corrupt file is reported and never
/// overwritten (its contents stay recoverable by hand).
pub fn save_bindings(dir: &Path, preset: PresetId, user: &[Binding]) -> Result<(), String> {
    let path = dir.join(FILE_NAME);
    let mut document = match fs::read_to_string(&path) {
        Ok(raw) => parse_document(&raw)?,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            ensure_template_file(dir)?;
            let raw = fs::read_to_string(&path)
                .map_err(|err| format!("could not read {}: {err}", path.display()))?;
            parse_document(&raw)?
        }
        Err(err) => {
            return Err(format!("could not read {}: {err}", path.display()));
        }
    };
    document["preset"] = toml_edit::Item::Value(toml_edit::Value::from(preset.as_str()));
    if user.is_empty() {
        // A committed Restore: drop the `binding` key completely so
        // the saved file carries no stale override entries.
        document.remove("binding");
    } else {
        let mut entries = toml_edit::ArrayOfTables::new();
        for binding in user {
            let keys: &str = &binding.keys;
            let action: &str = &binding.action;
            let mut entry = toml_edit::Table::new();
            entry["keys"] = toml_edit::Item::Value(toml_edit::Value::from(keys));
            entry["action"] = toml_edit::Item::Value(toml_edit::Value::from(action));
            entries.push(entry);
        }
        // IndexTable insert-or-modify: an existing `binding` key keeps
        // its position and the replacement value swaps in place. Carry
        // the old section's leading decor (the comments and blank lines
        // above `[[binding]]`) onto the first replacement entry so the
        // user's comments survive the explicit save.
        if let Some(old_first) = document
            .get("binding")
            .and_then(|item| item.as_array_of_tables())
            .and_then(|array| array.iter().next())
        {
            if let Some(new_first) = entries.iter_mut().next() {
                if let Some(prefix) = old_first.decor().prefix() {
                    new_first.decor_mut().set_prefix(prefix.clone());
                }
            }
        }
        document["binding"] = toml_edit::Item::ArrayOfTables(entries);
    }
    fs::create_dir_all(dir).map_err(|err| format!("could not create {}: {err}", dir.display()))?;
    fs::write(&path, document.to_string())
        .map_err(|err| format!("could not write {}: {err}", path.display()))
}

fn parse_document(raw: &str) -> Result<DocumentMut, String> {
    raw.parse::<DocumentMut>()
        .map_err(|err| format!("{FILE_NAME} could not be parsed: {err}"))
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

#[cfg(test)]
mod tests {
    use super::*;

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

    // --- catalog (REQ-001) -------------------------------------------------

    #[test]
    fn catalog_ids_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for id in CATALOG {
            assert!(seen.insert(*id), "duplicate catalog ID {id:?}");
        }
    }

    /// Fidelity guard (the `theme.rs` precedent): every catalog ID is a
    /// registered gpui-base action, so a rename in the pinned dependency
    /// fails this test instead of silently shipping a dead catalog.
    /// Registered names are namespace-qualified (`input::Copy`,
    /// `ui::SelectLeft`), hence the suffix match.
    #[test]
    fn every_catalog_id_is_a_registered_gpui_base_action() {
        let registered: Vec<&str> = gpui::generate_list_of_all_registered_actions()
            .map(|action| action.name)
            .collect();
        assert!(
            !registered.is_empty(),
            "the gpui action registry is empty — inventory collected nothing"
        );
        for id in CATALOG {
            let namespaced = format!("::{id}");
            assert!(
                registered
                    .iter()
                    .any(|name| *name == *id || name.ends_with(&namespaced)),
                "catalog ID {id:?} is not a registered gpui-base action"
            );
        }
    }

    // --- resolver (REQ-001, D6) --------------------------------------------

    #[test]
    fn resolve_default_preset_reproduces_the_builtin_map() {
        // REQ-003 acceptance: the Default preset yields the same
        // resolved bindings as the untouched built-in map (F6).
        let baseline = builtin_baseline();
        let resolved = resolve(&baseline, PresetId::Default, &[]);
        assert!(resolved.warnings.is_empty());
        assert_eq!(resolved.bindings, baseline);
        assert!(preset_bindings(PresetId::Default).is_empty());
    }

    #[test]
    fn resolve_applies_user_over_preset_over_builtin_precedence() {
        let baseline = vec![binding("ctrl-k", "DeleteToEndOfLine")];
        // The emacs preset maps ctrl-k → DeleteToEndOfLine too; a user
        // override on the same keys must win (D6).
        let user = vec![binding("ctrl-k", "Copy")];
        let resolved = resolve(&baseline, PresetId::Emacs, &user);
        // Exactly one ctrl-k survives — the user entry — while the rest
        // of the emacs table keeps its other keys.
        let ctrl_k: Vec<&Binding> = resolved
            .bindings
            .iter()
            .filter(|b| b.keys == "ctrl-k")
            .collect();
        assert_eq!(ctrl_k.len(), 1);
        assert_eq!(ctrl_k[0].action.as_ref(), "Copy");
        assert_eq!(
            resolved.warnings,
            vec![
                // user beats preset ...
                Warning::DuplicateBinding {
                    keys: "ctrl-k".to_string(),
                    kept: binding("ctrl-k", "Copy"),
                    skipped: binding("ctrl-k", "DeleteToEndOfLine"),
                },
                // ... and both beat the built-in entry.
                Warning::DuplicateBinding {
                    keys: "ctrl-k".to_string(),
                    kept: binding("ctrl-k", "Copy"),
                    skipped: binding("ctrl-k", "DeleteToEndOfLine"),
                },
            ]
        );
    }

    #[test]
    fn resolve_first_wins_duplicate_emits_one_warning_per_skipped_entry() {
        let baseline = vec![binding("ctrl-c", "Copy")];
        // The user layer duplicates itself: the first occurrence wins,
        // the second is skipped with exactly one warning.
        let user = vec![
            binding("ctrl-c", "Cut"),
            binding("ctrl-c", "Paste"),
            binding("ctrl-k", "DeleteToEndOfLine"),
        ];
        let resolved = resolve(&baseline, PresetId::Default, &user);
        let duplicates: Vec<&Warning> = resolved
            .warnings
            .iter()
            .filter(|warning| matches!(warning, Warning::DuplicateBinding { .. }))
            .collect();
        assert_eq!(duplicates.len(), 2, "one warning per skipped duplicate");
        assert!(resolved.warnings.contains(&Warning::DuplicateBinding {
            keys: "ctrl-c".to_string(),
            kept: binding("ctrl-c", "Cut"),
            skipped: binding("ctrl-c", "Paste"),
        }));
        // The built-in ctrl-c → Copy lost to the user entry.
        assert!(resolved.warnings.contains(&Warning::DuplicateBinding {
            keys: "ctrl-c".to_string(),
            kept: binding("ctrl-c", "Cut"),
            skipped: binding("ctrl-c", "Copy"),
        }));
        // Registration order: no built-ins survive, then user entries
        // in input order (the built-in layer kept nothing here).
        let keys: Vec<&str> = resolved.bindings.iter().map(|b| b.keys.as_str()).collect();
        assert_eq!(keys, vec!["ctrl-c", "ctrl-k"]);
        assert_eq!(resolved.bindings[0].action.as_ref(), "Cut");
    }

    #[test]
    fn resolve_output_order_is_builtin_then_preset_then_user() {
        let baseline = vec![binding("ctrl-o", "Noop1")];
        let user = vec![binding("ctrl-u", "Noop2")];
        let emacs = preset_bindings(PresetId::Emacs);
        let resolved = resolve(&baseline, PresetId::Emacs, &user);
        // All three layers use disjoint keys here: nothing is dropped as
        // a duplicate, and the registration order is built-in, preset,
        // user (DESIGN "Resolver output").
        let keys: Vec<&str> = resolved.bindings.iter().map(|b| b.keys.as_str()).collect();
        assert_eq!(keys.len(), 1 + emacs.len() + 1);
        assert_eq!(keys[0], "ctrl-o");
        assert_eq!(
            keys[1..1 + emacs.len()],
            emacs.iter().map(|b| b.keys.as_str()).collect::<Vec<_>>()[..]
        );
        assert_eq!(keys[keys.len() - 1], "ctrl-u");
    }

    #[test]
    fn resolve_is_total_over_inputs() {
        // No panics on any combination, including empty layers.
        for preset in PresetId::ALL {
            let resolved = resolve(&[], preset, &[]);
            if preset == PresetId::Default {
                assert!(resolved.bindings.is_empty());
            } else {
                assert_eq!(
                    resolved.bindings.len(),
                    preset_bindings(preset).len(),
                    "preset {preset:?} with empty layers"
                );
            }
            assert!(resolved.warnings.is_empty());
        }
        // Duplicated user entries on every preset keep the first.
        let user = vec![binding("ctrl-k", "Copy"), binding("ctrl-k", "Cut")];
        for preset in PresetId::ALL {
            let resolved = resolve(&[], preset, &user);
            let ctrl_k: Vec<&Binding> = resolved
                .bindings
                .iter()
                .filter(|b| b.keys == "ctrl-k")
                .collect();
            assert_eq!(ctrl_k.len(), 1, "exactly one ctrl-k for {preset:?}");
            assert_eq!(
                ctrl_k[0].action.as_ref(),
                "Copy",
                "first wins for {preset:?}"
            );
            for warning in &resolved.warnings {
                if let Warning::DuplicateBinding { keys, .. } = warning {
                    assert_eq!(keys, "ctrl-k", "only ctrl-k duplicates for {preset:?}");
                }
            }
            // Everything besides the one surviving user entry comes
            // from the preset table minus its own ctrl-k (if any).
            let preset_entries = preset_bindings(preset);
            assert_eq!(
                resolved.bindings.len(),
                1 + preset_entries.iter().filter(|b| b.keys != "ctrl-k").count(),
                "binding count for {preset:?}"
            );
        }
    }

    // --- preset tables (REQ-003) --------------------------------------------

    #[test]
    fn preset_tables_only_reference_catalog_actions() {
        for preset in PresetId::ALL {
            for entry in preset_bindings(preset) {
                assert!(
                    CATALOG.contains(&entry.action.as_ref()),
                    "preset {preset:?} references non-catalog action {:?}",
                    entry.action
                );
                assert_eq!(entry.context, Context::Editor);
                assert!(
                    basic_keystroke_syntax(&entry.keys),
                    "preset {preset:?} keys {:?} fail the syntax stub",
                    entry.keys
                );
            }
        }
    }

    #[test]
    fn representative_emacs_keys() {
        let emacs = preset_bindings(PresetId::Emacs);
        // The MILESTONES representative assertions.
        assert_key(&emacs, "ctrl-k", "DeleteToEndOfLine");
        assert_key(&emacs, "ctrl-a", "MoveHome");
        assert_key(&emacs, "ctrl-e", "MoveEnd");
        assert_key(&emacs, "ctrl-b", "MoveLeft");
        assert_key(&emacs, "ctrl-f", "MoveRight");
        assert_key(&emacs, "ctrl-p", "MoveUp");
        assert_key(&emacs, "ctrl-n", "MoveDown");
        assert_key(&emacs, "ctrl-d", "Delete");
        assert_key(&emacs, "ctrl-w", "DeleteToPreviousWordStart");
        assert_key(&emacs, "ctrl-/", "Undo");
    }

    #[test]
    fn representative_eclipse_keys() {
        let eclipse = preset_bindings(PresetId::Eclipse);
        // The MILESTONES representative assertion.
        assert_key(&eclipse, "ctrl-right", "MoveToNextWord");
        assert_key(&eclipse, "ctrl-left", "MoveToPreviousWord");
        assert_key(&eclipse, "ctrl-c", "Copy");
        assert_key(&eclipse, "ctrl-x", "Cut");
        assert_key(&eclipse, "ctrl-v", "Paste");
        assert_key(&eclipse, "ctrl-z", "Undo");
        assert_key(&eclipse, "ctrl-shift-z", "Redo");
    }

    #[test]
    fn emacs_alternates_protect_selectall_and_search_off_macos() {
        let emacs = preset_bindings(PresetId::Emacs);
        // The emacs preset never rebinds the app-level `ctrl-s`
        // (`SaveFile`) on any platform — SPEC REQ-003 permits
        // shadowing only ctrl-b/ctrl-n/ctrl-w, and REQ-004 requires
        // the app-level shortcuts (⌘/Ctrl+S etc.) to keep working.
        assert!(!emacs.iter().any(|b| b.keys == "ctrl-s"));
        if cfg!(target_os = "macos") {
            // On macOS the built-in map keeps SelectAll on cmd-a and
            // Search on cmd-f; emacs shadows neither.
            assert!(!emacs.iter().any(|b| b.keys == "ctrl-shift-a"));
            assert!(!emacs.iter().any(|b| b.keys == "ctrl-shift-f"));
            return;
        }
        // Linux/Windows: ctrl-a/ctrl-f are shadowed by the emacs
        // bindings, so both actions keep an alternate (F7). The
        // Search alternate avoids the app-level `ctrl-s` —
        // `ctrl-shift-f` is unbound in the built-in map.
        assert_key(&emacs, "ctrl-shift-a", "SelectAll");
        assert_key(&emacs, "ctrl-shift-f", "Search");
    }

    /// The F7 spot-check (SPEC REQ-003, MILESTONES exit criteria): no
    /// preset override may orphan a catalog action the built-in map
    /// reaches on the current platform. The check has teeth: the emacs
    /// preset shadows the built-in `ctrl-a` → `SelectAll` on
    /// Linux/Windows, and without the F7 alternate the resolved set
    /// would lose `SelectAll` entirely.
    #[test]
    fn f7_no_preset_orphans_a_builtin_reachable_action() {
        for preset in [PresetId::Eclipse, PresetId::Emacs] {
            let baseline = builtin_baseline();
            let resolved = resolve(&baseline, preset, &[]);
            for action in CATALOG {
                let builtin_reachable = baseline.iter().any(|b| b.action == *action);
                if !builtin_reachable {
                    continue;
                }
                assert!(
                    resolved.bindings.iter().any(|b| b.action == *action),
                    "preset {preset:?} orphaned built-in-reachable action {action:?}"
                );
            }
        }
    }

    // --- loader (REQ-002, REQ-007) ------------------------------------------

    #[test]
    fn load_missing_file_yields_silent_defaults() {
        let dir = std::env::temp_dir().join(format!("slate-md-kb-missing-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let result = load(&dir);
        assert_eq!(result.preset, PresetId::Default);
        assert!(result.user_bindings.is_empty());
        assert!(result.warnings.is_empty());
    }

    #[test]
    fn load_malformed_toml_yields_defaults_and_file_unreadable() {
        let dir = std::env::temp_dir().join(format!("slate-md-kb-bad-{}", std::process::id()));
        write_file(&dir, "preset = \n[[binding\nkeys =");
        let result = load(&dir);
        assert_eq!(result.preset, PresetId::Default);
        assert!(result.user_bindings.is_empty());
        assert_eq!(result.warnings, vec![Warning::FileUnreadable]);
    }

    #[test]
    fn load_unreadable_file_yields_defaults_and_file_unreadable() {
        // A directory at the file's path: the read fails on every OS.
        let dir = std::env::temp_dir().join(format!("slate-md-kb-dir-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(FILE_NAME)).unwrap();
        let result = load(&dir);
        assert_eq!(result.warnings, vec![Warning::FileUnreadable]);
        assert_eq!(result.preset, PresetId::Default);
    }

    #[test]
    fn load_valid_file_parses_preset_and_bindings() {
        let dir = std::env::temp_dir().join(format!("slate-md-kb-ok-{}", std::process::id()));
        write_file(
            &dir,
            "preset = \"emacs\"\n\n[[binding]]\nkeys = \"ctrl-k\"\naction = \"Copy\"\n",
        );
        let result = load(&dir);
        assert_eq!(result.preset, PresetId::Emacs);
        assert_eq!(result.user_bindings, vec![binding("ctrl-k", "Copy")]);
        assert!(result.warnings.is_empty());
    }

    #[test]
    fn load_preset_is_case_insensitive() {
        let dir = std::env::temp_dir().join(format!("slate-md-kb-case-{}", std::process::id()));
        write_file(&dir, "preset = \"Emacs\"\n");
        assert_eq!(load(&dir).preset, PresetId::Emacs);
    }

    #[test]
    fn load_unknown_top_level_field_warns_and_keeps_loading() {
        let dir = std::env::temp_dir().join(format!("slate-md-kb-field-{}", std::process::id()));
        write_file(
            &dir,
            "theme = \"dark\"\npreset = \"eclipse\"\n[[binding]]\nkeys = \"ctrl-k\"\naction = \"Copy\"\n",
        );
        let result = load(&dir);
        assert_eq!(result.preset, PresetId::Eclipse);
        assert_eq!(result.user_bindings, vec![binding("ctrl-k", "Copy")]);
        assert_eq!(
            result.warnings,
            vec![Warning::FieldIgnored {
                field: "theme".to_string()
            }]
        );
    }

    #[test]
    fn load_unknown_preset_falls_back_to_default_and_keeps_bindings() {
        let dir =
            std::env::temp_dir().join(format!("slate-md-kb-unknownpreset-{}", std::process::id()));
        write_file(
            &dir,
            "preset = \"sublime\"\n[[binding]]\nkeys = \"ctrl-k\"\naction = \"Copy\"\n",
        );
        let result = load(&dir);
        assert_eq!(result.preset, PresetId::Default);
        assert_eq!(result.user_bindings, vec![binding("ctrl-k", "Copy")]);
        assert_eq!(
            result.warnings,
            vec![Warning::UnknownPreset {
                value: "sublime".to_string()
            }]
        );
    }

    #[test]
    fn load_unknown_action_skips_entry_with_warning() {
        let dir =
            std::env::temp_dir().join(format!("slate-md-kb-badaction-{}", std::process::id()));
        write_file(
            &dir,
            "[[binding]]\nkeys = \"ctrl-k\"\naction = \"FlyToMoon\"\n\n[[binding]]\nkeys = \"ctrl-e\"\naction = \"MoveEnd\"\n",
        );
        let result = load(&dir);
        assert_eq!(result.user_bindings, vec![binding("ctrl-e", "MoveEnd")]);
        assert_eq!(
            result.warnings,
            vec![Warning::UnknownAction {
                keys: "ctrl-k".to_string(),
                action: "FlyToMoon".to_string(),
            }]
        );
    }

    #[test]
    fn load_unparseable_keys_skips_entry_with_warning() {
        let dir = std::env::temp_dir().join(format!("slate-md-kb-badkeys-{}", std::process::id()));
        write_file(
            &dir,
            "[[binding]]\nkeys = \"ctrl-k ctrl-j\"\naction = \"Copy\"\n\n[[binding]]\nkeys = \"ctrl-e\"\naction = \"MoveEnd\"\n",
        );
        // The stub rejects whitespace (chords deferred, OQ-01).
        let result = load(&dir);
        assert_eq!(result.user_bindings, vec![binding("ctrl-e", "MoveEnd")]);
        assert_eq!(
            result.warnings,
            vec![Warning::UnparseableKeys {
                keys: "ctrl-k ctrl-j".to_string(),
            }]
        );
    }

    #[test]
    fn load_with_validator_injects_the_keystroke_check() {
        let dir = std::env::temp_dir().join(format!("slate-md-kb-inject-{}", std::process::id()));
        write_file(
            &dir,
            "[[binding]]\nkeys = \"ctrl-k\"\naction = \"Copy\"\n\n[[binding]]\nkeys = \"cmd-q\"\naction = \"Cut\"\n",
        );
        // C2 injects gpui::Keystroke::parse; the test injects a strict
        // predicate that only knows ctrl-k (DESIGN C1).
        let result = load_with_validator(&dir, |keys| keys == "ctrl-k");
        assert_eq!(result.user_bindings, vec![binding("ctrl-k", "Copy")]);
        assert_eq!(
            result.warnings,
            vec![Warning::UnparseableKeys {
                keys: "cmd-q".to_string(),
            }]
        );
    }

    #[test]
    fn load_binding_entry_unknown_field_warns_and_keeps_entry() {
        let dir =
            std::env::temp_dir().join(format!("slate-md-kb-entryfield-{}", std::process::id()));
        write_file(
            &dir,
            "[[binding]]\nkeys = \"ctrl-k\"\naction = \"Copy\"\nwhen = \"editor\"\n",
        );
        let result = load(&dir);
        assert_eq!(result.user_bindings, vec![binding("ctrl-k", "Copy")]);
        assert_eq!(
            result.warnings,
            vec![Warning::FieldIgnored {
                field: "binding.when".to_string()
            }]
        );
    }

    #[test]
    fn load_binding_entry_missing_fields_are_reported() {
        let dir =
            std::env::temp_dir().join(format!("slate-md-kb-missingfields-{}", std::process::id()));
        write_file(
            &dir,
            "[[binding]]\nkeys = \"ctrl-k\"\n\n[[binding]]\naction = \"Copy\"\n",
        );
        let result = load(&dir);
        assert!(result.user_bindings.is_empty());
        assert_eq!(
            result.warnings,
            vec![
                // No action: the entry's action is unknown ("" names
                // nothing in the catalog).
                Warning::UnknownAction {
                    keys: "ctrl-k".to_string(),
                    action: String::new(),
                },
                // No keys: the empty keystroke fails validation.
                Warning::UnparseableKeys {
                    keys: String::new(),
                },
            ]
        );
    }

    #[test]
    fn load_records_warnings_in_file_order() {
        let dir = std::env::temp_dir().join(format!("slate-md-kb-order-{}", std::process::id()));
        write_file(
            &dir,
            "extra = 1\npreset = \"emacs\"\nmore = 2\n\n[[binding]]\nkeys = \"ctrl-k\"\naction = \"Nope\"\n\n[[binding]]\nkeys = \"ctrl-e\"\naction = \"MoveEnd\"\n",
        );
        let result = load(&dir);
        assert_eq!(result.preset, PresetId::Emacs);
        assert_eq!(result.user_bindings, vec![binding("ctrl-e", "MoveEnd")]);
        assert_eq!(
            result.warnings,
            vec![
                Warning::FieldIgnored {
                    field: "extra".to_string()
                },
                Warning::FieldIgnored {
                    field: "more".to_string()
                },
                Warning::UnknownAction {
                    keys: "ctrl-k".to_string(),
                    action: "Nope".to_string(),
                },
            ]
        );
    }

    #[test]
    fn load_non_table_document_is_unreadable() {
        let dir = std::env::temp_dir().join(format!("slate-md-kb-nontable-{}", std::process::id()));
        write_file(&dir, "42\n");
        let result = load(&dir);
        assert_eq!(result.warnings, vec![Warning::FileUnreadable]);
    }

    // --- saver (REQ-005) ------------------------------------------------------

    #[test]
    fn save_preset_round_trips_every_preset() {
        let dir =
            std::env::temp_dir().join(format!("slate-md-kb-roundtrip-{}", std::process::id()));
        for preset in PresetId::ALL {
            let _ = fs::remove_dir_all(&dir);
            save_preset(&dir, preset).unwrap();
            let result = load(&dir);
            assert_eq!(result.preset, preset, "round-trip for {preset:?}");
            assert!(result.user_bindings.is_empty());
            assert!(result.warnings.is_empty());
        }
    }

    #[test]
    fn save_preset_preserves_comments_and_manual_entries() {
        let dir = std::env::temp_dir().join(format!("slate-md-kb-preserve-{}", std::process::id()));
        write_file(
            &dir,
            "# my hand-written comment\npreset = \"default\" # trailing note\n\n[[binding]]\nkeys = \"ctrl-k\"\naction = \"Copy\"\n",
        );
        save_preset(&dir, PresetId::Emacs).unwrap();
        let text = fs::read_to_string(dir.join(FILE_NAME)).unwrap();
        assert!(text.contains("# my hand-written comment"));
        assert!(text.contains("keys = \"ctrl-k\""));
        assert!(text.contains("action = \"Copy\""));
        assert!(text.contains("emacs"));
        assert!(!text.contains("\"default\""));
        // The patched file still loads: preset + the manual entry.
        let result = load(&dir);
        assert_eq!(result.preset, PresetId::Emacs);
        assert_eq!(result.user_bindings, vec![binding("ctrl-k", "Copy")]);
    }

    #[test]
    fn save_preset_on_missing_file_creates_the_template_then_patches() {
        let dir =
            std::env::temp_dir().join(format!("slate-md-kb-firstsave-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        save_preset(&dir, PresetId::Eclipse).unwrap();
        let text = fs::read_to_string(dir.join(FILE_NAME)).unwrap();
        // The template's documentation survives the first patch.
        assert!(text.contains("# slate-md keybindings"));
        assert!(text.contains("preset = \"eclipse\""));
        assert_eq!(load(&dir).preset, PresetId::Eclipse);
    }

    #[test]
    fn save_preset_on_corrupt_file_reports_and_keeps_contents() {
        let dir = std::env::temp_dir().join(format!("slate-md-kb-corrupt-{}", std::process::id()));
        write_file(&dir, "preset = \n[[binding\n");
        assert!(save_preset(&dir, PresetId::Emacs).is_err());
        let text = fs::read_to_string(dir.join(FILE_NAME)).unwrap();
        assert!(
            text.contains("[[binding"),
            "the corrupt file is not overwritten"
        );
    }

    #[test]
    fn save_bindings_round_trips_overrides_and_preset() {
        let dir = std::env::temp_dir().join(format!("slate-md-kb-save-rt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let user = vec![
            binding("ctrl-k", "Copy"),
            binding("ctrl-alt-right", "MoveToNextWord"),
        ];
        save_bindings(&dir, PresetId::Emacs, &user).unwrap();
        let result = load(&dir);
        assert_eq!(result.preset, PresetId::Emacs);
        assert_eq!(result.user_bindings, user, "draft order survives the save");
        assert!(result.warnings.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_bindings_preserves_comments_and_document_order() {
        let dir =
            std::env::temp_dir().join(format!("slate-md-kb-save-comments-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        write_file(
            &dir,
            "# top comment\n\n# comment above the preset\npreset = \"default\"\n\n# comment above the entries\n[[binding]]\nkeys = \"ctrl-k\"\naction = \"Copy\"\n\n# trailing comment\n",
        );
        save_bindings(&dir, PresetId::Eclipse, &[binding("ctrl-j", "Paste")]).unwrap();
        let text = fs::read_to_string(dir.join(FILE_NAME)).unwrap();
        assert!(text.contains("# top comment"), "top comment: {text}");
        assert!(
            text.contains("# comment above the preset"),
            "preset comment: {text}"
        );
        assert!(
            text.contains("# comment above the entries"),
            "binding-section comment keeps its position: {text}"
        );
        assert!(text.contains("# trailing comment"), "trailing: {text}");
        assert!(!text.contains("ctrl-k"), "the replaced entry is gone: {text}");
        // The `binding` key stays between `preset` and the trailing
        // comment — document order preserved.
        let preset_at = text.find("preset = ").expect("preset field");
        let binding_at = text.find("[[binding]]").expect("binding entries");
        let trailing_at = text.find("# trailing comment").expect("trailing");
        assert!(preset_at < binding_at && binding_at < trailing_at, "{text}");
        let result = load(&dir);
        assert_eq!(result.preset, PresetId::Eclipse);
        assert_eq!(result.user_bindings, vec![binding("ctrl-j", "Paste")]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_bindings_empty_draft_removes_the_entries() {
        let dir = std::env::temp_dir().join(format!("slate-md-kb-save-empty-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        write_file(
            &dir,
            "preset = \"default\"\n[[binding]]\nkeys = \"ctrl-k\"\naction = \"Copy\"\n",
        );
        // The committed per-action Restore: an empty draft drops the
        // `binding` key entirely (no stale override on disk).
        save_bindings(&dir, PresetId::Default, &[]).unwrap();
        let text = fs::read_to_string(dir.join(FILE_NAME)).unwrap();
        assert!(!text.contains("[[binding]]"), "no stale entries: {text}");
        let result = load(&dir);
        assert_eq!(result.preset, PresetId::Default);
        assert!(result.user_bindings.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_bindings_on_missing_file_creates_the_template_then_patches() {
        let dir = std::env::temp_dir().join(format!("slate-md-kb-save-first-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        save_bindings(&dir, PresetId::Vim, &[binding("ctrl-k", "Copy")]).unwrap();
        let text = fs::read_to_string(dir.join(FILE_NAME)).unwrap();
        assert!(text.contains("# slate-md keybindings"), "template docs: {text}");
        assert!(text.contains("ctrl-k") && text.contains("Copy"));
        let result = load(&dir);
        assert_eq!(result.preset, PresetId::Vim);
        assert_eq!(result.user_bindings, vec![binding("ctrl-k", "Copy")]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_bindings_on_corrupt_file_reports_and_keeps_contents() {
        let dir = std::env::temp_dir().join(format!("slate-md-kb-save-corrupt-{}", std::process::id()));
        write_file(&dir, "preset = \n[[binding\n");
        assert!(save_bindings(&dir, PresetId::Emacs, &[binding("ctrl-k", "Copy")]).is_err());
        let text = fs::read_to_string(dir.join(FILE_NAME)).unwrap();
        assert!(
            text.contains("[[binding"),
            "the corrupt file is not overwritten: {text}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ensure_template_file_creates_once_and_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("slate-md-kb-template-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        ensure_template_file(&dir).unwrap();
        let path = dir.join(FILE_NAME);
        let first = fs::read_to_string(&path).unwrap();
        assert_eq!(first, TEMPLATE);
        // A second call is a no-op, even after a hand edit.
        fs::write(&path, "# hand edited\npreset = \"emacs\"\n").unwrap();
        ensure_template_file(&dir).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# hand edited\npreset = \"emacs\"\n"
        );
        // The template loads as Default with no warnings.
        let _ = fs::remove_dir_all(&dir);
        ensure_template_file(&dir).unwrap();
        let result = load(&dir);
        assert_eq!(result.preset, PresetId::Default);
        assert!(result.user_bindings.is_empty());
        assert!(result.warnings.is_empty());
    }

    // --- keystroke syntax stub (DESIGN C1) -----------------------------------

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

    // --- presets + warnings plumbing ------------------------------------------

    #[test]
    fn preset_id_parse_round_trips() {
        for preset in PresetId::ALL {
            assert_eq!(PresetId::parse(preset.as_str()), Some(preset));
            assert_eq!(
                PresetId::parse(&preset.as_str().to_uppercase()),
                Some(preset)
            );
        }
        assert_eq!(PresetId::parse("sublime"), None);
        assert_eq!(PresetId::parse(""), None);
    }

    #[test]
    fn warning_display_summaries_are_one_line() {
        let warnings = vec![
            Warning::UnknownAction {
                keys: "ctrl-k".to_string(),
                action: "Nope".to_string(),
            },
            Warning::UnparseableKeys {
                keys: "ctrl- ctrl-j".to_string(),
            },
            Warning::DuplicateBinding {
                keys: "ctrl-c".to_string(),
                kept: binding("ctrl-c", "Cut"),
                skipped: binding("ctrl-c", "Copy"),
            },
            Warning::UnknownPreset {
                value: "sublime".to_string(),
            },
            Warning::FileUnreadable,
            Warning::FieldIgnored {
                field: "theme".to_string(),
            },
        ];
        for warning in &warnings {
            let summary = warning.to_string();
            assert!(!summary.is_empty());
            assert!(!summary.contains('\n'), "one-line summary: {summary:?}");
        }
    }

    /// The DESIGN `keybindings.toml` contract ("`context` is optional,
    /// `"editor"` in v1"): the value `"editor"` (case-insensitive) is
    /// accepted silently; only an unsupported value degrades to a
    /// `FieldIgnored` warning, and the entry still loads (ADR-02).
    #[test]
    fn loader_accepts_optional_editor_context_field() {
        let dir = std::env::temp_dir().join(format!("slate-md-kb-context-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        write_file(
            &dir,
            "preset = \"default\"\n\n[[binding]]\nkeys = \"ctrl-k\"\naction = \"Copy\"\ncontext = \"Editor\"\n\n[[binding]]\nkeys = \"ctrl-j\"\naction = \"Paste\"\ncontext = \"sidebar\"\n",
        );
        let result = load(&dir);
        assert_eq!(result.preset, PresetId::Default);
        assert_eq!(
            result.user_bindings,
            vec![binding("ctrl-k", "Copy"), binding("ctrl-j", "Paste")]
        );
        assert_eq!(
            result.warnings,
            vec![Warning::FieldIgnored {
                field: "binding.context".to_string(),
            }]
        );
    }

    #[test]
    fn context_maps_to_the_gpui_input_context() {
        assert_eq!(Context::Editor.as_str(), "Input");
    }
}
