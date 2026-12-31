//! Issue #95: Full Rendered wrapping and figure-card fitting; issue #97:
//! reading-width presets; plus UI-state persistence tests (remote-images
//! toggle and startup restore).

use super::helpers::{
    CARD_CHROME_PX, CARD_PADDING_PX, ConfigIsolation, ROW_GUTTER_GAP_PX, cleanup_temp_md,
    draw_frame, draw_until_figure_painted, open_file, png_size, px_f32, seed, seed_in,
    settle_math_png, write_temp_md,
};
use super::settings::click_probe;
use crate::ModeRendered;
use crate::app::SlateApp;
use crate::markdown_render::ReadingWidth;
use crate::recent;
use crate::ui_state::{UI_STATE_FILE, UiState};
use gpui::TestAppContext;
use std::fs;

/// A display-math source whose engine PNG is far wider than the 544px
/// measure column: 150 `a_i` terms joined by `+` (thousands of px at
/// the engine's math size), so an unscaled `img` overflows the figure
/// card unless the card caps it (issue #95). A `\sum` would NOT do:
/// display-style limits render above/below the sigma, keeping it
/// compact (the first probe measured 377×71 for four 40-term sums).
pub(super) fn wide_math_source() -> String {
    (1..=150)
        .map(|i| format!("a_{i}"))
        .collect::<Vec<_>>()
        .join(" + ")
}

/// Issue #95: Full Rendered headings and paragraphs wrap inside the
/// centered column. Before the fix, the block content cell (a `flex_1`
/// flex item without `min_w_0`) grew to the text's max-content width —
/// the issue's probe measured a 2093px cell inside a 544px column —
/// so long lines overflowed instead of wrapping.
#[gpui::test]
fn full_rendered_text_wraps_inside_column(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let heading = "# Heading With Several Long Words That Must Wrap Inside The Centered Column";
    let paragraph = "The quick brown fox jumps over the lazy dog while the preview pane \
                     measures the available width and lays out every block inside the \
                     centered column, so that long documents stay readable without \
                     horizontal scrolling or overflow beyond the measure width; this \
                     paragraph exists to prove that a long line of ordinary prose wraps \
                     onto several lines inside the column instead of stretching the \
                     block content cell to its max-content width and overflowing.";
    let file = write_temp_md("wrap95.md", &format!("{heading}\n\n{paragraph}\n"));

    open_file(&app, cx, &file);
    cx.dispatch_action(ModeRendered);
    cx.run_until_parked();
    draw_frame(&app, cx);

    let column = cx.debug_bounds("md-column").expect("column bounds");
    let heading_cell = cx
        .debug_bounds("rendered-cell-0")
        .expect("heading cell bounds");
    let para_cell = cx
        .debug_bounds("rendered-cell-1")
        .expect("paragraph cell bounds");
    let max_cell = px_f32(column.size.width) - ROW_GUTTER_GAP_PX + 1.0;
    assert!(
        (px_f32(column.size.width) - 960.0).abs() <= 1.0,
        "column should be the 960px default (Wide) column, got {:?}",
        column.size
    );
    assert!(
        px_f32(heading_cell.size.width) <= max_cell,
        "heading cell must stay inside the column beside the gutter, got {:?} (max {max_cell})",
        heading_cell.size
    );
    assert!(
        px_f32(para_cell.size.width) <= max_cell,
        "paragraph cell must stay inside the column beside the gutter, got {:?} (max {max_cell})",
        para_cell.size
    );
    assert!(
        px_f32(para_cell.size.height) > 30.0,
        "paragraph should wrap onto multiple lines, got {:?}",
        para_cell.size
    );
    cleanup_temp_md(&file);
}

/// Issue #95 (Full Rendered): a wide display-math figure is scaled
/// down inside its card — the card height follows the scaled image
/// height (aspect ratio preserved), not the engine's intrinsic height.
/// Fails on the unfixed `img` (no `max_w_full`): the card then keeps
/// the intrinsic image height and the unscaled image overflows it.
#[gpui::test]
fn wide_display_math_fits_figure_card_full_rendered(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let source = wide_math_source();
    let file = write_temp_md("wide95.md", &format!("$${source}$$\n"));

    open_file(&app, cx, &file);
    cx.dispatch_action(ModeRendered);
    cx.run_until_parked();
    let png = settle_math_png(&app, cx, &source);
    let (iw, ih) = png_size(&png);
    assert!(
        iw > 700,
        "test needs a wide engine PNG to overflow the column, got {iw}x{ih}"
    );
    draw_until_figure_painted(&app, cx);

    let column = cx.debug_bounds("md-column").expect("column bounds");
    let card = cx.debug_bounds("figure-card").expect("figure card bounds");
    // The card's content width caps the image; the card height must
    // follow the scaled image (aspect ratio preserved), not the
    // engine's intrinsic height — the `max_w_full` half of the fix.
    let content_w = (px_f32(column.size.width) - ROW_GUTTER_GAP_PX - CARD_CHROME_PX).min(iw as f32);
    let expected_h = content_w * ih as f32 / iw as f32 + CARD_PADDING_PX;
    assert!(
        (px_f32(card.size.height) - expected_h).abs() <= 3.0,
        "card height must follow the scaled image: expected ≈{expected_h:.1}, got {:?}",
        card.size
    );
    assert!(
        px_f32(card.size.height) < ih as f32 + CARD_PADDING_PX - 1.0,
        "a wide figure must be scaled down, got card {:?}",
        card.size
    );
    assert!(
        px_f32(card.size.width) <= 961.0,
        "figure card must stay within the 960px default column, got {:?}",
        card.size
    );
    // The cell fits the column beside the pencil gutter — the `min_w_0`
    // half of the fix.
    let cell = cx
        .debug_bounds("rendered-cell-0")
        .expect("figure cell bounds");
    let max_cell = px_f32(column.size.width) - ROW_GUTTER_GAP_PX + 1.0;
    assert!(
        px_f32(cell.size.width) <= max_cell,
        "figure cell must stay inside the column, got {:?} (max {max_cell})",
        cell.size
    );
    cleanup_temp_md(&file);
}

/// Issue #95 (Split Edit): the same wide figure is scaled inside its
/// card in Split Edit mode, where the card sits directly in the
/// column (no row gutter).
#[gpui::test]
fn wide_display_math_fits_figure_card_split_edit(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let source = wide_math_source();
    let file = write_temp_md("wide95se.md", &format!("$${source}$$\n"));

    open_file(&app, cx, &file);
    cx.run_until_parked();
    let png = settle_math_png(&app, cx, &source);
    let (iw, ih) = png_size(&png);
    assert!(
        iw > 700,
        "test needs a wide engine PNG to overflow the column, got {iw}x{ih}"
    );
    draw_until_figure_painted(&app, cx);

    let column = cx.debug_bounds("md-column").expect("column bounds");
    let card = cx.debug_bounds("figure-card").expect("figure card bounds");
    let content_w = (px_f32(column.size.width) - CARD_CHROME_PX).min(iw as f32);
    let expected_h = content_w * ih as f32 / iw as f32 + CARD_PADDING_PX;
    assert!(
        (px_f32(card.size.height) - expected_h).abs() <= 3.0,
        "card height must follow the scaled image: expected ≈{expected_h:.1}, got {:?}",
        card.size
    );
    assert!(
        px_f32(card.size.height) < ih as f32 + CARD_PADDING_PX - 1.0,
        "a wide figure must be scaled down, got card {:?}",
        card.size
    );
    assert!(
        px_f32(card.size.width) <= px_f32(column.size.width) + 0.5,
        "figure card must stay within the split preview column, got {:?} (column {:?})",
        card.size,
        column.size
    );
    cleanup_temp_md(&file);
}

/// Issue #95 regression guard: a narrow figure keeps its intrinsic
/// size — `max_w_full` caps the width but never scales a small image
/// up (or its card down). Passes before and after the fix by design.
#[gpui::test]
fn narrow_display_math_keeps_intrinsic_size(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let source = "a+b";
    let file = write_temp_md("narrow95.md", &format!("$${source}$$\n"));

    open_file(&app, cx, &file);
    cx.dispatch_action(ModeRendered);
    cx.run_until_parked();
    let png = settle_math_png(&app, cx, source);
    let (iw, ih) = png_size(&png);
    assert!(iw < 400, "test needs a narrow engine PNG, got {iw}x{ih}");
    draw_until_figure_painted(&app, cx);

    let column = cx.debug_bounds("md-column").expect("column bounds");
    let card = cx.debug_bounds("figure-card").expect("figure card bounds");
    let content_w = px_f32(column.size.width) - ROW_GUTTER_GAP_PX - CARD_CHROME_PX;
    assert!(
        content_w > iw as f32,
        "test figure must be narrower than the card content ({content_w} vs {iw})"
    );
    let expected_h = ih as f32 + CARD_PADDING_PX;
    assert!(
        (px_f32(card.size.height) - expected_h).abs() <= 3.0,
        "narrow figure keeps its intrinsic size: expected ≈{expected_h:.1}, got {:?}",
        card.size
    );
    cleanup_temp_md(&file);
}

// ── Issue #97: reading width presets ─────────────────────────────────

/// Issue #97: the default Full Rendered column is the 960px `Wide`
/// preset (no `ui-state.toml`), every preset caps the column at its
/// value, and `Full` removes the cap — the 1920px test window gives
/// the pane a content width well over 960px. The bounds change after
/// a bare setter call (no document edit between frames) also proves
/// the Full Rendered pane redraws at once.
#[gpui::test]
fn reading_width_presets_set_full_rendered_column(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md("width97.md", "# Heading\n\nParagraph text.\n");
    open_file(&app, cx, &file);
    cx.dispatch_action(ModeRendered);
    cx.run_until_parked();

    // No `ui-state.toml` in the isolated config dir → the `Wide` pin.
    assert_eq!(
        cx.update(|_, app_cx| app.read(app_cx).reading_width),
        ReadingWidth::Wide
    );

    for (preset, expected) in [
        (ReadingWidth::Compact, 544.0),
        (ReadingWidth::Comfortable, 760.0),
        (ReadingWidth::Wide, 960.0),
    ] {
        cx.update(|_, app_cx| {
            app.update(app_cx, |shell, shell_cx| {
                shell.set_reading_width(preset, shell_cx)
            })
        });
        cx.run_until_parked();
        draw_frame(&app, cx);
        let column = cx.debug_bounds("md-column").expect("column bounds");
        assert!(
            (px_f32(column.size.width) - expected).abs() <= 1.0,
            "{preset:?} should give the {expected}px column, got {:?}",
            column.size
        );
    }

    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.set_reading_width(ReadingWidth::Full, shell_cx)
        })
    });
    cx.run_until_parked();
    draw_frame(&app, cx);
    let column = cx.debug_bounds("md-column").expect("column bounds");
    assert!(
        px_f32(column.size.width) > 960.0,
        "Full should remove the cap and fill the pane, got {:?}",
        column.size
    );
    cleanup_temp_md(&file);
}

/// Issue #97: the presets apply to the Split Edit column too. The
/// split preview pane is narrower than the Full Rendered pane, so a
/// cap only binds below the pane's content width: `Full` first
/// measures that width `A`, then every preset must give `min(cap, A)`.
/// The bounds change after a bare setter call (no document edit) also
/// proves the *cached* `PreviewView` rebuilds at once.
#[gpui::test]
fn reading_width_presets_set_split_edit_column(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md("width97se.md", "# Heading\n\nParagraph text.\n");
    open_file(&app, cx, &file);
    cx.run_until_parked();

    // Split Edit is the default mode; `Full` exposes the pane width.
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.set_reading_width(ReadingWidth::Full, shell_cx)
        })
    });
    cx.run_until_parked();
    draw_frame(&app, cx);
    let column = cx.debug_bounds("md-column").expect("column bounds");
    let available = px_f32(column.size.width);
    assert!(
        available > 544.0,
        "the test pane must be wider than Compact to test the min(), got {available}"
    );

    for (preset, cap) in [
        (ReadingWidth::Compact, 544.0f32),
        (ReadingWidth::Comfortable, 760.0f32),
        (ReadingWidth::Wide, 960.0f32),
    ] {
        cx.update(|_, app_cx| {
            app.update(app_cx, |shell, shell_cx| {
                shell.set_reading_width(preset, shell_cx)
            })
        });
        cx.run_until_parked();
        draw_frame(&app, cx);
        let column = cx.debug_bounds("md-column").expect("column bounds");
        let expected: f32 = cap.min(available);
        assert!(
            (px_f32(column.size.width) - expected).abs() <= 1.5,
            "{preset:?} should give the {expected}px column in Split Edit, got {:?}",
            column.size
        );
    }
    cleanup_temp_md(&file);
}

/// Issue #97: the figure card's cap follows the preset — under
/// `Wide` the card stops at the 960px column (clearly wider than the
/// old 544px cap), under `Full` the cap comes off and the card grows
/// to the pane-filling column. The image stays inside the card at its
/// aspect ratio throughout (the issue #95 mechanics).
#[gpui::test]
fn figure_card_follows_reading_width(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let source = wide_math_source();
    let file = write_temp_md("figure97.md", &format!("$${source}$$\n"));
    open_file(&app, cx, &file);
    cx.dispatch_action(ModeRendered);
    cx.run_until_parked();
    let png = settle_math_png(&app, cx, &source);
    let (iw, _) = png_size(&png);
    assert!(
        iw > 1000,
        "test needs a wide engine PNG to reach the cap, got {iw}"
    );
    draw_until_figure_painted(&app, cx);

    // `Wide` (the default): the card follows the 960px column — the
    // block row leaves the pencil gutter, so the card sits a little
    // under the column but far above the old 544px cap.
    let column = cx.debug_bounds("md-column").expect("column bounds");
    let card = cx.debug_bounds("figure-card").expect("figure card bounds");
    assert!(
        (px_f32(column.size.width) - 960.0).abs() <= 1.0,
        "Wide column should be the 960px default, got {:?}",
        column.size
    );
    assert!(
        px_f32(card.size.width) <= 961.0,
        "Wide card must stop at the 960px column, got {:?}",
        card.size
    );
    assert!(
        px_f32(card.size.width) > 800.0,
        "Wide card must follow the 960px column, not the old 544px cap, got {:?}",
        card.size
    );

    // `Full`: the cap is gone — the card grows to the pane-filling
    // column, past the old 960px limit. The image is already decoded
    // (same source), so the pump returns at once.
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.set_reading_width(ReadingWidth::Full, shell_cx)
        })
    });
    cx.run_until_parked();
    draw_until_figure_painted(&app, cx);
    let column = cx.debug_bounds("md-column").expect("column bounds");
    let card = cx.debug_bounds("figure-card").expect("figure card bounds");
    assert!(
        px_f32(column.size.width) > 960.0,
        "Full column must fill the pane, got {:?}",
        column.size
    );
    assert!(
        px_f32(card.size.width) > 960.0
            && px_f32(card.size.width) <= px_f32(column.size.width) + 0.5,
        "Full card must grow to the column inside the pane, got {:?} vs column {:?}",
        card.size,
        column.size
    );
    cleanup_temp_md(&file);
}

/// Issue #97: startup restores the persisted reading width from
/// `ui-state.toml` in the (test-override) config dir — the fixture is
/// written before the app is created, exactly like the theme restore
/// (issue #91 test 7a). Startup never rewrites the file.
#[gpui::test]
fn startup_restores_persisted_reading_width(cx: &mut TestAppContext) {
    let isolation = ConfigIsolation::install();
    let dir = recent::config_dir().expect("config dir under test override");
    fs::write(dir.join(UI_STATE_FILE), "reading_width = \"compact\"\n").unwrap();

    seed_in(cx);

    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    assert_eq!(
        cx.update(|_, app_cx| app.read(app_cx).reading_width),
        ReadingWidth::Compact
    );
    assert_eq!(
        UiState::load(&dir).map(|state| state.reading_width),
        Some(ReadingWidth::Compact),
        "startup must not rewrite state"
    );
    drop(isolation);
}

/// Issue #97: an invalid `ui-state.toml` (unknown preset) falls back
/// to the `Wide` default — the `theme-state.toml` best-effort
/// contract. A missing file gives `Wide` too (asserted in
/// `reading_width_presets_set_full_rendered_column`).
#[gpui::test]
fn invalid_ui_state_falls_back_to_wide(cx: &mut TestAppContext) {
    let isolation = ConfigIsolation::install();
    let dir = recent::config_dir().expect("config dir under test override");
    fs::write(dir.join(UI_STATE_FILE), "reading_width = \"ultra\"\n").unwrap();

    seed_in(cx);

    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    assert_eq!(
        cx.update(|_, app_cx| app.read(app_cx).reading_width),
        ReadingWidth::Wide
    );
    drop(isolation);
}

/// Issue #97: the setter persists the preset to `ui-state.toml` in
/// the test-override config dir — never the real user config — and
/// the file round-trips through [`UiState::load`].
#[gpui::test]
fn reading_width_setter_persists_to_temp_config_dir(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = recent::config_dir().expect("config dir under test override");

    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.set_reading_width(ReadingWidth::Comfortable, shell_cx)
        })
    });

    assert!(
        dir.join(UI_STATE_FILE).is_file(),
        "ui-state.toml must land in the temp config dir"
    );
    let state = UiState::load(&dir).expect("loads from temp config dir");
    assert_eq!(state.reading_width, ReadingWidth::Comfortable);
    assert!(dir.starts_with(std::env::temp_dir()));
    assert_eq!(
        dir.file_name().and_then(|name| name.to_str()),
        Some("slate-md")
    );
}

/// Issue #170 (REQ-004 acceptance): the setting starts off
/// (offline-first, ADR-01) and the Settings panel's Remote images
/// rows flip it through the `set_remote_images` contract — the value
/// updates at once and persists to `ui-state.toml` in the
/// test-override config dir (the
/// `reading_width_setter_persists_to_temp_config_dir` pattern).
#[gpui::test]
fn settings_remote_images_toggle_persists(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    assert!(
        !cx.update(|_, app_cx| app.read(app_cx).remote_images),
        "the default must be offline-first"
    );

    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);

    click_probe(cx, "settings-remote-enabled");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(
        cx.update(|_, app_cx| app.read(app_cx).remote_images),
        "the Enabled row must flip the setting"
    );

    let dir = recent::config_dir().expect("config dir under test override");
    let state = UiState::load(&dir).expect("ui-state.toml saved");
    assert!(state.remote_images, "the toggle must persist");

    // The Disabled row flips back — and persists again.
    click_probe(cx, "settings-remote-disabled");
    cx.run_until_parked();
    draw_frame(&app, cx);
    assert!(!cx.update(|_, app_cx| app.read(app_cx).remote_images));
    let state = UiState::load(&dir).expect("ui-state.toml saved");
    assert!(!state.remote_images);
}

/// Issue #170 (REQ-004 acceptance): the setting restores at startup —
/// a persisted `remote_images = true` loads into the shell (the
/// reading-width restore pattern,
/// `startup_restores_persisted_reading_width`). Startup never
/// rewrites the file.
#[gpui::test]
fn startup_restores_persisted_remote_images(cx: &mut TestAppContext) {
    let isolation = ConfigIsolation::install();
    let dir = recent::config_dir().expect("config dir under test override");
    fs::write(
        dir.join(UI_STATE_FILE),
        "reading_width = \"wide\"\nremote_images = true\n",
    )
    .unwrap();

    seed_in(cx);

    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    assert!(
        cx.update(|_, app_cx| app.read(app_cx).remote_images),
        "the persisted value must load into the shell"
    );
    assert_eq!(
        UiState::load(&dir).map(|state| state.remote_images),
        Some(true),
        "startup must not rewrite state"
    );
    drop(isolation);
}
