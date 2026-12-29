//! Issue #100: the right-side Settings panel — Reading width, Theme,
//! and Remote images (issue #170) controls in one flex row beside the
//! document.
//!
//! Issue #172 rebuilds the panel as the theme-management hub: `Reading`
//! and `Themes` are visually separated, `Light / Dark` is gone (the top
//! bar owns that switch), theme rows carry Edit / Duplicate & Edit /
//! Export / Delete / Update, and the collapsible `Theme Files & Import`
//! subsection hosts Import, GitHub install, folder/editor access,
//! Rescan, and invalid-file feedback. Status messages from every
//! Settings action render even while that subsection is collapsed.
//!
//! The panel is a plain in-flow child of the body row (`app.rs`'s
//! `render`): no backdrop, no click catcher, no dimming — the document
//! stays visible and usable next to it (issue #100 goal). The `⚙`
//! button in the mode bar's right slot (`chrome.rs`) toggles it, and
//! Escape closes it through `CancelMenu` (`app.rs`'s `on_cancel_menu`).
//! Settings and the Theme Customizer share one right-side slot
//! (REQ-004): opening the customizer closes Settings.

use super::*;
use crate::keybindings::PresetId;
use crate::theme::Theme;
use crate::theme_manage;
use crate::theme_presets;
use gpui::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, Styled, Window, div, px, rgb,
};

impl SlateApp {
    /// Issue #100 item 1: the `⚙` button handler — toggles the panel.
    /// Opening runs the same themes-dir rescan the picker runs when it
    /// opens so the theme rows reflect freshly imported or renamed
    /// files. Issue #172 (REQ-004): while the Theme Customizer occupies
    /// the right-side slot, `⚙` is a no-op so unsaved edits are never
    /// discarded silently.
    pub(crate) fn toggle_settings(&mut self, cx: &mut Context<Self>) {
        if self.theme_customizer.is_some() {
            return;
        }
        if self.settings_open {
            self.close_settings(cx);
        } else {
            self.open_settings(cx);
        }
    }

    /// Issue #172: open Settings and rescan the themes dir. A no-op
    /// when the customizer already holds the right-side slot.
    pub(crate) fn open_settings(&mut self, cx: &mut Context<Self>) {
        if self.theme_customizer.is_some() {
            return;
        }
        self.settings_open = true;
        self.refresh_settings_lists();
        cx.notify();
    }

    /// Issue #172: close Settings and drop the GitHub install form that
    /// lives inside it. An in-flight fetch's result is dropped when it
    /// lands.
    pub(crate) fn close_settings(&mut self, cx: &mut Context<Self>) {
        if !self.settings_open && self.github_install.is_none() {
            return;
        }
        self.settings_open = false;
        self.github_install = None;
        cx.notify();
    }

    /// Rescan user themes and invalid files into the Settings lists.
    fn refresh_settings_lists(&mut self) {
        match theme_manage::themes_dir() {
            Some(dir) => {
                let out = theme_manage::rescan(&dir);
                self.settings_themes = out.themes;
                self.settings_invalid = out.invalid;
            }
            None => {
                self.settings_themes = Vec::new();
                self.settings_invalid = Vec::new();
            }
        }
    }

    /// Issue #172: expand or collapse `Theme Files & Import`.
    pub(crate) fn toggle_settings_files(&mut self, cx: &mut Context<Self>) {
        self.settings_files_open = !self.settings_files_open;
        cx.notify();
    }

    /// Issue #192 (M2, C4): a Keybindings preset row click. Applies the
    /// preset live through the C2 keymap layer, best-effort persists the
    /// selection with `save_preset` (a failed save never blocks the
    /// switch — DESIGN "Recovery"; the failure surfaces through the
    /// toast), and refreshes the warnings row.
    pub(crate) fn select_keybinding_preset(&mut self, preset: PresetId, cx: &mut Context<Self>) {
        self.keybinding_preset = preset;
        keymap_layer::set_preset(preset, cx);
        self.keybinding_warnings = keymap_layer::active_warnings();
        if let Some(dir) = recent::config_dir() {
            if let Err(err) = keybindings::save_preset(&dir, preset) {
                self.show_toast(
                    format!("keybindings: preset applied, but the save failed: {err}"),
                    cx,
                );
            }
        }
        cx.notify();
    }

    /// Issue #192 (M2, C4): the `Reload` row — re-read
    /// `<config>/keybindings.toml` from disk and re-apply live, so a
    /// hand-edited file takes effect without a restart (the M2 manual
    /// smoke path). The file's `preset` field wins over the in-session
    /// selection; the warnings row and toast reflect the new load
    /// (count + first warning, the existing toast copy style).
    pub(crate) fn reload_keybindings(&mut self, cx: &mut Context<Self>) {
        keymap_layer::reload(cx);
        self.keybinding_preset = keymap_layer::active_preset();
        self.keybinding_warnings = keymap_layer::active_warnings();
        if let Some(first) = self.keybinding_warnings.first() {
            let count = self.keybinding_warnings.len();
            self.show_toast(format!("keybindings: {count} warning(s); {first}"), cx);
        }
        cx.notify();
    }

    /// Issue #192 (M2, C4): the `Open file` row — create the config
    /// directory and the starter template when missing, then open the
    /// file with the OS default handler (the `open_themes_folder`
    /// contract; under `#[cfg(test)]` the path is recorded instead of
    /// spawned).
    pub(crate) fn open_keybindings_file(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = recent::config_dir() else {
            self.show_toast("keybindings: config directory unavailable", cx);
            return;
        };
        let _ = std::fs::create_dir_all(&dir);
        if let Err(err) = keybindings::ensure_template_file(&dir) {
            self.show_toast(format!("keybindings: cannot write the template: {err}"), cx);
            return;
        }
        open_path_with_default_app(&dir.join(keybindings::FILE_NAME));
        cx.notify();
    }

    /// Issue #100 item 3 / issue #172: the panel itself. Reading and
    /// Themes are separated by headers, captions, and a divider. Active
    /// choices keep the accent `✓` marker. Every interactive row is a
    /// `debug_selector` probe for the headless tests.
    pub(crate) fn settings_panel(&self, cx: &App) -> AnyElement {
        let c = self.theme_colors;
        let entity = self.entity.clone();
        let selected_theme = crate::theme::active_user_theme().map(|theme| theme.id);

        // ----- Reading width (the issue #97 setter) -----------------
        let mut width_rows = Vec::new();
        for (preset, label) in [
            (ReadingWidth::Compact, "Compact"),
            (ReadingWidth::Comfortable, "Comfortable"),
            (ReadingWidth::Wide, "Wide"),
            (ReadingWidth::Full, "Full"),
        ] {
            let row_entity = entity.clone();
            width_rows.push(settings_row(
                format!("settings-width-{}", label.to_lowercase()),
                label,
                self.reading_width == preset,
                &c,
                Box::new(move |_, cx| {
                    row_entity.update(cx, |this, cx| this.set_reading_width(preset, cx))
                }),
            ));
        }

        // ----- Remote images (issue #170, REQ-004) -------------------
        // The offline-first toggle: `https://` image sources fetch
        // only while Enabled (default Disabled, ADR-01). The rows
        // follow the selectable-row pattern — the active choice
        // carries the accent `✓` — and run the `set_remote_images`
        // contract (persist + redraw both preview surfaces).
        let mut remote_rows = Vec::new();
        for (enabled, label) in [(true, "Enabled"), (false, "Disabled")] {
            let row_entity = entity.clone();
            remote_rows.push(settings_row(
                format!(
                    "settings-remote-{}",
                    if enabled { "enabled" } else { "disabled" }
                ),
                label,
                self.remote_images == enabled,
                &c,
                Box::new(move |_, cx| {
                    row_entity.update(cx, |this, cx| this.set_remote_images(enabled, cx))
                }),
            ));
        }

        // ----- Themes -----------------------------------------------
        let new_entity = entity.clone();
        let new_theme_row = settings_action_row(
            "settings-theme-new",
            "+ New Theme",
            &c,
            Box::new(move |window, cx| {
                new_entity.update(cx, |this, cx| this.new_theme(window, cx))
            }),
        );

        let mut theme_rows = Vec::new();
        let builtin_entity = entity.clone();
        let builtin_dup_entity = entity.clone();
        theme_rows.push(settings_theme_row(
            "settings-theme-builtin",
            "Built-in",
            selected_theme.is_none(),
            &c,
            Box::new(move |_, cx| {
                builtin_entity.update(cx, |this, cx| this.select_theme(None, cx))
            }),
            vec![settings_theme_action(
                "settings-theme-builtin-duplicate-edit",
                "Duplicate & Edit",
                &c,
                Box::new(move |window, cx| {
                    builtin_dup_entity.update(cx, |this, cx| {
                        let kind = editor_theme::active_variant(cx);
                        this.duplicate_and_edit_builtin(kind, window, cx)
                    })
                }),
            )],
        ));

        for preset in theme_presets::builtin_presets() {
            let id = preset.id.clone();
            let active = selected_theme.as_deref() == Some(preset.id.as_str());
            let label = preset.name.clone();
            let row_entity = entity.clone();
            let click_id = id.clone();
            let dup_entity = entity.clone();
            let dup_id = id.clone();
            let export_entity = entity.clone();
            let export_id = id.clone();
            theme_rows.push(settings_theme_row(
                format!("settings-theme-{id}"),
                &label,
                active,
                &c,
                Box::new(move |_, cx| {
                    row_entity.update(cx, |this, cx| this.select_theme(Some(click_id.clone()), cx))
                }),
                vec![
                    settings_theme_action(
                        format!("settings-duplicate-{id}"),
                        "Duplicate & Edit",
                        &c,
                        Box::new(move |window, cx| {
                            dup_entity.update(cx, |this, cx| {
                                this.duplicate_and_edit_preset(dup_id.clone(), window, cx)
                            })
                        }),
                    ),
                    settings_theme_action(
                        format!("settings-export-{id}"),
                        "Export…",
                        &c,
                        Box::new(move |_, cx| {
                            export_entity.update(cx, |this, cx| {
                                this.prompt_export_preset(export_id.clone(), cx)
                            })
                        }),
                    ),
                ],
            ));
        }

        for theme in &self.settings_themes {
            theme_rows.push(self.settings_user_theme_row(theme, selected_theme.as_deref(), &c));
        }

        let files_entity = entity.clone();
        let files_open = self.settings_files_open;
        let files_header = settings_action_row(
            "settings-files-toggle",
            if files_open {
                "▾ Theme Files & Import"
            } else {
                "▸ Theme Files & Import"
            },
            &c,
            Box::new(move |_, cx| {
                files_entity.update(cx, |this, cx| this.toggle_settings_files(cx))
            }),
        );

        let mut files_body = Vec::new();
        if files_open {
            let import_entity = entity.clone();
            files_body.push(settings_action_row(
                "settings-import",
                "Import…",
                &c,
                Box::new(move |_, cx| {
                    import_entity.update(cx, |this, cx| this.prompt_import_theme(cx))
                }),
            ));
            let github_entity = entity.clone();
            files_body.push(settings_action_row(
                "settings-github-install",
                "Install from GitHub…",
                &c,
                Box::new(move |window, cx| {
                    github_entity.update(cx, |this, cx| this.open_github_install(window, cx))
                }),
            ));
            let folder_entity = entity.clone();
            files_body.push(settings_action_row(
                "settings-open-folder",
                "Open Themes Folder",
                &c,
                Box::new(move |_, cx| {
                    folder_entity.update(cx, |this, cx| this.open_themes_folder(cx))
                }),
            ));
            let external_entity = entity.clone();
            files_body.push(settings_action_row(
                "settings-open-external",
                "Open in External Editor",
                &c,
                Box::new(move |_, cx| {
                    external_entity.update(cx, |this, cx| this.open_theme_file_externally(cx))
                }),
            ));
            let rescan_entity = entity.clone();
            files_body.push(settings_action_row(
                "settings-rescan",
                "Rescan",
                &c,
                Box::new(move |_, cx| rescan_entity.update(cx, |this, cx| this.rescan_themes(cx))),
            ));
        }

        let github_section = if files_open {
            self.github_install_section()
        } else {
            None
        };

        let message = self.settings_message.clone();
        let invalid = self.settings_invalid.clone();

        // ----- Keybindings (issue #192, M2 / DESIGN C4) ---------------
        // The four preset rows (Default / eclipse / emacs / vim — the
        // Vim row lands with its modal implementation, issue #193 M3).
        // A click applies the preset live through the C2 keymap layer
        // and best-effort persists the selection. The path/warning
        // rows follow the settings-invalid quiet-state idiom (muted
        // `text_xs`, hidden warning rows when empty).
        let mut keybinding_rows = Vec::new();
        for (preset, label) in [
            (PresetId::Default, "Default"),
            (PresetId::Eclipse, "Eclipse"),
            (PresetId::Emacs, "Emacs"),
            (PresetId::Vim, "Vim"),
        ] {
            let row_entity = entity.clone();
            let active = self.keybinding_preset == preset;
            keybinding_rows.push(settings_row(
                format!("settings-keybinding-preset-{}", label.to_lowercase()),
                label,
                active,
                &c,
                Box::new(move |_, cx| {
                    row_entity.update(cx, |this, cx| this.select_keybinding_preset(preset, cx))
                }),
            ));
        }

        let path_text = match recent::config_dir() {
            Some(dir) => dir.join(keybindings::FILE_NAME).display().to_string(),
            None => "config directory unavailable".to_string(),
        };
        let path_selector = "settings-keybindings-path".to_string();
        let keybinding_path_row = div()
            .id("settings-keybindings-path")
            .debug_selector(move || path_selector.clone())
            .px_2()
            .py(px(1.))
            .text_xs()
            .text_color(rgb(c.muted))
            .child(path_text)
            .into_any_element();

        let open_file_entity = entity.clone();
        let open_file_row = settings_action_row(
            "settings-keybindings-open-file",
            "Open file",
            &c,
            Box::new(move |_, cx| {
                open_file_entity.update(cx, |this, cx| this.open_keybindings_file(cx))
            }),
        );

        let reload_entity = entity.clone();
        let reload_row = settings_action_row(
            "settings-keybindings-reload",
            "Reload",
            &c,
            Box::new(move |_, cx| reload_entity.update(cx, |this, cx| this.reload_keybindings(cx))),
        );

        let keybinding_warning_rows: Vec<AnyElement> = self
            .keybinding_warnings
            .iter()
            .enumerate()
            .map(|(index, warning)| {
                let selector = format!("settings-keybindings-warning-{index}");
                div()
                    .id(selector.clone())
                    .debug_selector(move || selector.clone())
                    .px_2()
                    .py(px(1.))
                    .text_xs()
                    .text_color(rgb(c.muted))
                    .child(warning.to_string())
                    .into_any_element()
            })
            .collect();

        let mut panel = div()
            .id("settings-panel")
            .debug_selector(|| "settings-panel".to_string())
            .flex_none()
            .w(px(300.))
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .px_2()
            .py_2()
            .border_l_1()
            .border_color(rgb(c.hairline))
            .bg(rgb(c.panel_bg))
            .text_color(rgb(c.ink))
            .child(
                div()
                    .id("settings-title")
                    .px_2()
                    .pb(px(4.))
                    .text_sm()
                    .child("Settings"),
            )
            .child(settings_section(
                "settings-section-reading",
                "Reading",
                "Column width for the rendered document.",
                &c,
            ))
            .children(width_rows)
            .child(settings_divider(&c))
            .child(settings_section(
                "settings-section-remote-images",
                "Remote images",
                "Fetch https:// images in preview and PDF export.",
                &c,
            ))
            .children(remote_rows)
            .child(settings_divider(&c))
            .child(settings_section(
                "settings-section-themes",
                "Themes",
                "Select a theme, or create and edit copies.",
                &c,
            ))
            .child(new_theme_row)
            .children(theme_rows)
            .child(settings_divider(&c))
            .child(files_header)
            .children(files_body);

        if let Some(section) = github_section {
            panel = panel.child(section);
        }
        // The Keybindings section sits last: the Themes rows above it are
        // the ones the headless tests click, and their fold position must
        // not shift when a milestone adds rows to the Keybindings section
        // (issue #193 — CI proved the fold boundary is platform-metric
        // dependent, so the click-heavy section keeps a stable spot).
        panel = panel
            .child(settings_divider(&c))
            .child(settings_section(
                "settings-section-keybindings",
                "Keybindings",
                "Editor shortcut presets, overrides, and file warnings.",
                &c,
            ))
            .children(keybinding_rows)
            .child(keybinding_path_row)
            .child(open_file_row)
            .child(reload_row)
            .children(keybinding_warning_rows);
        if let Some(message) = message {
            panel = panel.child(
                div()
                    .id("settings-message")
                    .debug_selector(|| "settings-message".to_string())
                    .px_2()
                    .py(px(2.))
                    .text_xs()
                    .text_color(rgb(c.accent))
                    .child(message),
            );
        }
        if files_open {
            for (index, file) in invalid.iter().enumerate() {
                let name = file
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| file.path.display().to_string());
                let selector = format!("settings-invalid-{index}");
                panel = panel.child(
                    div()
                        .id(selector.clone())
                        .debug_selector(move || selector.clone())
                        .px_2()
                        .py(px(1.))
                        .text_xs()
                        .text_color(rgb(c.muted))
                        .child(format!("{name}: {}", file.errors.join("; "))),
                );
            }
        }

        let _ = cx;
        panel.into_any_element()
    }

    /// One user-theme row in Settings: the name selects, and the row
    /// carries Edit / Export / Delete, plus Update when the theme has a
    /// GitHub `[source]`.
    fn settings_user_theme_row(
        &self,
        theme: &Theme,
        selected_theme: Option<&str>,
        c: &ThemeColors,
    ) -> AnyElement {
        let id = theme.id.clone();
        let active = selected_theme == Some(theme.id.as_str());
        let label = theme.name.clone();
        let row_entity = self.entity.clone();
        let click_id = id.clone();
        let edit_entity = self.entity.clone();
        let edit_id = id.clone();
        let export_entity = self.entity.clone();
        let export_id = id.clone();
        let delete_entity = self.entity.clone();
        let delete_id = id.clone();
        let mut actions = vec![
            settings_theme_action(
                format!("settings-edit-{id}"),
                "Edit",
                c,
                Box::new(move |window, cx| {
                    edit_entity.update(cx, |this, cx| this.edit_theme(edit_id.clone(), window, cx))
                }),
            ),
            settings_theme_action(
                format!("settings-export-{id}"),
                "Export…",
                c,
                Box::new(move |_, cx| {
                    export_entity.update(cx, |this, cx| {
                        this.prompt_export_theme(export_id.clone(), cx)
                    })
                }),
            ),
            settings_theme_action(
                format!("settings-delete-{id}"),
                "Delete",
                c,
                Box::new(move |_, cx| {
                    delete_entity.update(cx, |this, cx| this.delete_theme(delete_id.clone(), cx))
                }),
            ),
        ];
        if theme_has_github_source(theme) {
            let update_entity = self.entity.clone();
            let update_id = id.clone();
            let updating = self.theme_updating.as_deref() == Some(theme.id.as_str());
            actions.insert(
                1,
                settings_theme_action(
                    format!("settings-update-{id}"),
                    if updating { "Updating…" } else { "Update" },
                    c,
                    Box::new(move |_, cx| {
                        update_entity
                            .update(cx, |this, cx| this.update_theme(update_id.clone(), cx))
                    }),
                ),
            );
        }
        settings_theme_row(
            format!("settings-theme-{id}"),
            &label,
            active,
            c,
            Box::new(move |_, cx| {
                row_entity.update(cx, |this, cx| this.select_theme(Some(click_id.clone()), cx))
            }),
            actions,
        )
    }
}

/// Issue #100 item 3 / issue #172: one section header with a short
/// caption describing the controls under it.
fn settings_section(id: &'static str, label: &str, caption: &str, c: &ThemeColors) -> AnyElement {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .px_2()
        .pt(px(8.))
        .pb(px(2.))
        .flex()
        .flex_col()
        .child(
            div()
                .text_xs()
                .text_color(rgb(c.ink))
                .child(label.to_string()),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(c.muted))
                .child(caption.to_string()),
        )
        .into_any_element()
}

/// A hairline divider between Settings sections.
fn settings_divider(c: &ThemeColors) -> AnyElement {
    div()
        .id("settings-divider")
        .h(px(1.))
        .my_2()
        .bg(rgb(c.hairline))
        .into_any_element()
}

/// Issue #100 item 3: one selectable row — the label on the left, an
/// accent `✓` marker when the row is the active choice.
fn settings_row(
    id: String,
    label: &str,
    active: bool,
    c: &ThemeColors,
    on_click: Box<dyn Fn(&mut Window, &mut App)>,
) -> AnyElement {
    let selector = id.clone();
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px_2()
        .py(px(6.))
        .rounded_sm()
        .cursor_pointer()
        .text_xs()
        .text_color(rgb(if active { c.accent } else { c.ink }))
        .when(!active, |row| {
            row.hover(|style| style.bg(rgb(c.hover_wash)))
        })
        .child(label.to_string())
        .when(active, |row| row.child("✓"))
        .on_click(move |_, window, cx| on_click(window, cx))
        .into_any_element()
}

/// A theme row: the name selects, action buttons sit on the right, and
/// the active choice keeps the accent marker on the name.
fn settings_theme_row(
    id: impl Into<String>,
    label: &str,
    active: bool,
    c: &ThemeColors,
    on_select: Box<dyn Fn(&mut Window, &mut App)>,
    actions: Vec<AnyElement>,
) -> AnyElement {
    let id = id.into();
    let selector = id.clone();
    let name_id = format!("{id}-name");
    let name_selector = name_id.clone();
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .flex()
        .flex_row()
        .items_center()
        .px_2()
        .py(px(4.))
        .rounded_sm()
        .text_xs()
        .text_color(rgb(if active { c.accent } else { c.ink }))
        .child(
            div()
                .id(name_id)
                .debug_selector(move || name_selector.clone())
                .flex_1()
                .overflow_x_hidden()
                .cursor_pointer()
                .child(if active {
                    format!("{label} ✓")
                } else {
                    label.to_string()
                })
                .on_click(move |_, window, cx| on_select(window, cx)),
        )
        .children(actions)
        .into_any_element()
}

/// One compact action button on a Settings theme row.
fn settings_theme_action(
    id: impl Into<String>,
    label: &str,
    c: &ThemeColors,
    on_click: Box<dyn Fn(&mut Window, &mut App)>,
) -> AnyElement {
    let id = id.into();
    let selector = id.clone();
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .px_1()
        .ml_1()
        .rounded_sm()
        .border_1()
        .border_color(rgb(c.control_border))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(c.hover_wash)))
        .child(label.to_string())
        .on_click(move |_, window, cx| on_click(window, cx))
        .into_any_element()
}

/// A full-width Settings action row (`+ New Theme`, file operations).
fn settings_action_row(
    id: &'static str,
    label: &str,
    c: &ThemeColors,
    on_click: Box<dyn Fn(&mut Window, &mut App)>,
) -> AnyElement {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex()
        .flex_row()
        .items_center()
        .px_2()
        .py(px(6.))
        .rounded_sm()
        .cursor_pointer()
        .text_xs()
        .text_color(rgb(c.ink))
        .hover(|style| style.bg(rgb(c.hover_wash)))
        .child(label.to_string())
        .on_click(move |_, window, cx| on_click(window, cx))
        .into_any_element()
}
