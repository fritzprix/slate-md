//! Built-in theme preset registry (issue #156, M1).
//!
//! Four curated theme presets ship inside the binary as compiled-in
//! assets (`assets/themes/preset-*.slate-theme.toml`) so a fresh install
//! offers recognizable palettes with zero user configuration
//! (SPEC.md REQ-001/REQ-002; DESIGN.md §2). The registry is the single
//! source of truth for:
//!
//! - which presets exist and in which order the switcher lists them
//!   (deterministic: Nord, Catppuccin, Gruvbox, Solarized),
//! - their raw TOML, so the management layer can duplicate or export
//!   them as ordinary user theme files (`src/theme_manage.rs`),
//! - id recognition, so `theme-state.toml` can tell a built-in preset
//!   selection from a user-file selection when restoring
//!   (`src/theme_state.rs`, DESIGN.md §3).
//!
//! Presets are `schema = 2` themes like any user file; they parse with
//! [`Theme::from_toml`] and therefore carry the same validation
//! (colors, typography bounds, schema checks). Every preset sets both
//! `[light]` and `[dark]` in full so the switcher's variant toggle has
//! something to toggle, and every preset's typography references only
//! families from [`crate::bundled_fonts`], which is registered at
//! startup — the presets work on machines without the fonts installed.
//!
//! Parsing is lazy and cached; a malformed compiled-in asset is skipped
//! with a warning rather than panicking a UI path (the unit tests below
//! fail loudly in CI if one ever regresses).

// `builtin_presets` has no production caller yet — the switcher UI
// (issue #157) lists the registry; until then the dead-code lint is
// expected.
#![allow(dead_code)]

use std::sync::OnceLock;

use crate::theme::Theme;

/// Registry id of the Nord preset (Snow Storm / Polar Night).
pub const PRESET_NORD_ID: &str = "preset-nord";
/// Registry id of the Catppuccin preset (Latte / Mocha).
pub const PRESET_CATPPUCCIN_ID: &str = "preset-catppuccin";
/// Registry id of the Gruvbox preset (Light / Dark).
pub const PRESET_GRUVBOX_ID: &str = "preset-gruvbox";
/// Registry id of the Solarized preset (Light / Dark).
pub const PRESET_SOLARIZED_ID: &str = "preset-solarized";

/// Every registry id, in switcher order (SPEC.md REQ-001).
pub const PRESET_IDS: [&str; 4] = [
    PRESET_NORD_ID,
    PRESET_CATPPUCCIN_ID,
    PRESET_GRUVBOX_ID,
    PRESET_SOLARIZED_ID,
];

const PRESET_NORD_TOML: &str = include_str!("../assets/themes/preset-nord.slate-theme.toml");
const PRESET_CATPPUCCIN_TOML: &str =
    include_str!("../assets/themes/preset-catppuccin.slate-theme.toml");
const PRESET_GRUVBOX_TOML: &str = include_str!("../assets/themes/preset-gruvbox.slate-theme.toml");
const PRESET_SOLARIZED_TOML: &str =
    include_str!("../assets/themes/preset-solarized.slate-theme.toml");

/// Raw TOML of every preset, in [`PRESET_IDS`] order.
const PRESET_TOMLS: [&str; 4] = [
    PRESET_NORD_TOML,
    PRESET_CATPPUCCIN_TOML,
    PRESET_GRUVBOX_TOML,
    PRESET_SOLARIZED_TOML,
];

/// Lazily parsed presets, cached for the process lifetime.
fn presets() -> &'static [Theme] {
    static CACHE: OnceLock<Vec<Theme>> = OnceLock::new();
    CACHE.get_or_init(|| {
        PRESET_TOMLS
            .iter()
            .enumerate()
            .filter_map(|(index, toml)| match Theme::from_toml(toml) {
                Ok(theme) => Some(theme),
                Err(errors) => {
                    // Unreachable for well-formed compiled-in assets; the
                    // unit tests below fail if one ever regresses. Degrade
                    // to a warning instead of panicking a UI path.
                    eprintln!(
                        "slate-md: built-in preset {:?} failed validation: {errors:?}",
                        PRESET_IDS[index]
                    );
                    None
                }
            })
            .collect()
    })
}

/// Every built-in preset, in switcher order (Nord, Catppuccin, Gruvbox,
/// Solarized — SPEC.md REQ-001).
pub fn builtin_presets() -> &'static [Theme] {
    presets()
}

/// The preset with registry id `id`, or `None` for unknown ids.
pub fn builtin_preset_by_id(id: &str) -> Option<Theme> {
    presets().iter().find(|theme| theme.id == id).cloned()
}

/// The raw TOML of the preset with registry id `id`, or `None`. Used by
/// the management layer to duplicate or export a preset as a user file.
pub fn builtin_preset_toml(id: &str) -> Option<&'static str> {
    PRESET_IDS
        .iter()
        .position(|preset_id| *preset_id == id)
        .map(|index| PRESET_TOMLS[index])
}

/// Whether `id` names a built-in preset (as opposed to a user theme
/// file or a built-in light/dark theme).
pub fn is_builtin_preset_id(id: &str) -> bool {
    PRESET_IDS.contains(&id)
}

/// Strips the `preset-` registry prefix, yielding the base name a
/// duplicated/exported preset file should carry (e.g. `preset-nord` →
/// `nord`). Ids without the prefix are returned unchanged.
pub fn preset_base_id(id: &str) -> &str {
    id.strip_prefix("preset-").unwrap_or(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bundled_fonts;
    use crate::theme::VariantKind;

    /// REQ-001/REQ-002: every compiled-in asset parses, and the registry
    /// exposes exactly the four presets in the deterministic order.
    #[test]
    fn registry_lists_four_presets_in_deterministic_order() {
        let presets = builtin_presets();
        assert_eq!(presets.len(), 4, "expected four built-in presets");
        let ids: Vec<&str> = presets.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, PRESET_IDS);
        let names: Vec<&str> = presets.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["Nord", "Catppuccin", "Gruvbox", "Solarized"]);
        for theme in presets {
            assert_eq!(
                theme.schema,
                crate::theme::SCHEMA_V2,
                "preset {} must be schema 2",
                theme.id
            );
        }
    }

    /// REQ-002 completeness: both variants set every preview (12),
    /// chrome (13) and editor (8) key, plus a non-empty syntax map —
    /// nothing falls back to the built-in palette mid-preset.
    #[test]
    fn presets_set_every_variant_key() {
        for theme in builtin_presets() {
            for (variant_name, variant) in [
                ("light", theme.light.as_ref()),
                ("dark", theme.dark.as_ref()),
            ] {
                let variant = variant
                    .unwrap_or_else(|| panic!("preset {} missing [{}]", theme.id, variant_name));
                let preview = variant.preview.as_ref().unwrap_or_else(|| {
                    panic!("preset {} missing [{}.preview]", theme.id, variant_name)
                });
                let preview_keys = [
                    &preview.bg,
                    &preview.ink,
                    &preview.ink_dim,
                    &preview.accent,
                    &preview.code_bg,
                    &preview.code_ink,
                    &preview.pre_bg,
                    &preview.pre_border,
                    &preview.quote_bar,
                    &preview.quote_ink,
                    &preview.border,
                    &preview.table_head_bg,
                ];
                assert_eq!(
                    preview_keys.len(),
                    12,
                    "preset {} [{}.preview] must define 12 keys",
                    theme.id,
                    variant_name
                );
                for (index, value) in preview_keys.iter().enumerate() {
                    assert!(
                        value.is_some(),
                        "preset {} [{}.preview] key #{} unset",
                        theme.id,
                        variant_name,
                        index
                    );
                }
                let chrome = variant.chrome.as_ref().unwrap_or_else(|| {
                    panic!("preset {} missing [{}.chrome]", theme.id, variant_name)
                });
                let chrome_keys = [
                    &chrome.accent,
                    &chrome.active_keycap_bg,
                    &chrome.active_keycap_fg,
                    &chrome.active_keycap_border,
                    &chrome.panel_bg,
                    &chrome.hairline,
                    &chrome.control_border,
                    &chrome.surface,
                    &chrome.ink,
                    &chrome.hover_wash,
                    &chrome.keycap_bg,
                    &chrome.keycap_fg,
                    &chrome.muted,
                ];
                assert_eq!(
                    chrome_keys.len(),
                    13,
                    "preset {} [{}.chrome] must define 13 keys",
                    theme.id,
                    variant_name
                );
                for (index, value) in chrome_keys.iter().enumerate() {
                    assert!(
                        value.is_some(),
                        "preset {} [{}.chrome] key #{} unset",
                        theme.id,
                        variant_name,
                        index
                    );
                }
                let editor = variant.editor.as_ref().unwrap_or_else(|| {
                    panic!("preset {} missing [{}.editor]", theme.id, variant_name)
                });
                let editor_keys = [
                    &editor.background,
                    &editor.foreground,
                    &editor.selection,
                    &editor.caret,
                    &editor.active_line,
                    &editor.gutter_background,
                    &editor.line_number,
                    &editor.active_line_number,
                ];
                assert_eq!(
                    editor_keys.len(),
                    8,
                    "preset {} [{}.editor] must define 8 keys",
                    theme.id,
                    variant_name
                );
                for (index, value) in editor_keys.iter().enumerate() {
                    assert!(
                        value.is_some(),
                        "preset {} [{}.editor] key #{} unset",
                        theme.id,
                        variant_name,
                        index
                    );
                }
                let syntax = variant.syntax.as_ref().unwrap_or_else(|| {
                    panic!("preset {} missing [{}.syntax]", theme.id, variant_name)
                });
                assert!(
                    !syntax.0.is_empty(),
                    "preset {} [{}.syntax] must be populated",
                    theme.id,
                    variant_name
                );
                for (key, value) in &syntax.0 {
                    assert!(
                        crate::theme::parse_hex_color(value).is_some(),
                        "preset {} [{}.syntax] key {key:?}: invalid color {value:?}",
                        theme.id,
                        variant_name
                    );
                }
            }
        }
    }

    /// REQ-002 semantic scope coverage (issue #157, M2): every preset ×
    /// variant carries the full Markdown and code scope vocabulary —
    /// the SPEC enumeration plus every name `semantic_name` can emit
    /// (`src/editor_highlight.rs`) — so no highlighted span falls back
    /// to the component default palette mid-preset.
    #[test]
    fn presets_syntax_cover_markdown_and_code_scopes() {
        const REQUIRED_SCOPES: &[&str] = &[
            // Core tokens (REQ-002 enumeration, present since M1).
            "comment",
            "keyword",
            "string",
            "number",
            "function",
            "type",
            "variable",
            "constant",
            "operator",
            "punctuation",
            // Markdown semantics (REQ-002 enumeration).
            "title",
            "link_text",
            "link_uri",
            "emphasis",
            "emphasis.strong",
            "text.code.span",
            // Remaining scopes `semantic_name` emits (issue #157).
            "text.literal",
            "property",
            "preproc",
            "string.regex",
            "punctuation.bracket",
            "punctuation.delimiter",
            "punctuation.list_marker",
        ];
        for theme in builtin_presets() {
            for (variant_name, variant) in [
                ("light", theme.light.as_ref()),
                ("dark", theme.dark.as_ref()),
            ] {
                let syntax = variant
                    .unwrap_or_else(|| panic!("preset {} missing [{}]", theme.id, variant_name))
                    .syntax
                    .as_ref()
                    .unwrap_or_else(|| {
                        panic!("preset {} missing [{}.syntax]", theme.id, variant_name)
                    });
                for name in REQUIRED_SCOPES {
                    let value = syntax.0.get(*name).unwrap_or_else(|| {
                        panic!(
                            "preset {} [{}.syntax] missing {name:?} (REQ-002 scope coverage)",
                            theme.id, variant_name
                        )
                    });
                    assert!(
                        crate::theme::parse_hex_color(value).is_some(),
                        "preset {} [{}.syntax] key {name:?}: invalid color {value:?}",
                        theme.id,
                        variant_name
                    );
                }
            }
        }
    }

    /// REQ-002 contrast gate: both variants of every preset resolve with
    /// zero `contrast_warnings` (WCAG AA 4.5:1 on the three preview
    /// pairs — `Resolved::contrast_warnings`).
    #[test]
    fn presets_have_zero_contrast_warnings() {
        for theme in builtin_presets() {
            for kind in [VariantKind::Light, VariantKind::Dark] {
                let warnings = theme.resolve(kind).contrast_warnings();
                assert!(
                    warnings.is_empty(),
                    "preset {} {:?}: contrast warnings {warnings:?}",
                    theme.id,
                    kind
                );
            }
        }
    }

    /// REQ-001/REQ-002: every preset typography slot names a family the
    /// binary embeds, so presets render identically everywhere.
    #[test]
    fn preset_typography_references_bundled_families() {
        let families = bundled_fonts::bundled_font_families();
        for theme in builtin_presets() {
            let resolved = theme.resolve_typography();
            for (slot, family) in [
                ("body_font", resolved.body_font.as_str()),
                ("heading_font", resolved.heading_font.as_str()),
                ("mono_font", resolved.mono_font.as_str()),
            ] {
                assert!(
                    !family.is_empty(),
                    "preset {} typography {slot} unset",
                    theme.id
                );
                assert!(
                    families.contains(&family),
                    "preset {} typography {slot} = {family:?} not bundled ({families:?})",
                    theme.id
                );
            }
        }
    }

    /// REQ-001 pairings: the exact body/heading/mono assignment per
    /// preset (SPEC.md REQ-001 table).
    #[test]
    fn preset_typography_pairings_are_as_specified() {
        let expected: &[(&str, &str, &str, &str)] = &[
            (
                PRESET_NORD_ID,
                bundled_fonts::INTER,
                bundled_fonts::INTER,
                bundled_fonts::JETBRAINS_MONO,
            ),
            (
                PRESET_CATPPUCCIN_ID,
                bundled_fonts::INTER,
                bundled_fonts::INTER,
                bundled_fonts::JETBRAINS_MONO,
            ),
            (
                PRESET_GRUVBOX_ID,
                bundled_fonts::IBM_PLEX_SANS,
                bundled_fonts::IBM_PLEX_SANS,
                bundled_fonts::IBM_PLEX_MONO,
            ),
            (
                PRESET_SOLARIZED_ID,
                bundled_fonts::SOURCE_SERIF_4,
                bundled_fonts::INTER,
                bundled_fonts::FIRA_CODE,
            ),
        ];
        for (id, body, heading, mono) in expected {
            let theme = builtin_preset_by_id(id).unwrap_or_else(|| panic!("preset {id} missing"));
            let resolved = theme.resolve_typography();
            assert_eq!(resolved.body_font, *body, "preset {id} body font");
            assert_eq!(resolved.heading_font, *heading, "preset {id} heading font");
            assert_eq!(resolved.mono_font, *mono, "preset {id} mono font");
        }
    }

    /// Lookup helpers: unknown ids resolve to `None`/`false`, known ids
    /// round-trip, and `builtin_preset_toml` hands back parseable TOML
    /// whose id matches.
    #[test]
    fn lookup_helpers_resolve_known_and_unknown_ids() {
        for id in PRESET_IDS {
            assert!(is_builtin_preset_id(id), "{id} must be recognized");
            assert!(builtin_preset_by_id(id).is_some(), "{id} missing");
            let toml = builtin_preset_toml(id).unwrap_or_else(|| panic!("{id} toml missing"));
            let reparsed = Theme::from_toml(toml)
                .unwrap_or_else(|errors| panic!("{id} registry TOML invalid: {errors:?}"));
            assert_eq!(reparsed.id, id);
        }
        assert!(!is_builtin_preset_id("preset-unknown"));
        assert!(builtin_preset_by_id("preset-unknown").is_none());
        assert!(builtin_preset_toml("preset-unknown").is_none());
        assert!(!is_builtin_preset_id("builtin-light"));
        assert!(!is_builtin_preset_id(""));
    }

    /// Preset ids never collide with the built-in light/dark theme ids
    /// (DESIGN.md §3: `builtin-*` stays distinct from `preset-*`).
    #[test]
    fn preset_ids_do_not_collide_with_builtin_theme_ids() {
        let builtin_ids = [
            crate::theme::builtin_light().id,
            crate::theme::builtin_dark().id,
        ];
        for theme in builtin_presets() {
            assert!(theme.id.starts_with("preset-"));
            assert!(
                !builtin_ids.contains(&theme.id),
                "preset id {} collides with a built-in theme id",
                theme.id
            );
        }
    }

    /// `preset_base_id` strips the registry prefix for duplicate/export
    /// naming (issue #156, `duplicate_preset`).
    #[test]
    fn preset_base_id_strips_prefix() {
        assert_eq!(preset_base_id("preset-nord"), "nord");
        assert_eq!(preset_base_id("preset-catppuccin"), "catppuccin");
        assert_eq!(preset_base_id("nord"), "nord");
        assert_eq!(preset_base_id(""), "");
    }
}
