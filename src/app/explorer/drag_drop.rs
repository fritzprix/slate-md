//! Internal drag-and-drop for the explorer: the cursor-following
//! [`InternalDragPreview`], the drag payload label, and the
//! external-drop / internal-move handlers on `SlateApp`. Moved verbatim
//! from the `explorer` module root (issue #229, move-only split).

use super::*;

impl SlateApp {
    /// Issue #115: an external drag hovers a drop target — a
    /// [`Self::folder_row`] folder, or the [`Self::explorer_header`]
    /// (= the workspace root). Issue #116: internal drags reach this
    /// through the same path — `on_drag` initiation arms `active_drag`
    /// exactly like a platform drag, so the G2-gated hover listeners
    /// fire identically for both. Highlights the target and — when it is
    /// a collapsed folder — arms the [`EXTERNAL_DROP_EXPAND_DWELL`]
    /// auto-expand wake. Re-hovering the same target is a no-op (the
    /// timer is not restarted); moving to a different target replaces
    /// both the highlight and the pending wake (assigning
    /// [`SlateApp::drop_hover_task`] drops the old task — the
    /// `toast_task` cancellation pattern, issue #114).
    pub(crate) fn begin_external_drag_hover(&mut self, target: PathBuf, cx: &mut Context<Self>) {
        if self.drop_hover.as_ref() == Some(&target) {
            return;
        }
        self.drop_hover = Some(target.clone());
        self.drop_hover_task = None;
        if !self.expanded.contains(&target) {
            self.drop_hover_task = Some(cx.spawn(async move |weak, cx| {
                cx.background_executor()
                    .timer(EXTERNAL_DROP_EXPAND_DWELL)
                    .await;
                cx.update(|cx| {
                    let _ = weak.update(cx, |this, cx| {
                        // Expand only while this target is still the
                        // hover target when the dwell elapses.
                        if let Some(target) = this.drop_hover.clone() {
                            if !this.expanded.contains(&target) {
                                this.expanded.insert(target);
                                cx.notify();
                            }
                        }
                    });
                });
            }));
        }
        cx.notify();
    }

    /// Issue #115 / gatekeeper G3 (PR #121): an active drag moved off a
    /// drop target onto a rejected explorer area — a [`Self::file_row`]
    /// or the empty space around the tree — while staying inside the
    /// window. gpui keeps `active_drag` armed for the whole drag, so the
    /// render-time sweep in `SlateApp::render` never fires; the stale
    /// highlight and its pending auto-expand wake are cleared here
    /// instead. A no-op (no `notify`) when nothing is hovered.
    pub(crate) fn clear_external_drag_hover(&mut self, cx: &mut Context<Self>) {
        if self.drop_hover.is_none() && self.drop_hover_task.is_none() {
            return;
        }
        self.drop_hover = None;
        // Dropping the task cancels the pending expansion (the
        // `toast_task` pattern).
        self.drop_hover_task = None;
        cx.notify();
    }

    /// Issue #115: an external drag dropped `sources` onto the explorer
    /// target `target` (a [`Self::folder_row`] folder, or the workspace
    /// root from the [`Self::explorer_header`]). Copies through the pure
    /// [`fs_ops`] helper, rescans the tree in place — the expansion
    /// state and the selected folder survive, unlike
    /// [`Self::set_workspace_root`], which resets both — and reports the
    /// outcome through the shared toast (issue #114).
    pub(crate) fn copy_external_paths(
        &mut self,
        target: PathBuf,
        sources: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        // The drag is over: clear the highlight and its pending wake.
        self.drop_hover = None;
        self.drop_hover_task = None;
        let summary = fs_ops::copy_into_target(&target, &sources);
        if let Some(root) = self.workspace_root.clone() {
            self.tree = Some(workspace::scan_tree(&root));
        }
        self.show_toast(fs_ops::summary_toast(&summary), cx);
    }

    /// Issue #116: an internal drag dropped the tree item `source` (a
    /// [`Self::file_row`] or [`Self::folder_row`] payload) onto the
    /// explorer target `target` — a folder row's folder, or the
    /// workspace root from the [`Self::explorer_header`]. Moves through
    /// the pure [`fs_ops`] helper and rescans the tree in place — the
    /// expansion state and the selected folder survive, exactly like
    /// [`Self::copy_external_paths`]. The open document follows the
    /// move: when it *is* the moved file or lives inside the moved
    /// folder, its path is remapped while the buffer and `saved_text`
    /// stay untouched, so the dirty state rides along and the document
    /// bar and open-row highlight re-derive from the new path on the
    /// next render. A same-parent drop is a silent no-op; blocked moves
    /// (clash, self/descendant) and rename failures leave the disk
    /// untouched and report through the shared toast (issue #114).
    pub(crate) fn move_internal_item(
        &mut self,
        source: PathBuf,
        target: PathBuf,
        cx: &mut Context<Self>,
    ) {
        // The drag is over: clear the highlight and its pending wake.
        self.drop_hover = None;
        self.drop_hover_task = None;
        match fs_ops::move_into_target(&source, &target) {
            // A same-parent drop: no error, no toast, nothing rescanned.
            fs_ops::MoveOutcome::Noop => {}
            fs_ops::MoveOutcome::Blocked(block) => {
                self.show_toast(fs_ops::move_block_toast(&block, &source), cx);
            }
            fs_ops::MoveOutcome::Failed => {
                self.show_toast(fs_ops::move_failed_toast(&source), cx);
            }
            fs_ops::MoveOutcome::Moved(new_path) => {
                // Keep the open document open at its new path — the
                // moved file itself, or a file inside the moved folder.
                // Textual prefix matching is the invariant the whole
                // flow keeps: tree rows, the payload, and `doc.path`
                // all derive from the same workspace root.
                if let Some(doc) = self.document.as_mut() {
                    if doc.path == source {
                        doc.path = new_path.clone();
                    } else if let Ok(rest) = doc.path.strip_prefix(&source) {
                        doc.path = new_path.join(rest);
                    }
                }
                // Rescan in place — the expansion state and the selected
                // folder survive (the `copy_external_paths` pattern).
                if let Some(root) = self.workspace_root.clone() {
                    self.tree = Some(workspace::scan_tree(&root));
                }
                self.show_toast(fs_ops::move_toast(&source, &target), cx);
            }
        }
        let image_base_dir = self
            .document
            .as_ref()
            .and_then(|doc| doc.path.parent().map(Path::to_path_buf));
        self.preview_view.update(cx, |pv, _| {
            pv.base_dir = image_base_dir;
        });
        cx.notify();
    }
}

/// Issue #116: the leaf name of an internal drag payload — the label
/// [`InternalDragPreview`] paints at the cursor.
pub(super) fn drag_payload_label(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// Issue #116: the view gpui renders at the cursor while an internal
/// explorer drag is in flight — the dragged item's name on an accent
/// chip, the same colors the drop-target highlight uses, so source and
/// target read as one drag language. Created by the rows' `on_drag`
/// constructors from the `PathBuf` payload.
pub(crate) struct InternalDragPreview {
    pub(super) label: String,
}

impl Render for InternalDragPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("internal-drag-preview")
            .px_2()
            .py(px(2.))
            .rounded_sm()
            .bg(cx.theme().accent)
            .text_color(rgb(OPEN_ROW_TEXT_ON_DARK))
            .text_sm()
            .child(self.label.clone())
    }
}
