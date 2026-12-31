//! Schema 1/2 parsing, round-trips, and structural-rejection tests.

use super::*;

#[test]
fn schema_one_round_trips_through_serialization() {
    let theme = Theme::from_toml(FULL_THEME).expect("valid schema-1 theme");
    let out = toml::to_string(&theme).expect("serialize");
    let again = Theme::from_toml(&out).expect("re-parse");
    assert_eq!(theme, again);
    assert_eq!(again.schema, SCHEMA_VERSION);
    assert!(again.meta.is_none() && again.typography.is_none() && again.source.is_none());
}

#[test]
fn valid_theme_with_both_variants_parses() {
    let theme = Theme::from_toml(FULL_THEME).expect("valid theme");
    assert_eq!(theme.schema, SCHEMA_VERSION);
    assert_eq!(theme.id, "nord");
    assert_eq!(theme.name, "Nord");
    let light = theme.light.as_ref().expect("light variant");
    assert_eq!(
        light.preview.as_ref().unwrap().ink.as_deref(),
        Some("#1f2937")
    );
    assert_eq!(light.syntax.as_ref().unwrap().0.len(), 6);
    let dark = theme.dark.as_ref().expect("dark variant");
    assert_eq!(
        dark.chrome.as_ref().unwrap().panel_bg.as_deref(),
        Some("#1a1c22")
    );
    assert!(dark.preview.as_ref().unwrap().accent.is_none());
    assert!(validate(&theme).is_empty());
}

#[test]
fn dark_only_theme_is_valid() {
    let theme = Theme::from_toml(
        r##"
schema = 1
id = "dark-only"
name = "Dark Only"
[dark.preview]
bg = "#111827"
"##,
    )
    .expect("dark-only theme is valid");
    assert!(theme.light.is_none());
    assert!(theme.dark.is_some());
    assert!(validate(&theme).is_empty());
}

#[test]
fn light_only_theme_is_valid() {
    let theme = Theme::from_toml(
        r##"
schema = 1
id = "light-only"
name = "Light Only"
[light.preview]
bg = "#ffffff"
"##,
    )
    .expect("light-only theme is valid");
    assert!(theme.light.is_some());
    assert!(theme.dark.is_none());
}

#[test]
fn theme_without_any_variant_is_rejected() {
    let errors = Theme::from_toml(
        r##"
schema = 1
id = "empty"
name = "Empty"
"##,
    )
    .expect_err("neither variant must be rejected");
    assert!(
        errors
            .iter()
            .any(|e| e.contains("at least one of [light] or [dark]")),
        "{errors:?}"
    );
}

#[test]
fn empty_variant_table_is_valid_and_resolves_to_builtins() {
    let theme = Theme::from_toml(
        r##"
schema = 1
id = "stub"
name = "Stub"
[light]
"##,
    )
    .expect("a present-but-empty [light] is valid (all blocks fall back)");
    let resolved = theme.resolve(VariantKind::Light);
    let builtin = builtin_preview_light();
    assert_eq!(resolved.preview, builtin);
}

#[test]
fn bad_color_is_rejected_with_field_path() {
    let errors = Theme::from_toml(
        r##"
schema = 1
id = "bad"
name = "Bad"
[dark.chrome]
panel_bg = "#12345"
"##,
    )
    .expect_err("bad color must be rejected");
    assert!(
        errors.iter().any(|e| e.contains("dark.chrome.panel_bg")),
        "{errors:?}"
    );
}

#[test]
fn bad_colors_in_every_block_carry_paths() {
    let errors = Theme::from_toml(
        r##"
schema = 1
id = "bad"
name = "Bad"
[light.preview]
bg = "ffffff"
[light.editor]
caret = "#gggggg"
[light.syntax]
comment = "#1234567"
"##,
    )
    .expect_err("all three blocks must be validated");
    assert!(
        errors.iter().any(|e| e.contains("light.preview.bg")),
        "{errors:?}"
    );
    assert!(
        errors.iter().any(|e| e.contains("light.editor.caret")),
        "{errors:?}"
    );
    assert!(
        errors.iter().any(|e| e.contains("light.syntax.comment")),
        "{errors:?}"
    );
}

#[test]
fn missing_schema_is_rejected() {
    let errors = Theme::from_toml(
        r##"
id = "no-schema"
name = "No Schema"
[light]
"##,
    )
    .expect_err("missing schema must be rejected");
    assert!(
        errors.iter().any(|e| e.contains("missing field `schema`")),
        "{errors:?}"
    );
}

#[test]
fn unknown_schema_version_is_rejected() {
    let errors = Theme::from_toml(
        r##"
schema = 99
id = "future"
name = "Future"
[light]
"##,
    )
    .expect_err("unknown schema version must be rejected");
    assert!(
        errors.iter().any(|e| e.starts_with("schema:")
            && e.contains("unsupported schema version 99")
            && e.contains("schema 1 or 2")),
        "{errors:?}"
    );
}

// ----- issue #144: schema-2 manifest (REQ-001/REQ-002) -----

#[test]
fn schema_two_parses_with_all_v2_tables() {
    let theme = Theme::from_toml(&schema_two_manifest()).expect("valid schema-2 manifest");
    assert_eq!(theme.schema, SCHEMA_V2);
    let meta = theme.meta.expect("meta table");
    assert_eq!(meta.author.as_deref(), Some("Jane Doe"));
    assert_eq!(meta.version.as_deref(), Some("1.0.0"));
    assert_eq!(meta.license.as_deref(), Some("MIT"));
    assert_eq!(meta.min_slate_version.as_deref(), Some("0.3.0"));
    assert_eq!(
        meta.tags,
        Some(vec!["dark".to_string(), "nord".to_string()])
    );
    let typography = theme.typography.expect("typography table");
    assert_eq!(typography.body_font.as_deref(), Some("Inter"));
    assert_eq!(typography.mono_font.as_deref(), Some("JetBrains Mono"));
    assert_eq!(typography.body_size_px, Some(16.0));
    assert_eq!(typography.line_height, Some(1.6));
    let source = theme.source.expect("source table");
    assert_eq!(source.provider.as_deref(), Some("github"));
    assert_eq!(source.repo.as_deref(), Some("janedoe/nord-slate-theme"));
    assert_eq!(source.r#ref.as_deref(), Some("v1.0.0"));
    assert_eq!(source.path.as_deref(), Some("nord-slate.slate-theme.toml"));
}

#[test]
fn schema_two_round_trips_through_serialization() {
    let theme = Theme::from_toml(&schema_two_manifest()).expect("valid schema-2 manifest");
    let out = toml::to_string(&theme).expect("serialize");
    let again = Theme::from_toml(&out).expect("re-parse");
    assert_eq!(theme, again);
    assert_eq!(again.schema, SCHEMA_V2);
    assert!(again.meta.is_some() && again.typography.is_some() && again.source.is_some());
}

#[test]
fn schema_two_accepts_each_v2_table_alone() {
    for (extra, present) in [
        ("[meta]\nauthor = \"Solo\"\n", "meta"),
        ("[typography]\nbody_font = \"Inter\"\n", "typography"),
        ("[source]\nprovider = \"github\"\n", "source"),
    ] {
        let toml = format!("schema = 2\nid = \"solo\"\nname = \"Solo\"\n[light]\n{extra}");
        let theme = Theme::from_toml(&toml).unwrap_or_else(|e| panic!("{present}: {e:?}"));
        assert_eq!(theme.schema, 2);
    }
    // and with none of them
    Theme::from_toml("schema = 2\nid = \"bare\"\nname = \"Bare\"\n[light]\n")
        .expect("bare schema-2 manifest");
}

#[test]
fn schema_two_preserves_color_resolution_fallbacks() {
    let theme = Theme::from_toml(&schema_two_manifest()).expect("valid schema-2 manifest");
    // absent [dark] → built-in dark in full, exactly as for schema 1
    let resolved = theme.resolve(VariantKind::Dark);
    let builtin = builtin_dark().resolve(VariantKind::Dark);
    assert_eq!(resolved.preview.bg, builtin.preview.bg);
    // present [light] block still wins over the built-in
    let light = theme.resolve(VariantKind::Light);
    assert_eq!(light.preview.bg.as_deref(), Some("#ffffff"));
}

#[test]
fn v2_tables_under_schema_one_are_rejected_with_a_hint() {
    let errors = Theme::from_toml(
        r##"
schema = 1
id = "mixed"
name = "Mixed"
[meta]
author = "Someone"
[typography]
body_font = "Inter"
[source]
provider = "github"
[light]
"##,
    )
    .expect_err("v2 tables under schema 1 must be rejected");
    for field in ["meta", "typography", "source"] {
        assert!(
            errors
                .iter()
                .any(|e| e == &format!("{field}: requires schema = 2")),
            "{field} hint missing in {errors:?}"
        );
    }
}

#[test]
fn unknown_keys_in_v2_tables_are_rejected_with_field_paths() {
    let errors = Theme::from_toml(
        r##"
schema = 2
id = "typos"
name = "Typos"
[meta]
authr = "Someone"
[typography]
bodysize = 15
[source]
repositor = "x/y"
[light]
"##,
    )
    .expect_err("unknown v2 keys must be rejected");
    assert!(
        errors.iter().any(|e| e.contains("meta.authr: unknown key")),
        "{errors:?}"
    );
    assert!(
        errors
            .iter()
            .any(|e| e.contains("typography.bodysize: unknown key")),
        "{errors:?}"
    );
    assert!(
        errors
            .iter()
            .any(|e| e.contains("source.repositor: unknown key")),
        "{errors:?}"
    );
}

#[test]
fn malformed_toml_is_rejected() {
    let errors = Theme::from_toml("schema = ").expect_err("malformed TOML");
    assert!(errors[0].contains("invalid TOML"), "{errors:?}");
}
