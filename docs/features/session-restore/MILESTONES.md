# Session Restore — MILESTONES

Companion to [SPEC.md](SPEC.md) and [DESIGN.md](DESIGN.md). Ordered; each milestone's exit criteria are objective and verifiable. No fixed per-issue lists — a planner/PM loop scaffolds issues from the current milestone, these documents, and the repository state.

## M1: Pure session core + workspace/file restore & CLI precedence

**Goal**: Land the GPUI-free `src/session.rs` module and wire startup restoration and eager persistence for the core workspace (`workspace_root`) and active document (`open_file`), honoring CLI target precedence and silent degradation.
**Scope**: REQ-001, REQ-002, REQ-003, REQ-004 (workspace/file open, close, switch, quit flush), REQ-006 (test isolation & atomic write).
**Depends on**: —.
**Exit criteria**:
- `bash scripts/verify.sh` passes with zero warnings.
- `src/session.rs` has no GPUI imports and unit tests cover: TOML round-trip, missing/corrupt/unknown-field handling, directory creation, atomic temp→rename save, and workspace/file path validation.
- Headless tests verify:
  - no-arg boot restores existing `workspace_root` and `open_file`;
  - missing `open_file` silently restores `workspace_root` with an empty document pane (no toast);
  - missing `workspace_root` or corrupt `session.toml` silently boots into the empty state (no toast);
  - `CliTarget` overrides `session.toml` and persists the CLI workspace/file as the new session;
  - `CloseFile` clears `open_file` in `session.toml` while preserving `workspace_root`.
- All existing headless boot tests remain green without modifying their empty-state expectations.
- No modified or added source file reaches 1000 LOC.

**Deferred decisions / risks**:
- Risk: `src/app/explorer.rs` is currently ~975 LOC (close to the 1000 LOC gatekeeper limit); wiring `save_session()` there must stay minimal or extract a small helper submodule if needed.
- Note: if `open-text-files` lands before or alongside M1, `validate_open_file` should delegate to the shared open gate rather than hardcoding `.md`/`.markdown` only.

## M2: Production — UI layout state restore, full verification & docs

**Goal**: Complete session restoration for explorer `expanded` directories, `ViewMode`, and `explorer_collapsed`, add eager persistence on those UI toggles, and finish end-to-end headless verification and documentation.
**Scope**: REQ-004 (expanded/mode/sidebar mutations), REQ-005, REQ-006 (multi-instance atomic write verification).
**Depends on**: M1.
**Exit criteria**:
- `bash scripts/verify.sh` passes with zero warnings.
- Unit tests verify `filter_expanded` retains only existing directories under `workspace_root` and drops stale, non-directory, or out-of-tree paths.
- Headless tests verify:
  - `mode` (`SplitEdit` / `RawMarkdown` / `FullRendered`), `explorer_collapsed`, and valid `expanded` directories persist eagerly on toggle and restore on no-arg boot;
  - stale or out-of-tree `expanded` entries in `session.toml` are silently dropped on boot;
  - CLI boot into a different workspace does not apply stale `expanded` entries from the prior workspace.
- `ui-state.toml` and `theme-state.toml` tests confirm zero regression to existing config files.
- Manual smoke check recorded: open folder → expand subdir → open file → switch to Full Rendered & collapse sidebar → relaunch without args → exact state restored; close file → relaunch → folder restored with empty document pane; launch with `slate-md <other-dir>` → CLI dir opens and persists.
- No modified or added source file reaches 1000 LOC.

**Deferred decisions / risks**:
- Risk: Windows atomic `fs::rename` fails if the destination file already exists on older APIs unless handled carefully; verify cross-platform replace behavior in CI (ubuntu + windows).
