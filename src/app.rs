//! Application shell view (issue #6): the design-aligned two-column 1:4
//! layout with the centered segmented mode-switcher bar (keycaps inside
//! each button, accent fill on the active mode — decision #1, option C),
//! the minimal document top bar (filename + dirty dot — decision #3,
//! option B), the single-pane document model (decision #8, option A) with
//! the per-file unsaved-changes confirmation dialog (decision #12,
//! option A), and the quiet empty states in both panes (decision #9,
//! option B).
//!
//! Issue #7 extends the explorer pane into the full file-explorer panel
//! (design doc §5.2): an expandable `.md`/`.markdown` directory tree
//! (chevron ▾/▸ + 📁/📄 row glyphs), the loud open-file row state
//! (tint + bold, decision #2 option B) with the amber dirty dot at the
//! row's right edge, and both create-file entry points (persistent
//! header [+ New File] button + folder right-click context menu,
//! decision #11 option C; Escape dismisses the menu). Explorer file
//! clicks route through the shell's [`Self::request_open_file`] so the
//! unsaved-changes confirmation (decision #12) still guards a dirty
//! buffer.
//!
//! Mockup alignment (`designs/slate-md/mockups/`):
//! - `shell-mode-switcher-option-c.html` — 46px mode bar, centered
//!   segment buttons, keycap chips, accent fill on the active mode.
//! - `doc-top-bar-option-b.html` — 38px document bar: bold filename +
//!   8px amber dirty dot, nothing else.
//! - `empty-state-option-b.html` — quiet empty states: muted hints, the
//!   link-style "Open Folder…" action, "— no document —" bar.
//! - `explorer-state-option-b.html` — explorer rows: chevrons, icons,
//!   open-file tint, dirty dot.
//! - `tabs-comparison.html` (Option A) — single document pane: opening a
//!   file replaces the current one; no tab bar.
//!
//! Palette per design doc §6: light theme, blue accent `#2563eb`, dirty
//! amber `#f59e0b`, hairline borders `#e5e7eb`. The close/quit decision
//! logic is pure and unit-tested in the `close_flow` module (no GPUI dependency).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::prelude::*;
use gpui::*;
use gpui_component::input::{Editor, EditorState, InputEvent};
use gpui_component::{h_resizable, resizable_panel, ResizableState};

use crate::doc::Document;
use crate::markdown::{self, Block};
use crate::markdown_render;
use crate::plantuml;
use crate::rendered;
use crate::scroll_sync;
use crate::surfaces;
use crate::view_mode::ViewMode;
use crate::workspace::{self, DirNode};
use crate::{CancelMenu, ModeRaw, ModeRendered, ModeSplit, NewFile, OpenFolder, QuitApp, SaveFile};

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
/// Open-file row label on the dark tint (`#1e3a5f`): near-white so the
/// filename stays readable (issue #31 — tint and text share one theme
/// source and always contrast).
const OPEN_ROW_TEXT_ON_DARK: u32 = 0xf8fafc;
/// Open-file row tint, dark theme (issue #7 acceptance: `#1e3a5f`), in
/// place for the manual theme toggle (decision #7) without further
/// changes in the row renderers.
const OPEN_ROW_TINT_DARK: u32 = 0x1e3a5f;
/// Dialog backdrop: black at 40% (`rgba` takes 0xRRGGBBAA).
const BACKDROP: u32 = 0x00000066;

/// Default explorer share of the window width: 1:4 (20%), the layout
/// fixed by issue #1 and §5.1.
const EXPLORER_FRACTION: f32 = 0.2;
const MIN_EXPLORER: f32 = 160.0;
const MAX_EXPLORER: f32 = 480.0;

/// Row indent: 16px per tree depth (issue #7 mockup: depth-0 folder rows
/// sit at 6px, their files at 22px).
const INDENT_STEP: f32 = 16.0;
const ROW_PAD_LEFT: f32 = 6.0;

/// The folder right-click menu's single entry (decision #11, option C).
const MENU_NEW_FILE: &str = "New File";

// ----- Split Edit preview surface (issue #8; design doc §5.3,
// decision #4 option A) -----------------------------------------------
// The preview *typography* (serif body, 68ch measure cap, heading scale
// — mockup `preview-typography-option-a.html`) lives in `markdown_render`
// now that the issue #2 live renderer owns the column and ships the dark
// palette; only the rendered surface's vertical padding stays here.
/// Vertical padding of the rendered surface (mockup `.rendered`: 40px).
const PREVIEW_PADDING_Y: f32 = 40.0;

/// Syntax-highlighting language of the source editors (issue #9; design
/// doc §5.4): the Markdown grammar of gpui-component's highlighter, colored
/// through the app theme's highlight names. One language for every editor
/// surface (Raw Markdown and the Split Edit editor half) because the
/// editing state — and with it the buffer — is shared.
const EDITOR_LANGUAGE: &str = "markdown";

/// Inline block-edit hint line (issue #10 acceptance copy, verbatim).
/// Note the tension with the acceptance criteria: the hint says
/// "Esc cancel", while the criteria list "Blur / Escape / Ctrl-Cmd+Enter
/// splices source back" — Escape therefore commits the splice and
/// leaves edit mode ("cancel" names leaving the editor).
const BLOCK_EDIT_HINT: &str = "Esc cancel · ⌘↵ apply";

// ----- diagram zoom viewer (issue #12; design doc §5.7, decision #6
// option A) -------------------------------------------------------------
//
// Mockup `diagram-zoom-option-a.html`: dimmed backdrop over the
// document column, centered 720px panel — bar with the diagram label,
// − / percentage / + zoom controls and ✕ Close; body with the PNG
// scaled to `zoom_pct` × the figure width. Escape and ✕ close; the
// backdrop is deliberately not click-dismissed (mockup notes: "one
// Escape/✕ to return").
/// Zoom backdrop: mockup `.overlay` gray-900 at 55% (`rgba` takes 0xRRGGBBAA).
const ZOOM_BACKDROP: u32 = 0x1118278C;
/// Modal bar background (mockup `.mbar`: `#f9fafb`).
const ZOOM_BAR_BG: u32 = 0xf9fafb;
/// Modal panel: mockup `.modal` width 720px; the max height keeps the
/// panel on-screen at 400% zoom (the body scrolls instead).
const ZOOM_PANEL_W: f32 = 720.0;
const ZOOM_PANEL_MAX_H: f32 = 600.0;
/// 100% zoom = the figure-card width diagrams render at in the document
/// column (`markdown_render` COL_MAX); steps of 25%, clamped 25–400%.
const ZOOM_BASE_PX: f32 = 544.0;
const ZOOM_STEP_PCT: u32 = 25;
const ZOOM_MIN_PCT: u32 = 25;
const ZOOM_MAX_PCT: u32 = 400;
const ZOOM_DEFAULT_PCT: u32 = 100;
/// Modal-bar label and control glyphs (mockup `.mbar`: title, `.z` −/+,
/// percentage readout, `.x` "✕ Close").
const ZOOM_LABEL_PLANTUML: &str = "PlantUML diagram";
const ZOOM_LABEL_MERMAID: &str = "Mermaid diagram";
const ZOOM_OUT_GLYPH: &str = "−";
const ZOOM_IN_GLYPH: &str = "+";
const ZOOM_CLOSE_GLYPH: &str = "✕ Close";

/// Zoom percentage after one `dir` click (pure; unit-tested below):
/// ±[`ZOOM_STEP_PCT`] per click, clamped to [`ZOOM_MIN_PCT`]..=[`ZOOM_MAX_PCT`].
fn zoom_step(pct: u32, dir: i32) -> u32 {
    let delta = dir.unsigned_abs() * ZOOM_STEP_PCT;
    if dir < 0 {
        pct.saturating_sub(delta).max(ZOOM_MIN_PCT)
    } else {
        pct.saturating_add(delta).min(ZOOM_MAX_PCT)
    }
}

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

/// A pending folder context menu (issue #7): which folder, and where to
/// anchor it.
#[derive(Clone)]
struct FolderMenu {
    dir: PathBuf,
    at: Point<Pixels>,
}

/// The open diagram zoom viewer (issue #12, decision #6 option A): the
/// rendered PNG snapshot plus the current zoom percentage. The overlay
/// covers the document column; ✕ / Escape close it — the document
/// itself is never touched, so closing restores the previous view by
/// construction.
struct ZoomViewer {
    /// Modal-bar label ("PlantUML diagram" / "Mermaid diagram").
    label: &'static str,
    /// Rendered PNG bytes shown in the modal (frame-snapshot clone).
    image: Arc<[u8]>,
    /// Current zoom percentage; 100 = [`ZOOM_BASE_PX`] figure width.
    zoom_pct: u32,
}

/// The root application view.
pub struct SlateApp {
    /// Handle to this view, cloned into event closures.
    entity: Entity<Self>,
    focus_handle: FocusHandle,
    /// Persists the user's drag sizes for the main 1:4 split.
    resize_state: Entity<ResizableState>,
    /// The shared editing engine behind every editor surface.
    editor_state: Entity<EditorState>,
    /// Scroll state of the Split Edit preview half (issue #8): the
    /// preview pane tracks this handle so the proportional sync (decision
    /// #10) can read user scrolls from it and drive it from the editor.
    preview_scroll: ScrollHandle,
    /// Last known preview offset (f64 px, <= 0), used by the sync to tell
    /// a fresh user scroll from the echo of our own programmatic write.
    seen_preview_y: f64,
    /// Dedicated editor for the Full Rendered pane's inline block
    /// editing (issue #10): holds the raw source of the block being
    /// edited. Separate from [`Self::editor_state`] so the main
    /// buffer's undo history stays clean until the splice commits.
    block_editor: Entity<EditorState>,
    /// Index into the current top-level [`markdown::Block`] list of the
    /// block under inline edit, if any (issue #10).
    editing_block: Option<usize>,
    /// Index of the block under the mouse — reveals the pencil
    /// affordance (issue #10).
    hovered_block: Option<usize>,
    /// Open diagram zoom viewer (issue #12), if any.
    zoom_viewer: Option<ZoomViewer>,
    /// Current document pane mode.
    mode: ViewMode,
    /// The opened workspace folder, if any.
    workspace_root: Option<PathBuf>,
    /// The scanned tree for [`Self::workspace_root`] (issue #7): folders
    /// expand/collapse, only `.md`/`.markdown` files are listed.
    tree: Option<DirNode>,
    /// Directories the user has expanded (the root starts expanded).
    expanded: HashSet<PathBuf>,
    /// Folder targeted by the header [+ New File] button; `None` = root.
    selected_folder: Option<PathBuf>,
    /// The open document. Single-pane model (decision #8, option A):
    /// opening a file replaces it; `None` = the quiet empty state.
    document: Option<Document>,
    /// Set while the unsaved-changes dialog (decision #12) waits for a
    /// choice; `None` = no dialog.
    pending_close: Option<PendingClose>,
    /// Open folder context menu (issue #7), if any.
    folder_menu: Option<FolderMenu>,
    /// Parse cache for the rendered preview (issue #2): the buffer text
    /// the cached blocks were parsed from, plus the parsed block tree.
    /// Live updates ride the existing `InputEvent` subscription — the
    /// preview re-parses whenever the text changes (frame-aligned; a
    /// separate debounce timer is not needed at editor scale).
    parse_cache: Option<(String, Vec<Block>)>,
    /// Local PlantUML pipeline (issue #4): the persistent
    /// `plantuml.jar -pipe` daemon, its SHA-256 cache, and the
    /// per-frame snapshot the rendered preview consumes.
    plantuml: plantuml::PlantumlEngine,
    /// Offline math + Mermaid surfaces (issue #5): the pure-Rust
    /// render worker, its SHA-256 cache, and the per-frame snapshot
    /// the rendered preview consumes.
    surfaces: surfaces::SurfaceEngine,
}

impl SlateApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        // The editing engine outlives mode switches: the same entity backs
        // the Split Edit and Raw Markdown surfaces, so buffer content and
        // undo history survive switching. It is a code-editor state (the
        // theme's monospace face, design doc §5.4/§6) with the Markdown
        // language set, so both source surfaces are syntax-highlighted
        // (issue #9).
        let editor_state =
            cx.new(|cx| EditorState::new(window, cx).language(EDITOR_LANGUAGE));
        // `Editor` mutates `EditorState` as its own entity, so the shell view
        // is not re-rendered automatically while typing. Subscribe to the
        // state's change events and notify, which keeps the document bar's
        // dirty dot — and the explorer's per-row dirty dot (issue #7) —
        // live as the buffer changes.
        cx.subscribe(&editor_state, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        // Issue #8: proportional scroll sync (decision #10). The editor
        // state notifies on every wheel scroll (and on our own
        // programmatic writes), so observing it is the editor→preview
        // half of the sync; the preview→editor half runs from the pane's
        // `on_scroll` listener (see `preview_pane`).
        let preview_scroll = ScrollHandle::new();
        cx.observe(&editor_state, |this, _editor, cx| this.sync_preview_from_editor(cx))
            .detach();
        // Issue #10: the inline block editor of the Full Rendered pane.
        // The `_in` subscription carries the `Window`, so blur and
        // Ctrl/Cmd+Enter (`PressEnter { secondary: true }`) can splice
        // the edited block straight back into the source buffer.
        let block_editor =
            cx.new(|cx| EditorState::new(window, cx).language(EDITOR_LANGUAGE));
        cx.subscribe_in(&block_editor, window, |this, _, ev: &InputEvent, window, cx| {
            let commits = match ev {
                InputEvent::Blur => true,
                InputEvent::PressEnter {
                    secondary: true,
                    ..
                } => true,
                _ => false,
            };
            if commits && this.editing_block.is_some() {
                this.commit_block_edit(window, cx);
            }
        })
        .detach();
        let resize_state = cx.new(|_| ResizableState::default());

        Self {
            entity: cx.entity(),
            focus_handle,
            resize_state,
            editor_state,
            preview_scroll,
            seen_preview_y: 0.0,
            block_editor,
            editing_block: None,
            hovered_block: None,
            zoom_viewer: None,
            mode: ViewMode::SplitEdit,
            workspace_root: None,
            tree: None,
            expanded: HashSet::new(),
            selected_folder: None,
            document: None,
            pending_close: None,
            folder_menu: None,
            parse_cache: None,
            plantuml: plantuml::PlantumlEngine::new(),
            surfaces: surfaces::SurfaceEngine::new(),
        }
    }

    // ----- actions -------------------------------------------------------

    fn on_open_folder(&mut self, _: &OpenFolder, _window: &mut Window, cx: &mut Context<Self>) {
        self.prompt_open_folder(cx);
    }

    fn on_new_file(&mut self, _: &NewFile, window: &mut Window, cx: &mut Context<Self>) {
        self.prompt_new_file(window, cx);
    }

    fn on_save(&mut self, _: &SaveFile, window: &mut Window, cx: &mut Context<Self>) {
        // Issue #10: ⌘S during an inline block edit saves the spliced
        // source, so fold the open edit into the buffer first.
        self.commit_block_edit(window, cx);
        let _ = self.save_active(cx);
    }

    fn on_mode_split(&mut self, _: &ModeSplit, window: &mut Window, cx: &mut Context<Self>) {
        self.set_mode(ViewMode::SplitEdit, window, cx);
    }

    fn on_mode_raw(&mut self, _: &ModeRaw, window: &mut Window, cx: &mut Context<Self>) {
        self.set_mode(ViewMode::RawMarkdown, window, cx);
    }

    fn on_mode_rendered(
        &mut self,
        _: &ModeRendered,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_mode(ViewMode::FullRendered, window, cx);
    }

    /// ⌘Q / Ctrl+Q: confirm first when the document is dirty
    /// (decision #12); otherwise quit immediately.
    fn on_quit(&mut self, _: &QuitApp, window: &mut Window, cx: &mut Context<Self>) {
        // Issue #10: fold an open inline block edit into the buffer
        // before the dirty check so the confirmation sees it.
        self.commit_block_edit(window, cx);
        match decide_close(CloseIntent::Quit, self.document.is_some(), self.is_dirty(cx)) {
            CloseDecision::Proceed => cx.quit(),
            CloseDecision::Confirm(_) => {
                self.pending_close = Some(PendingClose::Quit);
                cx.notify();
            }
        }
    }

    /// Escape closes the diagram zoom viewer when it is open
    /// (issue #12 — the topmost overlay, and the document was never
    /// touched), otherwise dismisses the folder context menu (issue #7,
    /// decision #11) and commits an open inline block edit (issue #10:
    /// "Blur / Escape / Ctrl-Cmd+Enter splices source back" — the hint
    /// line's "cancel" names leaving edit mode; the splice is the
    /// result).
    fn on_cancel_menu(&mut self, _: &CancelMenu, window: &mut Window, cx: &mut Context<Self>) {
        if self.zoom_viewer.is_some() {
            self.close_zoom_viewer(cx);
            return;
        }
        self.commit_block_edit(window, cx);
        self.close_folder_menu(cx);
    }

    /// Native title-bar close (✕), registered in `main.rs` via
    /// [`gpui::Window::on_window_should_close`]. Returning `false`
    /// interrupts the close so the dialog can ask about unsaved changes;
    /// the dialog's Save / Don't Save finishes the quit.
    pub fn on_native_close_request(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // Issue #10: fold an open inline block edit into the buffer
        // before the dirty check.
        self.commit_block_edit(window, cx);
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
    fn set_mode(&mut self, mode: ViewMode, window: &mut Window, cx: &mut Context<Self>) {
        // Issue #10: a keybinding-driven mode switch need not blur the
        // inline block editor first; commit any open edit so the target
        // pane shows the spliced source.
        self.commit_block_edit(window, cx);
        // Issue #12: the zoom viewer belongs to the Full Rendered
        // surface; a mode switch dismisses it.
        self.zoom_viewer = None;
        self.hovered_block = None;
        self.mode = mode;
        cx.notify();
    }

    /// Explorer click: a dirty document confirms before being replaced
    /// (decisions #12 + #8); a clean one just swaps in place.
    fn request_open_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        // Issue #10: fold an open inline block edit into the buffer
        // before the dirty check so the confirmation sees it.
        self.commit_block_edit(window, cx);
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
        self.tree = Some(workspace::scan_tree(&dir));
        self.workspace_root = Some(dir.clone());
        // The root starts expanded; the selection resets to "root" so the
        // header [+ New File] button targets it until another folder is
        // clicked (issue #7).
        self.expanded = HashSet::from([dir]);
        self.selected_folder = None;
        self.folder_menu = None;
        cx.notify();
    }

    /// Click a folder row: toggle its expansion and make it the header
    /// [+ New File] target (issue #7, decision #11).
    fn toggle_folder(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        self.selected_folder = Some(dir.clone());
        if !self.expanded.insert(dir.clone()) {
            self.expanded.remove(&dir);
        }
        cx.notify();
    }

    /// Right-click on a folder row: anchor the context menu at the cursor
    /// (issue #7; `main.rs`-bound Escape dismisses it).
    fn open_folder_menu(&mut self, dir: PathBuf, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.folder_menu = Some(FolderMenu { dir, at });
        cx.notify();
    }

    fn close_folder_menu(&mut self, cx: &mut Context<Self>) {
        if self.folder_menu.take().is_some() {
            cx.notify();
        }
    }

    /// ⌘N: create into the workspace root; the folder-specific entry
    /// points share [`Self::prompt_new_file_in`] (issue #7).
    fn prompt_new_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
    fn prompt_new_file_in(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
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

    fn open_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        // Issue #10: idempotent guard — an inline block edit left open
        // (e.g. reached through the close dialog) is folded into the
        // buffer before the document is swapped.
        self.commit_block_edit(window, cx);
        // Issue #12: the diagram zoom viewer belongs to the document
        // being replaced; dismiss it before the swap.
        self.zoom_viewer = None;
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(_) => return,
        };
        let text = String::from_utf8_lossy(&bytes).into_owned();
        // The open file's folder becomes the header [+ New File] target
        // (issue #7).
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                self.selected_folder = Some(parent.to_path_buf());
            }
        }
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

    // ----- inline block editing (issue #10) --------------------------------

    /// Pencil click on a rendered block: replace only that block with
    /// the in-place raw editor, loaded with the block's source text and
    /// focused (issue #10 acceptance).
    fn start_block_edit(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        // Re-entry guard (issue #3): clicking the block already under
        // edit is a no-op; switching to another block first commits the
        // open edit, so it is spliced into the buffer instead of being
        // dropped when the inline editor reloads.
        if self.editing_block == Some(i) {
            return;
        }
        self.commit_block_edit(window, cx);
        let source = self.editor_text(cx);
        let blocks = self.preview_blocks(cx);
        let Some(block) = blocks.get(i) else {
            return;
        };
        let range = rendered::content_range(&source, block.range().clone());
        let Some(text) = source.get(range).map(str::to_string) else {
            return;
        };
        // `set_value` clears the editor's undo history and emits no
        // change event: opening the editor never dirties anything by
        // itself — only the commit splice does.
        self.block_editor.update(cx, |state, state_cx| {
            state.set_value(text, window, state_cx);
            state.focus(window, state_cx);
        });
        self.editing_block = Some(i);
        self.hovered_block = None;
        cx.notify();
    }

    /// Splice the inline-edited block back into the source at its byte
    /// range and leave edit mode (blur / Escape / Ctrl-Cmd+Enter).
    /// `replace_all` records the whole replacement as one atomic undo
    /// step — the clean undo boundary of the acceptance criteria — and
    /// every byte outside the block range (including the blank-line
    /// separators) is preserved verbatim. Idempotent: a no-op when no
    /// block edit is open.
    fn commit_block_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.editing_block.take() else {
            return;
        };
        self.hovered_block = None;
        let source = self.editor_text(cx);
        let blocks = markdown::parse(&source);
        if let Some(block) = blocks.get(i) {
            let edited = self.block_editor.read(cx).value().to_string();
            let range = rendered::content_range(&source, block.range().clone());
            let new_text = rendered::splice(&source, range, &edited);
            if new_text != source {
                self.editor_state.update(cx, |state, state_cx| {
                    state.replace_all(new_text, window, state_cx);
                });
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
            .on_click(move |_, window, cx| {
                entity.update(cx, |this, cx| this.set_mode(mode, window, cx))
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

    /// Left column (20%): the file explorer panel (issue #7, §5.2) —
    /// the quiet empty state (decision #9, option B) or the persistent
    /// header above the expandable Markdown tree.
    fn explorer_pane(&self, dark: bool, dirty: bool) -> AnyElement {
        let pane = div()
            .id("explorer-pane")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(PANEL_BG))
            .border_r_1()
            .border_color(rgb(HAIRLINE))
            .text_sm()
            .text_color(rgb(INK));

        match &self.workspace_root {
            // No folder open: the quiet empty state alone.
            None => pane.child(self.explorer_empty()).into_any_element(),
            Some(_) => {
                // The open-row tint follows the app theme (the same
                // source as the render palette, decision #7), so tint
                // and row text can never disagree; the dark value
                // (`#1e3a5f`) stays in place for the manual toggle
                // (issue #7 acceptance). Issue #31: OS appearance is
                // NOT a theme source here.
                let tint = if dark {
                    OPEN_ROW_TINT_DARK
                } else {
                    OPEN_ROW_TINT
                };
                pane.child(self.explorer_header())
                    .child(self.tree_scroll(tint, dirty))
                    .into_any_element()
            }
        }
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
            .px_2()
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

    /// Explorer header: the workspace folder's name plus the persistent
    /// [+ New File] button (issue #7, decision #11, option C — the fast
    /// path; the folder context menu is the discoverable path).
    fn explorer_header(&self) -> AnyElement {
        let entity = self.entity.clone();
        let root_name = self
            .workspace_root
            .as_ref()
            .map(|p| {
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| p.to_string_lossy().into_owned())
            })
            .unwrap_or_default();
        let target = self
            .selected_folder
            .clone()
            .or_else(|| self.workspace_root.clone());
        div()
            .id("explorer-header")
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_2()
            .px_2()
            .py_1()
            .child(
                div()
                    .id("explorer-root-name")
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(root_name),
            )
            .child(
                div()
                    .id("explorer-new-file")
                    .text_color(rgb(ACCENT))
                    .cursor_pointer()
                    .child("+ New File")
                    .on_click(move |_, window, cx| {
                        if let Some(dir) = target.clone() {
                            entity.update(cx, |this, cx| {
                                this.prompt_new_file_in(dir, window, cx)
                            });
                        }
                    }),
            )
            .into_any_element()
    }

    /// Scrollable tree container.
    fn tree_scroll(&self, tint: u32, dirty: bool) -> AnyElement {
        let rows: Vec<AnyElement> = match &self.tree {
            Some(tree) => self.tree_rows(tree, 0, tint, dirty),
            None => Vec::new(),
        };
        div()
            .id("explorer-tree")
            .flex_1()
            .flex_col()
            .overflow_y_scroll()
            .px_1()
            .children(rows)
            .into_any_element()
    }

    /// Recursive rows: subdirectories first (each followed by its own
    /// expanded children), then Markdown files — the conventional explorer
    /// order, each group sorted by name / path (`workspace::scan_tree`).
    fn tree_rows(
        &self,
        node: &DirNode,
        depth: usize,
        tint: u32,
        dirty: bool,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        for sub in &node.subdirs {
            rows.push(self.folder_row(sub, depth));
            if self.expanded.contains(&sub.path) {
                rows.extend(self.tree_rows(sub, depth + 1, tint, dirty));
            }
        }
        let open_path = self.document.as_ref().map(|d| d.path.clone());
        for file in &node.files {
            let is_open = open_path.as_ref() == Some(file);
            rows.push(self.file_row(file, depth, is_open, is_open && dirty, tint));
        }
        rows
    }

    /// One folder row (`explorer-state-option-b`): chevron (▾ expanded /
    /// ▸ collapsed) + 📁 icon + name. Left click toggles expansion and
    /// selects the folder as the header [+ New File] target; right click
    /// opens the context menu (decision #11, option C) via `on_aux_click`
    /// — gpui dispatches only left-button clicks to `on_click`, so the
    /// `is_secondary` check inside it would never fire.
    fn folder_row(&self, node: &DirNode, depth: usize) -> AnyElement {
        let entity = self.entity.clone();
        let dir = node.path.clone();
        let entity_menu = entity.clone();
        let dir_menu = dir.clone();
        let expanded = self.expanded.contains(&node.path);
        let name = node.name.clone();
        let indent = ROW_PAD_LEFT + INDENT_STEP * depth as f32;
        div()
            .id(format!("folder-row-{}", node.path.display()))
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .py(px(4.))
            .pl(px(indent))
            .pr(px(ROW_PAD_LEFT))
            .rounded_sm()
            .cursor_pointer()
            .hover(|style| style.bg(rgb(HOVER_WASH)))
            .child(
                div()
                    .id(format!("folder-chevron-{}", node.path.display()))
                    .w(px(10.))
                    .child(if expanded { "▾" } else { "▸" }),
            )
            .child("📁")
            .child(div().id(format!("folder-name-{}", node.path.display())).flex_1().child(name))
            .on_click(move |_, _window, cx| {
                entity.update(cx, |this, cx| this.toggle_folder(dir.clone(), cx))
            })
            .on_aux_click(move |_click, window, cx| {
                let at = window.mouse_position();
                entity_menu.update(cx, |this, cx| {
                    this.open_folder_menu(dir_menu.clone(), at, cx)
                });
            })
            .into_any_element()
    }

    /// One file row (`explorer-state-option-b`): 📄 icon + bare name,
    /// indented 16px per level. The open file's row is loud (tint + bold,
    /// decision #2 option B); a dirty buffer adds the amber dot at the
    /// row's right edge. Clicking opens the file through the shell's
    /// [`Self::request_open_file`] (single-pane model, decision #8: it
    /// replaces the current document; a dirty buffer confirms first).
    fn file_row(
        &self,
        path: &Path,
        depth: usize,
        is_open: bool,
        is_dirty_row: bool,
        tint: u32,
    ) -> AnyElement {
        let entity = self.entity.clone();
        let path = path.to_path_buf();
        let label = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        let indent = ROW_PAD_LEFT + INDENT_STEP * (depth as f32 + 1.0);
        div()
            .id(format!("file-row-{}", path.display()))
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .py(px(4.))
            .pl(px(indent))
            .pr(px(ROW_PAD_LEFT))
            .rounded_sm()
            .cursor_pointer()
            .when(is_open, |this| {
                this.font_weight(FontWeight::BOLD)
                    .bg(rgb(tint))
                    // Issue #31: the open-row label gets an explicit
                    // color guaranteed to contrast with the tint, so it
                    // stays readable whatever the OS/app theme mix.
                    .text_color(rgb(if tint == OPEN_ROW_TINT_DARK {
                        OPEN_ROW_TEXT_ON_DARK
                    } else {
                        INK
                    }))
            })
            .when(!is_open, |this| this.hover(|style| style.bg(rgb(HOVER_WASH))))
            .child("📄")
            .child(div().id(format!("file-name-{}", path.display())).flex_1().child(label))
            .when(is_dirty_row, |this| {
                this.child(
                    div()
                        .id(format!("file-dirty-{}", path.display()))
                        .w(px(7.))
                        .h(px(7.))
                        .rounded_full()
                        .bg(rgb(DIRTY_AMBER)),
                )
            })
            .on_click(move |_, window, cx| {
                entity.update(cx, |this, cx| {
                    this.request_open_file(path.clone(), window, cx)
                })
            })
            .into_any_element()
    }

    /// Right column (80%): the minimal document bar (decision #3,
    /// option B) above the mode pane.
    fn document_column(&self, dirty: bool, preview: Option<AnyElement>) -> AnyElement {
        // Issue #12: the zoom viewer's dimmed backdrop covers the
        // document column (doc bar + body) like the mockup's
        // `.doc`-relative `.overlay`, leaving the mode bar and explorer
        // visible; it paints last so nothing overlaps it.
        let mut column = div()
            .id("document-column")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(SURFACE))
            .child(self.doc_bar(dirty))
            .child(div().id("doc-body").flex_1().child(self.document_body(preview)));
        if self.zoom_viewer.is_some() {
            column = column.child(self.zoom_viewer_overlay());
        }
        column.into_any_element()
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

    /// The mode pane. Issue #2 replaces the Split Edit preview half and
    /// the Full Rendered pane with the live rendered preview; Raw
    /// Markdown keeps the full-width editor. Issue #10 wraps each Full
    /// Rendered block with the hover/pencil inline-edit affordance.
    fn document_body(&self, preview: Option<AnyElement>) -> AnyElement {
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
                .child(preview.expect("preview built for SplitEdit"))
                .into_any_element(),
            ViewMode::RawMarkdown => div()
                .id("doc-pane-raw")
                .size_full()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id("editor-raw")
                        .flex_1()
                        .h_full()
                        .child(Editor::new(&self.editor_state)),
                )
                .into_any_element(),
            ViewMode::FullRendered => div()
                .id("doc-pane-rendered")
                .size_full()
                .child(preview.expect("preview built for FullRendered"))
                .into_any_element(),
        }
    }

    // ----- Split Edit preview pane (issues #2 + #8) -----------------------

    /// The right half of the 1:1 Split Edit split (design doc §5.3):
    /// the live rendered preview (issue #2) hosted in the scroll-synced
    /// surface from issue #8. The buffer is parsed through
    /// [`markdown::parse`] (cached by buffer text — see
    /// [`Self::preview_blocks`]) and rendered as the measure-capped,
    /// mockup-option-A typography column ([`markdown_render::column`]);
    /// re-parsing rides the existing `InputEvent` → notify
    /// subscription, so the preview stays frame-aligned with the buffer.
    ///
    /// Scroll sync (decision #10, proportional): the pane tracks
    /// [`Self::preview_scroll`] and listens for scroll events; user
    /// scrolls map through the shared 0–100% fraction axis onto the
    /// editor (see [`Self::sync_editor_from_preview`]), and editor-side
    /// scrolls arrive via the `cx.observe` subscription installed in
    /// [`Self::new`] (see [`Self::sync_preview_from_editor`]).
    fn preview_pane(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let blocks = self.preview_blocks(cx);
        let dark = gpui_component::Theme::global(cx).mode.is_dark();
        let palette = markdown_render::Palette::for_theme(dark);
        // Issue #4: feed the local PlantUML daemon, fold finished
        // renders into the cache, and wake exactly one extra frame
        // when new images (or failures) landed.
        self.plantuml.ensure_requests(&blocks);
        self.plantuml.poll();
        if self.plantuml.take_done() {
            cx.notify();
        }
        let diagrams = self.plantuml.snapshot();
        // Issue #5: the same feed pattern for the offline math and
        // Mermaid surfaces (pure-Rust worker, SHA-256 cache).
        self.surfaces.ensure_requests(&blocks);
        self.surfaces.poll();
        if self.surfaces.take_done() {
            cx.notify();
        }
        let surf = self.surfaces.snapshot();
        let weak = self.entity.downgrade();
        let column = markdown_render::column(&blocks, &palette, &diagrams, &surf, cx);
        div()
            .id("preview-pane")
            .flex_1()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.preview_scroll)
            .bg(rgb(palette.bg))
            .on_scroll(move |event: &ScrollEvent, window: &mut Window, app_cx: &mut App| {
                // Convert the delta exactly like the pane's internal
                // scroll listener does (lines × window line height), so
                // the predicted offset matches the one the pane applies.
                let delta_y = f64::from(event.delta.pixel_delta(window.line_height()).y);
                let Some(app) = weak.upgrade() else {
                    return;
                };
                app.update(app_cx, |this, cx| this.sync_editor_from_preview(delta_y, cx));
            })
            .child(
                div()
                    .id("preview-surface")
                    .flex()
                    .flex_col()
                    .items_center()
                    .pt(px(PREVIEW_PADDING_Y))
                    .pb(px(PREVIEW_PADDING_Y))
                    .px_4()
                    .child(column),
            )
            .into_any_element()
    }

    /// The Full Rendered pane: the live rendered preview (issue #2) with
    /// issue #10 inline block editing. Hovering a top-level block reveals
    /// a pencil in the left margin; clicking replaces only that block
    /// with an in-place raw editor. No scroll sync: the editor is not
    /// on screen in this mode, so there is nothing to mirror against.
    fn full_rendered_pane(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let blocks = self.preview_blocks(cx);
        let dark = gpui_component::Theme::global(cx).mode.is_dark();
        let palette = markdown_render::Palette::for_theme(dark);
        // Issue #4: same daemon feed as the Split Edit preview, so
        // diagram blocks also render and refresh in Full Rendered mode.
        self.plantuml.ensure_requests(&blocks);
        self.plantuml.poll();
        if self.plantuml.take_done() {
            cx.notify();
        }
        let diagrams = self.plantuml.snapshot();
        // Issue #5: same surface feed as the Split Edit preview.
        self.surfaces.ensure_requests(&blocks);
        self.surfaces.poll();
        if self.surfaces.take_done() {
            cx.notify();
        }
        let surf = self.surfaces.snapshot();
        if blocks.is_empty() {
            return markdown_render::preview(&blocks, &palette, &diagrams, &surf, cx)
                .into_any_element();
        }
        markdown_render::begin_render();
        let entity = self.entity.clone();
        let mut column = markdown_render::measure_column(&palette, cx);
        for (i, block) in blocks.iter().enumerate() {
            column = column
                .child(self.rendered_block_row(
                    i,
                    block,
                    &palette,
                    &entity,
                    &diagrams,
                    &surf,
                    cx,
                ));
        }
        div()
            .id("md-preview")
            .size_full()
            .overflow_y_scroll()
            .bg(rgb(palette.bg))
            .px_4()
            .py(px(PREVIEW_PADDING_Y))
            .flex()
            .flex_col()
            .items_center()
            .child(column)
            .into_any_element()
    }

    /// The buffer's parsed block tree, cached by buffer text (issue #2):
    /// the document re-parses only when the text changed; otherwise the
    /// cached tree is reused (cloned for the renderer). Parsing rides
    /// the render loop — frame-aligned, so no separate debounce timer
    /// is needed at editor scale.
    fn preview_blocks(&mut self, cx: &mut Context<Self>) -> Vec<Block> {
        let text = self.editor_text(cx);
        let cached = self.parse_cache.take();
        match cached {
            Some((cached_text, blocks)) if cached_text == text => {
                self.parse_cache = Some((cached_text, blocks.clone()));
                blocks
            }
            _ => {
                let blocks = markdown::parse(&text);
                self.parse_cache = Some((text, blocks.clone()));
                blocks
            }
        }
    }

    /// Editor-side scroll metrics for the sync: the current offset
    /// (<= 0) and the scrollable distance (content height − viewport
    /// height). Both come from the shared editing engine, which keeps
    /// them authoritative across mode switches.
    fn editor_scroll_metrics(&self, cx: &mut Context<Self>) -> (f64, f64) {
        self.editor_state.update(cx, |state, _| {
            (
                f64::from(state.scroll_y_f64()),
                scroll_sync::max_scroll(
                    state.content_height_f64(),
                    f64::from(state.input_bounds().size.height),
                ),
            )
        })
    }

    /// Sync half 1 (editor → preview): fires on every editor-state
    /// notification — wheel scrolls, programmatic writes, and edits.
    /// The fraction comparison in [`scroll_sync::synced_target`] makes
    /// it a no-op unless the halves actually disagree, which is also
    /// the echo guard against ping-ponging.
    fn sync_preview_from_editor(&mut self, cx: &mut Context<Self>) {
        let (editor_y, editor_max) = self.editor_scroll_metrics(cx);
        let src_fraction = scroll_sync::scroll_fraction(editor_y, editor_max);
        let dst_y = f64::from(self.preview_scroll.offset().y);
        let dst_max = f64::from(self.preview_scroll.max_offset().y);
        match scroll_sync::synced_target(src_fraction, dst_y, dst_max) {
            Some(target) => {
                self.preview_scroll.set_offset(point(px(0.), px(target as f32)));
                self.seen_preview_y = target;
                cx.notify();
            }
            None => self.seen_preview_y = dst_y,
        }
    }

    /// Sync half 2 (preview → editor): fires from the preview pane's
    /// `on_scroll` listener with the event's pixel delta. Proportional
    /// mapping (decision #10): the preview's new offset becomes a 0–1
    /// fraction of its scrollable distance, and the editor moves to the
    /// same fraction of its own.
    fn sync_editor_from_preview(&mut self, delta_y: f64, cx: &mut Context<Self>) {
        let preview_max = f64::from(self.preview_scroll.max_offset().y);
        let handle_y = f64::from(self.preview_scroll.offset().y);
        // The pane's internal scroll listener applies this event's delta
        // during the same bubble dispatch. When the handle has not moved
        // yet, predict with the delta — that keeps the last notch of a
        // gesture correct; otherwise adopt the handle, which also covers
        // scrollbar drags and other external movement.
        let new_y = if (handle_y - self.seen_preview_y).abs() <= scroll_sync::PIXEL_EPS {
            (handle_y + delta_y).clamp(-preview_max, 0.0)
        } else {
            handle_y
        };
        self.seen_preview_y = new_y;

        let src_fraction = scroll_sync::scroll_fraction(new_y, preview_max);
        let (editor_y, editor_max) = self.editor_scroll_metrics(cx);
        let editor_target = scroll_sync::offset_for_fraction(src_fraction, editor_max);
        let delta = editor_target - editor_y;
        if delta.abs() > scroll_sync::PIXEL_EPS {
            // `scroll_by_y_f64` applies immediately (handle + f64 field)
            // and notifies, so the mirrored editor→preview pass reads a
            // consistent offset and its fraction guard stops the bounce.
            let editor_state = self.editor_state.clone();
            editor_state.update(cx, |state, cx| state.scroll_by_y_f64(delta, cx));
        }
        cx.notify();
    }

    // ----- Full Rendered pane (issue #10) -----------------------------------

    /// One block row: hovering reveals the pencil in the left margin
    /// (fixed-width gutter, so the block text never shifts); clicking
    /// swaps this row for the inline raw editor (issue #10 acceptance).
    fn rendered_block_row(
        &self,
        i: usize,
        block: &Block,
        palette: &markdown_render::Palette,
        entity: &Entity<Self>,
        diagrams: &plantuml::Diagrams,
        surfaces: &surfaces::Surfaces,
        cx: &App,
    ) -> AnyElement {
        if self.editing_block == Some(i) {
            return self.inline_block_editor();
        }
        let hovered = self.hovered_block == Some(i);
        // Issue #12: a plantuml/mermaid block with a ready PNG opens
        // the zoom viewer instead of inline editing — and shows no
        // pencil, so the row never suggests an edit it won't perform.
        let diagram = Self::diagram_image(block, diagrams, surfaces);
        let hover_entity = entity.clone();
        let click_entity = entity.clone();
        div()
            .id(format!("rendered-block-{i}"))
            .flex()
            .flex_row()
            .items_start()
            .gap_1()
            .w_full()
            .cursor_pointer()
            .when(hovered, |this| this.bg(rgb(HOVER_WASH)))
            .on_hover(move |hovered, _window, cx| {
                hover_entity.update(cx, |this, cx| {
                    // Only act on the row's own hover transitions, so an
                    // A→B block handoff never clears B's pencil.
                    let changed = if *hovered {
                        this.hovered_block != Some(i)
                    } else {
                        this.hovered_block == Some(i)
                    };
                    if changed {
                        this.hovered_block = if *hovered { Some(i) } else { None };
                        cx.notify();
                    }
                });
            })
            .on_click(move |_, window, cx| {
                click_entity.update(cx, |this, cx| {
                    // Issue #12: diagram rows with a ready PNG open the
                    // zoom viewer; everything else edits in place.
                    this.on_block_click(i, window, cx)
                })
            })
            // Left-margin pencil gutter (issue #10): fixed width so the
            // block text never shifts when the pencil appears.
            .child(
                div()
                    .id(format!("block-pencil-gutter-{i}"))
                    .w(px(18.))
                    .flex_shrink_0()
                    .pt(px(2.))
                    // Issue #12: no pencil on zoomable diagram rows —
                    // their click opens the viewer, not the editor.
                    .when(hovered && diagram.is_none(), |this| {
                        this.child(div().text_color(rgb(MUTED)).child("✎"))
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .child(markdown_render::render_block(
                        block,
                        palette,
                        diagrams,
                        surfaces,
                        cx,
                    )),
            )
            .into_any_element()
    }

    // ----- diagram zoom viewer (issue #12) --------------------------------

    /// The zoomable diagram this block renders, if any: a
    /// `plantuml`/`mermaid` fence whose PNG is ready in the frame's
    /// snapshots. `None` for every other block — and for diagram fences
    /// still rendering or failed, which keep the issue #10
    /// click-to-edit behavior.
    fn diagram_image(
        block: &Block,
        diagrams: &plantuml::Diagrams,
        surfaces: &surfaces::Surfaces,
    ) -> Option<(&'static str, Arc<[u8]>)> {
        let Block::CodeBlock { info, text, .. } = block else {
            return None;
        };
        if plantuml::is_plantuml(info.as_deref()) {
            return match diagrams.view(text) {
                plantuml::DiagramView::Image(bytes) => Some((ZOOM_LABEL_PLANTUML, bytes)),
                _ => None,
            };
        }
        if surfaces::is_mermaid(info.as_deref()) {
            return match surfaces.view(surfaces::SurfaceKind::Mermaid, text) {
                surfaces::RenderView::Image(bytes) => Some((ZOOM_LABEL_MERMAID, bytes)),
                _ => None,
            };
        }
        None
    }

    /// Fresh diagram lookup for the click path: re-parse the buffer and
    /// take fresh engine snapshots, so a diagram that finished rendering
    /// since the last frame is zoomable immediately.
    fn current_diagram_image(
        &mut self,
        i: usize,
        cx: &mut Context<Self>,
    ) -> Option<(&'static str, Arc<[u8]>)> {
        let blocks = self.preview_blocks(cx);
        let block = blocks.get(i)?;
        let diagrams = self.plantuml.snapshot();
        let surfaces = self.surfaces.snapshot();
        Self::diagram_image(block, &diagrams, &surfaces)
    }

    /// Full Rendered row click: a diagram block with a ready PNG opens
    /// the zoom viewer (issue #12); everything else opens inline block
    /// editing (issue #10) — including diagram fences that are still
    /// rendering or failed, whose sources stay editable.
    fn on_block_click(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((label, image)) = self.current_diagram_image(i, cx) {
            self.zoom_viewer = Some(ZoomViewer {
                label,
                image,
                zoom_pct: ZOOM_DEFAULT_PCT,
            });
            cx.notify();
            return;
        }
        self.start_block_edit(i, window, cx);
    }

    /// − button: step the zoom percentage down ([`zoom_step`]).
    fn zoom_out(&mut self, cx: &mut Context<Self>) {
        if let Some(viewer) = &mut self.zoom_viewer {
            viewer.zoom_pct = zoom_step(viewer.zoom_pct, -1);
            cx.notify();
        }
    }

    /// + button: step the zoom percentage up ([`zoom_step`]).
    fn zoom_in(&mut self, cx: &mut Context<Self>) {
        if let Some(viewer) = &mut self.zoom_viewer {
            viewer.zoom_pct = zoom_step(viewer.zoom_pct, 1);
            cx.notify();
        }
    }

    /// ✕ button / Escape: close the viewer. The document was never
    /// modified, so closing simply restores the previous view.
    fn close_zoom_viewer(&mut self, cx: &mut Context<Self>) {
        if self.zoom_viewer.take().is_some() {
            cx.notify();
        }
    }

    /// The inline raw editor replacing one block (issue #10): dashed
    /// accent border, monospace source (the code-editor mode renders
    /// monospace by default), and the acceptance hint line. Blur /
    /// Escape / Ctrl-Cmd+Enter commit the splice back into the source.
    fn inline_block_editor(&self) -> AnyElement {
        div()
            .id("inline-block-edit")
            .flex()
            .flex_col()
            .gap_1()
            .my_2()
            .p_2()
            .rounded_sm()
            .border_1()
            .border_dashed()
            .border_color(rgb(ACCENT))
            .bg(rgb(SURFACE))
            .child(div().min_h(px(48.)).child(Editor::new(&self.block_editor)))
            .child(
                div()
                    .id("inline-block-hint")
                    .text_size(px(11.))
                    .text_color(rgb(MUTED))
                    .child(BLOCK_EDIT_HINT),
            )
            .into_any_element()
    }

    /// Diagram zoom viewer modal (issue #12, decision #6 option A;
    /// mockup `diagram-zoom-option-a.html`): a centered 720px panel —
    /// bar with the diagram label, − / percentage / + zoom controls and
    /// ✕ Close; the body shows the PNG at `zoom_pct` × the figure
    /// width, scrollable when it outgrows the panel. Escape and ✕
    /// close it; the backdrop is deliberately not click-dismissed.
    fn zoom_viewer_overlay(&self) -> AnyElement {
        let Some(viewer) = self.zoom_viewer.as_ref() else {
            return div().id("zoom-viewer-none").into_any_element();
        };
        let entity = self.entity.clone();

        let zoom_button = |id: &'static str, glyph: &'static str, dir: i32| {
            let e = entity.clone();
            div()
                .id(id)
                .px(px(8.))
                .py(px(1.))
                .rounded_sm()
                .border_1()
                .border_color(rgb(CONTROL_BORDER))
                .bg(rgb(SURFACE))
                .text_sm()
                .text_color(rgb(INK))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(HOVER_WASH)))
                .child(glyph)
                .on_click(move |_, _, cx| {
                    e.update(cx, |this, cx| {
                        if dir < 0 {
                            this.zoom_out(cx)
                        } else {
                            this.zoom_in(cx)
                        }
                    })
                })
                .into_any_element()
        };
        let close_button = {
            let e = entity.clone();
            div()
                .id("zoom-close")
                .px(px(8.))
                .py(px(1.))
                .rounded_sm()
                .border_1()
                .border_color(rgb(CONTROL_BORDER))
                .bg(rgb(SURFACE))
                .text_sm()
                .text_color(rgb(INK))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(HOVER_WASH)))
                .child(ZOOM_CLOSE_GLYPH)
                .on_click(move |_, _, cx| e.update(cx, |this, cx| this.close_zoom_viewer(cx)))
                .into_any_element()
        };

        div()
            .id("zoom-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(rgba(ZOOM_BACKDROP))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("zoom-modal")
                    .w(px(ZOOM_PANEL_W))
                    .max_h(px(ZOOM_PANEL_MAX_H))
                    .flex()
                    .flex_col()
                    .rounded(px(10.))
                    .shadow_2xl()
                    .border_1()
                    .border_color(rgb(HAIRLINE))
                    .bg(rgb(SURFACE))
                    .overflow_hidden()
                    .child(
                        div()
                            .id("zoom-modal-bar")
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .px(px(12.))
                            .py(px(8.))
                            .border_b_1()
                            .border_color(rgb(HAIRLINE))
                            .bg(rgb(ZOOM_BAR_BG))
                            .text_sm()
                            .text_color(rgb(INK))
                            .child(div().id("zoom-label").child(viewer.label))
                            .child(zoom_button("zoom-out", ZOOM_OUT_GLYPH, -1))
                            .child(
                                div()
                                    .id("zoom-pct")
                                    .child(format!("{}%", viewer.zoom_pct)),
                            )
                            .child(zoom_button("zoom-in", ZOOM_IN_GLYPH, 1))
                            .child(div().flex_1())
                            .child(close_button),
                    )
                    .child(
                        div()
                            .id("zoom-modal-body")
                            .flex_1()
                            .p(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgb(SURFACE))
                            .overflow_x_scroll()
                            .overflow_y_scroll()
                            .child(
                                img(ImageSource::Image(Arc::new(Image::from_bytes(
                                    ImageFormat::Png,
                                    viewer.image.to_vec(),
                                ))))
                                .w(px(ZOOM_BASE_PX * viewer.zoom_pct as f32 / 100.0)),
                            ),
                    )
                    .into_any_element(),
            )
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
    /// by default, draggable within a usable range. `preview` carries the
    /// issue #2 rendered preview for the modes that show it.
    fn main_split(
        &self,
        window: &mut Window,
        dark: bool,
        dirty: bool,
        preview: Option<AnyElement>,
    ) -> AnyElement {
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
                    .child(self.explorer_pane(dark, dirty)),
            )
            .child(resizable_panel().child(self.document_column(dirty, preview)))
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
    /// Folder context menu overlay (issue #7, decision #11, option C): a
    /// transparent full-window catcher — any click outside dismisses —
    /// plus the panel anchored at the right-click position with the
    /// single "New File" entry, which creates into that folder. Escape
    /// also dismisses (the `CancelMenu` binding).
    fn folder_menu_overlay(&self) -> AnyElement {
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

impl Focusable for SlateApp {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SlateApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dirty = self.is_dirty(cx);
        let mode_bar = self.mode_bar();
        // The rendered preview (issue #2) is built once per frame for the
        // modes that show it; other modes pass `None` and stay
        // allocation-free. Split Edit hosts the live column inside the
        // scroll-synced surface (issue #8); Full Rendered uses the
        // standalone scrolling pane with issue #10 inline block editing.
        let preview = match self.mode {
            ViewMode::SplitEdit => Some(self.preview_pane(cx)),
            ViewMode::FullRendered => Some(self.full_rendered_pane(cx)),
            ViewMode::RawMarkdown => None,
        };
        // Issue #31: one theme source (the app theme toggle, same as the
        // render palette) drives the explorer open-row tint.
        let dark = gpui_component::Theme::global(cx).mode.is_dark();
        let split = self.main_split(window, dark, dirty, preview);
        // The folder context menu (issue #7) renders above the shell; the
        // unsaved-changes dialog renders last so it paints above
        // everything and is never blocked by the menu's click catcher.
        let menu_overlay = if self.folder_menu.is_some() {
            Some(self.folder_menu_overlay())
        } else {
            None
        };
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
            .on_action(cx.listener(Self::on_quit))
            .on_action(cx.listener(Self::on_cancel_menu));
        root = root.child(mode_bar).child(split);
        if let Some(menu) = menu_overlay {
            root = root.child(menu);
        }
        if let Some(dialog) = dialog {
            root = root.child(dialog);
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::zoom_step;

    #[test]
    fn zoom_steps_in_twenty_five_percent_increments() {
        assert_eq!(zoom_step(100, 1), 125);
        assert_eq!(zoom_step(100, -1), 75);
    }

    #[test]
    fn zoom_clamps_at_both_bounds() {
        assert_eq!(zoom_step(400, 1), 400);
        assert_eq!(zoom_step(390, 1), 400);
        assert_eq!(zoom_step(25, -1), 25);
        assert_eq!(zoom_step(30, -1), 25);
    }
}
