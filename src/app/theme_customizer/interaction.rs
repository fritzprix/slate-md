//! Theme Customizer in-panel interaction handlers (issue #219 split of
//! `src/app/theme_customizer.rs`; the `impl SlateApp` methods moved verbatim
//! from the module root).

use std::collections::BTreeSet;

use gpui::{App, AppContext, Context, Entity, Window};
use gpui_component::input::{InputEvent, InputState};

use crate::app::SlateApp;
use crate::app::customizer_pickers::{
    format_hex, hsl_to_rgb, normalize_system_fonts, numeric_range_error, rgb_to_hsl,
    step_body_size, step_line_height,
};
use crate::bundled_fonts;
use crate::theme::{self, VariantKind};

use super::helpers::{
    apply_color_override, apply_typography_field, field_value_for, is_field_overridden,
    normalize_color,
};
use super::state::{ActivePicker, ColorBlock, CustomizerSection, HslChannel, static_field_ids};
impl SlateApp {
    /// Issue #173 (REQ-005): expand or collapse one accordion section.
    /// Field values and dirty state stay untouched.
    pub(crate) fn toggle_customizer_section(
        &mut self,
        section: CustomizerSection,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.theme_customizer.as_mut() else {
            return;
        };
        if !state.expanded_sections.remove(&section) {
            state.expanded_sections.insert(section);
        }
        cx.notify();
    }

    /// Issue #173 (REQ-006): close the innermost customizer popover.
    pub(crate) fn close_customizer_popover(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = self.theme_customizer.as_mut() {
            state.active_popover = None;
        }
        cx.notify();
    }

    /// Test seam: mark an inner picker open so layered Escape can be
    /// asserted before M3 ships the real popover UI.
    #[cfg(test)]
    pub(crate) fn open_customizer_popover(&mut self, picker: ActivePicker, cx: &mut Context<Self>) {
        if matches!(picker, ActivePicker::Font { .. }) {
            self.ensure_system_fonts(cx);
        }
        if let Some(state) = self.theme_customizer.as_mut() {
            state.active_popover = Some(picker);
        }
        cx.notify();
    }

    /// Issue #174 (REQ-007): cache OS font families once per session.
    fn ensure_system_fonts(&mut self, cx: &mut Context<Self>) {
        if self.cached_system_fonts.is_some() {
            return;
        }
        let names = cx.text_system().all_font_names();
        self.cached_system_fonts = Some(normalize_system_fonts(
            names,
            &bundled_fonts::bundled_font_families(),
        ));
    }

    pub(super) fn picker_query_text(&self, cx: &App) -> String {
        self.theme_customizer
            .as_ref()
            .map(|state| state.picker_query.read(cx).value().to_string())
            .unwrap_or_default()
    }

    pub(super) fn subscribe_picker_query(
        &mut self,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe_in(
            input,
            window,
            move |this, emitter, ev: &InputEvent, _window, cx| {
                let stale = this
                    .theme_customizer
                    .as_ref()
                    .map(|state| state.picker_query.entity_id())
                    != Some(emitter.entity_id());
                if stale {
                    return;
                }
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            },
        )
        .detach();
    }

    fn clear_picker_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self
            .theme_customizer
            .as_ref()
            .map(|state| state.picker_query.clone())
        else {
            return;
        };
        input.update(cx, |state, state_cx| {
            state.set_value(String::new(), window, state_cx)
        });
    }

    /// Issue #174 (REQ-007): open the searchable font picker for one field.
    pub(crate) fn open_font_picker(
        &mut self,
        field_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_system_fonts(cx);
        self.clear_picker_query(window, cx);
        if let Some(state) = self.theme_customizer.as_mut() {
            state.active_popover = Some(ActivePicker::Font { field_id });
        }
        cx.notify();
    }

    /// Apply a font picker choice. `None` clears the override (Default).
    pub(crate) fn select_customizer_font(
        &mut self,
        family: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(field_id) =
            self.theme_customizer
                .as_ref()
                .and_then(|state| match &state.active_popover {
                    Some(ActivePicker::Font { field_id }) => Some(field_id.clone()),
                    _ => None,
                })
        else {
            return;
        };
        let raw = family.clone().unwrap_or_default();
        let _ = self.apply_field(&field_id, &raw, cx);
        if let Some(input) = self
            .theme_customizer
            .as_ref()
            .and_then(|state| state.inputs.get(&field_id).cloned())
        {
            let display = field_value_for(
                &self.theme_customizer.as_ref().expect("open").draft,
                self.theme_customizer.as_ref().expect("open").edit_variant,
                &field_id,
            );
            input.update(cx, |state, state_cx| {
                state.set_value(display, window, state_cx)
            });
        }
        self.close_customizer_popover(cx);
    }

    /// Issue #174 (REQ-008): step a numeric typography field and clamp.
    pub(crate) fn step_customizer_number(
        &mut self,
        field_id: &str,
        delta: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = field_id.strip_prefix("typography:") else {
            return;
        };
        let current = self
            .theme_customizer
            .as_ref()
            .map(|state| field_value_for(&state.draft, state.edit_variant, field_id))
            .and_then(|raw| raw.parse::<f32>().ok())
            .unwrap_or(match key {
                "body_size_px" => crate::theme::DEFAULT_BODY_SIZE_PX,
                "line_height" => crate::theme::DEFAULT_LINE_HEIGHT,
                _ => return,
            });
        let next = match key {
            "body_size_px" => step_body_size(current, delta),
            "line_height" => step_line_height(current, delta),
            _ => return,
        };
        let raw = if key == "line_height" {
            format!("{next:.2}")
        } else {
            format!("{next:.0}")
        };
        let _ = self.apply_field(field_id, &raw, cx);
        if let Some(input) = self
            .theme_customizer
            .as_ref()
            .and_then(|state| state.inputs.get(field_id).cloned())
        {
            input.update(cx, |state, state_cx| state.set_value(raw, window, state_cx));
        }
        if let Some(state) = self.theme_customizer.as_mut() {
            state.message = None;
        }
    }

    /// Issue #174 (REQ-009): open the color picker for one swatch.
    pub(crate) fn open_color_picker(&mut self, field_id: String, cx: &mut Context<Self>) {
        if let Some(state) = self.theme_customizer.as_mut() {
            state.active_popover = Some(ActivePicker::Color { field_id });
        }
        cx.notify();
    }

    fn apply_picker_color(&mut self, hex: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(field_id) =
            self.theme_customizer
                .as_ref()
                .and_then(|state| match &state.active_popover {
                    Some(ActivePicker::Color { field_id }) => Some(field_id.clone()),
                    _ => None,
                })
        else {
            return;
        };
        if self.apply_field(&field_id, hex, cx).is_ok() {
            if let Some(input) = self
                .theme_customizer
                .as_ref()
                .and_then(|state| state.inputs.get(&field_id).cloned())
            {
                input.update(cx, |state, state_cx| {
                    state.set_value(hex.to_string(), window, state_cx)
                });
            }
            if let Some(state) = self.theme_customizer.as_mut() {
                state.message = None;
            }
        }
    }

    pub(crate) fn select_customizer_swatch(
        &mut self,
        hex: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_picker_color(&hex, window, cx);
    }

    pub(crate) fn adjust_customizer_hsl(
        &mut self,
        channel: HslChannel,
        delta: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(field_id) =
            self.theme_customizer
                .as_ref()
                .and_then(|state| match &state.active_popover {
                    Some(ActivePicker::Color { field_id }) => Some(field_id.clone()),
                    _ => None,
                })
        else {
            return;
        };
        let current = self
            .theme_customizer
            .as_ref()
            .map(|state| field_value_for(&state.draft, state.edit_variant, &field_id))
            .unwrap_or_default();
        let rgb = theme::parse_hex_color(&current).unwrap_or(0x808080);
        let (mut h, mut s, mut l) = rgb_to_hsl(rgb);
        match channel {
            HslChannel::Hue => h = (h + delta).rem_euclid(360.0),
            HslChannel::Saturation => s = (s + delta).clamp(0.0, 1.0),
            HslChannel::Lightness => l = (l + delta).clamp(0.0, 1.0),
        }
        let hex = format_hex(hsl_to_rgb(h, s, l));
        self.apply_picker_color(&hex, window, cx);
    }

    /// Issue #174 (REQ-010): open the syntax-key picker.
    pub(crate) fn open_syntax_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_picker_query(window, cx);
        if let Some(state) = self.theme_customizer.as_mut() {
            state.active_popover = Some(ActivePicker::SyntaxKey);
        }
        cx.notify();
    }

    pub(crate) fn select_syntax_key(
        &mut self,
        key: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(input) = self
            .theme_customizer
            .as_ref()
            .map(|state| state.syntax_key_input.clone())
        else {
            return;
        };
        input.update(cx, |state, state_cx| state.set_value(key, window, state_cx));
        self.close_customizer_popover(cx);
    }

    /// Issue #173 (REQ-006): clear one override, resync its input to the
    /// resolved default, mark the draft dirty, and live-preview.
    pub(crate) fn reset_customizer_field(
        &mut self,
        field_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        {
            let Some(state) = self.theme_customizer.as_mut() else {
                return;
            };
            if !is_field_overridden(&state.draft, state.edit_variant, field_id) {
                return;
            }
            if let Some(key) = field_id.strip_prefix("typography:") {
                apply_typography_field(&mut state.draft, key, None);
            } else if let Some(key) = field_id.strip_prefix("syntax:") {
                apply_color_override(
                    &mut state.draft,
                    state.edit_variant,
                    ColorBlock::Syntax,
                    key,
                    None,
                );
            } else if let Some((block_id, key)) = field_id.split_once(':') {
                let Some(block) = ColorBlock::from_id(block_id) else {
                    return;
                };
                apply_color_override(&mut state.draft, state.edit_variant, block, key, None);
            } else {
                return;
            }
            state.dirty = true;
            state.message = None;
        }
        self.apply_customizer_preview(cx);
        let update = self.theme_customizer.as_ref().and_then(|state| {
            state.inputs.get(field_id).cloned().map(|input| {
                (
                    input,
                    field_value_for(&state.draft, state.edit_variant, field_id),
                )
            })
        });
        if let Some((input, value)) = update {
            input.update(cx, |input_state, input_cx| {
                input_state.set_value(value, window, input_cx)
            });
        }
        cx.notify();
    }

    /// Issue #173 (REQ-004): `← Settings`. A clean draft closes the
    /// customizer and opens Settings. A dirty draft shows an inline
    /// confirmation instead of discarding edits.
    pub(crate) fn request_return_to_settings(&mut self, cx: &mut Context<Self>) {
        let dirty = match self.theme_customizer.as_ref() {
            Some(state) => state.dirty,
            None => return,
        };
        if dirty {
            if let Some(state) = self.theme_customizer.as_mut() {
                state.pending_return_to_settings = true;
            }
            cx.notify();
            return;
        }
        self.leave_customizer_for_settings(false, cx);
    }

    /// Dismiss the dirty `← Settings` confirmation and keep editing.
    pub(crate) fn keep_editing_customizer(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = self.theme_customizer.as_mut() {
            state.pending_return_to_settings = false;
        }
        cx.notify();
    }

    /// Confirm discarding unsaved customizer edits and return to Settings.
    pub(crate) fn discard_and_return_to_settings(&mut self, cx: &mut Context<Self>) {
        self.leave_customizer_for_settings(true, cx);
    }

    /// Close the customizer and open Settings. Discard, and a clean exit
    /// that never saved, restore the open-time slot the same way Cancel
    /// does. After a successful Save the committed draft stays active.
    fn leave_customizer_for_settings(&mut self, discard: bool, cx: &mut Context<Self>) {
        let keep_saved = self
            .theme_customizer
            .as_ref()
            .is_some_and(|state| state.saved_in_session && !state.dirty);
        if discard || !keep_saved {
            self.cancel_customizer(cx);
        } else if self.theme_customizer.take().is_some() {
            cx.notify();
        }
        self.open_settings(cx);
    }

    /// Issue #174 (REQ-008/REQ-009): typed values that never landed in
    /// the draft still block Save, so an out-of-range number or invalid
    /// hex cannot be skipped by leaving the last valid preview in place.
    pub(super) fn pending_customizer_input_error(&self, cx: &App) -> Option<String> {
        let state = self.theme_customizer.as_ref()?;
        for (field_id, input) in &state.inputs {
            let text = input.read(cx).value().to_string();
            if let Some(key) = field_id.strip_prefix("typography:") {
                if let Some(message) = numeric_range_error(key, &text) {
                    return Some(message);
                }
                continue;
            }
            if field_id == "name" || field_id.starts_with("meta:") {
                continue;
            }
            if !text.trim().is_empty() {
                if let Err(message) = normalize_color(&text) {
                    return Some(message);
                }
            }
        }
        None
    }

    /// Sets the inline message line (the save/validation/error row).
    pub(super) fn set_customizer_message(&mut self, message: String, cx: &mut Context<Self>) {
        if let Some(state) = self.theme_customizer.as_mut() {
            state.message = Some(message);
        }
        cx.notify();
    }

    /// Spawns one [`InputState`] per field id (static fields + the
    /// union of both variants' resolved syntax keys), seeds each with
    /// the effective display value, and subscribes it to the draft.
    pub(super) fn spawn_field_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut field_ids = static_field_ids();
        let mut syntax_keys: BTreeSet<String> = BTreeSet::new();
        if let Some(state) = self.theme_customizer.as_ref() {
            for kind in [VariantKind::Light, VariantKind::Dark] {
                syntax_keys.extend(state.draft.resolve(kind).syntax.0.keys().cloned());
            }
        }
        field_ids.extend(syntax_keys.iter().map(|key| format!("syntax:{key}")));
        for field_id in field_ids {
            let exists = self
                .theme_customizer
                .as_ref()
                .is_some_and(|state| state.inputs.contains_key(&field_id));
            if exists {
                continue;
            }
            let input = cx.new(|cx| InputState::new(window, cx));
            let value = match self.theme_customizer.as_ref() {
                Some(state) => field_value_for(&state.draft, state.edit_variant, &field_id),
                None => String::new(),
            };
            input.update(cx, |state, state_cx| {
                state.set_value(value, window, state_cx)
            });
            self.subscribe_field(&input, field_id.clone(), window, cx);
            if let Some(state) = self.theme_customizer.as_mut() {
                state.inputs.insert(field_id, input);
            }
        }
    }

    /// One field's subscription (the folder-menu inline-input pattern):
    /// the emitter-identity guard drops events from inputs a variant
    /// switch or a re-open replaced. `Change` applies live and ignores
    /// mid-typing errors silently; Enter/Blur surface them inline.
    fn subscribe_field(
        &mut self,
        input: &Entity<InputState>,
        field_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe_in(
            input,
            window,
            move |this, emitter, ev: &InputEvent, _window, cx| {
                let stale = this
                    .theme_customizer
                    .as_ref()
                    .and_then(|state| state.inputs.get(&field_id))
                    .map(|current| current.entity_id())
                    != Some(emitter.entity_id());
                if stale {
                    return;
                }
                let text = emitter.read(cx).value().to_string();
                match ev {
                    InputEvent::Change => {
                        if let Some(key) = field_id.strip_prefix("typography:") {
                            if let Some(message) = numeric_range_error(key, &text) {
                                // Keep the last valid preview: do not
                                // apply an out-of-range typed value.
                                this.set_customizer_message(message, cx);
                                return;
                            }
                        }
                        if field_id.contains(':')
                            && !field_id.starts_with("typography:")
                            && !field_id.starts_with("meta:")
                            && normalize_color(&text).is_err()
                            && !text.trim().is_empty()
                        {
                            if let Err(message) = normalize_color(&text) {
                                this.set_customizer_message(message, cx);
                            }
                            return;
                        }
                        let _ = this.apply_field(&field_id, &text, cx);
                        if this
                            .theme_customizer
                            .as_ref()
                            .is_some_and(|state| state.message.is_some())
                        {
                            this.set_customizer_message(String::new(), cx);
                            if let Some(state) = this.theme_customizer.as_mut() {
                                state.message = None;
                            }
                        }
                    }
                    InputEvent::PressEnter { .. } | InputEvent::Blur => {
                        if let Some(key) = field_id.strip_prefix("typography:") {
                            if let Some(message) = numeric_range_error(key, &text) {
                                this.set_customizer_message(message, cx);
                                return;
                            }
                        }
                        if let Err(message) = this.apply_field(&field_id, &text, cx) {
                            this.set_customizer_message(message, cx);
                        }
                    }
                    InputEvent::Focus => {}
                }
            },
        )
        .detach();
    }

    /// Re-seeds every input from the live state (the variant switcher
    /// changes the effective values behind every field).
    pub(super) fn resync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let updates: Vec<(Entity<InputState>, String)> = match self.theme_customizer.as_ref() {
            Some(state) => state
                .inputs
                .iter()
                .map(|(field_id, input)| {
                    (
                        input.clone(),
                        field_value_for(&state.draft, state.edit_variant, field_id),
                    )
                })
                .collect(),
            None => return,
        };
        for (input, value) in updates {
            input.update(cx, |state, state_cx| {
                state.set_value(value, window, state_cx)
            });
        }
    }
}
