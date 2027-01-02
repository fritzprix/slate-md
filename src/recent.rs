//! Pure recently-opened-folders logic (issue #63): an ordered,
//! deduplicated, capped list of folder paths, persisted as one absolute
//! path per line in the platform config directory's `slate-md`
//! subfolder.
//!
//! Kept free of any GPUI dependency so it is fully unit-testable — the
//! same pattern as `close_flow`, `doc`, `view_mode`, and `workspace`.
//! The UI wiring lives in `app/explorer.rs`.

use std::fs;
use std::path::{Path, PathBuf};

/// Maximum number of recent folders kept, most recent first (issue #63).
pub const RECENT_MAX: usize = 10;

/// Persistence file name inside the config subfolder. Plain text — one
/// absolute path per line — so the feature needs no serialization
/// dependency (dependency policy: prefer minimal, pure-Rust deps).
pub const RECENT_FILE: &str = "recent-folders.txt";

/// The recently opened folders, most recent first, deduplicated and
/// capped at [`RECENT_MAX`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecentFolders {
    folders: Vec<PathBuf>,
}

impl RecentFolders {
    /// Load the list from `<dir>/recent-folders.txt`. A missing,
    /// unreadable, or invalid (non-UTF-8) file yields an empty list
    /// (issue #63). File order is the save order — most recent first —
    /// so lines are kept as-is; duplicate lines are dropped (first
    /// occurrence wins) and entries past [`RECENT_MAX`] are discarded.
    pub fn load(dir: &Path) -> Self {
        let raw = match fs::read_to_string(dir.join(RECENT_FILE)) {
            Ok(raw) => raw,
            Err(_) => return Self::default(),
        };
        let mut folders = Vec::new();
        for line in raw.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let folder = PathBuf::from(line);
            if folders.contains(&folder) {
                continue;
            }
            folders.push(folder);
            if folders.len() == RECENT_MAX {
                break;
            }
        }
        Self { folders }
    }

    /// Save the list to `<dir>/recent-folders.txt`, creating the
    /// directory when needed. Persistence is best-effort: callers ignore
    /// the error — a failed save must never block opening a folder.
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        fs::create_dir_all(dir)?;
        let mut text = String::new();
        for folder in &self.folders {
            text.push_str(&folder.to_string_lossy());
            text.push('\n');
        }
        fs::write(dir.join(RECENT_FILE), text)
    }

    /// Move `folder` to the top of the list — deduplicating any existing
    /// entry — and trim to [`RECENT_MAX`] (issue #63).
    pub fn record(&mut self, folder: &Path) {
        self.folders.retain(|f| f != folder);
        self.folders.insert(0, folder.to_path_buf());
        self.folders.truncate(RECENT_MAX);
    }

    /// Remove `folder` from the list (issue #63: a recent folder that no
    /// longer exists on disk is dropped when clicked); returns whether
    /// an entry was removed.
    pub fn remove(&mut self, folder: &Path) -> bool {
        let before = self.folders.len();
        self.folders.retain(|f| f != folder);
        self.folders.len() != before
    }

    /// The list, most recent first.
    pub fn folders(&self) -> &[PathBuf] {
        &self.folders
    }

    /// Whether the list is empty — the explorer hides its "Recent"
    /// section then (issue #63).
    pub fn is_empty(&self) -> bool {
        self.folders.is_empty()
    }
}

#[cfg(test)]
thread_local! {
    /// Issue #89: headless UI tests redirect `config_dir` to a fresh
    /// temp dir so `theme-state.toml` / recent-folder writes never
    /// touch the real user config. `None` = the production path.
    static CONFIG_DIR_OVERRIDE: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// Issue #89: test-only redirect for [`config_dir`]; `None` restores
/// the platform default.
#[cfg(test)]
pub(crate) fn set_config_dir_override(dir: Option<PathBuf>) {
    CONFIG_DIR_OVERRIDE.with(|cell| *cell.borrow_mut() = dir);
}

/// The platform config directory for slate-md: `$XDG_CONFIG_HOME` (or
/// `~/.config`) on Linux, `~/Library/Application Support` on macOS,
/// `%APPDATA%` on Windows — each with a `slate-md` subfolder (issue
/// #63). `None` when the platform base cannot be resolved; callers then
/// keep an in-memory-only list. Under `cfg(test)`, the override set by
/// [`set_config_dir_override`] (issue #89) wins.
pub fn config_dir() -> Option<PathBuf> {
    #[cfg(test)]
    {
        if let Some(dir) = CONFIG_DIR_OVERRIDE.with(|cell| cell.borrow().clone()) {
            return Some(dir);
        }
    }
    config_base().map(|base| base.join("slate-md"))
}

#[cfg(target_os = "macos")]
fn config_base() -> Option<PathBuf> {
    home_dir().map(|home| home.join("Library/Application Support"))
}

#[cfg(target_os = "windows")]
fn config_base() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(PathBuf::from)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn config_base() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| home_dir().map(|home| home.join(".config")))
}

/// Issue #253 (M1, CI): the home-directory helper is only called by the
/// macOS and Linux [`config_base`] variants — the Windows variant
/// resolves `%APPDATA%` directly — so it is gated to the platforms that
/// use it. Ungated, the Windows job's `cargo check` under `-D warnings`
/// (`scripts/verify.sh`, wired into CI by this PR) fails on dead code.
#[cfg(not(target_os = "windows"))]
fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unique-per-test directory under the OS temp dir, removed first
    /// so each run starts clean (tests run in parallel threads).
    fn tmp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join("slate-md-recent-tests")
            .join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn path(name: &str) -> PathBuf {
        PathBuf::from(format!("/tmp/folders/{name}"))
    }

    #[test]
    fn record_orders_most_recent_first_without_duplicates() {
        let mut recent = RecentFolders::default();
        recent.record(&path("alpha"));
        recent.record(&path("beta"));
        recent.record(&path("gamma"));
        // Re-recording an existing folder moves it to the top instead
        // of duplicating it (issue #63: "no duplicates").
        recent.record(&path("alpha"));
        assert_eq!(
            recent.folders(),
            &[path("alpha"), path("gamma"), path("beta")]
        );
    }

    #[test]
    fn record_caps_at_ten_entries() {
        let mut recent = RecentFolders::default();
        for i in 0..15 {
            recent.record(&path(&format!("f{i:02}")));
        }
        assert_eq!(recent.folders().len(), RECENT_MAX);
        // Most recent first; the oldest five were dropped.
        assert_eq!(recent.folders()[0], path("f14"));
        assert_eq!(recent.folders()[9], path("f05"));
        assert!(!recent.folders().contains(&path("f00")));
    }

    #[test]
    fn load_returns_empty_when_file_missing() {
        let dir = tmp_dir("missing-file");
        let recent = RecentFolders::load(&dir);
        assert!(recent.is_empty());
        assert_eq!(recent.folders().len(), 0);
    }

    #[test]
    fn save_and_load_round_trip_in_order() {
        let dir = tmp_dir("round-trip");
        let mut recent = RecentFolders::default();
        recent.record(&path("one"));
        recent.record(&path("two"));
        recent.save(&dir).unwrap();
        let loaded = RecentFolders::load(&dir);
        assert_eq!(loaded, recent);
        assert_eq!(loaded.folders(), &[path("two"), path("one")]);
    }

    #[test]
    fn load_dedupes_and_caps_an_oversized_file() {
        let dir = tmp_dir("oversized-file");
        let mut text = String::new();
        for i in 0..25 {
            text.push_str(&format!("/tmp/folders/f{i:02}\n"));
        }
        // A repeated line and a blank line must not survive dedup/trim.
        text.push_str("/tmp/folders/f00\n\n");
        fs::write(dir.join(RECENT_FILE), text).unwrap();
        let recent = RecentFolders::load(&dir);
        // File order is most-recent-first; the cap keeps the first ten.
        let expected: Vec<PathBuf> = (0..10).map(|i| path(&format!("f{i:02}"))).collect();
        assert_eq!(recent.folders(), expected.as_slice());
    }

    #[test]
    fn remove_drops_only_the_matching_entry() {
        let mut recent = RecentFolders::default();
        recent.record(&path("keep"));
        recent.record(&path("drop"));
        assert!(recent.remove(&path("drop")));
        assert!(!recent.remove(&path("drop")));
        assert_eq!(recent.folders(), &[path("keep")]);
    }

    #[test]
    fn invalid_utf8_file_loads_empty() {
        let dir = tmp_dir("invalid-utf8");
        fs::write(dir.join(RECENT_FILE), [0xff, 0xfe, 0x00, 0x9f]).unwrap();
        assert!(RecentFolders::load(&dir).is_empty());
    }

    #[test]
    fn config_dir_ends_with_slate_md_subfolder() {
        // Env-dependent on CI runners; only assert the shape when the
        // platform base resolves at all.
        if let Some(dir) = config_dir() {
            assert_eq!(dir.file_name().map(|n| n.to_string_lossy().into_owned()), Some("slate-md".to_string()));
            assert!(dir.is_absolute());
        }
    }
}