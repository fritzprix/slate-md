//! Application shell view (issue #6): the design-aligned two-column 1:4
//! layout with the centered segmented mode-switcher bar (keycaps inside
//! each button, accent fill on the active mode — decision #1, option C),
//! the minimal document top bar (filename + dirty dot — decision #3,
//! option B), the single-pane document model (decision #8, option A) with
//! the per-file unsaved-changes confirmation dialog (decision #12,
//! option A), and the quiet empty states in both panes (decision #9,
//! option B).
//!
//! Mockup alignment (`designs/slate-md/mockups/`):
//! - `shell-mode-switcher-option-c.html` — 46px mode bar, centered
//!   segment buttons, keycap chips, accent fill on the active mode.
//! - `doc-top-bar-option-b.html` — 38px document bar: bold filename +
//!   8px amber dirty dot, nothing else.
//! - `empty-state-option-b.html` — quiet empty states: muted hints, the
//!   link-style "Open Folder…" action, "— no document —" bar.
//! - `tabs-comparison.html` (Option A) — single document pane: opening a
//!   file replaces the current one; no tab bar.
//!
//! Palette per design doc §6: light theme, blue accent `#2563eb`, dirty
//! amber `#f59e0b`, hairline borders `#e5e7eb`. The close/quit decision
//! logic is pure and unit-tested in the `close_flow` module (no GPUI dependency).

use std::path::PathBuf;

use gpui::prelude::*;
use gpui::*;
use gpui_component::input::{Editor, EditorState, InputEvent};
use gpui_component::{h_resizable, resizable_panel, ResizableState};

use crate::doc::{self, Document};
use crate::view_mode::ViewMode;
use crate::workspace;
use crate::{ModeRaw, ModeRendered, ModeSplit, NewFile, OpenFolder, QuitApp, SaveFile};

// ----- palette (design doc §6; chosen mockups, light theme) -----
/// Blue accent: active mode fill, links, focus (design doc §6).
const ACCENT: u32 = 0x2563eb;
/// Keycap inside the active mode button (mockup `.seg div.on kbd`).
const ACTIVE_KEYCAP_BG: u32 = 0x1d4ed8;
const ACTIVE_KEYCAP_FG: u32 = 0xdbeafe;
const ACTIVE_KEYCAP_BORDER: u32 = 0x93c5fd;
/// Dirty-state amber dot (design doc §6; mockups `.dot`).
const DIRTY_AMBER: u32 = 0xf59e0b;
/// Mode-bar / explorer background (mockups `#fafafa`).
const PANEL_BG: u32 = 0xfafafa;
/// Light hairline borders: bars and panes (mockups `#e5e7eb`).
const HAIRLINE: u32 = 0xe5e7eb;
/// Mode-button / keycap borders (mockups `#d1d5db`).
const CONTROL_BORDER: u32 = 0xd1d5db;
/// White surfaces: document pane, buttons, dialog panel.
const SURFACE: u32 = 0xffffff;
/// Mode-button and bar text (mockups `#374151`).
const INK: u32 = 0x374151;
/// Subtle hover wash for buttons and rows (mockup-adjacent `#f3f4f6`).
const HOVER_WASH: u32 = 0xf3f4f6;
/// Inactive keycap fill / text (mockup `.seg kbd`).
const KEYCAP_BG: u32 = 0xf9fafb;
const KEYCAP_FG: u32 = 0x6b7280;
/// Muted text: empty states, placeholders, "— no document —" (mockups `#9ca3af`).
const MUTED: u32 = 0x9ca3af;
/// Open-file row tint, light theme (design doc §6).
const OPEN_ROW_TINT: u32 = 0xdbeafe;
/// Dialog backdrop: black at 40% (`rgba` takes 0xRRGGBBAA).
const BACKDROP: u32 = 0x00000066;

/// Default explorer share of the window width: 1:4 (20%), the layout
/// fixed by issue #1 and §5.1.
const EXPLORER_FRACTION: f32 = 0.2;
const MIN_EXPLORER: f32 = 160.0;
const MAX_EXPLORER: f32 = 480.0;

// ----- quiet empty-state copy + close-flow logic (pure, no GPUI) -------
//
// The constants and decision logic live in `close_flow` so their unit
// tests never expand against gpui's macro-heavy prelude.
use crate::close_flow::{
    decide_close, dialog_title, CloseDecision, CloseIntent, DialogChoice, PendingClose,
    DOCBAR_NO_DOCUMENT, DOC_EMPTY_KEYCAP, DOC_EMPTY_PREFIX, DOC_EMPTY_SECOND_LINE,
    DOC_EMPTY_SUFFIX, DIALOG_CANCEL, DIALOG_DISCARD, DIALOG_SAVE, EXPLORER_EMPTY_ACTION,
    EXPLORER_EMPTY_HINT,
};

/// The root application view.
pub struct SlateApp {
    /// Handle to this view, cloned into event closures.
    entity: Entity<Self>,
    focus_handle: FocusHandle,
    /// Persists the user's drag sizes for the main 1:4 split.
    resize_state: Entity<ResizableState>,
    /// The shared editing engine behind every editor surface.
    editor_state: Entity<EditorState>,
    /// Current document pane mode.
    mode: ViewMode,
    /// The opened workspace folder, if any.
    workspace_root: Option<PathBuf>,
    /// Markdown files under [`Self::workspace_root`], sorted.
    files: Vec<PathBuf>,
    /// The open document. Single-pane model (decision #8, option A):
    /// opening a file replaces it; `None` = the quiet empty state.
    document: Option<Document>,
    /// Set while the unsaved-changes dialog (decision #12) waits for a
    /// choice; `None` = no dialog.
    pending_close: Option<PendingClose>,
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
        // state's change events and notify, which keeps the document bar's
        // dirty dot live as the buffer changes.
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
            pending_close: None,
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
        let _ = self.save_active(cx);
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

    /// ⌘Q / Ctrl+Q: confirm first when the document is dirty
    /// (decision #12); otherwise quit immediately.
    fn on_quit(&mut self, _: &QuitApp, _window: &mut Window, cx: &mut Context<Self>) {
        match decide_close(CloseIntent::Quit, self.document.is_some(), self.is_dirty(cx)) {
            CloseDecision::Proceed => cx.quit(),
            CloseDecision::Confirm(_) => {
                self.pending_close = Some(PendingClose::Quit);
                cx.notify();
            }
        }
    }

    /// Native title-bar close (✕), registered in `main.rs` via
    /// [`gpui::Window::on_window_should_close`]. Returning `false`
    /// interrupts the close so the dialog can ask about unsaved changes;
    /// the dialog's Save / Don't Save finishes the quit.
    pub fn on_native_close_request(&mut self, cx: &mut Context<Self>) -> bool {
        if self.document.is_none() || !self.is_dirty(cx) {
            return true;
        }
        self.pending_close = Some(PendingClose::Quit);
        cx.notify();
        false
    }

    // ----- state transitions ----------------------------------------------

    /// Mode bar buttons and ⌘1/⌘2/⌘3 keycaps switch the pane instantly
    /// (§5.1); no menu duplication in v1.
    fn set_mode(&mut self, mode: ViewMode, cx: &mut Context<Self>) {
        self.mode = mode;
        cx.notify();
    }

    /// Explorer click: a dirty document confirms before being replaced
    /// (decisions #12 + #8); a clean one just swaps in place.
    fn request_open_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        match decide_close(
            CloseIntent::OpenFile(path.clone()),
            self.document.is_some(),
            self.is_dirty(cx),
        ) {
            CloseDecision::Proceed => self.open_file(path, window, cx),
            CloseDecision::Confirm(CloseIntent::OpenFile(target)) => {
                self.pending_close = Some(PendingClose::SwitchTo(target));
                cx.notify();
            }
            CloseDecision::Confirm(CloseIntent::Quit) => {
                // Not produced by the open-file path; kept exhaustive.
                self.pending_close = Some(PendingClose::Quit);
                cx.notify();
            }
        }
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
                        let _ = entity.update(cx, |this, cx| this.set_workspace_root(dir, cx));
                    });
                }
            }
        })
        .detach();
    }

    fn set_workspace_root(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        self.files = workspace::scan_markdown_files(&dir);
        self.workspace_root = Some(dir);
        cx.notify();
    }

    fn prompt_new_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The empty state points at ⌘N once a folder is open; without a
        // workspace there is no place to create the file yet.
        let Some(root) = self.workspace_root.clone() else {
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
                if std::fs::create_dir_all(parent).is_err() {
                    return;
                }
            }
        }
        if !path.exists() && std::fs::write(&path, "").is_err() {
            return;
        }
        if let Some(root) = self.workspace_root.clone() {
            self.files = workspace::scan_markdown_files(&root);
        }
        self.request_open_file(path, window, cx);
    }

    fn open_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(_) => return,
        };
        let text = String::from_utf8_lossy(&bytes).into_owned();
        self.document = Some(Document::open(path, text.clone()));
        self.editor_state.update(cx, |state, state_cx| {
            state.set_value(text, window, state_cx);
        });
        cx.notify();
    }

    /// Write the buffer to disk; `Ok(())` clears the dirty flag.
    fn save_active(&mut self, cx: &mut Context<Self>) -> Result<(), ()> {
        let Some(document) = self.document.clone() else {
            return Err(());
        };
        let text = self.editor_text(cx);
        match std::fs::write(&document.path, text.as_bytes()) {
            Ok(()) => {
                if let Some(doc) = self.document.as_mut() {
                    doc.mark_saved(&text);
                }
                // Clearing the dirty flag does not change the buffer, so no
                // editor change event fires; notify explicitly so the dirty
                // dot disappears right after a successful save.
                cx.notify();
                Ok(())
            }
            Err(_) => Err(()),
        }
    }

    // ----- dialog resolution (decision #12) --------------------------------

    fn on_dialog_choice(
        &mut self,
        choice: DialogChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.pending_close.take() else {
            return;
        };
        match choice {
            DialogChoice::Cancel => {}
            DialogChoice::Discard => self.complete_close(pending, window, cx),
            DialogChoice::Save => {
                if self.save_active(cx).is_ok() {
                    self.complete_close(pending, window, cx);
                } else {
                    // Save failed: keep the dialog up so the user can
                    // retry, discard, or cancel.
                    self.pending_close = Some(pending);
                }
            }
        }
        cx.notify();
    }

    fn complete_close(
        &mut self,
        pending: PendingClose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match pending {
            PendingClose::SwitchTo(path) => self.open_file(path, window, cx),
            PendingClose::Quit => cx.quit(),
        }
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

    /// Centered segmented mode-switcher bar (decision #1, option C;
    /// `shell-mode-switcher-option-c.html`): 46px `#fafafa` bar with a
    /// hairline bottom border; one button per mode, each carrying its
    /// keycap; the active mode filled with the accent.
    fn mode_bar(&self) -> AnyElement {
        let buttons: Vec<AnyElement> =
            ViewMode::ALL.iter().map(|mode| self.mode_button(*mode)).collect();
        div()
            .id("mode-bar")
            .h(px(46.))
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .px_3()
            .bg(rgb(PANEL_BG))
            .border_b_1()
            .border_color(rgb(HAIRLINE))
            .child(
                div()
                    .id("mode-segment-group")
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .children(buttons),
            )
            .into_any_element()
    }

    /// One segmented button: label + keycap chip, accent fill when
    /// active (mockup `.seg div` / `.seg div.on`).
    fn mode_button(&self, mode: ViewMode) -> AnyElement {
        let active = self.mode == mode;
        let entity = self.entity.clone();
        div()
            .id(format!("mode-button-{}", mode.index()))
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_3()
            .py_1()
            .rounded_md()
            .border_1()
            .cursor_pointer()
            .text_sm()
            .border_color(rgb(if active { ACCENT } else { CONTROL_BORDER }))
            .bg(rgb(if active { ACCENT } else { SURFACE }))
            .text_color(rgb(if active { 0xffffff } else { INK }))
            .when(!active, |this| this.hover(|style| style.bg(rgb(HOVER_WASH))))
            .child(div().child(mode.label()))
            .child(Self::keycap(mode.keycap(), active))
            .on_click(move |_, _, cx| {
                entity.update(cx, |this, cx| this.set_mode(mode, cx))
            })
            .into_any_element()
    }

    /// Keycap chip (mockup `.seg kbd` / `.seg div.on kbd`): small
    /// bordered box with per-state colors. Shared with the document
    /// empty state (inline ⌘N).
    fn keycap(label: &'static str, active: bool) -> AnyElement {
        div()
            .id(format!("keycap-{label}"))
            .px_1()
            .rounded_sm()
            .border_1()
            .text_xs()
            .flex_shrink_0()
            .border_color(rgb(if active {
                ACTIVE_KEYCAP_BORDER
            } else {
                CONTROL_BORDER
            }))
            .bg(rgb(if active { ACTIVE_KEYCAP_BG } else { KEYCAP_BG }))
            .text_color(rgb(if active { ACTIVE_KEYCAP_FG } else { KEYCAP_FG }))
            .child(label)
            .into_any_element()
    }

    /// Left column (20%): quiet empty state (decision #9, option B) or
    /// the Markdown file list. Explorer tree chrome (folders, chevrons,
    /// per-row dirty dots) belongs to issue #7.
    fn explorer_pane(&self) -> AnyElement {
        let content: AnyElement = if self.workspace_root.is_none() {
            self.explorer_empty().into_any_element()
        } else {
            self.file_list().into_any_element()
        };
        div()
            .id("explorer-pane")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(PANEL_BG))
            .border_r_1()
            .border_color(rgb(HAIRLINE))
            .px_2()
            .py_2()
            .text_sm()
            .child(content)
            .into_any_element()
    }

    /// Quiet explorer empty state (`empty-state-option-b`): muted
    /// one-line hint plus a link-style "Open Folder…" action; no card,
    /// illustration, or button (decision #9).
    fn explorer_empty(&self) -> AnyElement {
        let entity = self.entity.clone();
        div()
            .id("explorer-empty")
            .flex()
            .flex_col()
            .gap_2()
            .px_1()
            .py_2()
            .child(div().text_color(rgb(MUTED)).child(EXPLORER_EMPTY_HINT))
            .child(
                div()
                    .id("explorer-open-folder")
                    .text_color(rgb(ACCENT))
                    .underline()
                    .cursor_pointer()
                    .child(EXPLORER_EMPTY_ACTION)
                    .on_click(move |_, _, cx| {
                        entity.update(cx, |this, cx| this.prompt_open_folder(cx))
                    }),
            )
            .into_any_element()
    }

    fn file_list(&self) -> AnyElement {
        div()
            .id("file-list")
            .flex_1()
            .flex_col()
            .overflow_y_scroll()
            .children(self.file_rows())
            .into_any_element()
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
                    .id(format!("file-row-{label}"))
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .text_sm()
                    .cursor_pointer()
                    .when(is_active, |this| {
                        this.font_weight(FontWeight::BOLD).bg(rgb(OPEN_ROW_TINT))
                    })
                    .when(!is_active, |this| this.hover(|style| style.bg(rgb(HOVER_WASH))))
                    .child(label)
                    .on_click(move |_, window, cx| {
                        entity.update(cx, |this, cx| {
                            this.request_open_file(path.clone(), window, cx)
                        })
                    })
                    .into_any_element()
            })
            .collect()
    }

    /// Right column (80%): the minimal document bar (decision #3,
    /// option B) above the mode pane.
    fn document_column(&self, dirty: bool) -> AnyElement {
        div()
            .id("document-column")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(SURFACE))
            .child(self.doc_bar(dirty))
            .child(div().id("doc-body").flex_1().child(self.document_body()))
            .into_any_element()
    }

    /// 38px bar: bold filename + 8px amber dirty dot — nothing else
    /// (`doc-top-bar-option-b`; decision #3: no save-state text, no save
    /// button; saving is ⌘S).
    fn doc_bar(&self, dirty: bool) -> AnyElement {
        let content: AnyElement = match &self.document {
            None => div()
                .id("docbar-empty")
                .text_color(rgb(MUTED))
                .child(DOCBAR_NO_DOCUMENT)
                .into_any_element(),
            Some(document) => {
                let name = div()
                    .id("docbar-name")
                    .font_weight(FontWeight::BOLD)
                    .child(document.file_name());
                let mut bar = div()
                    .id("docbar-doc")
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(name);
                if dirty {
                    bar = bar.child(
                        div()
                            .id("docbar-dirty-dot")
                            .size(px(8.))
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(rgb(DIRTY_AMBER)),
                    );
                }
                bar.into_any_element()
            }
        };
        div()
            .id("doc-bar")
            .h(px(38.))
            .flex()
            .flex_row()
            .items_center()
            .px_3()
            .text_sm()
            .text_color(rgb(INK))
            .bg(rgb(SURFACE))
            .border_b_1()
            .border_color(rgb(HAIRLINE))
            .child(content)
            .into_any_element()
    }

    /// The mode pane. Placeholder content is acceptable at this stage
    /// (§5.1 scope): rendering engines arrive with issues #2–#5 and the
    /// pane UI issues #8–#10.
    fn document_body(&self) -> AnyElement {
        if self.document.is_none() {
            // Modes "become active with a document" (§5.1): the quiet
            // empty state shows until a file is open, whatever the mode.
            return self.doc_empty_state().into_any_element();
        }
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
                        .border_color(rgb(HAIRLINE))
                        .child(Editor::new(&self.editor_state)),
                )
                .child(
                    div()
                        .id("preview-half")
                        .flex_1()
                        .h_full()
                        .child(Self::pane_placeholder(
                            "Preview",
                            "Markdown rendering arrives with issue #2",
                        )),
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
                .child(Self::pane_placeholder(
                    "Full Rendered",
                    "Rendering arrives with issue #2",
                ))
                .into_any_element(),
        }
    }

    fn pane_placeholder(title: &'static str, hint: &'static str) -> AnyElement {
        div()
            .id(format!("pane-placeholder-{title}"))
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .text_color(rgb(MUTED))
            .child(div().text_sm().child(title))
            .child(div().text_sm().child(hint))
            .into_any_element()
    }

    /// Quiet document-pane empty state (`empty-state-option-b`): muted
    /// hints with an inline keycap; no card, illustration, or button.
    fn doc_empty_state(&self) -> AnyElement {
        div()
            .id("doc-empty-state")
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .px_4()
            .py_6()
            .text_color(rgb(MUTED))
            .text_sm()
            .child(
                div()
                    .id("doc-empty-line1")
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(DOC_EMPTY_PREFIX)
                    .child(Self::keycap(DOC_EMPTY_KEYCAP, false))
                    .child(DOC_EMPTY_SUFFIX),
            )
            .child(DOC_EMPTY_SECOND_LINE)
            .into_any_element()
    }

    /// The main 1:4 split (issue #1; §5.1 "fixed by #1"): explorer 20%
    /// by default, draggable within a usable range.
    fn main_split(&self, window: &mut Window, dirty: bool) -> AnyElement {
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
            .child(resizable_panel().child(self.document_column(dirty)))
            .into_any_element()
    }

    /// Per-file unsaved-changes dialog (decision #12, option A): dimmed
    /// backdrop over the window with a centered panel offering Save /
    /// Don't Save / Cancel. Shown when a dirty document would be
    /// replaced (explorer click) or when quitting (⌘Q / ✕).
    fn close_dialog(&self) -> AnyElement {
        let file_name = self
            .document
            .as_ref()
            .map(|d| d.file_name())
            .unwrap_or_else(|| "This document".to_string());
        let title = dialog_title(&file_name);

        let dialog_button =
            |label: &'static str, id: &'static str, choice: DialogChoice, primary: bool| {
                let entity = self.entity.clone();
                div()
                    .id(id)
                    .px_3()
                    .py_1()
                    .rounded_sm()
                    .border_1()
                    .text_sm()
                    .cursor_pointer()
                    .border_color(rgb(if primary { ACCENT } else { CONTROL_BORDER }))
                    .bg(rgb(if primary { ACCENT } else { SURFACE }))
                    .text_color(rgb(if primary { 0xffffff } else { INK }))
                    .when(!primary, |this| this.hover(|style| style.bg(rgb(HOVER_WASH))))
                    .child(label)
                    .on_click(move |_, window, cx| {
                        entity.update(cx, |this, cx| {
                            this.on_dialog_choice(choice, window, cx)
                        })
                    })
                    .into_any_element()
            };

        div()
            .id("close-dialog-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(rgba(BACKDROP))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("close-dialog-panel")
                    .flex()
                    .flex_col()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(HAIRLINE))
                    .bg(rgb(SURFACE))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .id("close-dialog-actions")
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(div().flex_1())
                            .child(dialog_button(
                                DIALOG_CANCEL,
                                "dialog-cancel",
                                DialogChoice::Cancel,
                                false,
                            ))
                            .child(dialog_button(
                                DIALOG_DISCARD,
                                "dialog-discard",
                                DialogChoice::Discard,
                                false,
                            ))
                            .child(dialog_button(
                                DIALOG_SAVE,
                                "dialog-save",
                                DialogChoice::Save,
                                true,
                            )),
                    ),
            )
            .into_any_element()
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
        let split = self.main_split(window, dirty);
        // The dialog renders last so it paints above the shell.
        let dialog = if self.pending_close.is_some() {
            Some(self.close_dialog())
        } else {
            None
        };

        let mut root = div()
            .id("slate-root")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(SURFACE))
            .text_color(rgb(INK))
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_open_folder))
            .on_action(cx.listener(Self::on_new_file))
            .on_action(cx.listener(Self::on_save))
            .on_action(cx.listener(Self::on_mode_split))
            .on_action(cx.listener(Self::on_mode_raw))
            .on_action(cx.listener(Self::on_mode_rendered))
            .on_action(cx.listener(Self::on_quit));
        root = root.child(mode_bar).child(split);
        if let Some(dialog) = dialog {
            root = root.child(dialog);
        }
        root
    }
}
