use super::{highlighted_runs, Run};


fn texts(runs: &[Run]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect()
}

#[test]
fn missing_info_renders_plain() {
    let runs = highlighted_runs("# heading\n", None, 0x111111, false);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].color, 0x111111);
    assert_eq!(runs[0].text, "# heading\n");
}

#[test]
fn unknown_language_falls_back_to_plain() {
    let runs = highlighted_runs("whatever()", Some("nosuchlang-zzz"), 0x222222, true);
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].color, 0x222222);
    assert_eq!(runs[0].text, "whatever()");
}

#[test]
fn known_language_highlighted_case_insensitively() {
    // Name, capitalized name, and file extension all resolve.
    for token in ["rust", "Rust", "rs"] {
        let runs =
            highlighted_runs("fn main() {\n    let x = 1;\n}\n", Some(token), 0x000000, false);
        assert!(runs.len() > 1, "token {token}: expected multiple runs");
        assert!(
            runs.iter().any(|r| r.color != 0x000000),
            "token {token}: expected a theme color"
        );
    }
}

#[test]
fn runs_reconstruct_the_source_exactly() {
    let text = "fn main() {}\nlet y = 2;\n";
    let runs = highlighted_runs(text, Some("rust"), 0x000000, false);
    assert_eq!(texts(&runs), text);
}

#[test]
fn info_string_uses_only_its_first_token() {
    // "rust doubled" still highlights as Rust (first token wins).
    let runs = highlighted_runs("fn main() {}", Some("rust doubled"), 0x000000, false);
    assert!(runs.len() > 1);
}

#[test]
fn highlighted_runs_cache_is_transparent() {
    // Issue #58: cache hits must return runs identical to a fresh
    // highlight, and the lowercased token normalization must share
    // exactly one entry per resolved language.
    let text = "fn main() {}\nlet y = 2;\n";
    let first = highlighted_runs(text, Some("rust"), 0x000000, false);
    let again = highlighted_runs(text, Some("rust"), 0x000000, false);
    assert_eq!(first, again);
    // "Rust" normalizes to the same cache entry as "rust".
    let capped = highlighted_runs(text, Some("Rust"), 0x000000, false);
    assert_eq!(first, capped);
    // A different ink color is a different key — no stale reuse. The
    // "\n" separator runs always carry `plain`, so the vectors must
    // differ; the repeat call then proves the second key caches too.
    let other_ink = highlighted_runs(text, Some("rust"), 0xffffff, false);
    assert_ne!(first, other_ink);
    assert_eq!(other_ink, highlighted_runs(text, Some("rust"), 0xffffff, false));
    // Source fidelity survives the cache round trip.
    assert_eq!(texts(&first), text);
}

// ----- issue #80: the preview palette from the resolved theme -----

#[test]
fn palette_for_variant_is_byte_identical_to_the_builtin_palettes() {
    // Acceptance: built-in light renders byte-identical to the pre-change
    // output; built-in dark keeps the §6 dark palette (pinned to
    // `Palette::dark()` by the `theme.rs` fidelity guard).
    use super::Palette;
    use crate::theme::VariantKind;

    assert_eq!(Palette::for_variant(VariantKind::Light), Palette::light());
    assert_eq!(Palette::for_variant(VariantKind::Dark), Palette::dark());
}

#[test]
fn palette_from_resolved_applies_user_overrides_and_keeps_the_rest_builtin() {
    use super::Palette;
    use crate::theme::{Theme, VariantKind};

    // `"#` inside the fixture: `r##"…"##` so the hex quotes never end
    // the raw string early.
    let toml = r##"schema = 1
id = "override-test"
name = "Override Test"

[light.preview]
bg = "#123456"
ink = "#654321"
"##;
    let theme = Theme::from_toml(toml).expect("fixture validates");
    let palette = Palette::from_resolved(&theme.resolve(VariantKind::Light));

    assert_eq!(palette.bg, 0x123456);
    assert_eq!(palette.ink, 0x654321);
    // Absent keys resolve to the built-in light values (§3.3).
    let builtin = Palette::light();
    assert_eq!(palette.accent, builtin.accent);
    assert_eq!(palette.border, builtin.border);
    assert_eq!(palette.table_head_bg, builtin.table_head_bg);
    assert!(!palette.dark);
}

#[test]
fn palette_from_resolved_falls_back_on_unparsable_color() {
    // Only reachable for a theme resolved without `validate`; the render
    // path must degrade to the built-in value, never panic (issue #80).
    use super::Palette;
    use crate::theme::{VariantKind, builtin_for};

    let mut resolved = builtin_for(VariantKind::Dark).resolve(VariantKind::Dark);
    resolved.preview.bg = Some("#zzzzzz".to_string());
    let palette = Palette::from_resolved(&resolved);

    assert_eq!(palette.bg, Palette::dark().bg);
    assert!(palette.dark);
}

// ----- issue #146: the theme typography scaling -----

#[test]
fn scaled_px_is_the_identity_at_the_builtin_body_size() {
    // An omitted `[typography]` resolves to the built-in 16px/1.85 —
    // the heading ladder and the body leading must not move.
    use super::{body_line_height_px, scaled_px};
    use crate::theme::ResolvedTypography;

    let typo = ResolvedTypography::default();
    assert_eq!(scaled_px(30.0, &typo), 30.0);
    assert_eq!(scaled_px(22.0, &typo), 22.0);
    assert_eq!(scaled_px(13.0, &typo), 13.0);
    assert_eq!(body_line_height_px(&typo), 29.6);
}

#[test]
fn scaled_px_scales_the_heading_ladder_proportionally() {
    // `body_size_px` scales the ladder proportionally (24/16 = 1.5) and
    // the body line height is the size × multiplier.
    use super::{body_line_height_px, scaled_px};
    use crate::theme::ResolvedTypography;

    let typo = ResolvedTypography {
        body_size_px: 24.0,
        line_height: 2.0,
        ..ResolvedTypography::default()
    };
    assert_eq!(scaled_px(30.0, &typo), 45.0);
    assert_eq!(scaled_px(16.0, &typo), 24.0);
    assert_eq!(scaled_px(13.0, &typo), 19.5);
    assert_eq!(body_line_height_px(&typo), 48.0);
}
