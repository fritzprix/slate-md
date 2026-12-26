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
/// dispatch hooks issues #124–#126 own.
pub(crate) const MENU_NEW_FILE: &str = "New File";
pub(crate) const MENU_NEW_FOLDER: &str = "New Folder";
pub(crate) const MENU_RENAME: &str = "Rename";
pub(crate) const MENU_DELETE: &str = "Delete";
pub(crate) const MENU_SEARCH: &str = "Search";

/// Issue #66: the inline new-file input's placeholder — the default
/// name the old OS new-path dialog suggested.
pub(crate) const NEW_FILE_PLACEHOLDER: &str = "untitled.md";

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
/// guard): a new-file prompt renders its input row under the target
/// folder, an in-row rename replaces its target row's label.
#[derive(Clone)]
pub(crate) enum InlineInputKind {
    /// Create a new file in this folder (issue #66): Enter creates
    /// and opens `folder/<name>`, appending `.md` when the name has
    /// no extension ([`resolve_new_file_name`]).
    NewFile { folder: PathBuf },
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
    /// the pending kind: new-file creation or the in-row rename
    /// commit.
    fn subscribe_inline_input(
        &mut self,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe_in(input, window, |this, emitter, ev: &InputEvent, window, cx| {
            if this.pending_inline_input.as_ref().map(|p| &p.input) != Some(&emitter) {
                return;
            }
            match ev {
                InputEvent::PressEnter { .. } => {
                    let renaming = matches!(
                        this.pending_inline_input.as_ref().map(|p| &p.kind),
                        Some(InlineInputKind::Rename { .. })
                    );
                    if renaming {
                        this.commit_rename(cx);
                    } else {
                        this.commit_new_file(window, cx);
                    }
                }
                InputEvent::Blur => {
                    this.cancel_inline_input(cx);
                }
                _ => {}
            }
        })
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

    /// Issue #124 (dispatch hook): the New Folder entry's target —
    /// the folder the entry scopes to. A no-op stub until #124 lands
    /// (this issue's scope is the dispatch only): the menu closes and
    /// nothing else changes.
    pub(crate) fn prompt_new_folder_in(
        &mut self,
        _dir: PathBuf,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    /// Issue #125 (dispatch hook): the Delete entry's target — the
    /// clicked file or folder. A no-op stub until #125 lands.
    pub(crate) fn delete_item(
        &mut self,
        _path: PathBuf,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    /// Issue #126 (dispatch hook): the Search entry's target folder.
    /// A no-op stub until #126 lands.
    pub(crate) fn open_search_in(
        &mut self,
        _dir: PathBuf,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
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