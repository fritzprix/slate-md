//! Theme Customizer panel and field-row views (issue #219 split of
//! `src/app/theme_customizer.rs`; the `impl SlateApp` methods moved verbatim
//! from the module root, plus the shared `customizer_button` helper).

use gpui::prelude::*;
use gpui::{AnyElement, App, Window, div, px, rgb};
use gpui_component::input::Input;

use crate::app::customizer_pickers::numeric_hint;
use crate::app::{SlateApp, ThemeColors};
use crate::markdown_render;
use crate::theme::{self, VariantKind};

use super::helpers::{field_value_for, is_field_overridden, section_override_count};
use super::state::{
    CHROME_KEYS, ColorBlock, CustomizerSection, EDITOR_KEYS, META_KEYS, PREVIEW_KEYS,
    TYPOGRAPHY_NUMBER_KEYS, TYPOGRAPHY_TEXT_KEYS,
};

impl SlateApp {
    /// Issue #148: the right-side panel (design §2/§3 layout) — the
    /// settings panel's in-flow pattern: a fixed column beside the
    /// document, no backdrop. Every row is a `debug_selector` probe.
    pub(crate) fn customizer_panel(&self, cx: &App) -> AnyElement {
        let Some(state) = self.theme_customizer.as_ref() else {
            return div().id("theme-customizer-none").into_any_element();
        };
        let c = self.theme_colors;
        let resolved = state.draft.resolve(state.edit_variant);
        let errors = state.validation_errors();
        let mut contrast = state.contrast_warnings();
        contrast
            .extend(state.font_warnings(&|name| markdown_render::family_is_installed(cx, name)));

        let save_entity = self.entity.clone();
        let cancel_entity = self.entity.clone();
        let back_entity = self.entity.clone();

        let mut panel = div()
            .id("theme-customizer-panel")
            .debug_selector(|| "theme-customizer-panel".to_string())
            .flex_none()
            .w(px(360.))
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .px_2()
            .py_2()
            .border_l_1()
            .border_color(rgb(c.hairline))
            .bg(rgb(c.panel_bg))
            .text_color(rgb(c.ink));

        // ----- Header: ← Settings + the edited theme + the dirty marker -----
        panel = panel.child(
            div()
                .id("theme-customizer-header")
                .debug_selector(|| "theme-customizer-header".to_string())
                .flex()
                .flex_col()
                .gap(px(4.))
                .px_2()
                .pb(px(4.))
                .child(customizer_button(
                    "theme-customizer-back".to_string(),
                    "← Settings",
                    false,
                    &c,
                    Box::new(move |_, cx| {
                        back_entity.update(cx, |this, cx| this.request_return_to_settings(cx))
                    }),
                ))
                .child(
                    div()
                        .id("theme-customizer-title")
                        .debug_selector(|| "theme-customizer-title".to_string())
                        .text_sm()
                        .child(format!(
                            "Customize: {}{}",
                            state.draft.name,
                            if state.dirty { " •" } else { "" }
                        )),
                ),
        );

        if state.active_popover.is_some() {
            panel = panel.child(self.customizer_picker_panel(state, &c, cx));
        }

        if state.pending_return_to_settings {
            let discard_entity = self.entity.clone();
            let keep_entity = self.entity.clone();
            let mut confirm_actions = div()
                .id("theme-customizer-return-actions")
                .debug_selector(|| "theme-customizer-return-actions".to_string())
                .flex()
                .flex_row()
                .gap(px(4.));
            confirm_actions = confirm_actions.child(customizer_button(
                "theme-customizer-return-discard".to_string(),
                "Discard edits",
                true,
                &c,
                Box::new(move |_, cx| {
                    discard_entity.update(cx, |this, cx| this.discard_and_return_to_settings(cx))
                }),
            ));
            confirm_actions = confirm_actions.child(customizer_button(
                "theme-customizer-return-keep".to_string(),
                "Keep editing",
                false,
                &c,
                Box::new(move |_, cx| {
                    keep_entity.update(cx, |this, cx| this.keep_editing_customizer(cx))
                }),
            ));
            panel = panel.child(
                div()
                    .id("theme-customizer-return-confirm")
                    .debug_selector(|| "theme-customizer-return-confirm".to_string())
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .mx_2()
                    .mb(px(4.))
                    .px_2()
                    .py(px(4.))
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(c.accent))
                    .bg(rgb(c.hover_wash))
                    .text_xs()
                    .child("Unsaved edits — discard them and return to Settings?")
                    .child(confirm_actions),
            );
        }

        // ----- Conflict banner (issue #150, REQ-006 / design §3) -----
        // At the top of the panel: the external change is named, the
        // disk version's parse errors surface when it is invalid, and
        // the two explicit choices never write until clicked.
        if let Some(conflict) = &state.external_conflict {
            let file_name = conflict
                .path
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| "the theme file".to_string());
            let detail = match &conflict.disk {
                Ok(_) => String::new(),
                Err(errors) => format!(
                    " (invalid on disk: {})",
                    errors.first().map(String::as_str).unwrap_or_default()
                ),
            };
            let reload_entity = self.entity.clone();
            let keep_entity = self.entity.clone();
            let mut conflict_actions = div()
                .id("theme-customizer-conflict-actions")
                .debug_selector(|| "theme-customizer-conflict-actions".to_string())
                .flex()
                .flex_row()
                .gap(px(4.));
            conflict_actions = conflict_actions.child(customizer_button(
                "theme-customizer-conflict-reload".to_string(),
                "Reload from Disk",
                true,
                &c,
                Box::new(move |window, cx| {
                    reload_entity.update(cx, |this, cx| this.reload_from_disk(window, cx))
                }),
            ));
            conflict_actions = conflict_actions.child(customizer_button(
                "theme-customizer-conflict-keep".to_string(),
                "Keep My Edits",
                false,
                &c,
                Box::new(move |_, cx| keep_entity.update(cx, |this, cx| this.keep_my_edits(cx))),
            ));
            panel = panel.child(
                div()
                    .id("theme-customizer-conflict")
                    .debug_selector(|| "theme-customizer-conflict".to_string())
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .mx_2()
                    .mb(px(4.))
                    .px_2()
                    .py(px(4.))
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(c.accent))
                    .bg(rgb(c.hover_wash))
                    .text_xs()
                    .child(format!(
                        "{file_name} changed on disk{detail} — reload it or keep your edits."
                    ))
                    .child(conflict_actions),
            );
        }

        // ----- The variant switcher (REQ-003: toggleable inside the panel) -----
        let mut variant_row = div()
            .id("theme-customizer-variant-row")
            .debug_selector(|| "theme-customizer-variant-row".to_string())
            .flex()
            .flex_row()
            .px_2()
            .pb(px(4.))
            .gap(px(4.));
        for kind in [VariantKind::Light, VariantKind::Dark] {
            let active = state.edit_variant == kind;
            let variant_entity = self.entity.clone();
            variant_row = variant_row.child(customizer_button(
                format!("theme-customizer-variant-{}", kind.as_str()),
                kind.as_str(),
                active,
                &c,
                Box::new(move |window, cx| {
                    variant_entity.update(cx, |this, cx| this.set_edit_variant(kind, window, cx))
                }),
            ));
        }
        panel = panel.child(variant_row);

        // ----- Save / Cancel (design §2) -----
        let mut action_row = div()
            .id("theme-customizer-actions")
            .debug_selector(|| "theme-customizer-actions".to_string())
            .flex()
            .flex_row()
            .px_2()
            .pb(px(4.))
            .gap(px(4.));
        action_row = action_row.child(customizer_button(
            "theme-customizer-save".to_string(),
            "Save",
            true,
            &c,
            Box::new(move |_, cx| {
                save_entity.update(cx, |this, cx| {
                    // Errors surface inline (`state.message`); the
                    // button has nowhere else to report them.
                    this.save_customizer(cx).ok();
                })
            }),
        ));
        action_row = action_row.child(customizer_button(
            "theme-customizer-cancel".to_string(),
            "Cancel",
            false,
            &c,
            Box::new(move |_, cx| cancel_entity.update(cx, |this, cx| this.cancel_customizer(cx))),
        ));
        panel = panel.child(action_row);

        // ----- The inline message line -----
        // Issue #174: a typed out-of-range number or invalid hex is
        // shown even before Save, including when the input change
        // arrived without an InputEvent::Change (programmatic set).
        let pending = self.pending_customizer_input_error(cx);
        if let Some(message) = state.message.clone().or(pending) {
            panel = panel.child(
                div()
                    .id("theme-customizer-message")
                    .debug_selector(|| "theme-customizer-message".to_string())
                    .px_3()
                    .py(px(2.))
                    .text_xs()
                    .text_color(rgb(c.accent))
                    .child(message),
            );
        }

        // ----- Warnings (REQ-010: non-blocking, never gate Save) -----
        for (index, warning) in contrast.iter().enumerate() {
            panel = panel.child(
                div()
                    .id(format!("theme-customizer-warning-{index}"))
                    .debug_selector(move || format!("theme-customizer-warning-{index}"))
                    .px_3()
                    .py(px(1.))
                    .text_xs()
                    .text_color(rgb(c.muted))
                    .child(warning.clone()),
            );
        }

        // ----- Validation errors (block Save only) -----
        for (index, error) in errors.iter().enumerate() {
            panel = panel.child(
                div()
                    .id(format!("theme-customizer-error-{index}"))
                    .debug_selector(move || format!("theme-customizer-error-{index}"))
                    .px_3()
                    .py(px(1.))
                    .text_xs()
                    .text_color(rgb(0xe06c75))
                    .child(error.clone()),
            );
        }

        // ----- Accordion sections (issue #173, REQ-005) -----
        for section in CustomizerSection::ALL {
            let expanded = state.expanded_sections.contains(&section);
            let count = section_override_count(&state.draft, state.edit_variant, section);
            panel = panel.child(self.customizer_accordion_header(section, expanded, count, &c));
            if !expanded {
                continue;
            }
            let body_id = format!("theme-customizer-section-body-{}", section.id());
            let mut body = div()
                .id(body_id.clone())
                .debug_selector({
                    let body_id = body_id.clone();
                    move || body_id.clone()
                })
                .flex()
                .flex_col()
                .mx_2()
                .mb(px(6.))
                .border_1()
                .border_color(rgb(c.hairline))
                .rounded_sm();
            match section {
                CustomizerSection::Typography => {
                    for (key, label) in TYPOGRAPHY_TEXT_KEYS.iter() {
                        let field_id = format!("typography:{key}");
                        body = body.child(self.customizer_font_row(&field_id, label, &c));
                    }
                    for (key, label) in TYPOGRAPHY_NUMBER_KEYS.iter() {
                        let field_id = format!("typography:{key}");
                        body = body.child(self.customizer_number_row(&field_id, label, key, &c));
                    }
                    body = body.child(
                        div()
                            .id("theme-customizer-font-hint")
                            .debug_selector(|| "theme-customizer-font-hint".to_string())
                            .px_2()
                            .py(px(4.))
                            .text_xs()
                            .text_color(rgb(c.muted))
                            .child(
                                "System fonts installed on this computer appear in the picker. Install a font on the OS to use it here.",
                            ),
                    );
                }
                CustomizerSection::Details => {
                    body = body.child(self.customizer_text_row("name", "Display name", &c));
                    for (key, label) in META_KEYS.iter() {
                        let field_id = format!("meta:{key}");
                        body = body.child(self.customizer_text_row(&field_id, label, &c));
                    }
                }
                CustomizerSection::Preview
                | CustomizerSection::Chrome
                | CustomizerSection::Editor
                | CustomizerSection::Syntax => {
                    let block = match section {
                        CustomizerSection::Preview => ColorBlock::Preview,
                        CustomizerSection::Chrome => ColorBlock::Chrome,
                        CustomizerSection::Editor => ColorBlock::Editor,
                        CustomizerSection::Syntax => ColorBlock::Syntax,
                        CustomizerSection::Typography | CustomizerSection::Details => {
                            unreachable!("color sections only")
                        }
                    };
                    let keys: &[(&str, &str)] = match block {
                        ColorBlock::Preview => &PREVIEW_KEYS,
                        ColorBlock::Chrome => &CHROME_KEYS,
                        ColorBlock::Editor => &EDITOR_KEYS,
                        ColorBlock::Syntax => &[],
                    };
                    for (key, label) in keys {
                        let field_id = format!("{}:{key}", block.id());
                        let value = field_value_for(&state.draft, state.edit_variant, &field_id);
                        let swatch = theme::parse_hex_color(&value);
                        body = body.child(self.customizer_color_row(&field_id, label, swatch, &c));
                    }
                    if block == ColorBlock::Syntax {
                        for key in resolved.syntax.0.keys() {
                            let field_id = format!("syntax:{key}");
                            let value =
                                field_value_for(&state.draft, state.edit_variant, &field_id);
                            let swatch = theme::parse_hex_color(&value);
                            body =
                                body.child(self.customizer_color_row(&field_id, key, swatch, &c));
                        }
                        let add_entity = self.entity.clone();
                        let pick_entity = self.entity.clone();
                        let add_row = div()
                            .id("theme-customizer-syntax-add")
                            .debug_selector(|| "theme-customizer-syntax-add".to_string())
                            .flex()
                            .flex_row()
                            .items_center()
                            .px_2()
                            .py(px(2.))
                            .gap(px(4.))
                            .child(
                                div()
                                    .id("theme-customizer-syntax-key")
                                    .w(px(100.))
                                    .child(Input::new(&state.syntax_key_input).w_full()),
                            )
                            .child(customizer_button(
                                "theme-customizer-syntax-pick".to_string(),
                                "Keys",
                                false,
                                &c,
                                Box::new(move |window, cx| {
                                    pick_entity
                                        .update(cx, |this, cx| this.open_syntax_picker(window, cx))
                                }),
                            ))
                            .child(
                                div()
                                    .id("theme-customizer-syntax-value")
                                    .w(px(80.))
                                    .child(Input::new(&state.syntax_value_input).w_full()),
                            )
                            .child(customizer_button(
                                "theme-customizer-syntax-add-button".to_string(),
                                "Add",
                                false,
                                &c,
                                Box::new(move |window, cx| {
                                    add_entity
                                        .update(cx, |this, cx| this.commit_syntax_add(window, cx))
                                }),
                            ));
                        body = body.child(add_row);
                    }
                }
            }
            panel = panel.child(body);
        }

        panel.into_any_element()
    }

    /// One framed accordion header: chevron, title, description, count.
    fn customizer_accordion_header(
        &self,
        section: CustomizerSection,
        expanded: bool,
        count: usize,
        c: &ThemeColors,
    ) -> AnyElement {
        let entity = self.entity.clone();
        let selector = format!("theme-customizer-section-{}", section.id());
        let chevron = if expanded { "▾" } else { "▸" };
        div()
            .id(selector.clone())
            .debug_selector({
                let selector = selector.clone();
                move || selector.clone()
            })
            .flex()
            .flex_col()
            .mx_2()
            .mt(px(6.))
            .px_2()
            .py(px(4.))
            .rounded_sm()
            .border_1()
            .border_color(rgb(c.control_border))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(c.hover_wash)))
            .on_click(move |_, _, cx| {
                entity.update(cx, |this, cx| this.toggle_customizer_section(section, cx))
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(c.ink))
                            .child(format!("{chevron} {}", section.title())),
                    )
                    .child(
                        div()
                            .id(format!("theme-customizer-section-count-{}", section.id()))
                            .debug_selector({
                                let selector =
                                    format!("theme-customizer-section-count-{}", section.id());
                                move || selector.clone()
                            })
                            .text_xs()
                            .text_color(rgb(c.muted))
                            .child(count.to_string()),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(c.muted))
                    .child(section.description().to_string()),
            )
            .into_any_element()
    }

    /// The per-field Reset control, shown only for an explicit override.
    pub(super) fn customizer_reset_button(
        &self,
        field_id: &str,
        c: &ThemeColors,
    ) -> Option<AnyElement> {
        let state = self.theme_customizer.as_ref()?;
        if !is_field_overridden(&state.draft, state.edit_variant, field_id) {
            return None;
        }
        let entity = self.entity.clone();
        let field_id = field_id.to_string();
        Some(customizer_button(
            format!("theme-customizer-reset-{field_id}"),
            "Reset",
            false,
            c,
            Box::new(move |window, cx| {
                let field_id = field_id.clone();
                entity.update(cx, |this, cx| {
                    this.reset_customizer_field(&field_id, window, cx)
                })
            }),
        ))
    }

    /// One label + input row for a text/number field.
    fn customizer_text_row(&self, field_id: &str, label: &str, c: &ThemeColors) -> AnyElement {
        let Some(input) = self
            .theme_customizer
            .as_ref()
            .and_then(|state| state.inputs.get(field_id))
        else {
            return div()
                .id(format!("theme-customizer-row-{field_id}"))
                .into_any_element();
        };
        let input = input.clone();
        let mut row = div()
            .id(format!("theme-customizer-row-{field_id}"))
            .debug_selector(move || format!("theme-customizer-row-{field_id}"))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .px_2()
            .py(px(2.))
            .gap(px(4.))
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .text_color(rgb(c.ink))
                    .child(label.to_string()),
            )
            .child(div().w(px(140.)).child(Input::new(&input).w_full()));
        if let Some(reset) = self.customizer_reset_button(field_id, c) {
            row = row.child(reset);
        }
        row.into_any_element()
    }

    /// One label + swatch + hex input row for a color field.
    fn customizer_color_row(
        &self,
        field_id: &str,
        label: &str,
        swatch_color: Option<u32>,
        c: &ThemeColors,
    ) -> AnyElement {
        let Some(input) = self
            .theme_customizer
            .as_ref()
            .and_then(|state| state.inputs.get(field_id))
        else {
            return div()
                .id(format!("theme-customizer-row-{field_id}"))
                .into_any_element();
        };
        let input = input.clone();
        let selector = format!("theme-customizer-row-{field_id}");
        let swatch_selector = format!("theme-customizer-swatch-{field_id}");
        let swatch_entity = self.entity.clone();
        let swatch_field = field_id.to_string();
        let mut swatch = div()
            .id(swatch_selector.clone())
            .debug_selector({
                let swatch_selector = swatch_selector.clone();
                move || swatch_selector.clone()
            })
            .w(px(12.))
            .h(px(12.))
            .rounded_sm()
            .border_1()
            .border_color(rgb(c.control_border))
            .cursor_pointer()
            .on_click(move |_, _, cx| {
                let field_id = swatch_field.clone();
                swatch_entity.update(cx, |this, cx| this.open_color_picker(field_id, cx));
            });
        if let Some(value) = swatch_color {
            swatch = swatch.bg(rgb(value));
        }
        let mut row = div()
            .id(selector.clone())
            .debug_selector(move || selector.clone())
            .flex()
            .flex_row()
            .items_center()
            .px_2()
            .py(px(2.))
            .gap(px(4.))
            .child(swatch)
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .text_color(rgb(c.ink))
                    .child(label.to_string()),
            )
            .child(div().w(px(90.)).child(Input::new(&input).w_full()));
        if let Some(reset) = self.customizer_reset_button(field_id, c) {
            row = row.child(reset);
        }
        row.into_any_element()
    }

    /// Issue #174 (REQ-007): font row keeps direct typing and adds Pick.
    fn customizer_font_row(&self, field_id: &str, label: &str, c: &ThemeColors) -> AnyElement {
        let Some(input) = self
            .theme_customizer
            .as_ref()
            .and_then(|state| state.inputs.get(field_id))
        else {
            return div()
                .id(format!("theme-customizer-row-{field_id}"))
                .into_any_element();
        };
        let input = input.clone();
        let pick_entity = self.entity.clone();
        let pick_field = field_id.to_string();
        let mut row = div()
            .id(format!("theme-customizer-row-{field_id}"))
            .debug_selector({
                let field_id = field_id.to_string();
                move || format!("theme-customizer-row-{field_id}")
            })
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .px_2()
            .py(px(2.))
            .gap(px(4.))
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .text_color(rgb(c.ink))
                    .child(label.to_string()),
            )
            .child(div().w(px(110.)).child(Input::new(&input).w_full()))
            .child(customizer_button(
                format!("theme-customizer-font-pick-{field_id}"),
                "Pick",
                false,
                c,
                Box::new(move |window, cx| {
                    let field_id = pick_field.clone();
                    pick_entity.update(cx, |this, cx| this.open_font_picker(field_id, window, cx));
                }),
            ));
        if let Some(reset) = self.customizer_reset_button(field_id, c) {
            row = row.child(reset);
        }
        row.into_any_element()
    }

    /// Issue #174 (REQ-008): numeric row with steppers and a range hint.
    fn customizer_number_row(
        &self,
        field_id: &str,
        label: &str,
        key: &str,
        c: &ThemeColors,
    ) -> AnyElement {
        let Some(input) = self
            .theme_customizer
            .as_ref()
            .and_then(|state| state.inputs.get(field_id))
        else {
            return div()
                .id(format!("theme-customizer-row-{field_id}"))
                .into_any_element();
        };
        let input = input.clone();
        let step = if key == "line_height" { 0.05 } else { 1.0 };
        let dec_entity = self.entity.clone();
        let inc_entity = self.entity.clone();
        let dec_field = field_id.to_string();
        let inc_field = field_id.to_string();
        let mut controls = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.))
            .child(customizer_button(
                format!("theme-customizer-step-{field_id}-dec"),
                "−",
                false,
                c,
                Box::new(move |window, cx| {
                    let field_id = dec_field.clone();
                    dec_entity.update(cx, |this, cx| {
                        this.step_customizer_number(&field_id, -step, window, cx)
                    });
                }),
            ))
            .child(div().w(px(72.)).child(Input::new(&input).w_full()))
            .child(customizer_button(
                format!("theme-customizer-step-{field_id}-inc"),
                "+",
                false,
                c,
                Box::new(move |window, cx| {
                    let field_id = inc_field.clone();
                    inc_entity.update(cx, |this, cx| {
                        this.step_customizer_number(&field_id, step, window, cx)
                    });
                }),
            ));
        if let Some(reset) = self.customizer_reset_button(field_id, c) {
            controls = controls.child(reset);
        }
        let mut row = div()
            .id(format!("theme-customizer-row-{field_id}"))
            .debug_selector({
                let field_id = field_id.to_string();
                move || format!("theme-customizer-row-{field_id}")
            })
            .flex()
            .flex_col()
            .px_2()
            .py(px(2.))
            .gap(px(2.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(rgb(c.ink))
                            .child(label.to_string()),
                    )
                    .child(controls),
            );
        if let Some(hint) = numeric_hint(key) {
            row = row.child(
                div()
                    .id(format!("theme-customizer-hint-{field_id}"))
                    .debug_selector({
                        let field_id = field_id.to_string();
                        move || format!("theme-customizer-hint-{field_id}")
                    })
                    .text_xs()
                    .text_color(rgb(c.muted))
                    .child(hint),
            );
        }
        row.into_any_element()
    }
}

/// One panel button — the primary (Save) takes the accent fill, the
/// rest carry the control border (the picker action buttons' pattern).
pub(super) fn customizer_button(
    id: String,
    label: &str,
    primary: bool,
    colors: &ThemeColors,
    on_click: Box<dyn Fn(&mut Window, &mut App)>,
) -> AnyElement {
    let selector = id.clone();
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .px_2()
        .py(px(2.))
        .rounded_sm()
        .border_1()
        .border_color(rgb(colors.control_border))
        .text_xs()
        .cursor_pointer()
        .when(primary, |button| {
            button.bg(rgb(colors.accent)).text_color(rgb(0xffffff))
        })
        .when(!primary, |button| {
            button.hover(|style| style.bg(rgb(colors.hover_wash)))
        })
        .child(label.to_string())
        .on_click(move |_, window, cx| on_click(window, cx))
        .into_any_element()
}
