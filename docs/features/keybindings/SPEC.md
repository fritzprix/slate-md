# Keybindings — SPEC

Feature slug: `keybindings` · Status: specified, not implemented · Interview date: 2026-12-30

## Problem & Goal

slate-md's keys are fixed in two places: app-level shortcuts hard-coded in
`src/main.rs` (`cx.bind_keys`, context `None`) and the editor's built-in
keymap registered by gpui-base's `input::init` into the `"Input"` context
(~40 editing actions, platform-conditional). Users cannot adapt the editor
to their habits: an emacs user cannot get `ctrl-k`/`ctrl-w`/`ctrl-a`
everywhere, a vim user has no modal editing, and there is no way to remap a
single key without a code change.

**Goal**: an extensible keybinding interface — three built-in presets
(**Default** = today's behavior, **eclipse**, **emacs**) plus a **small
modal vim**, user customization through one portable TOML file, and a
settings-panel section to switch presets and inspect validation warnings.
Rendering-independent: this feature only rewires keys, never rendering.

## Requirements

### REQ-001 — Binding model & action catalog (pure module)
A GPUI-free pure module defines the binding model: `Binding { keys, action,
context }` over a catalog of the editor commands exposed by gpui-base's
`input` actions (`MoveLeft`, `MoveToNextWord`, `DeleteToEndOfLine`,
`SelectToStartOfLine`, `Copy`, `Undo`, …) plus `gpui_base::actions`
(`SelectLeft`, `SelectRight`, `SelectUp`, `SelectDown`) — action IDs are the
action names verbatim; the gpui ↔ gpui-component pin keeps them stable.
Keystroke syntax validation is injected via a predicate (`Fn(&str) -> bool`)
so the core stays GPUI-free while the runtime layer injects GPUI's own
keystroke parser. The module resolves the effective binding set with the
precedence **user file > active preset > built-in defaults**, and detects
duplicates (same keys + context) with **first-occurrence-wins**, collecting
a warning per skipped duplicate.
*Acceptance criteria*: unit tests assert precedence order, first-wins
duplicate handling, and that every catalog action ID resolves to a known
gpui-base action; the resolver is total over its inputs (no panics).

### REQ-002 — Portable TOML schema & loader
One file, `keybindings.toml`, in the platform config directory
(`recent::config_dir()` precedent), holds **both** the active preset
selection and the user's override bindings, so copying the single file
migrates the whole setup across machines and OSes (no absolute paths, no
per-OS variants in the user file — D8). Schema: `preset = "<default|eclipse|
emacs|vim>"` plus `[[binding]]` entries with `keys` (gpui keystroke syntax,
e.g. `"ctrl-k"`, `"cmd-left"`) and `action` (catalog ID). Loading is
best-effort like `theme-state.toml`/`ui-state.toml`: missing file → defaults;
unreadable/invalid/unknown-field → defaults + recorded warnings, never fatal,
never blocks startup.
*Acceptance criteria*: unit tests cover valid file, missing file, malformed
TOML, unknown action ID, unparseable keystroke, unknown preset ID, and
unknown top-level field (warning, rest still loads).

### REQ-003 — Built-in presets
Three built-in presets as platform-neutral binding tables in the `"Input"`
context: **Default** reproduces today's effective behavior exactly (the
gpui-base built-in map, including its platform-conditional entries — zero
regression, D3/F6); **eclipse** is the standardized IDE scheme (arrows,
shift+arrows selection, ctrl+arrows word motion, home/end, ctrl-c/x/v/z …);
**emacs** is the readline-style scheme on single ctrl keys (`ctrl-b/f/p/n`
move, `ctrl-a/e` line home/end, `ctrl-d` delete char, `ctrl-k` delete to end
of line, `ctrl-w` delete word back, `ctrl-/` undo, shift+arrows
selection stays built-in, plus alternate bindings for `SelectAll` and
`Search` on Linux/Windows where `ctrl-a`/`ctrl-f` are shadowed). Preset
tables are authored so every catalog action keeps at least one binding per
platform (F7 guideline — overrides must not orphan an action; spot-checked
by tests). Note: on Linux/Windows, emacs `ctrl-b`/`ctrl-n`/`ctrl-w`
intentionally shadow app-level `ToggleExplorer`/`NewFile`/`CloseFile` while
the editor is focused (menus, toolbar, and unfocused shortcuts remain
available).
*Acceptance criteria*: unit tests assert representative keys per preset
(emacs `ctrl-k` → `DeleteToEndOfLine`, eclipse `ctrl-right` →
`MoveToNextWord`, …); a headless probe asserts the Default preset yields the
same resolved bindings as the untouched built-in map.

### REQ-004 — Runtime keymap layer
The shell applies the resolved binding set to GPUI: editor-context bindings
(preset + user overrides) are registered **after** the app-level bindings so
the documented last-registration tie-break (issue #99 note in `src/main.rs`,
gpui 0.3.0 `keymap.rs`) puts them on top; live preset switching rebuilds
deterministically via `clear_key_bindings` + re-registration in the order
*kept built-ins → app bindings → preset → user overrides*. When a user key
collides with an app-level (context `None`) shortcut, the editor-context
binding wins while the editor is focused. The vim preset's modal state
machine hooks `App::intercept_keystrokes` (fires before dispatch;
`stop_propagation` blocks it) instead of pure keymap entries.
*Acceptance criteria*: headless `simulate_keystrokes` tests — each preset's
representative keys fire the correct editor action; a user override beats
the active preset; app-level shortcuts (⌘/Ctrl+S etc.) keep working; a
collision probe asserts the editor-context binding wins on a focused editor;
switching presets twice in one session leaves no stale bindings.

### REQ-005 — Settings panel "Keybindings" section
A new section in `src/app/settings_panel.rs` (existing
`settings_section`/`settings_row`/`settings_action_row` idioms) offering:
preset selection (Default/eclipse/emacs in M2; vim added in M3) applying
**live** and persisting the `preset` field into `keybindings.toml` via
`toml_edit` (preserving user comments and formatting); the file's path
displayed; an "Open file" action row (creating a commented template file
first if missing); a "Reload" action row to re-read manual edits live
without restarting; and the validation warning list (REQ-007). No in-app
key-capture UI in v1 (D4, OQ-03).
*Acceptance criteria*: headless tests — the section renders with the active
preset rows; selecting a preset updates the running keymap and patches only
the file's `preset` field (preserving comments); clicking "Open file"
creates the template if absent; clicking "Reload" applies a hand-edited
file live; the warnings row lists injected warnings; the path row shows
`config_dir()/keybindings.toml`.

### REQ-006 — Small modal vim
With the **vim** preset active, the document-pane editor becomes modal
(D10: other text inputs keep plain typing): **normal / insert / visual**
modes plus pending-operator state (`d`/`c`/`y`, `gg` prefix — cleared on
`Esc`, blur, or document swap); motions `h j k l w b e 0 $ gg G`; operators
`d c y` composed with motions (plus `dd`); entry `i a o A I`; `x` delete
char; `Esc` → normal (only when no menu/dialog/popover/settings/zoom
overlay is open, so `Esc` still dismisses overlays); `y` yanks to the
system clipboard (`Copy`) and `p` pastes (`Paste`), while `d`/`dd`/`x`
delete without clobbering the system clipboard. A mode chip
(NORMAL/INSERT/VISUAL) renders in the document top bar (D9). Excluded
(deferred, OQ-04): text objects, macros, registers beyond unnamed, `/`
search, counts, `.` repeat.
*Acceptance criteria*: headless tests — mode transitions (insert→normal via
Esc, normal→insert via `i`, normal→visual via `v`); representative motions
(`w`, `e`, `0`, `G`) and operator compositions (`dw`, `y` + motion, `dd`)
move/edit correctly; `Esc` still dismisses an open menu/dialog while vim is
active; the mode chip text tracks the state; a non-document input
(rename/search) is unaffected while vim is active.

### REQ-007 — Validation & degradation
Every failure mode degrades to defaults and reports through the existing
toast + settings-panel warning list: duplicate bindings (first wins),
unknown action ID, unparseable keystroke, unknown preset ID (falls back to
Default), unreadable/corrupt file, ignored unknown fields. A corrupt file
must never block startup or the editor.
*Acceptance criteria*: unit tests enumerate each warning class; a headless
test boots the app with a corrupt `keybindings.toml` in an overridden config
dir and asserts the Default preset is active and the warning is listed.

### REQ-008 — Documentation & verification hardening
SSOT cross-check (every REQ → DESIGN component → milestone; every milestone
has objective exit criteria; README links resolve); root `README.md`
Feature Docs line links this feature; the repo guides (`agents.md` module
index, `docs/guidelines/architecture-and-files.md`) mention the new pure
module; CI (`cargo check && cargo test`) green on ubuntu + windows.
*Acceptance criteria*: cross-check recorded with the interview artifacts;
README relative links resolve; CI passes.

## Non-goals

- **No chords** (`ctrl-x ctrl-s` sequences) and **no unbinding**
  (`action = "none"`) in v1 (D7, OQ-01/OQ-02).
- **No in-app key-capture UI** (D4, OQ-03).
- **No per-file / per-workspace binding overrides**; one global setup
  (D5's file is config-dir scoped, not workspace scoped).
- **No plugin-provided presets** and **no app-command rebinding** in v1 —
  the registry/catalog is designed so both can be added later (D1, F5,
  OQ-05).
- **No full vim emulation** (text objects, macros, search, counts, `.`
  repeat — OQ-04).
- **No per-platform sections in the user file** (D8, OQ-06); platform
  nuance lives inside the built-in presets only.
- **No telemetry, no network, no new rendering**; keys only.

## Constraints & Edge Cases

- **Compatibility**: the gpui 0.3.0 ↔ gpui-component 1.0.0 pin (issue #1)
  fixes the action catalog and the keymap API (`bind_keys`,
  `clear_key_bindings`, `intercept_keystrokes`, last-registration
  tie-break). Existing `main.rs` app bindings are **not** migrated in v1 —
  they stay hard-coded; the layer registers after them.
- **Keymap resolution risk**: issue #99 documented app-level bindings
  stealing editor keys by registration order; every precedence claim in
  REQ-004/REQ-006 is verified by a headless probe, not assumed.
- **Shared `"Input"` context**: emacs/eclipse overrides apply to *every*
  text input (document editor, inline block editor, rename, search) —
  accepted as natural for the shared context (D10); vim is scoped to the
  document editor via the intercept hook's focus check.
- **Performance**: the resolved set is rebuilt only on preset change / file
  change / startup; registration is a one-shot `bind_keys` sweep.
- **Edge cases**: empty file → defaults; `preset` naming an unknown ID →
  Default + warning; a user binding that duplicates a preset key → user
  wins (precedence) and the preset entry is reported as overridden, not as
  an error; keystroke syntax errors point at the offending line; vim mode
  with no document open → inert (no chip, no interception).

## Decision Log

| # | Decision | Rationale | Date |
|---|---|---|---|
| D1 | Scope = editor editing keys only; app commands keep current bindings; registry designed extensible | emacs/vim/eclipse are editing schemes; smallest surface that delivers the brief | 2026-12-30 |
| D2 | vim = small modal vim (3 modes, core motions/operators, mode chip, clipboard register) | Real vim needs modes; full emulation is a project of its own | 2026-12-30 |
| D3 | Current built-in map stays the "Default" preset; settings-panel selection switches live | Zero regression for existing users | 2026-12-30 |
| D4 | File-first customization; settings panel shows selection/path/open/warnings only | Portable-format requirement; capture UI is later | 2026-12-30 |
| D5 | Single portable TOML `keybindings.toml` (config dir) holding preset + overrides | One file migrates the whole setup; theme/ui-state serde precedents | 2026-12-30 |
| D6 | Precedence user > preset > built-in; duplicates first-wins + warnings; editor context wins collisions | Predictable layering; the #99 tie-break is exploited, verified by probe | 2026-12-30 |
| D7 | v1 = single keystrokes + overrides only; chords/unbind deferred | All three presets expressible without them | 2026-12-30 |
| D8 | User file = one neutral table; platform nuance inside presets only | Portability first | 2026-12-30 |
| D9 | vim mode chip in the document top bar | Always visible without crowding the mode bar | 2026-12-30 |
| D10 | emacs/eclipse apply to all inputs; vim modal scoped to the document editor | Shared-context honesty; normal-mode in a search box would be odd | 2026-12-30 |
| D11 | Milestones M1 pure core → M2 runtime+settings → M3 vim → M4 production | emacs/eclipse ship before the riskiest piece (vim) | 2026-12-30 |
| D12 | DoD = unit + headless keystroke tests + CI (ubuntu+windows) + manual smoke | Repo convention | 2026-12-30 |
| F1 | Action IDs = gpui-base `input` action names verbatim; keystroke syntax = gpui binding strings | Stable under the pin; familiar to users | 2026-12-30 |
| F2 | Live switching = `clear_key_bindings` + deterministic re-registration (built-ins → app → preset → user) | gpui has no per-binding removal; snapshot-and-rebuild is the only clean path | 2026-12-30 |
| F3 | vim mechanics = `intercept_keystrokes` hook, active only for the focused document editor | Fires before dispatch; `stop_propagation` blocks it; keymap alone cannot express modes | 2026-12-30 |
| F4 | Warnings via toast + settings panel; corrupt file falls back to defaults, never fatal | theme-state/ui-state degradation precedent | 2026-12-30 |
| F5 | Action catalog and preset registry designed extensible for future plugin presets and app-command rebinding | Avoids schema/API rework when expanding beyond v1 editor scope | 2026-12-30 |
| F6 | No migration; first-run behavior unchanged | Default preset reproduces the built-in map | 2026-12-30 |
| F7 | Preset tables keep every catalog action reachable per platform (guideline, spot-checked) | Overrides must not orphan actions | 2026-12-30 |

## Open Questions

- **OQ-01 (deferred)** — Chord support (`ctrl-x ctrl-s`): deferred by D7;
  the binding model's `keys` field can grow into a sequence without a
  schema break.
- **OQ-02 (deferred)** — Unbinding built-ins (`action = "none"`): deferred
  by D7; needs a sentinel action or a removal API decision.
- **OQ-03 (deferred)** — In-app key-capture rebind UI: deferred by D4;
  file-first ships the portable format first, capture UX later.
- **OQ-04 (deferred)** — Full vim features (text objects, macros,
  registers, `/` search, counts, `.` repeat): deferred by D2; the intercept
  state machine is the extension point.
- **OQ-05 (deferred)** — Plugin-provided presets and app-command rebinding:
  deferred by D1/F5; the action catalog is the extension point.
- **OQ-06 (deferred)** — Per-platform sections in the user file: deferred
  by D8; portability outranks per-OS nuance in v1.
