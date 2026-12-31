//! Issue #100: the Settings surface — Reading width, Theme, Remote
//! images, and the theme/keybindings controls.
//!
//! Issue #199 (design `designs/settings-tabs-keybinding-editor/design.md`
//! §5.1, Decision 1): the in-flow 300px right rail became a **centered
//! overlay window** over the document area with a left **vertical tab
//! nav** — `General / Appearance / Keybindings / Files & Import`. A dimmed
//! scrim covers the body area only (the mode bar's `⚙` stays clickable to
//! close); clicking the scrim closes the overlay. `Escape` closes it
//! through `CancelMenu` (`app.rs`'s `on_cancel_menu`).
//!
//! Every interactive row keeps its probe ID from the rail era
//! (`settings-width-*`, `settings-theme-*`, `settings-keybinding-*`, …);
//! the container probe is now `settings-overlay` and each nav row is
//! `settings-tab-<name>`. The `Theme Files & Import` fold is gone — its
//! rows live in the dedicated `Files & Import` tab. Status messages from
//! every Settings action render in an overlay-level footer visible across
//! all tabs.
//!
//! Settings and the Theme Customizer share one slot (REQ-004): opening
//! the customizer closes Settings, and `⚙` is a no-op while the
//! customizer is open.

use super::*;
use crate::keybindings::PresetId;
use crate::theme::Theme;
use crate::theme_manage;
use crate::theme_presets;
use gpui::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, Styled, Window, div, px, rgb,
    rgba,
};

/// Issue #199: the four Settings tabs of the overlay's left nav.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SettingsTab {
    General,
    Appearance,
    Keybindings,
    FilesImport,
}

impl SettingsTab {
    /// The nav row's stable probe ID (issue #199 acceptance criteria).
    pub(crate) fn probe_id(self) -> &'static str {
        match self {
            SettingsTab::General => "settings-tab-general",
            SettingsTab::Appearance => "settings-tab-appearance",
            SettingsTab::Keybindings => "settings-tab-keybindings",
            SettingsTab::FilesImport => "settings-tab-files",
        }
    }

    /// The nav row's visible label.
    pub(crate) fn label(self) -> &'static str {
        match self {
            SettingsTab::General => "General",
            SettingsTab::Appearance => "Appearance",
            SettingsTab::Keybindings => "Keybindings",
            SettingsTab::FilesImport => "Files & Import",
        }
    }
}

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
            // Issue #201 (M3, DESIGN Decision 3): the `⚙` close path
            // prompts Save / Discard while the keybinding draft is
            // dirty instead of dropping the staged edits silently.
            self.request_close_settings(cx);
        } else {
            self.open_settings(cx);
        }
    }

    /// Issue #172: open Settings and rescan the themes dir. A no-op
    /// when the customizer already holds the slot. Issue #199: the
    /// overlay takes keyboard focus on the next frame (the
    /// `settings_focus_pending` flag consumed in `app.rs`'s `render`)
    /// so editor keystrokes cannot leak behind the scrim.
    pub(crate) fn open_settings(&mut self, cx: &mut Context<Self>) {
        if self.theme_customizer.is_some() {
            return;
        }
        self.settings_open = true;
        self.settings_focus_pending = true;
        self.refresh_settings_lists();
        // Issue #205: refresh the XIM/XMODIFIERS environment
        // diagnostic on every open — cheap, and the launch environment
        // can change between opens (terminals, SSH sessions).
        self.ime_env_warning = crate::ime_env::xim_env_warning(&|name| std::env::var(name).ok());
        cx.notify();
    }

    /// Issue #172: close Settings and drop the GitHub install form that
    /// lives inside it. An in-flight fetch's result is dropped when it
    /// lands. Issue #199: the editor focus is restored on the next
    /// frame when a document is open (the `settings_focus_return` flag
    /// consumed in `app.rs`'s `render`) — the click that closes the
    /// overlay may already have moved focus, so the restore decision
    /// cannot be sampled at open time. Issue #201: a stale Save /
    /// Discard prompt dies with the panel (the direct-close path — the
    /// Theme Customizer's mutual-exclusion close — must not leave one
    /// behind).
    pub(crate) fn close_settings(&mut self, cx: &mut Context<Self>) {
        if !self.settings_open && self.github_install.is_none() {
            return;
        }
        if self.settings_open {
            self.settings_focus_return = self.document.is_some();
            // Review G2: an in-flight keybinding capture must not
            // outlive the overlay — a stale Recording state would
            // otherwise silently block Ctrl-S after Settings closes
            // and repaint its row highlight on the next open.
            self.cancel_keybinding_capture(cx);
        }
        self.settings_open = false;
        self.settings_focus_pending = false;
        self.github_install = None;
        self.keybinding_prompt = None;
        cx.notify();
    }

    /// Issue #201 (M3, DESIGN Decision 3): close Settings — with a
    /// Save / Discard prompt while the keybinding draft is dirty, so
    /// staged edits are never dropped silently. The prompt renders in
    /// the Keybindings section (`keybinding-discard-prompt`) and is
    /// resolved by [`Self::resolve_keybinding_prompt`].
    pub(crate) fn request_close_settings(&mut self, cx: &mut Context<Self>) {
        if keymap_layer::is_dirty() {
            // Review G3 (PR #209): the prompt renders inside the
            // Keybindings tab's pane — switch to that tab when the
            // prompt opens so the Save / Discard choice is visible
            // whichever tab the user was on (Escape / ⚙ / scrim).
            self.settings_tab = SettingsTab::Keybindings;
            self.keybinding_prompt = Some(PendingKeybindingAction::CloseSettings);
            cx.notify();
            return;
        }
        self.close_settings(cx);
    }

    /// Issue #201 (M3): the Save button / Ctrl-S path — write the live
    /// draft + active preset to `keybindings.toml` explicitly. A
    /// successful write advances the saved baseline (the dirty badge
    /// clears) and shows the saved indicator in the panel footer; a
    /// failure leaves the file untouched (corrupt contents stay
    /// recoverable by hand) and the dirty state intact for retry.
    pub(crate) fn save_keybindings(&mut self, cx: &mut Context<Self>) {
        match keymap_layer::save() {
            Ok(()) => {
                let path = recent::config_dir()
                    .map(|dir| dir.join(keybindings::FILE_NAME).display().to_string())
                    .unwrap_or_else(|| keybindings::FILE_NAME.to_string());
                self.settings_message = Some(format!("keybindings: saved to {path}"));
                self.keybinding_warnings = keymap_layer::active_warnings();
            }
            Err(err) => {
                self.show_toast(format!("keybindings: save failed: {err}"), cx);
            }
        }
        cx.notify();
    }

    /// Issue #201 (M3, DESIGN Decision 3): resolve the close/reload
    /// Save-Discard prompt. `save = true` writes first — a failed save
    /// keeps the prompt for retry; `save = false` reverts the live
    /// draft to the last saved/loaded state. Both arms then run the
    /// pending action (close Settings or re-read the file).
    pub(crate) fn resolve_keybinding_prompt(&mut self, save: bool, cx: &mut Context<Self>) {
        let pending = self.keybinding_prompt.take();
        if save {
            match keymap_layer::save() {
                Ok(()) => {
                    let path = recent::config_dir()
                        .map(|dir| dir.join(keybindings::FILE_NAME).display().to_string())
                        .unwrap_or_else(|| keybindings::FILE_NAME.to_string());
                    self.settings_message = Some(format!("keybindings: saved to {path}"));
                    self.keybinding_warnings = keymap_layer::active_warnings();
                }
                Err(err) => {
                    // The write failed: the prompt stays for retry.
                    self.keybinding_prompt = pending;
                    self.show_toast(format!("keybindings: save failed: {err}"), cx);
                    cx.notify();
                    return;
                }
            }
        } else {
            keymap_layer::discard(cx);
            self.keybinding_warnings = keymap_layer::active_warnings();
        }
        match pending {
            Some(PendingKeybindingAction::ReloadKeybindings) => self.reload_keybindings(cx),
            _ => self.close_settings(cx),
        }
        cx.notify();
    }

    /// Issue #199: switch the overlay's active tab. The selection
    /// persists across close/reopen (the `settings_tab` field is not
    /// reset by `close_settings`), so the customizer's return path and
    /// the GitHub-install flow land on the tab they left.
    pub(crate) fn select_settings_tab(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        if self.settings_tab == tab {
            return;
        }
        self.settings_tab = tab;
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

    /// Issue #192 (M2, C4): a Keybindings preset row click. Applies the
    /// preset live through the C2 keymap layer, best-effort persists the
    /// selection with `save_preset` (a failed save never blocks the
    /// switch — DESIGN "Recovery"; the failure surfaces through the
    /// toast), and refreshes the warnings row.
    pub(crate) fn select_keybinding_preset(&mut self, preset: PresetId, cx: &mut Context<Self>) {
        self.keybinding_preset = preset;
        // Review G2: under Vim the rows are read-only and the capture
        // interceptor goes idle, so an in-flight recording would freeze
        // (stale row highlight + the Ctrl-S recording guard). Cancel it
        // when switching to Vim.
        if preset == PresetId::Vim {
            self.cancel_keybinding_capture(cx);
        }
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
        // Issue #201 (M3, DESIGN Decision 3): a dirty draft prompts
        // Save / Discard before the re-read would drop the staged
        // edits; the prompt resolution calls back into this method
        // once the state is clean.
        if self.keybinding_prompt.is_some() {
            return;
        }
        if keymap_layer::is_dirty() {
            self.keybinding_prompt = Some(PendingKeybindingAction::ReloadKeybindings);
            cx.notify();
            return;
        }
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
            Box::new(move |_, cx| {
                folder_entity.update(cx, |this, cx| this.open_themes_folder(cx))
            }),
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
                    .when(!active, |row| row.hover(|style| style.bg(rgb(c.hover_wash))))
                    .child(tab.label())
                    .on_click(move |_, _, cx| {
                        tab_entity.update(cx, |this, cx| this.select_settings_tab(tab, cx))
                    }),
            );
        }

        // The status message is an overlay-level footer below the nav +
        // content row: visible on every tab (issue #199 keeps the
        // `settings-message` contract).
        let message_footer: Option<AnyElement> =
            self.settings_message.as_ref().map(|message| {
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
