//! Minimal serializable theme type: TOML schema, validation, built-ins,
//! resolution, and contrast warnings (issue #79; design doc
//! `designs/theme-plugin/design.md` v0.6, §3 schema, §3.3 resolution,
//! §4.1/§4.2 built-in dark values, decisions #9, #11–#14).
//!
//! Data only: no UI, no application to surfaces (#80/#81), no switcher or
//! persistence (#82), no import/export (#83). A theme is one
//! `<id>.slate-theme.toml` file with optional `[light]` / `[dark]` variant
//! tables; within a variant, all four surface blocks (`preview`, `chrome`,
//! `editor`, `syntax`) are optional, and within a block every key is
//! optional. Colors are `#rrggbb` strings; there are no font or typography
//! keys in v0.6 (decision #11).
//!
//! Resolution (§3.3): for the active variant `v`, an absent `theme.v` uses
//! the built-in [`Theme`] for `v` in full; an absent block uses the
//! built-in block for `v`; an absent key inside a present block uses the
//! built-in value for `v` (decision #12). [`Theme::resolve`] returns the
//! fully populated [`Resolved`] blocks; contrast warnings (decision #9)
//! are computed on the resolved preview and are never errors.
//!
//! The module is intentionally free of gpui dependencies: pure logic over
//! strings and maps, unit-tested below. The only gpui/gpui-component types
//! appear in the `cfg(test)` fidelity guard that pins the built-in editor
//! and syntax values to the component defaults.
//!
//! Data-only API for issue #79: the application wires it up in #80–#82
//! (applying themes to surfaces, switcher and persistence), so most items
//! have no call site in the binary build yet — the unit tests below are
//! the current consumers, following the `view_mode.rs` / `doc.rs` pattern.
#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The only theme-file schema version this build reads. Files carrying any
/// other value are rejected (issue #79: "unknown or missing → reject").
pub const SCHEMA_VERSION: u32 = 1;

/// The 12 preview color keys — one per `Palette` field
/// (`src/markdown_render/palette.rs`), in declaration order. `DIRTY_AMBER`
/// and `BACKDROP` stay built-in chrome and are deliberately absent.
const PREVIEW_KEYS: &[&str] = &[
    "bg",
    "ink",
    "ink_dim",
    "accent",
    "code_bg",
    "code_ink",
    "pre_bg",
    "pre_border",
    "quote_bar",
    "quote_ink",
    "border",
    "table_head_bg",
];

/// The 13 themed chrome keys (`src/app/chrome.rs`), in declaration order.
const CHROME_KEYS: &[&str] = &[
    "accent",
    "active_keycap_bg",
    "active_keycap_fg",
    "active_keycap_border",
    "panel_bg",
    "hairline",
    "control_border",
    "surface",
    "ink",
    "hover_wash",
    "keycap_bg",
    "keycap_fg",
    "muted",
];

/// The 8 editor keys, exactly as specified by issue #79. They mirror what
/// the renderer actually reads (issue #79 Background): `background` ←
/// `editor_background`, `active_line` ← `editor_active_line`,
/// `gutter_background` ← `editor_gutter_background` (falling back to
/// `editor_background`), `foreground` ← `Theme.foreground`, `selection` ←
/// `Theme.selection`, `caret` ← `Theme.caret`, `line_number` ←
/// `Theme.muted_foreground`, `active_line_number` ← `Theme.foreground`.
const EDITOR_KEYS: &[&str] = &[
    "background",
    "foreground",
    "selection",
    "caret",
    "active_line",
    "gutter_background",
    "line_number",
    "active_line_number",
];

/// The semantic syntax names `SyntaxColors::style` accepts directly
/// (gpui-component 1.0.0 `src/highlighter/registry.rs:245-292`). Dotted
/// names whose first segment is one of these are also accepted through
/// `style`'s prefix fallback (e.g. `keyword.modifier` → `keyword`).
const SYNTAX_NAMES: &[&str] = &[
    "attribute",
    "boolean",
    "comment",
    "comment.doc",
    "constant",
    "constructor",
    "embedded",
    "emphasis",
    "emphasis.strong",
    "enum",
    "function",
    "hint",
    "keyword",
    "label",
    "link_text",
    "link_uri",
    "number",
    "operator",
    "predictive",
    "preproc",
    "primary",
    "property",
    "punctuation",
    "punctuation.bracket",
    "punctuation.delimiter",
    "punctuation.list_marker",
    "punctuation.special",
    "string",
    "string.escape",
    "string.regex",
    "string.special",
    "string.special.symbol",
    "tag",
    "tag.doctype",
    "text.code.span",
    "text.literal",
    "title",
    "type",
    "variable",
    "variable.special",
    "variant",
];

/// WCAG 2.x contrast ratio for normal text (AA). Pairs below this are
/// reported as contrast warnings — warnings only, never errors
/// (design decision #9).
const WCAG_AA_NORMAL_CONTRAST: f64 = 4.5;

/// One `<id>.slate-theme.toml` file. `light` and `dark` are both optional,
/// but at least one must be present (validated in [`Theme::validate_errors`];
/// the issue #79 acceptance criteria require a dark-only theme to be valid).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
// Option fields are skipped when absent: TOML has no null and toml 0.8
// errors on None, so serialization must omit them (issue #83 writes
// theme files back out; deserialization and validation are unaffected).
#[serde(deny_unknown_fields)]
pub struct Theme {
    /// Schema version; only [`SCHEMA_VERSION`] is accepted.
    pub schema: u32,
    /// Stable identifier; the file name is `<id>.slate-theme.toml`.
    pub id: String,
    /// Human-readable name shown in the switcher (#82).
    pub name: String,
    /// Light-variant overrides; absent → built-in light in full (§3.3).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub light: Option<Variant>,
    /// Dark-variant overrides; absent → built-in dark in full (§3.3).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dark: Option<Variant>,
}

/// The four optional surface blocks of one variant.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Variant {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<Preview>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chrome: Option<Chrome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub editor: Option<Editor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub syntax: Option<Syntax>,
}

/// The 12 preview palette colors — one per `Palette` field. All keys are
/// optional; absent keys resolve to the built-in value for the variant.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preview {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ink: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ink_dim: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code_bg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code_ink: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pre_bg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pre_border: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quote_bar: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quote_ink: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table_head_bg: Option<String>,
}

/// The 13 themed chrome colors (`src/app/chrome.rs`; `DIRTY_AMBER` and
/// `BACKDROP` stay built-in). All keys are optional.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chrome {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_keycap_bg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_keycap_fg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_keycap_border: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel_bg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hairline: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub control_border: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ink: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hover_wash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keycap_bg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keycap_fg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub muted: Option<String>,
}

/// The 8 editor colors, exactly the keys listed in issue #79. All keys are
/// optional. See [`EDITOR_KEYS`] for the renderer field each key mirrors.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Editor {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub foreground: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caret: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_line: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gutter_background: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_line_number: Option<String>,
}

/// Editor-only semantic syntax colors: gpui-component semantic names →
/// `#rrggbb`. Open key set (validated against [`SYNTAX_NAMES`] plus the
/// dotted-prefix fallback); `BTreeMap` keeps a deterministic order for
/// tests and the future export (#83).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Syntax(pub BTreeMap<String, String>);

/// Which built-in variant a resolution targets (§3.3: `v ∈ {light, dark}`).
/// The serde names mirror [`VariantKind::as_str`] — the issue #82
/// `theme-state.toml` round-trips the variant through them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VariantKind {
    Light,
    Dark,
}

impl VariantKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

/// A fully populated theme for one variant: every block present, every key
/// `Some`. Produced by [`Theme::resolve`]; downstream issues (#80/#81)
/// consume this shape.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    /// The variant this resolution targets (kept for warning labels).
    pub kind: VariantKind,
    pub preview: Preview,
    pub chrome: Chrome,
    pub editor: Editor,
    pub syntax: Syntax,
}

/// Generates the `present_pairs` helper: the keys actually set in a block,
/// in declaration order, for validation and tests.
macro_rules! block_pairs {
    ($($field:ident => $key:literal),+ $(,)?) => {
        fn present_pairs(&self) -> Vec<(&'static str, &String)> {
            let mut pairs = Vec::new();
            $(
                if let Some(value) = &self.$field {
                    pairs.push(($key, value));
                }
            )+
            pairs
        }
    };
}

impl Preview {
    block_pairs!(
        bg => "bg",
        ink => "ink",
        ink_dim => "ink_dim",
        accent => "accent",
        code_bg => "code_bg",
        code_ink => "code_ink",
        pre_bg => "pre_bg",
        pre_border => "pre_border",
        quote_bar => "quote_bar",
        quote_ink => "quote_ink",
        border => "border",
        table_head_bg => "table_head_bg",
    );
}

impl Chrome {
    block_pairs!(
        accent => "accent",
        active_keycap_bg => "active_keycap_bg",
        active_keycap_fg => "active_keycap_fg",
        active_keycap_border => "active_keycap_border",
        panel_bg => "panel_bg",
        hairline => "hairline",
        control_border => "control_border",
        surface => "surface",
        ink => "ink",
        hover_wash => "hover_wash",
        keycap_bg => "keycap_bg",
        keycap_fg => "keycap_fg",
        muted => "muted",
    );
}

impl Editor {
    block_pairs!(
        background => "background",
        foreground => "foreground",
        selection => "selection",
        caret => "caret",
        active_line => "active_line",
        gutter_background => "gutter_background",
        line_number => "line_number",
        active_line_number => "active_line_number",
    );
}

/// `true` for `#` followed by exactly six ASCII hex digits. Eight-digit
/// `#rrggbbaa` is rejected: v0.6 colors are opaque (§3.1 "Colors are
/// `#rrggbb`").
fn is_valid_color(value: &str) -> bool {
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
fn is_valid_syntax_name(name: &str) -> bool {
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
    if theme.schema != SCHEMA_VERSION {
        errors.push(format!(
            "schema: unsupported schema version {} (this build reads schema {SCHEMA_VERSION})",
            theme.schema
        ));
    }
    if theme.id.trim().is_empty() {
        errors.push("id: theme id must not be empty".to_string());
    }
    if theme.name.trim().is_empty() {
        errors.push("name: theme name must not be empty".to_string());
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
fn scan_unknown_keys(value: &toml::Value) -> Vec<String> {
    let mut errors = Vec::new();
    let Some(root) = value.as_table() else {
        return errors; // non-table root: the typed parse reports it
    };
    for (key, val) in root {
        match key.as_str() {
            "schema" | "id" | "name" => {}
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

/// Merges one fixed-key block: each user-present key wins, every other key
/// takes the built-in value (built-in blocks are fully populated).
macro_rules! merge_block {
    ($ty:ident, $user:expr, $builtin:expr $(, $field:ident)+ $(,)?) => {
        $ty {
            $(
                $field: $user
                    .and_then(|u| u.$field.clone())
                    .or($builtin.$field.clone()),
            )+
        }
    };
}

impl Theme {
    /// Parses and validates one theme file. Returns every error at once —
    /// unknown keys and semantic violations carry field paths; structural
    /// failures (missing fields, type mismatches, malformed TOML) are
    /// reported with the parser's message.
    pub fn from_toml(input: &str) -> Result<Self, Vec<String>> {
        let value: toml::Value = match toml::from_str(input) {
            Ok(value) => value,
            Err(err) => return Err(vec![format!("invalid TOML: {err}")]),
        };
        let mut errors = scan_unknown_keys(&value);
        let theme: Theme = match toml::from_str(input) {
            Ok(theme) => theme,
            Err(err) => {
                errors.push(err.to_string());
                return Err(errors);
            }
        };
        errors.extend(validate(&theme));
        if errors.is_empty() {
            Ok(theme)
        } else {
            Err(errors)
        }
    }

    /// Fills every block and key for variant `v` from the built-in theme
    /// for `v` (§3.3, decision #12): absent variant → built-in in full;
    /// absent block → built-in block; absent key → built-in value. The
    /// result is fully populated (all fields `Some`).
    pub fn resolve(&self, kind: VariantKind) -> Resolved {
        let (builtin_preview, builtin_chrome, builtin_editor, builtin_syntax) = match kind {
            VariantKind::Light => (
                builtin_preview_light(),
                builtin_chrome_light(),
                builtin_editor_light(),
                builtin_syntax_light(),
            ),
            VariantKind::Dark => (
                builtin_preview_dark(),
                builtin_chrome_dark(),
                builtin_editor_dark(),
                builtin_syntax_dark(),
            ),
        };
        let variant = match kind {
            VariantKind::Light => self.light.as_ref(),
            VariantKind::Dark => self.dark.as_ref(),
        };
        Resolved {
            kind,
            preview: merge_block!(
                Preview,
                variant.and_then(|v| v.preview.as_ref()),
                &builtin_preview,
                bg,
                ink,
                ink_dim,
                accent,
                code_bg,
                code_ink,
                pre_bg,
                pre_border,
                quote_bar,
                quote_ink,
                border,
                table_head_bg
            ),
            chrome: merge_block!(
                Chrome,
                variant.and_then(|v| v.chrome.as_ref()),
                &builtin_chrome,
                accent,
                active_keycap_bg,
                active_keycap_fg,
                active_keycap_border,
                panel_bg,
                hairline,
                control_border,
                surface,
                ink,
                hover_wash,
                keycap_bg,
                keycap_fg,
                muted
            ),
            editor: merge_block!(
                Editor,
                variant.and_then(|v| v.editor.as_ref()),
                &builtin_editor,
                background,
                foreground,
                selection,
                caret,
                active_line,
                gutter_background,
                line_number,
                active_line_number
            ),
            syntax: merge_syntax(variant.and_then(|v| v.syntax.as_ref()), &builtin_syntax),
        }
    }
}

/// Overlay semantics for the open-ended syntax map (§3.3 "override
/// key-by-key"): built-in entries, then the user's entries on top.
fn merge_syntax(user: Option<&Syntax>, builtin: &Syntax) -> Syntax {
    let mut merged = builtin.0.clone();
    if let Some(user) = user {
        merged.extend(
            user.0
                .iter()
                .map(|(name, value)| (name.clone(), value.clone())),
        );
    }
    Syntax(merged)
}

// ---------------------------------------------------------------------------
// Built-in themes (design §4: light from the current constants, dark from
// the §4.1/§4.2 value pass). The values below are the single source of
// truth for the built-ins; unit tests pin them byte-for-byte to
// `Palette::light()/dark()`, the `chrome.rs` light constants, the §4.1 dark
// chrome table, and the gpui-component defaults.
// ---------------------------------------------------------------------------

/// The built-in light [`Theme`]: its light variant fully populated, no
/// dark variant (a dark-only consumer resolves built-in dark separately).
pub fn builtin_light() -> Theme {
    Theme {
        schema: SCHEMA_VERSION,
        id: "builtin-light".to_string(),
        name: "Built-in Light".to_string(),
        light: Some(Variant {
            preview: Some(builtin_preview_light()),
            chrome: Some(builtin_chrome_light()),
            editor: Some(builtin_editor_light()),
            syntax: Some(builtin_syntax_light()),
        }),
        dark: None,
    }
}

/// The built-in dark [`Theme`] (§4): dark chrome from the §4.1 table,
/// editor and syntax from the gpui-component default dark theme (§4.2).
pub fn builtin_dark() -> Theme {
    Theme {
        schema: SCHEMA_VERSION,
        id: "builtin-dark".to_string(),
        name: "Built-in Dark".to_string(),
        light: None,
        dark: Some(Variant {
            preview: Some(builtin_preview_dark()),
            chrome: Some(builtin_chrome_dark()),
            editor: Some(builtin_editor_dark()),
            syntax: Some(builtin_syntax_dark()),
        }),
    }
}

/// The built-in theme serving `kind` — the fallback source for
/// [`Theme::resolve`].
pub fn builtin_for(kind: VariantKind) -> Theme {
    match kind {
        VariantKind::Light => builtin_light(),
        VariantKind::Dark => builtin_dark(),
    }
}

thread_local! {
    /// Issue #91: the selected user theme — `None` = the built-in serves
    /// every variant. A thread-local (not a gpui global) because
    /// `Palette::for_variant` has no `cx` (`src/markdown_render/palette.rs:82`)
    /// and a process-wide slot would be shared by the parallel headless
    /// tests; the thread-local isolates them exactly like the `recent.rs`
    /// config override (`src/recent.rs:99-112`). In production the app
    /// runs on one thread, so the slot is process-global in effect.
    static ACTIVE_USER_THEME: RefCell<Option<Theme>> = const { RefCell::new(None) };
}

/// Issue #91: select (or clear, with `None`) the user theme the render
/// paths serve. Callers pair this with
/// [`crate::editor_theme::apply_active_editor_theme`] and a
/// `Theme::change` repaint so chrome, preview, and editor colors all
/// follow (issue #91 item 6).
pub fn set_active_user_theme(theme: Option<Theme>) {
    ACTIVE_USER_THEME.with(|cell| *cell.borrow_mut() = theme);
}

/// The selected user theme, if any (issue #91); `None` = the built-in.
pub fn active_user_theme() -> Option<Theme> {
    ACTIVE_USER_THEME.with(|cell| cell.borrow().clone())
}

/// The [`Theme`] the render paths serve for variant `kind` (issue #80).
///
/// Issue #91: when the thread-local slot holds a selected user theme
/// ([`set_active_user_theme`]), that theme is served for **both**
/// variants — [`Theme::resolve`] still fills every absent block and key
/// from the built-in of the variant being resolved (§3.3 unchanged), so
/// a light-only user theme renders the built-in dark values in dark
/// mode. With an empty slot the built-in for the variant serves, exactly
/// as before. Consumers ([`ThemeColors`](crate::app::ThemeColors) and
/// the preview [`Palette`](crate::markdown_render::Palette)) resolve
/// this through [`Theme::resolve`].
pub fn active_theme(kind: VariantKind) -> Theme {
    ACTIVE_USER_THEME
        .with(|cell| cell.borrow().clone())
        .unwrap_or_else(|| builtin_for(kind))
}

/// Issue #91: the id of the theme serving `kind` — the selected user
/// theme's id when the slot is set, the built-in's otherwise. This is
/// what `theme-state.toml` persists (issue #82's field, fed by #91).
pub fn active_theme_id(kind: VariantKind) -> String {
    active_theme(kind).id
}

/// `Palette::light()` (`src/markdown_render/palette.rs:39-55`), hex form.
fn builtin_preview_light() -> Preview {
    Preview {
        bg: Some("#ffffff".into()),
        ink: Some("#1f2937".into()),
        ink_dim: Some("#6b7280".into()),
        accent: Some("#2563eb".into()),
        code_bg: Some("#f3f4f6".into()),
        code_ink: Some("#111827".into()),
        pre_bg: Some("#f8f5f0".into()),
        pre_border: Some("#e7e0d6".into()),
        quote_bar: Some("#d1d5db".into()),
        quote_ink: Some("#4b5563".into()),
        border: Some("#e5e7eb".into()),
        table_head_bg: Some("#f9fafb".into()),
    }
}

/// `Palette::dark()` (`src/markdown_render/palette.rs:59-75`), hex form.
fn builtin_preview_dark() -> Preview {
    Preview {
        bg: Some("#1a1c22".into()),
        ink: Some("#e5e7eb".into()),
        ink_dim: Some("#9ca3af".into()),
        accent: Some("#60a5fa".into()),
        code_bg: Some("#262a33".into()),
        code_ink: Some("#e5e7eb".into()),
        pre_bg: Some("#26221c".into()),
        pre_border: Some("#3a352c".into()),
        quote_bar: Some("#4b5563".into()),
        quote_ink: Some("#9ca3af".into()),
        border: Some("#2e3340".into()),
        table_head_bg: Some("#22262e".into()),
    }
}

/// Light chrome: the `chrome.rs` constants (`src/app/chrome.rs:9-38`).
/// `DIRTY_AMBER` (`#f59e0b`) and `BACKDROP` (`0x00000066`) stay built-in
/// and are not part of the theme schema.
fn builtin_chrome_light() -> Chrome {
    Chrome {
        accent: Some("#2563eb".into()),
        active_keycap_bg: Some("#1d4ed8".into()),
        active_keycap_fg: Some("#dbeafe".into()),
        active_keycap_border: Some("#93c5fd".into()),
        panel_bg: Some("#fafafa".into()),
        hairline: Some("#e5e7eb".into()),
        control_border: Some("#d1d5db".into()),
        surface: Some("#ffffff".into()),
        ink: Some("#374151".into()),
        hover_wash: Some("#f3f4f6".into()),
        keycap_bg: Some("#f9fafb".into()),
        keycap_fg: Some("#6b7280".into()),
        muted: Some("#9ca3af".into()),
    }
}

/// Dark chrome: the design doc §4.1 table. The accent stack stays on the
/// light values (`#2563eb`/`#1d4ed8`/`#dbeafe`) because the chrome accent
/// sits behind white text (§4.1); only its border lightens to `#60a5fa`.
fn builtin_chrome_dark() -> Chrome {
    Chrome {
        accent: Some("#2563eb".into()),
        active_keycap_bg: Some("#1d4ed8".into()),
        active_keycap_fg: Some("#dbeafe".into()),
        active_keycap_border: Some("#60a5fa".into()),
        panel_bg: Some("#1a1c22".into()),
        hairline: Some("#2e3340".into()),
        control_border: Some("#4b5563".into()),
        surface: Some("#22262e".into()),
        ink: Some("#e5e7eb".into()),
        hover_wash: Some("#262a33".into()),
        keycap_bg: Some("#262a33".into()),
        keycap_fg: Some("#9ca3af".into()),
        muted: Some("#9ca3af".into()),
    }
}

/// Light editor, mirroring what the renderer reads from the gpui-component
/// default light theme (issue #79 Background): `background` ←
/// `editor.background` `#ffffff`; `active_line` ←
/// `editor.active_line.background` `#f5f5f5`; `gutter_background` ←
/// `editor.gutter.background`, unset in the default → falls back to
/// `editor.background` `#ffffff`; `foreground`/`active_line_number` ←
/// `Theme.foreground` = neutral-950 `#0a0a0a`; `selection` ←
/// `Theme.selection` = `selection.background` `#55a0fc4d`; `caret` ←
/// `Theme.caret` `#0a0a0a`; `line_number` ← `Theme.muted_foreground` =
/// `muted.foreground` = neutral-500 `#737373`. The component's selection
/// carries 30% alpha, which `#rrggbb` cannot encode — the built-ins keep
/// the opaque RGB.
fn builtin_editor_light() -> Editor {
    Editor {
        background: Some("#ffffff".into()),
        foreground: Some("#0a0a0a".into()),
        selection: Some("#55a0fc".into()),
        caret: Some("#0a0a0a".into()),
        active_line: Some("#f5f5f5".into()),
        gutter_background: Some("#ffffff".into()),
        line_number: Some("#737373".into()),
        active_line_number: Some("#0a0a0a".into()),
    }
}

/// Dark editor, same mapping against the default dark theme:
/// `editor.background` `#0a0a0a`; `editor.active_line.background`
/// `#171717`; `Theme.foreground` = neutral-50 `#fafafa`; `Theme.selection`
/// = `#1d4ed84d` (alpha dropped); `Theme.caret` `#fafafa`;
/// `Theme.muted_foreground` = neutral-400 `#a3a3a3`; gutter falls back to
/// `editor.background` `#0a0a0a`.
fn builtin_editor_dark() -> Editor {
    Editor {
        background: Some("#0a0a0a".into()),
        foreground: Some("#fafafa".into()),
        selection: Some("#1d4ed8".into()),
        caret: Some("#fafafa".into()),
        active_line: Some("#171717".into()),
        gutter_background: Some("#0a0a0a".into()),
        line_number: Some("#a3a3a3".into()),
        active_line_number: Some("#fafafa".into()),
    }
}

/// Light syntax: the colors the default light `HighlightTheme` defines
/// (gpui-component `src/theme/default-theme.json`, "highlight.syntax").
/// `emphasis` / `emphasis.strong` are font-style entries without colors
/// in the defaults and are deliberately absent — the schema is colors-only.
/// `comment.doc` follows the data even though gpui-component 1.0.0 forgets
/// its serde rename (the field never populates; `style()` falls back to
/// `comment`, the same color in both modes — see the fidelity guard test).
fn builtin_syntax_light() -> Syntax {
    syntax_map(&[
        ("attribute", "#957931"),
        ("boolean", "#c5060b"),
        ("comment", "#007fff"),
        ("comment.doc", "#007fff"),
        ("constant", "#c5060b"),
        ("constructor", "#0433ff"),
        ("embedded", "#333333"),
        ("function", "#0000a2"),
        ("keyword", "#0433ff"),
        ("link_text", "#0000a2"),
        ("link_uri", "#6a7293"),
        ("number", "#0433ff"),
        ("property", "#333333"),
        ("string", "#036a07"),
        ("string.escape", "#036a07"),
        ("string.regex", "#036a07"),
        ("string.special", "#d21f07"),
        ("string.special.symbol", "#d21f07"),
        ("tag", "#0433ff"),
        ("text.code.span", "#6f42c1"),
        ("text.literal", "#6f42c1"),
        ("title", "#0433ff"),
        ("type", "#6f42c1"),
        ("variable", "#333333"),
        ("variable.special", "#c5060b"),
    ])
}

/// Dark syntax: the default dark theme's colors. The defaults define no
/// `variable` color in dark mode, so the built-in omits it too — faithful
/// mirroring, not an oversight.
fn builtin_syntax_dark() -> Syntax {
    syntax_map(&[
        ("attribute", "#7faef9"),
        ("boolean", "#cc9e00"),
        ("comment", "#9d9d9d"),
        ("comment.doc", "#9d9d9d"),
        ("constant", "#cc9e00"),
        ("constructor", "#cba6f7"),
        ("embedded", "#caccca"),
        ("function", "#b3c5f3"),
        ("keyword", "#87b1f6"),
        ("link_text", "#419cff"),
        ("link_uri", "#7faef9"),
        ("number", "#cc9e00"),
        ("property", "#bcc4e0"),
        ("string", "#a3e09f"),
        ("string.escape", "#68dc7c"),
        ("string.regex", "#68dc7c"),
        ("string.special", "#a3e09f"),
        ("string.special.symbol", "#a3e09f"),
        ("tag", "#419cff"),
        ("text.code.span", "#a3e09f"),
        ("text.literal", "#a3e09f"),
        ("title", "#cc9e00"),
        ("type", "#cba6f7"),
        ("variable.special", "#419cff"),
    ])
}

fn syntax_map(pairs: &[(&str, &str)]) -> Syntax {
    Syntax(
        pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
    )
}

// ---------------------------------------------------------------------------
// Contrast warnings (decision #9: WCAG-style, warnings only)
// ---------------------------------------------------------------------------

impl Resolved {
    /// WCAG-style contrast warnings for the resolved preview: `ink`/`bg`,
    /// `code_ink`/`code_bg`, and `accent`/`bg` below the WCAG AA normal-text
    /// ratio (4.5:1). Warnings only — a theme with poor contrast still
    /// parses and resolves (decision #9 "catch unreadable themes without
    /// rejecting author intent").
    pub fn contrast_warnings(&self) -> Vec<String> {
        let mut warnings = Vec::new();
        let preview = &self.preview;
        for (pair, foreground, background) in [
            ("ink/bg", preview.ink.as_deref(), preview.bg.as_deref()),
            (
                "code_ink/code_bg",
                preview.code_ink.as_deref(),
                preview.code_bg.as_deref(),
            ),
            (
                "accent/bg",
                preview.accent.as_deref(),
                preview.bg.as_deref(),
            ),
        ] {
            if let (Some(foreground), Some(background)) = (foreground, background) {
                if let (Some(fg), Some(bg)) =
                    (parse_hex_color(foreground), parse_hex_color(background))
                {
                    let ratio = contrast_ratio(fg, bg);
                    if ratio < WCAG_AA_NORMAL_CONTRAST {
                        warnings.push(format!(
                            "{} preview: {pair} contrast {ratio:.1}:1 is below the WCAG AA {WCAG_AA_NORMAL_CONTRAST}:1 threshold",
                            self.kind.as_str()
                        ));
                    }
                }
            }
        }
        warnings
    }
}

/// WCAG 2.x relative luminance of an `0xRRGGBB` color.
fn relative_luminance(rgb: u32) -> f64 {
    fn channel(value: u32) -> f64 {
        let c = value as f64 / 255.0;
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel((rgb >> 16) & 0xff)
        + 0.7152 * channel((rgb >> 8) & 0xff)
        + 0.0722 * channel(rgb & 0xff)
}

/// WCAG contrast ratio between two `0xRRGGBB` colors (1:1 … 21:1).
fn contrast_ratio(a: u32, b: u32) -> f64 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `#rrggbb` → `0xRRGGBB` for the byte-identity assertions.
    fn hex(value: &str) -> u32 {
        u32::from_str_radix(value.trim_start_matches('#'), 16).expect("valid test color")
    }

    /// A complete two-variant theme exercising every block and key.
    const FULL_THEME: &str = r##"
schema = 1
id = "nord"
name = "Nord"

[light]
[light.preview]
bg = "#ffffff"
ink = "#1f2937"
ink_dim = "#6b7280"
accent = "#2563eb"
code_bg = "#f3f4f6"
code_ink = "#111827"
pre_bg = "#f8f5f0"
pre_border = "#e7e0d6"
quote_bar = "#d1d5db"
quote_ink = "#4b5563"
border = "#e5e7eb"
table_head_bg = "#f9fafb"

[light.chrome]
accent = "#2563eb"
active_keycap_bg = "#1d4ed8"
active_keycap_fg = "#dbeafe"
active_keycap_border = "#93c5fd"
panel_bg = "#fafafa"
hairline = "#e5e7eb"
control_border = "#d1d5db"
surface = "#ffffff"
ink = "#374151"
hover_wash = "#f3f4f6"
keycap_bg = "#f9fafb"
keycap_fg = "#6b7280"
muted = "#9ca3af"

[light.editor]
background = "#ffffff"
foreground = "#1f2937"
selection = "#55a0fc"
caret = "#0a0a0a"
active_line = "#f5f5f5"
gutter_background = "#ffffff"
line_number = "#737373"
active_line_number = "#0a0a0a"

[light.syntax]
comment = "#6b7280"
keyword = "#2563eb"
string = "#059669"
number = "#b45309"
type = "#7c3aed"
function = "#2563eb"

[dark]
[dark.preview]
bg = "#1a1c22"
ink = "#e5e7eb"
[dark.chrome]
panel_bg = "#1a1c22"
[dark.editor]
background = "#0a0a0a"
[dark.syntax]
comment = "#9d9d9d"
"##;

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
    fn schema_bump_is_rejected() {
        let errors = Theme::from_toml(
            r##"
schema = 2
id = "future"
name = "Future"
[light]
"##,
        )
        .expect_err("unknown schema version must be rejected");
        assert!(
            errors
                .iter()
                .any(|e| e.starts_with("schema:") && e.contains("unsupported schema version 2")),
            "{errors:?}"
        );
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

    #[test]
    fn malformed_toml_is_rejected() {
        let errors = Theme::from_toml("schema = ").expect_err("malformed TOML");
        assert!(errors[0].contains("invalid TOML"), "{errors:?}");
    }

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
}
