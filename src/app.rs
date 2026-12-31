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
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::*;
use gpui_base::input::Position;
use gpui_component::input::{Editor, EditorState, GutterStyle, InputEvent, InputState};
use gpui_component::{ResizableState, Theme, ThemeMode, h_resizable, resizable_panel};

use crate::cli::CliTarget;
use crate::doc::Document;
use crate::editor_highlight;
use crate::editor_theme;
use crate::fs_ops;
use crate::keybindings;
use crate::keymap_layer;
use crate::link_routing::{self, LinkTarget};
use crate::markdown::{self, Block};
use crate::markdown_render;
use crate::markdown_render::ReadingWidth;
use crate::pdf_options::PdfOptions;
use crate::plantuml;
use crate::recent;
use crate::rendered;
use crate::scroll_sync;
use crate::surfaces;
use crate::theme::VariantKind;
use crate::theme_github::{HttpTransport, UreqTransport};
use crate::theme_state::ThemeState;
use crate::theme_watch::{self, WatchDecision, WatchEvent, WatchEventKind};
use crate::ui_state;
use crate::view_mode::ViewMode;
use crate::workspace::{self, DirNode};
use crate::{
    CancelMenu, CloseFile, ExportPdf, ModeRaw, ModeRendered, ModeSplit, NewFile, OpenFolder,
    QuitApp, SaveFile, ToggleExplorer,
};

use crate::close_flow::{
    CloseDecision, CloseIntent, DIALOG_CANCEL, DIALOG_DISCARD, DIALOG_SAVE, DOC_EMPTY_KEYCAP,
    DOC_EMPTY_PREFIX, DOC_EMPTY_SECOND_LINE, DOC_EMPTY_SUFFIX, DOCBAR_NO_DOCUMENT, DialogChoice,
    EXPLORER_EMPTY_ACTION, EXPLORER_EMPTY_HINT, EXPLORER_RECENT_HEADING, PendingClose,
    decide_close, dialog_title,
};

mod block_edit;
mod chrome;
mod customizer_pickers;
mod explorer;
mod file_menu;
mod folder_menu;
mod github_install;
#[cfg(test)]
mod headless_tests;
pub(crate) mod keybinding_table;
mod panes;
mod pdf_flow;
mod pdf_menu;
mod preview_view;
mod search;
mod settings_panel;
#[cfg(test)]
mod tests;
mod theme_customizer;
mod theme_menu;
pub(crate) mod vim_mode;
mod zoom_viewer;

pub(crate) use chrome::*;
pub(crate) use explorer::*;
pub(crate) use folder_menu::*;
pub(crate) use github_install::*;
pub(crate) use panes::*;
pub(crate) use preview_view::*;
pub(crate) use search::*;
pub(crate) use theme_customizer::*;
pub(crate) use theme_menu::*;
pub(crate) use zoom_viewer::*;

/// Issue #58: trailing debounce for the rendered preview. While editor
/// events keep arriving (each stamping `PreviewView::last_edit_at`
/// from the shell's editor-state observer), [`PreviewView::preview_blocks`]
/// reuses the cached parse tree instead of re-running `markdown::parse`
/// per keystroke; a single timer wake — replaced (and thereby
/// cancelled) by each new event, issue #71 — re-renders once editing
/// has paused for at least this long. 180 ms sits inside the issue's
/// 150–200 ms window — long enough to swallow a typing burst, short
/// enough that the settle is imperceptible.
pub(crate) const PREVIEW_DEBOUNCE: Duration = Duration::from_millis(180);

/// Issue #201 (M3, DESIGN Decision 3): the pending action behind the
/// Save / Discard prompt that a dirty keybinding draft shows when
/// closing Settings or reloading would otherwise drop the staged
/// edits silently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PendingKeybindingAction {
    /// The prompt guards closing the Settings panel (ESC, the `⚙`
    /// toggle, or the close button).
    CloseSettings,
    /// The prompt guards re-reading `keybindings.toml` from disk.
    ReloadKeybindings,
}

/// The root application view.
pub struct SlateApp {
    /// Handle to this view, cloned into event closures.
    entity: Entity<Self>,
    focus_handle: FocusHandle,
    /// Persists the user's drag sizes for the main 1:4 split.
    resize_state: Entity<ResizableState>,
    /// Issue #99: the explorer is collapsed (hidden) — toggled by the
    /// mode bar's ☰ button and Ctrl/Cmd+B. Not persisted (issue #99
    /// keeps that out of scope).
    explorer_collapsed: bool,
    /// The shared editing engine behind every editor surface.
    editor_state: Entity<EditorState>,
    /// Issue #81: the per-editor gutter override (line-number colors) for
    /// the active theme variant, refreshed in [`Self::render`] when the
    /// variant changes. `Editor::gutter_style` is per-render — "omitting
    /// this on a later render restores the inherited defaults" (gpui-component
    /// `src/input/editor.rs:60-66`) — so the value cannot live on the
    /// editor state.
    editor_gutter: GutterStyle,
    /// Issue #81: the variant [`Self::editor_gutter`] was built for;
    /// `None` until the first render.
    editor_variant: Option<VariantKind>,
    /// Issue #91: the active theme id [`Self::editor_gutter`] was built
    /// for; `None` until the first render. The gutter override rebuilds
    /// when the variant *or* the selected user theme changes (the theme
    /// slot swaps the palette the gutter reads).
    editor_theme_id: Option<String>,
    /// Issue #71: the Split Edit preview lives in its own cached child
    /// view — keystroke notifies on this view no longer rebuild its
    /// element tree; only the preview view's own notifies do. It owns
    /// the preview scroll handle (issue #8), the parse cache and
    /// trailing debounce (issues #2/#58), the render engines (issues
    /// #4/#5), and the split pane's heading anchors (issue #64).
    preview_view: Entity<PreviewView>,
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
    /// Issue #80: the 13 themed chrome colors resolved from the active
    /// theme variant, refreshed at the top of every [`Render::render`]
    /// — the chrome builders read this instead of the former light-only
    /// `chrome.rs` constants. A variant switch through
    /// `gpui_component::Theme::change` refreshes every window, so the
    /// next frame repaints the chrome *and* the cached `PreviewView`
    /// without a restart (a plain `SlateApp` notify cannot do that).
    theme_colors: ThemeColors,
    /// Issue #133 (design §5.3): the active preview palette, refreshed
    /// at the top of every [`Render::render`] beside
    /// [`Self::theme_colors`] from the same one theme source — the
    /// zoom viewer's modal body paints `preview_palette.bg`, the same
    /// expression the inline `figure_card()` card face paints (#132),
    /// so themed transparent PNGs match the inline rendering
    /// identically (custom themes included), and the backdrop scrim is
    /// variant-aware via `zoom_viewer::zoom_backdrop`.
    preview_palette: markdown_render::Palette,
    /// Open diagram zoom viewer (issue #12), if any.
    zoom_viewer: Option<ZoomViewer>,
    /// Current document pane mode.
    mode: ViewMode,
    /// Issue #97: the reading width preset capping the rendered column
    /// and the figure cards; persisted to `<config>/ui-state.toml`
    /// (`crate::ui_state`) and restored at startup.
    reading_width: ReadingWidth,
    /// Issue #170 (REQ-004): whether `https://` image sources fetch
    /// through the render worker; persisted to `<config>/ui-state.toml`
    /// next to the reading width and restored at startup. Default
    /// `false` — offline-first (ADR-01): no network without the
    /// Settings panel toggle.
    remote_images: bool,
    /// Issue #100: the right-side Settings panel (the `⚙` button) is
    /// open. Deliberately not persisted — like the explorer toggle
    /// (issue #99), the restart state stays minimal.
    settings_open: bool,
    /// Issue #200 (M2, DESIGN §5.2): the inline keybinding capture
    /// state — which action's key cell is `Recording…`, the inline
    /// conflict hint while recording, and the live search filter over
    /// action names (+ its input entity).
    keybinding_capture: crate::keybinding_editor::CaptureState,
    keybinding_capture_hint: Option<String>,
    keybinding_search: String,
    keybinding_search_input: Option<Entity<InputState>>,
    /// Issue #201 (M3, DESIGN Decision 3): the pending Save / Discard
    /// prompt shown while the keybinding draft is dirty and closing
    /// Settings or reloading would otherwise drop the staged edits
    /// silently. Set by `request_close_settings` / `reload_keybindings`;
    /// resolved by `resolve_keybinding_prompt` (Save writes first — a
    /// failed save keeps the prompt for retry — Discard reverts the
    /// live draft to the last saved/loaded state).
    keybinding_prompt: Option<PendingKeybindingAction>,
    /// Issue #100: the user themes scanned when the panel last opened
    /// (the picker's rescan, `theme_menu.rs`); refreshed on every open
    /// so a freshly imported theme shows without a restart.
    settings_themes: Vec<crate::theme::Theme>,
    /// Issue #172: invalid theme files from the Settings rescan — the
    /// feedback area under `Theme Files & Import`.
    settings_invalid: Vec<crate::theme_manage::InvalidFile>,
    /// Issue #172: the last Settings management message (import,
    /// install, export, delete, rescan). Replaced by the next operation.
    /// Issue #199: rendered as the overlay-level footer, visible on
    /// every tab.
    settings_message: Option<String>,
    /// Issue #199: the overlay's active tab (the left vertical nav).
    /// Persists across close/reopen so the customizer's return path and
    /// the GitHub-install flow land back on the tab they left.
    settings_tab: settings_panel::SettingsTab,
    /// Issue #199: set by `open_settings`, consumed by `render` — the
    /// overlay takes keyboard focus once on open so editor keystrokes
    /// cannot leak behind the scrim (the focus guard, D10).
    settings_focus_pending: bool,
    /// Issue #199: recorded when the overlay steals focus — whether the
    /// document editor held it. Consumed by `render` when the overlay
    /// closes: the editor focus is restored so the vim chip guard (and
    /// ordinary editing) resume exactly as before the overlay.
    settings_focus_return: bool,
    /// Issue #205: the XIM/XMODIFIERS environment diagnostic —
    /// refreshed on every `open_settings`, rendered as a quiet warning
    /// row in the General tab. `None` on every non-X11 shape and on a
    /// properly configured X11 session.
    ime_env_warning: Option<String>,
    /// Issue #192 (M2, C4): the active keybindings preset — seeded from
    /// the startup `keybindings.toml` load (`keymap_layer::init` runs
    /// before the window opens, in `main.rs` and the test seed alike);
    /// the Settings Keybindings section selects and persists through it.
    keybinding_preset: keybindings::PresetId,
    /// Issue #192 (M2, C4): the warnings of the last keybindings load —
    /// file-level warnings plus the resolver's duplicate detection; the
    /// Settings warnings row renders them (REQ-007 runtime surfacing).
    keybinding_warnings: Vec<keybindings::Warning>,
    /// The opened workspace folder, if any.
    workspace_root: Option<PathBuf>,
    /// The scanned tree for [`Self::workspace_root`] (issue #7): folders
    /// expand/collapse. Issue #114: every non-hidden file is listed —
    /// the explorer greys the non-Markdown rows instead of hiding them.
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
    /// Open unified right-click context menu (issue #123, extending
    /// the issue-#7 folder menu), if any.
    context_menu: Option<ContextMenu>,
    /// Issue #91: the open theme picker menu, if any — the scanned user
    /// theme list, the per-file rescan errors, and the last operation
    /// message. `None` = menu closed.
    theme_menu: Option<ThemeMenu>,
    /// Issue #148: the open live Theme Customizer (design §2) — the
    /// right-side non-modal panel editing one user theme. `None` =
    /// closed.
    theme_customizer: Option<CustomizerState>,
    /// Issue #174 (REQ-007): OS font families cached for the customizer
    /// font picker. `None` = not loaded yet this session; `Rescan`
    /// clears the cache so the next picker open re-enumerates.
    cached_system_fonts: Option<Vec<String>>,
    /// Issue #149 (REQ-007): the open `Install from GitHub…` form
    /// inside the theme picker — the input and its fetch phase. `None`
    /// = the form is closed; it dies with the picker and a result
    /// landing after the close is dropped.
    github_install: Option<GithubInstallState>,
    /// Issue #149 (REQ-008): the theme id with an `Update` fetch in
    /// flight — `None` = idle (one update runs at a time).
    theme_updating: Option<String>,
    /// Issue #149: the network boundary for the GitHub install/update
    /// workers (design §4 "HTTP testability"). `UreqTransport` in
    /// production; the headless tests inject a scripted mock so every
    /// flow runs 100% offline (REQ-009/REQ-010).
    github_transport: Arc<dyn HttpTransport + Send + Sync>,
    /// Issue #113: the File dropdown (menu bar) is open.
    file_menu_open: bool,
    /// Issue #113: the "Open Recent ▸" submenu inside the File
    /// dropdown is expanded. Reset whenever the dropdown closes.
    recent_submenu_open: bool,
    /// Issue #134: the PDF export options (design §5.4) — persisted
    /// best-effort to `<config>/ui-state.toml` next to the reading
    /// width; the default is `{ LightPrint, A4, Normal, false }`
    /// (decisions #5 and #8).
    pdf_options: PdfOptions,
    /// Issue #134: the PDF export popover (the mode-bar `PDF ▾`
    /// button) is open — mutually exclusive with the File dropdown,
    /// the theme picker, and the context menu.
    pdf_menu_open: bool,
    /// Issue #134: an export is in flight — `Save PDF…` renders its
    /// `Exporting…` state. #135's engine worker owns the reset and
    /// the completion toast; no export completes yet, so nothing
    /// clears this in v1 (the seam is [`SlateApp::on_export_pdf`]).
    pdf_exporting: bool,
    /// Issue #66/#123/#124: the inline explorer input pending — a
    /// new-file prompt, a new-folder prompt, or an in-row rename, with
    /// its single-line input state. `None` = no input open; the OS
    /// new-path dialog is gone.
    pending_inline_input: Option<PendingInlineInput>,
    /// Issue #63: recently opened folders, most recent first — shown
    /// in the explorer empty state and persisted best-effort to the
    /// platform config directory.
    recent: recent::RecentFolders,
    /// Issue #64: heading anchor store for the Full Rendered pane —
    /// wraps the `ScrollHandle` `#md-preview` tracks.
    rendered_store: markdown_render::AnchorStore,
    /// Issue #64: a `#fragment` awaiting its heading, queued together
    /// with the target document's path — set when a local file link
    /// with a fragment is clicked, consumed (scroll + clear) in
    /// `render` only once that exact document is current (the
    /// dirty-close dialog may keep another document open in the
    /// meantime), and dropped by `open_file` when a different document
    /// is opened instead.
    pending_fragment: Option<(PathBuf, String)>,
    /// Issue #126: a search-hit line awaiting its document — queued
    /// when an explorer-search hit is clicked, consumed (caret move)
    /// in `render` only once that exact document is current, and
    /// dropped by `open_file` when a different document is opened
    /// instead. Mirrors [`Self::pending_fragment`] (issue #64).
    pending_line: Option<(PathBuf, usize)>,
    /// Issue #126: the active explorer search (design §5.4, decision
    /// #5) — the scope folder, its filter input, the live query, the
    /// pre-search expansion snapshot, the in-flight scan flag, and the
    /// collected content hits. `None` = search mode closed.
    explorer_search: Option<ExplorerSearchState>,
    /// Issue #126: the single pending content-scan wake while a search
    /// query is active — assigning a new task drops (and thereby
    /// cancels) the previous one, the [`Self::toast_task`] pattern
    /// (issue #114); [`Self::search_scan_generation`] guards the wake
    /// that already landed.
    search_scan_task: Option<Task<()>>,
    /// Issue #126: monotonically increasing scan-generation counter —
    /// a wake applies its hits only while the generation still
    /// matches, so a superseded query, a closed search, or a switched
    /// workspace never paints stale results.
    search_scan_generation: u64,
    /// Issue #114: the shared bottom-right toast, if visible. Set by
    /// `show_toast` (chrome.rs) with an auto-dismiss timer; issues
    /// #115/#116 (drag-and-drop feedback) reuse the same state and
    /// renderer. Issue #125: the notice carries an optional `Undo`
    /// action ([`ToastNotice`]) — the delete flow's dark 5s toast.
    toast: Option<ToastNotice>,
    /// Issue #114: the single pending toast auto-dismiss wake —
    /// assigning a new task drops (and thereby cancels) the previous
    /// one, the pattern `PreviewView::stamp_edit` uses for the preview
    /// debounce (issue #71).
    toast_task: Option<Task<()>>,
    /// Issue #146: the (theme id, font-warning) pair the last
    /// fallback notice announced — [`Self::refresh_font_notice`] toasts
    /// once per theme change instead of every frame.
    font_notice_key: Option<String>,
    /// Issue #125: the in-app undo buffer for the most recent file
    /// delete (design §5.3, decisions #4/#6) — raw bytes for a
    /// lossless restore plus the open-document capture when the
    /// deleted file was the current document (decision #8). Held for
    /// the undo toast's 5s window; expiry or a replacement toast drops
    /// it and the OS trash is the only recovery path.
    delete_undo: Option<DeleteUndo>,
    /// Issue #125: the folder-delete confirm prompt (design §5.3,
    /// decision #4) while its modal is open — `None` = no modal. The
    /// modal renders above the unsaved-changes dialog; `Cancel` or
    /// Escape (`on_cancel_menu`) dismiss it without deleting, the red
    /// `Delete` button runs `confirm_folder_delete`.
    pending_folder_delete: Option<FolderDeletePrompt>,
    /// Issue #115: the explorer drop target currently highlighted during
    /// an external drag — the folder path of the hovered `folder_row`,
    /// or the workspace root while `explorer_header` is hovered. Set by
    /// `begin_external_drag_hover` (explorer.rs) from drag-hovered mouse
    /// moves; cleared on drop, and by the render-time sweep that notices
    /// the platform drag ended without one.
    drop_hover: Option<PathBuf>,
    /// Issue #115: the single pending auto-expand wake while a drag
    /// hovers a collapsed folder row — assigning a new task drops (and
    /// thereby cancels) the previous one, the same pattern as
    /// [`Self::toast_task`].
    drop_hover_task: Option<Task<()>>,
    /// Issue #150 (design §3): the themes-directory watcher handle —
    /// keeping it alive keeps the OS watch. `None` when the directory
    /// could not be watched (best-effort, like every config-dir
    /// feature); the manual `Rescan` path stays available either way.
    theme_watch: Option<theme_watch::ThemeWatcher>,
    /// Issue #150: the watcher channel's sender (shared with the OS
    /// watcher's callback) — [`Self::inject_theme_watch_event`] (the
    /// headless-test seam) pushes events through it.
    theme_watch_tx: Option<Arc<Mutex<Sender<WatchEvent>>>>,
    /// Issue #150: the watcher channel's receiver — the debounced pump
    /// task drains it every
    /// [`WATCH_DEBOUNCE`](theme_watch::WATCH_DEBOUNCE).
    theme_watch_rx: Option<Receiver<WatchEvent>>,
    /// Issue #150: the single pump task — a `spawn_in` loop armed once
    /// at startup; the field keeps the `Task` alive for the app's
    /// lifetime (the [`Self::toast_task`] ownership pattern).
    theme_watch_task: Option<Task<()>>,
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
        let editor_state = cx.new(|cx| EditorState::new(window, cx).language(EDITOR_LANGUAGE));
        // Issue #72: the app-owned highlighter parses with the same scopes,
        // names, and fold candidates as the built-in syntect backend, but
        // runs the full parse as a debounced background task for every
        // document size, so typing no longer reparses the document on the
        // UI thread.
        editor_state.update(cx, |state, cx| {
            state.set_highlighter_factory(editor_highlight::factory(), cx);
        });
        // `Editor` mutates `EditorState` as its own entity, so the shell view
        // is not re-rendered automatically while typing. Subscribe to the
        // state's change events and notify, which keeps the document bar's
        // dirty dot — and the explorer's per-row dirty dot (issue #7) —
        // live as the buffer changes. Issue #71: the preview debounce
        // stamping moved to the `cx.observe` below — it also fires for IME
        // preedit updates, which emit no `InputEvent`.
        cx.subscribe(&editor_state, |_, _, _: &InputEvent, cx| {
            cx.notify();
        })
        .detach();
        // Issue #8: proportional scroll sync (decision #10). The editor
        // state notifies on every wheel scroll (and on our own
        // programmatic writes), so observing it is the editor→preview
        // half of the sync; the preview→editor half runs from the pane's
        // `on_scroll` listener (see `PreviewView::render`). Issue #71:
        // the same observer stamps the preview debounce, so IME preedit
        // rides the same trailing wake as committed changes.
        cx.observe(&editor_state, |this, _editor, cx| {
            this.sync_preview_from_editor(cx);
            this.note_editor_notified(cx);
        })
        .detach();
        // Issue #10: the inline block editor of the Full Rendered pane.
        // The `_in` subscription carries the `Window`, so blur and
        // Ctrl/Cmd+Enter (`PressEnter { secondary: true }`) can splice
        // the edited block straight back into the source buffer.
        let block_editor = cx.new(|cx| EditorState::new(window, cx).language(EDITOR_LANGUAGE));
        // Issue #72: same background-parse highlighter as `editor_state`.
        block_editor.update(cx, |state, cx| {
            state.set_highlighter_factory(editor_highlight::factory(), cx);
        });
        cx.subscribe_in(
            &block_editor,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                let commits = match ev {
                    InputEvent::Blur => true,
                    InputEvent::PressEnter {
                        secondary: true, ..
                    } => true,
                    _ => false,
                };
                if commits && this.editing_block.is_some() {
                    this.commit_block_edit(window, cx);
                }
            },
        )
        .detach();
        let resize_state = cx.new(|_| ResizableState::default());
        // Issue #71: the Split Edit preview is a cached child view of
        // this shell — it shares the editing engine and owns the
        // preview scroll handle, parse cache, debounce, render
        // engines, and heading anchors. The weak shell handle keeps
        // the ownership graph acyclic.
        let app_handle = cx.entity().downgrade();
        let preview_view = cx.new(|cx| PreviewView::new(app_handle, editor_state.clone(), cx));

        let mut app = Self {
            entity: cx.entity(),
            focus_handle,
            resize_state,
            explorer_collapsed: false,
            editor_state,
            editor_gutter: GutterStyle::default(),
            editor_variant: None,
            editor_theme_id: None,
            preview_view,
            seen_preview_y: 0.0,
            block_editor,
            editing_block: None,
            hovered_block: None,
            // Issue #80: seed from the active variant (main.rs installs
            // the gpui-component theme before the window opens); every
            // `render` refreshes it from the one theme source.
            theme_colors: ThemeColors::active(cx),
            // Issue #133: same seed/refresh contract as `theme_colors`
            // — the zoom viewer reads this snapshot per frame.
            preview_palette: markdown_render::Palette::for_variant(editor_theme::active_variant(
                cx,
            )),
            zoom_viewer: None,
            mode: ViewMode::SplitEdit,
            // Issue #97: restore the persisted reading width; a
            // missing, unreadable, or invalid `ui-state.toml` (or an
            // unresolvable config dir) keeps the `Wide` default — the
            // `theme-state.toml` best-effort contract.
            reading_width: match recent::config_dir() {
                Some(dir) => ui_state::UiState::load(&dir)
                    .map(|state| state.reading_width)
                    .unwrap_or_default(),
                None => ReadingWidth::default(),
            },
            // Issue #170: the persisted remote-images setting — the
            // same best-effort contract; a missing, unreadable, or
            // invalid file (or an unresolvable config dir) keeps the
            // offline-first `false` default (ADR-01).
            remote_images: match recent::config_dir() {
                Some(dir) => ui_state::UiState::load(&dir)
                    .map(|state| state.remote_images)
                    .unwrap_or_default(),
                None => false,
            },
            // Issue #134: the persisted PDF export options — the same
            // best-effort contract as the reading width above: a
            // missing, unreadable, or invalid file (or an unresolvable
            // config dir) keeps the `{ LightPrint, A4, Normal, false }`
            // default (design §5.4, decisions #5 and #8).
            pdf_options: match recent::config_dir() {
                Some(dir) => ui_state::UiState::load(&dir)
                    .map(|state| state.pdf)
                    .unwrap_or_default(),
                None => PdfOptions::default(),
            },
            pdf_menu_open: false,
            pdf_exporting: false,
            // Issue #100: the Settings panel starts closed; its theme
            // list fills on the first open.
            settings_open: false,
            keybinding_capture: crate::keybinding_editor::CaptureState::default(),
            keybinding_capture_hint: None,
            keybinding_search: String::new(),
            keybinding_search_input: None,
            keybinding_prompt: None,
            settings_themes: Vec::new(),
            settings_invalid: Vec::new(),
            settings_message: None,
            settings_tab: settings_panel::SettingsTab::General,
            settings_focus_pending: false,
            settings_focus_return: false,
            // Issue #205: the XIM environment diagnostic — refreshed
            // by `open_settings` (seeded empty; nothing renders until
            // an X11 session without a valid XMODIFIERS opens it).
            ime_env_warning: None,
            // Issue #192 (M2, C2): mirror the keymap layer's startup
            // state — `keymap_layer::init` ran before the window opened
            // (main.rs; the headless seed mirrors it), so these fields
            // hold the loaded preset and warnings. With no file (first
            // run, F6) they are the silent `Default` with no warnings.
            keybinding_preset: keymap_layer::active_preset(),
            keybinding_warnings: keymap_layer::active_warnings(),
            workspace_root: None,
            tree: None,
            expanded: HashSet::new(),
            selected_folder: None,
            document: None,
            pending_close: None,
            context_menu: None,
            theme_menu: None,
            // Issue #148: the live customizer starts closed.
            theme_customizer: None,
            cached_system_fonts: None,
            // Issue #149: the GitHub install form starts closed, no
            // update runs at boot, and the production transport is the
            // ureq client — the network is touched only by an explicit
            // install/selection/update click (REQ-009).
            github_install: None,
            theme_updating: None,
            github_transport: Arc::new(UreqTransport),
            // Issue #113: the File menu and its recent submenu start
            // closed.
            file_menu_open: false,
            recent_submenu_open: false,
            pending_inline_input: None,
            // Issue #63: load the recent-folders list at startup; an
            // unresolvable config dir (or missing/invalid file) leaves
            // the list empty.
            recent: match recent::config_dir() {
                Some(dir) => recent::RecentFolders::load(&dir),
                None => recent::RecentFolders::default(),
            },
            rendered_store: markdown_render::AnchorStore::new(ScrollHandle::new()),
            pending_fragment: None,
            pending_line: None,
            explorer_search: None,
            search_scan_task: None,
            search_scan_generation: 0,
            toast: None,
            toast_task: None,
            font_notice_key: None,
            delete_undo: None,
            pending_folder_delete: None,
            drop_hover: None,
            drop_hover_task: None,
            // Issue #150: the theme watcher starts disarmed —
            // `start_theme_watch` arms it right below.
            theme_watch: None,
            theme_watch_tx: None,
            theme_watch_rx: None,
            theme_watch_task: None,
        };
        // Issue #150 (design §3): arm the themes-directory watcher and
        // its debounced pump before the first frame.
        app.start_theme_watch(window, cx);
        app
    }

    /// Issue #117: startup constructor with the optional CLI target
    /// `main` validated before GPUI started. `Some(target)` applies it
    /// the same way the UI would: the canonical root becomes the
    /// workspace root (recorded in [`recent::RecentFolders`] through
    /// [`Self::set_workspace_root`]) and the Markdown file, when
    /// present, opens in the document pane. `None` is exactly
    /// [`Self::new`].
    pub fn new_with_target(
        window: &mut Window,
        cx: &mut Context<Self>,
        target: Option<CliTarget>,
    ) -> Self {
        let mut app = Self::new(window, cx);
        if let Some(target) = target {
            app.set_workspace_root(target.root, cx);
            if let Some(file) = target.file {
                app.open_file(file, window, cx);
            }
        }
        app
    }

    // ----- Issue #150: theme hot-reload wiring (design §3) --------------

    /// Issue #150 (design §3): start the themes-directory watcher and
    /// arm the debounced pump task. Best-effort like every config-dir
    /// feature: an unresolvable or unwatchable directory leaves the app
    /// on the manual `Rescan` path unchanged. The pump samples the
    /// channel every [`WATCH_DEBOUNCE`](theme_watch::WATCH_DEBOUNCE),
    /// so an external editor's save burst coalesces into one processing
    /// pass; each pass reads the files' *current* bytes, which makes a
    /// mid-burst pass harmless (the `PreviewView::stamp_edit`
    /// rationale, issue #71). The task rides `spawn_in` so every pass
    /// holds the `Window` the customizer's input resync needs.
    fn start_theme_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dir) = crate::theme_manage::themes_dir() else {
            return;
        };
        let _ = std::fs::create_dir_all(&dir);
        // The OS watch is best-effort; the channel and the pump always
        // start, so the decision matrix never depends on the kernel
        // watch being available (and the test seam stays deterministic
        // even when a long test run exhausts the per-user inotify
        // instance cap).
        let (watcher, tx, rx) = theme_watch::start(&dir);
        self.theme_watch = watcher;
        self.theme_watch_tx = Some(tx);
        self.theme_watch_rx = Some(rx);
        self.theme_watch_task = Some(cx.spawn_in(window, async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(theme_watch::WATCH_DEBOUNCE)
                    .await;
                let _ = cx.update(|window, app_cx| {
                    let _ = weak.update(app_cx, |this, app_cx| {
                        this.drain_theme_watch(window, app_cx);
                    });
                });
            }
        }));
    }

    /// Issue #150 test seam (the `inject_github_transport` pattern,
    /// #149): push a watcher event without waiting for the OS watcher —
    /// headless tests drive the decision matrix deterministically.
    #[cfg(test)]
    pub(crate) fn inject_theme_watch_event(&mut self, event: WatchEvent) {
        let Some(tx) = &self.theme_watch_tx else {
            return;
        };
        if let Ok(tx) = tx.lock() {
            let _ = tx.send(event);
        }
    }

    /// Issue #150: one pump pass — drain the watcher channel and run
    /// every queued event through [`Self::process_theme_watch_event`].
    fn drain_theme_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let events: Vec<WatchEvent> = match self.theme_watch_rx.as_ref() {
            Some(rx) => rx.try_iter().collect(),
            None => return,
        };
        for event in &events {
            self.process_theme_watch_event(event, window, cx);
        }
    }

    /// Issue #150 (design §3): one event through the pure
    /// [`theme_watch::decide`] matrix over the live app state, then the
    /// decided action.
    fn process_theme_watch_event(
        &mut self,
        event: &WatchEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dir) = crate::theme_manage::themes_dir() else {
            return;
        };
        let Some(id) = theme_watch::theme_id_from_path(&event.path) else {
            return;
        };
        let customizer_view =
            self.theme_customizer
                .as_ref()
                .map(|state| theme_watch::CustomizerWatchView {
                    theme_id: state.theme_id.clone(),
                    dirty: state.dirty,
                });
        let file_bytes = match event.kind {
            WatchEventKind::Changed => std::fs::read(&event.path).ok(),
            WatchEventKind::Removed => None,
        };
        let last_saved_hash = self
            .theme_customizer
            .as_ref()
            .and_then(|state| state.last_saved_hash);
        let active_id = crate::theme::active_user_theme().map(|theme| theme.id);
        let decision = theme_watch::decide(
            event,
            &dir,
            active_id.as_deref(),
            customizer_view.as_ref(),
            file_bytes.as_deref(),
            last_saved_hash,
        );
        match decision {
            WatchDecision::Ignore => {}
            WatchDecision::RescanAndApplyActive => self.watch_rescan_and_apply(&dir, &id, cx),
            WatchDecision::FallbackBuiltin => self.watch_fallback_builtin(&dir, cx),
            WatchDecision::ReloadCustomizer => self.reload_from_disk(window, cx),
            WatchDecision::Conflict => self.watch_raise_conflict(&event.path, cx),
        }
    }

    /// Issue #150 / REQ-005: refresh the open list surfaces, and when
    /// the changed file serves the active slot, swap in the new content
    /// — or keep the last valid theme applied and toast the parser's
    /// field/line details (an invalid external edit never blanks the
    /// UI). The 200 ms pump lands the repaint well inside the 1-second
    /// acceptance window.
    fn watch_rescan_and_apply(&mut self, dir: &Path, id: &str, cx: &mut Context<Self>) {
        if self.theme_menu.is_some() {
            self.rescan_themes(cx);
        }
        if self.settings_open {
            let out = crate::theme_manage::rescan(dir);
            self.settings_themes = out.themes;
            self.settings_invalid = out.invalid;
        }
        let serves_active = crate::theme::active_user_theme().is_some_and(|theme| theme.id == id);
        if !serves_active {
            return;
        }
        let path = crate::theme_manage::theme_file_path(dir, id);
        match std::fs::read_to_string(&path) {
            Ok(text) => match crate::theme::Theme::from_toml(&text) {
                Ok(theme) => {
                    crate::theme::set_active_user_theme(Some(theme));
                    self.refresh_theme(cx);
                }
                Err(errors) => {
                    self.show_toast(
                        format!(
                            "theme {id:?} changed but did not validate — keeping the last valid version: {}",
                            errors.join("; ")
                        ),
                        cx,
                    );
                }
            },
            Err(err) => {
                self.show_toast(format!("theme {id:?} could not be reloaded: {err}"), cx);
            }
        }
    }

    /// Issue #150 / REQ-005: the active theme file was deleted — fall
    /// back to the built-in cleanly and explain why through the toast.
    fn watch_fallback_builtin(&mut self, dir: &Path, cx: &mut Context<Self>) {
        crate::theme::set_active_user_theme(None);
        self.refresh_theme(cx);
        if self.theme_menu.is_some() {
            self.rescan_themes(cx);
        }
        if self.settings_open {
            let out = crate::theme_manage::rescan(dir);
            self.settings_themes = out.themes;
            self.settings_invalid = out.invalid;
        }
        self.show_toast(
            "the active theme file was deleted — fell back to the built-in theme",
            cx,
        );
    }

    // ----- actions -------------------------------------------------------

    pub(crate) fn on_save(&mut self, _: &SaveFile, window: &mut Window, cx: &mut Context<Self>) {
        // Issue #200 (DESIGN §5.2): while a keybinding cell records,
        // Ctrl-S must never save the Markdown document by accident.
        // Review G2: the guard only applies while the Settings overlay
        // is open — a stale recording state must never silently swallow
        // document saves once Settings has closed.
        if self.keybinding_capture.recording().is_some() && self.settings_open {
            return;
        }
        // Issue #201 (M3, DESIGN Decision 3): while the Settings
        // overlay is open on the Keybindings tab, Ctrl-S / Cmd-S is
        // the keybindings save — not the document's SaveFile. Review
        // G1 (PR #209): the #199 tab overlay narrows this to the
        // active tab — on any other tab SaveFile keeps its document
        // meaning.
        if self.settings_open && self.settings_tab == settings_panel::SettingsTab::Keybindings {
            self.save_keybindings(cx);
            return;
        }
        // Issue #10: ⌘S during an inline block edit saves the spliced
        // source, so fold the open edit into the buffer first.
        self.commit_block_edit(window, cx);
        let _ = self.save_active(cx);
    }

    /// Issue #113: the Close File action — ⌘W / Ctrl+W and the File
    /// menu's "Close File" row. A dirty document confirms first
    /// (decision #12, extended by issue #113); a clean one returns to
    /// the document empty state; with no document open the action is a
    /// no-op (the menu row renders disabled regardless).
    pub(crate) fn on_close_file(
        &mut self,
        _: &CloseFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Same fold-first contract as [`Self::on_quit`]: the dirty
        // check must see an open inline block edit.
        self.commit_block_edit(window, cx);
        match decide_close(
            CloseIntent::CloseDocument,
            self.document.is_some(),
            self.is_dirty(cx),
        ) {
            CloseDecision::Proceed => {
                if self.document.is_some() {
                    self.close_document(window, cx);
                }
            }
            CloseDecision::Confirm(_) => {
                self.pending_close = Some(PendingClose::CloseDocument);
                cx.notify();
            }
        }
    }

    fn on_mode_split(&mut self, _: &ModeSplit, window: &mut Window, cx: &mut Context<Self>) {
        self.set_mode(ViewMode::SplitEdit, window, cx);
    }

    fn on_mode_raw(&mut self, _: &ModeRaw, window: &mut Window, cx: &mut Context<Self>) {
        self.set_mode(ViewMode::RawMarkdown, window, cx);
    }

    fn on_mode_rendered(&mut self, _: &ModeRendered, window: &mut Window, cx: &mut Context<Self>) {
        self.set_mode(ViewMode::FullRendered, window, cx);
    }

    /// Escape closes an open inline explorer input first (issue #66 —
    /// the input is the most immediate UI element and Escape cancels
    /// it without creating a file; issue #123 extends this to the
    /// in-row rename input), then the diagram zoom viewer when
    /// it is open (issue #12 — the topmost overlay, and the document
    /// was never touched), otherwise dismisses the unified context
    /// menu (issue #123, extending the issue-#7 folder menu), the
    /// theme picker (issue #91), or the
    /// File menu (issue #113) and commits an open inline block edit
    /// (issue #10: "Blur / Escape / Ctrl-Cmd+Enter splices source back"
    /// — the hint line's "cancel" names leaving edit mode; the splice
    /// is the result). Issue #213 extends the bottom of the stack: an
    /// open editor search panel closes last, focus returning to the
    /// editor.
    fn on_cancel_menu(&mut self, _: &CancelMenu, window: &mut Window, cx: &mut Context<Self>) {
        if self.cancel_inline_input(cx) {
            return;
        }
        // Issue #149: the GitHub install form's input takes Escape
        // before the picker it renders in — the form closes, the
        // picker stays open.
        if self.cancel_github_install(cx) {
            return;
        }
        // Issue #125: the folder-delete confirm modal dismisses on
        // Escape without deleting (design §5.3 — `Cancel` and Escape
        // are its two dismissal paths). It paints above every other
        // overlay, so it takes Escape before the zoom viewer and the
        // rest of the stack.
        if self.pending_folder_delete.take().is_some() {
            cx.notify();
            return;
        }
        // Issue #126: the explorer search filter closes on Escape once
        // the inline input has had its turn — the pre-search expansion
        // snapshot is restored over the auto-expansions.
        if self.explorer_search.is_some() {
            self.close_search(cx);
            return;
        }
        if self.zoom_viewer.is_some() {
            self.close_zoom_viewer(cx);
            return;
        }
        // Issue #100 item 4: the Settings panel closes on Escape once
        // the earlier items (new-file input, zoom viewer) have had
        // their turn; the remaining cleanups below keep their order —
        // each is a no-op when its element is not open.
        // Issue #173 (REQ-006): layered Escape. An inner customizer
        // popover closes first; an open customizer with no popover is
        // left alone so Escape cannot discard unsaved theme edits.
        // Settings still closes on Escape when the customizer is shut.
        if self.theme_customizer.is_some() {
            if self
                .theme_customizer
                .as_ref()
                .is_some_and(|state| state.active_popover.is_some())
            {
                self.close_customizer_popover(cx);
            }
            return;
        }
        // Issue #200 (M2, DESIGN §5.2): an in-flight keybinding capture
        // cancels on Escape before the Settings overlay closes — one
        // Escape cancels the capture, a second closes the overlay.
        if self.keybinding_capture.recording().is_some() {
            self.cancel_keybinding_capture(cx);
            return;
        }
        // Issue #213 (review G1): capture the higher-priority overlay
        // state before the cleanup sweep — Settings, the inline block
        // edit, and the menus/popovers each consume this Escape, and
        // none of them early-returns (`request_close_settings` may even
        // keep Settings open behind a dirty-draft Save/Discard prompt),
        // so the editor search close below must not run alongside them:
        // one Escape dismisses only the topmost overlay.
        let higher_overlay_open = self.settings_open
            || self.editing_block.is_some()
            || self.context_menu.is_some()
            || self.theme_menu.is_some()
            || self.file_menu_open
            || self.pdf_menu_open;
        if self.settings_open {
            // Issue #201 (M3): a dirty keybinding draft prompts
            // Save / Discard instead of closing silently.
            self.request_close_settings(cx);
        }
        self.commit_block_edit(window, cx);
        self.close_context_menu(cx);
        self.close_theme_menu(cx);
        // Issue #113: the File dropdown (and its recent submenu) closes
        // with the other overlays.
        self.close_file_menu(cx);
        // Issue #134: the PDF export popover closes with the rest.
        self.close_pdf_menu(cx);
        // Issue #213: the editor search panel (Ctrl+F / Cmd+F) sits at
        // the bottom of the overlay stack — it closes only when no
        // higher-priority overlay took this Escape
        // (`higher_overlay_open` above; review G1). When an editor
        // search session is open — whether focus is in the panel's
        // search input or has returned to the document editor (clicking
        // a match moves focus out of the panel) — Escape closes the
        // session and focuses the editor, the contract of the panel's
        // own hide path (`SearchPanel::hide_with_focus` in
        // gpui-component). The panel's built-in `Escape` listener
        // never receives the key: `main.rs` registers `CancelMenu`
        // for `escape` after `gpui_component::init` registered the
        // base `Escape` binding, and same-depth keymap ties resolve to
        // the later registration — so this handler must end the search
        // itself.
        let search_open = self.editor_state.read(cx).search_session().open;
        if search_open && !higher_overlay_open {
            self.editor_state.update(cx, |state, state_cx| {
                state.close_search(state_cx);
                state.focus(window, state_cx);
            });
        }
    }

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
        // Issue #58/#71: the preview must reflect the buffer immediately
        // on a mode switch — clear the debounce window so the next
        // render parses instead of reusing a stale tree, and notify the
        // cached preview view (entering Split Edit must re-render it;
        // the buffer may have changed while it was away).
        self.preview_view.update(cx, |pv, cx| {
            pv.last_edit_at = None;
            cx.notify();
        });
        // Issue #64: a fragment queued for a document that never opened
        // (the close dialog was dismissed, or the target has no
        // heading) must not fire on the next document.
        self.pending_fragment = None;
        cx.notify();
    }

    /// Issue #97: the reading width preset setter — the contract the
    /// headless tests drive and the (out-of-scope) Settings panel will
    /// call: store the preset, persist it best-effort to
    /// `<config>/ui-state.toml` (a failed save never blocks the change
    /// — the `ThemeState` contract), and redraw both preview surfaces
    /// at once. The cached `PreviewView` only rebuilds on its own
    /// notifies (issue #71), so it gets a direct notify like
    /// [`Self::set_mode`] issues; the shell notify repaints the Full
    /// Rendered pane.
    fn set_reading_width(&mut self, width: ReadingWidth, cx: &mut Context<Self>) {
        self.reading_width = width;
        if let Some(dir) = recent::config_dir() {
            let state = ui_state::UiState {
                reading_width: width,
                // Issue #134: the PDF options ride along — `save`
                // writes the whole state file.
                pdf: self.pdf_options,
                // Issue #170: the remote-images setting rides along
                // too — same whole-file contract.
                remote_images: self.remote_images,
            };
            let _ = state.save(&dir);
        }
        self.preview_view.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    /// Issue #170 (REQ-004): the Settings panel's remote-images
    /// toggle. Stores the value, persists it best-effort to
    /// `<config>/ui-state.toml` (the [`Self::set_reading_width`]
    /// contract — a failed save never blocks the change), and redraws
    /// both preview surfaces: the cached `PreviewView` gets a direct
    /// notify, the shell notify repaints the Full Rendered pane. A
    /// no-op when the value is unchanged. The engine needs no cache
    /// surgery on a flip: gated remote destinations record no
    /// failure entry (issue #170's snapshot gate), so flipping the
    /// setting on simply submits the fetches on the next frame.
    pub(crate) fn set_remote_images(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if enabled == self.remote_images {
            return;
        }
        self.remote_images = enabled;
        if let Some(dir) = recent::config_dir() {
            let state = ui_state::UiState {
                reading_width: self.reading_width,
                pdf: self.pdf_options,
                remote_images: enabled,
            };
            let _ = state.save(&dir);
        }
        self.preview_view.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    /// Issue #82 (decision #16; design §6.1/§6.4): the single Light|Dark
    /// control. The switch runs the documented contract — `Theme::change`
    /// reloads the registered config and refreshes every window (the
    /// cached `PreviewView` included), then `apply_active_editor_theme`
    /// re-applies the #81 editor/syntax overrides the change just
    /// reloaded over. A click on the active cell is a no-op. The variant
    /// persists best-effort (§6.3): a failed save never blocks the
    /// switch, and an unresolvable config dir keeps the state in memory
    /// only — the global theme mode *is* that in-memory state.
    pub(crate) fn set_variant(&mut self, variant: VariantKind, cx: &mut Context<Self>) {
        if editor_theme::active_variant(cx) == variant {
            return;
        }
        let mode = match variant {
            VariantKind::Light => ThemeMode::Light,
            VariantKind::Dark => ThemeMode::Dark,
        };
        Theme::change(mode, None, cx);
        editor_theme::apply_active_editor_theme(cx);
        if let Some(dir) = recent::config_dir() {
            let _ = ThemeState::active(variant).save(&dir);
        }
        cx.notify();
    }

    /// Issue #146: the non-blocking fallback notice. Every render
    /// surface probes the active theme's `[typography]` families before
    /// naming them (`markdown_render::code` for the preview,
    /// `editor_theme::apply_active_editor_theme` for the editor), and a
    /// family this machine lacks silently resolves to the built-in
    /// default — this surfaces *which* font fell back, once per theme
    /// change, through the shared bottom-right toast (#114). The key
    /// caches the last announced (theme id, warnings) pair: a steady
    /// state never re-toasts and never resets the dismiss timer.
    fn refresh_font_notice(&mut self, cx: &mut Context<Self>) {
        let kind = editor_theme::active_variant(cx);
        let theme = crate::theme::active_theme(kind);
        let warnings = crate::theme::font_warnings(&theme, &|name| {
            markdown_render::family_is_installed(cx, name)
        });
        let key = format!(
            "{}|{}",
            theme.id,
            warnings
                .iter()
                .map(|warning| match warning {
                    crate::theme::ValidationWarning::MissingFont {
                        field, requested, ..
                    } => format!("{field}={requested}"),
                    other => format!("{other:?}"),
                })
                .collect::<Vec<_>>()
                .join(",")
        );
        if self.font_notice_key.as_deref() == Some(key.as_str()) {
            return;
        }
        self.font_notice_key = Some(key);
        let Some(crate::theme::ValidationWarning::MissingFont {
            field,
            requested,
            fallback,
        }) = warnings.first()
        else {
            return;
        };
        let more = (warnings.len() > 1).then(|| format!(" (+{} more)", warnings.len() - 1));
        self.show_toast(
            format!(
                "Font \"{requested}\" ({field}) is not installed — falling back to {fallback}{}",
                more.unwrap_or_default()
            ),
            cx,
        );
    }

    /// Issue #58/#71: stamp the preview debounce from the editor-state
    /// observer. The observer fires for IME preedit updates too (they
    /// emit no `InputEvent`), so preedit rides the same debounce as
    /// committed changes; it also fires for wheel scrolls and
    /// programmatic writes, so only a text change against the parse
    /// cache opens the window — scrolling must not start the debounce.
    /// The wake itself lives in [`PreviewView::stamp_edit`], which
    /// keeps at most one pending task.
    fn note_editor_notified(&mut self, cx: &mut Context<Self>) {
        let editor = self.editor_state.clone();
        self.preview_view.update(cx, move |pv, cx| {
            // Issue #71: the dirty check compares the editor's rope
            // against the cached text directly — no per-frame `String`
            // copy of the buffer. An unparsed cache (`None`) counts as
            // "differs": the wake is then harmless, since the first
            // render parses regardless.
            let differs = pv
                .parse_cache
                .as_ref()
                .is_none_or(|(cached_text, _)| editor.read(cx).text() != cached_text.as_str());
            if differs {
                pv.stamp_edit(cx);
            }
        });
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
            CloseDecision::Confirm(intent) => {
                // The open-file path only produces the first two; the
                // issue #113 intents are mapped so the match stays
                // exhaustive without a catch-all.
                self.pending_close = Some(match intent {
                    CloseIntent::OpenFile(target) => PendingClose::SwitchTo(target),
                    CloseIntent::Quit => PendingClose::Quit,
                    CloseIntent::CloseDocument => PendingClose::CloseDocument,
                    CloseIntent::SwitchFolder(dir) => PendingClose::SwitchFolder(dir),
                });
                cx.notify();
            }
        }
    }

    /// Issue #64: route one rendered-view link click. Pure
    /// classification lives in [`link_routing::classify`]; this method
    /// performs the side effect for each target kind:
    /// - external `http(s)`/`mailto` → OS default handler;
    /// - `#fragment` → scroll the active preview's matching heading
    ///   (a missing heading does nothing);
    /// - local Markdown file → open it (through the usual dirty check)
    ///   and queue its `#fragment` for a scroll once the new document
    ///   renders;
    /// - anything else → do nothing.
    fn route_link_click(&mut self, dest: String, window: &mut Window, cx: &mut Context<Self>) {
        // The document's *folder* (not its file path) is what relative
        // links resolve against (issue #64 review G3).
        let doc_folder = self.document.as_ref().and_then(|doc| doc.path.parent());
        match link_routing::classify(&dest, doc_folder) {
            LinkTarget::External(url) => {
                cx.open_url(&url);
            }
            LinkTarget::Anchor(id) => match self.mode {
                // Issue #71: the split preview's anchors live in the
                // cached preview view now; Full Rendered keeps its own
                // standalone store.
                ViewMode::FullRendered => self.rendered_store.scroll_to(&id, window, cx),
                _ => self
                    .preview_view
                    .update(cx, |pv, cx| pv.split_store.scroll_to(&id, window, cx)),
            },
            LinkTarget::LocalFile { path, fragment } => {
                // Queue the fragment with its target path: the
                // dirty-close dialog may keep the old document open
                // for a while, and `render` consumes the queue only
                // once this exact document is current.
                if let Some(fragment) = fragment {
                    self.pending_fragment = Some((path.clone(), fragment));
                }
                self.request_open_file(path, window, cx);
            }
            LinkTarget::Ignored => {}
        }
    }

    fn open_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        // Issue #10: idempotent guard — an inline block edit left open
        // (e.g. reached through the close dialog) is folded into the
        // buffer before the document is swapped.
        self.commit_block_edit(window, cx);
        // Issue #64: opening a different document abandons a queued
        // link fragment aimed at some other target — drop it so it
        // cannot fire on a document the user did not reach through
        // the link.
        let stale_fragment = self
            .pending_fragment
            .as_ref()
            .is_some_and(|(queued, _)| *queued != path);
        if stale_fragment {
            self.pending_fragment = None;
        }
        // Issue #126: opening a different document abandons a queued
        // search-hit line aimed at some other target — the same
        // stale-drop as the fragment above.
        let stale_line = self
            .pending_line
            .as_ref()
            .is_some_and(|(queued, _)| *queued != path);
        if stale_line {
            self.pending_line = None;
        }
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
        let image_base_dir = path.parent().map(Path::to_path_buf);
        self.document = Some(Document::open(path, text.clone()));
        self.editor_state.update(cx, |state, state_cx| {
            state.set_value(text, window, state_cx);
        });
        // Issue #58/#71: the programmatic `set_value` above fires
        // editor events (the observer stamps the debounce window for
        // them); clear the window and force a fresh parse for the
        // newly opened file, and notify the cached preview view so it
        // re-renders the new document without waiting for a pause.
        self.preview_view.update(cx, |pv, cx| {
            pv.last_edit_at = None;
            pv.parse_now = true;
            pv.base_dir = image_base_dir;
            cx.notify();
        });
        cx.notify();
    }

    /// Issue #113: close the open document — the [`Self::on_close_file`]
    /// Proceed path and the dialog's resolution
    /// (`complete_close`). Reverses [`Self::open_file`]: empty buffer,
    /// the document empty state, document-bound overlays dismissed.
    pub(crate) fn close_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Idempotent guard like `open_file`: fold any open inline
        // block edit before the buffer is cleared.
        self.commit_block_edit(window, cx);
        self.document = None;
        // Issue #12: the zoom viewer belongs to the document.
        self.zoom_viewer = None;
        self.hovered_block = None;
        // Issue #64: a queued fragment targets the closing document.
        self.pending_fragment = None;
        // Issue #126: a queued search-hit line targets it too.
        self.pending_line = None;
        self.editor_state.update(cx, |state, state_cx| {
            state.set_value(String::new(), window, state_cx);
        });
        // Mirror `open_file`'s preview refresh: the empty state shows
        // regardless of mode, but the cached preview must drop the old
        // document's parse tree.
        self.preview_view.update(cx, |pv, cx| {
            pv.last_edit_at = None;
            pv.parse_now = true;
            pv.base_dir = None;
            cx.notify();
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
                // Issue #58/#71: also clear the debounce window — the
                // issue asks for an immediate preview refresh on save —
                // and notify the cached preview view.
                self.preview_view.update(cx, |pv, cx| {
                    pv.last_edit_at = None;
                    cx.notify();
                });
                cx.notify();
                Ok(())
            }
            Err(_) => Err(()),
        }
    }

    // ----- dialog resolution (decision #12) --------------------------------

    /// Right column (80%): the minimal document bar (decision #3,
    /// option B) above the mode pane.
    fn document_column(&self, dirty: bool, preview: Option<AnyElement>) -> AnyElement {
        // Issue #12: the zoom viewer's dimmed backdrop covers the
        // document column (doc bar + body) like the mockup's
        // `.doc`-relative `.overlay`, leaving the mode bar and explorer
        // visible; it paints last so nothing overlaps it.
        let mut column = div()
            .id("document-column")
            // Issue #98: test-build probe for the zoom modal's fill
            // assertions (no-op outside debug/test builds). Issue #99:
            // the headless tests also read the column bounds to assert
            // the toggle widens it.
            .debug_selector(|| "document-column".to_string())
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(self.theme_colors.surface))
            .child(self.doc_bar(dirty))
            // Issue #57: a `flex_1` item defaults to `min-height: auto`
            // (CSS/Taffy semantics), which resolves to the content size —
            // without a floor of 0 the body grows to the full document
            // height and the inner `overflow_y_scroll` panes get zero
            // scroll distance. `min_h_0` keeps it bounded by the column.
            .child(
                div()
                    .id("doc-body")
                    .flex_1()
                    .min_h_0()
                    .child(self.document_body(preview)),
            );
        if self.zoom_viewer.is_some() {
            column = column.child(self.zoom_viewer_overlay());
        }
        column.into_any_element()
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
                        .border_color(rgb(self.theme_colors.hairline))
                        // Issue #49: the multi-line `Input` defaults to
                        // `h_auto` with a 2-row minimum; a relative height
                        // lets the editor fill the pane.
                        .child(
                            Editor::new(&self.editor_state)
                                .gutter_style(self.editor_gutter.clone())
                                .h(relative(1.)),
                        ),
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
                        // Issue #49: same fix as `#editor-half` above.
                        .child(
                            Editor::new(&self.editor_state)
                                .gutter_style(self.editor_gutter.clone())
                                .h(relative(1.)),
                        ),
                )
                .into_any_element(),
            ViewMode::FullRendered => div()
                .id("doc-pane-rendered")
                .size_full()
                .child(preview.expect("preview built for FullRendered"))
                .into_any_element(),
        }
    }

    // ----- Document column and main split (issues #1 + #2; the Split
    // Edit preview pane itself lives in `preview_view`, issue #71) -----

    /// The main 1:4 split (issue #1; §5.1 "fixed by #1"): explorer 20%
    /// by default, draggable within a usable range. `preview` carries the
    /// issue #2 rendered preview for the modes that show it.
    /// Issue #99: collapse or expand the explorer. A hidden panel
    /// keeps its preferred size in [`ResizableState`] (gpui-base
    /// `src/resizable/mod.rs` reports preferred sizes while a panel is
    /// hidden), so expanding again restores the width the user had
    /// before collapsing.
    pub(crate) fn toggle_explorer(&mut self, cx: &mut Context<Self>) {
        self.explorer_collapsed = !self.explorer_collapsed;
        cx.notify();
    }

    fn on_toggle_explorer(
        &mut self,
        _: &ToggleExplorer,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_explorer(cx);
    }

    fn main_split(
        &self,
        window: &mut Window,
        dark: bool,
        dirty: bool,
        preview: Option<AnyElement>,
    ) -> AnyElement {
        // Issue #98: the width formula lives in `explorer_width` so the
        // zoom viewer's body-fit computation reserves the same pane.
        let total_width = f32::from(window.bounds().size.width);
        let explorer = explorer_width(total_width);

        h_resizable("main-split")
            .with_state(&self.resize_state)
            // Issue #99: the design system's default hover indicator
            // (a 20px pill at 0.35 opacity, gpui-component
            // `src/resizable.rs`) is hard to see against the
            // explorer's own hairline border, so this group's handle
            // wears a stronger hover cue. The hit area, cursor, drag
            // and size range stay the built-in ones.
            .with_handle_appearance(main_split_handle_appearance())
            .child(
                resizable_panel()
                    // Issue #99: collapsing hides the panel; the state
                    // keeps its preferred size, so re-expanding
                    // restores the user's width.
                    .visible(!self.explorer_collapsed)
                    .size(px(explorer))
                    .size_range(px(MIN_EXPLORER)..px(MAX_EXPLORER))
                    .child(self.explorer_pane(dark, dirty)),
            )
            .child(resizable_panel().child(self.document_column(dirty, preview)))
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
        // Issue #199: consume the Settings overlay's focus transitions
        // BEFORE the vim snapshot, so the chip guard sees the
        // post-transition focus state in the same frame. Opening takes
        // keyboard focus to the shell (editor keystrokes cannot leak
        // behind the scrim); closing restores the editor focus when a
        // document is open and the customizer did not take the slot —
        // the pre-overlay UX always left the editor as the focused
        // surface, and the click that closes the overlay may already
        // have moved focus elsewhere.
        if self.settings_open && self.settings_focus_pending {
            self.settings_focus_pending = false;
            window.focus(&self.focus_handle, cx);
        }
        if !self.settings_open
            && self.settings_focus_return
            && self.theme_customizer.is_none()
            && self.document.is_some()
        {
            self.settings_focus_return = false;
            self.editor_state.update(cx, |state, cx| {
                let handle = state.focus_handle(cx).clone();
                window.focus(&handle, cx);
            });
        }
        // Issue #193 (keybindings M3): per-frame vim snapshot — stores
        // the app entity for the keystroke interceptor (registered in
        // `keymap_layer::init`; it cannot capture the entity because
        // init runs before the window opens), resets the modal state
        // on a document swap, and computes the document-top-bar mode
        // chip state (DESIGN D9) that `doc_bar` renders.
        vim_mode::sync(self, window, cx);
        // Issue #200 (keybindings M2): per-frame capture-interceptor
        // snapshot — same entity-slot pattern as the vim interceptor.
        keybinding_table::sync(self, cx);
        // Issue #80: refresh the resolved chrome colors before any
        // builder reads them — every frame, from the one theme source
        // (the gpui-component mode). Repaint contract: a variant switch
        // goes through `Theme::change`/`Theme::update`, which refreshes
        // every window; gpui then re-renders the cached `PreviewView`
        // subtree (`window.refreshing` bypasses the view cache, gpui
        // 0.3.0 `src/view.rs:550`) and this view re-resolves its colors
        // below — no restart. A plain `cx.notify()` here would repaint
        // the chrome but leave the cached preview stale, so nothing may
        // rely on it for a variant switch (#82 owns the switcher).
        self.theme_colors = ThemeColors::active(cx);
        // Issue #169: keep the preview's image base dir in sync with
        // the open document without a nested `SlateApp` read.
        let image_base_dir = self
            .document
            .as_ref()
            .and_then(|doc| doc.path.parent().map(Path::to_path_buf));
        self.preview_view.update(cx, |pv, _| {
            pv.base_dir = image_base_dir.clone();
        });
        // Issue #133: the preview palette follows the same single theme
        // source every frame — the zoom viewer's modal body and scrim
        // read this snapshot (design §5.3), so a flip while the viewer
        // is closed makes the next open render in the new theme.
        self.preview_palette =
            markdown_render::Palette::for_variant(editor_theme::active_variant(cx));
        // Issue #146: the non-blocking fallback notice for theme fonts
        // this machine lacks — keyed, so it announces once per theme
        // change and never resets the toast dismiss timer every frame.
        self.refresh_font_notice(cx);
        // Issue #115: stale drag-hover sweep. When a platform file drag
        // ends without a drop (`Exited`/`Ended`), gpui clears the
        // internal drag and refreshes the window (gpui-0.3.0
        // `src/window.rs:6707-6719`) — this render *is* that refresh, so
        // the highlight and its pending auto-expand wake disappear here
        // without any event ever reaching a row again.
        if self.drop_hover.is_some() && !cx.has_active_drag() {
            self.drop_hover = None;
            // Dropping the task cancels the pending expansion (the
            // `toast_task` pattern).
            self.drop_hover_task = None;
        }
        let c = self.theme_colors;
        let dirty = self.is_dirty(cx);
        // Issue #81: keep the gutter line-number colors on the active
        // variant. The global editor/syntax overrides ride
        // `editor_theme::apply_active_editor_theme` (startup + after every
        // `Theme::change`); only these per-editor colors are cached here,
        // and only until the variant or the active theme id changes
        // (issue #91 — the theme slot swaps the gutter palette too).
        let variant = editor_theme::active_variant(cx);
        let theme_id = crate::theme::active_theme_id(variant);
        if self.editor_variant != Some(variant)
            || self.editor_theme_id.as_deref() != Some(theme_id.as_str())
        {
            self.editor_variant = Some(variant);
            self.editor_theme_id = Some(theme_id);
            self.editor_gutter = editor_theme::gutter_style(variant);
        }
        let mode_bar = self.mode_bar(variant);
        // Issue #113: the 30px in-window menu bar renders above the
        // mode bar — the `File` trigger lives here; the dropdown
        // itself is an overlay added to the root below.
        let menu_bar = self.menu_bar();
        // The rendered preview (issue #2) is built once per frame for the
        // modes that show it; other modes pass `None` and stay
        // allocation-free. Issue #71: Split Edit embeds the preview as
        // a *cached child view* — keystroke notifies on this view
        // rebuild only the chrome; the preview subtree is reused until
        // `PreviewView` itself is notified. The cached style must give
        // the subtree a definite size (a cached view is laid out from
        // its style, not measured from its contents). Full Rendered
        // still builds its standalone scrolling pane here, with issue
        // #10 inline block editing.
        let preview = match self.mode {
            ViewMode::SplitEdit => Some(
                self.preview_view
                    .clone()
                    .cached(StyleRefinement::default().flex_1().h_full())
                    .into_any_element(),
            ),
            ViewMode::FullRendered => Some(self.full_rendered_pane(cx)),
            ViewMode::RawMarkdown => None,
        };
        // Issue #64/#71: consume a fragment queued for a freshly opened
        // local-file link — but only once that exact document is the
        // current one (while the dirty-close dialog holds the old
        // document open, the queue must not fire against it), and only
        // for Full Rendered here: `full_rendered_pane` above built this
        // document's heading anchors synchronously, so a match scrolls
        // now (ScrollAnchor defers the scroll to after this frame
        // paints, when anchor origins are valid); a missing heading is
        // a no-op and the queue entry is cleared either way. Split Edit
        // consumes the queue inside `PreviewView::render` (issue #71),
        // whose cached subtree registers the anchors when it renders —
        // the shell view cannot see those anchors.
        if let ViewMode::FullRendered = self.mode {
            if let Some((path, id)) = self.pending_fragment.clone() {
                if self.document.as_ref().is_some_and(|doc| doc.path == path) {
                    self.pending_fragment = None;
                    self.rendered_store.scroll_to(&id, window, cx);
                }
            }
        }
        // Issue #126: consume a queued search-hit line — but only once
        // that exact document is the current one (while the dirty-close
        // dialog holds another document open, the queue must not fire
        // against it). The caret move focuses and reveals the line; a
        // hit opened from Full Rendered already switched to Split Edit
        // (`open_search_hit`), so the editor is on screen here.
        if let Some((path, line)) = self.pending_line.clone()
            && self.document.as_ref().is_some_and(|doc| doc.path == path)
        {
            self.pending_line = None;
            self.editor_state.update(cx, |state, state_cx| {
                state.set_cursor_position(
                    Position::new((line.saturating_sub(1)) as u32, 0),
                    window,
                    state_cx,
                );
            });
        }
        // Issue #31: one theme source (the app theme toggle, same as the
        // render palette) drives the explorer open-row tint.
        let dark = gpui_component::Theme::global(cx).mode.is_dark();
        let split = self.main_split(window, dark, dirty, preview);
        // The unified context menu (issue #123, extending issue #7)
        // renders above the shell; the unsaved-changes dialog renders
        // last so it paints above everything and is never blocked by
        // the menu's click catcher.
        let menu_overlay = if self.context_menu.is_some() {
            Some(self.context_menu_overlay(window))
        } else {
            None
        };
        // Issue #91: the theme picker renders like the folder menu —
        // above the shell, below the dialog.
        let theme_menu_overlay = if self.theme_menu.is_some() {
            Some(self.theme_menu_overlay())
        } else {
            None
        };
        // Issue #113: the File dropdown renders in the same stack —
        // above the shell, below the dialog.
        let file_menu_overlay = if self.file_menu_open {
            Some(self.file_menu_overlay())
        } else {
            None
        };
        // Issue #134: the PDF export popover renders in the same
        // stack — above the shell, below the dialog.
        let pdf_menu_overlay = if self.pdf_menu_open {
            Some(self.pdf_menu_overlay())
        } else {
            None
        };
        let dialog = if self.pending_close.is_some() {
            Some(self.close_dialog())
        } else {
            None
        };
        // Issue #125: the folder-delete confirm modal paints above the
        // unsaved-changes dialog (which itself paints above every
        // menu) — the destructive action awaiting confirmation takes
        // the topmost slot.
        let folder_dialog = if self.pending_folder_delete.is_some() {
            Some(self.folder_delete_dialog())
        } else {
            None
        };

        let mut root = div()
            .id("slate-root")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(c.surface))
            .text_color(rgb(c.ink))
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_open_folder))
            .on_action(cx.listener(Self::on_new_file))
            .on_action(cx.listener(Self::on_save))
            // Issue #113: ⌘W / Ctrl+W closes the document.
            .on_action(cx.listener(Self::on_close_file))
            .on_action(cx.listener(Self::on_mode_split))
            .on_action(cx.listener(Self::on_mode_raw))
            .on_action(cx.listener(Self::on_mode_rendered))
            .on_action(cx.listener(Self::on_quit))
            .on_action(cx.listener(Self::on_cancel_menu))
            // Issue #99: Ctrl/Cmd+B toggles the explorer.
            .on_action(cx.listener(Self::on_toggle_explorer))
            // Issue #134: ⇧⌘E / Ctrl+Shift+E toggles the PDF export
            // popover.
            .on_action(cx.listener(Self::on_export_pdf_action));
        root = root.child(menu_bar.into_any_element());
        root = root.child(mode_bar);
        // Issue #199 (design §5.1, Decision 1): the main split and the
        // Settings overlay. The body row keeps the document column and
        // (when open) the Theme Customizer in-flow; the Settings overlay
        // is an absolutely-positioned child of the `body-wrap` below the
        // mode bar — a dimmed scrim covers the body area only, so the
        // `⚙` button stays clickable to close, and the document column
        // keeps its full width (no more 300px squeeze).
        let mut body = div()
            .id("body-row")
            .flex()
            .flex_row()
            .flex_1()
            .w_full()
            .min_h_0()
            .child(div().id("document-area").flex_1().min_w_0().child(split));
        // Issue #172 (REQ-004): the customizer owns the in-flow right
        // slot; the Settings overlay never renders beside it (the
        // `open_settings` guards keep the two mutually exclusive).
        if self.theme_customizer.is_some() {
            body = body.child(self.customizer_panel(cx));
        }
        let mut body_wrap = div()
            .id("body-wrap")
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(body);
        if self.settings_open && self.theme_customizer.is_none() {
            // Issue #200 (M2): the keybinding search input needs the
            // window — create it lazily on the first Settings render.
            if self.keybinding_search_input.is_none() {
                self.open_keybinding_search(window, cx);
            }
            body_wrap = body_wrap.child(self.settings_overlay(window, cx));
        }
        root = root.child(body_wrap.into_any_element());
        if let Some(menu) = menu_overlay {
            root = root.child(menu);
        }
        if let Some(menu) = theme_menu_overlay {
            root = root.child(menu);
        }
        if let Some(menu) = file_menu_overlay {
            root = root.child(menu);
        }
        // Issue #134: the PDF export popover paints above the menus
        // (they are mutually exclusive, so the order is cosmetic).
        if let Some(menu) = pdf_menu_overlay {
            root = root.child(menu);
        }
        if let Some(dialog) = dialog {
            root = root.child(dialog);
        }
        // Issue #125: the folder-delete confirm modal stacks above the
        // unsaved-changes dialog, below the toast.
        if let Some(dialog) = folder_dialog {
            root = root.child(dialog);
        }
        // Issue #114: the shared toast is the last child — it paints
        // above the menus and the dialog backdrop, pinned bottom-right
        // by `toast_notice`'s absolute positioning.
        if self.toast.is_some() {
            root = root.child(self.toast_notice());
        }
        root
    }
}
