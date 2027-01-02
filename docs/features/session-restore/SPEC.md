# Session Restore — SPEC

Feature slug: `session-restore` · Status: specified, not implemented · Interview date: 2027-01-02

## Problem & Goal

Every time `slate-md` launches without command-line arguments, it opens in the empty state with no workspace folder and no active document (`src/app/bootstrap.rs`). Users returning to an ongoing writing or documentation session must re-select their workspace folder, re-expand subdirectories in the explorer, re-open their file, and re-select their preferred view mode and sidebar state.

**Goal**: Automatically persist and restore the user's last active session — open workspace folder, open file, expanded explorer directories, document view mode, and explorer sidebar collapse state — across app relaunches, while keeping CLI launches authoritative and degrading silently when saved paths no longer exist.

## Requirements

### REQ-001 — Pure session state model and atomic `session.toml` persistence
A GPUI-free pure module (`src/session.rs`) models the persisted session (`SessionState`: `workspace_root`, `open_file`, `expanded`, `mode`, `explorer_collapsed`) and reads/writes `<config_dir>/session.toml` via `recent::config_dir()`. Writes are atomic (write to a sibling temporary file in the config directory, then rename over `session.toml`). Persistence is best-effort: missing, unreadable, or malformed files return `None` without panicking or blocking startup, and failed saves never block UI actions.

*Acceptance criteria*:
- Unit tests verify TOML save/load round-trips for full and partial `SessionState` values.
- Unit tests verify missing, invalid UTF-8, malformed TOML, and unknown-field inputs return `None`.
- Unit tests verify `save` creates missing parent directories and writes atomically without leaving stale temp files on success.
- `ui-state.toml` and `theme-state.toml` wire formats remain untouched.

### REQ-002 — Startup workspace and file restoration with silent degradation
When `slate-md` starts with no CLI target (`CliTarget::None`), it loads `<config_dir>/session.toml` and restores `workspace_root` and `open_file` through the existing validation and open gates (directory existence/readability, file existence/readability, and supported file type check). Degradation is silent (no modal dialog, no error toast):
- If `workspace_root` is missing, unreadable, or not a directory, startup falls back to the empty state and does not open `open_file`.
- If `workspace_root` is valid but `open_file` is missing, unreadable, or unsupported, startup restores `workspace_root` and leaves the document pane in the empty state.
- If `open_file` is present without a valid `workspace_root`, startup falls back to the empty state.

*Acceptance criteria*:
- Headless boot test restores both `workspace_root` and `open_file` when both exist on disk.
- Headless boot test restores `workspace_root` with an empty document pane and no toast when `open_file` was deleted.
- Headless boot test starts in the empty state with no toast when `workspace_root` was deleted or `session.toml` is corrupt.

### REQ-003 — CLI target precedence and session update
When launched with one or more CLI paths (`slate-md <path>...`), the validated `CliTarget` always takes precedence over `session.toml`. Applying the CLI target updates `session.toml` with the newly opened `workspace_root` and `open_file` (or `None` when a directory was passed), so subsequent no-arg launches resume from that workspace.

*Acceptance criteria*:
- Headless boot test with a pre-populated `session.toml` and a distinct `CliTarget` opens the CLI target instead of the saved session.
- After the CLI launch initializes, `session.toml` on disk reflects the CLI target's `workspace_root` and `open_file`.

### REQ-004 — Eager persistence on state mutations and final flush on quit
`session.toml` is saved immediately (best-effort) whenever any persisted session field changes: opening/switching a workspace folder, opening or closing a file (`Ctrl/Cmd+W`), expanding/collapsing explorer directories, switching `ViewMode`, or toggling `explorer_collapsed`. A final best-effort flush also runs during normal quit (`QuitApp` and `on_native_close_request`). Closing the open file clears `open_file` in `session.toml` while retaining `workspace_root`.

*Acceptance criteria*:
- Headless tests verify `session.toml` updates immediately after folder open, file open, file close, folder expand/collapse, mode switch, and explorer toggle — without requiring an explicit quit.
- Headless test verifies closing a file (`CloseFile`) persists `open_file = None` so a subsequent boot restores the folder with an empty document pane.
- Quit path flushes the current session state without interfering with the unsaved-changes confirmation dialog.

### REQ-005 — UI layout state restoration (`expanded`, `ViewMode`, `explorer_collapsed`)
On startup, `session.toml` restores `mode` (`SplitEdit` / `RawMarkdown` / `FullRendered`) and `explorer_collapsed`. When `workspace_root` is restored from `session.toml` (not overridden by a different CLI root), `expanded` directories are restored after filtering: only entries that are existing directories located under `workspace_root` are kept; stale, non-directory, or out-of-tree paths are silently dropped.

*Acceptance criteria*:
- Headless boot test restores `mode`, `explorer_collapsed`, and valid `expanded` subdirectories.
- Unit and headless tests verify stale, non-directory, and out-of-tree paths in `expanded` are filtered out silently.
- When a CLI target opens a different `workspace_root`, stale `expanded` entries from the previous workspace are not applied.

### REQ-006 — Test isolation and multi-instance safety
All session I/O routes through `recent::config_dir()`, honoring `recent::set_config_dir_override` under `#[cfg(test)]` so existing and new headless tests stay fully isolated from the user's real config directory and do not break existing empty-state boot assertions. Concurrent `slate-md` instances follow a last-write-wins policy without file locking; atomic temp-file rename ensures `session.toml` is never partially written or corrupted.

*Acceptance criteria*:
- Existing headless boot tests (`src/app/headless_tests/boot.rs` and siblings) remain green with zero flakiness.
- Concurrent/sequential writes to the same config dir always leave a valid, parseable `session.toml`.

## Non-goals

- **Unsaved buffer recovery / autosave**: dirty in-memory edits are not persisted or restored across crashes; only saved disk paths are restored.
- **Scroll and cursor position restoration**: editor cursor offsets and preview scroll positions are out of scope.
- **Multi-tab / multi-document sessions**: `slate-md` remains a single-document shell (`document: Option<Document>`).
- **Window geometry persistence**: window bounds, monitor placement, and maximized/fullscreen state are out of scope.
- **Settings opt-out toggle**: session restore is always on with no Settings UI toggle.
- **Cross-instance file locking**: multiple simultaneous `slate-md` processes use last-write-wins.

## Constraints & Edge Cases

- **Offline-first & pure Rust**: no new C-toolchain or external runtime dependencies; reuse existing `serde` and `toml` crates already in `Cargo.toml`.
- **Gatekeeper LOC limit**: no single source file may reach or exceed 1000 LOC (`agents.md`); keep `src/session.rs` focused and modular.
- **Symlinks and permissions**: restored paths must pass the same readability and workspace-scan rules as interactive opens; unreadable paths degrade silently rather than panicking or blocking startup.
- **Non-UTF-8 paths**: TOML strings require UTF-8; if a path cannot be represented as UTF-8, omit that field or skip saving best-effort without panicking.
- **Relative vs canonical paths**: store canonical/absolute paths consistently so `expanded` prefix checks against `workspace_root` are deterministic across platforms (Linux, macOS, Windows).
- **Dirty document close**: switching folders or quitting with a dirty document still routes through `close_flow` confirmation; session state is only updated once a switch/close actually commits.

## Decision Log

| Date | Decision | Rationale |
|---|---|---|
| 2027-01-02 | Restore `workspace_root`, `open_file`, `expanded`, `mode`, and `explorer_collapsed` (exclude scroll/cursor & window bounds). | Covers the full workspace context users expect on relaunch while keeping the state small, deterministic, and low-risk. |
| 2027-01-02 | CLI target takes precedence and updates `session.toml`. | Matches user expectation that opening a folder/file via CLI becomes the new active workspace. |
| 2027-01-02 | Always-on auto-restore with no Settings toggle. | Keeps Settings uncluttered; users can close files or switch folders directly if needed. |
| 2027-01-02 | Non-goal: dirty buffer crash recovery / autosave. | Avoids swap-file complexity, conflict resolution UI, and unintended disk writes of unsaved drafts. |
| 2027-01-02 | Separate `<config_dir>/session.toml` file (not inside `ui-state.toml`). | `ui-state.toml` uses `deny_unknown_fields` and holds user preferences; isolating runtime session state prevents corrupt session data from resetting preferences. |
| 2027-01-02 | Eager best-effort save on every state mutation + final flush on quit. | Preserves session across unexpected exits/crashes while remaining cheap (tiny TOML file). |
| 2027-01-02 | Silent fallback on missing/unreadable paths or corrupt `session.toml`. | Avoids noisy startup toasts when users move/delete temporary folders; matches `ui-state.toml` and `theme-state.toml` contracts. |
| 2027-01-02 | Last-write-wins with atomic temp→rename writes for multi-instance launches. | Avoids platform-specific file-lock complexity while guaranteeing `session.toml` is never half-written. |
| 2027-01-02 | Two-milestone rollout (M1: pure core + folder/file/CLI restore; M2: UI state + full verification). | Allows incremental landing and review with clear exit criteria at each step. |

## Open Questions

None.
