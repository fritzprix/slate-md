use std::rc::Rc;

use super::*;
use gpui::{
    AnyElement, App, Axis, FontWeight, InteractiveElement, IntoElement, ParentElement, Styled,
    Window, div, px, rgb,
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

impl SlateApp {
    pub(crate) fn on_open_folder(&mut self, _: &OpenFolder, _window: &mut Window, cx: &mut Context<Self>) {
        self.prompt_open_folder(cx);
    }

    pub(crate) fn prompt_open_folder(&mut self, cx: &mut Context<Self>) {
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
                        // Issue #113: the prompt's resolution routes
                        // through the dirty-document guard like the
                        // File menu's recent rows — the async context
                        // carries no `Window`, and the switch destroys
                        // no buffer, so none is needed.
                        let _ = entity.update(cx, |this, cx| this.request_switch_folder(dir, cx));
                    });
                }
            }
        })
        .detach();
    }

    /// Issue #113: switch the workspace with the dirty-document guard
    /// (decision #12, extended): a dirty document confirms first via
    /// the unsaved-changes dialog; a clean or absent one switches at
    /// once. The open document *survives* the switch — this confirmation
    /// guards the context change, not a buffer replacement — so no
    /// inline block edit is folded first (nothing is destroyed; the
    /// check reads the buffer as it stands, unlike [`Self::on_quit`]).
    /// Used by `Open Folder…` (explorer empty state, mode-bar shortcut,
    /// and the File menu row) and the File menu's `Open Recent ▸` rows.
    pub(crate) fn request_switch_folder(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        match decide_close(
            CloseIntent::SwitchFolder(dir.clone()),
            self.document.is_some(),
            self.is_dirty(cx),
        ) {
            CloseDecision::Proceed => self.set_workspace_root(dir, cx),
            CloseDecision::Confirm(_) => {
                self.pending_close = Some(PendingClose::SwitchFolder(dir));
                cx.notify();
            }
        }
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
        self.folder_menu = None;
        // Issue #66: a pending inline new-file input targets the old
        // workspace's folder — it cannot survive the switch.
        self.pending_new_file = None;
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
                    .on_click(move |_, _, cx| {
                        entity.update(cx, |this, cx| this.prompt_open_folder(cx))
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
    pub(crate) fn explorer_header(&self) -> AnyElement {
        let c = self.theme_colors;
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
            .into_any_element()
    }

    /// Scrollable tree container.
    pub(crate) fn tree_scroll(&self, tint: u32, dirty: bool) -> AnyElement {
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
        // two cases never double-render.
        if self.workspace_root.as_ref() == Some(&node.path)
            && self
                .pending_new_file
                .as_ref()
                .is_some_and(|pending| pending.target == node.path)
        {
            rows.push(self.new_file_input_row(depth));
        }
        for sub in &node.subdirs {
            rows.push(self.folder_row(sub, depth));
            // Issue #66: a subfolder's input sits directly under its
            // row, indented like that folder's files — expanded or
            // not, the input stays visible under the folder it
            // targets.
            if self
                .pending_new_file
                .as_ref()
                .is_some_and(|pending| pending.target == sub.path)
            {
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
    pub(crate) fn new_file_input_row(&self, depth: usize) -> AnyElement {
        let Some(pending) = self.pending_new_file.as_ref() else {
            return div().id("new-file-input-none").into_any_element();
        };
        let indent = ROW_PAD_LEFT + INDENT_STEP * (depth as f32 + 1.0);
        div()
            .id("explorer-new-file-input-row")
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
    /// opens the context menu (decision #11, option C) via `on_aux_click`
    /// — gpui dispatches only left-button clicks to `on_click`, so the
    /// `is_secondary` check inside it would never fire.
    pub(crate) fn folder_row(&self, node: &DirNode, depth: usize) -> AnyElement {
        let c = self.theme_colors;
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
            .hover(|style| style.bg(rgb(c.hover_wash)))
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
                .child(div().id(format!("file-name-{}", path.display())).flex_1().child(label));
        } else {
            // Issue #114: the non-Markdown indicator — a distinct glyph
            // plus the muted italic label (`muted`, the chrome color
            // the empty states use).
            row = row.child("◇").child(
                div()
                    .id(format!("file-name-{}", path.display()))
                    .flex_1()
                    .italic()
                    .text_color(rgb(c.muted))
                    .child(label),
            );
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
        row.into_any_element()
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
        .on_click(move |_, _, cx| {
            entity.update(cx, |this, cx| {
                if folder.is_dir() {
                    this.set_workspace_root(folder.clone(), cx);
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
