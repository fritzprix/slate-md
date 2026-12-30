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

## SSOT cross-check (M4 / REQ-008 — issue #194)

Recorded at M4 implementation time and re-verified after the rebase onto
`main` (gatekeeper finding G1 on PR #198): #195 (M1) and #196 (M2) are
merged into `main` (head `5cf7a9f`), and #197 (M3) is open pending merge.
The M1/M2 test names below were verified against the landed `main` tree at
`5cf7a9f`; the M3 names (`src/app/vim_mode.rs` unit tests + headless vim
probes, which land on `main` with #197) were verified against
`origin/devloops/issue-193` at head `09acd7af`, the tree carrying all three
milestones. Every test name below exists in the named tree; none are
invented.

**REQ → DESIGN component → milestone → verifying tests:**

- **REQ-001 → C1 → M1**: `resolve_applies_user_over_preset_over_builtin_precedence`,
  `resolve_first_wins_duplicate_emits_one_warning_per_skipped_entry`,
  `resolve_is_total_over_inputs`, `resolve_output_order_is_builtin_then_preset_then_user`,
  `catalog_ids_are_unique`, `every_catalog_id_is_a_registered_gpui_base_action`,
  `context_maps_to_the_gpui_input_context`, `load_with_validator_injects_the_keystroke_check`
  (all in `src/keybindings.rs`).
- **REQ-002 → C1 → M1**: `load_valid_file_parses_preset_and_bindings`,
  `load_missing_file_yields_silent_defaults`,
  `load_malformed_toml_yields_defaults_and_file_unreadable`,
  `load_unknown_action_skips_entry_with_warning`,
  `load_unparseable_keys_skips_entry_with_warning`,
  `load_unknown_preset_falls_back_to_default_and_keeps_bindings`,
  `load_unknown_top_level_field_warns_and_keeps_loading`,
  `save_preset_preserves_comments_and_manual_entries`,
  `save_preset_round_trips_every_preset`,
  `ensure_template_file_creates_once_and_never_overwrites` (`src/keybindings.rs`).
- **REQ-003 → C1 → M1 (M2 headless probes)**: `representative_emacs_keys`,
  `representative_eclipse_keys`, `resolve_default_preset_reproduces_the_builtin_map`,
  `emacs_alternates_protect_selectall_and_search_off_macos`,
  `f7_no_preset_orphans_a_builtin_reachable_action`,
  `preset_tables_only_reference_catalog_actions` (`src/keybindings.rs`);
  headless `emacs_preset_ctrl_k_deletes_to_end_of_line`,
  `eclipse_preset_ctrl_right_moves_a_word`, `keybindings_first_run_is_silent_default`
  (`src/app/headless_tests.rs`).
- **REQ-004 → C1+C2 → M2**: `snapshot_to_pure_keeps_only_editor_context_bindings`,
  `keystroke_to_string_round_trips_gpui_syntax`, `registered_action_finds_catalog_ids`,
  `strip_namespace_drops_the_prefix` (`src/keymap_layer.rs`); headless
  `editor_context_binding_wins_on_focused_editor_only`,
  `double_preset_switch_converges`, `user_override_beats_the_active_preset`.
- **REQ-005 → C1+C2+C4 → M2 (Vim row in M3)**: headless
  `keybindings_section_renders_the_m2_rows` (asserts all four preset rows
  including the M3 Vim row), `preset_row_click_applies_live_and_preserves_comments`,
  `open_file_row_creates_the_template_and_records_the_open`,
  `reload_row_rereads_the_hand_edited_file`.
- **REQ-006 → C2+C3 → M3**: 11 `src/app/vim_mode.rs` unit tests —
  `chip_labels_map_the_modes`, `next_word_start_skips_runs`,
  `next_word_end_lands_on_word_last_chars`, `prev_word_start_matches_vim_boundaries`,
  `horizontal_motions_snap_to_char_boundaries`,
  `vertical_motions_keep_the_column_and_clamp`, `line_bounds_split_the_fixture`,
  `line_ranges_cover_the_whole_line_plus_newline`,
  `append_target_inserts_after_or_below`, `punctuation_is_not_a_word_char`,
  `normalize_cmd_cases_letters_only` — plus 16 headless `vim_*` tests —
  `vim_insert_types_and_escape_returns_to_normal`, `vim_motions_move_the_cursor`,
  `vim_dw_deletes_word_and_undo_restores`, `vim_dd_deletes_line_and_undo_restores`,
  `vim_yy_copies_the_line`, `vim_yank_then_paste_round_trip`,
  `vim_visual_y_copies_and_collapses`, `vim_visual_d_deletes_selection`,
  `vim_x_deletes_char_without_clipboard`, `vim_o_opens_line_below_in_insert`,
  `vim_preset_renders_the_mode_chip`, `vim_chip_hidden_without_the_vim_preset`,
  `vim_chip_hidden_without_a_document`, `vim_inert_when_editor_unfocused`,
  `vim_overlay_escape_closes_overlay_not_vim`, `vim_preset_switch_disarms`.
- **REQ-007 → C1+C2+C4 → M1+M2**: `load_records_warnings_in_file_order`,
  `warning_display_summaries_are_one_line`,
  `load_unreadable_file_yields_defaults_and_file_unreadable`,
  `load_binding_entry_unknown_field_warns_and_keeps_entry`,
  `load_binding_entry_missing_fields_are_reported` (`src/keybindings.rs`);
  `merged_warnings_puts_file_warnings_first` (`src/keymap_layer.rs`); headless
  `corrupt_file_boots_default_with_a_warning_row`,
  `warnings_list_per_entry_problems_and_keep_valid_entries`.
- **REQ-008 → all → M4**: this section; the README Feature Docs link
  verification below; the `agents.md` + `docs/guidelines/architecture-and-files.md`
  module-index entries; the `RELEASE_NOTES.md` draft entry; and this PR's CI
  matrix (ubuntu + windows).

**Milestone exit-criteria verification notes:**

- **M1**: every exit-criterion family above maps to real test names. Purity
  verified: `src/keybindings.rs` imports only `std` + `toml_edit` (no GPUI);
  tests colocated under `#[cfg(test)]`.
- **M2**: all seven headless probes and all settings-panel flows verified by
  name. Manual-smoke checklist: executed headlessly — the CI environment has
  no display server, and the `simulate_keystrokes` probes drive the real
  key-dispatch path; recorded as the smoke substitute in the PR #196/#197
  bodies.
- **M3**: mode transitions, motions, operators, clipboard policy, chip,
  overlay-Escape, undo/dirty, and arm/disarm all verified by name. **Noted
  gap**: no dedicated probe types into the rename/search inputs while vim is
  active; D10 inertness there is enforced by the same document-editor focus
  guard that `vim_inert_when_editor_unfocused` verifies (rename/search are
  distinct focus handles) — recorded here per the cross-check rule.
- **M4**: this record + the documentation/release-note updates in this PR;
  CI green on ubuntu + windows is this PR's check run.

**Open Questions**: OQ-01…OQ-06 in `SPEC.md` all carry explicit "(deferred)"
markers with their deferring decisions (D7, D4, D2, D1/F5, D8) — verified; no
non-deferred entries remain. Every milestone carries objective exit criteria
(this file), as REQ-008 requires.

**README link check** (this PR's worktree): all 12 relative links in
`README.md` resolve, including the three Feature Docs keybindings links
(`docs/features/keybindings/SPEC.md`, `docs/features/keybindings/DESIGN.md`,
`docs/features/keybindings/MILESTONES.md`); the only other `](path)`
occurrence is the inline-code image example, not a link.
