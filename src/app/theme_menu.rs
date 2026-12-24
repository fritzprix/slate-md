//! Issue #91: the theme picker — select a user theme (or the built-in)
//! and manage user theme files from one overlay menu.
//!
//! The menu follows the folder context menu's pattern (`folder_menu.rs`):
//! a transparent full-window click catcher plus a panel, dismissed by a
//! catcher click or Escape (the `CancelMenu` binding). The "Themes"
//! button in the mode bar's right slot (`chrome.rs`) opens it.
//!
//! Management actions live on `SlateApp` with the path as an argument
//! (issue #91 item 8): the dialog code only obtains the path and then
//! calls the handler, and the headless tests call the handlers directly
//! — no OS dialog is needed to test any flow.
//!
//! Selection contract (item 6): `select_theme` sets or clears the
//! `theme` slot, runs `Theme::change` with the current mode (repainting
//! every window — the cached `PreviewView` included), re-applies the
//! editor/syntax overlay, persists `theme-state.toml` best-effort, and
//! notifies. Deleting the active user theme falls back to the built-in
//! through the same steps, so the state file and repaint follow.

use super::*;
use crate::theme::Theme;
use crate::theme_manage;
use gpui::{
    AnyElement, ClickEvent, InteractiveElement, IntoElement, ParentElement, Styled, Window, div,
    px, rgb,
};

/// The picker's "Built-in" row label (issue #91 item 7).
pub(crate) const THEME_MENU_BUILTIN: &str = "Built-in";

/// Issue #91 item 7: the open theme picker — the scanned user theme
/// list, the per-file rescan errors, and the last operation message
/// (success or error; issue #91 item 9 renders both).
#[derive(Default)]
pub(crate) struct ThemeMenu {
    /// Valid user themes from the last rescan (sorted by file name).
    pub(crate) themes: Vec<Theme>,
    /// Files that failed to parse/validate in the last rescan.
    pub(crate) invalid: Vec<theme_manage::InvalidFile>,
    /// The last operation's message; replaced by the next operation.
    pub(crate) message: Option<String>,
}

impl SlateApp {
    /// Opens the picker: rescans the themes dir into fresh menu state.
    /// An unresolvable config dir shows an error message in the menu
    /// instead (issue #91 item 8).
    pub(crate) fn open_theme_menu(&mut self, cx: &mut Context<Self>) {
        self.theme_menu = Some(match theme_manage::themes_dir() {
            Some(dir) => {
                let out = theme_manage::rescan(&dir);
                ThemeMenu {
                    themes: out.themes,
                    invalid: out.invalid,
                    message: None,
                }
            }
            None => ThemeMenu {
                message: Some("theme directory unavailable".to_string()),
                ..Default::default()
            },
        });
        cx.notify();
    }

    pub(crate) fn close_theme_menu(&mut self, cx: &mut Context<Self>) {
        if self.theme_menu.take().is_some() {
            cx.notify();
        }
    }

    /// Issue #91 item 6: select a theme by id — `None` selects the
    /// built-in (clears the slot). An id that no longer resolves (the
    /// file vanished between the rescan and the click) shows an error
    /// and leaves the active theme unchanged.
    pub(crate) fn select_theme(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        let selected = match id {
            None => None,
            Some(id) => {
                let Some(dir) = theme_manage::themes_dir() else {
                    self.set_theme_menu_message("theme directory unavailable".to_string(), cx);
                    return;
                };
                match theme_manage::rescan(&dir)
                    .themes
                    .into_iter()
                    .find(|t| t.id == id)
                {
                    Some(theme) => Some(theme),
                    None => {
                        self.set_theme_menu_message(format!("no theme file for id {id:?}"), cx);
                        return;
                    }
                }
            }
        };
        crate::theme::set_active_user_theme(selected);
        self.refresh_theme(cx);
    }

    /// The #82/#91 repaint + persistence contract: `Theme::change` with
    /// the current mode refreshes every window (the cached
    /// `PreviewView` included), `apply_active_editor_theme` re-applies
    /// the editor/syntax overlay the change reloaded over, the selected
    /// theme id + variant persist best-effort, and the shell notifies.
    fn refresh_theme(&mut self, cx: &mut Context<Self>) {
        let variant = editor_theme::active_variant(cx);
        let mode = match variant {
            VariantKind::Light => ThemeMode::Light,
            VariantKind::Dark => ThemeMode::Dark,
        };
        gpui_component::Theme::change(mode, None, cx);
        editor_theme::apply_active_editor_theme(cx);
        if let Some(dir) = recent::config_dir() {
            let _ = ThemeState::active(variant).save(&dir);
        }
        cx.notify();
    }

    /// Issue #91 item 8 — import: copy a theme file into the themes dir,
    /// rescan so the imported theme shows in the list, and never select
    /// it. An invalid source shows its errors and writes nothing.
    pub(crate) fn import_theme(&mut self, source: PathBuf, cx: &mut Context<Self>) {
        let Some(dir) = theme_manage::themes_dir() else {
            self.set_theme_menu_message("theme directory unavailable".to_string(), cx);
            return;
        };
        match theme_manage::import(&dir, &source) {
            Ok(imported) => {
                let suffix = if imported.renamed {
                    " (id collision — renamed)"
                } else {
                    ""
                };
                self.rescan_themes(cx);
                self.set_theme_menu_message(format!("Imported {}{suffix}", imported.theme.id), cx);
            }
            Err(err) => self.set_theme_menu_message(err.to_string(), cx),
        }
    }

    /// Issue #91 item 8 — duplicate a built-in as an editable user copy.
    pub(crate) fn duplicate_builtin_theme(&mut self, kind: VariantKind, cx: &mut Context<Self>) {
        let Some(dir) = theme_manage::themes_dir() else {
            self.set_theme_menu_message("theme directory unavailable".to_string(), cx);
            return;
        };
        match theme_manage::duplicate_builtin(&dir, kind) {
            Ok(theme) => {
                self.rescan_themes(cx);
                self.set_theme_menu_message(format!("Duplicated built-in as {}", theme.id), cx);
            }
            Err(err) => self.set_theme_menu_message(err.to_string(), cx),
        }
    }

    /// Issue #91 item 8 — export: copy a theme file to `dest`
    /// (overwriting). The save dialog only obtains `dest` and calls this.
    pub(crate) fn export_theme(&mut self, id: String, dest: PathBuf, cx: &mut Context<Self>) {
        let Some(dir) = theme_manage::themes_dir() else {
            self.set_theme_menu_message("theme directory unavailable".to_string(), cx);
            return;
        };
        match theme_manage::export(&dir, &id, &dest) {
            Ok(()) => {
                self.set_theme_menu_message(format!("Exported {id} to {}", dest.display()), cx)
            }
            Err(err) => self.set_theme_menu_message(err.to_string(), cx),
        }
    }

    /// Issue #91 item 8 — delete a user theme. When the deleted theme is
    /// the active one, the built-in is selected through the same steps
    /// as `select_theme` (`None`), so `theme-state.toml` gets the
    /// built-in id and the windows repaint.
    pub(crate) fn delete_theme(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(dir) = theme_manage::themes_dir() else {
            self.set_theme_menu_message("theme directory unavailable".to_string(), cx);
            return;
        };
        match theme_manage::delete(&dir, &id) {
            Ok(()) => {
                let variant = editor_theme::active_variant(cx);
                let was_active = crate::theme::active_theme_id(variant) == id;
                if was_active {
                    crate::theme::set_active_user_theme(None);
                }
                self.rescan_themes(cx);
                self.set_theme_menu_message(format!("Deleted {id}"), cx);
                if was_active {
                    self.refresh_theme(cx);
                }
            }
            Err(err) => self.set_theme_menu_message(err.to_string(), cx),
        }
    }

    /// Replaces the menu's scanned lists from a fresh rescan (issue #91
    /// item 8 — every management action ends here except selection).
    fn rescan_themes(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = theme_manage::themes_dir() else {
            return;
        };
        if let Some(menu) = self.theme_menu.as_mut() {
            let out = theme_manage::rescan(&dir);
            menu.themes = out.themes;
            menu.invalid = out.invalid;
        }
        cx.notify();
    }

    /// Sets the menu's message line (issue #91 item 9 — errors render
    /// here; they never close the app or change the active theme).
    fn set_theme_menu_message(&mut self, message: String, cx: &mut Context<Self>) {
        if let Some(menu) = self.theme_menu.as_mut() {
            menu.message = Some(message);
        }
        cx.notify();
    }

    /// Import dialog: pick one theme file, then hand the path to
    /// [`Self::import_theme`] (the handler is the testable seam).
    fn prompt_import_theme(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import a theme file".into()),
        });
        let entity = self.entity.clone();
        cx.spawn(async move |_entity, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(path) = paths.first().cloned() {
                    cx.update(|cx| {
                        let _ = entity.update(cx, |this, cx| this.import_theme(path, cx));
                    });
                }
            }
        })
        .detach();
    }

    /// Export dialog: save-path prompt suggested `<id>.slate-theme.toml`,
    /// then the path goes to [`Self::export_theme`].
    fn prompt_export_theme(&mut self, id: String, cx: &mut Context<Self>) {
        let directory = theme_manage::themes_dir().unwrap_or_else(|| PathBuf::from("."));
        let suggested = format!("{id}{}", theme_manage::THEME_FILE_SUFFIX);
        let rx = cx.prompt_for_new_path(&directory, Some(suggested.as_str()));
        let entity = self.entity.clone();
        cx.spawn(async move |_entity, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                cx.update(|cx| {
                    let _ = entity.update(cx, |this, cx| this.export_theme(id, path, cx));
                });
            }
        })
        .detach();
    }

    /// Issue #91 item 7: the picker overlay — a transparent full-window
    /// click catcher (any outside click dismisses) plus the panel: the
    /// "Built-in" row, one row per valid user theme (name click selects;
    /// Export…/Delete per row), the management actions, and the message
    /// + invalid-file area (item 9). Escape closes via `CancelMenu`.
    pub(crate) fn theme_menu_overlay(&self) -> AnyElement {
        let Some(menu) = self.theme_menu.as_ref() else {
            return div().id("theme-menu-none").into_any_element();
        };
        let catcher_entity = self.entity.clone();
        let c = self.theme_colors;
        let selected_id = crate::theme::active_user_theme().map(|theme| theme.id);

        let mut panel = div()
            .id("theme-menu-panel")
            // Issue #91 review (G1): the panel is a `BlockMouse`
            // hitbox — gpui's hit test stops collecting behind it
            // (gpui-0.3.0 `src/window.rs:1198`), so a click inside the
            // panel never reaches the catcher's `on_click` painted
            // behind it and the picker stays open for row actions and
            // for the async import/export dialog messages. Same
            // pattern as gpui-component's dialog layer
            // (`gpui-component-1.0.0/src/dialog/dialog.rs:779`).
            .occlude()
            .absolute()
            .top(px(50.))
            .right(px(12.))
            .w(px(300.))
            .max_h(px(420.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .py_1()
            .rounded_sm()
            .border_1()
            .border_color(rgb(c.control_border))
            .bg(rgb(c.surface))
            .text_color(rgb(c.ink));

        // The built-in row — active whenever no user theme is selected.
        let entity = self.entity.clone();
        panel = panel.child(theme_menu_row(
            "theme-menu-builtin",
            THEME_MENU_BUILTIN,
            selected_id.is_none(),
            &c,
            move |_, _, cx| entity.update(cx, |this, cx| this.select_theme(None, cx)),
        ));

        // One row per valid user theme: name selects, Export…/Delete act.
        for theme in &menu.themes {
            let theme_id = theme.id.clone();
            let active = selected_id.as_deref() == Some(theme.id.as_str());
            let entity = self.entity.clone();
            let select_id = theme_id.clone();
            let entity2 = self.entity.clone();
            let export_id = theme_id.clone();
            let entity3 = self.entity.clone();
            let delete_id = theme_id.clone();
            panel = panel.child(user_theme_row(
                theme,
                active,
                &c,
                move |_, _, cx| {
                    entity.update(cx, |this, cx| {
                        this.select_theme(Some(select_id.clone()), cx)
                    })
                },
                move |_, _, cx| {
                    entity2.update(cx, |this, cx| {
                        this.prompt_export_theme(export_id.clone(), cx)
                    })
                },
                move |_, _, cx| {
                    entity3.update(cx, |this, cx| this.delete_theme(delete_id.clone(), cx))
                },
            ));
        }

        // Management actions (issue #91 item 8).
        panel = panel.child(
            div()
                .id("theme-menu-sep")
                .h(px(1.))
                .my_1()
                .bg(rgb(c.hairline)),
        );
        let entity = self.entity.clone();
        panel = panel.child(theme_menu_row(
            "theme-menu-import",
            "Import…",
            false,
            &c,
            move |_, _, cx| entity.update(cx, |this, cx| this.prompt_import_theme(cx)),
        ));
        for (id, kind, label) in [
            (
                "theme-menu-dup-light",
                VariantKind::Light,
                "Duplicate built-in Light",
            ),
            (
                "theme-menu-dup-dark",
                VariantKind::Dark,
                "Duplicate built-in Dark",
            ),
        ] {
            let entity = self.entity.clone();
            panel = panel.child(theme_menu_row(id, label, false, &c, move |_, _, cx| {
                entity.update(cx, |this, cx| this.duplicate_builtin_theme(kind, cx))
            }));
        }
        let entity = self.entity.clone();
        panel = panel.child(theme_menu_row(
            "theme-menu-rescan",
            "Rescan",
            false,
            &c,
            move |_, _, cx| entity.update(cx, |this, cx| this.rescan_themes(cx)),
        ));

        // Message area + invalid files (issue #91 item 9).
        if let Some(message) = &menu.message {
            panel = panel.child(
                div()
                    .id("theme-menu-message")
                    .px_3()
                    .py(px(2.))
                    .text_xs()
                    .text_color(rgb(c.accent))
                    .child(message.clone()),
            );
        }
        for (index, file) in menu.invalid.iter().enumerate() {
            let name = file
                .path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| file.path.display().to_string());
            panel = panel.child(
                div()
                    .id(format!("theme-menu-invalid-{index}"))
                    .px_3()
                    .py(px(1.))
                    .text_xs()
                    .text_color(rgb(c.muted))
                    .child(format!("{name}: {}", file.errors.join("; "))),
            );
        }

        div()
            .id("theme-menu-overlay")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .on_click(move |_, _, cx| {
                catcher_entity.update(cx, |this, cx| this.close_theme_menu(cx))
            })
            .child(panel.into_any_element())
            .into_any_element()
    }
}

/// One picker row (issue #91 item 7): a clickable label. The active row
/// takes the accent fill like the variant segment's active cell.
fn theme_menu_row(
    id: &str,
    label: &str,
    active: bool,
    colors: &ThemeColors,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id.to_string())
        .flex()
        .items_center()
        .px_3()
        .py_1()
        .text_sm()
        .cursor_pointer()
        .text_color(rgb(if active { 0xffffff } else { colors.ink }))
        .bg(rgb(if active {
            colors.accent
        } else {
            colors.surface
        }))
        .when(!active, |this| {
            this.hover(|style| style.bg(rgb(colors.hover_wash)))
        })
        .child(label.to_string())
        .on_click(on_click)
}

/// A user theme row: the name (click selects) plus Export…/Delete
/// action buttons on the right.
fn user_theme_row(
    theme: &Theme,
    active: bool,
    colors: &ThemeColors,
    on_select: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_export: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_delete: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(format!("theme-row-{}", theme.id))
        .flex()
        .items_center()
        .px_3()
        .py_1()
        .text_sm()
        .text_color(rgb(if active { 0xffffff } else { colors.ink }))
        .bg(rgb(if active {
            colors.accent
        } else {
            colors.surface
        }))
        .child(
            div()
                .id(format!("theme-name-{}", theme.id))
                .flex_1()
                .overflow_x_hidden()
                .cursor_pointer()
                .child(theme.name.clone())
                .on_click(on_select),
        )
        .child(theme_action_button(
            format!("theme-export-{}", theme.id),
            "Export…",
            colors,
            on_export,
        ))
        .child(theme_action_button(
            format!("theme-delete-{}", theme.id),
            "Delete",
            colors,
            on_delete,
        ))
}

/// A small action button inside a user theme row.
fn theme_action_button(
    id: String,
    label: &str,
    colors: &ThemeColors,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px_2()
        .py(px(1.))
        .ml_1()
        .rounded_sm()
        .border_1()
        .border_color(rgb(colors.control_border))
        .text_xs()
        .cursor_pointer()
        .hover(|style| style.bg(rgb(colors.hover_wash)))
        .child(label.to_string())
        .on_click(on_click)
}
