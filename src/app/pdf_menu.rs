//! Issue #134: the PDF export popover — the `PDF ▾` mode-bar button's
//! anchored options panel (design `render-theming-pdf` §5.4, decision
//! #2 option C, mockup `designs/render-theming-pdf/mockups/
//! pdf-export-option-c.html`).
//!
//! It follows the File dropdown / theme picker pattern: a transparent
//! full-window click catcher (outside click dismisses), an occluded
//! panel (the issue-#91 review's G1 hitbox — clicks inside never reach
//! the catcher, so option chips keep the popover open), Escape
//! dismisses via the `CancelMenu` binding (`on_cancel_menu` in
//! `app.rs`), and the `PDF ▾` button toggles it. Opening closes the
//! File/Theme/Folder menus, and those openers close this popover
//! (`open_file_menu`, `open_theme_menu`, `open_context_menu`) — the
//! menus are mutually exclusive.
//!
//! The `Save PDF…` button routes through [`SlateApp::on_export_pdf`],
//! which opens the save dialog and hands the picked path to the
//! issue-#135 offline export engine ([`crate::pdf_export`] via
//! [`SlateApp::prompt_export_pdf`]): the in-flight `Exporting…` state
//! covers the dialog, the worker runs off the UI thread, and the
//! result lands as the success/error toast.
//! All option state is pure ([`crate::pdf_options::PdfOptions`]) and
//! persists best-effort to `<config>/ui-state.toml` next to the
//! reading width — the `set_reading_width` contract.

use super::*;
use gpui::{
    AnyElement, App, FontWeight, InteractiveElement, IntoElement, ParentElement, Styled, Window,
    div, px, rgb,
};

use crate::pdf_options::{PaperSize, PdfMargins, PdfOptions, PdfTheme, ellipsize};

/// Popover panel width (design §5.4: `width: 276px`).
const PDF_MENU_W: f32 = 276.0;
/// Popover panel padding (design §5.4: 12px — gpui's `p_3` unit; the
/// render path uses `p_3()`, and the constant pins the documented
/// value for the anchor test below). Test-only: the bin build would
/// otherwise flag it as dead code.
#[cfg(test)]
const PDF_MENU_PAD: f32 = 12.0;
/// The header's filename truncation: characters before the ellipsis
/// (design §5.4: "truncated with ellipsis").
const PDF_MENU_FILE_MAX_CHARS: usize = 28;
/// Popover anchor. Design §5.4 places it "below the mode bar,
/// aligned under the button's right edge"; the mockup's `.pop` sits
/// at `top: 42px; right: 188px` inside its 46px mode bar. The app's
/// menu bar is [`MENU_BAR_H`] (30px), so the mockup's top maps to
/// `MENU_BAR_H + 42`; the right offset is derived from the mode bar's
/// right slot — 12px bar padding + the [⚙][Light|Dark][Themes]
/// controls' estimated widths at `text_xs` metrics + the 8px
/// (`gap_2`) gaps — placing the popover's right edge under the
/// `PDF ▾` button's right edge.
const PDF_MENU_TOP: f32 = MENU_BAR_H + 42.0;
const PDF_MENU_RIGHT: f32 = 216.0;

impl SlateApp {
    /// Issue #134: open the popover. The other menus close first —
    /// the File dropdown's explicit-close contract
    /// ([`SlateApp::open_file_menu`]) and the theme picker's, kept
    /// correct for direct handler calls the same way.
    pub(crate) fn open_pdf_menu(&mut self, cx: &mut Context<Self>) {
        self.close_context_menu(cx);
        self.close_theme_menu(cx);
        self.close_file_menu(cx);
        self.pdf_menu_open = true;
        cx.notify();
    }

    /// Issue #134: close the popover — catcher click, Escape, or the
    /// `PDF ▾` button again.
    pub(crate) fn close_pdf_menu(&mut self, cx: &mut Context<Self>) {
        if self.pdf_menu_open {
            self.pdf_menu_open = false;
            cx.notify();
        }
    }

    /// Issue #134: the `PDF ▾` button and the ⇧⌘E / Ctrl+Shift+E
    /// action share the toggle contract (issue #92 item 4: a second
    /// invocation closes).
    pub(crate) fn toggle_pdf_menu(&mut self, cx: &mut Context<Self>) {
        if self.pdf_menu_open {
            self.close_pdf_menu(cx);
        } else {
            self.open_pdf_menu(cx);
        }
    }

    /// Issue #134: ⇧⌘E / Ctrl+Shift+E — toggles the popover (design
    /// §5.4: the shortcut focuses/toggles it). A missing document is
    /// a no-op: the mode-bar button and the File ▸ Export PDF… row
    /// render disabled then as well.
    pub(crate) fn on_export_pdf_action(
        &mut self,
        _: &ExportPdf,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.document.is_none() {
            return;
        }
        self.toggle_pdf_menu(cx);
    }

    /// Issue #134: an option change stores the new options and
    /// persists them best-effort to `<config>/ui-state.toml` next to
    /// the reading width — a failed save never blocks the change (the
    /// [`SlateApp::set_reading_width`] contract). A no-op when the
    /// options did not change.
    pub(crate) fn set_pdf_options(&mut self, options: PdfOptions, cx: &mut Context<Self>) {
        if options == self.pdf_options {
            return;
        }
        self.pdf_options = options;
        if let Some(dir) = recent::config_dir() {
            let state = ui_state::UiState {
                reading_width: self.reading_width,
                pdf: options,
                // Issue #170: the remote-images setting rides along —
                // `save` writes the whole state file.
                remote_images: self.remote_images,
            };
            let _ = state.save(&dir);
        }
        cx.notify();
    }

    /// Issue #134 seam, wired by issue #135: open the save dialog
    /// (`<stem>.pdf` beside the document), then run the offline export
    /// on a background task. The in-flight state rises with the dialog
    /// so `Save PDF…` renders `Exporting…` (disabled) while it waits;
    /// a cancelled dialog resets it silently and the worker's landing
    /// raises the success/error toast (`pdf_flow.rs`). Missing
    /// document or an export already in flight: no-op.
    pub(crate) fn on_export_pdf(&mut self, cx: &mut Context<Self>) {
        if self.document.is_none() || self.pdf_exporting {
            return;
        }
        self.prompt_export_pdf(cx);
    }

    /// Issue #134: the popover overlay — a transparent full-window
    /// click catcher (outside click dismisses; the File dropdown's
    /// pattern) plus the occluded anchored panel. The panel occludes
    /// so clicks on its chips and button never reach the catcher
    /// (the theme picker's G1 hitbox fix, issue #91 review). Escape
    /// closes via `CancelMenu`.
    pub(crate) fn pdf_menu_overlay(&self) -> AnyElement {
        if !self.pdf_menu_open {
            return div().id("pdf-menu-closed").into_any_element();
        }
        let c = self.theme_colors;
        let catcher_entity = self.entity.clone();
        let options = self.pdf_options;
        let exporting = self.pdf_exporting;
        let file_name = self
            .document
            .as_ref()
            .map(|document| ellipsize(&document.file_name(), PDF_MENU_FILE_MAX_CHARS))
            .unwrap_or_default();

        let mut panel = div()
            .id("pdf-menu-panel")
            .debug_selector(|| "pdf-menu-panel".to_string())
            .occlude()
            .absolute()
            .top(px(PDF_MENU_TOP))
            .right(px(PDF_MENU_RIGHT))
            .w(px(PDF_MENU_W))
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(rgb(c.control_border))
            .bg(rgb(c.surface))
            .text_color(rgb(c.ink));

        // 1. Header — bold "Export PDF" (design §5.4) beside the
        //    muted, truncated file name (mockup `.hdr`).
        panel = panel.child(
            div()
                .id("pdf-menu-header")
                .debug_selector(|| "pdf-menu-header".to_string())
                .flex()
                .flex_row()
                .justify_between()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .id("pdf-menu-title")
                        .debug_selector(|| "pdf-menu-title".to_string())
                        .text_sm()
                        .font_weight(FontWeight::BOLD)
                        .child("Export PDF"),
                )
                .child(
                    div()
                        .id("pdf-menu-file")
                        .debug_selector(|| "pdf-menu-file".to_string())
                        .text_sm()
                        .text_color(rgb(c.muted))
                        .child(file_name),
                )
                .into_any_element(),
        );

        // 2-4. The option chip groups — Theme, Paper, Margins (design
        //      §5.4; mockup `.grp` + `.chip`/`.chip.on`).
        panel = panel.child(pdf_chip_group(
            "pdf-menu-theme-group",
            "Theme",
            &c,
            vec![
                pdf_chip(
                    "pdf-chip-theme-light",
                    PdfTheme::LightPrint.label(),
                    options.theme == PdfTheme::LightPrint,
                    Some(Box::new({
                        let entity = self.entity.clone();
                        move |_, cx| {
                            entity.update(cx, |this, cx| {
                                let mut next = this.pdf_options;
                                next.theme = PdfTheme::LightPrint;
                                this.set_pdf_options(next, cx);
                            });
                        }
                    })),
                    &c,
                ),
                pdf_chip(
                    "pdf-chip-theme-active",
                    PdfTheme::ActiveTheme.label(),
                    options.theme == PdfTheme::ActiveTheme,
                    Some(Box::new({
                        let entity = self.entity.clone();
                        move |_, cx| {
                            entity.update(cx, |this, cx| {
                                let mut next = this.pdf_options;
                                next.theme = PdfTheme::ActiveTheme;
                                this.set_pdf_options(next, cx);
                            });
                        }
                    })),
                    &c,
                ),
            ],
        ));
        panel = panel.child(pdf_chip_group(
            "pdf-menu-paper-group",
            "Paper",
            &c,
            vec![
                pdf_chip(
                    "pdf-chip-paper-a4",
                    PaperSize::A4.label(),
                    options.paper == PaperSize::A4,
                    Some(Box::new({
                        let entity = self.entity.clone();
                        move |_, cx| {
                            entity.update(cx, |this, cx| {
                                let mut next = this.pdf_options;
                                next.paper = PaperSize::A4;
                                this.set_pdf_options(next, cx);
                            });
                        }
                    })),
                    &c,
                ),
                pdf_chip(
                    "pdf-chip-paper-letter",
                    PaperSize::Letter.label(),
                    options.paper == PaperSize::Letter,
                    Some(Box::new({
                        let entity = self.entity.clone();
                        move |_, cx| {
                            entity.update(cx, |this, cx| {
                                let mut next = this.pdf_options;
                                next.paper = PaperSize::Letter;
                                this.set_pdf_options(next, cx);
                            });
                        }
                    })),
                    &c,
                ),
            ],
        ));
        panel = panel.child(pdf_chip_group(
            "pdf-menu-margins-group",
            "Margins",
            &c,
            vec![
                pdf_chip(
                    "pdf-chip-margins-narrow",
                    PdfMargins::Narrow.label(),
                    options.margins == PdfMargins::Narrow,
                    Some(Box::new({
                        let entity = self.entity.clone();
                        move |_, cx| {
                            entity.update(cx, |this, cx| {
                                let mut next = this.pdf_options;
                                next.margins = PdfMargins::Narrow;
                                this.set_pdf_options(next, cx);
                            });
                        }
                    })),
                    &c,
                ),
                pdf_chip(
                    "pdf-chip-margins-normal",
                    PdfMargins::Normal.label(),
                    options.margins == PdfMargins::Normal,
                    Some(Box::new({
                        let entity = self.entity.clone();
                        move |_, cx| {
                            entity.update(cx, |this, cx| {
                                let mut next = this.pdf_options;
                                next.margins = PdfMargins::Normal;
                                this.set_pdf_options(next, cx);
                            });
                        }
                    })),
                    &c,
                ),
                pdf_chip(
                    "pdf-chip-margins-wide",
                    PdfMargins::Wide.label(),
                    options.margins == PdfMargins::Wide,
                    Some(Box::new({
                        let entity = self.entity.clone();
                        move |_, cx| {
                            entity.update(cx, |this, cx| {
                                let mut next = this.pdf_options;
                                next.margins = PdfMargins::Wide;
                                this.set_pdf_options(next, cx);
                            });
                        }
                    })),
                    &c,
                ),
            ],
        ));

        // 5. Hairline separator (design §5.4; the File menu's rule).
        panel = panel.child(
            div()
                .id("pdf-menu-separator")
                .h(px(1.))
                .w_full()
                .bg(rgb(c.hairline))
                .into_any_element(),
        );

        // 6. The primary action — accent fill, white fg, full width
        //    (mockup `.go`; the variant segment's active-cell palette).
        //    While an export is in flight it renders `Exporting…`,
        //    muted and inert — #135's worker owns the reset and the
        //    completion toast.
        let save_entity = self.entity.clone();
        let save_label = if exporting {
            "Exporting…"
        } else {
            "Save PDF…"
        };
        let mut save = div()
            .id("pdf-save-button")
            .debug_selector(|| "pdf-save-button".to_string())
            .w_full()
            .flex()
            .justify_center()
            .px_2()
            .py(px(6.))
            .rounded_md()
            .bg(rgb(c.accent))
            .text_color(rgb(0xffffff))
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .child(save_label);
        if !exporting {
            save = save.cursor_pointer().on_click(move |_, _, cx| {
                save_entity.update(cx, |this, cx| this.on_export_pdf(cx));
            });
        }
        panel = panel.child(save.into_any_element());

        // 7. Helper caption — the exact design §5.4 wording pointing
        //    at the File menu row and its shortcut (mockup `.sub`).
        panel = panel.child(
            div()
                .id("pdf-menu-caption")
                .debug_selector(|| "pdf-menu-caption".to_string())
                .w_full()
                .flex()
                .justify_center()
                .text_xs()
                .text_color(rgb(c.muted))
                .child(format!(
                    "Also in File ▸ Export PDF… ({})",
                    // Issue #141: the caption mirrors the platform's
                    // actual binding — ⇧⌘E only on macOS.
                    if cfg!(target_os = "macos") {
                        "⇧⌘E"
                    } else {
                        "Ctrl+Shift+E"
                    }
                ))
                .into_any_element(),
        );

        div()
            .id("pdf-menu-catcher")
            .debug_selector(|| "pdf-menu-catcher".to_string())
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .on_click(move |_, _, cx| {
                catcher_entity.update(cx, |this, cx| this.close_pdf_menu(cx));
            })
            .child(panel.into_any_element())
            .into_any_element()
    }
}

/// One option chip (design §5.4; mockup `.chip`/`.chip.on`): the
/// selected chip takes the accent border + soft accent wash + accent
/// text (design §6: "active chip / pill"), an unselected chip is the
/// control-border/surface/ink family with a hover wash. Kept as a
/// free function like the File menu's row builder so the panel
/// assembly above stays declarative.
fn pdf_chip(
    id: &'static str,
    label: &'static str,
    selected: bool,
    on_click: Option<Box<dyn Fn(&mut Window, &mut App)>>,
    c: &ThemeColors,
) -> AnyElement {
    let wash = accent_wash(c.surface, c.accent);
    let selector = id.to_string();
    let mut chip = div()
        .id(id)
        .debug_selector(move || selector.clone())
        .flex_1()
        .px_2()
        .py(px(4.))
        .rounded_sm()
        .border_1()
        .text_xs()
        .cursor_pointer()
        .text_color(rgb(if selected { c.accent } else { c.ink }))
        .bg(rgb(if selected { wash } else { c.surface }))
        .border_color(rgb(if selected { c.accent } else { c.control_border }))
        .child(label);
    if !selected {
        chip = chip.hover(|style| style.bg(rgb(c.hover_wash)));
    }
    if let Some(on_click) = on_click {
        chip = chip.on_click(move |_, window, cx| on_click(window, cx));
    }
    chip.into_any_element()
}

/// One labelled chip row (mockup `.grp`: semibold 11px muted label
/// above an equal-width chip row).
fn pdf_chip_group(
    id: &'static str,
    label: &'static str,
    c: &ThemeColors,
    chips: Vec<AnyElement>,
) -> AnyElement {
    let selector = id.to_string();
    let mut group = div()
        .id(id)
        .debug_selector(move || selector.clone())
        .flex()
        .flex_col()
        .gap_1();
    group = group.child(
        div()
            .id(format!("{id}-label"))
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(c.muted))
            .child(label),
    );
    let mut row = div()
        .id(format!("{id}-chips"))
        .flex()
        .flex_row()
        .gap_1()
        .w_full();
    for chip in chips {
        row = row.child(chip);
    }
    group.child(row.into_any_element()).into_any_element()
}

/// The soft accent wash for a selected chip: `accent` blended over
/// `base` at exactly 12% — `(3·accent + 22·base) / 25` (design §6:
/// "accent border + soft accent wash bg"; the mockup's `#eff6ff`
/// over `#fff` is a ≈7–12% tint of `#2563eb`). No new theme token —
/// the blend is computed here, pure.
fn accent_wash(base: u32, accent: u32) -> u32 {
    let blend = |base_ch: u32, accent_ch: u32| (accent_ch * 3 + base_ch * 22) / 25;
    let r = blend((base >> 16) & 0xff, (accent >> 16) & 0xff);
    let g = blend((base >> 8) & 0xff, (accent >> 8) & 0xff);
    let b = blend(base & 0xff, accent & 0xff);
    (r << 16) | (g << 8) | b
}

#[cfg(test)]
mod tests {
    // Named imports, not `use super::*;` — a glob would pull the
    // `test` attribute macro through the app-module chain and make
    // the `#[test]` that `#[gpui::test]` generates resolve back to
    // itself ("recursion limit reached", the `headless_tests` trap).
    use super::{PDF_MENU_PAD, PDF_MENU_RIGHT, PDF_MENU_TOP, PDF_MENU_W, accent_wash};

    /// Issue #134: the selected-chip wash is an exact 12% accent
    /// tint of the panel surface — the 3/22-of-25 blend, the identity
    /// at equal colors, and 12% black over white.
    #[test]
    fn accent_wash_blends_twelve_percent() {
        // 12% of #2563eb over white — (3·accent + 22·base) / 25.
        let wash = accent_wash(0xffffff, 0x2563eb);
        assert_eq!(
            wash,
            ((0x25 * 3 + 255 * 22) / 25) << 16
                | ((0x63 * 3 + 255 * 22) / 25) << 8
                | ((0xeb * 3 + 255 * 22) / 25)
        );
        // Identity at both endpoints.
        assert_eq!(accent_wash(0x123456, 0x123456), 0x123456);
        assert_eq!(accent_wash(0xffffff, 0x000000), 0xe0e0e0); // 12% black over white
    }

    /// The anchor constants match the documented derivation (design
    /// §5.4 + the mockup's offsets): top = menu bar + 42, and the
    /// popover width/padding are the design's 276px/12px.
    #[test]
    fn anchor_constants_match_the_design() {
        assert_eq!(PDF_MENU_TOP, 72.0);
        assert_eq!(PDF_MENU_W, 276.0);
        assert_eq!(PDF_MENU_PAD, 12.0);
        assert!(PDF_MENU_RIGHT > 0.0);
    }
}
