//! Issue #134: the PDF export popover (menu state, chips, mutual
//! exclusion, dialog seam, toast contract) with the #132 themed figure
//! card and #133 theme-following zoom viewer.

use super::file_menu::file_menu_state;
use super::helpers::{
    CARD_PADDING_PX, cleanup_temp_md, draw_frame, draw_until_figure_painted, open_file, png_size,
    px_f32, seed, settle_math_png, write_temp_md,
};
use super::rendered_layout::wide_math_source;
use super::settings::click_probe;
use super::zoom_viewer::{ZOOM_SRC, settle_plantuml_png, viewer_open};
use crate::app::{SlateApp, ToastAction, ToastMark};
use crate::editor_theme;
use crate::pdf_options::{PaperSize, PdfMargins, PdfOptions, PdfTheme};
use crate::recent;
use crate::theme::VariantKind;
use crate::ui_state::UiState;
use crate::{CancelMenu, ExportPdf, ModeRendered};
use gpui::{Entity, Modifiers, Point, TestAppContext, VisualTestContext, px};
use std::path::{Path, PathBuf};

// ----- Issue #134: the PDF export popover (design §5.4) -------------------

/// The PDF popover's (open, in-flight export, options) snapshot —
/// mirrors `file_menu_state`.
fn pdf_menu_state(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> (bool, bool, PdfOptions) {
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        (shell.pdf_menu_open, shell.pdf_exporting, shell.pdf_options)
    })
}

/// Issue #134: the `PDF ▾` button opens the popover — header, all
/// three chip groups, the save button, and the caption render
/// (probe-backed) — and every documented dismissal path works: the
/// button again (the issue-#92 toggle contract), Escape
/// (`CancelMenu`), and the outside-click catcher (the File
/// dropdown's pattern).
#[gpui::test]
fn pdf_menu_opens_toggles_and_dismisses(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md("pdf134.md", "# PDF export\n");
    open_file(&app, cx, &file);
    draw_frame(&app, cx);

    click_probe(cx, "pdf-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(pdf_menu_state(&app, cx).0, "the button opens the popover");
    for selector in [
        "pdf-menu-panel",
        "pdf-menu-header",
        "pdf-menu-title",
        "pdf-menu-file",
        "pdf-menu-theme-group",
        "pdf-menu-paper-group",
        "pdf-menu-margins-group",
        "pdf-chip-theme-light",
        "pdf-chip-theme-active",
        "pdf-chip-paper-a4",
        "pdf-chip-paper-letter",
        "pdf-chip-margins-narrow",
        "pdf-chip-margins-normal",
        "pdf-chip-margins-wide",
        "pdf-save-button",
        "pdf-menu-caption",
    ] {
        assert!(cx.debug_bounds(selector).is_some(), "{selector} renders");
    }

    // The button again closes it. While the popover is open the
    // catcher covers the button, so the click reaches the catcher —
    // the toggle branch keeps the state machine correct either way.
    click_probe(cx, "pdf-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(!pdf_menu_state(&app, cx).0, "the button toggles it closed");
    assert!(
        cx.debug_bounds("pdf-menu-panel").is_none(),
        "the panel is gone"
    );

    // Escape dismisses (the CancelMenu binding) — reopen first.
    click_probe(cx, "pdf-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(pdf_menu_state(&app, cx).0, "reopened");
    cx.dispatch_action(CancelMenu);
    draw_frame(&app, cx);
    assert!(!pdf_menu_state(&app, cx).0, "Escape closes the popover");

    // Reopen, then click the far corner — outside the panel — and
    // the full-window catcher dismisses.
    click_probe(cx, "pdf-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(pdf_menu_state(&app, cx).0, "reopened again");
    let size = cx.update(|window, _| window.bounds().size);
    cx.simulate_click(
        Point::new(px(px_f32(size.width) - 24.), px(px_f32(size.height) - 24.)),
        Modifiers::none(),
    );
    draw_frame(&app, cx);
    assert!(!pdf_menu_state(&app, cx).0, "outside click closes");

    cleanup_temp_md(&file);
}

/// Issue #134: clicking an option chip updates the options in memory
/// and persists them to `<config>/ui-state.toml` (the best-effort
/// `set_reading_width` contract), and the popover stays open for the
/// next chip — the occluded panel's hitbox (the theme picker's G1
/// fix). Clicking the selected chip again is a no-op.
#[gpui::test]
fn pdf_menu_chips_update_and_persist(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md("pdf134-chips.md", "# PDF export\n");
    open_file(&app, cx, &file);
    draw_frame(&app, cx);

    click_probe(cx, "pdf-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    let (_, _, defaults) = pdf_menu_state(&app, cx);
    assert_eq!(defaults, PdfOptions::default(), "the design defaults load");

    click_probe(cx, "pdf-chip-theme-active");
    cx.run_until_parked();
    draw_frame(&app, cx);
    let (open, _, options) = pdf_menu_state(&app, cx);
    assert!(open, "a chip click keeps the popover open");
    assert_eq!(options.theme, PdfTheme::ActiveTheme);

    click_probe(cx, "pdf-chip-paper-letter");
    cx.run_until_parked();
    click_probe(cx, "pdf-chip-margins-wide");
    cx.run_until_parked();
    draw_frame(&app, cx);
    let (_, _, options) = pdf_menu_state(&app, cx);
    assert_eq!(options.paper, PaperSize::Letter);
    assert_eq!(options.margins, PdfMargins::Wide);
    assert_eq!(
        options.theme,
        PdfTheme::ActiveTheme,
        "later chips keep earlier ones"
    );

    // The change persisted to the isolated config dir's ui-state.toml.
    let dir = recent::config_dir().expect("config dir override");
    let saved = UiState::load(&dir).expect("the chip change persisted");
    assert_eq!(saved.pdf, options);

    // A click on the already-selected chip changes nothing.
    click_probe(cx, "pdf-chip-paper-letter");
    cx.run_until_parked();
    draw_frame(&app, cx);
    let (_, _, options) = pdf_menu_state(&app, cx);
    assert_eq!(options, saved.pdf);

    cleanup_temp_md(&file);
}

/// Issue #134 (design §5.4): the popover and the File dropdown /
/// theme picker are mutually exclusive — opening one closes the
/// other, in both directions (the explicit-close contract the File
/// dropdown documents, not just the click catchers). The
/// File ▸ Export PDF… row routes to the same popover.
#[gpui::test]
fn pdf_menu_is_mutually_exclusive_with_other_menus(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md("pdf134-exclusive.md", "# PDF export\n");
    open_file(&app, cx, &file);
    draw_frame(&app, cx);

    // File dropdown → popover: the dropdown closes.
    click_probe(cx, "file-menu-trigger");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(file_menu_state(&app, cx).0, "the dropdown opened");
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, cx| shell.open_pdf_menu(cx));
    });
    draw_frame(&app, cx);
    assert!(pdf_menu_state(&app, cx).0, "the popover opened");
    assert!(
        !file_menu_state(&app, cx).0,
        "opening it closed the dropdown"
    );

    // Popover → File dropdown: the popover closes.
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, cx| shell.open_file_menu(cx));
    });
    draw_frame(&app, cx);
    assert!(file_menu_state(&app, cx).0, "the dropdown reopened");
    assert!(
        !pdf_menu_state(&app, cx).0,
        "reopening it closed the popover"
    );

    // Theme picker: opening it closes the popover, both directions.
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, cx| shell.open_pdf_menu(cx));
    });
    assert!(pdf_menu_state(&app, cx).0, "the popover reopened");
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, cx| shell.open_theme_menu(cx));
    });
    draw_frame(&app, cx);
    assert!(
        cx.update(|_, app_cx| app.read(app_cx).theme_menu.is_some()),
        "the theme picker opened"
    );
    assert!(
        !pdf_menu_state(&app, cx).0,
        "opening the picker closed the popover"
    );

    // The File ▸ Export PDF… row opens the popover and closes the
    // dropdown (decision #2 option C — the row is the shortcut's twin).
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, cx| shell.close_theme_menu(cx));
    });
    click_probe(cx, "file-menu-trigger");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(file_menu_state(&app, cx).0, "the dropdown opened");
    click_probe(cx, "file-menu-export-pdf");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(pdf_menu_state(&app, cx).0, "the row opens the popover");
    assert!(!file_menu_state(&app, cx).0, "and closes the dropdown");

    cleanup_temp_md(&file);
}

/// Issue #134: without a document every entry point is disabled —
/// the `PDF ▾` button renders (probe-backed) with no click handler,
/// the File ▸ Export PDF… row renders disabled like Save/Close, and
/// ⇧⌘E is a no-op.
#[gpui::test]
fn pdf_entry_points_disabled_without_document(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    draw_frame(&app, cx);

    // The button still renders — muted, no handler.
    assert!(
        cx.debug_bounds("pdf-button").is_some(),
        "the button renders"
    );
    click_probe(cx, "pdf-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(!pdf_menu_state(&app, cx).0, "clicking it does nothing");

    // The File dropdown's row renders disabled — the click passes
    // through to the catcher, which dismisses the dropdown.
    click_probe(cx, "file-menu-trigger");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("file-menu-export-pdf").is_some(),
        "the disabled row still renders"
    );
    click_probe(cx, "file-menu-export-pdf");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(!pdf_menu_state(&app, cx).0, "the disabled row does nothing");

    // The shortcut is a no-op.
    cx.dispatch_action(ExportPdf);
    draw_frame(&app, cx);
    assert!(
        !pdf_menu_state(&app, cx).0,
        "⇧⌘E is a no-op without a document"
    );
}

/// Issue #134 seam, re-pinned by issue #135: a `Save PDF…` click opens
/// the save dialog (the in-flight state rises with it), the ⇧⌘E action
/// still toggles the popover, and the worker's landing resets the state
/// and raises the toast. The headless TestPlatform *queues*
/// `prompt_for_new_path` for a manual answer, so the test answers it
/// with a cancel through `simulate_new_path_selection` — exercising
/// the real cancel branch: no in-flight residue, no toast, popover
/// untouched. The success landing is driven directly through
/// `complete_pdf_export` — the same code path the background worker
/// takes.
#[gpui::test]
fn export_pdf_seam_opens_the_dialog_and_lands_through_toasts(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md("pdf135-export.md", "# PDF export\n");
    open_file(&app, cx, &file);
    draw_frame(&app, cx);

    click_probe(cx, "pdf-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    click_probe(cx, "pdf-save-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    // The headless TestPlatform queues the save dialog instead of
    // answering it: while the dialog is pending, the in-flight state
    // must be up (the button renders `Exporting…` behind it).
    let (_, pending_exporting, _) = pdf_menu_state(&app, cx);
    assert!(
        pending_exporting,
        "the in-flight state covers the pending dialog"
    );

    // Answer the dialog with a cancel — the real auto-cancel branch.
    cx.simulate_new_path_selection(|_| None);
    cx.run_until_parked();
    draw_frame(&app, cx);
    let (open, exporting, _) = pdf_menu_state(&app, cx);
    assert!(open, "the popover stays open through the dialog");
    assert!(
        !exporting,
        "the cancelled dialog leaves no in-flight residue"
    );
    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    assert!(toast.is_none(), "a cancelled dialog raises no toast");

    // The shortcut still toggles the popover shut.
    cx.dispatch_action(ExportPdf);
    draw_frame(&app, cx);
    assert!(!pdf_menu_state(&app, cx).0, "⇧⌘E toggles it shut");

    // The worker's success landing: the in-flight state resets and the
    // dark success pill renders with its reveal link.
    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.complete_pdf_export(
                PathBuf::from("/tmp/pdf135-export.pdf"),
                Ok(crate::pdf_export::PdfExport {
                    bytes: Vec::new(),
                    pages: 3,
                }),
                cx,
            );
        });
    });
    draw_frame(&app, cx);
    assert!(!pdf_menu_state(&app, cx).1, "the landing resets the state");
    assert!(
        cx.debug_bounds("toast-show-in-folder").is_some(),
        "the reveal link rendered"
    );

    cleanup_temp_md(&file);
}

/// Issue #135: the toast contract itself — the success pill's exact
/// message (with the singular `(1 page)` form), its reveal action and
/// green mark with the 5s window armed; the error pill's persistent
/// (no wake armed) red-marked dismiss action; and the `Dismiss` link
/// clearing the toast on click.
#[gpui::test]
fn pdf_export_toasts_match_the_mockup_contract(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));

    // Success: message, action, mark, armed dismiss wake.
    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.show_pdf_exported_toast(Path::new("/tmp/out/architecture.pdf"), 3, cx);
        });
    });
    let (message, action, mark, task) = cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        (
            shell.toast.as_ref().map(|notice| notice.message.clone()),
            shell
                .toast
                .as_ref()
                .and_then(|notice| notice.action.clone()),
            shell.toast.as_ref().and_then(|notice| notice.mark),
            shell.toast_task.is_some(),
        )
    });
    assert_eq!(
        message.as_deref(),
        Some("Exported architecture.pdf (3 pages)")
    );
    assert_eq!(
        action,
        Some(ToastAction::ShowInFolder(PathBuf::from(
            "/tmp/out/architecture.pdf"
        )))
    );
    assert_eq!(mark, Some(ToastMark::Success));
    assert!(task, "the 5s dismiss window is armed");

    // The singular page form.
    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.show_pdf_exported_toast(Path::new("/tmp/out/one.pdf"), 1, cx);
        });
    });
    let message = cx.update(|_, app_cx| {
        app.read(app_cx)
            .toast
            .as_ref()
            .map(|notice| notice.message.clone())
    });
    assert_eq!(message.as_deref(), Some("Exported one.pdf (1 page)"));

    // Error: persistent — no wake armed — red mark, dismiss action.
    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.show_pdf_error_toast("render engine exploded", cx);
        });
    });
    let (message, action, mark, task) = cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        (
            shell.toast.as_ref().map(|notice| notice.message.clone()),
            shell
                .toast
                .as_ref()
                .and_then(|notice| notice.action.clone()),
            shell.toast.as_ref().and_then(|notice| notice.mark),
            shell.toast_task.is_some(),
        )
    });
    assert_eq!(
        message.as_deref(),
        Some("PDF export failed: render engine exploded")
    );
    assert_eq!(action, Some(ToastAction::Dismiss));
    assert_eq!(mark, Some(ToastMark::Error));
    assert!(!task, "the error toast stays until dismissed");

    // The Dismiss link renders and clears the toast.
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("toast-dismiss").is_some(),
        "the dismiss link rendered"
    );
    click_probe(cx, "toast-dismiss");
    cx.run_until_parked();
    draw_frame(&app, cx);
    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    assert!(toast.is_none(), "Dismiss clears the toast");
    assert!(
        cx.debug_bounds("toast-dismiss").is_none(),
        "the pill leaves the frame"
    );
}

// ── Issue #132: themed figure card background (design §5.2) ─────────

/// Issue #132: the figure card survives a Light→Dark flip — the card
/// background follows `Palette.bg` (`0xffffff` light, `0x1a1c22`
/// dark), so the dark card is seamless with the page and no white
/// flash appears. The test platform records bounds, not colors; the
/// color contract itself is pinned by the
/// `figure_card_background_contract` unit test in
/// `markdown_render/palette.rs`. This headless test proves the card
/// re-renders through the flipped render cache (issue #131 re-keys
/// it) with the same `figure-card` probe and an intact reading-width
/// cap — the #95/#97 geometry mechanics unchanged across the flip.
#[gpui::test]
fn figure_card_survives_dark_variant_flip(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let source = wide_math_source();
    let file = write_temp_md("dark132.md", &format!("$${source}$$\n"));

    open_file(&app, cx, &file);
    cx.dispatch_action(ModeRendered);
    cx.run_until_parked();
    let png = settle_math_png(&app, cx, &source);
    let (iw, ih) = png_size(&png);
    assert!(
        iw > 700,
        "test needs a wide engine PNG to exercise the cap, got {iw}x{ih}"
    );
    draw_until_figure_painted(&app, cx);

    let before = cx.debug_bounds("figure-card").expect("card renders light");
    assert!(
        px_f32(before.size.height) > CARD_PADDING_PX,
        "the light card must be painted, got {:?}",
        before.size
    );
    assert!(
        px_f32(before.size.width) <= 961.0,
        "the light card stays within the 960px column, got {:?}",
        before.size
    );

    // The flip re-keys the render cache (issue #131): the card goes
    // back to pending, the dark PNG renders, and the card must come
    // back within the same cap — seamless dark face, no geometry
    // drift, no white flash.
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.set_variant(VariantKind::Dark, shell_cx)
        });
    });
    let dark_png = settle_math_png(&app, cx, &source);
    assert_ne!(
        dark_png, png,
        "the flip must re-key the render cache (issue #131)"
    );
    assert_eq!(
        png_size(&dark_png),
        (iw, ih),
        "the theme follows the ink, not the layout"
    );
    draw_until_figure_painted(&app, cx);

    let after = cx.debug_bounds("figure-card").expect("card renders dark");
    assert!(
        (px_f32(after.size.height) - px_f32(before.size.height)).abs() <= 3.0,
        "the variant flip must not change the card geometry: {:?} → {:?}",
        before.size,
        after.size
    );
    assert!(
        px_f32(after.size.width) <= 961.0,
        "the reading-width cap survives the flip, got {:?}",
        after.size
    );
    cx.update(|_, app_cx| {
        assert!(
            editor_theme::active_variant(app_cx) == VariantKind::Dark,
            "the flip actually happened"
        );
    });

    cleanup_temp_md(&file);
}

// ── Issue #133: theme-following zoom viewer (design §5.3) ───────────

/// Issue #133: the zoom viewer carries no theme state — a variant flip
/// while it is closed makes the next open render in the new theme: the
/// modal body paints the live `Palette.bg` (the `preview_palette`
/// snapshot refreshed every frame) and the scrim is chosen from the
/// active variant. The color contracts themselves are pinned by
/// `zoom_backdrop_follows_the_active_variant` and
/// `zoom_body_canvas_matches_the_inline_figure_card` in `app/tests.rs`;
/// this headless test proves the reopen through the real click path
/// works after the flip — the render cache re-keyed (#131), the dark
/// PNG settled — with the modal geometry unchanged (#98).
#[gpui::test]
fn zoom_viewer_reopens_in_the_new_theme(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md("zoom133.md", &format!("```plantuml\n{ZOOM_SRC}\n```\n"));
    open_file(&app, cx, &file);
    cx.dispatch_action(ModeRendered);
    settle_plantuml_png(&app, cx, ZOOM_SRC);

    let click_block = |app: &Entity<SlateApp>, cx: &mut VisualTestContext| {
        cx.update(|window, app_cx| {
            app.update(app_cx, |shell, shell_cx| {
                shell.on_block_click(0, window, shell_cx)
            })
        });
        draw_frame(&app, cx);
    };

    click_block(&app, cx);
    assert!(viewer_open(&app, cx), "the light open works");
    let modal_light = cx.debug_bounds("zoom-modal").expect("modal probed light");
    let body_light = cx
        .debug_bounds("zoom-modal-body")
        .expect("body probed light");

    // Close through the ✕ path, then flip the theme while closed.
    cx.update(|_, app_cx| app.update(app_cx, |shell, shell_cx| shell.close_zoom_viewer(shell_cx)));
    draw_frame(&app, cx);
    assert!(!viewer_open(&app, cx), "the close path works");
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.set_variant(VariantKind::Dark, shell_cx)
        })
    });
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        assert!(
            editor_theme::active_variant(app_cx) == VariantKind::Dark,
            "the flip actually happened"
        );
    });

    // The flip re-keys the render cache (#131): settle the dark PNG,
    // then reopen through the same click path.
    settle_plantuml_png(&app, cx, ZOOM_SRC);
    click_block(&app, cx);
    assert!(viewer_open(&app, cx), "the dark reopen works");
    let modal_dark = cx.debug_bounds("zoom-modal").expect("modal probed dark");
    let body_dark = cx
        .debug_bounds("zoom-modal-body")
        .expect("body probed dark");

    // The geometry is variant-independent: the modal fills the column
    // with the 32px inset (#98) and the body keeps its probes.
    assert!(
        (px_f32(modal_dark.size.width) - px_f32(modal_light.size.width)).abs() < 1.5
            && (px_f32(modal_dark.size.height) - px_f32(modal_light.size.height)).abs() < 1.5,
        "the modal geometry survives the flip: {:?} → {:?}",
        modal_light.size,
        modal_dark.size
    );
    assert!(
        (px_f32(body_dark.size.width) - px_f32(body_light.size.width)).abs() < 1.5
            && (px_f32(body_dark.size.height) - px_f32(body_light.size.height)).abs() < 1.5,
        "the body geometry survives the flip: {:?} → {:?}",
        body_light.size,
        body_dark.size
    );

    cleanup_temp_md(&file);
}
