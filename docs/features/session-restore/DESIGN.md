# Session Restore — DESIGN

Companion to [SPEC.md](SPEC.md) and [MILESTONES.md](MILESTONES.md).

## Architecture & Components

The feature follows `slate-md`'s established separation between a GPUI-free pure logic module and thin shell wiring in `src/app/`:

| Component | Location | Responsibility | Requirements |
|---|---|---|---|
| **Session Core** | `src/session.rs` (new, pure Rust) | `SessionState` data model, `SESSION_FILE` (`session.toml`), TOML serde, atomic `save`, best-effort `load`, and pure `filter_expanded` / path validation helpers. | REQ-001, REQ-005, REQ-006 |
| **ViewMode Serde** | `src/view_mode.rs` | `#[derive(Serialize, Deserialize)]` with `#[serde(rename_all = "snake_case")]` on `ViewMode` (or a dedicated wire enum in `src/session.rs` mapped to `ViewMode`). | REQ-001, REQ-005 |
| **Startup Bootstrap** | `src/app/bootstrap.rs` | In `SlateApp::new_with_target`, load `SessionState` from `recent::config_dir()`, apply `mode` and `explorer_collapsed`, then either apply `CliTarget` (overriding workspace/file and persisting) or restore validated `workspace_root`, filtered `expanded`, and `open_file`. | REQ-002, REQ-003, REQ-005, REQ-006 |
| **Mutation & Quit Persistence** | `src/app/actions.rs`, `src/app/explorer.rs`, `src/app.rs` | Add a single helper `SlateApp::save_session(&self)` that snapshots the 5 fields into `SessionState` and calls best-effort `save` in `recent::config_dir()`. Invoke it on folder switch/set, file open/close, folder expand/collapse, mode switch, explorer toggle, and normal quit. | REQ-003, REQ-004 |

### Data Flow

```text
Startup (main.rs -> SlateApp::new_with_target(window, cx, cli_target))
  1. Load session = config_dir().and_then(SessionState::load)
  2. Apply persisted UI layout if present:
       mode (default: SplitEdit)
       explorer_collapsed (default: false)
  3. Branch on cli_target:
     - Some(target):
         set_workspace_root(target.root)
         if let Some(file) = target.file { open_file(file) }
         save_session()   // CLI target becomes the latest session
     - None:
         if let Some(session) = session {
             restore_session(session)  // validate root -> filter expanded -> validate & open file
         }
```

## Data / Interface Contracts

### File Location & Wire Format (`<config_dir>/session.toml`)

Resolved through `crate::recent::config_dir()` (`$XDG_CONFIG_HOME/slate-md` or `~/.config/slate-md` on Linux, `~/Library/Application Support/slate-md` on macOS, `%APPDATA%\slate-md` on Windows).

```toml
workspace_root = "/home/user/notes"
open_file = "/home/user/notes/journal/today.md"
expanded = [
  "/home/user/notes/journal",
  "/home/user/notes/projects",
]
mode = "split_edit"          # "split_edit" | "raw_markdown" | "full_rendered"
explorer_collapsed = false
```

### Rust API (`src/session.rs`)

```rust
pub const SESSION_FILE: &str = "session.toml";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionState {
    #[serde(default)]
    pub workspace_root: Option<PathBuf>,
    #[serde(default)]
    pub open_file: Option<PathBuf>,
    #[serde(default)]
    pub expanded: Vec<PathBuf>,
    #[serde(default)]
    pub mode: ViewMode,
    #[serde(default)]
    pub explorer_collapsed: bool,
}
```

Key functions and error contracts:
- `SessionState::load(dir: &Path) -> Option<Self>`: reads `dir.join(SESSION_FILE)` and parses TOML. Any I/O error, non-UTF-8 content, or TOML/schema error returns `None`. Never panics.
- `SessionState::save(&self, dir: &Path) -> std::io::Result<()>`: creates `dir` if missing, serializes TOML, writes to a unique sibling temp file (e.g. `session.toml.<pid>.tmp`), flushes, and renames onto `dir.join(SESSION_FILE)`. On error, best-effort removes the temp file and returns `Err` for the caller to ignore.
- `validate_workspace_root(path: &Path) -> Option<PathBuf>`: checks `path.is_dir()` and `fs::read_dir(path).is_ok()`, returning the canonicalized path or `None`.
- `validate_open_file(path: &Path) -> Option<PathBuf>`: checks `path.is_file()`, `is_markdown_file(path)` (or the active open gate if widened later), and `fs::File::open(path).is_ok()`, returning the canonicalized path or `None`.
- `filter_expanded(root: &Path, expanded: &[PathBuf]) -> HashSet<PathBuf>`: retains only paths that exist as directories and satisfy `path.starts_with(root)` (canonicalized when possible, avoiding out-of-tree or deleted folders).

### Failure & Degradation Behavior
- **Corrupt / unreadable `session.toml`**: `load` returns `None`; app boots with defaults (`SplitEdit`, expanded sidebar, empty workspace/document). Next valid mutation overwrites the broken file atomically.
- **Deleted / unreadable `workspace_root`**: ignored silently; `open_file` and `expanded` are not applied; app boots in empty state.
- **Deleted / unreadable `open_file`**: `workspace_root` and valid `expanded` still restore; document pane remains empty with no toast.
- **Read-only config dir**: `save_session` ignores the `Err` returned by `SessionState::save`; UI interactions proceed uninterrupted.

## Key Trade-offs

### ADR-01: Dedicated `session.toml` vs extending `ui-state.toml`
- **Chosen**: Dedicated `<config_dir>/session.toml`.
- **Rejected**: Adding a `[session]` table to `ui-state.toml`.
- **Rationale**: `ui-state.toml` uses `#[serde(deny_unknown_fields)]` and stores deliberate user preferences (`reading_width`, `pdf`, `remote_images`). Session state mutates frequently on navigation; isolating it ensures a malformed session file never resets user preferences and keeps git/config diffs clean.

### ADR-02: Eager save on mutation vs quit-only save
- **Chosen**: Eager best-effort save on each state mutation + final flush on quit.
- **Rejected**: Saving only inside `QuitApp` / `on_native_close_request`.
- **Rationale**: Desktop apps are frequently terminated via OS logout, SIGTERM, or power loss where quit hooks may not run. `session.toml` is a few hundred bytes, so writing on low-frequency navigation events (folder switch, file open/close, expand toggle, mode switch) has negligible cost while surviving crashes.

### ADR-03: Atomic temp→rename without file locking vs advisory file locks
- **Chosen**: Atomic temp file + rename (last-write-wins for multi-instance).
- **Rejected**: OS advisory locks (`flock` / `LockFileEx`).
- **Rationale**: Keeps zero new dependencies and avoids cross-platform lock contention or stale-lock edge cases while preventing torn/truncated TOML files.

### ADR-04: Silent degradation vs startup warning toast
- **Chosen**: Silent fallback to folder-only or empty state.
- **Rejected**: Showing a toast when a previous folder/file is missing.
- **Rationale**: Users routinely delete temporary folders or switch git branches where a previously open file no longer exists; a warning toast on every such launch is noisy.

## Production Readiness

- **Security & Path Hygiene**: Restored paths are never executed or followed blindly outside existing open gates. `validate_workspace_root` and `validate_open_file` verify readability before touching GPUI state, and `filter_expanded` restricts restored tree nodes to directories inside `workspace_root`.
- **Recovery**: Atomic rename guarantees `session.toml` transitions cleanly between valid versions; if manually corrupted, `load` falls back to defaults and the next user action heals the file.
- **Observability**: Best-effort I/O failures stay silent in UI; optional `log::warn!` under `RUST_LOG` may record unexpected save failures without affecting normal quiet launches (default filter is `warn` in `main.rs`, so only real write errors log if enabled).
- **Migration & Rollout**: Purely additive. Existing users have no `session.toml` on first launch after upgrade and see the normal empty state; the file is created on their first workspace/file action. No migration of `ui-state.toml` or `theme-state.toml` is required.

## Verification & Test Strategy

All verification runs under `bash scripts/verify.sh` (warnings-fatal `cargo check` + `cargo test`):

| Requirement | Verification Method |
|---|---|
| REQ-001 | Colocated unit tests in `src/session.rs`: round-trip, defaults, missing/corrupt/unknown-field rejection, directory creation, atomic overwrite. |
| REQ-002 | Headless GPUI tests (`src/app/headless_tests/`): full restore, missing file → folder-only silent fallback, missing folder → empty-state silent fallback, corrupt `session.toml` → empty-state silent fallback. |
| REQ-003 | Headless GPUI test: pre-populated `session.toml` + `CliTarget` boots into CLI target and updates `session.toml` on disk. |
| REQ-004 | Headless GPUI tests: eager persistence after folder open, file open, `CloseFile` (clears `open_file`), expand/collapse, mode switch, sidebar toggle, and quit flush. |
| REQ-005 | Unit tests for `filter_expanded` (valid subdirs kept; deleted/file/out-of-tree dropped) + headless boot test restoring `mode`, `explorer_collapsed`, and `expanded`. |
| REQ-006 | Full `cargo test` suite passes with `set_config_dir_override` isolation; existing `boot.rs` tests remain green unchanged. |
