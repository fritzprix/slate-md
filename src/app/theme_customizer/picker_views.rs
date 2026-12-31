//! Theme Customizer picker views (issue #219 split of
//! `src/app/theme_customizer.rs`; the `impl SlateApp` methods moved verbatim
//! from the module root, plus the picker-local free helpers).

use std::collections::BTreeSet;

use gpui::prelude::*;
use gpui::{AnyElement, App, div, px, rgb};
use gpui_component::input::Input;

use crate::app::customizer_pickers::{
    bundled_font_choices, filter_syntax_names, font_selector_fragment, format_hex, matches_query,
    rgb_to_hsl, system_font_choices,
};
use crate::app::{SlateApp, ThemeColors};
use crate::bundled_fonts;
use crate::theme::{self};

use super::helpers::field_value_for;
use super::render::customizer_button;
use super::state::{ActivePicker, CustomizerState, HslChannel};

impl SlateApp {
    /// Issue #174: the inline picker panel. Kept in-flow so a scrolled
    /// customizer never clips a floating popover (design M3 fallback).
    pub(super) fn customizer_picker_panel(
        &self,
        state: &CustomizerState,
        c: &ThemeColors,
        cx: &App,
    ) -> AnyElement {
        let close_entity = self.entity.clone();
        let mut panel = div()
            .id("theme-customizer-popover")
            .debug_selector(|| "theme-customizer-popover".to_string())
            .flex()
            .flex_col()
            .gap(px(4.))
            .mx_2()
            .mb(px(4.))
            .px_2()
            .py(px(4.))
            .rounded_sm()
            .border_1()
            .border_color(rgb(c.control_border))
            .bg(rgb(c.hover_wash))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(div().text_xs().text_color(rgb(c.ink)).child(
                        match &state.active_popover {
                            Some(ActivePicker::Font { .. }) => "Font picker",
                            Some(ActivePicker::Color { .. }) => "Color picker",
                            Some(ActivePicker::SyntaxKey) => "Syntax key picker",
                            None => "Picker",
                        },
                    ))
                    .child(customizer_button(
                        "theme-customizer-popover-close".to_string(),
                        "Close",
                        false,
                        c,
                        Box::new(move |_, cx| {
                            close_entity.update(cx, |this, cx| this.close_customizer_popover(cx));
                        }),
                    )),
            );
        match &state.active_popover {
            Some(ActivePicker::Font { .. }) => {
                panel = panel.child(self.customizer_font_picker(state, c, cx));
            }
            Some(ActivePicker::Color { field_id }) => {
                panel = panel.child(self.customizer_color_picker(state, field_id, c, cx));
            }
            Some(ActivePicker::SyntaxKey) => {
                panel = panel.child(self.customizer_syntax_picker(state, c, cx));
            }
            None => {}
        }
        panel.into_any_element()
    }

    fn customizer_font_picker(
        &self,
        state: &CustomizerState,
        c: &ThemeColors,
        cx: &App,
    ) -> AnyElement {
        let query = self.picker_query_text(cx);
        let bundled = bundled_fonts::bundled_font_families();
        let bundled_choices = bundled_font_choices(&bundled, &query);
        let system = self.cached_system_fonts.clone().unwrap_or_default();
        let system_choices = system_font_choices(&system, &bundled, &query);
        let mut list = div()
            .id("theme-customizer-font-list")
            .debug_selector(|| "theme-customizer-font-list".to_string())
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .id("theme-customizer-picker-query")
                    .debug_selector(|| "theme-customizer-picker-query".to_string())
                    .child(Input::new(&state.picker_query).w_full()),
            );
        if matches_query_default(&query) {
            list = list.child(self.font_choice_row(
                "theme-customizer-font-default".to_string(),
                "Default",
                None,
                c,
            ));
        }
        list = list.child(picker_group_label("Bundled", c));
        for name in bundled_choices {
            let selector = format!(
                "theme-customizer-font-bundled-{}",
                font_selector_fragment(&name)
            );
            list = list.child(self.font_choice_row(selector, &name, Some(name.clone()), c));
        }
        list = list.child(picker_group_label("System", c));
        if system_choices.is_empty() {
            list = list.child(
                div()
                    .id("theme-customizer-font-system-empty")
                    .debug_selector(|| "theme-customizer-font-system-empty".to_string())
                    .text_xs()
                    .text_color(rgb(c.muted))
                    .child("No system fonts listed. Default, bundled, and typed names still work."),
            );
        } else {
            for name in system_choices {
                let selector = format!(
                    "theme-customizer-font-system-{}",
                    font_selector_fragment(&name)
                );
                list = list.child(self.font_choice_row(selector, &name, Some(name.clone()), c));
            }
        }
        list.into_any_element()
    }

    fn font_choice_row(
        &self,
        selector: String,
        label: &str,
        family: Option<String>,
        c: &ThemeColors,
    ) -> AnyElement {
        let entity = self.entity.clone();
        div()
            .id(selector.clone())
            .debug_selector({
                let selector = selector.clone();
                move || selector.clone()
            })
            .px_2()
            .py(px(2.))
            .rounded_sm()
            .cursor_pointer()
            .hover(|style| style.bg(rgb(c.panel_bg)))
            .text_xs()
            .text_color(rgb(c.ink))
            .child(label.to_string())
            .on_click(move |_, window, cx| {
                let family = family.clone();
                entity.update(cx, |this, cx| {
                    this.select_customizer_font(family.clone(), window, cx)
                });
            })
            .into_any_element()
    }

    fn customizer_color_picker(
        &self,
        state: &CustomizerState,
        field_id: &str,
        c: &ThemeColors,
        _cx: &App,
    ) -> AnyElement {
        let current = field_value_for(&state.draft, state.edit_variant, field_id);
        let rgb_value = theme::parse_hex_color(&current).unwrap_or(0x808080);
        let (hue, saturation, lightness) = rgb_to_hsl(rgb_value);
        let mut panel = div()
            .id("theme-customizer-color-picker")
            .debug_selector(|| "theme-customizer-color-picker".to_string())
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .id("theme-customizer-color-current")
                    .debug_selector(|| "theme-customizer-color-current".to_string())
                    .text_xs()
                    .text_color(rgb(c.muted))
                    .child(format!(
                        "{}  H {:.0}  S {:.0}%  L {:.0}%",
                        format_hex(rgb_value),
                        hue,
                        saturation * 100.0,
                        lightness * 100.0
                    )),
            );
        let mut swatches = div()
            .id("theme-customizer-color-swatches")
            .debug_selector(|| "theme-customizer-color-swatches".to_string())
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(4.));
        for (index, hex) in palette_swatches(state).into_iter().enumerate() {
            let entity = self.entity.clone();
            let click_hex = hex.clone();
            let selector = format!("theme-customizer-palette-{index}");
            let fill = theme::parse_hex_color(&hex).unwrap_or(0x808080);
            swatches = swatches.child(
                div()
                    .id(selector.clone())
                    .debug_selector({
                        let selector = selector.clone();
                        move || selector.clone()
                    })
                    .w(px(16.))
                    .h(px(16.))
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(c.control_border))
                    .bg(rgb(fill))
                    .cursor_pointer()
                    .on_click(move |_, window, cx| {
                        let hex = click_hex.clone();
                        entity.update(cx, |this, cx| {
                            this.select_customizer_swatch(hex.clone(), window, cx)
                        });
                    }),
            );
        }
        panel = panel.child(swatches);
        panel = panel.child(self.hsl_stepper_row("Hue", HslChannel::Hue, 10.0, c));
        panel = panel.child(self.hsl_stepper_row("Sat", HslChannel::Saturation, 0.05, c));
        panel = panel.child(self.hsl_stepper_row("Light", HslChannel::Lightness, 0.05, c));
        panel.into_any_element()
    }

    fn hsl_stepper_row(
        &self,
        label: &str,
        channel: HslChannel,
        delta: f32,
        c: &ThemeColors,
    ) -> AnyElement {
        let key = match channel {
            HslChannel::Hue => "hue",
            HslChannel::Saturation => "sat",
            HslChannel::Lightness => "light",
        };
        let dec_entity = self.entity.clone();
        let inc_entity = self.entity.clone();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.))
            .child(
                div()
                    .w(px(40.))
                    .text_xs()
                    .text_color(rgb(c.ink))
                    .child(label.to_string()),
            )
            .child(customizer_button(
                format!("theme-customizer-hsl-{key}-dec"),
                "−",
                false,
                c,
                Box::new(move |window, cx| {
                    dec_entity.update(cx, |this, cx| {
                        this.adjust_customizer_hsl(channel, -delta, window, cx)
                    });
                }),
            ))
            .child(customizer_button(
                format!("theme-customizer-hsl-{key}-inc"),
                "+",
                false,
                c,
                Box::new(move |window, cx| {
                    inc_entity.update(cx, |this, cx| {
                        this.adjust_customizer_hsl(channel, delta, window, cx)
                    });
                }),
            ))
            .into_any_element()
    }

    fn customizer_syntax_picker(
        &self,
        state: &CustomizerState,
        c: &ThemeColors,
        cx: &App,
    ) -> AnyElement {
        let query = self.picker_query_text(cx);
        let present: BTreeSet<String> = state
            .draft
            .resolve(state.edit_variant)
            .syntax
            .0
            .keys()
            .cloned()
            .collect();
        let choices = filter_syntax_names(theme::SYNTAX_NAMES, &query, &present);
        let mut list = div()
            .id("theme-customizer-syntax-list")
            .debug_selector(|| "theme-customizer-syntax-list".to_string())
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .id("theme-customizer-picker-query")
                    .debug_selector(|| "theme-customizer-picker-query".to_string())
                    .child(Input::new(&state.picker_query).w_full()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(c.muted))
                    .child("Pick a schema key, or type a dotted sub-key such as keyword.control."),
            );
        for (name, taken) in choices {
            let entity = self.entity.clone();
            let key = name.clone();
            let selector = format!("theme-customizer-syntax-option-{name}");
            let label = if taken {
                format!("{name} (added)")
            } else {
                name
            };
            list = list.child(
                div()
                    .id(selector.clone())
                    .debug_selector({
                        let selector = selector.clone();
                        move || selector.clone()
                    })
                    .px_2()
                    .py(px(2.))
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(c.panel_bg)))
                    .text_xs()
                    .text_color(rgb(if taken { c.muted } else { c.ink }))
                    .child(label)
                    .on_click(move |_, window, cx| {
                        let key = key.clone();
                        entity.update(cx, |this, cx| {
                            this.select_syntax_key(key.clone(), window, cx)
                        });
                    }),
            );
        }
        list.into_any_element()
    }
}

fn matches_query_default(query: &str) -> bool {
    query.trim().is_empty() || matches_query("Default", query)
}

fn picker_group_label(label: &str, c: &ThemeColors) -> AnyElement {
    div()
        .text_xs()
        .text_color(rgb(c.muted))
        .child(label.to_string())
        .into_any_element()
}

/// Curated quick swatches: the current variant's preview/chrome tones
/// plus a few neutrals, de-duplicated and capped for the picker row.
fn palette_swatches(state: &CustomizerState) -> Vec<String> {
    let resolved = state.draft.resolve(state.edit_variant);
    let mut colors = Vec::new();
    let mut push = |value: &Option<String>| {
        if let Some(value) = value {
            let hex = value.to_ascii_lowercase();
            if theme::parse_hex_color(&hex).is_some() && !colors.iter().any(|seen| seen == &hex) {
                colors.push(hex);
            }
        }
    };
    push(&resolved.preview.bg);
    push(&resolved.preview.ink);
    push(&resolved.preview.accent);
    push(&resolved.preview.code_bg);
    push(&resolved.chrome.accent);
    push(&resolved.chrome.panel_bg);
    push(&resolved.chrome.ink);
    push(&resolved.editor.background);
    push(&resolved.editor.foreground);
    for hex in [
        "#000000", "#ffffff", "#808080", "#ff0000", "#00aa00", "#0066ff",
    ] {
        push(&Some(hex.to_string()));
    }
    colors.truncate(12);
    colors
}
