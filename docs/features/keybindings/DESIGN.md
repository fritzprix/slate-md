# Keybindings — DESIGN

Companion to [SPEC.md](SPEC.md) and [MILESTONES.md](MILESTONES.md).
Follows the repo layering rule: resolution/schema/preset logic lives in a
GPUI-free pure module with colocated tests; the GPUI shell only applies the
resolved result. No new dependencies (serde + toml are already in the tree
via `ui_state.rs`); no network; the gpui 0.3.0 ↔ gpui-component 1.0.0 pin
(issue #1) is untouched.

## Architecture & Components

### C1 — `src/keybindings.rs` (new pure module) → REQ-001, REQ-002, REQ-003, REQ-007

The single authority on "which keys mean which editing commands":

```rust
/// A catalog action ID — gpui-base `input` action names verbatim (F1).
pub type ActionId = &'static str;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub keys: String,        // gpui keystroke syntax: "ctrl-k", "cmd-left"
    pub action: ActionId,
    pub context: Context,    // v1: Context::Editor only ("Input")
}

pub enum PresetId { Default, Eclipse, Emacs, Vim }

#[derive(Debug, Default)]
pub struct LoadResult {
    pub preset: PresetId,
    pub user_bindings: Vec<Binding>,
    pub warnings: Vec<Warning>,   // REQ-007 classes, in file order
}

pub enum Warning {
    UnknownAction { keys: String, action: String },
    UnparseableKeys { keys: String },
    DuplicateBinding { keys: String, kept: Binding, skipped: Binding },
    UnknownPreset { value: String },
    FileUnreadable,
    FieldIgnored { field: String },
}
```

Responsibilities:
- **Action catalog**: a `const` list of the v1 bindable editor action IDs
  from `gpui_base::input` (`actions!(input, [...])` minus non-keystroke
  items like `ShowCharacterPalette`) plus `gpui_base::actions`
  (`SelectLeft`, `SelectRight`, `SelectUp`, `SelectDown`). Unknown IDs in
  user files are warnings, not errors (REQ-002).
- **Keystroke validator injection**: `load_with_validator(dir, is_valid_keystroke)`
  takes an injectable `Fn(&str) -> bool` so C1 stays GPUI-free (unit tests
  use a lightweight syntax stub) while C2 injects `gpui::Keystroke::parse`
  to guarantee exact parity with gpui 0.3.0.
- **Preset tables**: `Default` is the *empty* override (the built-in map
  stands alone — zero regression, F6); `Eclipse` and `Emacs` are
  platform-neutral `Vec<Binding>` tables in the `"Input"` context (`Emacs`
  includes alternate bindings for `SelectAll`/`Search` on Linux/Windows so
  `ctrl-a`/`ctrl-f` do not orphan them under F7); `Vim` contributes the
  modal layer (C3). Tables keep every catalog action reachable per platform
  (F7 guideline, spot-checked by tests).
- **Resolver**: `resolve(preset, user_bindings) -> Vec<Binding>` applying
  precedence user > preset > built-in (D6) with first-wins duplicate
  detection; total over inputs, no panics.
- **Loader/saver**: `load_with_validator(dir, ...)` (missing file →
  defaults; serde `deny_unknown_fields` **off** at the top level so unknown
  fields warn instead of voiding the file — see ADR-02);
  `save_preset(dir, preset)` uses `toml_edit` (already in `Cargo.toml`) to
  patch only the `preset = "..."` key so user comments, formatting, and
  manual entries are preserved; `ensure_template_file(dir)` writes a
  commented starter `keybindings.toml` when missing (used by Settings'
  "Open file"). Best-effort saves (a failed write never blocks a preset
  switch).

### C2 — Keymap application layer → REQ-004 (`src/app.rs` + new `src/keymap_layer.rs`)

GPUI-side wiring, kept thin:
- **Dynamic binding construction**: dynamic `String` keys from
  `keybindings.toml` are constructed via `KeyBinding::load` (never
  `KeyBinding::new`, which requires `&'static str` and panics on parse
  error in gpui 0.3.0).
- **Startup**: after `gpui_component::init` and the existing `main.rs`
  `cx.bind_keys` sweep, snapshot the built-in keymap
  (`App::key_bindings()`), then register the resolved editor-context
  bindings (preset + user) **last** so the documented tie-break
  (issue #99 note, gpui 0.3.0 `keymap.rs` "last binding … highest
  precedence") puts them on top for a focused editor.
- **Live switching / manual reload**: `clear_key_bindings()` + deterministic
  re-registration in the order *snapshot built-ins → app bindings →
  preset → user overrides* (F2 — gpui has no per-binding removal). Triggered
  on preset switch and on Settings' "Reload" action. The snapshot is taken
  once at startup and reused; switching twice in one session must converge
  to the same state (no stale bindings — tested).
- **Collision behavior**: when a user/preset key equals an app-level
  shortcut (context `None`, e.g. `ctrl-o`, `ctrl-w`, `ctrl-n`, `ctrl-b`),
  the editor-context binding wins while the editor is focused; app bindings
  still win outside editor focus. Verified by a headless probe, not assumed
  (the #99 lesson).
- **Vim hook**: when `PresetId::Vim` is active, C3's interceptor is armed;
  preset switches arm/disarm it. No keymap entries are involved for vim's
  modal keys.

### C3 — Vim modal state machine → REQ-006 (`src/app/vim_mode.rs`)

- **Mechanism & guards**: `App::intercept_keystrokes` (fires *before* all
  action resolution; `cx.stop_propagation()` prevents dispatch — gpui 0.3.0
  `app.rs`). The interceptor is inert unless **all three** hold:
  (a) `PresetId::Vim` is active, (b) a document is open and the
  **document-pane editor** is focused (D10 — rename/search/block-edit keep
  plain typing), and (c) **no modal overlay/menu/dialog is open**
  (`file_menu_open`, `theme_menu_open`, `pdf_menu_open`, `settings_open`,
  `zoom_viewer.is_some()`, `pending_close.is_some()`,
  `context_menu.is_some()`) so `Escape` always dismisses open overlays via
  `CancelMenu`.
- **State**: `VimState { mode: VimMode, pending_op: Option<VimOperator>, pending_g: bool }`
  with `enum VimMode { Normal, Insert, Visual }` and
  `enum VimOperator { Delete, Change, Yank }`, one instance per window
  session. Entering a document opens in **Normal** (ADR-05); `pending_op`
  and `pending_g` reset on `Esc`, mode transition, focus blur, or document
  swap. The mode chip (D9) renders in the document top bar next to the
  filename/dirty dot from `mode`.
- **Key handling** (small-vim table, D2): normal — motions `h j k l w b e
  0 $ gg G` (dispatch matching `Move*`/`MoveTo*` input actions; `e` uses
  `EditorState` word-end movement because `gpui-base` provides
  `MoveToNextWord` but no `MoveToWordEnd`), operators `d c y` setting
  `pending_op` and composing with the next motion (plus `dd` line delete),
  `x` delete char, `i a o A I` → Insert, `v` → Visual, `Esc` → Normal;
  visual — motions extend the selection (`gpui_base::actions::Select*` and
  `gpui_base::input::SelectTo*`), `y`/`d` operate on the selection, `Esc` →
  Normal. Clipboard policy: `y` dispatches `Copy` (collapsing selection
  afterward for `y`+motion) and `p` dispatches `Paste`; `d`/`dd`/`x` delete
  without clobbering the system clipboard.
- **Interaction guards**: the dirty flag and undo stack are untouched —
  vim composes the same input actions, so `Undo`/`Redo`, the dirty dot, and
  the close-flow all keep working. When no overlay is open, `Escape` is
  consumed by vim rather than `CancelMenu` (probe-tested).

### C4 — Settings panel section → REQ-005 (`src/app/settings_panel.rs`)

A "Keybindings" `settings_section` following the existing row idioms:
- preset rows (Default/eclipse/emacs in M2; vim added in M3) — click
  selects, applies live through C2, patches `preset` via C1's `toml_edit`
  saver, and re-renders the active mark;
- a path row showing `<config_dir>/keybindings.toml`;
- an "Open file" action row (calls `ensure_template_file` if missing, then
  opens with the OS default handler);
- a "Reload" action row (re-runs C1 loader + C2 rebuild live and refreshes
  the warnings row);
- a warnings row listing C1's `Warning`s (empty → the row hides or shows
  "no issues", matching the settings panel's existing quiet-state style).

### C5 — Documentation & verification → REQ-008

Cross-check, README Feature Docs link, `agents.md` module-index and
`docs/guidelines/architecture-and-files.md` updates for the new pure
module, CI matrix.

### REQ → component map

| REQ | Components |
|---|---|
| REQ-001 | C1 |
| REQ-002 | C1 |
| REQ-003 | C1 |
| REQ-004 | C1, C2 |
| REQ-005 | C1, C2, C4 |
| REQ-006 | C2, C3 |
| REQ-007 | C1, C2, C4 |
| REQ-008 | all (verification & docs) |

## Data/Interface Contracts

- **`keybindings.toml` schema** (the portable format, D5):

  ```toml
  # Active preset: "default" | "eclipse" | "emacs" | "vim"
  preset = "emacs"

  # User overrides (precedence: file > preset > built-in; first wins on
  # duplicate keys+context). context is optional, "editor" in v1.
  [[binding]]
  keys = "ctrl-k"
  action = "DeleteToEndOfLine"

  [[binding]]
  keys = "ctrl-w"
  action = "DeleteToPreviousWordStart"
  ```

  Forward compatibility: unknown top-level fields → `FieldIgnored` warning,
  file still loads (deliberate inversion of `ui-state.toml`'s
  `deny_unknown_fields`, ADR-02); `[[binding]]` entries with unknown
  fields follow the same rule. `keys` must parse as a gpui keystroke;
  `action` must exist in C1's catalog — both otherwise warnings that skip
  the entry (D6), never file-level rejection.
- **Resolver output**: an ordered `Vec<Binding>` (built-in snapshot first,
  then preset, then user) — the exact order C2 registers, because
  registration order *is* the precedence semantics in gpui 0.3.0.
- **Warning surface**: `Warning` is `Clone + PartialEq` for tests; the
  settings panel renders `Display`-style one-line summaries; the toast shows
  the count + first warning (existing toast copy style).
- **Vim mode state**: not persisted — mode resets to the entry mode on
  every document open (OQ-04 territory); only the *preset selection*
  persists (in `keybindings.toml`).

## Key Trade-offs

- **ADR-01 — Rebuild-and-reregister on top of gpui's keymap, over forking
  gpui-component or an intercept-only design**. gpui 0.3.0 offers
  `bind_keys` (append, last-wins), `clear_key_bindings`, and
  `intercept_keystrokes` — enough to layer presets/user overrides without
  touching the pinned component (issue #1 pin stays). Rejected: forking/
  patching gpui-component's `input::init` (pin fragility); intercepting
  *everything* (reimplements text-input handling gpui-base already does
  well — intercept is reserved for vim's modal state, which a keymap
  cannot express).
- **ADR-02 — One portable file with lenient loading, over splitting
  selection into `ui-state.toml` (D5)**. Copying one file migrates the
  whole setup; lenient unknown-field handling (warn, keep loading) suits a
  hand-edited user file better than `ui-state.toml`'s strict
  `deny_unknown_fields` (which exists to protect a *machine-written*
  schema). Rejected split: two files, two portability stories.
- **ADR-03 — File-first customization over in-app capture UI (D4)**. The
  portable format is the requirement; a capture dialog is polish that can
  land later without schema change (OQ-03).
- **ADR-04 — Small modal vim over full emulation (D2)**. Normal/insert/
  visual + core motions/operators covers daily Markdown authoring;
  text objects/macros/search/counts/`.`-repeat are a separate project
  (OQ-04) on the same intercept hook.
- **ADR-05 — Vim enters Normal on document open, chip in the top bar
  (D2/D9)**. Markdown authoring is insert-heavy, but vim convention and
  the chip make the state honest; a "start in insert" toggle is OQ-04
  scope, not v1. Rejected: silent mode (users cannot tell why `j` does not
  type `j`).
- **ADR-06 — Overrides only; no unbind/chords in v1 (D7)**. Every preset
  is expressible with single-keystroke overrides; `action = "none"` and
  chord sequences are additive schema extensions later (OQ-01/02).
- **ADR-07 — Platform-neutral user file; platform nuance inside presets
  only (D8)**. Portability is the headline property; per-OS sections would
  fracture it. The `Default` preset deliberately keeps gpui-base's
  platform-conditional built-ins untouched (F6).

## Production Readiness

- **Security**: local trust model unchanged; the file is config-dir scoped
  (no workspace confinement question); parsing is best-effort over
  user-writable input — every failure path degrades to defaults (F4).
- **Recovery**: corrupt/missing file → defaults + warning; failed save →
  the switch still applies in-session (best-effort, `ui_state` precedent);
  a wedged vim interceptor cannot block input — it either consumes the key
  (dispatches an action) or propagates it.
- **Observability**: none beyond toasts + the settings warnings list
  (offline-first, no telemetry, no log files in v1).
- **Compatibility/migration**: none — new file, new section; first-run
  behavior byte-identical to today (Default preset, F6); existing app
  bindings untouched; `ui-state.toml`/`theme-state.toml` formats unchanged.
- **Deployment**: ordinary release flow (bump + tag → GitHub Actions). No
  feature flag: the feature is additive and off by default (Default
  preset).

## Verification & Test Strategy

- **C1 (unit)**: resolver precedence (user > preset > built-in) over
  constructed inputs; first-wins duplicate detection emitting the right
  `Warning`; catalog validation (every ID in every preset table resolves);
  schema round-trip (save → load → equal); malformed-TOML / unknown-field /
  unknown-action / unparseable-keys / unknown-preset each yield defaults +
  exactly the expected warning class; F7 spot-check (each preset table
  leaves every catalog action reachable per platform).
- **C2 (headless)**: `simulate_keystrokes` probes — emacs `ctrl-k` deletes
  to end of line in the document editor; eclipse `ctrl-right` moves a word;
  a user override in an overridden config dir beats the preset; app-level
  `ctrl-o` still opens the folder prompt outside editor focus; the #99-style
  collision probe (editor-context binding wins on a focused editor);
  double preset switch converges (no stale bindings); corrupt file boots
  with Default + warning listed.
- **C3 (headless)**: mode transitions (`i`/`Esc`/`v`); motion probes (`w`,
  `0`, `G`); operator compositions (`dw`, `dd`, `y`+motion → clipboard,
  `p` paste); chip text tracks mode; rename/search inputs unaffected while
  vim is active; Esc consumed by vim, not CancelMenu.
- **C4 (headless)**: section renders; preset click applies live + persists
  (file's `preset` field rewritten); warnings row lists injected warnings;
  path row shows the config path.
- **CI**: `cargo check && cargo test` on ubuntu + windows (unchanged gate).
- **Manual smoke (M2/M3 exit)**: per platform — switch to emacs, kill a
  line with `ctrl-k`, undo with `ctrl-/`; switch to vim, `dw` a word, `i`
  back to typing, chip updates; edit `keybindings.toml` by hand, reopen,
  confirm the override and that a deliberate syntax error shows the warning
  row without blocking startup.
