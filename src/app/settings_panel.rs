//! Issue #100: the right-side Settings panel — Reading width, Theme,
//! and Light/Dark controls in one flex row beside the document.
//!
//! The panel is a plain in-flow child of the body row (`app.rs`'s
//! `render`): no backdrop, no click catcher, no dimming — the document
//! stays visible and usable next to it (issue #100 goal). The `⚙`
//! button in the mode bar's right slot (`chrome.rs`) toggles it, and
//! Escape closes it through `CancelMenu` (`app.rs`'s `on_cancel_menu`).
//!
//! Every row calls an existing contract handler: `set_reading_width`
//! (issue #97 — preset + `ui-state.toml`), `select_theme` (issue #91 —
//! slot + repaint + `theme-state.toml`), and `set_variant` (issue #82 —
//! `Theme::change` + editor overrides + state). Import, duplicate,
//! export, delete, and rescan stay in the Themes picker (out of scope).

use super::*;
use crate::theme_manage;
use crate::theme_presets;

impl SlateApp {
    /// Issue #100 item 1: the `⚙` button handler — toggles the panel.
    /// Opening runs the same themes-dir rescan the picker runs when it
    /// opens (issue #91, [`SlateApp::open_theme_menu`]) so the theme
    /// rows reflect freshly imported or renamed files; an unresolvable
    /// dir leaves the list empty and the built-in row still works.
    pub(crate) fn toggle_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_open = !self.settings_open;
        if self.settings_open {
            self.settings_themes = match theme_manage::themes_dir() {
                Some(dir) => theme_manage::rescan(&dir).themes,
                None => Vec::new(),
            };
        }
        cx.notify();
    }

    /// Issue #100 item 3: the panel itself — three sections of
    /// selectable rows. The active choice of each section carries the
    /// accent `✓` marker; every row is a `debug_selector` probe for the
    /// headless tests (issue #100 item 5).
    pub(crate) fn settings_panel(&self, cx: &App) -> AnyElement {
        let c = self.theme_colors;
        let entity = self.entity.clone();
        let selected_theme = crate::theme::active_user_theme().map(|theme| theme.id);
        let variant = editor_theme::active_variant(cx);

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

        // ----- Theme (the issue #91 selection contract) -------------
        let mut theme_rows = Vec::new();
        let builtin_entity = entity.clone();
        theme_rows.push(settings_row(
            "settings-theme-builtin".to_string(),
            "Built-in",
            selected_theme.is_none(),
            &c,
            Box::new(move |_, cx| {
                builtin_entity.update(cx, |this, cx| this.select_theme(None, cx))
            }),
        ));
        // Issue #158 (REQ-008): the four built-in presets — one-click
        // selection through the same `select_theme` contract (its
        // preset branch resolves the id from the compiled-in registry);
        // the active preset carries the accent `✓` like every other
        // row. Duplicating/exporting a preset stays in the Themes
        // picker (the preset rows' `Duplicate`/`Export…` actions).
        for preset in theme_presets::builtin_presets() {
            let id = preset.id.clone();
            let active = selected_theme.as_deref() == Some(preset.id.as_str());
            let label = preset.name.clone();
            let row_entity = entity.clone();
            let click_id = id.clone();
            theme_rows.push(settings_row(
                format!("settings-theme-{id}"),
                &label,
                active,
                &c,
                Box::new(move |_, cx| {
                    row_entity.update(cx, |this, cx| this.select_theme(Some(click_id.clone()), cx))
                }),
            ));
        }
        for theme in &self.settings_themes {
            let id = theme.id.clone();
            let active = selected_theme.as_deref() == Some(theme.id.as_str());
            let label = theme.name.clone();
            let row_entity = entity.clone();
            let click_id = id.clone();
            theme_rows.push(settings_row(
                format!("settings-theme-{id}"),
                &label,
                active,
                &c,
                Box::new(move |_, cx| {
                    row_entity.update(cx, |this, cx| this.select_theme(Some(click_id.clone()), cx))
                }),
            ));
        }

        // ----- Customize… (issue #148, REQ-004: the settings-panel
        // entry point — the committed user theme opens in the live
        // customizer; the built-in goes through Duplicate & Edit) -----
        let customize_entity = entity.clone();
        theme_rows.push(settings_row(
            "settings-theme-customize".to_string(),
            "Customize…",
            false,
            &c,
            Box::new(move |window, cx| {
                customize_entity.update(cx, |this, cx| this.customize_active_theme(window, cx))
            }),
        ));

        // ----- Light/Dark (the issue #82 switch contract) -----------
        let mut variant_rows = Vec::new();
        for kind in [VariantKind::Light, VariantKind::Dark] {
            let row_entity = entity.clone();
            variant_rows.push(settings_row(
                format!("settings-variant-{}", kind.as_str()),
                kind.as_str(),
                kind == variant,
                &c,
                Box::new(move |_, cx| row_entity.update(cx, |this, cx| this.set_variant(kind, cx))),
            ));
        }

        div()
            .id("settings-panel")
            .debug_selector(|| "settings-panel".to_string())
            // The row child: a fixed ~300px column that flex never
            // shrinks, wearing the explorer's hairline on its left
            // edge (the explorer pane mirrors it on the right).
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
            .child(settings_section("Reading width", &c))
            .children(width_rows)
            .child(settings_section("Theme", &c))
            .children(theme_rows)
            .child(settings_section("Light / Dark", &c))
            .children(variant_rows)
            .into_any_element()
    }
}

/// Issue #100 item 3: one muted section label.
fn settings_section(label: &str, c: &ThemeColors) -> AnyElement {
    div()
        .px_2()
        .pt(px(8.))
        .pb(px(2.))
        .text_xs()
        .text_color(rgb(c.muted))
        .child(label.to_string())
        .into_any_element()
}

/// Issue #100 item 3: one selectable row — the label on the left, an
/// accent `✓` marker when the row is the active choice. Styled after
/// the picker's rows (issue #91): ink text, subtle hover wash. The
/// `on_click` box captures its own entity clone, so every row stays
/// independent of the builder's borrow of `self`.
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
