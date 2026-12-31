//! Semantic validation: min-version/SemVer compatibility warnings, font
//! availability warnings, `validate`, and the color/syntax-name predicates.

use super::types::{
    BODY_SIZE_PX_RANGE, CHROME_KEYS, EDITOR_KEYS, LINE_HEIGHT_RANGE, META_KEYS, PREVIEW_KEYS,
    SCHEMA_V2, SCHEMA_VERSION, SOURCE_KEYS, SYNTAX_NAMES, TYPOGRAPHY_KEYS, Theme,
    ValidationWarning,
};

/// The running app's version — the crate version at compile time; the
/// comparison target of `meta.min_slate_version` warnings.
pub const SLATE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// `true` when `value` is a SemVer 2.0.0 string: `MAJOR.MINOR.PATCH`
/// (each segment decimal digits, no leading zeros unless the segment is
/// exactly `0`), with an optional `-prerelease` and/or `+build` suffix.
/// Prerelease/build identifiers are dot-separated, non-empty, contain
/// only `[0-9A-Za-z-]`, and numeric prerelease identifiers carry no
/// leading zeros (build identifiers may).
pub(super) fn is_semver(value: &str) -> bool {
    let (core, build) = match value.split_once('+') {
        Some((c, b)) => (c, Some(b)),
        None => (value, None),
    };
    if let Some(build) = build {
        if !valid_semver_identifiers(build, false) {
            return false;
        }
    }
    let (version, prerelease) = match core.split_once('-') {
        Some((v, p)) => (v, Some(p)),
        None => (core, None),
    };
    if let Some(prerelease) = prerelease {
        if !valid_semver_identifiers(prerelease, true) {
            return false;
        }
    }
    let segments: Vec<&str> = version.split('.').collect();
    segments.len() == 3
        && segments
            .iter()
            .all(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()) && no_leading_zero(s))
}

/// `true` when `value` is a dot-separated list of non-empty
/// `[0-9A-Za-z-]` identifiers; when `strict_numeric` is set, numeric
/// identifiers must not carry leading zeros (prerelease rule).
fn valid_semver_identifiers(value: &str, strict_numeric: bool) -> bool {
    !value.is_empty()
        && value.split('.').all(|id| {
            !id.is_empty()
                && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                && !(strict_numeric
                    && id.chars().all(|c| c.is_ascii_digit())
                    && !no_leading_zero(id))
        })
}

fn no_leading_zero(segment: &str) -> bool {
    segment.len() <= 1 || !segment.starts_with('0')
}

/// `true` when SemVer `a` is newer than SemVer `b`: the core triple
/// compares first; for equal cores a release outranks its prerelease.
/// Invalid input degrades to `0.0.0` (callers validate SemVer first).
pub(super) fn semver_newer(a: &str, b: &str) -> bool {
    let core = |v: &str| -> (u64, u64, u64, bool) {
        // Issue #144 (review G1): strip `+build` metadata *before*
        // splitting on `-` — `is_semver` accepts `+build`, and a
        // hyphen inside build metadata is not a prerelease separator.
        // Otherwise `0.4.5+build.1` parses its patch segment as
        // `"5+build"` -> 0 (wrongly comparing equal to `0.4.0`), and
        // `0.4.0+build-1` is misclassified as a prerelease.
        let v = v.split_once('+').map_or(v, |(c, _)| c);
        let (core, rest) = match v.split_once('-') {
            Some((c, r)) => (c, Some(r)),
            None => (v, None),
        };
        let mut parts = core.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
        (
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
            rest.is_some(),
        )
    };
    let (ma, mi, pa, pre_a) = core(a);
    let (mb, mi2, pb, pre_b) = core(b);
    match (ma, mi, pa).cmp(&(mb, mi2, pb)) {
        std::cmp::Ordering::Equal => !pre_a && pre_b,
        ord => ord == std::cmp::Ordering::Greater,
    }
}

/// Non-blocking warnings for a parsed theme that need no host state
/// (issue #144): a `meta.min_slate_version` newer than the running app
/// ([`SLATE_VERSION`]). Invalid SemVer is a validation error, not a
/// warning, so it never reaches this comparison.
pub fn compatibility_warnings(theme: &Theme) -> Vec<ValidationWarning> {
    let mut warnings = Vec::new();
    let Some(requested) = theme
        .meta
        .as_ref()
        .and_then(|meta| meta.min_slate_version.as_deref())
    else {
        return warnings;
    };
    if !is_semver(requested) {
        return warnings;
    }
    if semver_newer(requested, SLATE_VERSION) {
        warnings.push(ValidationWarning::MinSlateVersionNewer {
            requested: requested.to_string(),
            running: SLATE_VERSION.to_string(),
        });
    }
    warnings
}

/// Non-blocking warnings for a parsed theme that need the host
/// (issue #144, REQ-002): for every requested `[typography]` family,
/// `available` reports whether the host has it installed (wire this to
/// the GPUI text system or `fontdb`, e.g. `pdf_export::fonts`); a
/// missing family resolves to the built-in default and warns.
pub fn font_warnings(theme: &Theme, available: &dyn Fn(&str) -> bool) -> Vec<ValidationWarning> {
    let mut warnings = Vec::new();
    let Some(typography) = &theme.typography else {
        return warnings;
    };
    for (field, requested, fallback) in [
        (
            "typography.body_font",
            typography.body_font.as_deref(),
            "the built-in serif probe (Georgia and other common serifs, else the UI font)",
        ),
        (
            "typography.heading_font",
            typography.heading_font.as_deref(),
            "the built-in body font",
        ),
        (
            "typography.mono_font",
            typography.mono_font.as_deref(),
            "the gpui-component default monospace font",
        ),
    ] {
        let Some(name) = requested.map(str::trim).filter(|name| !name.is_empty()) else {
            continue;
        };
        if !available(name) {
            warnings.push(ValidationWarning::MissingFont {
                field,
                requested: name.to_string(),
                fallback: fallback.to_string(),
            });
        }
    }
    warnings
}

/// `true` for `#` followed by exactly six ASCII hex digits. Eight-digit
/// `#rrggbbaa` is rejected: v0.6 colors are opaque (§3.1 "Colors are
/// `#rrggbb`").
pub(super) fn is_valid_color(value: &str) -> bool {
    let Some(hex) = value.strip_prefix('#') else {
        return false;
    };
    hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Parses `#rrggbb` into an `0xRRGGBB` `u32` (the `gpui::rgb`
/// convention). Public for the render-path conversions of issue #80
/// (chrome and preview surfaces map resolved colors to `u32`); returns
/// `None` for anything [`is_valid_color`] rejects, so callers can fall
/// back instead of panicking.
pub fn parse_hex_color(value: &str) -> Option<u32> {
    if !is_valid_color(value) {
        return None;
    }
    u32::from_str_radix(value.trim_start_matches('#'), 16).ok()
}

/// `true` when `SyntaxColors::style` accepts the name: either one of the
/// explicit [`SYNTAX_NAMES`], or a dotted name whose first segment is one
/// of them (the registry's prefix fallback, registry.rs:300-308).
pub(super) fn is_valid_syntax_name(name: &str) -> bool {
    if SYNTAX_NAMES.contains(&name) {
        return true;
    }
    match name.split_once('.') {
        Some((prefix, _)) if !prefix.is_empty() => SYNTAX_NAMES.contains(&prefix),
        _ => false,
    }
}

/// Semantic validation of a parsed [`Theme`]: schema version, required
/// scalars, variant presence, color format, and syntax names. Every error
/// carries its field path (e.g. `dark.chrome.panel_bg`); contrast concerns
/// are warnings computed later on the resolved theme, never errors here.
pub fn validate(theme: &Theme) -> Vec<String> {
    let mut errors = Vec::new();
    if !matches!(theme.schema, SCHEMA_VERSION | SCHEMA_V2) {
        errors.push(format!(
            "schema: unsupported schema version {} (this build reads schema {SCHEMA_VERSION} or {SCHEMA_V2})",
            theme.schema
        ));
    }
    if theme.id.trim().is_empty() {
        errors.push("id: theme id must not be empty".to_string());
    }
    if theme.name.trim().is_empty() {
        errors.push("name: theme name must not be empty".to_string());
    }
    // Issue #144 (REQ-001): the v2 tables are meaningful only under
    // `schema = 2`; under `schema = 1` each one is rejected with a hint.
    if theme.schema == SCHEMA_VERSION {
        for (field, present) in [
            ("meta", theme.meta.is_some()),
            ("typography", theme.typography.is_some()),
            ("source", theme.source.is_some()),
        ] {
            if present {
                errors.push(format!("{field}: requires schema = {SCHEMA_V2}"));
            }
        }
    }
    if let Some(meta) = &theme.meta {
        for (field, value) in [
            ("meta.version", meta.version.as_deref()),
            ("meta.min_slate_version", meta.min_slate_version.as_deref()),
        ] {
            if let Some(value) = value {
                if !is_semver(value) {
                    errors.push(format!(
                        "{field}: invalid SemVer {value:?} (expected MAJOR.MINOR.PATCH, optional -prerelease or +build)"
                    ));
                }
            }
        }
    }
    if let Some(typography) = &theme.typography {
        for (field, value, range) in [
            (
                "typography.body_size_px",
                typography.body_size_px,
                BODY_SIZE_PX_RANGE.clone(),
            ),
            (
                "typography.line_height",
                typography.line_height,
                LINE_HEIGHT_RANGE.clone(),
            ),
        ] {
            let Some(value) = value else { continue };
            if !value.is_finite() {
                errors.push(format!("{field}: {value} is not a finite number"));
            } else if !range.contains(&value) {
                errors.push(format!(
                    "{field}: {value} out of range (expected {}..={})",
                    range.start(),
                    range.end()
                ));
            }
        }
    }
    if theme.light.is_none() && theme.dark.is_none() {
        errors.push("at least one of [light] or [dark] must be present".to_string());
    }
    for (variant_name, variant) in [
        ("light", theme.light.as_ref()),
        ("dark", theme.dark.as_ref()),
    ] {
        let Some(variant) = variant else { continue };
        for (block_name, pairs) in [
            (
                "preview",
                variant.preview.as_ref().map(|b| b.present_pairs()),
            ),
            ("chrome", variant.chrome.as_ref().map(|b| b.present_pairs())),
            ("editor", variant.editor.as_ref().map(|b| b.present_pairs())),
        ] {
            let Some(pairs) = pairs else { continue };
            for (key, value) in pairs {
                if !is_valid_color(value) {
                    errors.push(format!(
                        "{variant_name}.{block_name}.{key}: invalid color {value:?} (expected #rrggbb)"
                    ));
                }
            }
        }
        if let Some(syntax) = &variant.syntax {
            for (name, value) in &syntax.0 {
                if !is_valid_syntax_name(name) {
                    errors.push(format!(
                        "{variant_name}.syntax.{name}: unknown syntax name (expected one of the gpui-component semantic names, e.g. comment, keyword, string)"
                    ));
                }
                if !is_valid_color(value) {
                    errors.push(format!(
                        "{variant_name}.syntax.{name}: invalid color {value:?} (expected #rrggbb)"
                    ));
                }
            }
        }
    }
    errors
}

/// Reports unknown keys with their field paths, walking the raw TOML tree
/// against the fixed schema. serde's `deny_unknown_fields` also rejects
/// them, but its message lacks the dotted path; this scan provides the
/// per-field paths the issue requires.
pub(super) fn scan_unknown_keys(value: &toml::Value) -> Vec<String> {
    let mut errors = Vec::new();
    let Some(root) = value.as_table() else {
        return errors; // non-table root: the typed parse reports it
    };
    for (key, val) in root {
        match key.as_str() {
            "schema" | "id" | "name" => {}
            // Issue #144: the schema-2 tables; inner keys are checked
            // against the fixed key lists so typos carry field paths.
            "meta" | "typography" | "source" => {
                let Some(table) = val.as_table() else {
                    continue; // typed parse reports the type mismatch
                };
                let allowed: &[&str] = match key.as_str() {
                    "meta" => META_KEYS,
                    "typography" => TYPOGRAPHY_KEYS,
                    _ => SOURCE_KEYS,
                };
                for (inner_key, _) in table {
                    if !allowed.contains(&inner_key.as_str()) {
                        errors.push(format!("{key}.{inner_key}: unknown key"));
                    }
                }
            }
            "light" | "dark" => {
                let Some(variant) = val.as_table() else {
                    continue; // typed parse reports the type mismatch
                };
                for (block_key, block_val) in variant {
                    let block_path = format!("{key}.{block_key}");
                    let allowed: &[&str] = match block_key.as_str() {
                        "preview" => PREVIEW_KEYS,
                        "chrome" => CHROME_KEYS,
                        "editor" => EDITOR_KEYS,
                        // syntax keys are semantic names; validated with
                        // field paths in `validate`.
                        "syntax" => continue,
                        _ => {
                            errors.push(format!("{block_path}: unknown key"));
                            continue;
                        }
                    };
                    if let Some(table) = block_val.as_table() {
                        for (inner_key, _) in table {
                            if !allowed.contains(&inner_key.as_str()) {
                                errors.push(format!("{block_path}.{inner_key}: unknown key"));
                            }
                        }
                    }
                }
            }
            _ => errors.push(format!("{key}: unknown key")),
        }
    }
    errors
}
