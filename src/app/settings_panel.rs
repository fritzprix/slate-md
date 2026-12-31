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
    AnyElement, InteractiveElement, IntoElement, ParentElement, Styled, Window, div, px, rgb, rgba,
};

mod overlay;

// The Settings overlay renderer (tab bodies) moved verbatim to its own
// submodule; the facade keeps the modal shell, tab nav, and row helpers
// (issue #231, move-only split).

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
