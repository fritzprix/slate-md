//! Issue #253 (M1, session-restore): the pure session-state core —
//! the `<config_dir>/session.toml` wire format (SPEC REQ-001),
//! best-effort load, atomic temp→rename save, and the pure path
//! validation gates that guard a restored `workspace_root` /
//! `open_file` (SPEC REQ-002).
//!
//! Pure logic: no GPUI dependency, fully unit-testable — the same
//! pattern as [`crate::recent`], [`crate::ui_state`], and
//! [`crate::view_mode`]. The UI wiring (startup restore in
//! `src/app/bootstrap.rs`, the eager persistence hooks in `src/app/`)
//! consumes this module; nothing here touches app state.
//!
//! Design refs (docs/features/session-restore/, local commit 58306bb):
//! DESIGN.md §File Location & Wire Format, §Rust API, §Data Flow;
//! ADR-01 (a dedicated `session.toml`, never folded into
//! `ui-state.toml`), ADR-03 (atomic temp→rename, last-write-wins, no
//! file lock), ADR-04 (silent degradation — `load` never surfaces
//! errors to the UI).

use std::{
    collections::HashSet,
    fs,
    io::Write as _,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::view_mode::ViewMode;
use crate::workspace::is_markdown_file;

/// File name inside [`crate::recent::config_dir`] (SPEC REQ-001).
pub const SESSION_FILE: &str = "session.toml";

/// The persisted session (SPEC REQ-001): everything a no-arg launch
/// needs to resume the previous run. M1 restores `workspace_root` and
/// `open_file`; `expanded`, `mode`, and `explorer_collapsed` are
/// snapshotted now so M2 / #254 can restore them without a wire-format
/// change (DESIGN §Data Flow).
///
/// Unknown fields are rejected (`deny_unknown_fields`) so format drift
/// degrades to the empty state instead of half-loading — the same
/// strictness [`crate::keybindings`] applies to its portable config.
/// Every field carries `#[serde(default)]` so an older or partially
/// written file still loads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionState {
    /// The explorer root the user last had open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_root: Option<PathBuf>,
    /// The document open in the editor pane, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_file: Option<PathBuf>,
    /// Directories the explorer tree had expanded. M2 / #254 restores
    /// these through the `filter_expanded` gate; M1 persists them for
    /// forward compatibility.
    #[serde(default)]
    pub expanded: Vec<PathBuf>,
    /// The document pane mode at save time (snake_case on the wire,
    /// e.g. `"split_edit"`).
    #[serde(default)]
    pub mode: ViewMode,
    /// Whether the explorer sidebar was collapsed at save time.
    #[serde(default)]
    pub explorer_collapsed: bool,
}

impl Default for SessionState {
    /// The state a missing or corrupt `session.toml` leaves the caller
    /// with (SPEC REQ-002: silent degradation to the empty state) —
    /// `ViewMode::SplitEdit` matches the app's initial mode.
    fn default() -> Self {
        Self {
            workspace_root: None,
            open_file: None,
            expanded: Vec::new(),
            mode: ViewMode::default(),
            explorer_collapsed: false,
        }
    }
}

impl SessionState {
    /// Load `<dir>/session.toml`. Best-effort (SPEC REQ-001): any
    /// failure — missing file, invalid UTF-8, malformed TOML, an
    /// unknown field — yields `None` and never surfaces to the UI
    /// (ADR-04). Never panics.
    pub fn load(dir: &Path) -> Option<Self> {
        let raw = fs::read_to_string(dir.join(SESSION_FILE)).ok()?;
        toml::from_str(&raw).ok()
    }

    /// Save to `<dir>/session.toml`, creating the directory when it
    /// does not exist. Atomic per ADR-03: write a sibling
    /// `session.toml.<pid>.tmp`, flush it to disk, then rename over
    /// the target — a crash mid-write leaves the previous session
    /// intact. Best-effort: the caller ignores the `Result` (a failed
    /// save never blocks a UI action, SPEC REQ-001); a failed write
    /// still cleans up its temp file.
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        fs::create_dir_all(dir)?;
        let text = toml::to_string(self).map_err(|err| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, err.to_string())
        })?;
        let target = dir.join(SESSION_FILE);
        let tmp = dir.join(format!("{SESSION_FILE}.{}.tmp", std::process::id()));
        let result = (|| {
            let mut file = fs::File::create(&tmp)?;
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
            fs::rename(&tmp, &target)
        })();
        if result.is_err() {
            // Best-effort cleanup — never leave a stale temp behind.
            let _ = fs::remove_file(&tmp);
        }
        result
    }
}

/// Validate a restored `workspace_root` (SPEC REQ-002): the path must
/// exist as a directory and be readable — mirroring the CLI gate in
/// [`crate::cli`] (`stat` alone succeeds on a mode-000 directory, so
/// probe with `read_dir`; gatekeeper G1 precedent) — and canonicalize
/// like every path this app stores. Returns `None` on any failure so
/// the caller degrades silently (no toast, ADR-04).
pub fn validate_workspace_root(path: &Path) -> Option<PathBuf> {
    if !path.is_dir() {
        return None;
    }
    fs::read_dir(path).ok()?;
    fs::canonicalize(path).ok()
}

/// Validate a restored `open_file` (SPEC REQ-002): the path must exist
/// as a file, pass the shared Markdown gate
/// [`crate::workspace::is_markdown_file`], and be readable — mirroring
/// the CLI's document gate. Returns `None` on any failure so the
/// caller restores the workspace with an empty document pane (no
/// toast, ADR-04).
pub fn validate_open_file(path: &Path) -> Option<PathBuf> {
    if !path.is_file() || !is_markdown_file(path) {
        return None;
    }
    fs::File::open(path).ok()?;
    fs::canonicalize(path).ok()
}

/// Filter a restored `expanded` set (issue #254, M2; DESIGN §Rust API /
/// §Production Readiness): retain only entries that still exist as
/// directories inside `root`, canonicalized so stale, relative,
/// symlinked, or out-of-tree paths cannot slip into the restored
/// explorer state. `root` must already be canonical — the caller
/// obtained it from [`validate_workspace_root`]. Deleted paths fail
/// `canonicalize` and drop; non-directory and out-of-tree paths fail
/// the gate checks and drop — always silently (ADR-04).
pub fn filter_expanded(root: &Path, expanded: &[PathBuf]) -> HashSet<PathBuf> {
    expanded
        .iter()
        .filter_map(|path| {
            let canonical = fs::canonicalize(path).ok()?;
            if !canonical.is_dir() || !canonical.starts_with(root) {
                return None;
            }
            Some(canonical)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join("slate-md-session-tests").join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn full_state() -> SessionState {
        SessionState {
            workspace_root: Some(PathBuf::from("/tmp/notes")),
            open_file: Some(PathBuf::from("/tmp/notes/today.md")),
            expanded: vec![PathBuf::from("/tmp/notes/journal")],
            mode: ViewMode::FullRendered,
            explorer_collapsed: true,
        }
    }

    #[test]
    fn round_trips_full_state() {
        let dir = tmp_dir("round-trip-full");
        let state = full_state();
        state.save(&dir).unwrap();
        assert_eq!(SessionState::load(&dir), Some(state));
        // Wire format (DESIGN §File Location): snake_case mode, plain
        // paths, booleans as-is.
        let raw = fs::read_to_string(dir.join(SESSION_FILE)).unwrap();
        assert!(raw.contains("mode = \"full_rendered\""), "{raw}");
        assert!(raw.contains("workspace_root = \"/tmp/notes\""), "{raw}");
        assert!(raw.contains("explorer_collapsed = true"), "{raw}");
    }

    #[test]
    fn round_trips_partial_and_default_state() {
        let dir = tmp_dir("round-trip-partial");
        // Only the two M1-restored fields set; the rest default.
        let state = SessionState {
            workspace_root: Some(PathBuf::from("/ws")),
            open_file: None,
            ..SessionState::default()
        };
        state.save(&dir).unwrap();
        assert_eq!(SessionState::load(&dir), Some(state));
        // The empty default round-trips too (None fields serialize as
        // omissions; every field has `#[serde(default)]`).
        SessionState::default().save(&dir).unwrap();
        assert_eq!(SessionState::load(&dir), Some(SessionState::default()));
    }

    #[test]
    fn missing_file_loads_none() {
        let dir = tmp_dir("missing");
        assert_eq!(SessionState::load(&dir), None);
    }

    #[test]
    fn invalid_utf8_loads_none() {
        let dir = tmp_dir("invalid-utf8");
        fs::write(dir.join(SESSION_FILE), [0xff, 0xfe, 0x00]).unwrap();
        assert_eq!(SessionState::load(&dir), None);
    }

    #[test]
    fn malformed_toml_loads_none() {
        let dir = tmp_dir("malformed");
        fs::write(dir.join(SESSION_FILE), "this is not = [toml").unwrap();
        assert_eq!(SessionState::load(&dir), None);
    }

    #[test]
    fn unknown_field_loads_none() {
        let dir = tmp_dir("unknown-field");
        fs::write(
            dir.join(SESSION_FILE),
            "workspace_root = \"/ws\"\nsurprise = 1\n",
        )
        .unwrap();
        assert_eq!(SessionState::load(&dir), None);
    }

    #[test]
    fn partial_file_uses_field_defaults() {
        let dir = tmp_dir("partial");
        fs::write(
            dir.join(SESSION_FILE),
            "workspace_root = \"/ws\"\nmode = \"raw_markdown\"\n",
        )
        .unwrap();
        assert_eq!(
            SessionState::load(&dir),
            Some(SessionState {
                workspace_root: Some(PathBuf::from("/ws")),
                open_file: None,
                expanded: Vec::new(),
                mode: ViewMode::RawMarkdown,
                explorer_collapsed: false,
            })
        );
    }

    #[test]
    fn save_creates_missing_directory_and_leaves_no_temp() {
        let dir = tmp_dir("atomic").join("nested").join("config");
        full_state().save(&dir).unwrap();
        assert_eq!(SessionState::load(&dir), Some(full_state()));
        // Success path: the temp file was renamed away — nothing stale.
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "stale temp files: {leftovers:?}");
    }

    #[test]
    fn save_replaces_previous_session() {
        let dir = tmp_dir("replace");
        full_state().save(&dir).unwrap();
        let next = SessionState {
            open_file: Some(PathBuf::from("/other.md")),
            ..SessionState::default()
        };
        next.save(&dir).unwrap();
        assert_eq!(SessionState::load(&dir), Some(next));
    }

    #[test]
    fn validate_workspace_root_accepts_readable_dir() {
        let dir = tmp_dir("ws-ok");
        let canonical = validate_workspace_root(&dir).expect("readable dir validates");
        assert_eq!(canonical, fs::canonicalize(&dir).unwrap());
    }

    #[test]
    fn validate_workspace_root_rejects_missing_and_files() {
        let dir = tmp_dir("ws-reject");
        assert_eq!(validate_workspace_root(&dir.join("gone")), None);
        let file = dir.join("f.md");
        fs::write(&file, "x").unwrap();
        assert_eq!(validate_workspace_root(&file), None);
    }

    #[cfg(unix)]
    #[test]
    fn validate_workspace_root_rejects_unreadable_dir() {
        // Gatekeeper G1 precedent (cli.rs): a mode-000 directory still
        // stats fine — the read_dir probe must reject it.
        use std::os::unix::fs::PermissionsExt;
        let dir = tmp_dir("ws-unreadable");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).unwrap();
        let result = validate_workspace_root(&dir);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(result, None);
    }

    #[test]
    fn validate_open_file_accepts_readable_markdown() {
        let dir = tmp_dir("file-ok");
        let md = dir.join("note.md");
        fs::write(&md, "# hi").unwrap();
        let canonical = validate_open_file(&md).expect("readable .md validates");
        assert_eq!(canonical, fs::canonicalize(&md).unwrap());
        // Uppercase extension still counts (the shared gate).
        let upper = dir.join("note.MD");
        fs::write(&upper, "# hi").unwrap();
        assert!(validate_open_file(&upper).is_some());
    }

    #[test]
    fn validate_open_file_rejects_missing_other_and_dirs() {
        let dir = tmp_dir("file-reject");
        assert_eq!(validate_open_file(&dir.join("gone.md")), None);
        let txt = dir.join("notes.txt");
        fs::write(&txt, "x").unwrap();
        assert_eq!(validate_open_file(&txt), None);
        assert_eq!(validate_open_file(&dir), None);
    }

    #[cfg(unix)]
    #[test]
    fn validate_open_file_rejects_unreadable_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tmp_dir("file-unreadable");
        let md = dir.join("secret.md");
        fs::write(&md, "# hi").unwrap();
        fs::set_permissions(&md, fs::Permissions::from_mode(0o000)).unwrap();
        let result = validate_open_file(&md);
        fs::set_permissions(&md, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(result, None);
    }

    #[test]
    fn filter_expanded_keeps_valid_subdirs_canonicalized() {
        let dir = tmp_dir("filter-keep");
        let sub1 = dir.join("sub1");
        let sub2 = dir.join("sub2");
        fs::create_dir_all(&sub1).unwrap();
        fs::create_dir_all(&sub2).unwrap();
        let root = fs::canonicalize(&dir).unwrap();
        // Non-canonical input forms must still resolve under the root,
        // and the root itself is a valid expansion entry.
        let expanded = vec![
            sub1.join("."),
            dir.join("sub2").join("..").join("sub2"),
            root.clone(),
        ];
        let kept = filter_expanded(&root, &expanded);
        let expected: HashSet<PathBuf> = [
            fs::canonicalize(&sub1).unwrap(),
            fs::canonicalize(&sub2).unwrap(),
            root,
        ]
        .into_iter()
        .collect();
        assert_eq!(kept, expected);
    }

    #[test]
    fn filter_expanded_drops_stale_nondir_and_out_of_tree() {
        let dir = tmp_dir("filter-drop");
        let sub = dir.join("journal");
        fs::create_dir_all(&sub).unwrap();
        let file = dir.join("notes.txt");
        fs::write(&file, "x").unwrap();
        let outside = tmp_dir("filter-outside");
        let root = fs::canonicalize(&dir).unwrap();
        // One valid directory + deleted + non-directory + out-of-tree.
        let expanded = vec![
            sub.clone(),
            dir.join("deleted"),
            file.clone(),
            outside.clone(),
        ];
        let kept = filter_expanded(&root, &expanded);
        assert_eq!(
            kept,
            HashSet::from([fs::canonicalize(&sub).unwrap()]),
            "only the valid in-tree directory survives"
        );
    }
}