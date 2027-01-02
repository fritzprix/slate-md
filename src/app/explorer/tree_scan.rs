//! Asynchronous workspace tree scanning and the explorer's loading UI.
//!
//! Opening a large folder (or rescanning after a filesystem mutation)
//! runs [`workspace::scan_tree_cancellable`] on GPUI's background
//! executor instead of blocking the UI thread. Initial folder loads
//! show an animated spinner, live file/folder counts, and a Cancel
//! action inside the explorer pane; in-place rescans keep the existing
//! tree visible and swap it cleanly once the background scan lands.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, Styled, div, px, rgb,
};
use gpui_component::spinner::Spinner;

use super::*;

/// How often the explorer loading UI refreshes its scanned file/folder
/// counters while an initial folder scan is in flight.
pub(crate) const TREE_SCAN_PROGRESS_POLL: Duration = Duration::from_millis(120);

/// State of an in-flight background workspace tree scan.
pub(crate) struct TreeScanState {
    /// Generation id matching [`SlateApp::tree_scan_generation`].
    pub(crate) generation: u64,
    /// Cooperative cancel flag shared with the background worker.
    pub(crate) cancel: Arc<AtomicBool>,
    /// Live counters updated by the background worker as it walks the tree.
    pub(crate) progress: Arc<workspace::ScanProgress>,
    /// `true` for an initial folder load (no tree painted yet — shows
    /// the explorer loading state); `false` for a background rescan
    /// after a file mutation (keeps the existing tree visible).
    pub(crate) is_initial: bool,
    /// The background scan task; dropping it cancels the GPUI task.
    pub(crate) _task: Task<()>,
    /// Periodic UI refresh task while `is_initial` is `true`, dropped
    /// automatically when the scan finishes or is cancelled.
    pub(crate) _progress_task: Option<Task<()>>,
}

/// Format an integer with comma thousands separators (e.g. `12345` -> `"12,345"`).
fn format_thousands(n: usize) -> String {
    let s = n.to_string();
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

/// Format the live progress subtitle shown in the explorer loading UI.
pub(crate) fn format_scan_progress(files: usize, dirs: usize) -> String {
    if files == 0 && dirs == 0 {
        return "Scanning directory…".to_string();
    }
    let f_label = if files == 1 { "file" } else { "files" };
    let d_label = if dirs == 1 { "folder" } else { "folders" };
    format!(
        "{} {f_label} · {} {d_label}",
        format_thousands(files),
        format_thousands(dirs),
    )
}

impl SlateApp {
    /// Point the workspace at `dir`, immediately showing the explorer
    /// header + loading UI while scanning the directory tree on GPUI's
    /// background executor so large folders never freeze the UI.
    pub(crate) fn set_workspace_root(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        self.tree = None;
        self.workspace_root = Some(dir.clone());
        // Issue #63: move the opened folder to the top of the recent
        // list and persist best-effort — a failed save never blocks
        // opening the folder.
        self.recent.record(&dir);
        if let Some(config) = recent::config_dir() {
            let _ = self.recent.save(&config);
        }
        // The root starts expanded; the selection resets to "root" so the
        // header [+ New File] button targets it until another folder is
        // clicked (issue #7).
        self.expanded = HashSet::from([dir.clone()]);
        self.selected_folder = None;
        self.context_menu = None;
        // Issue #66: a pending inline input (new-file, new-folder
        // (issue #124), or rename) targets the old workspace's paths —
        // it cannot survive the switch.
        self.pending_inline_input = None;
        // Issue #126: the search mode's scope and filter target the
        // old workspace's paths too — the filter row, the pruned tree,
        // and the matches section all disappear with the state, and a
        // late scan wake is cancelled by the generation bump.
        self.explorer_search = None;
        self.search_scan_generation += 1;
        self.search_scan_task = None;
        self.start_tree_scan(dir, true, cx);
        // Issue #253 (M1): the workspace set/switch is the session's
        // anchor — persist eagerly (ADR-02).
        self.save_session();
        cx.notify();
    }

    /// Whether an initial folder scan is currently in flight (no tree
    /// has landed yet for the active workspace root).
    pub(crate) fn is_tree_loading(&self) -> bool {
        self.tree.is_none()
            && self
                .tree_scan
                .as_ref()
                .is_some_and(|scan| scan.is_initial)
    }

    /// Whether a background rescan is in flight over an already-loaded
    /// workspace tree.
    pub(crate) fn is_tree_rescanning(&self) -> bool {
        self.tree.is_some()
            && self
                .tree_scan
                .as_ref()
                .is_some_and(|scan| !scan.is_initial)
    }

    /// Cancel any in-flight background tree scan and spawn a new one
    /// for `root` on GPUI's background executor.
    pub(crate) fn start_tree_scan(
        &mut self,
        root: PathBuf,
        is_initial: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(prev) = self.tree_scan.take() {
            prev.cancel.store(true, Ordering::Relaxed);
        }
        self.tree_scan_generation += 1;
        let generation = self.tree_scan_generation;
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(workspace::ScanProgress::default());

        let worker_cancel = Arc::clone(&cancel);
        let worker_progress = Arc::clone(&progress);
        let task = cx.spawn(async move |weak, cx| {
            let scanned = cx
                .background_executor()
                .spawn(async move {
                    workspace::scan_tree_cancellable(&root, &worker_cancel, &worker_progress)
                })
                .await;
            cx.update(|cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.tree_scan_generation != generation {
                        return;
                    }
                    this.tree_scan = None;
                    if let Some(tree) = scanned {
                        this.tree = Some(tree);
                    }
                    cx.notify();
                });
            });
        });

        let progress_task = if is_initial {
            Some(cx.spawn(async move |weak, cx| {
                loop {
                    cx.background_executor()
                        .timer(TREE_SCAN_PROGRESS_POLL)
                        .await;
                    let keep_going = cx.update(|cx| {
                        weak.update(cx, |this, cx| {
                            let active = this
                                .tree_scan
                                .as_ref()
                                .is_some_and(|scan| scan.generation == generation);
                            if active {
                                cx.notify();
                            }
                            active
                        })
                        .unwrap_or(false)
                    });
                    if !keep_going {
                        break;
                    }
                }
            }))
        } else {
            None
        };

        self.tree_scan = Some(TreeScanState {
            generation,
            cancel,
            progress,
            is_initial,
            _task: task,
            _progress_task: progress_task,
        });
    }

    /// Trigger a silent background rescan of the open workspace root,
    /// keeping the current tree visible until the fresh tree lands.
    pub(crate) fn rescan_workspace(&mut self, cx: &mut Context<Self>) {
        if let Some(root) = self.workspace_root.clone() {
            let is_initial = self.tree.is_none();
            self.start_tree_scan(root, is_initial, cx);
        }
    }

    /// Cancel an active workspace scan. For an initial folder load,
    /// returns the explorer to the quiet empty state so the user can
    /// pick another folder without waiting on a huge directory tree.
    pub(crate) fn cancel_tree_scan(&mut self, cx: &mut Context<Self>) {
        let Some(scan) = self.tree_scan.take() else {
            return;
        };
        scan.cancel.store(true, Ordering::Relaxed);
        self.tree_scan_generation += 1;
        if scan.is_initial {
            self.workspace_root = None;
            self.tree = None;
            self.expanded.clear();
            self.selected_folder = None;
            self.save_session();
        }
        cx.notify();
    }

    /// Quiet loading state rendered inside the explorer pane while an
    /// initial folder scan is running on the background executor:
    /// animated spinner, status label, live scanned item count, and a
    /// link-style Cancel action.
    pub(crate) fn explorer_loading(&self) -> AnyElement {
        let c = self.theme_colors;
        let entity = self.entity.clone();
        let (files, dirs) = self
            .tree_scan
            .as_ref()
            .map(|scan| scan.progress.snapshot())
            .unwrap_or((0, 0));
        let subtitle = format_scan_progress(files, dirs);
        div()
            .id("explorer-loading")
            .debug_selector(|| "explorer-loading".to_string())
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .px_3()
            .py_4()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(Spinner::new().small().color(rgb(c.accent).into()))
                    .child(div().text_color(rgb(c.ink)).child("Loading folder…")),
            )
            .child(
                div()
                    .id("explorer-loading-progress")
                    .debug_selector(|| "explorer-loading-progress".to_string())
                    .text_xs()
                    .text_color(rgb(c.muted))
                    .child(subtitle),
            )
            .child(
                div()
                    .id("explorer-loading-cancel")
                    .debug_selector(|| "explorer-loading-cancel".to_string())
                    .mt(px(4.))
                    .text_xs()
                    .text_color(rgb(c.accent))
                    .underline()
                    .cursor_pointer()
                    .child("Cancel")
                    .on_click(move |_, _window, cx| {
                        entity.update(cx, |this, cx| this.cancel_tree_scan(cx));
                    }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::format_scan_progress;

    #[test]
    fn format_scan_progress_handles_zero_singular_and_thousands() {
        assert_eq!(format_scan_progress(0, 0), "Scanning directory…");
        assert_eq!(format_scan_progress(1, 1), "1 file · 1 folder");
        assert_eq!(format_scan_progress(1234, 56), "1,234 files · 56 folders");
        assert_eq!(
            format_scan_progress(1_000_000, 10_500),
            "1,000,000 files · 10,500 folders"
        );
    }
}
