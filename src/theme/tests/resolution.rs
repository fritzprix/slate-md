//! Variant resolution, built-in palette, and gpui-component mirror tests.

use super::*;

#[test]
fn resolution_light_only_theme_falls_back_per_variant() {
    let theme = Theme::from_toml(
        r##"
schema = 1
id = "light-only"
name = "Light Only"
[light.preview]
bg = "#ff0000"
[light.chrome]
panel_bg = "#eeeeee"
"##,
    )
    .expect("valid");

    // Light active: user values win, everything else is built-in light.
    let light = theme.resolve(VariantKind::Light);
    assert_eq!(light.preview.bg.as_deref(), Some("#ff0000"));
    assert_eq!(light.preview.ink.as_deref(), Some("#1f2937"));
    assert_eq!(light.chrome.panel_bg.as_deref(), Some("#eeeeee"));
    assert_eq!(light.chrome.accent.as_deref(), Some("#2563eb"));
    assert_eq!(light.editor, builtin_editor_light());
    assert_eq!(light.syntax, builtin_syntax_light());

    // Dark active: the theme is absent → built-in dark in full.
    let dark = theme.resolve(VariantKind::Dark);
    let builtin = builtin_dark();
    let builtin_dark_variant = builtin.dark.as_ref().unwrap();
    assert_eq!(dark.preview, builtin_dark_variant.preview.clone().unwrap());
    assert_eq!(dark.chrome, builtin_dark_variant.chrome.clone().unwrap());
    assert_eq!(dark.editor, builtin_dark_variant.editor.clone().unwrap());
    assert_eq!(dark.syntax, builtin_dark_variant.syntax.clone().unwrap());
}

#[test]
fn resolution_dark_only_theme_falls_back_per_variant() {
    let theme = Theme::from_toml(
        r##"
schema = 1
id = "dark-only"
name = "Dark Only"
[dark.preview]
bg = "#000000"
[dark.syntax]
comment = "#ff0000"
"##,
    )
    .expect("valid");

    let dark = theme.resolve(VariantKind::Dark);
    assert_eq!(dark.preview.bg.as_deref(), Some("#000000"));
    assert_eq!(dark.preview.ink.as_deref(), Some("#e5e7eb"));
    // Syntax overlays key-by-key on the built-in dark map.
    assert_eq!(
        dark.syntax.0.get("comment").map(String::as_str),
        Some("#ff0000")
    );
    assert_eq!(
        dark.syntax.0.get("keyword").map(String::as_str),
        Some("#87b1f6")
    );
    assert_eq!(dark.syntax.0.len(), builtin_syntax_dark().0.len());

    // Light active: built-in light in full.
    let light = theme.resolve(VariantKind::Light);
    let builtin = builtin_light();
    let builtin_light_variant = builtin.light.as_ref().unwrap();
    assert_eq!(
        light.preview,
        builtin_light_variant.preview.clone().unwrap()
    );
    assert_eq!(light.chrome, builtin_light_variant.chrome.clone().unwrap());
    assert_eq!(light.editor, builtin_light_variant.editor.clone().unwrap());
    assert_eq!(light.syntax, builtin_light_variant.syntax.clone().unwrap());
}

#[test]
fn resolution_partial_blocks_and_keys_merge_with_builtins() {
    let theme = Theme::from_toml(
        r##"
schema = 1
id = "partial"
name = "Partial"
[light.preview]
bg = "#abcdef"
[light.chrome]
ink = "#010203"
"##,
    )
    .expect("valid");
    let resolved = theme.resolve(VariantKind::Light);

    // Partial preview: one user key, eleven built-in light keys.
    let builtin = builtin_preview_light();
    assert_eq!(resolved.preview.bg.as_deref(), Some("#abcdef"));
    for (key, value) in resolved.preview.present_pairs() {
        if key != "bg" {
            assert_eq!(
                value,
                builtin
                    .present_pairs()
                    .into_iter()
                    .find(|(k, _)| *k == key)
                    .unwrap()
                    .1,
                "preview.{key} must fall back to the built-in light value"
            );
        }
    }

    // Partial chrome: one user key, twelve built-in light keys.
    assert_eq!(resolved.chrome.ink.as_deref(), Some("#010203"));
    assert_eq!(resolved.chrome.panel_bg.as_deref(), Some("#fafafa"));

    // Absent blocks: fully built-in.
    assert_eq!(resolved.editor, builtin_editor_light());
    assert_eq!(resolved.syntax, builtin_syntax_light());
}

#[test]
fn builtin_dark_chrome_matches_design_doc_section_4_1() {
    let dark = builtin_dark();
    let chrome = dark.dark.as_ref().unwrap().chrome.as_ref().unwrap();
    let expected = [
        ("panel_bg", "#1a1c22"),
        ("surface", "#22262e"),
        ("ink", "#e5e7eb"),
        ("muted", "#9ca3af"),
        ("hairline", "#2e3340"),
        ("control_border", "#4b5563"),
        ("hover_wash", "#262a33"),
        ("keycap_bg", "#262a33"),
        ("keycap_fg", "#9ca3af"),
        ("accent", "#2563eb"),
        ("active_keycap_bg", "#1d4ed8"),
        ("active_keycap_fg", "#dbeafe"),
        ("active_keycap_border", "#60a5fa"),
    ];
    for (key, value) in expected {
        let actual = chrome
            .present_pairs()
            .into_iter()
            .find(|(k, _)| *k == key)
            .unwrap_or_else(|| panic!("dark chrome must define {key}"))
            .1;
        assert_eq!(actual, value, "dark chrome {key}");
    }
    // Exactly the 13 themed keys — DIRTY_AMBER and BACKDROP are absent.
    assert_eq!(chrome.present_pairs().len(), CHROME_KEYS.len());
}

#[test]
fn builtin_preview_is_byte_identical_to_palette() {
    use crate::markdown_render::Palette;

    let light = builtin_light().light.unwrap().preview.unwrap();
    let palette = Palette::light();
    let expected = [
        ("bg", light.bg.as_deref().unwrap(), palette.bg),
        ("ink", light.ink.as_deref().unwrap(), palette.ink),
        (
            "ink_dim",
            light.ink_dim.as_deref().unwrap(),
            palette.ink_dim,
        ),
        ("accent", light.accent.as_deref().unwrap(), palette.accent),
        (
            "code_bg",
            light.code_bg.as_deref().unwrap(),
            palette.code_bg,
        ),
        (
            "code_ink",
            light.code_ink.as_deref().unwrap(),
            palette.code_ink,
        ),
        ("pre_bg", light.pre_bg.as_deref().unwrap(), palette.pre_bg),
        (
            "pre_border",
            light.pre_border.as_deref().unwrap(),
            palette.pre_border,
        ),
        (
            "quote_bar",
            light.quote_bar.as_deref().unwrap(),
            palette.quote_bar,
        ),
        (
            "quote_ink",
            light.quote_ink.as_deref().unwrap(),
            palette.quote_ink,
        ),
        ("border", light.border.as_deref().unwrap(), palette.border),
        (
            "table_head_bg",
            light.table_head_bg.as_deref().unwrap(),
            palette.table_head_bg,
        ),
    ];
    assert_eq!(expected.len(), PREVIEW_KEYS.len());
    for (key, value, expected) in expected {
        assert_eq!(hex(value), expected, "light preview {key}");
    }

    let dark = builtin_dark().dark.unwrap().preview.unwrap();
    let palette = Palette::dark();
    assert_eq!(hex(dark.bg.as_deref().unwrap()), palette.bg);
    assert_eq!(hex(dark.ink.as_deref().unwrap()), palette.ink);
    assert_eq!(hex(dark.ink_dim.as_deref().unwrap()), palette.ink_dim);
    assert_eq!(hex(dark.accent.as_deref().unwrap()), palette.accent);
    assert_eq!(hex(dark.code_bg.as_deref().unwrap()), palette.code_bg);
    assert_eq!(hex(dark.code_ink.as_deref().unwrap()), palette.code_ink);
    assert_eq!(hex(dark.pre_bg.as_deref().unwrap()), palette.pre_bg);
    assert_eq!(hex(dark.pre_border.as_deref().unwrap()), palette.pre_border);
    assert_eq!(hex(dark.quote_bar.as_deref().unwrap()), palette.quote_bar);
    assert_eq!(hex(dark.quote_ink.as_deref().unwrap()), palette.quote_ink);
    assert_eq!(hex(dark.border.as_deref().unwrap()), palette.border);
    assert_eq!(
        hex(dark.table_head_bg.as_deref().unwrap()),
        palette.table_head_bg
    );
}

#[test]
fn builtin_light_chrome_matches_design_mockup_values() {
    // Issue #80 moved the chrome colors out of `src/app/chrome.rs`
    // constants (deleted there) into this module's built-ins; these
    // literals are the design doc §6 / mockup values the former
    // constants carried, so the built-in light chrome stays pinned.
    let chrome = builtin_light().light.unwrap().chrome.unwrap();
    assert_eq!(hex(chrome.accent.as_deref().unwrap()), 0x2563eb);
    assert_eq!(hex(chrome.active_keycap_bg.as_deref().unwrap()), 0x1d4ed8);
    assert_eq!(hex(chrome.active_keycap_fg.as_deref().unwrap()), 0xdbeafe);
    assert_eq!(
        hex(chrome.active_keycap_border.as_deref().unwrap()),
        0x93c5fd
    );
    assert_eq!(hex(chrome.panel_bg.as_deref().unwrap()), 0xfafafa);
    assert_eq!(hex(chrome.hairline.as_deref().unwrap()), 0xe5e7eb);
    assert_eq!(hex(chrome.control_border.as_deref().unwrap()), 0xd1d5db);
    assert_eq!(hex(chrome.surface.as_deref().unwrap()), 0xffffff);
    assert_eq!(hex(chrome.ink.as_deref().unwrap()), 0x374151);
    assert_eq!(hex(chrome.hover_wash.as_deref().unwrap()), 0xf3f4f6);
    assert_eq!(hex(chrome.keycap_bg.as_deref().unwrap()), 0xf9fafb);
    assert_eq!(hex(chrome.keycap_fg.as_deref().unwrap()), 0x6b7280);
    assert_eq!(hex(chrome.muted.as_deref().unwrap()), 0x9ca3af);
    assert_eq!(chrome.present_pairs().len(), CHROME_KEYS.len());
}

#[test]
fn builtins_pass_validation_and_are_fully_populated() {
    for builtin in [builtin_light(), builtin_dark()] {
        assert!(validate(&builtin).is_empty());
        let variant = match builtin.light {
            Some(v) => v,
            None => builtin.dark.clone().expect("one variant"),
        };
        assert_eq!(variant.preview.as_ref().unwrap().present_pairs().len(), 12);
        assert_eq!(variant.chrome.as_ref().unwrap().present_pairs().len(), 13);
        assert_eq!(variant.editor.as_ref().unwrap().present_pairs().len(), 8);
        let syntax = &variant.syntax.as_ref().unwrap().0;
        assert!(!syntax.is_empty());
        for (name, value) in syntax {
            assert!(is_valid_syntax_name(name), "built-in syntax name {name:?}");
            assert!(is_valid_color(value), "built-in syntax color {value:?}");
        }
    }
}

#[test]
fn builtin_editor_and_syntax_mirror_gpui_component_defaults() {
    use gpui::Hsla;
    use gpui_component::highlighter::{HighlightTheme, SyntaxColors, ThemeStyle};

    fn hsla_to_rgb(color: &Hsla) -> u32 {
        let rgba = color.to_rgb();
        ((rgba.r * 255.0).round() as u32) << 16
            | ((rgba.g * 255.0).round() as u32) << 8
            | (rgba.b * 255.0).round() as u32
    }

    /// The color the component default theme data defines *explicitly*
    /// for a semantic name. `SyntaxColors::style` additionally resolves
    /// dotted names through its prefix fallback (e.g. `tag.doctype` →
    /// `tag` when `tag.doctype` is undefined) — resolver behaviour, not
    /// theme data; the built-ins mirror the data, so compare fields.
    fn explicit_color<'a>(syntax: &'a SyntaxColors, name: &str) -> Option<&'a Hsla> {
        let field: &Option<ThemeStyle> = match name {
            "attribute" => &syntax.attribute,
            "boolean" => &syntax.boolean,
            "comment" => &syntax.comment,
            "comment.doc" => &syntax.comment_doc,
            "constant" => &syntax.constant,
            "constructor" => &syntax.constructor,
            "embedded" => &syntax.embedded,
            "emphasis" => &syntax.emphasis,
            "emphasis.strong" => &syntax.emphasis_strong,
            "enum" => &syntax.enum_,
            "function" => &syntax.function,
            "hint" => &syntax.hint,
            "keyword" => &syntax.keyword,
            "label" => &syntax.label,
            "link_text" => &syntax.link_text,
            "link_uri" => &syntax.link_uri,
            "number" => &syntax.number,
            "operator" => &syntax.operator,
            "predictive" => &syntax.predictive,
            "preproc" => &syntax.preproc,
            "primary" => &syntax.primary,
            "property" => &syntax.property,
            "punctuation" => &syntax.punctuation,
            "punctuation.bracket" => &syntax.punctuation_bracket,
            "punctuation.delimiter" => &syntax.punctuation_delimiter,
            "punctuation.list_marker" => &syntax.punctuation_list_marker,
            "punctuation.special" => &syntax.punctuation_special,
            "string" => &syntax.string,
            "string.escape" => &syntax.string_escape,
            "string.regex" => &syntax.string_regex,
            "string.special" => &syntax.string_special,
            "string.special.symbol" => &syntax.string_special_symbol,
            "tag" => &syntax.tag,
            "tag.doctype" => &syntax.tag_doctype,
            "text.code.span" => &syntax.text_code_span,
            "text.literal" => &syntax.text_literal,
            "title" => &syntax.title,
            "type" => &syntax.type_,
            "variable" => &syntax.variable,
            "variable.special" => &syntax.variable_special,
            "variant" => &syntax.variant,
            _ => panic!("SYNTAX_NAMES entry {name:?} has no component field"),
        };
        field.as_ref().and_then(|style| style.color.as_ref())
    }

    for (dark, builtin_syntax, builtin_editor) in [
        (false, builtin_syntax_light(), builtin_editor_light()),
        (true, builtin_syntax_dark(), builtin_editor_dark()),
    ] {
        let default = if dark {
            HighlightTheme::default_dark()
        } else {
            HighlightTheme::default_light()
        };
        let mode = if dark { "dark" } else { "light" };

        // Syntax: both directions — every color the component default
        // defines explicitly is in the built-in with the same value,
        // and the built-in defines no others. Font-style-only entries
        // (`emphasis`, `emphasis.strong`) carry no color and stay out
        // of the map; `tag.doctype` resolves through style()'s prefix
        // fallback to `tag` but is not explicit data, so the built-in
        // correctly omits it.
        for &name in SYNTAX_NAMES {
            if name == "comment.doc" {
                // gpui-component 1.0.0 gap: `SyntaxColors::comment_doc`
                // lacks the `#[serde(rename = "comment.doc")]` every
                // other dotted sibling carries, so the default data's
                // comment.doc never populates the field and `style()`
                // resolves the name through the prefix fallback to
                // `comment`. The data defines comment.doc with the same
                // color as comment in both modes; the built-in follows
                // the data, and the equality with `comment` is asserted
                // after the loop.
                continue;
            }
            let component = explicit_color(&default.style.syntax, name);
            let mine = builtin_syntax.0.get(name);
            match component {
                Some(color) => {
                    let mine = mine.unwrap_or_else(|| {
                            panic!("{mode} syntax {name}: component default defines a color the built-in lacks")
                        });
                    assert_eq!(hsla_to_rgb(color), hex(mine), "{mode} syntax {name}");
                }
                None => assert!(
                    mine.is_none(),
                    "{mode} syntax {name}: built-in defines a color the component default lacks"
                ),
            }
        }
        assert_eq!(
            builtin_syntax.0.get("comment.doc"),
            builtin_syntax.0.get("comment"),
            "{mode} comment.doc must mirror comment (the component fallback target)"
        );
        for name in builtin_syntax.0.keys() {
            assert!(
                SYNTAX_NAMES.contains(&name.as_str()),
                "{mode} built-in syntax {name:?} is not a component name"
            );
        }

        // Editor fields the renderer reads from the HighlightTheme.
        // gpui-component 1.0.0's stub `HighlightThemeStyle` (compiled
        // when the tree-sitter feature is off, as in this build)
        // forgets the `editor.*` serde renames its registry twin
        // carries, so these fields stay None here; the check then
        // enforces agreement whenever the component data does
        // populate them. Provenance of the built-in values themselves
        // is documented on the `builtin_editor_*` builders
        // (default-theme.json "highlight" section + default
        // ThemeColor values).
        if let Some(background) = &default.style.editor_background {
            assert_eq!(
                hsla_to_rgb(background),
                hex(builtin_editor.background.as_deref().unwrap()),
                "{mode} editor background"
            );
        }
        if let Some(active_line) = &default.style.editor_active_line {
            assert_eq!(
                hsla_to_rgb(active_line),
                hex(builtin_editor.active_line.as_deref().unwrap()),
                "{mode} editor active_line"
            );
        }
        // Gutter falls back to editor.background when the default
        // leaves editor.gutter.background unset.
        if default.style.editor_gutter_background.is_none() {
            assert_eq!(
                builtin_editor.gutter_background, builtin_editor.background,
                "{mode} gutter_background must mirror editor.background"
            );
        }
    }
}
