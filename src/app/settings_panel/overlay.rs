//! The Settings overlay renderer (issue #231): `settings_overlay` with
//! all four tab bodies plus its private `settings_user_theme_row`
//! helper — moved verbatim from the `settings_panel` module root
//! (move-only split). The facade keeps the modal shell, tab navigation,
//! keybinding actions, and the shared row/section builder helpers, which
//! this submodule reaches through `use super::*;`.

use super::*;

impl SlateApp {
    /// Issue #199: the Settings overlay — a centered modal window over
    /// the document area with a left vertical tab nav. Reading and
    /// Themes keep their section headers, captions, and dividers; active
    /// choices keep the accent `✓` marker. Every interactive row is a
    /// `debug_selector` probe for the headless tests; the container is
    /// `settings-overlay` and the nav rows are `settings-tab-*`.
    pub(crate) fn settings_overlay(&self, window: &Window, cx: &App) -> AnyElement {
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

        // ----- Files & Import pane (issue #199) -----------------------
        // The issue #172 `Theme Files & Import` fold is gone: these rows
        // are the dedicated tab's content, so they are built
        // unconditionally and only laid out while that tab is active.
        let mut files_rows = Vec::new();
        let import_entity = entity.clone();
        files_rows.push(settings_action_row(
            "settings-import",
            "Import…",
            &c,
            Box::new(move |_, cx| {
                import_entity.update(cx, |this, cx| this.prompt_import_theme(cx))
            }),
        ));
        let github_entity = entity.clone();
        files_rows.push(settings_action_row(
            "settings-github-install",
            "Install from GitHub…",
            &c,
            Box::new(move |window, cx| {
                github_entity.update(cx, |this, cx| this.open_github_install(window, cx))
            }),
        ));
        let folder_entity = entity.clone();
        files_rows.push(settings_action_row(
            "settings-open-folder",
            "Open Themes Folder",
            &c,
            Box::new(move |_, cx| folder_entity.update(cx, |this, cx| this.open_themes_folder(cx))),
        ));
        let external_entity = entity.clone();
        files_rows.push(settings_action_row(
            "settings-open-external",
            "Open in External Editor",
            &c,
            Box::new(move |_, cx| {
                external_entity.update(cx, |this, cx| this.open_theme_file_externally(cx))
            }),
        ));
        let rescan_entity = entity.clone();
        files_rows.push(settings_action_row(
            "settings-rescan",
            "Rescan",
            &c,
            Box::new(move |_, cx| rescan_entity.update(cx, |this, cx| this.rescan_themes(cx))),
        ));

        // The corrupt-theme-file rows live in this tab now (issue #199:
        // errors are never hidden behind a collapsed fold).
        let invalid = self.settings_invalid.clone();
        let files_invalid_rows: Vec<AnyElement> = invalid
            .iter()
            .enumerate()
            .map(|(index, file)| {
                let name = file
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| file.path.display().to_string());
                let selector = format!("settings-invalid-{index}");
                div()
                    .id(selector.clone())
                    .debug_selector(move || selector.clone())
                    .px_2()
                    .py(px(1.))
                    .text_xs()
                    .text_color(rgb(c.muted))
                    .child(format!("{name}: {}", file.errors.join("; ")))
                    .into_any_element()
            })
            .collect();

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

        // Issue #201 (M3, DESIGN Decision 3): the explicit-save row —
        // the "unsaved changes" badge + Save button while the draft is
        // dirty — and the close/reload Save-Discard prompt, both
        // rendered by the keybinding table module.
        let save_row_elements =
            crate::app::keybinding_table::keybinding_save_row_elements(&entity, &c);
        let prompt_element =
            crate::app::keybinding_table::keybinding_prompt_elements(self, &entity, &c);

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

        // Issue #200 (M2, DESIGN §5.2): the effective binding table —
        // search filter, Vim read-only banner, per-row capture and
        // Restore — sits in the Keybindings tab between the header
        // (preset selector + Open file + Reload) and the footer (config
        // path + warnings). The search input entity is created lazily
        // in `app.rs`'s render (it needs the window).
        let keybinding_table_elements =
            crate::app::keybinding_table::keybinding_table_elements(self, &entity, &c);

        // ----- Tab panes (issue #199) ----------------------------------
        // Only the active tab's rows are laid out; every probe ID keeps
        // its rail-era name so the headless suite's row-level assertions
        // stay valid (the container and the fold toggle are the only
        // renames/removals).
        let mut pane: Vec<AnyElement> = Vec::new();
        match self.settings_tab {
            SettingsTab::General => {
                pane.push(settings_section(
                    "settings-section-reading",
                    "Reading",
                    "Column width for the rendered document.",
                    &c,
                ));
                pane.extend(width_rows);
                pane.push(settings_divider(&c));
                pane.push(settings_section(
                    "settings-section-remote-images",
                    "Remote images",
                    "Fetch https:// images in preview and PDF export.",
                    &c,
                ));
                pane.extend(remote_rows);
                // Issue #205: the XIM/XMODIFIERS environment
                // diagnostic — a quiet-state row (muted `text_xs`,
                // absent on Wayland/macOS/Windows and on a properly
                // configured X11 session), the same idiom as the
                // Keybindings tab's warning rows.
                if let Some(warning) = self.ime_env_warning.as_ref() {
                    let selector = "settings-ime-warning".to_string();
                    pane.push(
                        div()
                            .id(selector.clone())
                            .debug_selector(move || selector.clone())
                            .px_2()
                            .py(px(1.))
                            .text_xs()
                            .text_color(rgb(c.muted))
                            .child(warning.clone())
                            .into_any_element(),
                    );
                }
            }
            SettingsTab::Appearance => {
                pane.push(settings_section(
                    "settings-section-themes",
                    "Themes",
                    "Select a theme, or create and edit copies.",
                    &c,
                ));
                pane.push(new_theme_row);
                pane.extend(theme_rows);
            }
            SettingsTab::Keybindings => {
                pane.push(settings_section(
                    "settings-section-keybindings",
                    "Keybindings",
                    "Editor shortcut presets, overrides, and file warnings.",
                    &c,
                ));
                pane.extend(keybinding_rows);
                pane.push(open_file_row);
                pane.push(reload_row);
                // Issue #201 (M3, DESIGN Decision 3): the explicit
                // Save / Discard rows stage the dirty draft, and the
                // prompt renders when a pending action waits.
                pane.extend(save_row_elements);
                pane.extend(keybinding_table_elements);
                pane.extend(prompt_element);
                pane.push(keybinding_path_row);
                pane.extend(keybinding_warning_rows);
            }
            SettingsTab::FilesImport => {
                pane.push(settings_section(
                    "settings-section-files",
                    "Files & Import",
                    "Theme files, imports, GitHub installs, and invalid-file feedback.",
                    &c,
                ));
                pane.extend(files_rows);
                if let Some(section) = self.github_install_section() {
                    pane.push(section);
                }
                pane.extend(files_invalid_rows);
            }
        }

        let mut content = div()
            .id("settings-content")
            .debug_selector(|| "settings-content".to_string())
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .px_3()
            .py_2();
        for element in pane {
            content = content.child(element);
        }

        // ----- Left vertical nav (issue #199) --------------------------
        let mut nav = div()
            .id("settings-nav")
            .debug_selector(|| "settings-nav".to_string())
            .flex_none()
            .w(px(176.))
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(rgb(c.hairline))
            .child(
                div()
                    .id("settings-title")
                    .debug_selector(|| "settings-title".to_string())
                    .px_3()
                    .pt(px(10.))
                    .pb(px(6.))
                    .text_sm()
                    .child("Settings"),
            );
        for tab in [
            SettingsTab::General,
            SettingsTab::Appearance,
            SettingsTab::Keybindings,
            SettingsTab::FilesImport,
        ] {
            let tab_entity = entity.clone();
            let active = self.settings_tab == tab;
            let selector = tab.probe_id().to_string();
            nav = nav.child(
                div()
                    .id(selector.clone())
                    .debug_selector(move || selector.clone())
                    .mx_2()
                    .my(px(2.))
                    .px_2()
                    .py(px(6.))
                    .rounded_sm()
                    .cursor_pointer()
                    .text_xs()
                    .bg(rgb(if active { c.accent } else { c.panel_bg }))
                    .text_color(rgb(if active { 0xffffff } else { c.ink }))
                    .when(!active, |row| {
                        row.hover(|style| style.bg(rgb(c.hover_wash)))
                    })
                    .child(tab.label())
                    .on_click(move |_, _, cx| {
                        tab_entity.update(cx, |this, cx| this.select_settings_tab(tab, cx))
                    }),
            );
        }

        // The status message is an overlay-level footer below the nav +
        // content row: visible on every tab (issue #199 keeps the
        // `settings-message` contract).
        let message_footer: Option<AnyElement> = self.settings_message.as_ref().map(|message| {
            div()
                .id("settings-message")
                .debug_selector(|| "settings-message".to_string())
                .px_3()
                .py(px(4.))
                .text_xs()
                .text_color(rgb(c.accent))
                .border_t_1()
                .border_color(rgb(c.hairline))
                .child(message.clone())
                .into_any_element()
        });

        // ----- Overlay window + scrim (issue #199) ---------------------
        // The window is clamped to the viewport with a 48px margin
        // (design §5.1: `min(920, w-48) × min(600, h-48)`); the scrim
        // covers the body area only, so the mode bar's `⚙` stays
        // clickable to close.
        let bounds = window.bounds().size;
        let width = (920.0f32).min(f32::from(bounds.width) - 48.0).max(320.0);
        let height = (600.0f32).min(f32::from(bounds.height) - 48.0).max(240.0);

        let scrim_entity = entity.clone();
        let mut overlay = div()
            .id("settings-overlay")
            .debug_selector(|| "settings-overlay".to_string())
            .w(px(width))
            .h(px(height))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded_md()
            .border_1()
            .border_color(rgb(c.hairline))
            .bg(rgb(c.panel_bg))
            .text_color(rgb(c.ink))
            // Clicks inside the window must not fall through to the
            // scrim's close handler (the explorer's stop-propagation
            // idiom, `explorer.rs`).
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("settings-overlay-row")
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .child(nav)
                    .child(content),
            );
        if let Some(footer) = message_footer {
            overlay = overlay.child(footer);
        }

        let backdrop = div()
            .id("settings-overlay-backdrop")
            .debug_selector(|| "settings-overlay-backdrop".to_string())
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(rgba(super::chrome::BACKDROP))
            .flex()
            .items_center()
            .justify_center()
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                // Review G2 (PR #209): the scrim guards the dirty
                // draft exactly like Escape / ⚙ — a click outside the
                // overlay must route through `request_close_settings`,
                // never drop staged keybinding edits silently.
                scrim_entity.update(cx, |this, cx| this.request_close_settings(cx));
            })
            .child(overlay);

        let _ = cx;
        backdrop.into_any_element()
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
