use gpui::{
    div, px, rgb, AnyElement,
    InteractiveElement, IntoElement, ParentElement, Styled, Window,
};
use super::*;

/// Issue #123: the unified context menu's five entries — decision #7
/// adds Rename as the fifth entry, superseding decision #1's
/// four-entry set. Each entry dispatches to its flow: `New File` to
/// the existing [`SlateApp::prompt_new_file_in`], `Rename` to the
/// in-row inline input, and `New Folder`/`Delete`/`Search` to the
/// dispatch hooks issues #124–#126 own. Issue #125 implements the
/// `Delete` flow here (design §5.3, decisions #4/#6/#8): a file moves
/// to the OS trash immediately with the 5s undo toast; a folder raises
/// the confirm modal and moves to the trash on confirm.
pub(crate) const MENU_NEW_FILE: &str = "New File";
pub(crate) const MENU_NEW_FOLDER: &str = "New Folder";
pub(crate) const MENU_RENAME: &str = "Rename";
pub(crate) const MENU_DELETE: &str = "Delete";
pub(crate) const MENU_SEARCH: &str = "Search";

/// Issue #66: the inline new-file input's placeholder — the default
/// name the old OS new-path dialog suggested.
pub(crate) const NEW_FILE_PLACEHOLDER: &str = "untitled.md";

/// Issue #124: the inline new-folder input's placeholder — the default
/// name the input suggests (design §5.2, decision #3). Sourced from
/// [`fs_ops::NEW_FOLDER_DEFAULT_NAME`] so the placeholder and the
/// commit-time default can never drift apart.
pub(crate) const NEW_FOLDER_PLACEHOLDER: &str = fs_ops::NEW_FOLDER_DEFAULT_NAME;

/// Issue #123: what the right-click context menu was opened on. The
/// entries scope to the target (design §5.1): creation and search
/// act on a folder (a file row scopes to its parent), rename and
/// delete act on the clicked item itself; on empty tree space or the
/// explorer header the target is the workspace root and Rename +
/// Delete render greyed/disabled (the single exception class of the
/// unified menu).
#[derive(Clone)]
pub(crate) enum ContextMenuTarget {
    /// A folder row — the menu scopes to the folder.
    Folder(PathBuf),
    /// A file row (Markdown or a greyed non-Markdown row, issue
    /// #114) — creation and search scope to the file's parent folder;
    /// rename and delete act on the file.
    File(PathBuf),
    /// Empty tree space or the explorer header — creation and search
    /// scope to the workspace root; Rename and Delete are disabled.
    Empty,
}

impl ContextMenuTarget {
    /// The folder the New File / New Folder / Search entries act on:
    /// the target folder for a folder row, the file's parent for a
    /// file row, the workspace root for empty space / header. `None`
    /// when no workspace is open.
    fn creation_folder(&self, root: Option<&PathBuf>) -> Option<PathBuf> {
        match self {
            Self::Folder(dir) => Some(dir.clone()),
            Self::File(path) => path.parent().map(|p| p.to_path_buf()),
            Self::Empty => root.cloned(),
        }
    }

    /// Whether Rename and Delete act on a concrete item — `false` on
    /// empty space / header, where both entries grey out (design
    /// §5.1, decision #7).
    fn has_item(&self) -> bool {
        !matches!(self, Self::Empty)
    }
}

/// Issue #123: the unified right-click context menu (extends the
/// issue-#7 folder menu): the target it was opened on and the cursor
/// anchor. `main.rs`-bound Escape dismisses it (the `CancelMenu`
/// binding), like the folder menu it replaces.
#[derive(Clone)]
pub(crate) struct ContextMenu {
    pub(crate) target: ContextMenuTarget,
    pub(crate) at: Point<Pixels>,
}

/// Issue #123: the five menu entries, each dispatching to its flow.
/// Private to this module — the overlay maps them to their handlers.
#[derive(Clone, Copy)]
enum ContextMenuAction {
    NewFile,
    NewFolder,
    Rename,
    Delete,
    Search,
}

/// Issue #123: what a pending inline explorer input does. The
/// explorer holds a single active input at a time (issue #66's
/// guard): a new-file or new-folder prompt renders its input row
/// under the target folder, an in-row rename replaces its target
/// row's label.
#[derive(Clone)]
pub(crate) enum InlineInputKind {
    /// Create a new file in this folder (issue #66): Enter creates
    /// and opens `folder/<name>`, appending `.md` when the name has
    /// no extension ([`resolve_new_file_name`]).
    NewFile { folder: PathBuf },
    /// Create a new folder inside this folder (issue #124): Enter
    /// creates and selects `folder/<name>`, where the name resolves
    /// through [`fs_ops::resolve_new_folder_name`] — empty input
    /// defaults to `untitled folder` and a sibling collision takes a
    /// " 2"-style suffix. Escape or blur cancels.
    NewFolder { folder: PathBuf },
    /// Rename this file or folder in place (issue #123): the text is
    /// pre-filled with the current name (pre-selected); Enter
    /// commits through [`SlateApp::commit_rename`].
    Rename { path: PathBuf },
}

/// Issue #123 (generalizes issue #66's `PendingNewFile`): the single
/// active inline input in the explorer — its kind and its single-line
/// input state. Issue #66's emitter-identity guard keeps a superseded
/// input's late Enter/Blur events from touching the fresh one;
/// Escape cancels the input before any other overlay (the
/// `on_cancel_menu` order).
pub(crate) struct PendingInlineInput {
    pub(crate) kind: InlineInputKind,
    pub(crate) input: Entity<InputState>,
}

/// Issue #66: resolve the inline input's text to a file name. Pure and
/// unit-tested (`app::tests`): whitespace-only input cancels (`None`);
/// a name without an extension gets `.md` appended; path separators
/// are kept — [`SlateApp::finish_new_file`] creates the intermediate
/// folders.
pub(crate) fn resolve_new_file_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if Path::new(trimmed).extension().is_none() {
        Some(format!("{trimmed}.md"))
    } else {
        Some(trimmed.to_string())
    }
}

/// Issue #125: the in-app undo buffer for the most recent file delete
/// (design §5.3, decisions #4/#6). Held by [`SlateApp::delete_undo`]
/// for the undo toast's 5s window; expiry or replacement drops it and
/// the OS trash becomes the only recovery path.
pub(crate) struct DeleteUndo {
    /// The deleted file's path — the undo writes the buffer back here.
    pub(crate) path: PathBuf,
    /// The file's raw bytes at delete time. `Vec<u8>` rather than
    /// `String` so non-Markdown/binary files restore losslessly (the
    /// issue's scope: the editor opens Markdown only, the delete flow
    /// serves every file row).
    pub(crate) bytes: Vec<u8>,
    /// When the deleted file was the open document (decision #8): the
    /// text pair the undo reopens the document with. `None` for a
    /// file that was not open.
    pub(crate) document: Option<DeletedDocument>,
}

/// Issue #125 (decision #8): the open-document capture taken at delete
/// time — the restore reopens the document with its content, and the
/// dirty flag derives from the pair (`saved_text != live_text`), so
/// unsaved edits survive the delete/undo round trip.
pub(crate) struct DeletedDocument {
    /// The document's saved text (as of the last open or save).
    pub(crate) saved_text: String,
    /// The editor buffer's live text at delete time, unsaved edits
    /// included — folded from any open inline block edit first.
    pub(crate) live_text: String,
}

/// Issue #125: the folder-delete confirm prompt (design §5.3, decision
/// #4) — held by [`SlateApp::pending_folder_delete`] while the modal
/// is open; `Cancel`/Escape dismiss it without deleting, the red
/// `Delete` button runs [`SlateApp::confirm_folder_delete`]. No undo
/// exists for a folder once confirmed (the issue's scope).
pub(crate) struct FolderDeletePrompt {
    /// The folder to move to the OS trash once confirmed.
    pub(crate) path: PathBuf,
    /// The folder's display name for the modal title.
    pub(crate) name: String,
    /// The recursive visible-file count for the modal body copy
    /// ([`crate::fs_ops::count_files_recursive`]).
    pub(crate) file_count: usize,
}

impl SlateApp {
    pub(crate) fn on_new_file(&mut self, _: &NewFile, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt_new_file(window, cx);
    }

    /// Click a folder row: toggle its expansion and make it the header
    /// [+ New File] target (issue #7, decision #11).
    pub(crate) fn toggle_folder(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        self.selected_folder = Some(dir.clone());
        if !self.expanded.insert(dir.clone()) {
            self.expanded.remove(&dir);
        }
        // Issue #254 (M2, REQ-004): the expansion set is session
        // state — persist eagerly on expand/collapse (ADR-02).
        self.save_session();
        cx.notify();
    }

    /// Issue #123: right-click on an explorer target — a folder row,
    /// a file row, empty tree space, or the explorer header — anchors
    /// the unified context menu at the cursor (replaces the issue-#7
    /// folder-only menu; `main.rs`-bound Escape dismisses it).
    pub(crate) fn open_context_menu(
        &mut self,
        target: ContextMenuTarget,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        // Issue #134: the PDF export popover closes when another menu
        // opens — the menus are mutually exclusive.
        self.close_pdf_menu(cx);
        self.context_menu = Some(ContextMenu { target, at });
        cx.notify();
    }

    pub(crate) fn close_context_menu(&mut self, cx: &mut Context<Self>) {
        if self.context_menu.take().is_some() {
            cx.notify();
        }
    }

    /// ⌘N: create into the workspace root; the folder-specific entry
    /// points share [`Self::prompt_new_file_in`] (issue #7).
    pub(crate) fn prompt_new_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The empty state points at ⌘N once a folder is open; without a
        // workspace there is no place to create the file yet.
        let Some(root) = self.workspace_root.clone() else {
            return;
        };
        self.prompt_new_file_in(root, window, cx);
    }

    /// Issue #123: the shared Enter/Blur subscription for the single
    /// active inline input (issue #66's mechanism, generalized). Every
    /// event is guarded by emitter identity — reopening the input (or
    /// committing one) drops the previous entity, and its late `Blur`
    /// must not cancel the freshly opened input. Enter dispatches on
    /// the pending kind: new-file creation, new-folder creation
    /// (issue #124), or the in-row rename commit.
    fn subscribe_inline_input(
        &mut self,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe_in(
            input,
            window,
            |this, emitter, ev: &InputEvent, window, cx| {
                if this.pending_inline_input.as_ref().map(|p| &p.input) != Some(&emitter) {
                    return;
                }
                match ev {
                    InputEvent::PressEnter { .. } => {
                        let renaming = matches!(
                            this.pending_inline_input.as_ref().map(|p| &p.kind),
                            Some(InlineInputKind::Rename { .. })
                        );
                        let new_folder = !renaming
                            && matches!(
                                this.pending_inline_input.as_ref().map(|p| &p.kind),
                                Some(InlineInputKind::NewFolder { .. })
                            );
                        if renaming {
                            this.commit_rename(cx);
                        } else if new_folder {
                            this.commit_new_folder(cx);
                        } else {
                            this.commit_new_file(window, cx);
                        }
                    }
                    InputEvent::Blur => {
                        this.cancel_inline_input(cx);
                    }
                    _ => {}
                }
            },
        )
        .detach();
    }

    /// Create-file entry points (issue #7, decision #11, option C;
    /// issue #123 routes the context menu's New File entry here): the
    /// header button targets the selected folder (root when none), the
    /// context menu targets the clicked target's folder, and ⌘N
    /// targets the root. Issue #66 replaced the OS new-path dialog with
    /// an inline input row in the explorer (VS Code style): the target
    /// folder expands, a fresh single-line input appears under its row
    /// (top of the tree for the root) and takes focus; Enter creates
    /// and opens the file, Escape or blur cancels.
    pub(crate) fn prompt_new_file_in(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.close_context_menu(cx);
        // The input row sits under the target folder's row, so the
        // folder must be on screen (issue #66).
        self.expanded.insert(dir.clone());
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(NEW_FILE_PLACEHOLDER));
        self.subscribe_inline_input(&input, window, cx);
        // Focus mirrors the inline block editor's pattern (issue #10):
        // the state's focus handle is live before the row renders, and
        // the notify below puts the row on screen.
        input.update(cx, |state, state_cx| state.focus(window, state_cx));
        self.pending_inline_input = Some(PendingInlineInput {
            kind: InlineInputKind::NewFile { folder: dir },
            input,
        });
        cx.notify();
    }

    /// Issue #66: Enter on the inline input — trim the text, cancel on
    /// empty, append `.md` when the name has no extension, and create
    /// and open `target/name` through [`Self::finish_new_file`] (which
    /// creates intermediate folders for names containing `/`). The
    /// input closes either way.
    pub(crate) fn commit_new_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pending) = self.pending_inline_input.take() else {
            return;
        };
        let InlineInputKind::NewFile { folder } = pending.kind else {
            // Defensive: the subscription dispatches on the pending
            // kind, so this arm never fires in practice.
            return;
        };
        let raw = pending.input.read(cx).value().to_string();
        let Some(file_name) = resolve_new_file_name(&raw) else {
            // Empty (or whitespace-only) input cancels: no file, and
            // the row is gone with the pending state.
            cx.notify();
            return;
        };
        let path = folder.join(file_name);
        cx.notify();
        self.finish_new_file(path, window, cx);
    }

    /// Issue #66/#123: close the inline input without committing
    /// (Escape, blur, or a superseding prompt). Returns whether an
    /// input was open, so `on_cancel_menu` stops there.
    pub(crate) fn cancel_inline_input(&mut self, cx: &mut Context<Self>) -> bool {
        if self.pending_inline_input.take().is_some() {
            cx.notify();
            true
        } else {
            false
        }
    }

    /// Issue #123: start the inline rename for `path` — its row's
    /// label becomes a focused single-line input pre-filled with the
    /// current name (pre-selected, design §5.1). A superseded input
    /// is replaced; the #66 emitter-identity guard keeps the old
    /// input's late events from cancelling the new one.
    pub(crate) fn begin_rename(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_context_menu(cx);
        let current = display_name_of(&path);
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |state, state_cx| {
            state.set_value(current.clone(), window, state_cx);
            state.select_all(window, state_cx);
        });
        self.subscribe_inline_input(&input, window, cx);
        input.update(cx, |state, state_cx| state.focus(window, state_cx));
        self.pending_inline_input = Some(PendingInlineInput {
            kind: InlineInputKind::Rename { path },
            input,
        });
        cx.notify();
    }

    /// Issue #123: Enter on the inline rename input — the commit goes
    /// through the pure [`fs_ops::check_rename_name`] classification:
    /// empty/whitespace/unchanged cancels silently (the input
    /// closes), an invalid name (path separators, `.`/`..`) is
    /// rejected (the input stays open for correction), and a sibling
    /// collision keeps the input open with the shared `"name already
    /// exists"` toast (the design §5.1 adopted default — no overwrite,
    /// no auto-rename). A committed rename refreshes the tree and
    /// re-points the open document, `expanded`, and `selected_folder`
    /// at the new path — the #116 `move_internal_item` contract.
    pub(crate) fn commit_rename(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.pending_inline_input.as_ref() else {
            return;
        };
        let InlineInputKind::Rename { path } = pending.kind.clone() else {
            return;
        };
        let raw = pending.input.read(cx).value().to_string();
        let current_name = display_name_of(&path);
        match fs_ops::check_rename_name(&current_name, &raw) {
            fs_ops::RenameCheck::Cancel => {
                self.pending_inline_input = None;
                cx.notify();
            }
            fs_ops::RenameCheck::Invalid => {
                // The input stays open for correction; the name on
                // screen is visibly invalid and the issue defines no
                // toast for this rejection.
            }
            fs_ops::RenameCheck::Commit(new_name) => {
                // A sibling that already holds the name blocks the
                // commit and keeps the input open (design §5.1).
                let clashes = path
                    .parent()
                    .is_some_and(|parent| parent.join(&new_name).symlink_metadata().is_ok());
                if clashes {
                    self.show_toast(TOAST_NAME_EXISTS, cx);
                    return;
                }
                match fs_ops::rename_in_parent(&path, &new_name) {
                    Ok(new_path) => {
                        self.pending_inline_input = None;
                        self.finish_rename(&path, &new_path);
                        let image_base_dir = self
                            .document
                            .as_ref()
                            .and_then(|doc| doc.path.parent().map(Path::to_path_buf));
                        self.preview_view.update(cx, |pv, _| {
                            pv.base_dir = image_base_dir;
                        });
                        cx.notify();
                    }
                    Err(_) => {
                        // The rename failed (permissions, a vanished
                        // source): keep the input open like the
                        // collision case; the issue defines no copy
                        // for this failure.
                    }
                }
            }
        }
    }

    /// Issue #123: after a successful rename — refresh the tree and
    /// re-point every textual reference at the new path: the open
    /// document (the renamed file itself, or a document inside the
    /// renamed folder — the #116 `move_internal_item` contract), the
    /// `expanded` set, and `selected_folder`. Paths stay textual and
    /// in the caller's form: [`fs_ops::rename_in_parent`] builds the
    /// new path from the given parent, so no platform form drifts in
    /// (the #122 Windows rule).
    fn finish_rename(&mut self, old: &Path, new: &Path) {
        if let Some(doc) = self.document.as_mut() {
            if doc.path == old {
                doc.path = new.to_path_buf();
            } else if let Ok(rest) = doc.path.strip_prefix(old) {
                doc.path = new.join(rest);
            }
        }
        // `expanded` is a HashSet (no `iter_mut`): collect the
        // re-pointed entries first, then swap them in.
        let renames: Vec<(PathBuf, PathBuf)> = self
            .expanded
            .iter()
            .filter_map(|entry| {
                if entry == old {
                    Some((entry.clone(), new.to_path_buf()))
                } else {
                    entry.strip_prefix(old).ok().map(|rest| (entry.clone(), new.join(rest)))
                }
            })
            .collect();
        for (entry, replacement) in renames {
            self.expanded.remove(&entry);
            self.expanded.insert(replacement);
        }
        // Review G1 (PR #127): `selected_folder` re-points like
        // `document.path` and the `expanded` entries — an exact hit
        // takes the new path, and a *descendant* (a nested folder
        // selected while an ancestor is renamed, or the parent folder
        // of an open file inside it) is re-rooted via `strip_prefix`,
        // so the header [+ New File] button never targets a stale
        // pre-rename path.
        let remapped_selection = self.selected_folder.as_ref().and_then(|sel| {
            if sel == old {
                Some(new.to_path_buf())
            } else {
                sel.strip_prefix(old).ok().map(|rest| new.join(rest))
            }
        });
        if let Some(path) = remapped_selection {
            self.selected_folder = Some(path);
        }
        if let Some(root) = self.workspace_root.clone() {
            self.tree = Some(workspace::scan_tree(&root));
        }
    }

    /// Issue #124: the New Folder entry — the target folder expands
    /// and a focused single-line input renders under its row
    /// (placeholder `untitled folder`, design §5.2 decision #3):
    /// Enter creates the folder and selects it, Escape or blur
    /// cancels. Mirrors [`Self::prompt_new_file_in`]; the single
    /// pending-input guard (issue #66) means a superseded prompt is
    /// replaced cleanly — the emitter-identity subscription ignores
    /// the old input's late events.
    pub(crate) fn prompt_new_folder_in(
        &mut self,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_context_menu(cx);
        // The input row sits under the target folder's row, so the
        // folder must be on screen (issue #66's pattern).
        self.expanded.insert(dir.clone());
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(NEW_FOLDER_PLACEHOLDER));
        self.subscribe_inline_input(&input, window, cx);
        input.update(cx, |state, state_cx| state.focus(window, state_cx));
        self.pending_inline_input = Some(PendingInlineInput {
            kind: InlineInputKind::NewFolder { folder: dir },
            input,
        });
        cx.notify();
    }

    /// Issue #124: Enter on the inline new-folder input — resolve the
    /// text through the pure [`fs_ops::resolve_new_folder_name`]
    /// (empty input defaults to `untitled folder`; a sibling collision
    /// takes a " 2"-style suffix), create the folder inside the target
    /// directory, refresh the tree, keep the parent expanded, and
    /// select the new folder. The input closes either way; a failed
    /// `create_dir` (permissions, a same-named sibling file) leaves
    /// the disk untouched, mirroring [`Self::finish_new_file`]'s quiet
    /// error style. Separator names never reach `create_dir`:
    /// [`fs_ops::resolve_new_folder_name`] already rejects them to the
    /// default name (review G1), so the joined path always lands
    /// inside the target folder.
    pub(crate) fn commit_new_folder(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.pending_inline_input.take() else {
            return;
        };
        let InlineInputKind::NewFolder { folder } = pending.kind else {
            // Defensive: the subscription dispatches on the pending
            // kind, so this arm never fires in practice.
            return;
        };
        let raw = pending.input.read(cx).value().to_string();
        let existing = sibling_names(&folder);
        let name = fs_ops::resolve_new_folder_name(&raw, &existing);
        let path = folder.join(&name);
        if std::fs::create_dir(&path).is_err() {
            cx.notify();
            return;
        }
        // Post-create (issue #124): the parent stays expanded and the
        // new folder itself becomes the selection — the header
        // [+ New File] button then targets it (the counterpart of
        // `finish_new_file` selecting the new file's parent).
        self.expanded.insert(folder.clone());
        self.selected_folder = Some(path);
        if let Some(root) = self.workspace_root.clone() {
            self.tree = Some(workspace::scan_tree(&root));
        }
        cx.notify();
    }

    /// Issue #125: the Delete entry's target (design §5.3, decision
    /// #4) — a file deletes immediately to the OS trash with the 5s
    /// undo toast; a folder raises the confirm modal (no undo after
    /// confirm). The context menu has already closed before this
    /// dispatch (the entry's `on_click` closes it first).
    pub(crate) fn delete_item(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if path.is_dir() {
            self.prompt_folder_delete(&path, cx);
        } else {
            self.delete_file(&path, window, cx);
        }
    }

    /// Issue #125: raise the folder-delete confirm modal with the
    /// recursive visible-file count ([`crate::fs_ops::count_files_recursive`])
    /// for the design §5.3 copy. `Cancel`/Escape dismiss without
    /// deleting; the red `Delete` button runs
    /// [`Self::confirm_folder_delete`].
    fn prompt_folder_delete(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.pending_folder_delete = Some(FolderDeletePrompt {
            path: path.to_path_buf(),
            name: display_name_of(path),
            file_count: fs_ops::count_files_recursive(path),
        });
        cx.notify();
    }

    /// Issue #125: the modal's `Cancel` button — dismiss without
    /// deleting. Escape routes through `on_cancel_menu` (issue #125's
    /// addition there) and takes the same path.
    pub(crate) fn cancel_folder_delete(&mut self, cx: &mut Context<Self>) {
        if self.pending_folder_delete.take().is_some() {
            cx.notify();
        }
    }

    /// Issue #125: the modal's red `Delete` button — move the folder
    /// to the OS trash (decision #6; a failed move is silent like this
    /// module's other filesystem failures), close the open document
    /// when it lived inside the folder (decision #8), prune the
    /// `expanded`/`selected_folder` bookkeeping under the vanished
    /// path, and rescan the tree. No undo exists for a folder.
    pub(crate) fn confirm_folder_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.pending_folder_delete.take() else {
            return;
        };
        if trash::delete(&prompt.path).is_err() {
            // The prompt is already spent: notify so the dismissed
            // confirm modal leaves the screen immediately instead of
            // lingering until an unrelated event redraws (the
            // `undo_delete` error-path pattern).
            cx.notify();
            return;
        }
        // Decision #8's folder branch: an open document inside the
        // deleted folder closes with it — `close_document` folds any
        // open inline block edit first.
        let doc_inside = self
            .document
            .as_ref()
            .is_some_and(|doc| doc.path.starts_with(&prompt.path));
        if doc_inside {
            self.close_document(window, cx);
        }
        // `expanded` entries and the selection must not point at
        // vanished paths (`Path::starts_with` covers the exact hit).
        self.expanded
            .retain(|entry| !entry.starts_with(&prompt.path));
        let selection_gone = self
            .selected_folder
            .as_ref()
            .is_some_and(|sel| sel.starts_with(&prompt.path));
        if selection_gone {
            self.selected_folder = None;
        }
        if let Some(root) = self.workspace_root.clone() {
            self.tree = Some(workspace::scan_tree(&root));
        }
        cx.notify();
    }

    /// Issue #125: the file-delete flow (design §5.3, decisions #4/#6/
    /// #8) — no confirmation: buffer the raw bytes, capture the open
    /// document when the deleted file is it, move the file to the OS
    /// trash, close the captured document, and show the dark 5s undo
    /// toast. Every early return leaves the shell untouched (the
    /// module's quiet-failure style): a file that cannot be read is
    /// never buffered, and a failed trash keeps the document open.
    fn delete_file(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(_) => return,
        };
        // Decision #8: when the deleted file is the open document,
        // capture the saved text and the live buffer. An open inline
        // block edit folds into the buffer first so the capture is the
        // post-fold text (`close_document` would fold it too — this
        // makes the capture explicit and keeps the failure ordering
        // below clean).
        let was_open = self.document.as_ref().is_some_and(|doc| doc.path == path);
        if was_open {
            self.commit_block_edit(window, cx);
        }
        let document = if was_open {
            self.document.as_ref().map(|doc| DeletedDocument {
                saved_text: doc.saved_text.clone(),
                live_text: self.editor_text(cx),
            })
        } else {
            None
        };
        // Decision #6: the OS trash is the removal destination. A
        // failed move is silent — and nothing was mutated yet, so the
        // document stays open and no buffer is installed.
        if trash::delete(path).is_err() {
            return;
        }
        if was_open {
            self.close_document(window, cx);
        }
        if let Some(root) = self.workspace_root.clone() {
            self.tree = Some(workspace::scan_tree(&root));
        }
        let name = display_name_of(path);
        self.show_undo_toast(
            format!("\"{name}\" deleted"),
            DeleteUndo {
                path: path.to_path_buf(),
                bytes,
                document,
            },
            cx,
        );
    }

    /// Issue #125: the undo toast's `Undo` action (decisions #4/#6/#8)
    /// — write the buffered bytes back to the deleted path, spend the
    /// toast, rescan the tree, and when the deleted file was the open
    /// document reopen it: with no document open the restore rebuilds
    /// it directly from the preserved text pair (unsaved edits
    /// included — the dirty flag derives from the pair); when another
    /// document is open in the meantime the reopen routes through
    /// [`Self::request_open_file`] so its dirty check keeps the user's
    /// place (the issue's safe-routing rule).
    pub(crate) fn undo_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(undo) = self.delete_undo.take() else {
            return;
        };
        // The toast (and its pending dismiss wake) is spent.
        self.toast = None;
        self.toast_task = None;
        if std::fs::write(&undo.path, &undo.bytes).is_err() {
            cx.notify();
            return;
        }
        let path = undo.path;
        if let Some(document) = undo.document {
            if self.document.is_none() {
                self.restore_document(path, document, window, cx);
            } else {
                self.request_open_file(path, window, cx);
            }
        }
        if let Some(root) = self.workspace_root.clone() {
            self.tree = Some(workspace::scan_tree(&root));
        }
        cx.notify();
    }

    /// Issue #125 (decision #8): rebuild the open document from the
    /// preserved text pair after an undo — the same bookkeeping
    /// `open_file` performs (the #12 zoom dismissal, the #7 selected
    /// folder, the #64 stale fragment, the #58/#71 preview refresh),
    /// with the preserved text instead of a disk read: the document's
    /// saved text is the pre-delete saved text and the editor gets the
    /// live buffer, so the dirty flag derives from the pair and unsaved
    /// edits survive the round trip.
    fn restore_document(
        &mut self,
        path: PathBuf,
        document: DeletedDocument,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Mirror `open_file`'s #64 rule: a queued fragment aimed at
        // another target cannot fire on this document.
        let stale_fragment = self
            .pending_fragment
            .as_ref()
            .is_some_and(|(queued, _)| *queued != path);
        if stale_fragment {
            self.pending_fragment = None;
        }
        self.zoom_viewer = None;
        // The `filter` form (the `rename_in_parent` idiom) — a parent
        // that exists but carries an empty name is not a target.
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            self.selected_folder = Some(parent.to_path_buf());
        }
        let image_base_dir = path.parent().map(Path::to_path_buf);
        self.document = Some(Document::open(path, document.saved_text));
        self.editor_state.update(cx, |state, state_cx| {
            state.set_value(document.live_text, window, state_cx);
        });
        self.preview_view.update(cx, |pv, cx| {
            pv.last_edit_at = None;
            pv.parse_now = true;
            pv.base_dir = image_base_dir;
            cx.notify();
        });
    }

    pub(crate) fn finish_new_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() && !parent.exists() {
                if std::fs::create_dir_all(parent).is_err() {
                    return;
                }
            }
        }
        if !path.exists() && std::fs::write(&path, "").is_err() {
            return;
        }
        // Keep the new file's folder visible and selected (issue #7).
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                self.expanded.insert(parent.to_path_buf());
                self.selected_folder = Some(parent.to_path_buf());
            }
        }
        if let Some(root) = self.workspace_root.clone() {
            self.tree = Some(workspace::scan_tree(&root));
        }
        self.request_open_file(path, window, cx);
    }

    /// Issue #123: the unified context menu overlay (extends the
    /// issue-#7 folder menu's panel — decision #2 keeps the plain
    /// 160px style: `surface` bg, `control_border` 1px, `rounded_sm`,
    /// text-only entries with `hover_wash`, cursor-anchored): a
    /// transparent full-window catcher — any click outside dismisses —
    /// plus the five entries scoped to the target (decision #7).
    /// Rename and Delete grey out on empty space / header (design
    /// §5.1): `muted` text, no pointer cursor, no hover, and no click
    /// listener — their test probes carry the `-disabled` suffix.
    /// The cursor anchor is clamped into the viewport so the taller
    /// five-entry panel never clips off-screen. Escape also dismisses
    /// (the `CancelMenu` binding).
    pub(crate) fn context_menu_overlay(&self, window: &Window) -> AnyElement {
        let Some(menu) = self.context_menu.clone() else {
            return div().id("context-menu-none").into_any_element();
        };
        let entity = self.entity.clone();
        let catcher_entity = self.entity.clone();
        let c = self.theme_colors;
        let root = self.workspace_root.clone();
        // The panel measures 160px + border wide and roughly 145px
        // tall (five entries); the clamp margins cover the font-metric
        // variance so the panel stays fully on screen.
        let viewport = window.viewport_size();
        let anchor = Point::new(
            px(f32::from(menu.at.x).min(f32::from(viewport.width) - 166.0).max(0.0)),
            px(f32::from(menu.at.y).min(f32::from(viewport.height) - 172.0).max(0.0)),
        );
        let folder = menu.target.creation_folder(root.as_ref());
        let has_item = menu.target.has_item();
        let item = match &menu.target {
            ContextMenuTarget::Folder(dir) | ContextMenuTarget::File(dir) => Some(dir.clone()),
            ContextMenuTarget::Empty => None,
        };
        let mut panel = div()
            .id("context-menu-panel")
            .debug_selector(|| "context-menu-panel".to_string())
            .absolute()
            .top(anchor.y)
            .left(anchor.x)
            .w(px(160.))
            .flex()
            .flex_col()
            .py_1()
            .rounded_sm()
            .border_1()
            .border_color(rgb(c.control_border))
            .bg(rgb(c.surface))
            .text_color(rgb(c.ink));
        // Decision #7: the unified five-entry set; Rename and Delete
        // disable on empty space / header (design §5.1).
        let entries: [(&str, &str, bool, ContextMenuAction); 5] = [
            (MENU_NEW_FILE, "new-file", true, ContextMenuAction::NewFile),
            (MENU_NEW_FOLDER, "new-folder", true, ContextMenuAction::NewFolder),
            (MENU_RENAME, "rename", has_item, ContextMenuAction::Rename),
            (MENU_DELETE, "delete", has_item, ContextMenuAction::Delete),
            (MENU_SEARCH, "search", true, ContextMenuAction::Search),
        ];
        for (label, slug, enabled, action) in entries {
            let entry_entity = entity.clone();
            let entry_folder = folder.clone();
            let entry_item = item.clone();
            let probe = if enabled {
                format!("context-menu-{}", slug)
            } else {
                format!("context-menu-{}-disabled", slug)
            };
            let mut entry = div()
                .id(format!("context-menu-{}", slug))
                .debug_selector(move || probe.clone())
                .px_3()
                .py_1()
                .text_sm();
            if enabled {
                entry = entry
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(c.hover_wash)))
                    .on_click(move |_, window, cx| {
                        entry_entity.update(cx, |this, cx| {
                            this.close_context_menu(cx);
                            match action {
                                ContextMenuAction::NewFile => {
                                    if let Some(dir) = entry_folder.clone() {
                                        this.prompt_new_file_in(dir, window, cx);
                                    }
                                }
                                ContextMenuAction::NewFolder => {
                                    if let Some(dir) = entry_folder.clone() {
                                        this.prompt_new_folder_in(dir, window, cx);
                                    }
                                }
                                ContextMenuAction::Rename => {
                                    if let Some(path) = entry_item.clone() {
                                        this.begin_rename(path, window, cx);
                                    }
                                }
                                ContextMenuAction::Delete => {
                                    if let Some(path) = entry_item.clone() {
                                        this.delete_item(path, window, cx);
                                    }
                                }
                                ContextMenuAction::Search => {
                                    if let Some(dir) = entry_folder.clone() {
                                        this.open_search_in(dir, window, cx);
                                    }
                                }
                            }
                        })
                    });
            } else {
                entry = entry.text_color(rgb(c.muted));
            }
            panel = panel.child(entry.child(label));
        }
        div()
            .id("context-menu-overlay")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .on_click(move |_, _, cx| {
                catcher_entity.update(cx, |this, cx| this.close_context_menu(cx))
            })
            .child(panel.into_any_element())
            .into_any_element()
    }
}

/// Issue #123: the item's display name for the rename input's
/// pre-fill and the pure [`fs_ops::check_rename_name`] comparison —
/// the same `file_name` fallback the rows use.
fn display_name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// Issue #124: the sibling names inside `dir` (files and folders
/// alike — a file named `docs` blocks a folder `docs`) as the dedup
/// input for [`fs_ops::resolve_new_folder_name`]. An unreadable or
/// missing directory yields an empty list: the resolver then returns
/// the base name and `create_dir` reports the failure.
fn sibling_names(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .filter_map(|entry| entry.file_name().to_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default()
}
