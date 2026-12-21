use gpui::{
    div, px, rgb, AnyElement, FontWeight,
    InteractiveElement, IntoElement, ParentElement, Styled, Window,
};
use super::*;

// ----- palette (design doc §6; chosen mockups, light theme) -----
/// Blue accent: active mode fill, links, focus (design doc §6).
pub(crate) const ACCENT: u32 = 0x2563eb;
/// Keycap inside the active mode button (mockup `.seg div.on kbd`).

/// Keycap inside the active mode button (mockup `.seg div.on kbd`).
pub(crate) const ACTIVE_KEYCAP_BG: u32 = 0x1d4ed8;

pub(crate) const ACTIVE_KEYCAP_FG: u32 = 0xdbeafe;

pub(crate) const ACTIVE_KEYCAP_BORDER: u32 = 0x93c5fd;
/// Dirty-state amber dot (design doc §6; mockups `.dot`).

/// Dirty-state amber dot (design doc §6; mockups `.dot`).
pub(crate) const DIRTY_AMBER: u32 = 0xf59e0b;
/// Mode-bar / explorer background (mockups `#fafafa`).

/// Mode-bar / explorer background (mockups `#fafafa`).
pub(crate) const PANEL_BG: u32 = 0xfafafa;
/// Light hairline borders: bars and panes (mockups `#e5e7eb`).

/// Light hairline borders: bars and panes (mockups `#e5e7eb`).
pub(crate) const HAIRLINE: u32 = 0xe5e7eb;
/// Mode-button / keycap borders (mockups `#d1d5db`).

/// Mode-button / keycap borders (mockups `#d1d5db`).
pub(crate) const CONTROL_BORDER: u32 = 0xd1d5db;
/// White surfaces: document pane, buttons, dialog panel.

/// White surfaces: document pane, buttons, dialog panel.
pub(crate) const SURFACE: u32 = 0xffffff;
/// Mode-button and bar text (mockups `#374151`).

/// Mode-button and bar text (mockups `#374151`).
pub(crate) const INK: u32 = 0x374151;
/// Subtle hover wash for buttons and rows (mockup-adjacent `#f3f4f6`).

/// Subtle hover wash for buttons and rows (mockup-adjacent `#f3f4f6`).
pub(crate) const HOVER_WASH: u32 = 0xf3f4f6;
/// Inactive keycap fill / text (mockup `.seg kbd`).

/// Inactive keycap fill / text (mockup `.seg kbd`).
pub(crate) const KEYCAP_BG: u32 = 0xf9fafb;

pub(crate) const KEYCAP_FG: u32 = 0x6b7280;
/// Muted text: empty states, placeholders, "— no document —" (mockups `#9ca3af`).

/// Muted text: empty states, placeholders, "— no document —" (mockups `#9ca3af`).
pub(crate) const MUTED: u32 = 0x9ca3af;
/// Open-file row tint, light theme (design doc §6).

/// Dialog backdrop: black at 40% (`rgba` takes 0xRRGGBBAA).
pub(crate) const BACKDROP: u32 = 0x00000066;

/// Default explorer share of the window width: 1:4 (20%), the layout
/// fixed by issue #1 and §5.1.

// ----- Split Edit preview surface (issue #8; design doc §5.3,
// decision #4 option A) -----------------------------------------------
// The preview *typography* (serif body, 68ch measure cap, heading scale
// — mockup `preview-typography-option-a.html`) lives in `markdown_render`
// now that the issue #2 live renderer owns the column and ships the dark
// palette; only the rendered surface's vertical padding stays here.
/// Vertical padding of the rendered surface (mockup `.rendered`: 40px).
pub(crate) const PREVIEW_PADDING_Y: f32 = 40.0;

/// Syntax-highlighting language of the source editors (issue #9; design
/// doc §5.4): the Markdown grammar of gpui-component's highlighter, colored
/// through the app theme's highlight names. One language for every editor
/// surface (Raw Markdown and the Split Edit editor half) because the
/// editing state — and with it the buffer — is shared.

impl SlateApp {
    /// ⌘Q / Ctrl+Q: confirm first when the document is dirty
    /// (decision #12); otherwise quit immediately.
    pub(crate) fn on_quit(&mut self, _: &QuitApp, window: &mut Window, cx: &mut Context<Self>) {
        // Issue #10: fold an open inline block edit into the buffer
        // before the dirty check so the confirmation sees it.
        self.commit_block_edit(window, cx);
        match decide_close(CloseIntent::Quit, self.document.is_some(), self.is_dirty(cx)) {
            CloseDecision::Proceed => cx.quit(),
            CloseDecision::Confirm(_) => {
                self.pending_close = Some(PendingClose::Quit);
                cx.notify();
            }
        }
    }

    /// Native title-bar close (✕), registered in `main.rs` via
    /// [`gpui::Window::on_window_should_close`]. Returning `false`
    /// interrupts the close so the dialog can ask about unsaved changes;
    /// the dialog's Save / Don't Save finishes the quit.
    pub fn on_native_close_request(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // Issue #10: fold an open inline block edit into the buffer
        // before the dirty check.
        self.commit_block_edit(window, cx);
        if self.document.is_none() || !self.is_dirty(cx) {
            return true;
        }
        self.pending_close = Some(PendingClose::Quit);
        cx.notify();
        false
    }

    // ----- state transitions ----------------------------------------------

    pub(crate) fn on_dialog_choice(
        &mut self,
        choice: DialogChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.pending_close.take() else {
            return;
        };
        match choice {
            DialogChoice::Cancel => {}
            DialogChoice::Discard => self.complete_close(pending, window, cx),
            DialogChoice::Save => {
                if self.save_active(cx).is_ok() {
                    self.complete_close(pending, window, cx);
                } else {
                    // Save failed: keep the dialog up so the user can
                    // retry, discard, or cancel.
                    self.pending_close = Some(pending);
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn complete_close(
        &mut self,
        pending: PendingClose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match pending {
            PendingClose::SwitchTo(path) => self.open_file(path, window, cx),
            PendingClose::Quit => cx.quit(),
        }
    }

    // ----- inline block editing (issue #10) --------------------------------

    /// Centered segmented mode-switcher bar (decision #1, option C;
    /// `shell-mode-switcher-option-c.html`): 46px `#fafafa` bar with a
    /// hairline bottom border; one button per mode, each carrying its
    /// keycap; the active mode filled with the accent.
    pub(crate) fn mode_bar(&self) -> AnyElement {
        let buttons: Vec<AnyElement> =
            ViewMode::ALL.iter().map(|mode| self.mode_button(*mode)).collect();
        div()
            .id("mode-bar")
            .h(px(46.))
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .px_3()
            .bg(rgb(PANEL_BG))
            .border_b_1()
            .border_color(rgb(HAIRLINE))
            .child(
                div()
                    .id("mode-segment-group")
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .children(buttons),
            )
            .into_any_element()
    }

    /// One segmented button: label + keycap chip, accent fill when
    /// active (mockup `.seg div` / `.seg div.on`).
    pub(crate) fn mode_button(&self, mode: ViewMode) -> AnyElement {
        let active = self.mode == mode;
        let entity = self.entity.clone();
        div()
            .id(format!("mode-button-{}", mode.index()))
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_3()
            .py_1()
            .rounded_md()
            .border_1()
            .cursor_pointer()
            .text_sm()
            .border_color(rgb(if active { ACCENT } else { CONTROL_BORDER }))
            .bg(rgb(if active { ACCENT } else { SURFACE }))
            .text_color(rgb(if active { 0xffffff } else { INK }))
            .when(!active, |this| this.hover(|style| style.bg(rgb(HOVER_WASH))))
            .child(div().child(mode.label()))
            .child(Self::keycap(mode.keycap(), active))
            .on_click(move |_, window, cx| {
                entity.update(cx, |this, cx| this.set_mode(mode, window, cx))
            })
            .into_any_element()
    }

    /// Keycap chip (mockup `.seg kbd` / `.seg div.on kbd`): small
    /// bordered box with per-state colors. Shared with the document
    /// empty state (inline ⌘N).
    pub(crate) fn keycap(label: &'static str, active: bool) -> AnyElement {
        div()
            .id(format!("keycap-{label}"))
            .px_1()
            .rounded_sm()
            .border_1()
            .text_xs()
            .flex_shrink_0()
            .border_color(rgb(if active {
                ACTIVE_KEYCAP_BORDER
            } else {
                CONTROL_BORDER
            }))
            .bg(rgb(if active { ACTIVE_KEYCAP_BG } else { KEYCAP_BG }))
            .text_color(rgb(if active { ACTIVE_KEYCAP_FG } else { KEYCAP_FG }))
            .child(label)
            .into_any_element()
    }

    /// 38px bar: bold filename + 8px amber dirty dot — nothing else
    /// (`doc-top-bar-option-b`; decision #3: no save-state text, no save
    /// button; saving is ⌘S).
    pub(crate) fn doc_bar(&self, dirty: bool) -> AnyElement {
        let content: AnyElement = match &self.document {
            None => div()
                .id("docbar-empty")
                .text_color(rgb(MUTED))
                .child(DOCBAR_NO_DOCUMENT)
                .into_any_element(),
            Some(document) => {
                let name = div()
                    .id("docbar-name")
                    .font_weight(FontWeight::BOLD)
                    .child(document.file_name());
                let mut bar = div()
                    .id("docbar-doc")
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(name);
                if dirty {
                    bar = bar.child(
                        div()
                            .id("docbar-dirty-dot")
                            .size(px(8.))
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(rgb(DIRTY_AMBER)),
                    );
                }
                bar.into_any_element()
            }
        };
        div()
            .id("doc-bar")
            .h(px(38.))
            .flex()
            .flex_row()
            .items_center()
            .px_3()
            .text_sm()
            .text_color(rgb(INK))
            .bg(rgb(SURFACE))
            .border_b_1()
            .border_color(rgb(HAIRLINE))
            .child(content)
            .into_any_element()
    }

    /// Quiet document-pane empty state (`empty-state-option-b`): muted
    /// hints with an inline keycap; no card, illustration, or button.
    pub(crate) fn doc_empty_state(&self) -> AnyElement {
        div()
            .id("doc-empty-state")
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .px_4()
            .py_6()
            .text_color(rgb(MUTED))
            .text_sm()
            .child(
                div()
                    .id("doc-empty-line1")
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(DOC_EMPTY_PREFIX)
                    .child(Self::keycap(DOC_EMPTY_KEYCAP, false))
                    .child(DOC_EMPTY_SUFFIX),
            )
            .child(DOC_EMPTY_SECOND_LINE)
            .into_any_element()
    }

    /// Per-file unsaved-changes dialog (decision #12, option A): dimmed
    /// backdrop over the window with a centered panel offering Save /
    /// Don't Save / Cancel. Shown when a dirty document would be
    /// replaced (explorer click) or when quitting (⌘Q / ✕).
    pub(crate) fn close_dialog(&self) -> AnyElement {
        let file_name = self
            .document
            .as_ref()
            .map(|d| d.file_name())
            .unwrap_or_else(|| "This document".to_string());
        let title = dialog_title(&file_name);

        let dialog_button =
            |label: &'static str, id: &'static str, choice: DialogChoice, primary: bool| {
                let entity = self.entity.clone();
                div()
                    .id(id)
                    .px_3()
                    .py_1()
                    .rounded_sm()
                    .border_1()
                    .text_sm()
                    .cursor_pointer()
                    .border_color(rgb(if primary { ACCENT } else { CONTROL_BORDER }))
                    .bg(rgb(if primary { ACCENT } else { SURFACE }))
                    .text_color(rgb(if primary { 0xffffff } else { INK }))
                    .when(!primary, |this| this.hover(|style| style.bg(rgb(HOVER_WASH))))
                    .child(label)
                    .on_click(move |_, window, cx| {
                        entity.update(cx, |this, cx| {
                            this.on_dialog_choice(choice, window, cx)
                        })
                    })
                    .into_any_element()
            };

        div()
            .id("close-dialog-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(rgba(BACKDROP))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("close-dialog-panel")
                    .flex()
                    .flex_col()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(HAIRLINE))
                    .bg(rgb(SURFACE))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .id("close-dialog-actions")
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(div().flex_1())
                            .child(dialog_button(
                                DIALOG_CANCEL,
                                "dialog-cancel",
                                DialogChoice::Cancel,
                                false,
                            ))
                            .child(dialog_button(
                                DIALOG_DISCARD,
                                "dialog-discard",
                                DialogChoice::Discard,
                                false,
                            ))
                            .child(dialog_button(
                                DIALOG_SAVE,
                                "dialog-save",
                                DialogChoice::Save,
                                true,
                            )),
                    ),
            )
            .into_any_element()
    }

}
