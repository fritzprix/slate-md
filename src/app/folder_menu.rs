use gpui::{
    div, px, rgb, AnyElement,
    InteractiveElement, IntoElement, ParentElement, Styled, Window,
};
use super::*;

/// The folder right-click menu's single entry (decision #11, option C).
pub(crate) const MENU_NEW_FILE: &str = "New File";

/// Issue #66: the inline new-file input's placeholder — the default
/// name the old OS new-path dialog suggested.
pub(crate) const NEW_FILE_PLACEHOLDER: &str = "untitled.md";

/// Issue #66: an inline new-file input pending in the explorer — the
/// target folder and its single-line input state. The row renders
/// under the target folder's tree row (`explorer::tree_rows`); Enter
/// commits through [`SlateApp::commit_new_file`], Escape/blur cancel.
pub(crate) struct PendingNewFile {
    pub(crate) target: PathBuf,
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

/// A pending folder context menu (issue #7): which folder, and where to
/// anchor it.
#[derive(Clone)]
pub(crate) struct FolderMenu {
    dir: PathBuf,
    at: Point<Pixels>,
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

    /// Right-click on a folder row: anchor the context menu at the cursor
    /// (issue #7; `main.rs`-bound Escape dismisses it).
    pub(crate) fn open_folder_menu(&mut self, dir: PathBuf, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.folder_menu = Some(FolderMenu { dir, at });
        cx.notify();
    }

    pub(crate) fn close_folder_menu(&mut self, cx: &mut Context<Self>) {
        if self.folder_menu.take().is_some() {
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

    /// Create-file entry points (issue #7, decision #11, option C): the
    /// header button targets the selected folder (root when none), the
    /// folder context menu targets the right-clicked folder, and ⌘N
    /// targets the root. Issue #66 replaced the OS new-path dialog with
    /// an inline input row in the explorer (VS Code style): the target
    /// folder expands, a fresh single-line input appears under its row
    /// (top of the tree for the root) and takes focus; Enter creates
    /// and opens the file, Escape or blur cancels.
    pub(crate) fn prompt_new_file_in(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.close_folder_menu(cx);
        // The input row sits under the target folder's row, so the
        // folder must be on screen (issue #66).
        self.expanded.insert(dir.clone());
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(NEW_FILE_PLACEHOLDER));
        // Issue #66: every event is guarded by emitter identity —
        // reopening the input (or committing one) drops the previous
        // entity, and its late `Blur` must not cancel the freshly
        // opened input.
        cx.subscribe_in(&input, window, |this, emitter, ev: &InputEvent, window, cx| {
            if this.pending_new_file.as_ref().map(|p| &p.input) != Some(&emitter) {
                return;
            }
            match ev {
                InputEvent::PressEnter { .. } => this.commit_new_file(window, cx),
                InputEvent::Blur => {
                    this.cancel_new_file(cx);
                }
                _ => {}
            }
        })
        .detach();
        // Focus mirrors the inline block editor's pattern (issue #10):
        // the state's focus handle is live before the row renders, and
        // the notify below puts the row on screen.
        input.update(cx, |state, state_cx| state.focus(window, state_cx));
        self.pending_new_file = Some(PendingNewFile { target: dir, input });
        cx.notify();
    }

    /// Issue #66: Enter on the inline input — trim the text, cancel on
    /// empty, append `.md` when the name has no extension, and create
    /// and open `target/name` through [`Self::finish_new_file`] (which
    /// creates intermediate folders for names containing `/`). The
    /// input closes either way.
    pub(crate) fn commit_new_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pending) = self.pending_new_file.take() else {
            return;
        };
        let raw = pending.input.read(cx).value().to_string();
        let Some(file_name) = resolve_new_file_name(&raw) else {
            // Empty (or whitespace-only) input cancels: no file, and
            // the row is gone with the pending state.
            cx.notify();
            return;
        };
        let path = pending.target.join(file_name);
        cx.notify();
        self.finish_new_file(path, window, cx);
    }

    /// Issue #66: close the inline input without creating a file
    /// (Escape, blur, or a superseding prompt). Returns whether an
    /// input was open, so `on_cancel_menu` stops there.
    pub(crate) fn cancel_new_file(&mut self, cx: &mut Context<Self>) -> bool {
        if self.pending_new_file.take().is_some() {
            cx.notify();
            true
        } else {
            false
        }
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

    /// Folder context menu overlay (issue #7, decision #11, option C): a
    /// transparent full-window catcher — any click outside dismisses —
    /// plus the panel anchored at the right-click position with the
    /// single "New File" entry, which creates into that folder. Escape
    /// also dismisses (the `CancelMenu` binding).
    pub(crate) fn folder_menu_overlay(&self) -> AnyElement {
        let Some(menu) = self.folder_menu.clone() else {
            return div().id("folder-menu-none").into_any_element();
        };
        let entity = self.entity.clone();
        let catcher_entity = self.entity.clone();
        let c = self.theme_colors;
        let dir = menu.dir.clone();
        let at = menu.at;
        div()
            .id("folder-menu-overlay")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .on_click(move |_, _, cx| {
                catcher_entity.update(cx, |this, cx| this.close_folder_menu(cx))
            })
            .child(
                div()
                    .id("folder-menu-panel")
                    .absolute()
                    .top(at.y)
                    .left(at.x)
                    .w(px(160.))
                    .flex()
                    .flex_col()
                    .py_1()
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(c.control_border))
                    .bg(rgb(c.surface))
                    .text_color(rgb(c.ink))
                    .child(
                        div()
                            .id("folder-menu-new-file")
                            .px_3()
                            .py_1()
                            .text_sm()
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(c.hover_wash)))
                            .child(MENU_NEW_FILE)
                            .on_click(move |_, window, cx| {
                                entity.update(cx, |this, cx| {
                                    this.prompt_new_file_in(dir.clone(), window, cx)
                                })
                            }),
                    )
                    .into_any_element(),
            )
            .into_any_element()
    }

}
