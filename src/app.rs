//! Application shell view (issue #1): mode bar, a resizable two-column
//! 1:4 split (file explorer : document pane), and the three view modes.
//!
//! Layout and state:
//! - Left column (default 20%): workspace folder, Markdown file tree,
//!   open-on-click, create/save via the mode bar and shortcuts.
//! - Right column (default 80%): mode bar buttons plus the document pane,
//!   which switches between Split Edit (1:1 editor + preview placeholder),
//!   Raw Markdown (full-width editor), and Full Rendered (placeholder until
//!   issue #2 lands real rendering).

use std::path::PathBuf;

use gpui::*;
use gpui::prelude::*;
use gpui_component::input::{Editor, EditorState, InputEvent};
use gpui_component::{h_resizable, resizable_panel, ResizableState};

use crate::doc::{self, Document};
use crate::view_mode::ViewMode;
use crate::workspace;
use crate::{ModeRaw, ModeRendered, ModeSplit, NewFile, OpenFolder, QuitApp, SaveFile};

// Simple dark palette for the scaffold; a full theme integration can come
// with the UI issues.
const BG: u32 = 0x1e1e1e;
const PANE_BG: u32 = 0x252526;
const BORDER: u32 = 0x3c3c3c;
const HOVER_BG: u32 = 0x2a2d2e;
const ACTIVE_BG: u32 = 0x0e639c;
const ACTIVE_ROW: u32 = 0x094771;
const FOREGROUND: u32 = 0xcccccc;
const MUTED: u32 = 0x9d9d9d;

const MIN_EXPLORER: f32 = 160.0;
const MAX_EXPLORER: f32 = 480.0;
/// Default explorer share of the window width: 1:4 (20%).
const EXPLORER_FRACTION: f32 = 0.2;

/// The root application view.
pub struct SlateApp {
    /// Handle to this view, cloned into event closures.
    entity: Entity<Self>,
    focus_handle: FocusHandle,
    /// Persists the user's drag sizes for the main split.
    resize_state: Entity<ResizableState>,
    /// The shared editing engine behind every editor surface.
    editor_state: Entity<EditorState>,
    /// Current document pane mode.
    mode: ViewMode,
    /// The opened workspace folder, if any.
    workspace_root: Option<PathBuf>,
    /// Markdown files under [`Self::workspace_root`], sorted.
    files: Vec<PathBuf>,
    /// The open file and its last-saved text (dirty tracking).
    document: Option<Document>,
    /// One-line status message shown in the status bar.
    status: SharedString,
}

impl SlateApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        // The editing engine outlives mode switches: the same entity backs
        // the Split Edit and Raw Markdown surfaces, so buffer content and
        // undo history survive switching.
        let editor_state = cx.new(|cx| EditorState::new(window, cx));
        // `Editor` mutates `EditorState` as its own entity, so the shell view
        // is not re-rendered automatically while typing. Subscribe to the
        // state's change events and notify, which keeps the status bar's
        // dirty indicator live as the buffer changes.
        cx.subscribe(&editor_state, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        let resize_state = cx.new(|_| ResizableState::default());

        Self {
            entity: cx.entity(),
            focus_handle,
            resize_state,
            editor_state,
            mode: ViewMode::SplitEdit,
            workspace_root: None,
            files: Vec::new(),
            document: None,
            status: "Open a folder to get started (Ctrl/Cmd+O)".into(),
        }
    }

    // ----- actions -------------------------------------------------------

    fn on_open_folder(&mut self, _: &OpenFolder, _window: &mut Window, cx: &mut Context<Self>) {
        self.prompt_open_folder(cx);
    }

    fn on_new_file(&mut self, _: &NewFile, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt_new_file(window, cx);
    }

    fn on_save(&mut self, _: &SaveFile, _window: &mut Window, cx: &mut Context<Self>) {
        self.save_active(cx);
    }

    fn on_mode_split(&mut self, _: &ModeSplit, _window: &mut Window, cx: &mut Context<Self>) {
        self.set_mode(ViewMode::SplitEdit, cx);
    }

    fn on_mode_raw(&mut self, _: &ModeRaw, _window: &mut Window, cx: &mut Context<Self>) {
        self.set_mode(ViewMode::RawMarkdown, cx);
    }

    fn on_mode_rendered(
        &mut self,
        _: &ModeRendered,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_mode(ViewMode::FullRendered, cx);
    }

    fn on_quit(&mut self, _: &QuitApp, _window: &mut Window, cx: &mut Context<Self>) {
        cx.quit();
    }

    // ----- state transitions ----------------------------------------------

    fn set_mode(&mut self, mode: ViewMode, cx: &mut Context<Self>) {
        self.mode = mode;
        self.status = format!("Mode: {}", mode.label()).into();
        cx.notify();
    }

    fn prompt_open_folder(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open a folder".into()),
        });
        let entity = self.entity.clone();
        cx.spawn(async move |_entity, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(dir) = paths.first().cloned() {
                    cx.update(|cx| {
                        entity.update(cx, |this, cx| this.set_workspace_root(dir, cx))
                    });
                }
            }
        })
        .detach();
    }

    fn set_workspace_root(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        self.files = workspace::scan_markdown_files(&dir);
        self.workspace_root = Some(dir.clone());
        self.status = format!(
            "Workspace: {} ({} Markdown file(s))",
            dir.display(),
            self.files.len()
        )
        .into();
        cx.notify();
    }

    fn prompt_new_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.workspace_root.clone() else {
            self.status = "Open a folder first (Ctrl/Cmd+O)".into();
            cx.notify();
            return;
        };
        let rx = cx.prompt_for_new_path(&root, Some("untitled.md"));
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

    fn finish_new_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() && !parent.exists() {
                if let Err(err) = std::fs::create_dir_all(parent) {
                    self.status = format!("Could not create {}: {err}", path.display()).into();
                    cx.notify();
                    return;
                }
            }
        }
        if !path.exists() {
            if let Err(err) = std::fs::write(&path, "") {
                self.status = format!("Could not create {}: {err}", path.display()).into();
                cx.notify();
                return;
            }
        }
        if let Some(root) = self.workspace_root.clone() {
            self.files = workspace::scan_markdown_files(&root);
        }
        self.open_file(path, window, cx);
    }

    fn open_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) => {
                self.status = format!("Could not read {}: {err}", path.display()).into();
                cx.notify();
                return;
            }
        };
        let text = String::from_utf8_lossy(&bytes).into_owned();
        self.document = Some(Document::open(path.clone(), text.clone()));
        self.editor_state.update(cx, |state, state_cx| {
            state.set_value(text, window, state_cx);
        });
        self.status = format!("Opened {}", doc::display_name(self.workspace_root.as_deref(), &path)).into();
        cx.notify();
    }

    fn save_active(&mut self, cx: &mut Context<Self>) {
        let Some(document) = self.document.clone() else {
            self.status = "No file open — press Ctrl/Cmd+N to create one".into();
            cx.notify();
            return;
        };
        let text = self.editor_text(cx);
        match std::fs::write(&document.path, text.as_bytes()) {
            Ok(()) => {
                if let Some(doc) = self.document.as_mut() {
                    doc.mark_saved(&text);
                }
                self.status = format!("Saved {}", doc::display_name(self.workspace_root.as_deref(), &document.path)).into();
            }
            Err(err) => {
                self.status = format!("Save failed: {err}").into();
            }
        }
        cx.notify();
    }

    // ----- derived state ----------------------------------------------------

    fn editor_text(&self, cx: &App) -> String {
        self.editor_state.read(cx).value().to_string()
    }

    fn is_dirty(&self, cx: &App) -> bool {
        match &self.document {
            Some(document) => document.is_dirty(&self.editor_text(cx)),
            None => false,
        }
    }

    // ----- rendering ----------------------------------------------------------

    fn mode_bar(&self) -> impl IntoElement {
        let mode_button = |label: &'static str, active: bool, id: &'static str, target: ViewMode| {
            let entity = self.entity.clone();
            div()
                .id(id)
                .px_3()
                .py_1()
                .rounded_sm()
                .text_sm()
                .cursor_pointer()
                .when(active, |this| this.bg(rgb(ACTIVE_BG)))
                .when(!active, |this| this.hover(|style| style.bg(rgb(HOVER_BG))))
                .child(label)
                .on_click(move |_, _, cx| {
                    entity.update(cx, |this, cx| this.set_mode(target, cx))
                })
        };

        let open_entity = self.entity.clone();
        let new_entity = self.entity.clone();

        div()
            .id("mode-bar")
            .h(px(38.))
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .px_2()
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .px_2()
                    .font_weight(FontWeight::BOLD)
                    .child("slate-md"),
            )
            .child(mode_button(
                ViewMode::SplitEdit.label(),
                self.mode == ViewMode::SplitEdit,
                "mode-split",
                ViewMode::SplitEdit,
            ))
            .child(mode_button(
                ViewMode::RawMarkdown.label(),
                self.mode == ViewMode::RawMarkdown,
                "mode-raw",
                ViewMode::RawMarkdown,
            ))
            .child(mode_button(
                ViewMode::FullRendered.label(),
                self.mode == ViewMode::FullRendered,
                "mode-rendered",
                ViewMode::FullRendered,
            ))
            .child(div().flex_1())
            .child(
                div()
                    .id("new-file-button")
                    .px_2()
                    .rounded_sm()
                    .text_sm()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(HOVER_BG)))
                    .child("New file")
                    .on_click(move |_, window, cx| {
                        new_entity.update(cx, |this, cx| this.prompt_new_file(window, cx))
                    }),
            )
            .child(
                div()
                    .id("open-folder-button")
                    .px_2()
                    .rounded_sm()
                    .text_sm()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(HOVER_BG)))
                    .child("Open folder")
                    .on_click(move |_, _, cx| {
                        open_entity.update(cx, |this, cx| this.prompt_open_folder(cx))
                    }),
            )
    }

    fn main_split(&self, window: &mut Window) -> AnyElement {
        // Default 1:4 ratio; the user can drag the divider (persisted in
        // `resize_state`), clamped to a usable range.
        let total_width = window.bounds().size.width;
        let wanted = total_width * EXPLORER_FRACTION;
        let explorer_width = if wanted < px(MIN_EXPLORER) {
            px(MIN_EXPLORER)
        } else if wanted > px(MAX_EXPLORER) {
            px(MAX_EXPLORER)
        } else {
            wanted
        };

        h_resizable("main-split")
            .with_state(&self.resize_state)
            .child(
                resizable_panel()
                    .size(explorer_width)
                    .size_range(px(MIN_EXPLORER)..px(MAX_EXPLORER))
                    .child(self.explorer_pane()),
            )
            .child(resizable_panel().child(self.document_pane()))
            .into_any_element()
    }

    fn explorer_pane(&self) -> impl IntoElement {
        let root_label = match &self.workspace_root {
            Some(root) => doc::display_name(None, root),
            None => "No folder open".to_string(),
        };
        let file_count = self.files.len();

        div()
            .id("explorer-pane")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(PANE_BG))
            .child(
                div()
                    .id("explorer-header")
                    .h(px(35.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px_2()
                    .text_sm()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(root_label)
                    .child(format!("{file_count} file(s)")),
            )
            .child(
                div()
                    .id("file-list")
                    .flex_1()
                    .flex_col()
                    .overflow_y_scroll()
                    .children(self.file_rows()),
            )
    }

    fn file_rows(&self) -> Vec<AnyElement> {
        let active = self.document.as_ref().map(|d| d.path.clone());
        self.files
            .iter()
            .map(|path| {
                let entity = self.entity.clone();
                let path = path.clone();
                let is_active = active.as_ref() == Some(&path);
                let label = doc::display_name(self.workspace_root.as_deref(), &path);
                div()
                    .id(label.clone())
                    .px_3()
                    .py_1()
                    .text_sm()
                    .cursor_pointer()
                    .when(is_active, |this| this.bg(rgb(ACTIVE_ROW)))
                    .when(!is_active, |this| this.hover(|style| style.bg(rgb(HOVER_BG))))
                    .child(label)
                    .on_click(move |_, window, cx| {
                        entity.update(cx, |this, cx| this.open_file(path.clone(), window, cx))
                    })
                    .into_any_element()
            })
            .collect()
    }

    fn document_pane(&self) -> AnyElement {
        match self.mode {
            ViewMode::SplitEdit => div()
                .id("doc-pane-split")
                .size_full()
                .flex()
                .flex_row()
                .child(
                    div()
                        .id("editor-half")
                        .flex_1()
                        .h_full()
                        .border_r_1()
                        .border_color(rgb(BORDER))
                        .child(Editor::new(&self.editor_state)),
                )
                .child(
                    div()
                        .id("preview-half")
                        .flex_1()
                        .h_full()
                        .child(self.preview_placeholder("Preview")),
                )
                .into_any_element(),
            ViewMode::RawMarkdown => div()
                .id("doc-pane-raw")
                .size_full()
                .child(Editor::new(&self.editor_state))
                .into_any_element(),
            ViewMode::FullRendered => div()
                .id("doc-pane-rendered")
                .size_full()
                .child(self.preview_placeholder("Full Rendered"))
                .into_any_element(),
        }
    }

    fn preview_placeholder(&self, title: &'static str) -> impl IntoElement {
        div()
            .id(format!("preview-placeholder-{title}"))
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .text_color(rgb(MUTED))
            .child(div().text_lg().child(title))
            .child(
                div()
                    .text_sm()
                    .child("Markdown rendering arrives with issue #2"),
            )
    }

    fn status_bar(&self, dirty: bool) -> impl IntoElement {
        let title = match &self.document {
            Some(document) => {
                let mut name = document.file_name();
                if dirty {
                    name.push_str(" \u{25cf}"); // filled circle = modified
                }
                name
            }
            None => String::new(),
        };
        div()
            .id("status-bar")
            .h(px(22.))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .px_2()
            .text_sm()
            .text_color(rgb(MUTED))
            .border_t_1()
            .border_color(rgb(BORDER))
            .bg(rgb(PANE_BG))
            .child(self.status.clone())
            .child(title)
    }
}

impl Focusable for SlateApp {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SlateApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dirty = self.is_dirty(cx);
        let mode_bar = self.mode_bar();
        let split = self.main_split(window);
        let status_bar = self.status_bar(dirty);

        div()
            .id("slate-root")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BG))
            .text_color(rgb(FOREGROUND))
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_open_folder))
            .on_action(cx.listener(Self::on_new_file))
            .on_action(cx.listener(Self::on_save))
            .on_action(cx.listener(Self::on_mode_split))
            .on_action(cx.listener(Self::on_mode_raw))
            .on_action(cx.listener(Self::on_mode_rendered))
            .on_action(cx.listener(Self::on_quit))
            .child(mode_bar)
            .child(split)
            .child(status_bar)
    }
}