// Import by name — no `use super::*;`: the parent's `use super::*;`
// (app.rs → `gpui::*`) re-exports gpui's `test` attribute macro,
// and a glob here would make every plain `#[test]` resolve back to
// `#[gpui::test]` (the headless_tests.rs import-rule rationale).
use super::helpers::{
    apply_color_override, apply_meta_field, apply_typography_field, field_value_for,
    is_field_overridden, normalize_color, resolved_colors, sha256_hex, upgrade_schema_to_v2,
};
use super::state::{
    CHROME_KEYS, ColorBlock, CustomizerSection, EDITOR_KEYS, PREVIEW_KEYS, color_field_ids,
    default_expanded_sections, static_field_ids,
};
use crate::theme::{self, Meta, SCHEMA_V2, Theme, Typography, VariantKind};

/// A minimal schema-1 theme with one light chrome override.
fn base_theme() -> Theme {
    Theme::from_toml(
        "schema = 1\nid = \"t\"\nname = \"T\"\n\n[light]\n\n[light.chrome]\naccent = \"#111111\"\n",
    )
    .expect("valid fixture")
}

#[test]
fn upgrade_schema_only_when_v2_fields_present() {
    let mut plain = base_theme();
    upgrade_schema_to_v2(&mut plain);
    assert_eq!(plain.schema, 1);

    let mut with_typography = base_theme();
    with_typography.typography = Some(Typography {
        body_font: Some("Inter".to_string()),
        ..Default::default()
    });
    upgrade_schema_to_v2(&mut with_typography);
    assert_eq!(with_typography.schema, 2);

    let mut with_meta = base_theme();
    with_meta.meta = Some(Meta::default());
    upgrade_schema_to_v2(&mut with_meta);
    assert_eq!(with_meta.schema, 2);

    let mut already_v2 = base_theme();
    already_v2.schema = SCHEMA_V2;
    upgrade_schema_to_v2(&mut already_v2);
    assert_eq!(already_v2.schema, 2);
}

#[test]
fn normalize_color_forms() {
    assert_eq!(
        normalize_color("#2E3440").unwrap(),
        Some("#2e3440".to_string())
    );
    assert_eq!(
        normalize_color(" 2e3440 ").unwrap(),
        Some("#2e3440".to_string())
    );
    assert_eq!(normalize_color("").unwrap(), None);
    assert_eq!(normalize_color("   ").unwrap(), None);
    assert!(normalize_color("not-a-color").is_err());
    assert!(normalize_color("#12345").is_err());
}

#[test]
fn sha256_hex_matches_the_known_vector() {
    let digest = sha256_hex(b"abc");
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(
        hex,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn color_override_roundtrip_and_variant_isolation() {
    let mut draft = base_theme();
    apply_color_override(
        &mut draft,
        VariantKind::Dark,
        ColorBlock::Chrome,
        "accent",
        Some("#ff0000".to_string()),
    );
    // The dark override landed; the light variant is untouched.
    let dark = draft.dark.as_ref().expect("dark variant created");
    let dark_chrome = dark.chrome.as_ref().expect("dark chrome created");
    assert_eq!(dark_chrome.accent.as_deref(), Some("#ff0000"));
    let light = draft.light.as_ref().expect("light variant kept");
    let light_chrome = light.chrome.as_ref().expect("light chrome kept");
    assert_eq!(light_chrome.accent.as_deref(), Some("#111111"));

    // The resolved map shows the override for dark and the built-in
    // elsewhere; clearing falls back.
    let resolved = draft.resolve(VariantKind::Dark);
    let map = resolved_colors(&resolved, ColorBlock::Chrome);
    assert_eq!(map.get("accent").map(String::as_str), Some("#ff0000"));
    apply_color_override(
        &mut draft,
        VariantKind::Dark,
        ColorBlock::Chrome,
        "accent",
        None,
    );
    let resolved = draft.resolve(VariantKind::Dark);
    let map = resolved_colors(&resolved, ColorBlock::Chrome);
    assert_ne!(map.get("accent").map(String::as_str), Some("#ff0000"));
}

#[test]
fn syntax_and_typography_and_meta_overrides() {
    let mut draft = base_theme();
    apply_color_override(
        &mut draft,
        VariantKind::Light,
        ColorBlock::Syntax,
        "keyword",
        Some("#abcdef".to_string()),
    );
    apply_typography_field(&mut draft, "body_font", Some("Inter".to_string()));
    apply_typography_field(&mut draft, "body_size_px", Some("18".to_string()));
    apply_meta_field(&mut draft, "author", Some("Jane".to_string()));

    let syntax = draft.light.as_ref().unwrap().syntax.as_ref().unwrap();
    assert_eq!(syntax.0.get("keyword").map(String::as_str), Some("#abcdef"));
    let typography = draft.typography.as_ref().unwrap();
    assert_eq!(typography.body_font.as_deref(), Some("Inter"));
    assert_eq!(typography.body_size_px, Some(18.0));
    assert_eq!(draft.meta.as_ref().unwrap().author.as_deref(), Some("Jane"));
    // validate accepts the upgraded draft.
    upgrade_schema_to_v2(&mut draft);
    assert!(theme::validate(&draft).is_empty());
}

#[test]
fn key_tables_and_field_ids_are_complete() {
    assert_eq!(PREVIEW_KEYS.len(), 12);
    assert_eq!(CHROME_KEYS.len(), 13);
    assert_eq!(EDITOR_KEYS.len(), 8);
    let preview = color_field_ids(ColorBlock::Preview);
    assert_eq!(preview.len(), 12);
    assert!(preview.contains(&"preview:bg".to_string()));
    let chrome = color_field_ids(ColorBlock::Chrome);
    assert!(chrome.contains(&"chrome:active_line_number".to_string()) == false);
    assert!(chrome.contains(&"chrome:muted".to_string()));
    let editor = color_field_ids(ColorBlock::Editor);
    assert!(editor.contains(&"editor:active_line_number".to_string()));
    // The static id list carries name + 5 typography + 3 meta + 33 colors.
    assert_eq!(static_field_ids().len(), 1 + 5 + 3 + 33);
}

#[test]
fn field_value_reads_draft_and_defaults() {
    let draft = base_theme();
    assert_eq!(field_value_for(&draft, VariantKind::Light, "name"), "T");
    assert_eq!(
        field_value_for(&draft, VariantKind::Light, "typography:body_size_px"),
        theme::DEFAULT_BODY_SIZE_PX.to_string()
    );
    assert_eq!(
        field_value_for(&draft, VariantKind::Light, "typography:line_height"),
        theme::DEFAULT_LINE_HEIGHT.to_string()
    );
    assert_eq!(
        field_value_for(&draft, VariantKind::Light, "meta:author"),
        ""
    );
    assert_eq!(
        field_value_for(&draft, VariantKind::Light, "chrome:accent"),
        "#111111",
        "the light override shows for the light variant"
    );
    // The same override is not visible through the dark variant.
    assert_ne!(
        field_value_for(&draft, VariantKind::Dark, "chrome:accent"),
        "#111111"
    );
}

#[test]
fn default_accordion_opens_typography_and_preview() {
    let expanded = default_expanded_sections();
    assert!(expanded.contains(&CustomizerSection::Typography));
    assert!(expanded.contains(&CustomizerSection::Preview));
    assert!(!expanded.contains(&CustomizerSection::Chrome));
    assert!(!expanded.contains(&CustomizerSection::Editor));
    assert!(!expanded.contains(&CustomizerSection::Syntax));
    assert!(!expanded.contains(&CustomizerSection::Details));
}

#[test]
fn field_override_detects_explicit_values_only() {
    let mut draft = base_theme();
    assert!(is_field_overridden(
        &draft,
        VariantKind::Light,
        "chrome:accent"
    ));
    assert!(!is_field_overridden(
        &draft,
        VariantKind::Light,
        "chrome:muted"
    ));
    assert!(!is_field_overridden(
        &draft,
        VariantKind::Dark,
        "chrome:accent"
    ));
    assert!(!is_field_overridden(
        &draft,
        VariantKind::Light,
        "typography:body_font"
    ));
    apply_typography_field(&mut draft, "body_font", Some("Inter".to_string()));
    assert!(is_field_overridden(
        &draft,
        VariantKind::Light,
        "typography:body_font"
    ));
    apply_color_override(
        &mut draft,
        VariantKind::Light,
        ColorBlock::Syntax,
        "keyword",
        Some("#abcdef".to_string()),
    );
    assert!(is_field_overridden(
        &draft,
        VariantKind::Light,
        "syntax:keyword"
    ));
    apply_color_override(
        &mut draft,
        VariantKind::Light,
        ColorBlock::Chrome,
        "accent",
        None,
    );
    assert!(!is_field_overridden(
        &draft,
        VariantKind::Light,
        "chrome:accent"
    ));
    assert_eq!(
        field_value_for(&draft, VariantKind::Light, "chrome:accent"),
        "#2563eb",
        "clearing the override restores the built-in light accent"
    );
}
