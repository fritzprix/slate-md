# Keybindings — MILESTONES

Companion to [SPEC.md](SPEC.md) and [DESIGN.md](DESIGN.md). Ordered; each milestone's exit criteria are
objective and verifiable. No fixed per-issue lists — a future planner/PM
loop scaffolds issues from the current milestone, these documents, and the
repo state.

## M1: Pure core — model, presets, portable file

**Goal**: the GPUI-free decision core lands and is fully unit-tested: the
binding model + action catalog (REQ-001), the portable `keybindings.toml`
schema/loader/saver (REQ-002), the three built-in preset tables (REQ-003),
and the warning/degradation classes (REQ-007 pure logic). Nothing changes
for users yet — the module is wired in M2.
**Scope**: REQ-001, REQ-002, REQ-003, REQ-007 (pure logic).
**Depends on**: —.
**Exit criteria**:
- `cargo check && cargo test` green, including: resolver precedence tests
  (user > preset > built-in) and first-wins duplicate warnings; schema
  round-trip (save → load → equal); malformed-TOML / unknown-field /
  unknown-action / unparseable-keys / unknown-preset each yield defaults +
  the expected `Warning` class; representative-key assertions per preset
  (emacs `ctrl-k` → `DeleteToEndOfLine`, eclipse `ctrl-right` →
  `MoveToNextWord`, Default = empty override); the F7 reachability
  spot-check over every preset table.
- The module follows the pure-logic convention (no GPUI import, colocated
  `#[cfg(test)]` tests) like `workspace.rs`/`view_mode.rs`.
**Deferred decisions / risks**: none new — OQ-01…OQ-06 stay deferred with
their recorded reasons. Risk: the action catalog must be checked against
the pinned gpui-base 1.0.0 `actions!(input, [...])` set during
implementation (the catalog is a `const`, so a rename breaks compilation —
intended).

## M2: Runtime integration + settings section (emacs/eclipse ship)

**Goal**: the resolved bindings take effect live: the keymap layer applies
preset + user overrides after the app bindings with the #99 tie-break
verified (REQ-004), and the settings panel exposes preset selection, the
file path/open/reload actions, and the warning list (REQ-005, REQ-007
runtime surfacing). **emacs and eclipse are user-shippable at this
milestone**; the vim preset row is added in M3 alongside its modal
implementation so M2 ships no inert UI row.
**Scope**: REQ-004, REQ-005, REQ-007 (runtime), REQ-003 headless probes.
**Depends on**: M1.
**Exit criteria**:
- Headless `simulate_keystrokes` tests green: emacs `ctrl-k` deletes to end
  of line in the document editor; eclipse `ctrl-right` moves a word; a user
  override in an overridden config dir beats the active preset; app-level
  `ctrl-o` still works outside editor focus; the collision probe proves the
  editor-context binding wins on a focused editor; two consecutive preset
  switches converge with no stale bindings; a corrupt `keybindings.toml`
  boots with Default active and the warning listed (REQ-007).
- Settings-panel headless tests green: the Keybindings section renders the
  three M2 preset rows (Default/eclipse/emacs); selecting a preset applies
  it live and patches only the file's `preset` field via `toml_edit`
  (preserving comments); "Open file" creates the template if missing;
  "Reload" re-applies a hand-edited file live; the warnings row lists
  injected warnings; the path row shows `<config_dir>/keybindings.toml`.
- First-run regression: with no `keybindings.toml`, every existing test and
  behavior is byte-identical to M1's head of main (Default preset, F6).
- Manual smoke checklist executed and recorded (per platform): switch to
  emacs → `ctrl-k` kills a line → `ctrl-/` undoes; hand-edit the file →
  click Reload → override active; inject a syntax error → Reload → warning
  row, startup unaffected.
**Deferred decisions / risks**: Risk: gpui 0.3.0 keymap tie-break semantics
are version-pinned — the collision probe (not the comment) is the acceptance
authority; dynamic bindings must use `KeyBinding::load` (never
`KeyBinding::new`).

## M3: Small modal vim

**Goal**: the vim preset becomes a real editing mode: add the Vim preset
row in Settings, the intercept-hook state machine (REQ-006) with
normal/insert/visual + pending operators, the small-vim key table, and the
document-top-bar mode chip — scoped to the document-pane editor (D10) and
guarded against open overlays.
**Scope**: REQ-006 (C3 + the C2 arming/disarming hook + Settings Vim row).
**Depends on**: M2.
**Exit criteria**:
- Headless tests green: mode transitions (`i` → Insert, `Esc` → Normal,
  `v` → Visual, `Esc` from Visual → Normal); motion probes (`w`, `e`, `0`,
  `G`); operator compositions (`dw`, `dd`, `y`+motion yanks to the
  clipboard, `p` pastes; `d`/`dd`/`x` do not clobber the clipboard); the
  mode chip text tracks the state in the document top bar; rename/search
  inputs type normally while vim is active (D10); `Esc` is consumed by vim
  when no overlay is open, and still dismisses an open menu/dialog when one
  is open; undo/redo and the dirty flag behave as with built-in keys.
- Preset switching arms/disarms the interceptor: switching away from vim
  mid-session leaves no intercepted keys behind.
- Manual smoke: open a document → NORMAL chip; `dw` removes a word; `i`
  types; `v j y` yanks a line; `p` pastes; switch to emacs → chip gone,
  typing normal everywhere.
**Deferred decisions / risks**: OQ-04 (text objects, macros, registers,
search, counts, `.` repeat, start-in-insert toggle) stays deferred; the
intercept hook is the extension point. Risk: the focus check for
"document-pane editor only" depends on existing focus wiring — if unreliable
in headless, the probe uses the real editor focus path and the smoke
checklist covers the rest.

## M4: Production

**Goal**: harden verification, index the documentation, and prove the
feature end-to-end across the CI matrix.
**Scope**: REQ-008 (plus a full regression pass over REQ-001…REQ-007).
**Depends on**: M3.
**Exit criteria**:
- SSOT cross-check recorded: every REQ maps to a DESIGN component and a
  milestone; every milestone's exit criteria verified against actual test
  names; SPEC Open Questions contains only explicitly deferred entries.
- Root `README.md` Feature Docs line links
  `docs/features/keybindings/{SPEC,DESIGN,MILESTONES}.md` and all relative
  links resolve; `agents.md` module index and
  `docs/guidelines/architecture-and-files.md` mention `src/keybindings.rs`
  (and `src/keymap_layer.rs` / `src/app/vim_mode.rs` if they land as
  separate modules) per the self-healing protocol.
- CI (`cargo check && cargo test`) green on ubuntu **and** windows for the
  feature branch; release flow (bump + tag) ships the feature with a
  RELEASE_NOTES entry describing the presets, the portable file, and the
  vim scope.
**Deferred decisions / risks**: none new — OQ-01…OQ-06 remain deferred with
their recorded reasons.
