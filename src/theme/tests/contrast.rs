//! Contrast-warning and guide-template tests.

use super::*;

#[test]
fn contrast_warnings_are_warnings_not_errors() {
    // Low-contrast preview: parses fine (warnings never block), and
    // every failing pair is reported on the resolved variant.
    let theme = Theme::from_toml(
        r##"
schema = 1
id = "low-contrast"
name = "Low Contrast"
[light.preview]
bg = "#888888"
ink = "#999999"
code_bg = "#8a8a8a"
code_ink = "#909090"
accent = "#8f8f8f"
"##,
    )
    .expect("low contrast must not be an error");
    let warnings = theme.resolve(VariantKind::Light).contrast_warnings();
    assert_eq!(warnings.len(), 3, "{warnings:?}");
    assert!(warnings[0].contains("ink/bg"), "{warnings:?}");
    assert!(warnings[1].contains("code_ink/code_bg"), "{warnings:?}");
    assert!(warnings[2].contains("accent/bg"), "{warnings:?}");
    assert!(
        warnings[0].contains("below the WCAG AA 4.5:1"),
        "{warnings:?}"
    );

    // The built-ins are readable by construction: no warnings.
    assert!(
        builtin_light()
            .resolve(VariantKind::Light)
            .contrast_warnings()
            .is_empty()
    );
    assert!(
        builtin_dark()
            .resolve(VariantKind::Dark)
            .contrast_warnings()
            .is_empty()
    );
}

#[test]
fn contrast_warnings_follow_the_resolved_variant() {
    // A dark-only theme resolving Light shows built-in light preview —
    // warnings must be computed on the resolved colors.
    let theme = Theme::from_toml(
        r##"
schema = 1
id = "dark-only-low"
name = "Dark Only Low"
[dark.preview]
bg = "#888888"
ink = "#999999"
"##,
    )
    .expect("valid");
    assert!(
        theme
            .resolve(VariantKind::Light)
            .contrast_warnings()
            .is_empty()
    );
    assert!(
        !theme
            .resolve(VariantKind::Dark)
            .contrast_warnings()
            .is_empty()
    );
}

#[test]
fn contrast_ratio_knows_wcag_reference_values() {
    // WCAG reference: black/white = 21:1; identical = 1:1.
    let black = hex("#000000");
    let white = hex("#ffffff");
    assert!((contrast_ratio(black, white) - 21.0).abs() < 0.01);
    assert!((contrast_ratio(white, white) - 1.0).abs() < 0.0001);
}

/// Issue #149: the starter template of the authoring & sharing
/// guide (`docs/features/theme-customization/GUIDE.md`, §2) must
/// stay valid — a broken template in the documentation would
/// mislead every theme author. The text mirrors the guide
/// verbatim; keep both in sync when editing either.
#[test]
fn guide_starter_template_is_valid() {
    const GUIDE_TEMPLATE: &str = r##"schema = 2
id = "my-theme"
name = "My Theme"

[meta]
author = "Jane Doe"
version = "1.0.0"
description = "A calm, low-contrast palette for long-form Markdown."
license = "MIT"
repository = "https://github.com/janedoe/my-theme"
tags = ["calm", "low-contrast"]

[typography]
body_font = "Inter"
heading_font = "Inter"
mono_font = "JetBrains Mono"
body_size_px = 16.0
line_height = 1.6

[light]

[light.preview]
bg = "#fbfbfa"
ink = "#24292f"
code_bg = "#f3f4f6"
code_ink = "#111827"

[light.chrome]
accent = "#0969da"

[dark]

[dark.preview]
bg = "#0d1117"
ink = "#e6edf3"
code_bg = "#161b22"
code_ink = "#e6edf3"

[dark.chrome]
accent = "#58a6ff"
"##;
    let theme =
        Theme::from_toml(GUIDE_TEMPLATE).expect("the guide's starter template must be valid");
    assert_eq!(theme.schema, SCHEMA_V2);
    assert_eq!(theme.id, "my-theme");
    assert_eq!(theme.name, "My Theme");
    assert!(theme.meta.is_some(), "the template demonstrates [meta]");
    assert!(
        theme.typography.is_some(),
        "the template demonstrates [typography]"
    );
    assert!(theme.light.is_some() && theme.dark.is_some());
    // The template must also resolve cleanly (no crash, no panic).
    let _ = theme.resolve(VariantKind::Light);
    let _ = theme.resolve(VariantKind::Dark);
}
