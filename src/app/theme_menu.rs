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
//!
//! Issue #92 layers a hover preview on the picker: entering a theme row
//! shows that theme at once (slot swap + repaint, no `theme-state.toml`
//! write), leaving the list or closing the picker shows the committed
//! theme again, and a row click commits through the #91 selection path.

use super::*;
use crate::theme::Theme;
use crate::theme_manage;
use crate::theme_presets;
use gpui::{
    AnyElement, ClickEvent, InteractiveElement, IntoElement, ParentElement, Styled, Window, div,
    px, rgb,
};

/// The picker's "Built-in" row label (issue #91 item 7). Issue #158
/// reuses it as the `Built-in` section header label — the section and
/// its row share the name on purpose (SPEC REQ-008: the sections are
/// `Built-in` / `Presets` / `User Themes`).
pub(crate) const THEME_MENU_BUILTIN: &str = "Built-in";

/// Issue #158 (REQ-008): the picker's other two section header labels.
/// The headers are muted, non-clickable rows inside the theme list —
/// the built-in row, the four registry presets, and the scanned user
/// themes each sit under their own header.
pub(crate) const THEME_MENU_SECTION_PRESETS: &str = "Presets";
pub(crate) const THEME_MENU_SECTION_USER: &str = "User Themes";

/// Issue #91 item 7: the open theme picker — the scanned user theme
/// list, the per-file rescan errors, and the last operation message
/// (success or error; issue #91 item 9 renders both). Issue #92 item 1
/// adds the preview state: `committed_id` (what a selection commits
/// to) stays separate from the shown theme — the `theme` slot — while
/// `previewing`/`preview_id` track the hovered row.
#[derive(Default)]
pub(crate) struct ThemeMenu {
    /// Valid user themes from the last rescan (sorted by file name).
    pub(crate) themes: Vec<Theme>,
    /// Files that failed to parse/validate in the last rescan.
    pub(crate) invalid: Vec<theme_manage::InvalidFile>,
    /// The last operation's message; replaced by the next operation.
    pub(crate) message: Option<String>,
    /// Issue #92: the theme id a selection commits — captured when the
    /// picker opens (the slot at open) and re-synced after every
    /// committed change. Hover previews restore to this id and never
    /// write `theme-state.toml` (issue #92 items 3–4).
    pub(crate) committed_id: String,
    /// Issue #92: whether a hover preview is active. `preview_id` names
    /// the previewed theme (`None` = the built-in row); the flag keeps
    /// "no preview" distinct from "previewing the built-in".
    pub(crate) previewing: bool,
    pub(crate) preview_id: Option<String>,
}

impl SlateApp {
    /// Opens the picker: rescans the themes dir into fresh menu state.
    /// An unresolvable config dir shows an error message in the menu
    /// instead (issue #91 item 8). Issue #92: the open also captures
    /// the committed theme id — the slot as it stands — so hover
    /// previews know what to restore.
    pub(crate) fn open_theme_menu(&mut self, cx: &mut Context<Self>) {
        // Issue #134: the PDF export popover closes when another menu
        // opens — the menus are mutually exclusive (the File dropdown
        // and context menu keep the same contract).
        self.close_pdf_menu(cx);
        let committed_id = crate::theme::active_theme_id(editor_theme::active_variant(cx));
        self.theme_menu = Some(match theme_manage::themes_dir() {
            Some(dir) => {
                let out = theme_manage::rescan(&dir);
                ThemeMenu {
                    themes: out.themes,
                    invalid: out.invalid,
                    message: None,
                    committed_id,
                    previewing: false,
                    preview_id: None,
                }
            }
            None => ThemeMenu {
                message: Some("theme directory unavailable".to_string()),
                committed_id,
                ..Default::default()
            },
        });
        cx.notify();
    }

    pub(crate) fn close_theme_menu(&mut self, cx: &mut Context<Self>) {
        if self.theme_menu.is_some() {
            // Issue #92 item 4: closing without a selection (catcher
            // click, Escape, or the "Themes" button) shows the
            // committed theme again — the restore never writes state.
            self.restore_committed_theme(cx);
            self.theme_menu = None;
            // Issue #149: the install form dies with the picker — an
            // in-flight fetch's result is dropped when it lands.
            self.github_install = None;
            cx.notify();
        }
    }

    /// Issue #91 item 6: select a theme by id — `None` selects the
    /// built-in (clears the slot). Issue #158 (design §5): a `preset-*`
    /// id resolves from the compiled-in registry (no themes-dir
    /// lookup); any other id looks up a user theme as before. An id
    /// that no longer resolves (the file vanished between the rescan
    /// and the click) shows an error and leaves the active theme
    /// unchanged.
    pub(crate) fn select_theme(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        let selected = match id {
            None => None,
            Some(id) => {
                // Issue #158: presets first — they need no dir and no
                // rescan (the registry is compiled in).
                if let Some(preset) = theme_presets::builtin_preset_by_id(&id) {
                    Some(preset)
                } else {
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
            }
        };
        crate::theme::set_active_user_theme(selected);
        self.refresh_theme(cx);
        // Issue #92 item 5: the click commits — the picker's committed
        // id follows the selection and any hover preview ends.
        self.sync_committed_after_commit(cx);
    }

    /// The #82/#91 repaint + persistence contract: [`Self::repaint_theme`]
    /// (every window refreshes, the cached `PreviewView` included, and
    /// the editor/syntax overlay re-applies) plus the best-effort
    /// `theme-state.toml` write of the selected theme id + variant.
    /// `pub(crate)` for issue #148: the customizer's Save commits the
    /// active theme through this same contract.
    pub(crate) fn refresh_theme(&mut self, cx: &mut Context<Self>) {
        let variant = editor_theme::active_variant(cx);
        self.repaint_theme(cx);
        if let Some(dir) = recent::config_dir() {
            let _ = ThemeState::active(variant).save(&dir);
        }
    }

    /// Issue #92: the repaint half of [`Self::refresh_theme`] without
    /// the state write — hover previews and preview restores show a
    /// theme without committing it. The slot must already hold the
    /// theme to show. `Theme::change` with the current mode refreshes
    /// every window (the cached `PreviewView` included) and
    /// `apply_active_editor_theme` re-applies the editor/syntax overlay
    /// the change reloaded over.
    #[allow(dead_code)]
    pub(crate) fn repaint_theme(&mut self, cx: &mut Context<Self>) {
        let variant = editor_theme::active_variant(cx);
        let mode = match variant {
            VariantKind::Light => ThemeMode::Light,
            VariantKind::Dark => ThemeMode::Dark,
        };
        gpui_component::Theme::change(mode, None, cx);
        editor_theme::apply_active_editor_theme(cx);
        cx.notify();
    }

    /// Issue #92 item 2: hover preview — show the hovered theme at once
    /// (slot swap + repaint) without touching `theme-state.toml`.
    /// `None` previews the built-in row. Issue #158 (design §5): a
    /// `preset-*` id resolves from the compiled-in registry. An id that
    /// no longer resolves (the file vanished between the rescan and the
    /// hover) leaves the current preview alone; re-hovering the same
    /// theme is a no-op.
    pub(crate) fn preview_theme(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        let theme = match self.theme_menu.as_ref() {
            Some(menu) => match id.as_deref() {
                None => None,
                Some(want) => {
                    if theme_presets::is_builtin_preset_id(want) {
                        theme_presets::builtin_preset_by_id(want)
                    } else {
                        match menu.themes.iter().find(|t| t.id == want) {
                            Some(theme) => Some(theme.clone()),
                            None => return,
                        }
                    }
                }
            },
            None => return,
        };
        if let Some(menu) = self.theme_menu.as_mut() {
            if menu.previewing && menu.preview_id == id {
                return;
            }
            menu.previewing = true;
            menu.preview_id = id;
        }
        crate::theme::set_active_user_theme(theme);
        self.repaint_theme(cx);
    }

    /// Issue #92 items 3–4: show the committed theme again — the pointer
    /// leaving the theme list and the picker closing both call this.
    /// Resolution goes through [`theme_manage::restore_selected_theme`]
    /// (a built-in id or a vanished file resolves to the built-in), and
    /// the repaint never writes state. A no-op when nothing is being
    /// previewed.
    pub(crate) fn restore_committed_theme(&mut self, cx: &mut Context<Self>) {
        let committed_id = match self.theme_menu.as_ref() {
            Some(menu) if menu.previewing => menu.committed_id.clone(),
            _ => return,
        };
        // The preview ends here: clearing the flags lets a later hover
        // of the same row preview again (the no-op guard compares them).
        if let Some(menu) = self.theme_menu.as_mut() {
            menu.previewing = false;
            menu.preview_id = None;
        }
        let theme = theme_manage::restore_selected_theme(&committed_id);
        crate::theme::set_active_user_theme(theme);
        self.repaint_theme(cx);
    }

    /// Issue #92 item 5: after a committed change (a selection click, or
    /// deleting the active theme), the picker's committed id follows the
    /// new slot and any hover preview ends.
    fn sync_committed_after_commit(&mut self, cx: &mut Context<Self>) {
        if let Some(menu) = self.theme_menu.as_mut() {
            let variant = editor_theme::active_variant(cx);
            menu.committed_id = crate::theme::active_theme_id(variant);
            menu.previewing = false;
            menu.preview_id = None;
        }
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

    /// Issue #158 (REQ-008): duplicate a built-in preset as an editable
    /// user copy — the `preset-` prefix is stripped for the copy's id
    /// (`preset-nord` → `nord`, collision-suffixed `nord-2`, …) and the
    /// copy is re-validated before it lands in the themes dir. The
    /// preset itself stays read-only in code (design trade-off 1).
    pub(crate) fn duplicate_preset_theme(&mut self, preset_id: String, cx: &mut Context<Self>) {
        let Some(dir) = theme_manage::themes_dir() else {
            self.set_theme_menu_message("theme directory unavailable".to_string(), cx);
            return;
        };
        match theme_manage::duplicate_preset(&dir, &preset_id) {
            Ok(theme) => {
                self.rescan_themes(cx);
                self.set_theme_menu_message(format!("Duplicated preset as {}", theme.id), cx);
            }
            Err(err) => self.set_theme_menu_message(err.to_string(), cx),
        }
    }

    /// Issue #158 (REQ-008): preset export dialog — save-path prompt
    /// suggested `<base>.slate-theme.toml` (the `preset-` prefix
    /// stripped), then the path goes to [`Self::export_preset_theme`].
    fn prompt_export_preset(&mut self, preset_id: String, cx: &mut Context<Self>) {
        let directory = theme_manage::themes_dir().unwrap_or_else(|| PathBuf::from("."));
        let suggested = format!(
            "{}{}",
            theme_presets::preset_base_id(&preset_id),
            theme_manage::THEME_FILE_SUFFIX
        );
        let rx = cx.prompt_for_new_path(&directory, Some(suggested.as_str()));
        let entity = self.entity.clone();
        cx.spawn(async move |_entity, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                cx.update(|cx| {
                    let _ =
                        entity.update(cx, |this, cx| this.export_preset_theme(preset_id, path, cx));
                });
            }
        })
        .detach();
    }

    /// Issue #158 (REQ-008): export a preset — copy its registry
    /// manifest verbatim to `dest` (overwriting; no themes-dir write
    /// and no id rewrite, so re-importing exercises the reserved
    /// `preset-*` collision rule). The save dialog only obtains `dest`
    /// and calls this.
    pub(crate) fn export_preset_theme(
        &mut self,
        preset_id: String,
        dest: PathBuf,
        cx: &mut Context<Self>,
    ) {
        match theme_manage::export_preset(&preset_id, &dest) {
            Ok(()) => self
                .set_theme_menu_message(format!("Exported {preset_id} to {}", dest.display()), cx),
            Err(err) => self.set_theme_menu_message(err.to_string(), cx),
        }
    }

    /// Issue #91 item 8 — delete a user theme. When the deleted theme is
    /// the **committed** one, the built-in is selected through the same
    /// steps as `select_theme` (`None`), so `theme-state.toml` gets the
    /// built-in id and the windows repaint. Review (G2): a hover preview
    /// never triggers that fallback — deleting a theme that was only
    /// previewed drops the preview and shows the committed theme again,
    /// without a state write.
    pub(crate) fn delete_theme(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(dir) = theme_manage::themes_dir() else {
            self.set_theme_menu_message("theme directory unavailable".to_string(), cx);
            return;
        };
        match theme_manage::delete(&dir, &id) {
            Ok(()) => {
                // Review (G2): "active" means the committed theme — the
                // live slot may hold a hover preview of this id or of
                // another one, and a preview must never decide the
                // commit-side fallback.
                let was_committed = match self.theme_menu.as_ref() {
                    Some(menu) => menu.committed_id == id,
                    None => crate::theme::active_theme_id(editor_theme::active_variant(cx)) == id,
                };
                let was_previewed = match self.theme_menu.as_ref() {
                    Some(menu) => {
                        menu.previewing && menu.preview_id.as_deref() == Some(id.as_str())
                    }
                    None => false,
                };
                if was_committed {
                    crate::theme::set_active_user_theme(None);
                }
                self.rescan_themes(cx);
                self.set_theme_menu_message(format!("Deleted {id}"), cx);
                if was_committed {
                    self.refresh_theme(cx);
                    // Issue #92: the fallback commit moves the picker's
                    // committed id to the built-in.
                    self.sync_committed_after_commit(cx);
                } else if was_previewed {
                    // The deleted theme was only hovered, never
                    // committed: drop the preview and show the
                    // committed theme again — no state write.
                    self.restore_committed_theme(cx);
                }
            }
            Err(err) => self.set_theme_menu_message(err.to_string(), cx),
        }
    }

    /// Replaces the menu's scanned lists from a fresh rescan (issue #91
    /// item 8 — every management action ends here except selection).
    /// `pub(crate)` for issues #149 and #150: the GitHub install and
    /// update flows and the theme watcher's hot-reload end in a rescan
    /// like every other management action.
    pub(crate) fn rescan_themes(&mut self, cx: &mut Context<Self>) {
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
    /// `pub(crate)` for issue #149: the GitHub install/update flows
    /// surface their messages through this same channel.
    pub(crate) fn set_theme_menu_message(&mut self, message: String, cx: &mut Context<Self>) {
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
    /// theme list in three sections (issue #158, REQ-008 — `Built-in`,
    /// `Presets`, `User Themes`), the management actions, and the
    /// message + invalid-file area (item 9). The built-in row and the
    /// user theme rows keep their #91/#92/#148/#149 behavior; the
    /// preset rows add registry selection, hover preview, and
    /// Duplicate…/Export… actions (no Delete — presets are read-only).
    /// Escape closes via `CancelMenu`.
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

        // Issue #92: the theme rows live in one list container whose
        // hover end restores the committed theme (item 3) — entering a
        // row previews that theme in turn (item 2), and leaving the
        // list (to the management actions, the message area, or outside
        // the panel) shows the committed theme again without a state
        // write. Review (G1): gpui's `MouseExitEvent` is platform-
        // generated only when the mouse leaves the whole window
        // (`gpui-0.3.0 src/interactive.rs:685`), so the list keys off
        // the hover end callback, which fires when leaving the
        // element's own bounds.
        let list_entity = self.entity.clone();
        let list = div().id("theme-menu-list").flex().flex_col();
        let mut list = list.on_hover(move |hovered, _, cx| {
            if !*hovered {
                list_entity.update(cx, |this, cx| this.restore_committed_theme(cx));
            }
        });

        // Issue #158 (REQ-008): the `Built-in` section header — a
        // muted, non-clickable label above the built-in row.
        list = list.child(theme_menu_section(
            "theme-menu-section-builtin",
            THEME_MENU_BUILTIN,
            &c,
        ));

        // The built-in row — active whenever no user theme is shown;
        // hovering previews the built-in (issue #92 item 2). Issue
        // #148 (REQ-004): the row also carries `Duplicate & Edit` —
        // the built-in itself has no file, so the action duplicates it
        // (the collision rule makes the copy unique) and opens the
        // fresh copy in the live customizer.
        let entity = self.entity.clone();
        let hover_entity = self.entity.clone();
        let dup_entity = self.entity.clone();
        list = list.child(builtin_theme_row(
            selected_id.is_none(),
            &c,
            move |_, _, cx| entity.update(cx, |this, cx| this.select_theme(None, cx)),
            move |_, window, cx| {
                dup_entity.update(cx, |this, cx| {
                    let kind = editor_theme::active_variant(cx);
                    this.duplicate_and_edit_builtin(kind, window, cx)
                })
            },
            Some(Box::new(move |_, cx| {
                hover_entity.update(cx, |this, cx| this.preview_theme(None, cx))
            })),
        ));

        // Issue #158 (REQ-008): the `Presets` section — one row per
        // compiled-in registry preset (Nord, Catppuccin, Gruvbox,
        // Solarized). The name click commits through the same
        // `select_theme` contract (the preset branch resolves the id
        // from the registry); hovering previews colors + typography
        // with no state write (#92's contract, extended to presets);
        // `Duplicate`/`Export…` act, and there is no `Delete` — the
        // preset stays read-only in code (design trade-off 1).
        list = list.child(theme_menu_section(
            "theme-menu-section-presets",
            THEME_MENU_SECTION_PRESETS,
            &c,
        ));
        for preset in theme_presets::builtin_presets() {
            let preset_id = preset.id.clone();
            let active = selected_id.as_deref() == Some(preset.id.as_str());
            let entity = self.entity.clone();
            let select_id = preset_id.clone();
            let entity2 = self.entity.clone();
            let dup_id = preset_id.clone();
            let entity3 = self.entity.clone();
            let export_id = preset_id.clone();
            let entity4 = self.entity.clone();
            let preview_preset_id = preset_id;
            list = list.child(preset_theme_row(
                preset,
                active,
                &c,
                move |_, _, cx| {
                    entity.update(cx, |this, cx| {
                        this.select_theme(Some(select_id.clone()), cx)
                    })
                },
                move |_, _, cx| {
                    entity2.update(cx, |this, cx| {
                        this.duplicate_preset_theme(dup_id.clone(), cx)
                    })
                },
                move |_, _, cx| {
                    entity3.update(cx, |this, cx| {
                        this.prompt_export_preset(export_id.clone(), cx)
                    })
                },
                Box::new(move |_, cx| {
                    entity4.update(cx, |this, cx| {
                        this.preview_theme(Some(preview_preset_id.clone()), cx)
                    })
                }),
            ));
        }

        // Issue #158 (REQ-008): the `User Themes` section header —
        // always rendered so the three-section layout is stable.
        list = list.child(theme_menu_section(
            "theme-menu-section-user",
            THEME_MENU_SECTION_USER,
            &c,
        ));

        // One row per valid user theme: name selects, Edit/Duplicate…/
        // Export…/Delete act, hover previews (issue #92 item 2).
        // Issue #148: `Edit` opens the live customizer on the file.
        // Issue #149 (REQ-008): themes carrying a GitHub `[source]`
        // also get the manual `Update` button.
        for theme in &menu.themes {
            let theme_id = theme.id.clone();
            let active = selected_id.as_deref() == Some(theme.id.as_str());
            let entity = self.entity.clone();
            let select_id = theme_id.clone();
            let entity2 = self.entity.clone();
            let edit_id = theme_id.clone();
            let entity3 = self.entity.clone();
            let export_id = theme_id.clone();
            let entity4 = self.entity.clone();
            let delete_id = theme_id.clone();
            let entity5 = self.entity.clone();
            let preview_id = theme_id.clone();
            let has_source = theme_has_github_source(theme);
            let updating = self.theme_updating.as_deref() == Some(theme.id.as_str());
            let entity6 = self.entity.clone();
            let update_id = theme_id.clone();
            let on_update: Option<Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>> =
                if has_source {
                    Some(Box::new(move |_, _, cx| {
                        entity6.update(cx, |this, cx| this.update_theme(update_id.clone(), cx))
                    }))
                } else {
                    None
                };
            list = list.child(user_theme_row(
                theme,
                active,
                &c,
                move |_, _, cx| {
                    entity.update(cx, |this, cx| {
                        this.select_theme(Some(select_id.clone()), cx)
                    })
                },
                move |_, window, cx| {
                    entity2.update(cx, |this, cx| this.edit_theme(edit_id.clone(), window, cx))
                },
                move |_, _, cx| {
                    entity3.update(cx, |this, cx| {
                        this.prompt_export_theme(export_id.clone(), cx)
                    })
                },
                move |_, _, cx| {
                    entity4.update(cx, |this, cx| this.delete_theme(delete_id.clone(), cx))
                },
                Box::new(move |_, cx| {
                    entity5.update(cx, |this, cx| {
                        this.preview_theme(Some(preview_id.clone()), cx)
                    })
                }),
                on_update,
                updating,
            ));
        }
        panel = panel.child(list);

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
            None,
        ));
        // Issue #149 (REQ-007): the `Install from GitHub…` entry — the
        // row opens the inline input form inside the picker panel
        // (design §4: discovery + fetch run on a background worker;
        // the network is touched only by this explicit click).
        let entity = self.entity.clone();
        panel = panel.child(theme_menu_row(
            "theme-menu-github-install",
            "Install from GitHub…",
            false,
            &c,
            move |_, window, cx| entity.update(cx, |this, cx| this.open_github_install(window, cx)),
            None,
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
            panel = panel.child(theme_menu_row(
                id,
                label,
                false,
                &c,
                move |_, _, cx| {
                    entity.update(cx, |this, cx| this.duplicate_builtin_theme(kind, cx))
                },
                None,
            ));
        }
        // Issue #148 (REQ-004): one-click access to the underlying
        // files — both create the themes dir when absent and hand the
        // path to the OS default handler.
        let entity = self.entity.clone();
        panel = panel.child(theme_menu_row(
            "theme-menu-open-folder",
            "Open Themes Folder",
            false,
            &c,
            move |_, _, cx| entity.update(cx, |this, cx| this.open_themes_folder(cx)),
            None,
        ));
        let entity = self.entity.clone();
        panel = panel.child(theme_menu_row(
            "theme-menu-open-external",
            "Open in External Editor",
            false,
            &c,
            move |_, _, cx| entity.update(cx, |this, cx| this.open_theme_file_externally(cx)),
            None,
        ));

        let entity = self.entity.clone();
        panel = panel.child(theme_menu_row(
            "theme-menu-rescan",
            "Rescan",
            false,
            &c,
            move |_, _, cx| entity.update(cx, |this, cx| this.rescan_themes(cx)),
            None,
        ));

        // Issue #149: the install form (input / progress / selection
        // list) renders inside the picker panel, above the message
        // area. `None` when the form is closed.
        if let Some(section) = self.github_install_section() {
            panel = panel.child(section);
        }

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
/// Issue #92: theme rows carry an optional hover-preview callback (run
/// when the pointer enters the row); management rows pass `None`.
fn theme_menu_row(
    id: &str,
    label: &str,
    active: bool,
    colors: &ThemeColors,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_preview: Option<Box<dyn Fn(&mut Window, &mut App) + 'static>>,
) -> impl IntoElement {
    let row = div()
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
        .on_click(on_click);
    // Only the hover start previews; the list container's exit handler
    // owns the restore, so row-exit transitions (row to row) never
    // flicker the committed theme back.
    match on_preview {
        Some(preview) => row.on_hover(move |hovered, window, app_cx| {
            if *hovered {
                preview(window, app_cx);
            }
        }),
        None => row,
    }
}

/// A user theme row: the name (click selects) plus Edit/Export…/Delete
/// action buttons on the right (issue #148 adds `Edit` — the live
/// customizer's entry point). Issue #149 (REQ-008): a theme carrying a
/// GitHub `[source]` also shows the manual `Update` button (`on_update`
/// `Some`, labelled "Updating…" while its fetch is in flight).
/// Issue #92: hovering anywhere on the row previews the theme
/// (`on_preview`).
#[allow(clippy::too_many_arguments)]
fn user_theme_row(
    theme: &Theme,
    active: bool,
    colors: &ThemeColors,
    on_select: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_edit: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_export: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_delete: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_preview: Box<dyn Fn(&mut Window, &mut App) + 'static>,
    on_update: Option<Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
    updating: bool,
) -> impl IntoElement {
    let row_selector = format!("theme-row-{}", theme.id);
    let name_selector = format!("theme-name-{}", theme.id);
    let mut row = div()
        .id(format!("theme-row-{}", theme.id))
        // Issue #158: the row ids double as the headless-test probes.
        .debug_selector(move || row_selector.clone())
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
                .debug_selector(move || name_selector.clone())
                .flex_1()
                .overflow_x_hidden()
                .cursor_pointer()
                .child(theme.name.clone())
                .on_click(on_select),
        );
    row = row.child(theme_action_button(
        format!("theme-edit-{}", theme.id),
        "Edit",
        colors,
        on_edit,
    ));
    if let Some(on_update) = on_update {
        row = row.child(theme_action_button(
            format!("theme-update-{}", theme.id),
            if updating { "Updating…" } else { "Update" },
            colors,
            on_update,
        ));
    }
    row = row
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
        ));
    row.on_hover(move |hovered, window, app_cx| {
        if *hovered {
            on_preview(window, app_cx);
        }
    })
}

/// Issue #148: the built-in row — the label selects the built-in and
/// the `Duplicate & Edit` action duplicates it into a unique user copy
/// that opens in the live customizer (REQ-003: built-ins are never
/// overwritten in place). The hover preview keeps the #92 contract.
fn builtin_theme_row(
    active: bool,
    colors: &ThemeColors,
    on_select: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_duplicate: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_preview: Option<Box<dyn Fn(&mut Window, &mut App) + 'static>>,
) -> impl IntoElement {
    let row = div()
        .id("theme-menu-builtin")
        // Issue #158: the row id doubles as the headless-test probe.
        .debug_selector(|| "theme-menu-builtin".to_string())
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
                .id("theme-menu-builtin-name")
                .flex_1()
                .overflow_x_hidden()
                .cursor_pointer()
                .child(THEME_MENU_BUILTIN.to_string())
                .on_click(on_select),
        )
        .child(theme_action_button(
            "theme-menu-builtin-duplicate-edit".to_string(),
            "Duplicate & Edit",
            colors,
            on_duplicate,
        ));
    match on_preview {
        Some(preview) => row.on_hover(move |hovered, window, app_cx| {
            if *hovered {
                preview(window, app_cx);
            }
        }),
        None => row,
    }
}

/// A small action button inside a user theme row.
/// `pub(crate)` for issue #149: the install form's `Cancel` and the
/// selection rows reuse the same button styling. Issue #158: the
/// button id doubles as the headless-test probe (the settings panel's
/// row pattern), so preset `Duplicate`/`Export…` buttons are
/// probe-visible too.
pub(crate) fn theme_action_button(
    id: String,
    label: &str,
    colors: &ThemeColors,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let selector = id.clone();
    div()
        .id(id)
        .debug_selector(move || selector.clone())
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

/// Issue #158 (REQ-008): one muted, non-clickable section header
/// inside the picker's theme list — `Built-in`, `Presets`, or
/// `User Themes`. Styled after the settings panel's section labels
/// (muted `text_xs`); the `debug_selector` probe lets the headless
/// structural tests assert the section layout.
fn theme_menu_section(id: &'static str, label: &str, colors: &ThemeColors) -> impl IntoElement {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .px_3()
        .pt(px(6.))
        .pb(px(2.))
        .text_xs()
        .text_color(rgb(colors.muted))
        .child(label.to_string())
}

/// Issue #158 (REQ-008): a built-in preset row — the name (click
/// selects through the `select_theme` preset branch) plus `Duplicate`
/// and `Export…` action buttons on the right. Presets are read-only in
/// code (design trade-off 1: duplicate to get an editable copy), so
/// there is no `Edit` and no `Delete`. Hovering previews the preset
/// like every other theme row (#92's contract, extended to registry
/// ids); the row and its controls carry `debug_selector` probes for
/// the headless structural tests.
fn preset_theme_row(
    preset: &Theme,
    active: bool,
    colors: &ThemeColors,
    on_select: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_duplicate: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_export: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_preview: Box<dyn Fn(&mut Window, &mut App) + 'static>,
) -> impl IntoElement {
    let row_selector = format!("theme-row-{}", preset.id);
    let name_selector = format!("theme-name-{}", preset.id);
    let mut row = div()
        .id(format!("theme-row-{}", preset.id))
        .debug_selector(move || row_selector.clone())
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
                .id(format!("theme-name-{}", preset.id))
                .debug_selector(move || name_selector.clone())
                .flex_1()
                .overflow_x_hidden()
                .cursor_pointer()
                .child(preset.name.clone())
                .on_click(on_select),
        );
    row = row
        .child(theme_action_button(
            format!("theme-duplicate-{}", preset.id),
            "Duplicate",
            colors,
            on_duplicate,
        ))
        .child(theme_action_button(
            format!("theme-export-{}", preset.id),
            "Export…",
            colors,
            on_export,
        ));
    row.on_hover(move |hovered, window, app_cx| {
        if *hovered {
            on_preview(window, app_cx);
        }
    })
}
