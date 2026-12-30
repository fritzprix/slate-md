//! Issue #200 (keybindings M2, DESIGN §5.2, Decisions 2/4/5): the
//! Settings keybinding table UI — the effective action→keys table with
//! per-chord source badges, the live search filter, inline rebind
//! capture (`Recording…` state + inline conflict hints), per-action
//! Restore, and the Vim read-only banner — rendered inside the Settings
//! panel's Keybindings section.
//!
//! Layering: the capture state machine and the effective-table
//! projection live in the pure [`crate::keybinding_editor`]; the
//! in-memory user draft and the live rebuild live in
//! [`crate::keymap_layer`] (Decision 3: captured edits apply live
//! without touching disk — persistence is issue #201). The keystroke
//! interceptor follows the [`super::vim_mode`] registration pattern:
//! `keymap_layer::init` registers it once per app, [`sync`] stores the
//! entity per frame, and the handler only acts while a row records.
//!
//! Escape semantics (DESIGN §5.2): while a row records, the
//! interceptor cancels the capture and calls `stop_propagation`, so
//! the same Escape never also closes the Settings overlay — one
//! Escape cancels the capture, a second one (now idle) closes the
//! overlay through `CancelMenu`. The `CancelMenu` handler in `app.rs`
//! keeps a matching cancel branch for direct action dispatches.

use std::cell::RefCell;

use gpui::prelude::*;
use gpui::Focusable;
use gpui::{
    AnyElement, App, AppContext, Context, Entity, InteractiveElement, IntoElement,
    KeystrokeEvent, ParentElement, StatefulInteractiveElement, Styled, Subscription, Window, div,
    px, rgb,
};
use gpui_component::input::{Input, InputEvent, InputState};

use super::{PendingKeybindingAction, SlateApp};
use super::chrome::ThemeColors;
use crate::keybinding_editor::{self, CaptureState, EffectiveChord, Source};
use crate::keybindings::PresetId;
use crate::keymap_layer;

thread_local! {
    /// The app entity for the keystroke interceptor (registered before
    /// any window exists, so it cannot capture the entity — the same
    /// constraint [`super::vim_mode`] documents).
    static APP: RefCell<Option<Entity<SlateApp>>> = const { RefCell::new(None) };
    /// The interceptor subscription, dropped with the app.
    static SUB: RefCell<Option<Subscription>> = const { RefCell::new(None) };
}

/// Register the capture keystroke interceptor. Called from
/// [`crate::keymap_layer::init`] — the single startup hook both
/// `main.rs` and the headless seed mirror run.
pub(crate) fn register(cx: &mut App) {
    APP.with(|a| *a.borrow_mut() = None);
    let subscription = cx.intercept_keystrokes(handle_keystroke);
    SUB.with(|s| *s.borrow_mut() = Some(subscription));
}

/// Per-frame snapshot from `SlateApp::render`: stores the app entity
/// for the interceptor (same slot pattern as [`super::vim_mode::sync`]).
pub(crate) fn sync(app: &SlateApp, cx: &Context<SlateApp>) {
    let _ = app;
    APP.with(|a| *a.borrow_mut() = Some(cx.entity()));
}

/// The interceptor body: while a row records and Settings is open on a
/// non-Vim preset, one keystroke advances the pure capture state
/// machine; an accepted chord writes the live draft, a rejected chord
/// paints the inline conflict hint and keeps recording.
fn handle_keystroke(event: &KeystrokeEvent, _window: &mut Window, cx: &mut App) {
    let Some(app) = APP.with(|a| a.borrow().clone()) else {
        return;
    };
    app.update(cx, |shell, cx| {
        let Some(action) = shell
            .keybinding_capture
            .recording()
            .map(str::to_string)
        else {
            return;
        };
        if !shell.settings_open {
            return;
        }
        if keymap_layer::active_preset() == PresetId::Vim {
            return;
        }
        let keys = keymap_layer::keystroke_to_string(&event.keystroke);
        // Review G1: every keystroke while a row records is consumed by
        // the capture state machine, so stop propagation for all
        // outcomes — not just Escape. Otherwise a captured chord would
        // also fire its editor action (e.g. recording `ctrl-k` would
        // still run DeleteToEndOfLine) and modifier-only presses would
        // leak into the keymap dispatch.
        cx.stop_propagation();
        // Escape while recording cancels the capture here, so the same
        // key never also closes the Settings overlay through
        // `CancelMenu` (one Escape cancels the capture, a second — now
        // idle — closes the overlay). The `CancelMenu` path in `app.rs`
        // keeps its own cancel branch for direct action dispatches.
        if keys == "escape" {
            shell.keybinding_capture =
                keybinding_editor::cancel_capture(&shell.keybinding_capture);
            shell.keybinding_capture_hint = None;
            cx.notify();
            return;
        }
        let table = keymap_layer::effective_rows();
        let reserved = keymap_layer::reserved_app_chords();
        let state = CaptureState::Recording(action);
        let (next, outcome) =
            keybinding_editor::capture_transition(&state, &keys, &table, &reserved);
        match outcome {
            keybinding_editor::CaptureOutcome::Accepted { action, keys } => {
                keymap_layer::apply_user_binding(&action, &keys, cx);
                shell.keybinding_capture = next;
                shell.keybinding_capture_hint = None;
                cx.notify();
            }
            keybinding_editor::CaptureOutcome::Conflict { owner } => {
                shell.keybinding_capture_hint =
                    Some(format!("이 키는 이미 {owner}가 사용 중"));
                cx.notify();
            }
            keybinding_editor::CaptureOutcome::Continue
            | keybinding_editor::CaptureOutcome::Idle => {}
            // Unreachable from the interceptor (Escape is filtered out
            // above); keep the state machine honest if it ever lands.
            keybinding_editor::CaptureOutcome::Cancelled => {
                shell.keybinding_capture = next;
                shell.keybinding_capture_hint = None;
                cx.notify();
            }
        }
    });
}

impl SlateApp {
    /// Issue #200: click a row's key cell → the row starts recording
    /// (or, clicking the recording row again, cancels — an Escape-
    /// equivalent affordance). Vim keeps the rows read-only
    /// (Decision 5). The search input is blurred first so captured
    /// keys never land in the filter.
    pub(crate) fn start_keybinding_capture(
        &mut self,
        action: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if keymap_layer::active_preset() == PresetId::Vim {
            return;
        }
        if self.keybinding_capture.recording() == Some(action) {
            self.cancel_keybinding_capture(cx);
            return;
        }
        // Move focus out of the search filter first so captured keys
        // never land in it — but only when the filter actually holds
        // focus: an unconditional `window.blur` also disturbs a
        // headless dispatch path that has no focused element.
        if let Some(input) = &self.keybinding_search_input {
            if input.read(cx).focus_handle(cx).is_focused(window) {
                window.blur(cx);
            }
        }
        self.keybinding_capture = CaptureState::Recording(action.to_string());
        self.keybinding_capture_hint = None;
        cx.notify();
    }

    /// Issue #200: the `CancelMenu` path — one Escape cancels the
    /// capture; returns false when nothing records so the caller's
    /// later overlays (Settings close) keep their order.
    pub(crate) fn cancel_keybinding_capture(&mut self, cx: &mut Context<Self>) -> bool {
        if self.keybinding_capture.recording().is_none() {
            return false;
        }
        self.keybinding_capture = keybinding_editor::cancel_capture(&self.keybinding_capture);
        self.keybinding_capture_hint = None;
        cx.notify();
        true
    }

    /// Issue #200: per-action Restore — drop the action's in-memory
    /// user overrides and rebuild live (persistence is #201).
    pub(crate) fn restore_keybinding(&mut self, action: &str, cx: &mut Context<Self>) {
        if keymap_layer::active_preset() == PresetId::Vim {
            return;
        }
        keymap_layer::restore_user_bindings(action, cx);
        cx.notify();
    }

    /// Issue #200: create the search filter input once (the Settings
    /// open path and the panel render both call this; idempotent).
    pub(crate) fn open_keybinding_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.keybinding_search_input.is_some() {
            return;
        }
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder("search actions…"));
        self.subscribe_keybinding_search(&input, window, cx);
        self.keybinding_search_input = Some(input);
    }

    fn subscribe_keybinding_search(
        &mut self,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe_in(
            input,
            window,
            |this, emitter, ev: &InputEvent, _window, cx| {
                let is_current = this
                    .keybinding_search_input
                    .as_ref()
                    .is_some_and(|existing| existing == emitter);
                if !is_current {
                    return;
                }
                if matches!(ev, InputEvent::Change) {
                    this.keybinding_search = this
                        .keybinding_search_input
                        .as_ref()
                        .map(|input| input.read(cx).value().to_string())
                        .unwrap_or_default();
                    cx.notify();
                }
            },
        )
        .detach();
    }
}

/// One effective chord's key chip: the source tint marks the owning
/// layer (hairline = built-in, muted = preset, accent = user).
fn key_chips(row_action: &str, chords: &[EffectiveChord], c: &ThemeColors) -> Vec<AnyElement> {
    chords
        .iter()
        .map(|chord| {
            let border = match chord.source {
                Source::BuiltIn => c.hairline,
                Source::Preset => c.muted,
                Source::User => c.accent,
            };
            let selector = format!("keybinding-chip-{row_action}-{}", chord.keys);
            div()
                .id(selector.clone())
                .debug_selector(move || selector.clone())
                .px(px(4.))
                .py(px(1.))
                .rounded_sm()
                .border_1()
                .border_color(rgb(border))
                .text_xs()
                .child(chord.keys.clone())
                .into_any_element()
        })
        .collect()
}

/// The Keybindings table body: search filter input, the Vim banner
/// (Decision 5), then one row per catalog action matching the filter —
/// ACTION / KEYS (click to rebind) / SOURCE (+ Restore), with the
/// recording highlight and the inline conflict hint on the recording
/// row. Probe IDs: `keybinding-search`, `keybinding-vim-banner`,
/// `keybinding-row-<action>`, `keybinding-capture-<action>`,
/// `keybinding-restore-<action>`.
pub(crate) fn keybinding_table_elements(
    app: &SlateApp,
    entity: &Entity<SlateApp>,
    c: &ThemeColors,
) -> Vec<AnyElement> {
    let mut out: Vec<AnyElement> = Vec::new();

    if let Some(input) = &app.keybinding_search_input {
        let selector = "keybinding-search".to_string();
        out.push(
            div()
                .id(selector.clone())
                .debug_selector(move || selector.clone())
                .px_2()
                .py(px(2.))
                .child(Input::new(input).w_full())
                .into_any_element(),
        );
    }

    if keymap_layer::active_preset() == PresetId::Vim {
        let selector = "keybinding-vim-banner".to_string();
        out.push(
            div()
                .id(selector.clone())
                .debug_selector(move || selector.clone())
                .px_2()
                .py(px(4.))
                .text_xs()
                .text_color(rgb(c.muted))
                .child("Vim 모드는 내장 인터셉터로 동작 — 키맵 편집 불필요")
                .into_any_element(),
        );
    }

    let query = app.keybinding_search.trim().to_lowercase();
    let preset = keymap_layer::active_preset();
    for row in keymap_layer::effective_rows() {
        if !query.is_empty() && !row.action.to_lowercase().contains(&query) {
            continue;
        }

        let action = row.action.clone();
        let recording = app.keybinding_capture.recording() == Some(action.as_str());
        let hint = if recording {
            Some(
                app.keybinding_capture_hint
                    .clone()
                    .unwrap_or_else(|| "press new keys — Esc cancels".to_string()),
            )
        } else {
            None
        };

        let row_selector = format!("keybinding-row-{action}");
        let capture_selector = format!("keybinding-capture-{action}");
        let restore_selector = format!("keybinding-restore-{action}");

        let capture_entity = entity.clone();
        let capture_action = action.clone();
        let mut keys_cell = div()
            .id(capture_selector.clone())
            .debug_selector(move || capture_selector.clone())
            .flex()
            .flex_row()
            .flex_1()
            .items_center()
            .gap(px(4.))
            .cursor_pointer()
            .on_click(move |_, window, cx| {
                capture_entity.update(cx, |this, cx| {
                    this.start_keybinding_capture(&capture_action, window, cx)
                })
            })
            .children(key_chips(&action, &row.chords, c));
        if let Some(hint) = hint {
            let hint_selector = format!("keybinding-hint-{action}");
            keys_cell = keys_cell.child(
                div()
                    .id(hint_selector.clone())
                    .debug_selector(move || hint_selector.clone())
                    .px(px(4.))
                    .text_xs()
                    .text_color(rgb(c.accent))
                    .child(hint),
            );
        }

        let restore_entity = entity.clone();
        let restore_action = action.clone();
        let source_label = row.row_source().label(Some(preset));

        let row_element = div()
            .id(row_selector.clone())
            .debug_selector(move || row_selector.clone())
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .px_2()
            .py(px(3.))
            .when(recording, |row| row.bg(rgb(c.hover_wash)))
            .child(
                div()
                    .flex_none()
                    .text_xs()
                    .text_color(rgb(c.ink))
                    .child(action.clone()),
            )
            .child(keys_cell.into_any_element())
            .child(
                div()
                    .flex_none()
                    .px_2()
                    .text_xs()
                    .text_color(rgb(c.muted))
                    .child(source_label),
            )
            .child(
                div()
                    .id(restore_selector.clone())
                    .debug_selector(move || restore_selector.clone())
                    .flex_none()
                    .px_2()
                    .text_xs()
                    .text_color(rgb(c.muted))
                    .cursor_pointer()
                    .child("Restore")
                    .on_click(move |_, _, cx| {
                        restore_entity.update(cx, |this, cx| {
                            this.restore_keybinding(&restore_action, cx)
                        })
                    }),
            )
            .into_any_element();
        out.push(row_element);
    }

    out
}/// Issue #201 (M3, DESIGN Decision 3): the explicit-save row — the
/// "unsaved changes" badge and the Save button for the Keybindings
/// section. The badge renders only while the draft is dirty; the Save
/// button always renders (a stable probe) but is actionable only when
/// dirty — clicking it while clean is a no-op. Captured edits and
/// Restores never write the file themselves; this row (or Ctrl-S /
/// Cmd-S while Settings is open) is the only write path. Probe IDs:
/// `keybinding-dirty-badge`, `keybinding-save-button`.
pub(crate) fn keybinding_save_row_elements(
    entity: &Entity<SlateApp>,
    c: &ThemeColors,
) -> Vec<AnyElement> {
    let dirty = keymap_layer::is_dirty();
    let mut out: Vec<AnyElement> = Vec::new();

    if dirty {
        let badge_selector = "keybinding-dirty-badge".to_string();
        out.push(
            div()
                .id(badge_selector.clone())
                .debug_selector(move || badge_selector.clone())
                .flex_none()
                .px_2()
                .py(px(2.))
                .text_xs()
                .text_color(rgb(c.accent))
                .child("unsaved changes")
                .into_any_element(),
        );
    }

    let save_entity = entity.clone();
    let save_selector = "keybinding-save-button".to_string();
    let save = div()
        .id(save_selector.clone())
        .debug_selector(move || save_selector.clone())
        .flex_none()
        .px_2()
        .py(px(2.))
        .text_xs()
        .rounded_sm()
        .border_1()
        .border_color(rgb(if dirty { c.accent } else { c.hairline }))
        .text_color(rgb(if dirty { c.accent } else { c.muted }))
        .child("Save")
        .when(dirty, |save| {
            save.cursor_pointer().on_click(move |_, _, cx| {
                save_entity.update(cx, |this, cx| this.save_keybindings(cx))
            })
        });
    out.push(save.into_any_element());
    out
}

/// Issue #201 (M3, DESIGN Decision 3): the Save / Discard prompt shown
/// while a pending close or reload waits on the dirty draft. Save
/// writes first (a failed write keeps the prompt for retry); Discard
/// reverts the live draft to the last saved/loaded state. Both arms
/// then run the pending action. Probe IDs: `keybinding-discard-prompt`
/// (container), `keybinding-discard-save`, `keybinding-discard-discard`
/// — the centre-click contract every probe keeps.
pub(crate) fn keybinding_prompt_elements(
    app: &SlateApp,
    entity: &Entity<SlateApp>,
    c: &ThemeColors,
) -> Option<AnyElement> {
    let pending = app.keybinding_prompt?;
    let what = match pending {
        PendingKeybindingAction::CloseSettings => "close Settings",
        PendingKeybindingAction::ReloadKeybindings => "reload from disk",
    };

    let save_entity = entity.clone();
    let save_button = div()
        .id("keybinding-discard-save")
        .debug_selector(|| "keybinding-discard-save".to_string())
        .px_2()
        .py(px(2.))
        .text_xs()
        .rounded_sm()
        .border_1()
        .border_color(rgb(c.accent))
        .text_color(rgb(c.accent))
        .cursor_pointer()
        .child("Save")
        .on_click(move |_, _, cx| {
            save_entity.update(cx, |this, cx| this.resolve_keybinding_prompt(true, cx))
        });

    let discard_entity = entity.clone();
    let discard_button = div()
        .id("keybinding-discard-discard")
        .debug_selector(|| "keybinding-discard-discard".to_string())
        .px_2()
        .py(px(2.))
        .text_xs()
        .rounded_sm()
        .border_1()
        .border_color(rgb(c.hairline))
        .text_color(rgb(c.muted))
        .cursor_pointer()
        .child("Discard")
        .on_click(move |_, _, cx| {
            discard_entity.update(cx, |this, cx| this.resolve_keybinding_prompt(false, cx))
        });

    let prompt_selector = "keybinding-discard-prompt".to_string();
    Some(
        div()
            .id(prompt_selector.clone())
            .debug_selector(move || prompt_selector.clone())
            .flex()
            .flex_col()
            .gap(px(4.))
            .px_2()
            .py(px(4.))
            .my(px(4.))
            .rounded_sm()
            .border_1()
            .border_color(rgb(c.accent))
            .child(div().text_xs().child(format!(
                "Unsaved keybinding changes — {what}?"
            )))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.))
                    .child(save_button.into_any_element())
                    .child(discard_button.into_any_element())
                    .into_any_element(),
            )
            .into_any_element(),
    )
}