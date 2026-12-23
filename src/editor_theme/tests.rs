//! Issue #81 unit tests: the pure overlay ([`super::apply_to_theme`]) and
//! the gutter colors. No window is needed — the overlay mutates a plain
//! [`Theme`], and the expectations come from the component's own default
//! tables (the registry data the app starts from) and the built-in theme
//! blocks #79 pins to them.

use std::sync::Arc;

use gpui::Hsla;
use gpui_component::Theme;
use gpui_component::highlighter::HighlightTheme;

use super::{apply_to_theme, color, gutter_colors};
use crate::theme::{self as slate, VariantKind};

/// The component default syntax table of `kind`, as JSON — the same data
/// the registry loads, so "keeps the component default" is checked
/// against the real table, not a copy.
fn default_syntax_json(kind: VariantKind) -> serde_json::Value {
    let highlight = match kind {
        VariantKind::Light => HighlightTheme::default_light(),
        VariantKind::Dark => HighlightTheme::default_dark(),
    };
    serde_json::to_value(&highlight.style.syntax).expect("SyntaxColors serializes")
}

/// The parsed `color` of one JSON syntax entry — `None` for font-style-only
/// entries (`emphasis`, `emphasis.strong`) and unset names.
fn entry_color(entry: &serde_json::Value) -> Option<Hsla> {
    entry.get("color")?.as_str().and_then(color)
}

/// A test color that must parse — the built-in and test values are all
/// valid `#rrggbb` (#79 pins them), for the bare-`Hsla` `ThemeColor`
/// field comparisons (the `highlight_theme.style` fields are `Option`).
fn hsla(hex: &str) -> Hsla {
    color(hex).expect("test color parses")
}

/// A user theme with a dark-only variant: two editor keys and two syntax
/// names (issue #79: dark-only themes are valid).
fn user_dark_theme() -> slate::Theme {
    slate::Theme::from_toml(
        r##"
schema = 1
id = "test-dark"
name = "Test Dark"

[dark.editor]
background = "#101418"
caret = "#ff0000"

[dark.syntax]
keyword = "#00ff00"
comment = "#123456"
"##,
    )
    .expect("valid test theme")
}

/// The built-in light overlay reproduces the component light defaults the
/// editor renders from: the builtin editor block *is* the component
/// default (pinned by the #79 fidelity guard), so applying it changes no
/// rendered color, and the syntax table keeps every default entry —
/// including the font-style-only `emphasis` / `emphasis.strong`.
#[test]
fn builtin_light_overlay_matches_the_component_defaults() {
    let muted_before = Theme::default().muted_foreground;
    let mut gpui_theme = Theme::default(); // highlight_theme = default_light
    let default_highlight = gpui_theme.highlight_theme.clone();
    let before = default_syntax_json(VariantKind::Light);
    let resolved = slate::builtin_light().resolve(VariantKind::Light);

    apply_to_theme(&mut gpui_theme, &resolved);

    // The three style colors the editor renderer reads (input.rs:709,
    // :721, :722) == the builtin light editor block.
    assert_eq!(
        gpui_theme.highlight_theme.style.editor_background,
        color("#ffffff")
    );
    assert_eq!(
        gpui_theme.highlight_theme.style.editor_active_line,
        color("#f5f5f5")
    );
    assert_eq!(
        gpui_theme.highlight_theme.style.editor_gutter_background,
        color("#ffffff")
    );
    // The fields no renderer reads stay untouched (issue #81 Background).
    assert_eq!(
        gpui_theme.highlight_theme.style.editor_foreground,
        default_highlight.style.editor_foreground
    );
    assert_eq!(
        gpui_theme.highlight_theme.style.editor_invisible,
        default_highlight.style.editor_invisible
    );
    // The three Theme colors (input.rs:707, :711, :712) == the builtin
    // block; `muted_foreground` is not repurposed (issue #81 item 2).
    assert_eq!(gpui_theme.foreground, hsla("#0a0a0a"));
    assert_eq!(gpui_theme.selection, hsla("#55a0fc"));
    assert_eq!(gpui_theme.caret, hsla("#0a0a0a"));
    assert_eq!(gpui_theme.muted_foreground, muted_before);

    // The syntax table: every default entry keeps its color and its font
    // attributes (the builtin colors *are* the defaults' colors).
    let after = serde_json::to_value(&gpui_theme.highlight_theme.style.syntax)
        .expect("SyntaxColors serializes");
    for (key, before_entry) in before.as_object().expect("object") {
        let after_entry = &after[key.as_str()];
        assert_eq!(
            entry_color(after_entry),
            entry_color(before_entry),
            "syntax {key}: color changed"
        );
        assert_eq!(
            after_entry.get("font_style"),
            before_entry.get("font_style"),
            "syntax {key}: font_style changed"
        );
        assert_eq!(
            after_entry.get("font_weight"),
            before_entry.get("font_weight"),
            "syntax {key}: font_weight changed"
        );
    }
}

/// User overrides flow into both editors' colors and the syntax table;
/// absent editor keys keep the built-in value of the active variant; names
/// the theme does not set keep the component default — and the JSON merge
/// preserves the font attributes that ride next to default colors (dark
/// `link_uri` italic, dark `title` weight 600).
#[test]
fn user_dark_overrides_flow_into_editor_and_syntax() {
    let mut gpui_theme = Theme::default();
    gpui_theme.highlight_theme = HighlightTheme::default_dark();
    let before = default_syntax_json(VariantKind::Dark);
    let resolved = user_dark_theme().resolve(VariantKind::Dark);

    apply_to_theme(&mut gpui_theme, &resolved);

    // Overridden editor keys.
    assert_eq!(
        gpui_theme.highlight_theme.style.editor_background,
        color("#101418")
    );
    assert_eq!(gpui_theme.caret, hsla("#ff0000"));
    // Absent editor keys == the built-in dark values.
    assert_eq!(
        gpui_theme.highlight_theme.style.editor_active_line,
        color("#171717")
    );
    assert_eq!(
        gpui_theme.highlight_theme.style.editor_gutter_background,
        color("#0a0a0a")
    );
    assert_eq!(gpui_theme.foreground, hsla("#fafafa"));
    assert_eq!(gpui_theme.selection, hsla("#1d4ed8"));

    // Overridden syntax names carry the user colors ...
    let after = serde_json::to_value(&gpui_theme.highlight_theme.style.syntax)
        .expect("SyntaxColors serializes");
    assert_eq!(entry_color(&after["keyword"]), color("#00ff00"));
    assert_eq!(entry_color(&after["comment"]), color("#123456"));
    // ... every other entry keeps its component default.
    for (key, before_entry) in before.as_object().expect("object") {
        if key == "keyword" || key == "comment" {
            continue;
        }
        let after_entry = &after[key.as_str()];
        assert_eq!(
            entry_color(after_entry),
            entry_color(before_entry),
            "syntax {key}: color changed"
        );
        assert_eq!(
            after_entry.get("font_style"),
            before_entry.get("font_style"),
            "syntax {key}: font_style changed"
        );
        assert_eq!(
            after_entry.get("font_weight"),
            before_entry.get("font_weight"),
            "syntax {key}: font_weight changed"
        );
    }
    // The attributes the JSON merge exists to preserve.
    assert_eq!(
        after["link_uri"].get("font_style"),
        Some(&serde_json::json!("italic"))
    );
    assert_eq!(
        after["title"].get("font_weight"),
        Some(&serde_json::json!(600))
    );
}

/// An unparsable value keeps the color it started from and never drops a
/// sibling override: the render path sees component defaults for bad
/// entries, the applied values for good ones, and nothing panics.
#[test]
fn unparsable_values_keep_the_component_colors() {
    let mut gpui_theme = Theme::default();
    gpui_theme.highlight_theme = HighlightTheme::default_dark();
    // A known starting color the bad override must not clobber.
    let mut highlight = (*gpui_theme.highlight_theme).clone();
    highlight.style.editor_background = color("#abcdef");
    gpui_theme.highlight_theme = Arc::new(highlight);
    let before = default_syntax_json(VariantKind::Dark);

    let mut resolved = slate::builtin_dark().resolve(VariantKind::Dark);
    resolved.editor.background = Some("#zzzzzz".to_string());
    resolved.editor.caret = Some("#123456".to_string());
    resolved
        .syntax
        .0
        .insert("keyword".to_string(), "not-a-color".to_string());

    apply_to_theme(&mut gpui_theme, &resolved);

    assert_eq!(
        gpui_theme.highlight_theme.style.editor_background,
        color("#abcdef")
    );
    assert_eq!(gpui_theme.caret, hsla("#123456"));
    let after = serde_json::to_value(&gpui_theme.highlight_theme.style.syntax)
        .expect("SyntaxColors serializes");
    assert_eq!(
        entry_color(&after["keyword"]),
        entry_color(&before["keyword"])
    );
}

/// The gutter colors of [`super::gutter_style`] per variant — the two
/// keys #79 maps to the per-editor `Editor::gutter_style` override
/// (issue #81 item 2), never `Theme.muted_foreground`.
#[test]
fn gutter_colors_carry_the_variant_line_numbers() {
    assert_eq!(
        gutter_colors(VariantKind::Light),
        (color("#737373"), color("#0a0a0a"))
    );
    assert_eq!(
        gutter_colors(VariantKind::Dark),
        (color("#a3a3a3"), color("#fafafa"))
    );
}

/// Dotted extension names (`keyword.modifier`) have no `SyntaxColors`
/// field — the registry's prefix fallback resolves them to the base name —
/// so the overlay drops them and the base entry keeps its color.
#[test]
fn dotted_extension_names_are_dropped_without_breaking_the_base() {
    let mut gpui_theme = Theme::default();
    let before = default_syntax_json(VariantKind::Light);
    let mut resolved = slate::builtin_light().resolve(VariantKind::Light);
    resolved
        .syntax
        .0
        .insert("keyword.modifier".to_string(), "#ff00ff".to_string());

    apply_to_theme(&mut gpui_theme, &resolved);

    let after = serde_json::to_value(&gpui_theme.highlight_theme.style.syntax)
        .expect("SyntaxColors serializes");
    assert!(after.get("keyword.modifier").is_none());
    assert_eq!(
        entry_color(&after["keyword"]),
        entry_color(&before["keyword"])
    );
}
