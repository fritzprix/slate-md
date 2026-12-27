//! Issue #113: the File dropdown — the menu the in-window menu bar's
//! `File` trigger (`menu_bar` in `chrome.rs`) opens.
//!
//! It follows the folder context menu / theme picker pattern: a
//! transparent full-window click catcher (outside click dismisses) plus
//! the panel anchored below the trigger, dismissed by Escape too (the
//! `CancelMenu` binding, `on_cancel_menu` in `app.rs`).
//!
//! Every row delegates to an existing contract handler: `New File` →
//! [`SlateApp::on_new_file`] (⌘N), `Open Folder…` →
//! [`SlateApp::prompt_open_folder`] (Ctrl/⌘O), `Save` →
//! [`SlateApp::on_save`] (⌘S), `Close File` → [`SlateApp::on_close_file`]
//! (⌘W), `Quit` → [`SlateApp::on_quit`] (⌘Q). `Open Recent ▸` is a
//! hover flyout (the theme picker's hover contract, issue #92): entering
//! the row expands the [`recent::RecentFolders`] list, leaving the whole
//! trigger+list group collapses it. Selecting a folder routes through
//! [`SlateApp::request_switch_folder`], so a dirty document confirms
//! first (decision #12, extended by issue #113). `Export PDF…` (issue
//! #134, design §5.4) closes the dropdown and opens the PDF export
//! popover. `Save`, `Export PDF…`, and `Close File` render disabled —
//! muted, no hover, no click handler — when no document is open.
//!
//! Kept GPUI-thin like the other menu modules: all decision logic lives
//! in the pure [`crate::close_flow`] module.

use super::*;
use gpui::{
    AnyElement, App, Entity, InteractiveElement, IntoElement, ParentElement, Styled, Window, div,
    px, rgb,
};

/// Dropdown panel width (issue #113).
const FILE_MENU_W: f32 = 200.0;

// ----- entry labels (issue #113) --------------------------------------
// "Open Folder…" reuses `EXPLORER_EMPTY_ACTION` — the same wording the
// explorer empty state shows.
const FILE_MENU_NEW: &str = "New File";
const FILE_MENU_RECENT_CLOSED: &str = "Open Recent ▸";
const FILE_MENU_RECENT_OPEN: &str = "Open Recent ▾";
const FILE_MENU_SAVE: &str = "Save";
const FILE_MENU_EXPORT_PDF: &str = "Export PDF…";
const FILE_MENU_CLOSE: &str = "Close File";
const FILE_MENU_QUIT: &str = "Quit";
const FILE_MENU_NO_RECENTS: &str = "No recent folders";

impl SlateApp {
    /// Issue #113: open the dropdown. The other overlays close first —
    /// the theme picker's close restores a hover preview
    /// ([`SlateApp::close_theme_menu`]), the context menu and the
    /// issue-#134 PDF export popover simply drop.
    /// (A trigger click while another menu is open also reaches that
    /// menu's click catcher, which closes it — the explicit closes here
    /// keep the state machine correct for direct handler calls.)
    pub(crate) fn open_file_menu(&mut self, cx: &mut Context<Self>) {
        self.close_context_menu(cx);
        self.close_theme_menu(cx);
        // Issue #134: the PDF export popover closes the other way too
        // — the menus are mutually exclusive.
        self.close_pdf_menu(cx);
        self.file_menu_open = true;
        self.recent_submenu_open = false;
        cx.notify();
    }

    /// Issue #113: close the dropdown — catcher click, Escape, or the
    /// trigger again. The recent submenu collapses with it.
    pub(crate) fn close_file_menu(&mut self, cx: &mut Context<Self>) {
        if self.file_menu_open {
            self.file_menu_open = false;
            self.recent_submenu_open = false;
            cx.notify();
        }
    }

    /// Issue #113: the `File` trigger toggles the dropdown — a second
    /// click closes it (the Themes button's contract, issue #92).
    pub(crate) fn toggle_file_menu(&mut self, cx: &mut Context<Self>) {
        if self.file_menu_open {
            self.close_file_menu(cx);
        } else {
            self.open_file_menu(cx);
        }
    }

    /// Issue #113: the recent flyout expands when the pointer enters
    /// the "Open Recent" trigger row. The headless tests call this
    /// directly — hover is not simulatable on the test platform, the
    /// same handler seam the issue #91/#92 picker tests use.
    pub(crate) fn open_recent_submenu(&mut self, cx: &mut Context<Self>) {
        if !self.recent_submenu_open {
            self.recent_submenu_open = true;
            cx.notify();
        }
    }

    /// Issue #113: the flyout collapses when the pointer leaves the
    /// whole trigger+list group — the group wrapper's hover-end
    /// handler owns the collapse (the picker's split contract, issue
    /// #92: only hover-start acts on the row itself).
    pub(crate) fn close_recent_submenu(&mut self, cx: &mut Context<Self>) {
        if self.recent_submenu_open {
            self.recent_submenu_open = false;
            cx.notify();
        }
    }

    /// Issue #113: the dropdown overlay — a transparent full-window
    /// click catcher (any click outside dismisses; gpui bubbles the
    /// click to the catcher from the panel rows too, so a row action is
    /// always followed by the dismissal) plus the panel anchored below
    /// the `File` trigger. Escape closes via `CancelMenu`.
    pub(crate) fn file_menu_overlay(&self) -> AnyElement {
        if !self.file_menu_open {
            return div().id("file-menu-closed").into_any_element();
        }
        let c = self.theme_colors;
        let catcher_entity = self.entity.clone();
        let has_doc = self.document.is_some();

        let mut panel = div()
            .id("file-menu-panel")
            // Issue #113: test-build probe — the headless tests click
            // the rows and assert the panel's presence.
            .debug_selector(|| "file-menu-panel".to_string())
            .absolute()
            .top(px(MENU_BAR_H))
            .left(px(8.))
            .w(px(FILE_MENU_W))
            .flex()
            .flex_col()
            .py_1()
            .rounded_sm()
            .border_1()
            .border_color(rgb(c.control_border))
            .bg(rgb(c.surface))
            .text_color(rgb(c.ink))
            .text_sm();

        // ----- navigation entries ------------------------------------

        // New File — the ⌘N contract (no workspace: the handler no-ops,
        // same as the keyboard shortcut).
        let entity = self.entity.clone();
        panel = panel.child(file_menu_row(
            "file-menu-new",
            FILE_MENU_NEW,
            &c,
            true,
            Some(Box::new(move |window, cx| {
                entity.update(cx, |this, cx| {
                    this.close_file_menu(cx);
                    this.on_new_file(&NewFile, window, cx);
                });
            })),
        ));

        // Open Folder… — the Ctrl/⌘O contract; the OS prompt's
        // resolution routes through `request_switch_folder`, so a dirty
        // document confirms before the workspace changes, and the open
        // document closes with the switch (issue #142).
        let entity = self.entity.clone();
        panel = panel.child(file_menu_row(
            "file-menu-open-folder",
            EXPLORER_EMPTY_ACTION,
            &c,
            true,
            Some(Box::new(move |window, cx| {
                entity.update(cx, |this, cx| {
                    this.close_file_menu(cx);
                    this.prompt_open_folder(window, cx);
                });
            })),
        ));

        // Open Recent ▸ — a hover flyout: the trigger row and the
        // submenu share one hover group, so the list collapses only
        // when the pointer leaves the whole group. The trigger row
        // carries no click handler on purpose — a click anywhere in
        // the panel bubbles to the overlay's catcher, which dismisses
        // the menu, so a click-toggle could never survive its own
        // dismissal.
        let recent_label = if self.recent_submenu_open {
            FILE_MENU_RECENT_OPEN
        } else {
            FILE_MENU_RECENT_CLOSED
        };
        let group_entity = self.entity.clone();
        let group = div().id("file-menu-recent-group").flex().flex_col();
        let mut group = group.on_hover(move |hovered, _, cx| {
            if !*hovered {
                group_entity.update(cx, |this, cx| this.close_recent_submenu(cx));
            }
        });
        group = group.child(recent_trigger_row(recent_label, self.entity.clone(), &c));
        if self.recent_submenu_open {
            let folders = self.recent.folders().to_vec();
            if folders.is_empty() {
                // Issue #63: the explorer hides its Recent section when
                // empty; the flyout says so instead of vanishing.
                group = group.child(file_menu_row(
                    "file-menu-recent-empty",
                    FILE_MENU_NO_RECENTS,
                    &c,
                    false,
                    None,
                ));
            } else {
                for (index, folder) in folders.iter().enumerate() {
                    group = group.child(recent_folder_row(index, folder, self.entity.clone(), &c));
                }
            }
        }
        panel = panel.child(group.into_any_element());

        // ----- document actions ---------------------------------------

        // Hairline separator between the navigation and document groups.
        panel = panel.child(
            div()
                .id("file-menu-separator")
                .mx_2()
                .my_1()
                .h(px(1.))
                .bg(rgb(c.hairline)),
        );

        // Save — the ⌘S contract; disabled without a document.
        let entity = self.entity.clone();
        panel = panel.child(file_menu_row(
            "file-menu-save",
            FILE_MENU_SAVE,
            &c,
            has_doc,
            Some(Box::new(move |window, cx| {
                entity.update(cx, |this, cx| {
                    this.close_file_menu(cx);
                    this.on_save(&SaveFile, window, cx);
                });
            })),
        ));

        // Export PDF… — issue #134 (design §5.4, decision #2 option C):
        // closes the dropdown and opens the PDF export popover — the
        // same popover the mode-bar `PDF ▾` button and the ⇧⌘E /
        // Ctrl+Shift+E action toggle (the popover caption documents
        // the row). Disabled without a document, like Save and Close.
        let entity = self.entity.clone();
        panel = panel.child(file_menu_row(
            "file-menu-export-pdf",
            FILE_MENU_EXPORT_PDF,
            &c,
            has_doc,
            Some(Box::new(move |_, cx| {
                entity.update(cx, |this, cx| {
                    this.close_file_menu(cx);
                    this.open_pdf_menu(cx);
                });
            })),
        ));

        // Close File — the ⌘W contract; disabled without a document.
        let entity = self.entity.clone();
        panel = panel.child(file_menu_row(
            "file-menu-close",
            FILE_MENU_CLOSE,
            &c,
            has_doc,
            Some(Box::new(move |window, cx| {
                entity.update(cx, |this, cx| {
                    this.close_file_menu(cx);
                    this.on_close_file(&CloseFile, window, cx);
                });
            })),
        ));

        // Quit — the ⌘Q contract (a dirty document confirms).
        let entity = self.entity.clone();
        panel = panel.child(file_menu_row(
            "file-menu-quit",
            FILE_MENU_QUIT,
            &c,
            true,
            Some(Box::new(move |window, cx| {
                entity.update(cx, |this, cx| {
                    this.close_file_menu(cx);
                    this.on_quit(&QuitApp, window, cx);
                });
            })),
        ));

        div()
            .id("file-menu-overlay")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .on_click(move |_, _, cx| {
                catcher_entity.update(cx, |this, cx| this.close_file_menu(cx))
            })
            .child(panel.into_any_element())
            .into_any_element()
    }
}

/// One dropdown row (issue #113): the settings panel's row chrome family.
/// A disabled row (`Save` / `Close File` without a document, or the
/// empty-recent placeholder) renders muted — no pointer cursor, no
/// hover, and no click handler; a click on it falls through to the
/// overlay's catcher, which only dismisses the menu.
fn file_menu_row(
    id: &'static str,
    label: &str,
    c: &ThemeColors,
    enabled: bool,
    on_click: Option<Box<dyn Fn(&mut Window, &mut App)>>,
) -> AnyElement {
    let selector = id.to_string();
    let mut row = div()
        .id(id)
        .debug_selector(move || selector.clone())
        .px_3()
        .py(px(5.))
        .text_sm()
        .text_color(rgb(if enabled { c.ink } else { c.muted }));
    if enabled {
        row = row
            .cursor_pointer()
            .hover(|style| style.bg(rgb(c.hover_wash)));
        if let Some(on_click) = on_click {
            row = row.on_click(move |_, window, cx| on_click(window, cx));
        }
    }
    row.child(label.to_string()).into_any_element()
}

/// The "Open Recent ▸" trigger row (issue #113): hover-only — entering
/// the row expands the recent-folder flyout. It carries no click
/// handler on purpose: a click inside the panel bubbles to the
/// overlay's catcher, which dismisses the menu, so a click-toggle
/// could never survive its own dismissal. The group wrapper's
/// hover-end handler owns the collapse (the picker's split contract,
/// issue #92).
fn recent_trigger_row(label: &str, entity: Entity<SlateApp>, colors: &ThemeColors) -> AnyElement {
    let selector = "file-menu-recent".to_string();
    let row = div()
        .id("file-menu-recent")
        .debug_selector(move || selector.clone())
        .px_3()
        .py(px(5.))
        .text_sm()
        .cursor_pointer()
        .text_color(rgb(colors.ink))
        .hover(|style| style.bg(rgb(colors.hover_wash)))
        .child(label.to_string());
    row.on_hover(move |hovered, _, cx| {
        if *hovered {
            entity.update(cx, |this, cx| this.open_recent_submenu(cx));
        }
    })
    .into_any_element()
}

/// One "Open Recent" submenu row (issue #113): the folder name over its
/// muted path, like the explorer's recent rows. Selecting an existing
/// folder routes through [`SlateApp::request_switch_folder`] (a dirty
/// document confirms first); a folder that vanished from disk is dropped
/// from the list and persisted — the explorer row's contract (issue
/// #63).
fn recent_folder_row(
    index: usize,
    folder: &Path,
    entity: Entity<SlateApp>,
    c: &ThemeColors,
) -> AnyElement {
    let name = folder
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| folder.to_string_lossy().into_owned());
    let path = folder.to_string_lossy().into_owned();
    let selector = format!("file-menu-recent-row-{index}");
    let row_entity = entity.clone();
    let row_target = folder.to_path_buf();
    div()
        .id(format!("file-menu-recent-row-{index}"))
        .debug_selector(move || selector.clone())
        .flex()
        .flex_col()
        .px_3()
        .py(px(4.))
        .cursor_pointer()
        .text_sm()
        .hover(|style| style.bg(rgb(c.hover_wash)))
        .on_click(move |_, window, cx| {
            row_entity.update(cx, |this, cx| {
                if row_target.is_dir() {
                    this.close_file_menu(cx);
                    this.request_switch_folder(row_target.clone(), window, cx);
                } else {
                    // Issue #63: gone from disk — drop it and persist.
                    this.recent.remove(&row_target);
                    if let Some(config) = recent::config_dir() {
                        let _ = this.recent.save(&config);
                    }
                    cx.notify();
                }
            });
        })
        .child(div().child(name))
        .child(div().text_color(rgb(c.muted)).child(path))
        .into_any_element()
}
