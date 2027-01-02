use super::*;
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, Styled, Window, div,
    px, rgb,
};

mod colors;
mod toast;

// Keep every `chrome::…` name visible after the move-only split
// (issue #227): `app.rs` re-exports this module with
// `pub(crate) use chrome::*;`, and the headless tests reach the toast
// constants/types through that glob, so both children are glob-
// re-exported here to preserve the exact namespace surface.
pub(crate) use colors::*;
pub(crate) use toast::*;

// ----- Split Edit preview surface (issue #8; design doc §5.3,
// decision #4 option A) -----------------------------------------------
// The preview *typography* (serif body, 68ch measure cap, heading scale
// — mockup `preview-typography-option-a.html`) lives in `markdown_render`
// now that the issue #2 live renderer owns the column and ships the dark
// palette; only the rendered surface's vertical padding stays here.
/// Vertical padding of the rendered surface (mockup `.rendered`: 40px).
pub(crate) const PREVIEW_PADDING_Y: f32 = 40.0;

/// Mode-bar height. Fixed so other layout math can reserve exactly this
/// much chrome above the document column (issue #98: the zoom viewer's
/// body-fit computation reads this constant instead of repeating the
/// literal in `mode_bar`).
pub(crate) const MODE_BAR_H: f32 = 46.0;

/// Issue #113: menu-bar height — the 30px in-window menu row above the
/// mode bar; the File dropdown anchors its panel just below it.
pub(crate) const MENU_BAR_H: f32 = 30.0;

impl SlateApp {
    /// ⌘Q / Ctrl+Q: confirm first when the document is dirty
    /// (decision #12); otherwise quit immediately.
    pub(crate) fn on_quit(&mut self, _: &QuitApp, window: &mut Window, cx: &mut Context<Self>) {
        // Issue #10: fold an open inline block edit into the buffer
        // before the dirty check so the confirmation sees it.
        self.commit_block_edit(window, cx);
        match decide_close(
            CloseIntent::Quit,
            self.document.is_some(),
            self.is_dirty(cx),
        ) {
            CloseDecision::Proceed => {
                // Issue #253 (M1): final flush on a normal quit
                // (ADR-02) — the dirty path flushes via
                // `complete_close` instead.
                self.save_session();
                cx.quit();
            }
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
    pub fn on_native_close_request(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // Issue #10: fold an open inline block edit into the buffer
        // before the dirty check.
        self.commit_block_edit(window, cx);
        if self.document.is_none() || !self.is_dirty(cx) {
            // Issue #253 (M1): the native close proceeds — flush the
            // session before the window goes away (ADR-02).
            self.save_session();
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
            PendingClose::Quit => {
                // Issue #253 (M1): the dialog-driven quit flushes the
                // session too (ADR-02 final flush).
                self.save_session();
                cx.quit();
            }
            // Issue #113: Close File and the workspace switch resolve
            // through the same dialog. Issue #142: the folder switch
            // destroys the document — `switch_folder_now` closes it
            // (folding an open block edit first, like
            // `close_document` does) before the workspace rescans.
            PendingClose::CloseDocument => self.close_document(window, cx),
            PendingClose::SwitchFolder(dir) => self.switch_folder_now(dir, window, cx),
        }
    }

    /// Issue #113: the 30px in-window menu bar — the `File` trigger at
    /// the left edge, above the mode bar. View/Help menus and the macOS
    /// native menu bar are out of scope (issue #113); the row's chrome
    /// reads `ThemeColors` like every other bar, so Light, Dark, and
    /// custom themes all serve it.
    pub(crate) fn menu_bar(&self) -> AnyElement {
        let c = self.theme_colors;
        div()
            .id("menu-bar")
            // Issue #113: test-build probe — the headless tests assert
            // the 30px row and the trigger inside it.
            .debug_selector(|| "menu-bar".to_string())
            .h(px(MENU_BAR_H))
            .flex()
            .flex_row()
            .items_center()
            .px_2()
            .bg(rgb(c.panel_bg))
            .border_b_1()
            .border_color(rgb(c.hairline))
            .text_color(rgb(c.ink))
            .child(self.file_trigger_button())
            .into_any_element()
    }

    /// Issue #113: the `File` trigger — toggles the dropdown overlay
    /// (file_menu.rs). Styled as a quiet menu-bar entry: no border,
    /// hover wash; the wash persists while the menu is open so the
    /// trigger reads as pressed.
    pub(crate) fn file_trigger_button(&self) -> AnyElement {
        let c = self.theme_colors;
        let entity = self.entity.clone();
        let open = self.file_menu_open;
        div()
            .id("file-menu-trigger")
            .debug_selector(|| "file-menu-trigger".to_string())
            .px_2()
            .py(px(2.))
            .rounded_sm()
            .cursor_pointer()
            .text_sm()
            .bg(rgb(if open { c.hover_wash } else { c.panel_bg }))
            .hover(|style| style.bg(rgb(c.hover_wash)))
            .child("File")
            .on_click(move |_, _, cx| entity.update(cx, |this, cx| this.toggle_file_menu(cx)))
            .into_any_element()
    }

    // ----- inline block editing (issue #10) --------------------------------

    /// Segmented mode-switcher bar (decision #1, option C;
    /// `shell-mode-switcher-option-c.html`): 46px bar with a hairline
    /// bottom border; one button per mode, each carrying its keycap; the
    /// active mode filled with the accent. Issue #82 (decision #16,
    /// design §6.1): a balanced three-slot layout keeps the ViewMode
    /// group centered while the Light|Dark variant segment sits on the
    /// right; `variant` is the active theme variant — the same single
    /// source (issue #31) the gutter refresh reads.
    pub(crate) fn mode_bar(&self, variant: crate::theme::VariantKind) -> AnyElement {
        let c = self.theme_colors;
        let buttons: Vec<AnyElement> = ViewMode::ALL
            .iter()
            .map(|mode| self.mode_button(*mode))
            .collect();
        div()
            .id("mode-bar")
            .h(px(MODE_BAR_H))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .px_3()
            .bg(rgb(c.panel_bg))
            .border_b_1()
            .border_color(rgb(c.hairline))
            // Issue #82 (design §6.1): the equal `flex_1` side slots keep
            // the ViewMode group centered regardless of the segment's
            // width.
            // Issue #99: the ☰ explorer toggle sits in the left slot;
            // the equal `flex_1` slots keep the ViewMode group centered.
            .child(
                div()
                    .id("mode-bar-left")
                    .flex()
                    .items_center()
                    .flex_1()
                    .child(self.explorer_toggle_button()),
            )
            .child(
                div()
                    .id("mode-segment-group")
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .children(buttons),
            )
            .child(
                div()
                    .id("mode-bar-right")
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .flex_1()
                    // Issue #91: the theme picker entry point sits in
                    // the right slot, left of the Light|Dark segment —
                    // the segment stays the only variant control.
                    // Issue #100: the ⚙ Settings button closes the
                    // row — [Themes] [Light | Dark] [⚙].
                    // Issue #134: the PDF export entry point joins the
                    // row — [PDF ▾] [Themes] [Light | Dark] [⚙]
                    // (design §5.4, decision #2 option C).
                    .child(self.pdf_button())
                    .child(self.theme_button())
                    .child(self.variant_segment(variant))
                    .child(self.settings_button()),
            )
            .into_any_element()
    }

    /// Issue #91: the "Themes" button — opens the theme picker overlay
    /// (issue #91 item 7). Issue #92 item 4: it toggles — a second
    /// click closes the picker, and closing restores the committed
    /// theme. Styled like the segment's cells so the right slot reads
    /// as one control cluster.
    pub(crate) fn theme_button(&self) -> AnyElement {
        let c = self.theme_colors;
        let entity = self.entity.clone();
        div()
            .id("theme-button")
            .debug_selector(|| "theme-button".to_string())
            .flex()
            .items_center()
            .px_2()
            .py(px(2.))
            .rounded_md()
            .border_1()
            .border_color(rgb(c.control_border))
            .bg(rgb(c.surface))
            .cursor_pointer()
            .text_xs()
            .hover(|style| style.bg(rgb(c.hover_wash)))
            .child("Themes")
            .on_click(move |_, _, cx| {
                entity.update(cx, |this, cx| {
                    if this.theme_menu.is_some() {
                        this.close_theme_menu(cx);
                    } else {
                        this.open_theme_menu(cx);
                    }
                })
            })
            .into_any_element()
    }

    /// Issue #134: the `PDF ▾` button — toggles the PDF export
    /// popover ([`SlateApp::toggle_pdf_menu`], `pdf_menu.rs`). Styled
    /// exactly like [`SlateApp::theme_button`] so the right slot reads
    /// as one control cluster. Without an open document it renders
    /// muted — no cursor, no hover, no click handler (design §5.4's
    /// disabled state; the File ▸ Export PDF… row and ⇧⌘E share it).
    ///
    /// While the popover is open the button carries no click handler
    /// on purpose: the overlay's full-window catcher is the frontmost
    /// hit target at the button's position (the theme picker's
    /// documented issue-#91/#92 quirk, `themes_button_still_opens_picker`),
    /// so a click runs the catcher's close — and a re-attached toggle
    /// would close-then-re-open, leaving the popover stuck. Handler-
    /// less, the second `PDF ▾` click dismisses (design §5.4).
    pub(crate) fn pdf_button(&self) -> AnyElement {
        let c = self.theme_colors;
        let entity = self.entity.clone();
        let has_doc = self.document.is_some();
        let menu_open = self.pdf_menu_open;
        let mut button = div()
            .id("pdf-button")
            .debug_selector(|| "pdf-button".to_string())
            .flex()
            .items_center()
            .px_2()
            .py(px(2.))
            .rounded_md()
            .border_1()
            .border_color(rgb(c.control_border))
            .bg(rgb(c.surface))
            .text_xs()
            .child("PDF ▾");
        if has_doc {
            button = button.cursor_pointer().text_color(rgb(c.ink));
            if !menu_open {
                button =
                    button
                        .hover(|style| style.bg(rgb(c.hover_wash)))
                        .on_click(move |_, _, cx| {
                            entity.update(cx, |this, cx| this.toggle_pdf_menu(cx));
                        });
            }
        } else {
            button = button.text_color(rgb(c.muted));
        }
        button.into_any_element()
    }

    /// Issue #99: the ☰ explorer toggle — hides and shows the explorer
    /// (Ctrl/Cmd+B dispatches the same action). Styled like the Themes
    /// button so the chrome's two entry points read as one family.
    pub(crate) fn explorer_toggle_button(&self) -> AnyElement {
        let c = self.theme_colors;
        let entity = self.entity.clone();
        div()
            .id("explorer-toggle")
            // Issue #99: test-build probe — the headless tests click
            // the button's centre and assert the pane's bounds.
            .debug_selector(|| "explorer-toggle".to_string())
            .flex()
            .items_center()
            .px_2()
            .py(px(2.))
            .rounded_md()
            .border_1()
            .border_color(rgb(c.control_border))
            .bg(rgb(c.surface))
            .cursor_pointer()
            .text_xs()
            .hover(|style| style.bg(rgb(c.hover_wash)))
            .child("☰")
            .on_click(move |_, _, cx| entity.update(cx, |this, cx| this.toggle_explorer(cx)))
            .into_any_element()
    }

    /// Issue #100 item 1: the `⚙` button — opens and closes the
    /// right-side Settings panel. Styled exactly like `theme_button`
    /// so the right slot reads as one control cluster; the top-bar
    /// order stays [Themes] [Light | Dark] [⚙].
    pub(crate) fn settings_button(&self) -> AnyElement {
        let c = self.theme_colors;
        let entity = self.entity.clone();
        div()
            .id("settings-button")
            .debug_selector(|| "settings-button".to_string())
            .flex()
            .items_center()
            .px_2()
            .py(px(2.))
            .rounded_md()
            .border_1()
            .border_color(rgb(c.control_border))
            .bg(rgb(c.surface))
            .cursor_pointer()
            .text_xs()
            .hover(|style| style.bg(rgb(c.hover_wash)))
            .child("⚙")
            .on_click(move |_, _, cx| entity.update(cx, |this, cx| this.toggle_settings(cx)))
            .into_any_element()
    }

    /// The Light|Dark variant segment (issue #82; decision #16, design
    /// §6.1): two joined cells inside one bordered pill — a variant
    /// control, visually distinct from the separated, keycap-carrying
    /// ViewMode buttons. The active cell takes the accent fill; the
    /// segment never disables itself (§6.2: a theme without `[dark]`
    /// renders the built-in dark values, decision #12).
    pub(crate) fn variant_segment(&self, active: crate::theme::VariantKind) -> AnyElement {
        let c = self.theme_colors;
        let entity = self.entity.clone();
        let cell = |kind: crate::theme::VariantKind| {
            // One entity handle per cell: the `on_click` closure below is
            // `move`, so the cell closure clones rather than consumes its
            // capture (it stays callable for both cells).
            let entity = entity.clone();
            let on = kind == active;
            div()
                .id(format!("variant-cell-{}", kind.as_str()))
                .debug_selector(move || match kind {
                    crate::theme::VariantKind::Light => "variant-cell-light".to_string(),
                    crate::theme::VariantKind::Dark => "variant-cell-dark".to_string(),
                })
                .flex()
                .items_center()
                .justify_center()
                .px_2()
                .py(px(2.))
                .cursor_pointer()
                .text_xs()
                .text_color(rgb(if on { 0xffffff } else { c.ink }))
                .bg(rgb(if on { c.accent } else { c.surface }))
                .when(!on, |this| this.hover(|style| style.bg(rgb(c.hover_wash))))
                .child(match kind {
                    crate::theme::VariantKind::Light => "Light",
                    crate::theme::VariantKind::Dark => "Dark",
                })
                .on_click(move |_, _, cx| entity.update(cx, |this, cx| this.set_variant(kind, cx)))
        };
        div()
            .id("variant-segment")
            .flex()
            .flex_row()
            .items_center()
            .rounded_md()
            .border_1()
            .border_color(rgb(c.control_border))
            .bg(rgb(c.surface))
            .overflow_hidden()
            .child(cell(crate::theme::VariantKind::Light))
            .child(cell(crate::theme::VariantKind::Dark))
            .into_any_element()
    }

    /// One segmented button: label + keycap chip, accent fill when
    /// active (mockup `.seg div` / `.seg div.on`).
    pub(crate) fn mode_button(&self, mode: ViewMode) -> AnyElement {
        let c = self.theme_colors;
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
            .border_color(rgb(if active { c.accent } else { c.control_border }))
            .bg(rgb(if active { c.accent } else { c.surface }))
            // Issue #80 item 4: white text on the accent fill stays
            // white — the built-in chrome accent is `#2563eb` in both
            // variants (design doc §4.1).
            .text_color(rgb(if active { 0xffffff } else { c.ink }))
            .when(!active, |this| {
                this.hover(|style| style.bg(rgb(c.hover_wash)))
            })
            .child(div().child(mode.label()))
            .child(self.keycap(mode.keycap(), active))
            .on_click(move |_, window, cx| {
                entity.update(cx, |this, cx| this.set_mode(mode, window, cx))
            })
            .into_any_element()
    }

    /// Keycap chip (mockup `.seg kbd` / `.seg div.on kbd`): small
    /// bordered box with per-state colors. Shared with the document
    /// empty state (inline ⌘N).
    pub(crate) fn keycap(&self, label: &'static str, active: bool) -> AnyElement {
        let c = self.theme_colors;
        div()
            .id(format!("keycap-{label}"))
            .px_1()
            .rounded_sm()
            .border_1()
            .text_xs()
            .flex_shrink_0()
            .border_color(rgb(if active {
                c.active_keycap_border
            } else {
                c.control_border
            }))
            .bg(rgb(if active {
                c.active_keycap_bg
            } else {
                c.keycap_bg
            }))
            .text_color(rgb(if active {
                c.active_keycap_fg
            } else {
                c.keycap_fg
            }))
            .child(label)
            .into_any_element()
    }

    /// 38px bar: bold filename + 8px amber dirty dot — nothing else
    /// (`doc-top-bar-option-b`; decision #3: no save-state text, no save
    /// button; saving is ⌘S).
    pub(crate) fn doc_bar(&self, dirty: bool) -> AnyElement {
        let c = self.theme_colors;
        let content: AnyElement = match &self.document {
            None => div()
                .id("docbar-empty")
                .text_color(rgb(c.muted))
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
                            // Issue #116: test-build probe — the dirty
                            // dot is the visual contract that the
                            // buffer differs from disk (the same
                            // probe pattern `toast-notice` and the
                            // explorer rows use, issue #99).
                            .debug_selector(|| "docbar-dirty-dot".to_string())
                            .size(px(8.))
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(rgb(DIRTY_AMBER)),
                    );
                }
                // Issue #193 (keybindings M3, DESIGN D9): the vim mode
                // chip sits next to the filename/dirty dot and shows
                // only while the modal vim mode is live (the Vim
                // preset + document open + editor focused + no
                // overlay) — `vim_mode::sync` recomputes it every
                // frame.
                if let Some(label) = vim_mode::chip_mode() {
                    bar = bar.child(
                        div()
                            .id("vim-mode-chip")
                            .debug_selector(|| "vim-mode-chip".to_string())
                            .flex_shrink_0()
                            .px(px(4.))
                            .rounded_sm()
                            .border_1()
                            .border_color(rgb(c.hairline))
                            .text_color(rgb(c.muted))
                            .child(label),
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
            .text_color(rgb(c.ink))
            .bg(rgb(c.surface))
            .border_b_1()
            .border_color(rgb(c.hairline))
            .child(content)
            .into_any_element()
    }

    /// Quiet document-pane empty state (`empty-state-option-b`): muted
    /// hints with an inline keycap; no card, illustration, or button.
    pub(crate) fn doc_empty_state(&self) -> AnyElement {
        let c = self.theme_colors;
        div()
            .id("doc-empty-state")
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .px_4()
            .py_6()
            .text_color(rgb(c.muted))
            .text_sm()
            .child(
                div()
                    .id("doc-empty-line1")
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_1()
                    .child(DOC_EMPTY_PREFIX)
                    .child(self.keycap(DOC_EMPTY_KEYCAP, false))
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
        let c = self.theme_colors;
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
                    .border_color(rgb(if primary { c.accent } else { c.control_border }))
                    .bg(rgb(if primary { c.accent } else { c.surface }))
                    // Issue #80 item 4: the primary button's white text
                    // on the accent fill stays white.
                    .text_color(rgb(if primary { 0xffffff } else { c.ink }))
                    .when(!primary, |this| {
                        this.hover(|style| style.bg(rgb(c.hover_wash)))
                    })
                    .child(label)
                    .on_click(move |_, window, cx| {
                        entity.update(cx, |this, cx| this.on_dialog_choice(choice, window, cx))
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
                    // Issue #125: the test-build probe — the undo
                    // safe-routing test asserts the dialog paints.
                    .debug_selector(|| "close-dialog-panel".to_string())
                    .flex()
                    .flex_col()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(c.hairline))
                    .bg(rgb(c.surface))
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

    /// Issue #125: the folder-delete confirm modal (design §5.3,
    /// decision #4) — the same backdrop/panel anatomy as
    /// [`Self::close_dialog`] with the chosen mockup's copy
    /// (`ctx-delete-option-c.html` `.dialog`): the title names the
    /// folder, the body reports the recursive visible-file count and
    /// that confirming has no undo, and the buttons are a neutral
    /// `Cancel` plus the red danger `Delete` ([`DANGER_RED`]). Escape
    /// dismisses it without deleting (`on_cancel_menu` routes to
    /// [`SlateApp::cancel_folder_delete`]); the confirm button runs
    /// [`SlateApp::confirm_folder_delete`].
    pub(crate) fn folder_delete_dialog(&self) -> AnyElement {
        let c = self.theme_colors;
        let Some(prompt) = self.pending_folder_delete.as_ref() else {
            // The render gate only builds this when the prompt is set;
            // the empty fallback keeps the renderer total.
            return div().into_any_element();
        };
        let title = format!("Delete folder \"{}\"?", prompt.name);
        let body = format!(
            "Removes the folder and its {} files (no Undo after confirm).",
            prompt.file_count
        );

        let dialog_button = |label: &'static str, id: &'static str, confirm: bool| {
            let entity = self.entity.clone();
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .px_3()
                .py_1()
                .rounded_sm()
                .border_1()
                .text_sm()
                .cursor_pointer()
                .border_color(rgb(if confirm {
                    DANGER_RED
                } else {
                    c.control_border
                }))
                .bg(rgb(if confirm { DANGER_RED } else { c.surface }))
                // The danger button's white text on the red fill stays
                // white (the issue #80 item 4 rule for filled buttons).
                .text_color(rgb(if confirm { 0xffffff } else { c.ink }))
                .when(!confirm, |this| {
                    this.hover(|style| style.bg(rgb(c.hover_wash)))
                })
                .child(label)
                .on_click(move |_, window, cx| {
                    entity.update(cx, |this, cx| {
                        if confirm {
                            this.confirm_folder_delete(window, cx)
                        } else {
                            this.cancel_folder_delete(cx)
                        }
                    })
                })
                .into_any_element()
        };

        div()
            .id("folder-delete-backdrop")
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
                    .id("folder-delete-panel")
                    .debug_selector(|| "folder-delete-panel".to_string())
                    .flex()
                    .flex_col()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(c.hairline))
                    .bg(rgb(c.surface))
                    .child(
                        div()
                            .id("folder-delete-title")
                            .debug_selector(|| "folder-delete-title".to_string())
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .id("folder-delete-body")
                            .debug_selector(|| "folder-delete-body".to_string())
                            .text_sm()
                            .text_color(rgb(c.muted))
                            .child(body),
                    )
                    .child(
                        div()
                            .id("folder-delete-actions")
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(div().flex_1())
                            .child(dialog_button("Cancel", "folder-delete-cancel", false))
                            .child(dialog_button("Delete", "folder-delete-confirm", true)),
                    ),
            )
            .into_any_element()
    }
}
