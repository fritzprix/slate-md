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
use gpui_component::input::{EditorState, GutterStyle, InputEvent, InputState};
use gpui_component::{ResizableState, ThemeMode};

use crate::doc::Document;
use crate::editor_theme;
use crate::fs_ops;
use crate::keybindings;
use crate::keymap_layer;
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
use crate::theme_github::HttpTransport;
use crate::theme_state::ThemeState;
use crate::theme_watch::{self, WatchEvent};
use crate::ui_state;
use crate::view_mode::ViewMode;
use crate::workspace::{self, DirNode};
use crate::{CloseFile, ExportPdf, NewFile, OpenFolder, QuitApp, SaveFile};

use crate::close_flow::{
    CloseDecision, CloseIntent, DIALOG_CANCEL, DIALOG_DISCARD, DIALOG_SAVE, DOC_EMPTY_KEYCAP,
    DOC_EMPTY_PREFIX, DOC_EMPTY_SECOND_LINE, DOC_EMPTY_SUFFIX, DOCBAR_NO_DOCUMENT, DialogChoice,
    EXPLORER_EMPTY_ACTION, EXPLORER_EMPTY_HINT, EXPLORER_RECENT_HEADING, PendingClose,
    decide_close, dialog_title,
};

mod actions;
mod block_edit;
mod bootstrap;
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
mod render;
mod search;
mod settings_panel;
#[cfg(test)]
mod tests;
mod theme_customizer;
mod theme_menu;
mod theme_reload;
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
    /// `None` while an initial folder scan is in flight.
    tree: Option<DirNode>,
    /// Active background workspace tree scan (initial load or in-place
    /// rescan), if any. Dropping it cancels the GPUI task; its shared
    /// atomic flag cooperatively stops the worker thread.
    tree_scan: Option<TreeScanState>,
    /// Monotonically increasing generation counter for workspace tree
    /// scans so a superseded or cancelled scan never overwrites the tree.
    tree_scan_generation: u64,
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
    /// wraps the `ScrollHandle` `#md-preview` tracks. Issue #258: the
    /// store is shared with the per-frame virtualized-row render
    /// closure (a `List` item renderer must be `'static`), hence the
    /// `Arc`.
    rendered_store: Arc<markdown_render::AnchorStore>,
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
