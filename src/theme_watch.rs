//! Issue #150: hot-reload & conflict detection for user theme files
//! (design §3, SPEC REQ-005 / REQ-006).
//!
//! Two halves, one module:
//!
//! - The **pure decision core** ([`WatchEvent`], [`is_theme_file`],
//!   [`theme_id_from_path`], [`is_self_write`], [`decide`]) — the
//!   design §3 decision matrix as a total function over (event, active
//!   slot id, customizer view, self-write evidence). No GPUI, no I/O
//!   beyond what the caller hands in; every branch is unit-tested.
//! - The **production watcher** ([`start`]) — a `notify` background
//!   watcher mapping kernel create/modify events to
//!   [`WatchEventKind::Changed`] and removals to [`WatchEventKind::Removed`]
//!   over an `mpsc` channel. The app owns the [`ThemeWatcher`] (dropping
//!   it ends the OS watch) and drains the receiver from a foreground pump
//!   task armed on [`WATCH_DEBOUNCE`] — the design's 200 ms debounce. A
//!   pump pass samples the channel, so an external editor's save burst
//!   coalesces into one processing pass; each pass reads the files'
//!   *current* bytes, which makes a mid-burst pass harmless (the
//!   `PreviewView::stamp_edit` rationale, issue #71).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use notify::Watcher as _;

use crate::app::sha256_hex;
use crate::theme_manage::THEME_FILE_SUFFIX;

/// The design §3 debounce: 200 ms sits inside the REQ-005 150–300 ms
/// window — long enough to swallow an external editor's save burst
/// (content + attribute events), short enough that the reload lands
/// well inside the 1-second acceptance window.
pub const WATCH_DEBOUNCE: Duration = Duration::from_millis(200);

/// The event kind of the design §3 watcher contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchEventKind {
    /// A create or a modify — the file exists and may hold new content.
    Changed,
    /// A removal — the file is gone.
    Removed,
}

/// One watcher event (design §3: `WatchEvent::Changed(PathBuf)` /
/// `WatchEvent::Removed(PathBuf)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchEvent {
    /// What happened to the file.
    pub kind: WatchEventKind,
    /// The affected path.
    pub path: PathBuf,
}

/// The customizer slice [`decide`] needs — the app extracts it from
/// `CustomizerState`, keeping this module free of GPUI and of the
/// customizer's entity graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomizerWatchView {
    /// The theme id the customizer currently edits.
    pub theme_id: String,
    /// `CustomizerState::dirty` — the REQ-006 conflict trigger.
    pub dirty: bool,
}

/// The design §3 decision-matrix outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchDecision {
    /// A non-theme path, or the echo of the app's own Save — nothing
    /// to do.
    Ignore,
    /// Customizer closed or editing a different theme: rescan the
    /// lists and, when the changed file serves the active slot, apply
    /// the new content (invalid content keeps the last valid theme).
    RescanAndApplyActive,
    /// The active theme file was removed and no dirty customizer holds
    /// it: fall back to the built-in theme.
    FallbackBuiltin,
    /// Customizer open on this file and clean: reload `original` +
    /// `draft` from disk (REQ-006: no banner on the clean path).
    ReloadCustomizer,
    /// Customizer open on this file and dirty: raise the conflict
    /// banner — never overwrite the draft (REQ-006).
    Conflict,
}

/// True when `path` is a `<dir>/<id>.slate-theme.toml` file of the
/// watched directory — the only paths the design §3 contract reacts to.
pub fn is_theme_file(path: &Path, dir: &Path) -> bool {
    path.parent() == Some(dir)
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(THEME_FILE_SUFFIX))
}

/// The theme id encoded in `<id>.slate-theme.toml`.
pub fn theme_id_from_path(path: &Path) -> Option<String> {
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_suffix(THEME_FILE_SUFFIX))
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}

/// The design §3 self-write filter: a changed file whose SHA-256 equals
/// the customizer's `last_saved_hash` is the echo of the app's own
/// Save — ignoring it is what keeps "saving from the in-app customizer
/// never triggers a false conflict banner or reload loop" (REQ-005).
pub fn is_self_write(bytes: &[u8], last_saved_hash: Option<[u8; 32]>) -> bool {
    last_saved_hash.is_some_and(|hash| hash == sha256_hex(bytes))
}

/// The design §3 decision matrix as a total pure function.
///
/// - `event` — the watcher event.
/// - `dir` — the watched themes directory (only its direct `*.slate-theme.toml`
///   children matter).
/// - `active_theme_id` — the id the user-theme slot currently holds
///   (`None` = the built-in serves the variant).
/// - `customizer` — the open customizer's `(theme_id, dirty)`, if any.
/// - `file_bytes` — the changed file's current bytes, when the caller
///   could read them (`None` on a removed file or a failed read).
/// - `last_saved_hash` — the customizer's `last_saved_hash`, the only
///   self-write evidence that exists.
#[allow(clippy::too_many_arguments)]
pub fn decide(
    event: &WatchEvent,
    dir: &Path,
    active_theme_id: Option<&str>,
    customizer: Option<&CustomizerWatchView>,
    file_bytes: Option<&[u8]>,
    last_saved_hash: Option<[u8; 32]>,
) -> WatchDecision {
    let path = &event.path;
    if !is_theme_file(path, dir) {
        return WatchDecision::Ignore;
    }
    let Some(id) = theme_id_from_path(path) else {
        return WatchDecision::Ignore;
    };
    let same_theme = customizer.is_some_and(|view| view.theme_id == id);
    match event.kind {
        WatchEventKind::Changed => {
            if same_theme {
                // Self-write suppression applies to the customizer's
                // own file — `last_saved_hash` is its evidence, and a
                // missing read (the file vanished between the event and
                // the pass) simply does not suppress.
                if let Some(bytes) = file_bytes {
                    if is_self_write(bytes, last_saved_hash) {
                        return WatchDecision::Ignore;
                    }
                }
                if customizer.is_some_and(|view| view.dirty) {
                    return WatchDecision::Conflict;
                }
                return WatchDecision::ReloadCustomizer;
            }
            WatchDecision::RescanAndApplyActive
        }
        WatchEventKind::Removed => {
            // A dirty customizer holding the deleted file keeps its
            // draft and raises the banner — REQ-006: a deletion is an
            // external change like any other and never silently
            // overwrites in-app edits.
            if same_theme && customizer.is_some_and(|view| view.dirty) {
                return WatchDecision::Conflict;
            }
            if active_theme_id == Some(id.as_str()) {
                return WatchDecision::FallbackBuiltin;
            }
            WatchDecision::RescanAndApplyActive
        }
    }
}

/// The production watcher handle (design §3): dropping it ends the OS
/// watch. The app keeps it alive for the process lifetime.
pub struct ThemeWatcher {
    /// Keeps the OS watch alive — the field is a Drop guard and is
    /// never read (notify removes the watch when the watcher drops).
    #[allow(dead_code)]
    watcher: notify::RecommendedWatcher,
}

/// Starts the design §3 watcher over `dir`: kernel events are mapped
/// to [`WatchEvent`]s and sent over the returned channel. The OS watch
/// is **best-effort** — when the kernel refuses it (an unwatchable
/// directory, or the per-user inotify-instance cap a long test run can
/// exhaust) the first element is `None` and the caller stays on the
/// manual `Rescan` path — but the channel and receiver are always
/// returned so the caller's pump and its test seam never depend on the
/// kernel watch. The sender is shared (`Arc<Mutex<…>>`): the watcher
/// callback and the caller's test seam both push through it —
/// `std::sync::mpsc::Sender` is not `Clone`, and no second channel
/// crate earns a dependency here.
pub fn start(
    dir: &Path,
) -> (
    Option<ThemeWatcher>,
    Arc<Mutex<Sender<WatchEvent>>>,
    Receiver<WatchEvent>,
) {
    let (tx, rx) = mpsc::channel();
    let tx = Arc::new(Mutex::new(tx));
    let callback_tx = Arc::clone(&tx);
    let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(event) = res else { return };
        let kind = match event.kind {
            notify::EventKind::Create(_) | notify::EventKind::Modify(_) => WatchEventKind::Changed,
            notify::EventKind::Remove(_) => WatchEventKind::Removed,
            // Any / Access / Other — nothing to reload.
            _ => return,
        };
        let Ok(sender) = callback_tx.lock() else {
            return;
        };
        for path in event.paths {
            // A disconnected receiver means the app is gone.
            if sender.send(WatchEvent { kind, path }).is_err() {
                return;
            }
        }
    })
    .ok()
    .and_then(|mut watcher| {
        watcher
            .watch(dir, notify::RecursiveMode::NonRecursive)
            .ok()
            .map(|()| watcher)
    })
    .map(|watcher| ThemeWatcher { watcher });
    (watcher, tx, rx)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The watched directory every fixture below lives in.
    fn dir() -> PathBuf {
        PathBuf::from("/cfg/themes")
    }

    fn theme_path(id: &str) -> PathBuf {
        dir().join(format!("{id}{THEME_FILE_SUFFIX}"))
    }

    fn changed(id: &str) -> WatchEvent {
        WatchEvent {
            kind: WatchEventKind::Changed,
            path: theme_path(id),
        }
    }

    fn removed(id: &str) -> WatchEvent {
        WatchEvent {
            kind: WatchEventKind::Removed,
            path: theme_path(id),
        }
    }

    fn view(theme_id: &str, dirty: bool) -> CustomizerWatchView {
        CustomizerWatchView {
            theme_id: theme_id.to_string(),
            dirty,
        }
    }

    #[test]
    fn only_direct_theme_files_of_the_watched_dir_qualify() {
        assert!(is_theme_file(&theme_path("nord"), &dir()));
        // A different directory.
        assert!(!is_theme_file(
            &PathBuf::from("/cfg/other/nord.slate-theme.toml"),
            &dir()
        ));
        // A nested path below the watched dir.
        assert!(!is_theme_file(
            &dir().join("sub/nord.slate-theme.toml"),
            &dir()
        ));
        // Another extension.
        assert!(!is_theme_file(&dir().join("notes.toml"), &dir()));
        assert!(!is_theme_file(&dir().join("nord.theme.toml"), &dir()));
    }

    #[test]
    fn theme_ids_come_from_the_file_name() {
        assert_eq!(
            theme_id_from_path(&theme_path("nord")).as_deref(),
            Some("nord")
        );
        assert_eq!(
            theme_id_from_path(&dir().join("a-b_c.slate-theme.toml")).as_deref(),
            Some("a-b_c")
        );
        // The bare suffix carries no id.
        assert_eq!(theme_id_from_path(&dir().join(".slate-theme.toml")), None);
        // Not a theme file at all.
        assert_eq!(theme_id_from_path(&dir().join("notes.txt")), None);
    }

    #[test]
    fn self_write_detection_compares_the_sha256() {
        let bytes = b"schema = 1\n".to_vec();
        let hash = sha256_hex(&bytes);
        assert!(is_self_write(&bytes, Some(hash)));
        assert!(!is_self_write(b"other bytes", Some(hash)));
        // No recorded hash = no evidence = never suppressed.
        assert!(!is_self_write(&bytes, None));
    }

    #[test]
    fn changed_file_with_closed_customizer_rescans_and_applies() {
        let event = changed("nord");
        assert_eq!(
            decide(&event, &dir(), Some("nord"), None, Some(b"x"), None),
            WatchDecision::RescanAndApplyActive
        );
        // The built-in serves the variant — still a rescan; the apply
        // half finds no slot to swap.
        assert_eq!(
            decide(&event, &dir(), None, None, Some(b"x"), None),
            WatchDecision::RescanAndApplyActive
        );
    }

    #[test]
    fn changed_file_with_clean_customizer_on_same_theme_reloads() {
        let event = changed("nord");
        assert_eq!(
            decide(
                &event,
                &dir(),
                Some("nord"),
                Some(&view("nord", false)),
                Some(b"new bytes"),
                Some(sha256_hex(b"old bytes"))
            ),
            WatchDecision::ReloadCustomizer
        );
    }

    #[test]
    fn changed_file_with_dirty_customizer_on_same_theme_conflicts() {
        let event = changed("nord");
        assert_eq!(
            decide(
                &event,
                &dir(),
                Some("nord"),
                Some(&view("nord", true)),
                Some(b"new bytes"),
                Some(sha256_hex(b"old bytes"))
            ),
            WatchDecision::Conflict
        );
    }

    #[test]
    fn changed_file_with_customizer_on_another_theme_rescans() {
        let event = changed("nord");
        assert_eq!(
            decide(
                &event,
                &dir(),
                Some("nord"),
                Some(&view("other", true)),
                Some(b"x"),
                Some(sha256_hex(b"y"))
            ),
            WatchDecision::RescanAndApplyActive
        );
    }

    #[test]
    fn the_apps_own_save_echo_is_ignored() {
        let event = changed("nord");
        let bytes = b"the saved text".to_vec();
        assert_eq!(
            decide(
                &event,
                &dir(),
                Some("nord"),
                Some(&view("nord", false)),
                Some(&bytes),
                Some(sha256_hex(&bytes))
            ),
            WatchDecision::Ignore
        );
        // The echo of a dirty draft is ignored too — Save clears the
        // dirty flag *before* the event can land, and a banner over an
        // already-persisted draft would be the false conflict REQ-005
        // forbids.
        assert_eq!(
            decide(
                &event,
                &dir(),
                Some("nord"),
                Some(&view("nord", true)),
                Some(&bytes),
                Some(sha256_hex(&bytes))
            ),
            WatchDecision::Ignore
        );
    }

    #[test]
    fn a_changed_file_without_read_evidence_is_not_suppressed() {
        let event = changed("nord");
        // The read failed (the file vanished between the event and the
        // pass) — no bytes, no suppression; the reload path reports the
        // failure inline.
        assert_eq!(
            decide(
                &event,
                &dir(),
                Some("nord"),
                Some(&view("nord", false)),
                None,
                Some(sha256_hex(b"x"))
            ),
            WatchDecision::ReloadCustomizer
        );
    }

    #[test]
    fn removed_active_file_falls_back_to_the_builtin() {
        let event = removed("nord");
        assert_eq!(
            decide(&event, &dir(), Some("nord"), None, None, None),
            WatchDecision::FallbackBuiltin
        );
        // Customizer open on the removed file and clean: the panel
        // keeps its intact draft (a later Save re-creates the file),
        // while the slot falls back.
        assert_eq!(
            decide(
                &event,
                &dir(),
                Some("nord"),
                Some(&view("nord", false)),
                None,
                None
            ),
            WatchDecision::FallbackBuiltin
        );
    }

    #[test]
    fn removed_file_held_by_a_dirty_customizer_conflicts() {
        let event = removed("nord");
        assert_eq!(
            decide(
                &event,
                &dir(),
                Some("nord"),
                Some(&view("nord", true)),
                None,
                None
            ),
            WatchDecision::Conflict
        );
    }

    #[test]
    fn removed_inactive_file_only_rescans() {
        let event = removed("other");
        assert_eq!(
            decide(&event, &dir(), Some("nord"), None, None, None),
            WatchDecision::RescanAndApplyActive
        );
    }

    #[test]
    fn non_theme_and_unreadable_events_are_ignored() {
        let stray = WatchEvent {
            kind: WatchEventKind::Changed,
            path: PathBuf::from("/cfg/themes/notes.txt"),
        };
        assert_eq!(
            decide(
                &stray,
                &dir(),
                Some("nord"),
                Some(&view("nord", true)),
                Some(b"x"),
                None
            ),
            WatchDecision::Ignore
        );
        let bare = WatchEvent {
            kind: WatchEventKind::Removed,
            path: dir().join(".slate-theme.toml"),
        };
        assert_eq!(
            decide(&bare, &dir(), None, None, None, None),
            WatchDecision::Ignore
        );
    }
}
