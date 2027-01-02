//! Bootstrap: `SlateApp::new` / `new_with_target` — window, panels,
//! caches, and startup wiring (split out of `src/app.rs`).

use super::*;
use crate::cli::CliTarget;
use crate::editor_highlight;
use crate::session::{SessionState, filter_expanded, validate_open_file, validate_workspace_root};
use crate::theme_github::UreqTransport;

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
            tree_scan: None,
            tree_scan_generation: 0,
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
            rendered_store: Arc::new(markdown_render::AnchorStore::new(ScrollHandle::new())),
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
    /// present, opens in the document pane — and the target is
    /// persisted as the latest session (issue #253, SPEC REQ-003).
    /// `None` is [`Self::new`] plus the session restore (issue #253,
    /// SPEC REQ-002): the validated `workspace_root` and `open_file`
    /// from `<config_dir>/session.toml`, with silent degradation —
    /// a missing, unreadable, or corrupt file (or an unresolvable
    /// config dir) boots into the empty state, never a toast (ADR-04).
    /// Issue #254 (M2): `mode` and `explorer_collapsed` also restore
    /// here, and the no-arg branch restores the `expanded` set
    /// through [`filter_expanded`].
    pub fn new_with_target(
        window: &mut Window,
        cx: &mut Context<Self>,
        target: Option<CliTarget>,
    ) -> Self {
        let mut app = Self::new(window, cx);
        // Issue #254 (M2, DESIGN §Data Flow): `session.toml` is
        // loaded exactly once. `mode` and `explorer_collapsed` are
        // pure UI preferences applied to BOTH branches — a CLI launch
        // must not lose the user's layout — while `expanded` only
        // applies on the no-arg branch, filtered to the restored
        // workspace (the CLI branch never inherits stale entries).
        // A missing, unreadable, or corrupt file (or an unresolvable
        // config dir) leaves every field at its constructed default
        // (ADR-04).
        let session = recent::config_dir().as_deref().and_then(SessionState::load);
        if let Some(session) = &session {
            app.mode = session.mode;
            app.explorer_collapsed = session.explorer_collapsed;
        }
        match target {
            Some(target) => {
                app.set_workspace_root(target.root, cx);
                if let Some(file) = target.file {
                    app.open_file(file, window, cx);
                }
                // Issue #253 (M1): the CLI target wins over
                // `session.toml` and becomes the latest session, so a
                // subsequent no-arg launch resumes from it (REQ-003).
                app.save_session();
            }
            None => {
                // Issue #253 (M1, DESIGN §Data Flow): a no-arg launch
                // restores the persisted workspace + file. Every gate
                // degrades silently (ADR-04): an unresolvable config
                // dir or a missing/corrupt `session.toml` leaves the
                // empty state; an invalid `workspace_root` skips the
                // file too; a missing/unreadable `open_file` restores
                // the workspace with an empty document pane.
                if let Some(root) = session
                    .as_ref()
                    .and_then(|session| session.workspace_root.as_deref())
                    .and_then(validate_workspace_root)
                {
                    app.set_workspace_root(root.clone(), cx);
                    // Issue #254 (M2): the expansion set is REPLACED
                    // by the persisted entries filtered to this
                    // workspace — [`filter_expanded`] drops deleted,
                    // non-directory, and out-of-tree paths; an empty
                    // (or all-stale) persisted set boots with the tree
                    // fully collapsed.
                    if let Some(session) = &session {
                        app.expanded = filter_expanded(&root, &session.expanded);
                    }
                    if let Some(file) = session
                        .as_ref()
                        .and_then(|session| session.open_file.as_deref())
                        .and_then(validate_open_file)
                    {
                        app.open_file(file, window, cx);
                    }
                    // Issue #254 (M2, gatekeeper G1 on PR #256):
                    // `set_workspace_root` persists eagerly (the M1
                    // folder-open hook), so mid-restore it writes
                    // `expanded = [root]` — with `open_file: None` no
                    // later boot hook repairs the file, and an early
                    // exit would lose the restored subdirectories.
                    // One final save after the full in-memory restore
                    // re-persists the coherent state (and self-heals
                    // stale entries off disk); the eager hooks keep
                    // re-persisting on every later interaction.
                    app.save_session();
                }
            }
        }
        app
    }
}
