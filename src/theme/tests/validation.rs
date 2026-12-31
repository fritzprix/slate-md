//! Warning, bounds, field-path, and SemVer-helper validation tests.

use super::*;

#[test]
fn invalid_semver_is_rejected_with_field_paths() {
    for bad in [
        "1.0", "v1.0.0", "01.2.3", "1.0.0.0", "1.0.0-", "1.0.0+", "abc", "1.0.0-01",
    ] {
        let toml = format!(
            "schema = 2\nid = \"semver\"\nname = \"Semver\"\n[meta]\nversion = \"{bad}\"\n[light]\n"
        );
        let errors = Theme::from_toml(&toml)
            .err()
            .unwrap_or_else(|| panic!("{bad:?} must be rejected"));
        assert!(
            errors
                .iter()
                .any(|e| e.starts_with("meta.version: invalid SemVer")),
            "{bad:?}: {errors:?}"
        );
    }
    // min_slate_version follows the same rule
    let errors = Theme::from_toml(
        "schema = 2\nid = \"msv\"\nname = \"Msv\"\n[meta]\nmin_slate_version = \"2\"\n[light]\n",
    )
    .err()
    .expect("invalid min_slate_version must be rejected");
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with("meta.min_slate_version: invalid SemVer")),
        "{errors:?}"
    );
}

#[test]
fn typography_bounds_are_enforced() {
    for bad in ["10.9", "28.1", "9.0", "40.0"] {
        let toml = format!(
            "schema = 2\nid = \"size\"\nname = \"Size\"\n[typography]\nbody_size_px = {bad}\n[light]\n"
        );
        let errors = Theme::from_toml(&toml)
            .err()
            .unwrap_or_else(|| panic!("{bad} unexpectedly accepted"));
        assert!(
            errors
                .iter()
                .any(|e| e.starts_with("typography.body_size_px:") && e.contains("out of range")),
            "{bad}: {errors:?}"
        );
    }
    for good in ["11.0", "28.0", "16.5"] {
        let toml = format!(
            "schema = 2\nid = \"size\"\nname = \"Size\"\n[typography]\nbody_size_px = {good}\n[light]\n"
        );
        Theme::from_toml(&toml).unwrap_or_else(|e| panic!("{good}: {e:?}"));
    }
    for bad in ["1.05", "2.21", "0.5"] {
        let toml = format!(
            "schema = 2\nid = \"lh\"\nname = \"Lh\"\n[typography]\nline_height = {bad}\n[light]\n"
        );
        let errors = Theme::from_toml(&toml)
            .err()
            .unwrap_or_else(|| panic!("{bad} unexpectedly accepted"));
        assert!(
            errors
                .iter()
                .any(|e| e.starts_with("typography.line_height:") && e.contains("out of range")),
            "{bad}: {errors:?}"
        );
    }
    for good in ["1.1", "2.2", "1.6"] {
        let toml = format!(
            "schema = 2\nid = \"lh\"\nname = \"Lh\"\n[typography]\nline_height = {good}\n[light]\n"
        );
        Theme::from_toml(&toml).unwrap_or_else(|e| panic!("{good}: {e:?}"));
    }
    // non-finite values (programmatic: TOML syntax varies)
    let mut theme = Theme::from_toml("schema = 2\nid = \"nan\"\nname = \"N\"\n[light]\n").unwrap();
    theme.typography = Some(Typography {
        body_size_px: Some(f32::NAN),
        line_height: Some(f32::INFINITY),
        ..Default::default()
    });
    let errors = validate(&theme);
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with("typography.body_size_px:") && e.contains("not a finite")),
        "{errors:?}"
    );
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with("typography.line_height:") && e.contains("not a finite")),
        "{errors:?}"
    );
}

#[test]
fn newer_min_slate_version_warns_without_failing() {
    let theme = Theme::from_toml(
            "schema = 2\nid = \"future\"\nname = \"Future\"\n[meta]\nmin_slate_version = \"99.0.0\"\n[light]\n",
        )
        .expect("the warning must not fail validation");
    let warnings = compatibility_warnings(&theme);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    match &warnings[0] {
        ValidationWarning::MinSlateVersionNewer { requested, running } => {
            assert_eq!(requested, "99.0.0");
            assert_eq!(running, SLATE_VERSION);
            assert!(warnings[0].to_string().contains("99.0.0"));
        }
        other => panic!("unexpected warning: {other:?}"),
    }
    // equal or older → no warning (a prerelease of the running
    // core still does not outrank the release)
    for version in ["0.0.1", "0.1.0", "0.4.0", "0.4.0-rc.1"] {
        let toml = format!(
            "schema = 2\nid = \"old\"\nname = \"Old\"\n[meta]\nmin_slate_version = \"{version}\"\n[light]\n"
        );
        let theme = Theme::from_toml(&toml).unwrap();
        assert!(
            compatibility_warnings(&theme).is_empty(),
            "{version} must not warn"
        );
    }
    // themes without [meta] → no warning
    let plain =
        Theme::from_toml("schema = 2\nid = \"plain\"\nname = \"Plain\"\n[light]\n").unwrap();
    assert!(compatibility_warnings(&plain).is_empty());
}

#[test]
fn missing_fonts_warn_without_failing() {
    let theme = Theme::from_toml(
            "schema = 2\nid = \"fonts\"\nname = \"Fonts\"\n[typography]\nbody_font = \"NoSuch Serif\"\nmono_font = \"\"\n[light]\n",
        )
        .expect("the warning must not fail validation");
    let warnings = font_warnings(&theme, &|_| false);
    assert_eq!(
        warnings.len(),
        1,
        "blank mono_font must not warn: {warnings:?}"
    );
    match &warnings[0] {
        ValidationWarning::MissingFont {
            field,
            requested,
            fallback,
        } => {
            assert_eq!(*field, "typography.body_font");
            assert_eq!(requested, "NoSuch Serif");
            assert!(fallback.contains("serif"), "{fallback}");
        }
        other => panic!("unexpected warning: {other:?}"),
    }
    // host has everything installed → no warnings
    assert!(font_warnings(&theme, &|_| true).is_empty());
    // themes without [typography] → no warnings
    let plain =
        Theme::from_toml("schema = 2\nid = \"plain\"\nname = \"Plain\"\n[light]\n").unwrap();
    assert!(font_warnings(&plain, &|_| false).is_empty());
}

#[test]
fn resolved_typography_falls_back_to_built_in_defaults() {
    // schema-1 theme without typography → pure defaults
    let plain = Theme::from_toml("schema = 1\nid = \"plain\"\nname = \"Plain\"\n[light]\n")
        .expect("valid schema-1 theme");
    assert_eq!(plain.resolve_typography(), ResolvedTypography::default());
    assert_eq!(DEFAULT_BODY_SIZE_PX, 16.0);
    assert_eq!(DEFAULT_LINE_HEIGHT, 1.85);

    // partial [typography]: present keys (trimmed) win, rest default
    let theme = Theme::from_toml(
            "schema = 2\nid = \"partial\"\nname = \"Partial\"\n[typography]\nbody_font = \"  Inter  \"\nbody_size_px = 18.0\n[light]\n",
        )
        .expect("valid");
    let resolved = theme.resolve_typography();
    assert_eq!(resolved.body_font, "Inter");
    assert_eq!(resolved.body_size_px, 18.0);
    assert_eq!(resolved.heading_font, "");
    assert_eq!(resolved.mono_font, "");
    assert_eq!(resolved.line_height, DEFAULT_LINE_HEIGHT);

    // blank/whitespace-only families stay at the built-in default
    let blank = Theme::from_toml(
            "schema = 2\nid = \"blank\"\nname = \"Blank\"\n[typography]\nbody_font = \"   \"\nmono_font = \"\"\n[light]\n",
        )
        .expect("valid");
    let resolved = blank.resolve_typography();
    assert_eq!(resolved.body_font, "");
    assert_eq!(resolved.mono_font, "");

    // fully specified [typography]: every key is honored
    let full = Theme::from_toml(&schema_two_manifest()).expect("valid schema-2 manifest");
    let resolved = full.resolve_typography();
    assert_eq!(resolved.body_font, "Inter");
    assert_eq!(resolved.heading_font, "Merriweather");
    assert_eq!(resolved.mono_font, "JetBrains Mono");
    assert_eq!(resolved.body_size_px, 16.0);
    assert_eq!(resolved.line_height, 1.6);
}

#[test]
fn semver_helpers_unit() {
    for good in [
        "0.0.0",
        "1.0.0",
        "10.20.30",
        "1.0.0-alpha",
        "1.0.0-alpha.1",
        "1.0.0-0.3.7",
        "1.0.0-x.7.z.92",
        "1.0.0+build",
        "1.0.0+build.5",
        "1.0.0-alpha+001",
        "1.0.0-rc.1+build.5",
    ] {
        assert!(is_semver(good), "{good:?} must be valid");
    }
    for bad in [
        "",
        "1",
        "1.0",
        "1.0.0.0",
        "v1.0.0",
        "01.2.3",
        "1.02.3",
        "1.0.01",
        "1.0.0-",
        "1.0.0+",
        "1.0.0-01",
        "1.0.0 alpha",
        "1.0.0-alpha_",
        "a.b.c",
        "-1.0.0",
        "1.0.0..0",
        "1..0",
        "1.0.0+a..b",
        "1.0.0-alpha..1",
    ] {
        assert!(!is_semver(bad), "{bad:?} must be invalid");
    }
    assert!(semver_newer("1.0.1", "1.0.0"));
    assert!(semver_newer("2.0.0", "1.9.9"));
    assert!(semver_newer("1.0.0", "1.0.0-alpha"));
    assert!(!semver_newer("1.0.0-alpha", "1.0.0"));
    assert!(!semver_newer("1.0.0", "1.0.0"));
    assert!(!semver_newer("0.9.0", "1.0.0"));
    assert!(semver_newer("99.0.0", SLATE_VERSION));
    // Issue #144 (review G1): `+build` metadata is stripped before
    // the prerelease/core split — the gatekeeper's counterexamples.
    assert!(semver_newer("0.4.5+build.1", "0.4.0"));
    assert!(!semver_newer("0.4.0+build-1", "0.4.0"));
    assert!(semver_newer("1.0.0+build", "1.0.0-rc.1"));
    assert!(!semver_newer("1.0.0-rc.1+build.5", "1.0.0"));
}

#[test]
fn missing_id_or_name_is_rejected() {
    let errors = Theme::from_toml(
        r##"
schema = 1
name = "No Id"
[light]
"##,
    )
    .expect_err("missing id must be rejected");
    assert!(
        errors.iter().any(|e| e.contains("missing field `id`")),
        "{errors:?}"
    );

    let errors = Theme::from_toml(
        r##"
schema = 1
id = "no-name"
[light]
"##,
    )
    .expect_err("missing name must be rejected");
    assert!(
        errors.iter().any(|e| e.contains("missing field `name`")),
        "{errors:?}"
    );
}

#[test]
fn empty_id_or_name_is_rejected() {
    let errors = Theme::from_toml(
        r##"
schema = 1
id = "  "
name = ""
[light]
"##,
    )
    .expect_err("blank id and name must be rejected");
    assert!(errors.iter().any(|e| e.starts_with("id:")), "{errors:?}");
    assert!(errors.iter().any(|e| e.starts_with("name:")), "{errors:?}");
}

#[test]
fn unknown_keys_are_rejected_with_field_paths() {
    let errors = Theme::from_toml(
        r##"
schema = 1
id = "unknown"
name = "Unknown"
bogus = true
[light]
[light.foo]
x = 1
[light.chrome]
panel_bg = "#fafafa"
not_a_chrome_key = "#000000"
[light.editor]
scrollbar = "#000000"
"##,
    )
    .expect_err("unknown keys must be rejected");
    assert!(
        errors.iter().any(|e| e.starts_with("bogus: unknown key")),
        "{errors:?}"
    );
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with("light.foo: unknown key")),
        "{errors:?}"
    );
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with("light.chrome.not_a_chrome_key: unknown key")),
        "{errors:?}"
    );
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with("light.editor.scrollbar: unknown key")),
        "{errors:?}"
    );
}

#[test]
fn editor_block_has_exactly_the_eight_specified_keys() {
    assert_eq!(
        EDITOR_KEYS,
        &[
            "background",
            "foreground",
            "selection",
            "caret",
            "active_line",
            "gutter_background",
            "line_number",
            "active_line_number",
        ]
    );
    let errors = Theme::from_toml(
        r##"
schema = 1
id = "ninth"
name = "Ninth"
[light.editor]
invisible = "#000000"
"##,
    )
    .expect_err("a ninth editor key must be rejected");
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with("light.editor.invisible: unknown key")),
        "{errors:?}"
    );
}

#[test]
fn unknown_syntax_name_is_rejected() {
    let errors = Theme::from_toml(
        r##"
schema = 1
id = "bogus-syntax"
name = "Bogus Syntax"
[dark.syntax]
bogus = "#123456"
"##,
    )
    .expect_err("unknown syntax name must be rejected");
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with("dark.syntax.bogus: unknown syntax name")),
        "{errors:?}"
    );
}

#[test]
fn dotted_syntax_names_follow_the_component_prefix_fallback() {
    // `keyword.modifier` resolves through SyntaxColors::style's
    // prefix fallback, so the schema accepts it; `bogus.x` has no
    // valid prefix and is rejected.
    let theme = Theme::from_toml(
        r##"
schema = 1
id = "dotted"
name = "Dotted"
[dark.syntax]
"keyword.modifier" = "#123456"
"##,
    )
    .expect("dotted fallback name is valid");
    assert_eq!(
        theme
            .dark
            .unwrap()
            .syntax
            .unwrap()
            .0
            .get("keyword.modifier")
            .map(String::as_str),
        Some("#123456")
    );

    let errors = Theme::from_toml(
        r##"
schema = 1
id = "dotted-bad"
name = "Dotted Bad"
[dark.syntax]
"bogus.x" = "#123456"
"##,
    )
    .expect_err("name without a valid prefix must be rejected");
    assert!(
        errors
            .iter()
            .any(|e| e.starts_with("dark.syntax.bogus.x: unknown syntax name")),
        "{errors:?}"
    );
}
