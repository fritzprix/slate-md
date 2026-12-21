use gpui::{
    div, px, rgb, AnyElement,
    InteractiveElement, IntoElement, ParentElement, Styled, Window,
};
use super::*;

/// The folder right-click menu's single entry (decision #11, option C).
pub(crate) const MENU_NEW_FILE: &str = "New File";

// ----- Split Edit preview surface (issue #8; design doc §5.3,
// decision #4 option A) -----------------------------------------------
// The preview *typography* (serif body, 68ch measure cap, heading scale
// — mockup `preview-typography-option-a.html`) lives in `markdown_render`
// now that the issue #2 live renderer owns the column and ships the dark
// palette; only the rendered surface's vertical padding stays here.
/// Vertical padding of the rendered surface (mockup `.rendered`: 40px).

/// A pending folder context menu (issue #7): which folder, and where to
/// anchor it.
#[derive(Clone)]
pub(crate) struct FolderMenu {
    dir: PathBuf,
    at: Point<Pixels>,
}

/// The open diagram zoom viewer (issue #12, decision #6 option A): the
/// rendered PNG snapshot plus the current zoom percentage. The overlay
/// covers the document column; ✕ / Escape close it — the document
/// itself is never touched, so closing restores the previous view by
/// construction.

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
    /// folder context menu targets the right-clicked folder. Both go
    /// through the native new-file prompt defaulted to `untitled.md`.
    pub(crate) fn prompt_new_file_in(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.close_folder_menu(cx);
        let rx = cx.prompt_for_new_path(&dir, Some("untitled.md"));
        let entity = self.entity.clone();
        cx.spawn_in(window, async move |_entity, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                let _ = cx.update(|window, cx| {
                    entity.update(cx, |this, cx| this.finish_new_file(path, window, cx))
                });
            }
        })
        .detach();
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
                    .border_color(rgb(CONTROL_BORDER))
                    .bg(rgb(SURFACE))
                    .text_color(rgb(INK))
                    .child(
                        div()
                            .id("folder-menu-new-file")
                            .px_3()
                            .py_1()
                            .text_sm()
                            .cursor_pointer()
                            .hover(|style| style.bg(rgb(HOVER_WASH)))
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
