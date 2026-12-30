use super::*;
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, Styled, Window, div,
    px, rgb,
};

// ----- chrome colors (issue #80; design doc §3.3, §4.1, §6) ----------------
//
// The themed chrome colors are no longer light-only constants: every
// render path reads them from [`ThemeColors`], resolved from the active
// theme variant each frame. `DIRTY_AMBER` and `BACKDROP` stay built-in
// (issue #80: like `BACKDROP`, the amber dot is not one of the 13 themed
// keys); their values live in the design doc §6.
/// Dirty-state amber dot (design doc §6; mockups `.dot`).
pub(crate) const DIRTY_AMBER: u32 = 0xf59e0b;

/// Dialog backdrop: black at 40% (`rgba` takes 0xRRGGBBAA).
pub(crate) const BACKDROP: u32 = 0x00000066;

/// Issue #125: the red danger fill of the folder-delete confirm's
/// `Delete` button (mockup `ctx-delete-option-c.html`
/// `.dialog button.danger`: `#dc2626` fill and border, white text).
/// Like [`DIRTY_AMBER`]/[`BACKDROP`] this stays a literal constant —
/// the danger red is not one of the 13 themed chrome keys (design §6).
pub(crate) const DANGER_RED: u32 = 0xdc2626;

/// The 13 themed chrome colors of the resolved active variant (issue
/// #80) — one field per [`CHROME`](crate::theme::Chrome) key, in the
/// same order. Constructed per render frame from
/// [`crate::theme::active_theme`] + [`crate::theme::Theme::resolve`];
/// the former light-only `chrome.rs` constants are deleted, and the
/// built-in light values they carried are pinned by the `theme.rs`
/// unit tests.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ThemeColors {
    /// Blue accent: active mode fill, links, focus (design doc §6).
    pub accent: u32,
    /// Keycap inside the active mode button (mockup `.seg div.on kbd`).
    pub active_keycap_bg: u32,
    pub active_keycap_fg: u32,
    pub active_keycap_border: u32,
    /// Mode-bar / explorer background (mockups `#fafafa` in light).
    pub panel_bg: u32,
    /// Hairline borders: bars and panes.
    pub hairline: u32,
    /// Mode-button / keycap borders.
    pub control_border: u32,
    /// Surfaces: document pane, buttons, dialog panel.
    pub surface: u32,
    /// Mode-button and bar text.
    pub ink: u32,
    /// Subtle hover wash for buttons and rows.
    pub hover_wash: u32,
    /// Inactive keycap fill (mockup `.seg kbd`); also the zoom viewer's
    /// modal bar, which the mockup gives the same `#f9fafb` (issue
    /// #80: `ZOOM_BAR_BG` is gone — the bar reads `keycap_bg`).
    pub keycap_bg: u32,
    pub keycap_fg: u32,
    /// Muted text: empty states, placeholders, "— no document —".
    pub muted: u32,
}

/// The theme variant the render paths serve (issue #80): one source —
/// the gpui-component theme mode, the same source the explorer open-row
/// tint and the render palette already read (issue #31, design decision
/// #15).
pub(crate) fn active_variant(cx: &App) -> crate::theme::VariantKind {
    if gpui_component::Theme::global(cx).mode.is_dark() {
        crate::theme::VariantKind::Dark
    } else {
        crate::theme::VariantKind::Light
    }
}

impl ThemeColors {
    /// The chrome colors for the currently active variant, resolved from
    /// the theme serving it (issue #80).
    ///
    /// Render paths call this every frame. A variant switch must go
    /// through [`gpui_component::Theme::change`] (or `Theme::update`),
    /// which refreshes every window: gpui then bypasses the cached
    /// `PreviewView` subtree (`window.refreshing`, gpui 0.3.0
    /// `src/view.rs:550`) and re-renders it with the new colors — a
    /// plain `SlateApp` `cx.notify()` does *not* repaint the cached
    /// preview (issue #80; #82 wires the mode-bar segment through this
    /// path).
    pub(crate) fn active(cx: &App) -> Self {
        let kind = active_variant(cx);
        Self::from_resolved(&crate::theme::active_theme(kind).resolve(kind))
    }

    /// Maps a resolved theme's chrome block to `0xRRGGBB` values.
    /// [`Theme::resolve`](crate::theme::Theme::resolve) populates every
    /// key; an entry that still fails to parse — only reachable for a
    /// theme resolved without [`validate`](crate::theme::validate) —
    /// falls back to the built-in value for the variant (the final
    /// `unwrap_or` is unreachable: built-ins are pinned valid by the
    /// `theme.rs` tests), so render paths never see `None` and never
    /// panic.
    pub(crate) fn from_resolved(resolved: &crate::theme::Resolved) -> Self {
        let builtin = crate::theme::builtin_for(resolved.kind).resolve(resolved.kind);
        let (user, base) = (&resolved.chrome, &builtin.chrome);
        let hex = |value: &Option<String>, fallback: &Option<String>| {
            value
                .as_deref()
                .and_then(crate::theme::parse_hex_color)
                .or_else(|| fallback.as_deref().and_then(crate::theme::parse_hex_color))
                .unwrap_or(0)
        };
        Self {
            accent: hex(&user.accent, &base.accent),
            active_keycap_bg: hex(&user.active_keycap_bg, &base.active_keycap_bg),
            active_keycap_fg: hex(&user.active_keycap_fg, &base.active_keycap_fg),
            active_keycap_border: hex(&user.active_keycap_border, &base.active_keycap_border),
            panel_bg: hex(&user.panel_bg, &base.panel_bg),
            hairline: hex(&user.hairline, &base.hairline),
            control_border: hex(&user.control_border, &base.control_border),
            surface: hex(&user.surface, &base.surface),
            ink: hex(&user.ink, &base.ink),
            hover_wash: hex(&user.hover_wash, &base.hover_wash),
            keycap_bg: hex(&user.keycap_bg, &base.keycap_bg),
            keycap_fg: hex(&user.keycap_fg, &base.keycap_fg),
            muted: hex(&user.muted, &base.muted),
        }
    }
}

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
    pub fn on_native_close_request(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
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

// ----- shared bottom-right toast (issues #114, #125) ---------------------
//
// One reusable transient notice for the whole shell: `show_toast` sets
// the message and arms an auto-dismiss timer; `toast_notice` renders it
// as a small themed panel pinned bottom-right, painted above every
// other child. Issues #115/#116 (drag-and-drop feedback) reuse the same
// state and renderer through `show_toast`. Issue #125 extends the same
// state with an optional `Undo` action (`show_undo_toast`): the delete
// flow's 5s dark toast per design §5.3 — one toast system, two styles.

/// How long a plain toast stays on screen before its auto-dismiss timer
/// clears it. A replacement toast restarts the window.
pub(crate) const TOAST_DISMISS: Duration = Duration::from_secs(3);

/// Issue #125: how long the delete-undo toast stays on screen (design
/// §5.3, decision #4) — the longer 5s window is the undo affordance;
/// past it the in-app buffer clears and the OS trash is the only
/// recovery path.
pub(crate) const TOAST_UNDO_DISMISS: Duration = Duration::from_secs(5);

/// The toast copy for clicking a non-Markdown file row (issue #114):
/// the editor opens Markdown only, so the click explains instead.
pub(crate) const TOAST_NOT_MARKDOWN: &str = "Markdown-only editor";

/// Issue #123: the toast for committing an inline rename onto a name
/// a sibling already holds — the input stays open for correction (the
/// design §5.1 adopted default; no overwrite, no auto-rename).
pub(crate) const TOAST_NAME_EXISTS: &str = "name already exists";

/// Issue #125: the delete-undo toast's dark palette, lifted verbatim
/// from the chosen mockup `ctx-delete-option-c.html` (`.toast` /
/// `.toast .undo`): `#1f2937` fill, white text, `#93c5fd` Undo link.
/// These stay literal constants like [`DIRTY_AMBER`]/[`BACKDROP`] —
/// the undo toast is not one of the 13 themed chrome keys (design §6).
pub(crate) const TOAST_UNDO_BG: u32 = 0x1f2937;
pub(crate) const TOAST_UNDO_FG: u32 = 0xffffff;
pub(crate) const TOAST_UNDO_LINK: u32 = 0x93c5fd;

/// Issue #135: the PDF export toasts' status-mark colors — the
/// mockup `pdf-export-option-c.html` `.ok{color:#34d399}` success
/// green and the error red. Literal constants like the undo palette
/// above: the toast marks are not one of the 13 themed chrome keys
/// (design §6).
pub(crate) const TOAST_OK_GREEN: u32 = 0x34d399;
pub(crate) const TOAST_ERR_RED: u32 = 0xf87171;

/// Issue #135: the optional status mark that prefixes a toast message
/// — the mockup's colored `✓`/`!` glyph. The glyph renders as its own
/// child so the message stays verbatim for the [`ToastNotice`] Deref
/// assertions (issues #114–#123 tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToastMark {
    Success,
    Error,
}

impl ToastMark {
    pub(crate) fn glyph(self) -> &'static str {
        match self {
            Self::Success => "\u{2713}",
            Self::Error => "!",
        }
    }
    pub(crate) fn color(self) -> u32 {
        match self {
            Self::Success => TOAST_OK_GREEN,
            Self::Error => TOAST_ERR_RED,
        }
    }
}

/// Issue #125: the optional action link of the shared toast. Issue
/// #135 extends it with the PDF export's `Show in folder` reveal and
/// the persistent error toast's `Dismiss`; the enum keeps the door
/// open without re-shaping the toast state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ToastAction {
    /// Restore the last trashed file from the in-app buffer
    /// (design §5.3, decision #4).
    Undo,
    /// Issue #135: reveal an exported file in the OS file manager
    /// (the mockup's `Show in folder` link), then dismiss the toast.
    ShowInFolder(std::path::PathBuf),
    /// Issue #135: dismiss the notice by hand — the persistent error
    /// toast's only exit.
    Dismiss,
}

/// Issue #125: the shared toast's content — the message plus the
/// optional action. `action: None` is the plain notice (themed colors,
/// [`TOAST_DISMISS`]); `Some(Undo)` is the dark delete-undo toast
/// (mockup `ctx-delete-option-c.html`, [`TOAST_UNDO_DISMISS`]).
#[derive(Clone)]
pub(crate) struct ToastNotice {
    pub message: String,
    pub action: Option<ToastAction>,
    /// Issue #135: the optional colored status mark; `None` keeps the
    /// pre-#135 look (plain notice or the undo toast).
    pub mark: Option<ToastMark>,
}

/// Issue #125: the toast derefs to its visible message. The toast
/// state grew an optional action, and this keeps every existing
/// `toast.as_deref()` assertion (issues #114–#123 tests) and copy
/// comparison working against the message verbatim.
impl std::ops::Deref for ToastNotice {
    type Target = str;
    fn deref(&self) -> &str {
        &self.message
    }
}

impl SlateApp {
    /// Issue #114: show the shared toast with `message` bottom-right,
    /// auto-dismissed after [`TOAST_DISMISS`]. Calling this while a
    /// toast is visible replaces the message and restarts the window —
    /// assigning the new task drops (and thereby cancels) the previous
    /// wake, the same one-pending-task pattern `PreviewView::stamp_edit`
    /// uses for the preview debounce (issue #71). Issue #125: a plain
    /// toast also drops an unreachable undo buffer — the replaced undo
    /// toast's restore window is gone, and the OS trash is the only
    /// recovery path (decisions #4/#6).
    pub(crate) fn show_toast(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.delete_undo = None;
        self.set_toast(
            ToastNotice {
                message: message.into(),
                action: None,
                mark: None,
            },
            Some(TOAST_DISMISS),
            cx,
        );
    }

    /// Issue #125: show the delete-undo toast (design §5.3, decision
    /// #4) — dark styled with a clickable `Undo` action and the longer
    /// [`TOAST_UNDO_DISMISS`] window. `undo` becomes the in-app restore
    /// buffer ([`Self::delete_undo`]) until the action consumes it, the
    /// timer expires, or a replacement toast drops it.
    pub(crate) fn show_undo_toast(
        &mut self,
        message: impl Into<String>,
        undo: DeleteUndo,
        cx: &mut Context<Self>,
    ) {
        self.delete_undo = Some(undo);
        self.set_toast(
            ToastNotice {
                message: message.into(),
                action: Some(ToastAction::Undo),
                mark: None,
            },
            Some(TOAST_UNDO_DISMISS),
            cx,
        );
    }

    /// Issue #135: the PDF export success toast (mockup
    /// `pdf-export-option-c.html`): the dark pill with the green `✓`
    /// mark, the `Exported <name> (<N> pages)` message, a
    /// `Show in folder` reveal action, and the 5s
    /// [`TOAST_UNDO_DISMISS`] window.
    pub(crate) fn show_pdf_exported_toast(
        &mut self,
        path: &std::path::Path,
        pages: usize,
        cx: &mut Context<Self>,
    ) {
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let plural = if pages == 1 { "page" } else { "pages" };
        self.delete_undo = None;
        self.set_toast(
            ToastNotice {
                message: format!("Exported {file_name} ({pages} {plural})"),
                action: Some(ToastAction::ShowInFolder(path.to_path_buf())),
                mark: Some(ToastMark::Success),
            },
            Some(TOAST_UNDO_DISMISS),
            cx,
        );
    }

    /// Issue #135: the PDF export failure toast — the dark pill with
    /// the red `!` mark and a `Dismiss` action. It stays until
    /// dismissed: an export failure deserves more than a 3s glance,
    /// and the reason may name a diagram the user wants to fix.
    pub(crate) fn show_pdf_error_toast(&mut self, reason: &str, cx: &mut Context<Self>) {
        self.delete_undo = None;
        self.set_toast(
            ToastNotice {
                message: format!("PDF export failed: {reason}"),
                action: Some(ToastAction::Dismiss),
                mark: Some(ToastMark::Error),
            },
            None,
            cx,
        );
    }

    /// Issue #135: clear the toast and its pending dismiss wake right
    /// away — the `Show in folder` and `Dismiss` actions end here.
    pub(crate) fn dismiss_toast(&mut self, cx: &mut Context<Self>) {
        self.toast = None;
        self.toast_task = None;
        self.delete_undo = None;
        cx.notify();
    }

    /// The shared toast engine behind [`Self::show_toast`] and
    /// [`Self::show_undo_toast`]: install `notice`, arm the dismiss
    /// wake, and notify. The wake clears the toast *and* the undo
    /// buffer — expiry ends the restore window (issue #125).
    fn set_toast(
        &mut self,
        notice: ToastNotice,
        dismiss: Option<Duration>,
        cx: &mut Context<Self>,
    ) {
        self.toast = Some(notice);
        // Issue #135: `None` installs a persistent toast — no wake is
        // armed, so only the `Dismiss` action (or a replacement) ends
        // it. The wake clears the toast *and* the undo buffer —
        // expiry ends the restore window (issue #125).
        self.toast_task = dismiss.map(|dismiss| {
            cx.spawn(async move |weak, cx| {
                cx.background_executor().timer(dismiss).await;
                cx.update(|cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.toast = None;
                        this.delete_undo = None;
                        cx.notify();
                    });
                });
            })
        });
        cx.notify();
    }

    /// The toast overlay: a small themed panel pinned bottom-right
    /// (16px margins), styled from [`ThemeColors`] like the rest of the
    /// chrome. The plain variant deliberately has no click handler and
    /// no `occlude` — the notice informs; it must not swallow clicks
    /// meant for the content under it. Issue #125's undo variant adds
    /// the dark mockup palette and one clickable `Undo` link (the only
    /// click target); the panel itself still swallows nothing else.
    pub(crate) fn toast_notice(&self) -> AnyElement {
        let c = self.theme_colors;
        let message = self
            .toast
            .as_ref()
            .map(|notice| notice.message.clone())
            .unwrap_or_default();
        // Issue #135: a mark or any action renders the dark pill
        // (the undo toast's look); `mark: None, action: None` keeps
        // the plain themed notice.
        let mark = self.toast.as_ref().and_then(|notice| notice.mark);
        let action = self.toast.as_ref().and_then(|notice| notice.action.clone());
        let dark = mark.is_some() || action.is_some();
        let mut panel = div()
            .id("toast-notice")
            .debug_selector(|| "toast-notice".to_string())
            .absolute()
            .bottom(px(16.))
            .right(px(16.))
            .max_w(px(420.))
            .px_3()
            .py_2()
            .rounded_sm()
            .text_sm();
        if dark {
            // Issue #125: the dark delete-undo toast (mockup
            // `ctx-delete-option-c.html` `.toast`) — `#1f2937` fill,
            // white text, no border; the message and the `Undo` link
            // sit in one centered row with the mockup's gap. Issue
            // #135: the same pill carries the PDF export toasts'
            // colored status mark and their action links.
            panel = panel
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .bg(rgb(TOAST_UNDO_BG))
                .text_color(rgb(TOAST_UNDO_FG));
            if let Some(mark) = mark {
                panel = panel.child(div().text_color(rgb(mark.color())).child(mark.glyph()));
            }
            panel = panel.child(message);
            if let Some(action) = action {
                let (label, probe_id) = match action {
                    ToastAction::Undo => ("Undo", "toast-undo"),
                    ToastAction::ShowInFolder(_) => ("Show in folder", "toast-show-in-folder"),
                    ToastAction::Dismiss => ("Dismiss", "toast-dismiss"),
                };
                let link_entity = self.entity.clone();
                let probe_id = probe_id.to_string();
                let probe_id_selector = probe_id.clone();
                panel = panel.child(
                    div()
                        .id(probe_id)
                        .debug_selector(move || probe_id_selector.clone())
                        .text_color(rgb(TOAST_UNDO_LINK))
                        .font_weight(FontWeight::SEMIBOLD)
                        .cursor_pointer()
                        .child(label)
                        .on_click(move |_, window, cx| {
                            let _ = link_entity.update(cx, |this, cx| match action.clone() {
                                ToastAction::Undo => this.undo_delete(window, cx),
                                ToastAction::ShowInFolder(path) => {
                                    this.reveal_in_file_manager(&path);
                                    this.dismiss_toast(cx);
                                }
                                ToastAction::Dismiss => this.dismiss_toast(cx),
                            });
                        }),
                );
            }
        } else {
            panel = panel
                .border_1()
                .border_color(rgb(c.hairline))
                .bg(rgb(c.surface))
                .text_color(rgb(c.ink))
                .child(message);
        }
        panel.into_any_element()
    }
}
