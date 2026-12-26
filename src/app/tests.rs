use super::explorer::explorer_width;
use super::folder_menu::resolve_new_file_name;
use super::zoom_viewer::{
    ZOOM_BACKDROP, ZOOM_BACKDROP_DARK, png_dims, zoom_backdrop, zoom_body_fit, zoom_step,
};

#[test]
fn zoom_steps_in_twenty_five_percent_increments() {
    assert_eq!(zoom_step(100, 1), 125);
    assert_eq!(zoom_step(100, -1), 75);
}

#[test]
fn zoom_clamps_at_both_bounds() {
    assert_eq!(zoom_step(400, 1), 400);
    assert_eq!(zoom_step(390, 1), 400);
    assert_eq!(zoom_step(25, -1), 25);
    assert_eq!(zoom_step(30, -1), 25);
}

// ----- issue #66: inline new-file name resolution -----

#[test]
fn new_file_name_appends_md_when_the_extension_is_missing() {
    assert_eq!(resolve_new_file_name("notes").as_deref(), Some("notes.md"));
    assert_eq!(resolve_new_file_name("weekly report").as_deref(), Some("weekly report.md"));
    // Surrounding whitespace never reaches the file name.
    assert_eq!(resolve_new_file_name("  spaced  ").as_deref(), Some("spaced.md"));
}

#[test]
fn new_file_name_keeps_existing_extensions_and_separators() {
    assert_eq!(resolve_new_file_name("notes.md").as_deref(), Some("notes.md"));
    assert_eq!(resolve_new_file_name("notes.markdown").as_deref(), Some("notes.markdown"));
    // A separator is kept: finish_new_file creates the intermediate
    // folders for the nested name.
    assert_eq!(resolve_new_file_name("sub/nested").as_deref(), Some("sub/nested.md"));
}

#[test]
fn new_file_name_cancels_on_empty_input() {
    assert_eq!(resolve_new_file_name(""), None);
    assert_eq!(resolve_new_file_name("   \t "), None);
}

// ----- issue #80: chrome colors from the resolved theme -----

#[test]
fn builtin_light_theme_colors_match_the_former_chrome_constants() {
    // Acceptance: built-in light renders byte-identical to the pre-change
    // output — the resolved built-in light chrome maps to exactly the
    // values the deleted `chrome.rs` constants carried (design doc §6).
    use super::chrome::ThemeColors;
    use crate::theme::{VariantKind, builtin_for};

    let resolved = builtin_for(VariantKind::Light).resolve(VariantKind::Light);
    let colors = ThemeColors::from_resolved(&resolved);

    assert_eq!(
        colors,
        ThemeColors {
            accent: 0x2563eb,
            active_keycap_bg: 0x1d4ed8,
            active_keycap_fg: 0xdbeafe,
            active_keycap_border: 0x93c5fd,
            panel_bg: 0xfafafa,
            hairline: 0xe5e7eb,
            control_border: 0xd1d5db,
            surface: 0xffffff,
            ink: 0x374151,
            hover_wash: 0xf3f4f6,
            keycap_bg: 0xf9fafb,
            keycap_fg: 0x6b7280,
            muted: 0x9ca3af,
        }
    );
}

#[test]
fn user_theme_chrome_overrides_flow_into_theme_colors() {
    // §3.3 through the render conversion: the user's dark chrome keys
    // land as `u32`s; absent keys keep the built-in dark (§4.1) values.
    use super::chrome::ThemeColors;
    use crate::theme::{Theme, VariantKind, builtin_for};

    let toml = r##"schema = 1
id = "chrome-override"
name = "Chrome Override"

[dark.chrome]
ink = "#ff0000"
panel_bg = "#010203"
"##;
    let theme = Theme::from_toml(toml).expect("fixture validates");
    let colors = ThemeColors::from_resolved(&theme.resolve(VariantKind::Dark));

    assert_eq!(colors.ink, 0xff0000);
    assert_eq!(colors.panel_bg, 0x010203);

    let builtin =
        ThemeColors::from_resolved(&builtin_for(VariantKind::Dark).resolve(VariantKind::Dark));
    assert_eq!(colors.accent, builtin.accent);
    assert_eq!(colors.hairline, builtin.hairline);
    assert_eq!(colors.keycap_bg, builtin.keycap_bg);
    assert_eq!(colors.muted, builtin.muted);
}

#[test]
fn unparsable_chrome_color_falls_back_to_the_builtin() {
    // Only reachable for a theme resolved without `validate`; the render
    // path must degrade to the built-in value, never panic (issue #80).
    use super::chrome::ThemeColors;
    use crate::theme::{VariantKind, builtin_for};

    let builtin =
        ThemeColors::from_resolved(&builtin_for(VariantKind::Light).resolve(VariantKind::Light));
    let mut resolved = builtin_for(VariantKind::Light).resolve(VariantKind::Light);
    resolved.chrome.accent = Some("#notahex".to_string());
    let colors = ThemeColors::from_resolved(&resolved);

    assert_eq!(colors.accent, builtin.accent);
    assert_eq!(colors.surface, builtin.surface);
}

// ----- issue #98: zoom viewer geometry ---------------------------------

/// A PNG header with the IHDR width/height at bytes 16..24 — the
/// layout `png_dims` reads.
fn fake_png(w: u32, h: u32) -> Vec<u8> {
    let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    bytes.extend_from_slice(&13u32.to_be_bytes()); // IHDR length
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&w.to_be_bytes());
    bytes.extend_from_slice(&h.to_be_bytes());
    bytes.extend_from_slice(&[0u8; 8]); // rest of IHDR (unread)
    bytes
}

#[test]
fn png_dims_reads_ihdr_and_rejects_non_png() {
    assert_eq!(png_dims(&fake_png(640, 480)), Some((640, 480)));
    assert_eq!(png_dims(&fake_png(1, 1)), Some((1, 1)));
    assert_eq!(png_dims(b"not a png at all, really not"), None);
    // Truncated header: too short to hold the IHDR dimensions.
    assert_eq!(png_dims(&fake_png(9, 9)[..24]), None);
}

#[test]
fn zoom_body_fit_reserves_the_modal_chrome() {
    // 1920×1080 test display: explorer 384, mode bar 46, backdrop
    // inset 64, border 2, body padding 48, bar reserve 56.
    let fit = zoom_body_fit(1920.0, 1080.0);
    assert!((fit.width - 1422.0).abs() < 0.01, "width {}", fit.width);
    assert!((fit.height - 864.0).abs() < 0.01, "height {}", fit.height);
    // Grows with the window; never negative on a tiny one.
    let big = zoom_body_fit(2560.0, 1440.0);
    assert!(big.width > fit.width && big.height > fit.height);
    let tiny = zoom_body_fit(100.0, 100.0);
    assert!(tiny.width >= 1.0 && tiny.height >= 1.0);
}

#[test]
fn explorer_width_clamps_the_fraction() {
    // The shared formula `main_split` and `zoom_body_fit` read.
    assert!((explorer_width(1920.0) - 384.0).abs() < 0.01);
    assert!((explorer_width(400.0) - 160.0).abs() < 0.01);
    assert!((explorer_width(4000.0) - 480.0).abs() < 0.01);
}

// ----- issue #133: theme-following zoom viewer canvas and backdrop ----

#[test]
fn zoom_backdrop_follows_the_active_variant() {
    // Design §5.3: light keeps the mockup's gray-900 at 55%
    // (0x1118278C); the dark scrim is the mockup's darker
    // `rgba(10, 12, 16, 0.72)` = 0x0A0C10B8, so the dimmed column
    // keeps its contrast on dark surfaces.
    use crate::theme::VariantKind;

    assert_eq!(zoom_backdrop(VariantKind::Light), ZOOM_BACKDROP);
    assert_eq!(ZOOM_BACKDROP, 0x1118278C);
    assert_eq!(zoom_backdrop(VariantKind::Dark), ZOOM_BACKDROP_DARK);
    assert_eq!(ZOOM_BACKDROP_DARK, 0x0A0C10B8);
    assert_ne!(
        zoom_backdrop(VariantKind::Light),
        zoom_backdrop(VariantKind::Dark)
    );
}

#[test]
fn zoom_body_canvas_matches_the_inline_figure_card() {
    // Design §5.3: the modal body paints `Palette::for_variant(v).bg`
    // — the same value the inline `figure_card()` card face paints
    // (#132) — for the active variant. Built-ins: light stays the old
    // hardcoded white; dark is the seamless dark canvas. A custom
    // theme's canvas follows its `preview.bg`, which can differ from
    // both its chrome `surface` and the built-in palette (the reason
    // the body reads the preview palette, not `ThemeColors`).
    use crate::markdown_render::Palette;
    use crate::theme::{Theme, VariantKind};

    assert_eq!(Palette::for_variant(VariantKind::Light).bg, 0xffffff);
    assert_eq!(
        Palette::for_variant(VariantKind::Dark).bg,
        Palette::dark().bg
    );

    let toml = r##"schema = 1
id = "zoom133"
name = "Zoom 133"

[dark.preview]
bg = "#101418"
"##;
    let theme = Theme::from_toml(toml).expect("fixture validates");
    let palette = Palette::from_resolved(&theme.resolve(VariantKind::Dark));
    assert_eq!(palette.bg, 0x101418);
    assert_ne!(palette.bg, Palette::dark().bg);
    assert!(palette.dark);
}
