use std::rc::Rc;

use super::*;
use gpui::{
    AnyElement, App, Axis, ExternalPaths, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Styled, Window, div, px, rgb,
};
use gpui_base::{ResizeHandleContext, ResizeHandleRenderer, ResizeHandleState};
use gpui_component::input::Input;
use gpui_component::theme::ActiveTheme as _;

/// Open-file row tint, light theme (design doc §6).
pub(crate) const OPEN_ROW_TINT: u32 = 0xdbeafe;
/// Open-file row label on the dark tint (`#1e3a5f`): near-white so the
/// filename stays readable (issue #31 — tint and text share one theme
/// source and always contrast).
pub(crate) const OPEN_ROW_TEXT_ON_DARK: u32 = 0xf8fafc;
/// Open-file row tint, dark theme (issue #7 acceptance: `#1e3a5f`), in
/// place for the manual theme toggle (decision #7) without further
/// changes in the row renderers.
pub(crate) const OPEN_ROW_TINT_DARK: u32 = 0x1e3a5f;

/// Default explorer share of the window width: 1:4 (20%), the layout
/// fixed by issue #1 and §5.1.
pub(crate) const EXPLORER_FRACTION: f32 = 0.2;

pub(crate) const MIN_EXPLORER: f32 = 160.0;

pub(crate) const MAX_EXPLORER: f32 = 480.0;

/// Explorer pane width for a total window width: the 20% fraction
/// clamped to the usable range. `main_split` and the zoom viewer's
/// body-fit computation (issue #98) share this so neither can drift.
pub(crate) fn explorer_width(total_width: f32) -> f32 {
    let wanted = total_width * EXPLORER_FRACTION;
    if wanted < MIN_EXPLORER {
        MIN_EXPLORER
    } else if wanted > MAX_EXPLORER {
        MAX_EXPLORER
    } else {
        wanted
    }
}

/// Row indent: 16px per tree depth (issue #7 mockup: depth-0 folder rows
/// sit at 6px, their files at 22px).
pub(crate) const INDENT_STEP: f32 = 16.0;

pub(crate) const ROW_PAD_LEFT: f32 = 6.0;

/// Issue #115: how long an external drag must hover a collapsed folder
/// row before the row auto-expands (~0.6 s per the issue). Issue #116:
/// internal drags (tree rows dragged within the explorer) reuse the
/// same dwell and highlight machinery.
pub(crate) const EXTERNAL_DROP_EXPAND_DWELL: Duration = Duration::from_millis(600);

impl SlateApp {
    pub(crate) fn on_open_folder(
        &mut self,
        _: &OpenFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prompt_open_folder(window, cx);
    }

    pub(crate) fn prompt_open_folder(&mut self, window: &Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open a folder".into()),
        });
        let entity = self.entity.clone();
        // Issue #142: the resolution is window-bound — the switch
        // closes the open document (folding an inline block edit
        // first), and `close_document` needs the `Window`. `spawn_in`
        // ties the task to the spawning window: if the window is gone
        // by resolution the update no-ops — with no window left there
        // is no document pane to close either.
        cx.spawn_in(window, async move |_entity, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(dir) = paths.first().cloned() {
                    let _ = cx.update(|window, app| {
                        // Issue #113: the prompt's resolution routes
                        // through the dirty-document guard like the
                        // File menu's recent rows.
                        let _ = entity
                            .update(app, |this, cx| this.request_switch_folder(dir, window, cx));
                    });
                }
            }
        })
        .detach();
    }

    /// Issue #113: switch the workspace with the dirty-document guard
    /// (decision #12, extended): a dirty document confirms first via
    /// the unsaved-changes dialog; a clean or absent one switches at
    /// once. Issue #142: the switch *closes* the open document — it
    /// belongs to the old workspace — so an inline block edit is
    /// folded into the buffer before the dirty check, exactly like
    /// [`Self::on_close_file`]. Both resolutions run through
    /// [`Self::switch_folder_now`]: the Proceed path here, and the
    /// dialog's Save / Don't Save via `complete_close`. Used by
    /// `Open Folder…` (explorer empty state, mode-bar shortcut, and
    /// the File menu row), the File menu's `Open Recent ▸` rows, and
    /// the explorer's recent rows.
    pub(crate) fn request_switch_folder(
        &mut self,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Issue #142: same fold-first contract as [`Self::on_close_file`]
        // — the switch destroys the document, so the dirty check must
        // see an open inline block edit folded into the buffer.
        self.commit_block_edit(window, cx);
        match decide_close(
            CloseIntent::SwitchFolder(dir.clone()),
            self.document.is_some(),
            self.is_dirty(cx),
        ) {
            CloseDecision::Proceed => self.switch_folder_now(dir, window, cx),
            CloseDecision::Confirm(_) => {
                self.pending_close = Some(PendingClose::SwitchFolder(dir));
                cx.notify();
            }
        }
    }

    /// Issue #142: carry out an approved (or unguarded) workspace
    /// switch: close the open document first — it belongs to the old
    /// workspace — dismiss the document-bound PDF export popover, then
    /// scan and reset the workspace state for the new root.
    /// [`Self::close_document`] folds an open block edit and clears
    /// the zoom viewer and the queued fragment/line targets itself.
    pub(crate) fn switch_folder_now(
        &mut self,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_document(window, cx);
        // The PDF export popover (issue #134) is document-bound; the
        // document's close path does not own it, so the switch
        // dismisses it here.
        self.pdf_menu_open = false;
        self.set_workspace_root(dir, cx);
    }

    pub(crate) fn set_workspace_root(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        self.tree = Some(workspace::scan_tree(&dir));
        self.workspace_root = Some(dir.clone());
        // Issue #63: move the opened folder to the top of the recent
        // list and persist best-effort — a failed save never blocks
        // opening the folder.
        self.recent.record(&dir);
        if let Some(config) = recent::config_dir() {
            let _ = self.recent.save(&config);
        }
        // The root starts expanded; the selection resets to "root" so the
        // header [+ New File] button targets it until another folder is
        // clicked (issue #7).
        self.expanded = HashSet::from([dir]);
        self.selected_folder = None;
        self.context_menu = None;
        // Issue #66: a pending inline input (new-file, new-folder
        // (issue #124), or rename) targets the old workspace's paths —
        // it cannot survive the switch.
        self.pending_inline_input = None;
        // Issue #126: the search mode's scope and filter target the
        // old workspace's paths too — the filter row, the pruned tree,
        // and the matches section all disappear with the state, and a
        // late scan wake is cancelled by the generation bump.
        self.explorer_search = None;
        self.search_scan_generation += 1;
        self.search_scan_task = None;
        cx.notify();
    }

    /// Left column (20%): the file explorer panel (issue #7, §5.2) —
    /// the quiet empty state (decision #9, option B) or the persistent
    /// header above the expandable Markdown tree.
    pub(crate) fn explorer_pane(&self, dark: bool, dirty: bool) -> AnyElement {
        let c = self.theme_colors;
        let pane = div()
            .id("explorer-pane")
            // Issue #99: test-build probe — the headless tests assert
            // the pane's bounds while shown and its absence while
            // collapsed (a hidden panel never paints).
            .debug_selector(|| "explorer-pane".to_string())
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(c.panel_bg))
            .border_r_1()
            .border_color(rgb(c.hairline))
            .text_sm()
            .text_color(rgb(c.ink));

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
    /// illustration, or button (decision #9). Issue #63 adds a "Recent"
    /// section below the link — one row per recently opened folder —
    /// hidden entirely when the list is empty.
    pub(crate) fn explorer_empty(&self) -> AnyElement {
        let c = self.theme_colors;
        let entity = self.entity.clone();
        let mut pane = div()
            .id("explorer-empty")
            .flex()
            .flex_col()
            .gap_2()
            .px_2()
            .py_2()
            .child(div().text_color(rgb(c.muted)).child(EXPLORER_EMPTY_HINT))
            .child(
                div()
                    .id("explorer-open-folder")
                    .text_color(rgb(c.accent))
                    .underline()
                    .cursor_pointer()
                    .child(EXPLORER_EMPTY_ACTION)
                    .on_click(move |_, window, cx| {
                        entity.update(cx, |this, cx| this.prompt_open_folder(window, cx))
                    }),
            );
        if !self.recent.is_empty() {
            pane = pane
                .child(
                    div()
                        .id("explorer-recent-heading")
                        .mt(px(6.))
                        .text_color(rgb(c.muted))
                        .child(EXPLORER_RECENT_HEADING),
                )
                .children(self.recent.folders().iter().cloned().map(|folder| {
                    // The "Open Folder…" closure above already moved
                    // its own entity clone; each row takes a fresh one.
                    let entity = self.entity.clone();
                    recent_row(folder, entity, c)
                }));
        }
        pane.into_any_element()
    }

    /// Explorer header: the workspace folder's name plus the persistent
    /// [+ New File] button (issue #7, decision #11, option C — the fast
    /// path; the folder context menu is the discoverable path).
    ///
    /// Issue #115: the header represents the workspace root and is an
    /// external drag-and-drop target — dropping copies into the root,
    /// and a drag hovering the header highlights it with the accent.
    pub(crate) fn explorer_header(&self) -> AnyElement {
        let c = self.theme_colors;
        let entity = self.entity.clone();
        // Issue #115: clones for the drag-hover and drop listeners —
        // the [+ New File] button's click closure owns the original.
        let entity_hover = entity.clone();
        let entity_drop = entity.clone();
        // Issue #116: clone for the internal drop listener.
        let entity_move = entity.clone();
        // Issue #123: clone for the header's right-click listener
        // (`entity` is moved into the [+ New File] button's click).
        let entity_menu = entity.clone();
        let root_target = self.workspace_root.clone();
        let root_hover = root_target.clone();
        let drop_root = root_target.clone();
        let root_move = root_target.clone();
        // Issue #115: accent highlight while an external drag hovers
        // the header (its target is the workspace root).
        let drop_target = root_target
            .as_ref()
            .is_some_and(|root| self.drop_hover.as_ref() == Some(root));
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
            .debug_selector(|| "explorer-header".to_string())
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_2()
            .px_2()
            .py_1()
            .when(drop_target, |style| {
                style
                    .bg(rgb(c.accent))
                    .text_color(rgb(OPEN_ROW_TEXT_ON_DARK))
            })
            .child(
                div()
                    .id("explorer-root-name")
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(root_name),
            )
            .child(
                div()
                    .id("explorer-new-file")
                    .text_color(rgb(c.accent))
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
            // Issue #123: right-click on the header opens the unified
            // context menu scoped to the workspace root (Rename/Delete
            // disabled there).
            .on_aux_click(move |_click, window, cx| {
                let at = window.mouse_position();
                entity_menu.update(cx, |this, cx| {
                    this.open_context_menu(ContextMenuTarget::Empty, at, cx)
                });
            })
            .on_mouse_move(move |event, _window, cx| {
                // Issue #115: only a held-button move (an external drag,
                // gpui-0.3.0 `src/window.rs:6683-6696`) highlights.
                // Gatekeeper G2 (PR #121): an active platform drag must
                // back the held button — an ordinary splitter/selection
                // drag carries a pressed button but arms no `active_drag`,
                // and highlighting for it only lets the render sweep
                // clear it again (re-render churn).
                if event.pressed_button.is_some() && cx.has_active_drag() {
                    if let Some(root) = root_hover.clone() {
                        entity_hover
                            .update(cx, move |this, cx| this.begin_external_drag_hover(root, cx));
                    }
                    // The drag hover is handled here: stop the move from
                    // bubbling on to the tree's rejected-area clear
                    // listener (gatekeeper G3).
                    cx.stop_propagation();
                }
            })
            .on_drop::<ExternalPaths>(move |paths, _window, cx| {
                if let Some(root) = drop_root.clone() {
                    let sources = paths.paths().to_vec();
                    entity_drop.update(cx, move |this, cx| {
                        this.copy_external_paths(root, sources, cx)
                    });
                }
            })
            // Issue #116: an internal drop on the header moves the
            // dragged item into the workspace root — the header
            // represents the root, the same rule as the external drop
            // above (and a same-parent drop is the silent no-op).
            .on_drop::<PathBuf>(move |source, _window, cx| {
                if let Some(root) = root_move.clone() {
                    let source = source.clone();
                    entity_move.update(cx, move |this, cx| {
                        this.move_internal_item(source, root, cx)
                    });
                }
            })
            .into_any_element()
    }

    /// Scrollable tree container.
    pub(crate) fn tree_scroll(&self, tint: u32, dirty: bool) -> AnyElement {
        // Issue #126: search mode replaces the live tree with the
        // filter input on top, the pruned subtree in its place, and the
        // "matches in files" section below (design §5.4, decision #5).
        let rows: Vec<AnyElement> = if self.explorer_search.is_some() {
            self.search_rows(tint, dirty)
        } else {
            match &self.tree {
                Some(tree) => self.tree_rows(tree, 0, tint, dirty),
                None => Vec::new(),
            }
        };
        // Gatekeeper G3 (PR #121): the empty space around the tree rows
        // is a rejected drop target — an active drag moving over it
        // clears a stale folder highlight and cancels its pending
        // auto-expand wake (gpui keeps `active_drag` armed while the
        // drag stays inside the window, so the render sweep never
        // fires). The row listeners stop propagation for handled
        // drag-hover moves, so this only fires over the container's own
        // background.
        let entity = self.entity.clone();
        // Issue #123: a second handle for the empty-space right-click
        // listener below (`entity` is moved into the drag-hover clear).
        let entity_menu = self.entity.clone();
        div()
            .id("explorer-tree")
            .flex_1()
            .flex_col()
            .overflow_y_scroll()
            .px_1()
            .on_mouse_move(move |_event, _window, cx| {
                if cx.has_active_drag() {
                    entity.update(cx, |this, cx| this.clear_external_drag_hover(cx));
                }
            })
            // Issue #123: right-click on the empty space around the
            // rows opens the unified context menu scoped to the
            // workspace root (Rename/Delete disabled there). The row
            // handlers stop propagation, so this only fires over the
            // container's own background.
            .on_aux_click(move |_click, window, cx| {
                let at = window.mouse_position();
                entity_menu.update(cx, |this, cx| {
                    this.open_context_menu(ContextMenuTarget::Empty, at, cx)
                });
            })
            .children(rows)
            .into_any_element()
    }

    /// Recursive rows: subdirectories first (each followed by its own
    /// expanded children), then files — the conventional explorer order,
    /// each group sorted by name / path (`workspace::scan_tree`). Issue
    /// #114: the file group holds every non-hidden file; the non-Markdown
    /// rows are muted by [`Self::file_row`].
    pub(crate) fn tree_rows(
        &self,
        node: &DirNode,
        depth: usize,
        tint: u32,
        dirty: bool,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        // Issue #66: the inline new-file input for the workspace root
        // renders at the top of the tree, indented like the root's
        // files. Subfolders get their input in the loop below, so the
        // two cases never double-render. Issue #123: the rename input
        // renders inside its target row instead. Issue #124: the
        // new-folder kind places its input row exactly like the
        // new-file kind — under the folder it targets.
        if self.workspace_root.as_ref() == Some(&node.path)
            && self.pending_inline_input.as_ref().is_some_and(|pending| {
                matches!(
                    &pending.kind,
                    InlineInputKind::NewFile { folder }
                        | InlineInputKind::NewFolder { folder }
                        if *folder == node.path
                )
            })
        {
            rows.push(self.new_file_input_row(depth));
        }
        for sub in &node.subdirs {
            rows.push(self.folder_row(sub, depth));
            // Issue #66: a subfolder's input sits directly under its
            // row, indented like that folder's files — expanded or
            // not, the input stays visible under the folder it
            // targets. Issue #124: the new-folder kind renders the
            // same way under its target.
            if self.pending_inline_input.as_ref().is_some_and(|pending| {
                matches!(
                    &pending.kind,
                    InlineInputKind::NewFile { folder }
                        | InlineInputKind::NewFolder { folder }
                        if *folder == sub.path
                )
            }) {
                rows.push(self.new_file_input_row(depth + 1));
            }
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

    /// Issue #66: the inline new-file input row — a single-line
    /// [`Input`] under the target folder's tree row, indented exactly
    /// like that folder's file rows (`ROW_PAD_LEFT + INDENT_STEP` per
    /// level, one step below the folder). The input state and its
    /// Enter/Blur subscriptions live in
    /// [`SlateApp::prompt_new_file_in`]; this only renders it.
    /// Issue #123: the in-row rename input renders inside its target
    /// row instead. Issue #124: the new-folder kind shares this row —
    /// the single pending input renders through whichever prompt
    /// opened it (the placeholder differs: `untitled folder`).
    pub(crate) fn new_file_input_row(&self, depth: usize) -> AnyElement {
        let Some(pending) = self.pending_inline_input.as_ref().filter(|pending| {
            matches!(
                pending.kind,
                InlineInputKind::NewFile { .. } | InlineInputKind::NewFolder { .. }
            )
        }) else {
            return div().id("new-file-input-none").into_any_element();
        };
        let indent = ROW_PAD_LEFT + INDENT_STEP * (depth as f32 + 1.0);
        div()
            .id("explorer-new-file-input-row")
            .debug_selector(|| "explorer-new-file-input-row".to_string())
            .flex()
            .flex_row()
            .items_center()
            .py(px(2.))
            .pl(px(indent))
            .pr(px(ROW_PAD_LEFT))
            .child(Input::new(&pending.input))
            .into_any_element()
    }

    /// One folder row (`explorer-state-option-b`): chevron (▾ expanded /
    /// ▸ collapsed) + 📁 icon + name. Left click toggles expansion and
    /// selects the folder as the header [+ New File] target; right click
    /// opens the unified context menu (issue #123, decision #7) via
    /// `on_aux_click` — gpui dispatches only left-button clicks to
    /// `on_click`, so the `is_secondary` check inside it would never
    /// fire. The handler stops propagation so the tree container's
    /// empty-space handler does not also fire.
    ///
    /// Issue #115: the row is an external drag-and-drop target — files
    /// and folders dragged from the OS file manager copy into it via
    /// [`ExternalPaths`] drops, a drag hovering the row highlights it
    /// with the accent color, and a collapsed row auto-expands after
    /// [`EXTERNAL_DROP_EXPAND_DWELL`].
    pub(crate) fn folder_row(&self, node: &DirNode, depth: usize) -> AnyElement {
        let c = self.theme_colors;
        let entity = self.entity.clone();
        let dir = node.path.clone();
        let entity_menu = entity.clone();
        let dir_menu = dir.clone();
        // Issue #115: separate clones for the drag-hover listener, the
        // drop listener, and the test probe — each closure owns its
        // capture, like the `entity_menu`/`dir_menu` pair above.
        let entity_hover = entity.clone();
        let dir_hover = dir.clone();
        let entity_drop = entity.clone();
        let dir_drop = dir.clone();
        // Issue #116: separate clones for the internal drag source and
        // the internal drop listener.
        let dir_drag = dir.clone();
        let entity_move = entity.clone();
        let dir_move = dir.clone();
        let probe_dir = dir.clone();
        let expanded = self.expanded.contains(&node.path);
        // Issue #123: when this row is the rename target, its label
        // becomes the inline rename input (design §5.1) — the wrapper
        // stops click propagation so clicking the input does not also
        // toggle the folder through the row's `on_click`.
        let rename_input = self
            .pending_inline_input
            .as_ref()
            .filter(|pending| {
                matches!(&pending.kind, InlineInputKind::Rename { path } if path == &dir)
            })
            .map(|pending| pending.input.clone());
        // Issue #115: accent highlight while an external drag hovers
        // this row — the same `ThemeColors` source as the open-row
        // tint, with the near-white label color for contrast.
        let drop_target = self.drop_hover.as_ref() == Some(&node.path);
        let name = node.name.clone();
        let indent = ROW_PAD_LEFT + INDENT_STEP * depth as f32;
        div()
            .id(format!("folder-row-{}", node.path.display()))
            .debug_selector(move || format!("folder-row-{}", probe_dir.display()))
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .py(px(4.))
            .pl(px(indent))
            .pr(px(ROW_PAD_LEFT))
            .rounded_sm()
            .cursor_pointer()
            .hover(|style| style.bg(rgb(c.hover_wash)))
            .when(drop_target, |style| {
                style
                    .bg(rgb(c.accent))
                    .text_color(rgb(OPEN_ROW_TEXT_ON_DARK))
            })
            .child(
                div()
                    .id(format!("folder-chevron-{}", node.path.display()))
                    .w(px(10.))
                    .child(if expanded { "▾" } else { "▸" }),
            )
            .child("📁")
            .child(match rename_input {
                Some(input) => div()
                    .id(format!("folder-rename-{}", node.path.display()))
                    .debug_selector(|| "rename-input".to_string())
                    .flex_1()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(Input::new(&input).w_full())
                    .into_any_element(),
                None => div()
                    .id(format!("folder-name-{}", node.path.display()))
                    .flex_1()
                    .child(name)
                    .into_any_element(),
            })
            .on_click(move |_, _window, cx| {
                entity.update(cx, |this, cx| this.toggle_folder(dir.clone(), cx))
            })
            .on_aux_click(move |_click, window, cx| {
                let at = window.mouse_position();
                entity_menu.update(cx, |this, cx| {
                    this.open_context_menu(ContextMenuTarget::Folder(dir_menu.clone()), at, cx)
                });
                // Issue #123: the row handles the right click — stop
                // the bubble so the tree container's empty-space
                // handler does not also open its root-scoped menu
                // (the same mechanism as gatekeeper G3's move stop).
                cx.stop_propagation();
            })
            .on_mouse_move(move |event, _window, cx| {
                // Issue #115: an external drag synthesizes mouse moves
                // with the left button held (gpui-0.3.0
                // `src/window.rs:6683-6696`); a plain hover carries no
                // pressed button and must not highlight.
                // Gatekeeper G2 (PR #121): an active platform drag must
                // back the held button — ordinary held-button drags arm
                // no `active_drag` and would churn the render sweep.
                if event.pressed_button.is_some() && cx.has_active_drag() {
                    let target = dir_hover.clone();
                    entity_hover.update(cx, move |this, cx| {
                        this.begin_external_drag_hover(target, cx)
                    });
                    // The drag hover is handled here: stop the move from
                    // bubbling on to the tree's rejected-area clear
                    // listener (gatekeeper G3).
                    cx.stop_propagation();
                }
            })
            .on_drop::<ExternalPaths>(move |paths, _window, cx| {
                let target = dir_drop.clone();
                let sources = paths.paths().to_vec();
                entity_drop.update(cx, move |this, cx| {
                    this.copy_external_paths(target, sources, cx)
                });
            })
            // Issue #116: the row is an internal drag *source* — a drag
            // started here carries the folder's path as the typed
            // internal payload; gpui arms `active_drag` past its 2px
            // threshold and paints [`InternalDragPreview`] at the
            // cursor.
            .on_drag(dir_drag, |value, _offset, _window, cx| {
                cx.new(|_| InternalDragPreview {
                    label: drag_payload_label(value),
                })
            })
            // Issue #116: an internal drop moves the dragged item into
            // this folder. The hover listeners above already gate on
            // `active_drag`, which an internal drag arms exactly like a
            // platform drag — the highlight and auto-expand rules are
            // the same ones issue #115 established.
            .on_drop::<PathBuf>(move |source, _window, cx| {
                let target = dir_move.clone();
                let source = source.clone();
                entity_move.update(cx, move |this, cx| {
                    this.move_internal_item(source, target, cx)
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
    ///
    /// Issue #114: the scan lists every non-hidden file, so a row can
    /// also be a file this editor cannot open. Non-Markdown rows get a
    /// distinct ◇ glyph and a muted italic label, and their click shows
    /// the shared "Markdown-only editor" toast (`show_toast`, chrome.rs)
    /// instead of touching the document.
    pub(crate) fn file_row(
        &self,
        path: &Path,
        depth: usize,
        is_open: bool,
        is_dirty_row: bool,
        tint: u32,
    ) -> AnyElement {
        let c = self.theme_colors;
        let entity = self.entity.clone();
        // Gatekeeper G3 (PR #121): a second handle for the rejected-area
        // drag-hover clear listener below (`entity` is moved into the
        // click listener).
        let entity_hover = self.entity.clone();
        let path = path.to_path_buf();
        let label = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        let indent = ROW_PAD_LEFT + INDENT_STEP * (depth as f32 + 1.0);
        // Issue #114: only Markdown rows open; the other listed files
        // are muted, and their click explains via the shared toast.
        let markdown = workspace::is_markdown_file(&path);
        // The headless tests probe rows by this selector; the
        // `debug_selector` closure owns its capture, so the path is
        // cloned for it.
        let probe_path = path.clone();
        // Issue #116: clone for the internal drag-source payload.
        let path_drag = path.clone();
        // Issue #123: clones for the right-click menu listener below —
        // `entity` and `path` are moved into the click listener.
        let entity_menu = entity.clone();
        let path_menu = path.clone();
        // Issue #123: when this row is the rename target, its label
        // becomes the inline rename input (design §5.1) — the wrapper
        // stops click propagation so clicking the input does not also
        // open the file through the row's `on_click`.
        let rename_input = self
            .pending_inline_input
            .as_ref()
            .filter(|pending| {
                matches!(&pending.kind, InlineInputKind::Rename { path: target } if target == &path)
            })
            .map(|pending| pending.input.clone());
        let mut row = div()
            .id(format!("file-row-{}", path.display()))
            .debug_selector(move || format!("file-row-{}", probe_path.display()))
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
                    // Issue #80: on the built-in light tint the label
                    // reads the resolved chrome `ink` (the tint pair
                    // itself stays built-in).
                    .text_color(rgb(if tint == OPEN_ROW_TINT_DARK {
                        OPEN_ROW_TEXT_ON_DARK
                    } else {
                        c.ink
                    }))
            })
            .when(!is_open, |this| this.hover(|style| style.bg(rgb(c.hover_wash))));
        if markdown {
            row = row
                .child("📄")
                .child(match rename_input {
                    Some(input) => div()
                        .id(format!("file-rename-{}", path.display()))
                        .debug_selector(|| "rename-input".to_string())
                        .flex_1()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(Input::new(&input).w_full())
                        .into_any_element(),
                    None => div()
                        .id(format!("file-name-{}", path.display()))
                        .flex_1()
                        .child(label)
                        .into_any_element(),
                });
        } else {
            // Issue #114: the non-Markdown indicator — a distinct glyph
            // plus the muted italic label (`muted`, the chrome color
            // the empty states use). Issue #123: the rename input
            // replaces the label the same way it does for Markdown
            // rows — non-Markdown files rename too.
            row = row.child("◇").child(match rename_input {
                Some(input) => div()
                    .id(format!("file-rename-{}", path.display()))
                    .debug_selector(|| "rename-input".to_string())
                    .flex_1()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(Input::new(&input).w_full())
                    .into_any_element(),
                None => div()
                    .id(format!("file-name-{}", path.display()))
                    .flex_1()
                    .italic()
                    .text_color(rgb(c.muted))
                    .child(label)
                    .into_any_element(),
            });
        }
        row = row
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
                if markdown {
                    entity.update(cx, |this, cx| {
                        this.request_open_file(path.clone(), window, cx)
                    });
                } else {
                    // Issue #114: the click explains instead of opening —
                    // the document stays exactly as it was.
                    entity.update(cx, |this, cx| this.show_toast(TOAST_NOT_MARKDOWN, cx));
                }
            });
        // Issue #123: right-click opens the unified context menu
        // scoped to this file — creation and search act on its parent
        // folder, rename and delete act on the file itself. The aux
        // click fires on the MouseUp bubble after the captured
        // MouseDown, and the stop keeps the tree container's
        // empty-space handler from also firing.
        row = row.on_aux_click(move |_click, window, cx| {
            let at = window.mouse_position();
            entity_menu.update(cx, |this, cx| {
                this.open_context_menu(ContextMenuTarget::File(path_menu.clone()), at, cx)
            });
            cx.stop_propagation();
        });
        // Gatekeeper G3 (PR #121): a file row is a rejected drop target —
        // an active drag moving over it clears a stale folder highlight
        // and cancels its pending auto-expand wake.
        row = row.on_mouse_move(move |_event, _window, cx| {
            if cx.has_active_drag() {
                entity_hover.update(cx, |this, cx| this.clear_external_drag_hover(cx));
            }
        });
        // Issue #116: the row is an internal drag *source* — dragging a
        // file out of its folder carries its path as the typed internal
        // payload (the same chip preview as folder rows). The row stays
        // a rejected drop target: with no `on_drop` listener, a release
        // here cancels the drag (gpui clears `active_drag` on every
        // MouseUp) and the clear listener above already swept the
        // highlight.
        row = row.on_drag(path_drag, |value, _offset, _window, cx| {
            cx.new(|_| InternalDragPreview {
                label: drag_payload_label(value),
            })
        });
        row.into_any_element()
    }

    /// Issue #115: an external drag hovers a drop target — a
    /// [`Self::folder_row`] folder, or the [`Self::explorer_header`]
    /// (= the workspace root). Issue #116: internal drags reach this
    /// through the same path — `on_drag` initiation arms `active_drag`
    /// exactly like a platform drag, so the G2-gated hover listeners
    /// fire identically for both. Highlights the target and — when it is
    /// a collapsed folder — arms the [`EXTERNAL_DROP_EXPAND_DWELL`]
    /// auto-expand wake. Re-hovering the same target is a no-op (the
    /// timer is not restarted); moving to a different target replaces
    /// both the highlight and the pending wake (assigning
    /// [`SlateApp::drop_hover_task`] drops the old task — the
    /// `toast_task` cancellation pattern, issue #114).
    pub(crate) fn begin_external_drag_hover(&mut self, target: PathBuf, cx: &mut Context<Self>) {
        if self.drop_hover.as_ref() == Some(&target) {
            return;
        }
        self.drop_hover = Some(target.clone());
        self.drop_hover_task = None;
        if !self.expanded.contains(&target) {
            self.drop_hover_task = Some(cx.spawn(async move |weak, cx| {
                cx.background_executor()
                    .timer(EXTERNAL_DROP_EXPAND_DWELL)
                    .await;
                cx.update(|cx| {
                    let _ = weak.update(cx, |this, cx| {
                        // Expand only while this target is still the
                        // hover target when the dwell elapses.
                        if let Some(target) = this.drop_hover.clone() {
                            if !this.expanded.contains(&target) {
                                this.expanded.insert(target);
                                cx.notify();
                            }
                        }
                    });
                });
            }));
        }
        cx.notify();
    }

    /// Issue #115 / gatekeeper G3 (PR #121): an active drag moved off a
    /// drop target onto a rejected explorer area — a [`Self::file_row`]
    /// or the empty space around the tree — while staying inside the
    /// window. gpui keeps `active_drag` armed for the whole drag, so the
    /// render-time sweep in `SlateApp::render` never fires; the stale
    /// highlight and its pending auto-expand wake are cleared here
    /// instead. A no-op (no `notify`) when nothing is hovered.
    pub(crate) fn clear_external_drag_hover(&mut self, cx: &mut Context<Self>) {
        if self.drop_hover.is_none() && self.drop_hover_task.is_none() {
            return;
        }
        self.drop_hover = None;
        // Dropping the task cancels the pending expansion (the
        // `toast_task` pattern).
        self.drop_hover_task = None;
        cx.notify();
    }

    /// Issue #115: an external drag dropped `sources` onto the explorer
    /// target `target` (a [`Self::folder_row`] folder, or the workspace
    /// root from the [`Self::explorer_header`]). Copies through the pure
    /// [`fs_ops`] helper, rescans the tree in place — the expansion
    /// state and the selected folder survive, unlike
    /// [`Self::set_workspace_root`], which resets both — and reports the
    /// outcome through the shared toast (issue #114).
    pub(crate) fn copy_external_paths(
        &mut self,
        target: PathBuf,
        sources: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        // The drag is over: clear the highlight and its pending wake.
        self.drop_hover = None;
        self.drop_hover_task = None;
        let summary = fs_ops::copy_into_target(&target, &sources);
        if let Some(root) = self.workspace_root.clone() {
            self.tree = Some(workspace::scan_tree(&root));
        }
        self.show_toast(fs_ops::summary_toast(&summary), cx);
    }

    /// Issue #116: an internal drag dropped the tree item `source` (a
    /// [`Self::file_row`] or [`Self::folder_row`] payload) onto the
    /// explorer target `target` — a folder row's folder, or the
    /// workspace root from the [`Self::explorer_header`]. Moves through
    /// the pure [`fs_ops`] helper and rescans the tree in place — the
    /// expansion state and the selected folder survive, exactly like
    /// [`Self::copy_external_paths`]. The open document follows the
    /// move: when it *is* the moved file or lives inside the moved
    /// folder, its path is remapped while the buffer and `saved_text`
    /// stay untouched, so the dirty state rides along and the document
    /// bar and open-row highlight re-derive from the new path on the
    /// next render. A same-parent drop is a silent no-op; blocked moves
    /// (clash, self/descendant) and rename failures leave the disk
    /// untouched and report through the shared toast (issue #114).
    pub(crate) fn move_internal_item(
        &mut self,
        source: PathBuf,
        target: PathBuf,
        cx: &mut Context<Self>,
    ) {
        // The drag is over: clear the highlight and its pending wake.
        self.drop_hover = None;
        self.drop_hover_task = None;
        match fs_ops::move_into_target(&source, &target) {
            // A same-parent drop: no error, no toast, nothing rescanned.
            fs_ops::MoveOutcome::Noop => {}
            fs_ops::MoveOutcome::Blocked(block) => {
                self.show_toast(fs_ops::move_block_toast(&block, &source), cx);
            }
            fs_ops::MoveOutcome::Failed => {
                self.show_toast(fs_ops::move_failed_toast(&source), cx);
            }
            fs_ops::MoveOutcome::Moved(new_path) => {
                // Keep the open document open at its new path — the
                // moved file itself, or a file inside the moved folder.
                // Textual prefix matching is the invariant the whole
                // flow keeps: tree rows, the payload, and `doc.path`
                // all derive from the same workspace root.
                if let Some(doc) = self.document.as_mut() {
                    if doc.path == source {
                        doc.path = new_path.clone();
                    } else if let Ok(rest) = doc.path.strip_prefix(&source) {
                        doc.path = new_path.join(rest);
                    }
                }
                // Rescan in place — the expansion state and the selected
                // folder survive (the `copy_external_paths` pattern).
                if let Some(root) = self.workspace_root.clone() {
                    self.tree = Some(workspace::scan_tree(&root));
                }
                self.show_toast(fs_ops::move_toast(&source, &target), cx);
            }
        }
        let image_base_dir = self
            .document
            .as_ref()
            .and_then(|doc| doc.path.parent().map(Path::to_path_buf));
        self.preview_view.update(cx, |pv, _| {
            pv.base_dir = image_base_dir;
        });
        cx.notify();
    }

}

/// Issue #116: the leaf name of an internal drag payload — the label
/// [`InternalDragPreview`] paints at the cursor.
fn drag_payload_label(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// Issue #116: the view gpui renders at the cursor while an internal
/// explorer drag is in flight — the dragged item's name on an accent
/// chip, the same colors the drop-target highlight uses, so source and
/// target read as one drag language. Created by the rows' `on_drag`
/// constructors from the `PathBuf` payload.
pub(crate) struct InternalDragPreview {
    label: String,
}

impl Render for InternalDragPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("internal-drag-preview")
            .px_2()
            .py(px(2.))
            .rounded_sm()
            .bg(cx.theme().accent)
            .text_color(rgb(OPEN_ROW_TEXT_ON_DARK))
            .text_sm()
            .child(self.label.clone())
    }
}

/// One "Recent" row (issue #63): the folder name with its full path as
/// secondary text. Clicking opens the folder when it still exists on
/// disk; a folder that vanished is dropped from the recent list and
/// the list is persisted (best-effort).
fn recent_row(folder: PathBuf, entity: Entity<SlateApp>, colors: ThemeColors) -> AnyElement {
    let name = folder
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| folder.to_string_lossy().into_owned());
    let path = folder.to_string_lossy().into_owned();
    div()
        .id(format!("recent-row-{}", folder.display()))
        .flex()
        .flex_col()
        .cursor_pointer()
        .on_click(move |_, window, cx| {
            entity.update(cx, |this, cx| {
                if folder.is_dir() {
                    // Issue #142: route through the guarded switch
                    // like every other folder-open path — the empty
                    // state can hold an open document, and it closes
                    // with the switch.
                    this.request_switch_folder(folder.clone(), window, cx);
                } else {
                    // Issue #63: gone from disk — drop it and persist.
                    this.recent.remove(&folder);
                    if let Some(config) = recent::config_dir() {
                        let _ = this.recent.save(&config);
                    }
                    // Issue #63 (PR #73 review): the empty state renders
                    // from `recent`, so notify now — otherwise the dropped
                    // row lingers until an unrelated event redraws.
                    cx.notify();
                }
            })
        })
        .child(div().child(name))
        .child(div().text_color(rgb(colors.muted)).child(path))
        .into_any_element()
}

/// Issue #99: the main-split handle's painted part. The design system's
/// default hover indicator (gpui-component `src/resizable.rs`: a 20px
/// pill at 0.35 opacity) is hard to see against the explorer's own
/// hairline border; this cue is wider, near-opaque and accent-coloured,
/// while Pressed and Dragging keep the design system's lengths and
/// opacities so the drag feel is unchanged. The hit area, cursor and
/// drag belong to the built-in handle — only the paint is replaced.
pub(crate) fn main_split_handle_appearance() -> ResizeHandleRenderer {
    Rc::new(
        |handle: &ResizeHandleContext, _window: &mut Window, cx: &mut App| {
            let axis = handle.axis();
            let (length, opacity) = match handle.state() {
                ResizeHandleState::Idle => (px(0.), 0.),
                ResizeHandleState::Hovered => (px(32.), 0.85),
                ResizeHandleState::Pressed => (px(28.), 0.6),
                ResizeHandleState::Dragging => (px(44.), 0.9),
            };
            Some(
                div()
                    // The hairline fills the handle's content area exactly
                    // — the same geometry the design system's renderer
                    // uses.
                    .flex_none()
                    .flex()
                    .bg(cx.theme().border)
                    .map(|line| match axis {
                        Axis::Horizontal => line.w(px(1.)).h_full().items_center(),
                        _ => line.h(px(1.)).w_full().items_start().justify_center(),
                    })
                    .when(length > px(0.5), |line| {
                        // A 3px pill straddling the 1px hairline (half the
                        // overhang pulled back) — the design system's
                        // INDICATOR_THICKNESS geometry.
                        let pill = div()
                            .flex_none()
                            .rounded(cx.theme().radius_full())
                            .bg(cx.theme().accent)
                            .opacity(opacity)
                            .map(|pill| match axis {
                                Axis::Horizontal => pill.w(px(3.)).h(length).ml(px(-1.)),
                                _ => pill.h(px(3.)).w(length).mt(px(-1.)),
                            });
                        line.child(pill)
                    })
                    .into_any_element(),
            )
        },
    )
}
