//! Theme data model: schema-version constants, the serializable
//! structs/enums mirroring the TOML schema, and the `present_pairs`
//! helpers for the fixed-key color blocks.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The schema version built-ins serialize and legacy files use (issue
/// #79). Files carrying any other value are rejected (issue #79:
/// "unknown or missing → reject").
pub const SCHEMA_VERSION: u32 = 1;

/// The manifest schema added by issue #144 (REQ-001): optional `[meta]`,
/// `[typography]`, and `[source]` tables. `schema = 1` stays 100%
/// backward-compatible; the v2 tables under `schema = 1` are rejected
/// with a "requires schema = 2" hint.
pub const SCHEMA_V2: u32 = 2;

/// The 12 preview color keys — one per `Palette` field
/// (`src/markdown_render/palette.rs`), in declaration order. `DIRTY_AMBER`
/// and `BACKDROP` stay built-in chrome and are deliberately absent.
pub(super) const PREVIEW_KEYS: &[&str] = &[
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
pub(super) const CHROME_KEYS: &[&str] = &[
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
pub(super) const EDITOR_KEYS: &[&str] = &[
    "background",
    "foreground",
    "selection",
    "caret",
    "active_line",
    "gutter_background",
    "line_number",
    "active_line_number",
];

/// The 8 optional `[meta]` keys of a `schema = 2` manifest (issue #144,
/// REQ-001), in declaration order.
pub(super) const META_KEYS: &[&str] = &[
    "author",
    "version",
    "description",
    "license",
    "homepage",
    "repository",
    "min_slate_version",
    "tags",
];

/// The 5 optional `[typography]` keys of a `schema = 2` manifest
/// (issue #144, REQ-002), in declaration order.
pub(super) const TYPOGRAPHY_KEYS: &[&str] = &[
    "body_font",
    "heading_font",
    "mono_font",
    "body_size_px",
    "line_height",
];

/// The 4 optional `[source]` keys of a `schema = 2` manifest (issue
/// #144, REQ-008), in declaration order.
pub(super) const SOURCE_KEYS: &[&str] = &["provider", "repo", "ref", "path"];

/// The semantic syntax names `SyntaxColors::style` accepts directly
/// (gpui-component 1.0.0 `src/highlighter/registry.rs:245-292`). Dotted
/// names whose first segment is one of these are also accepted through
/// `style`'s prefix fallback (e.g. `keyword.modifier` → `keyword`).
pub(crate) const SYNTAX_NAMES: &[&str] = &[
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
pub(super) const WCAG_AA_NORMAL_CONTRAST: f64 = 4.5;

/// One `<id>.slate-theme.toml` file. `light` and `dark` are both optional,
/// but at least one must be present (validated in [`Theme::validate_errors`];
/// the issue #79 acceptance criteria require a dark-only theme to be valid).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
// Option fields are skipped when absent: TOML has no null and toml 0.8
// errors on None, so serialization must omit them (issue #83 writes
// theme files back out; deserialization and validation are unaffected).
#[serde(deny_unknown_fields)]
pub struct Theme {
    /// Schema version; [`SCHEMA_VERSION`] (1) or [`SCHEMA_V2`] (2).
    pub schema: u32,
    /// Stable identifier; the file name is `<id>.slate-theme.toml`.
    pub id: String,
    /// Human-readable name shown in the switcher (#82).
    pub name: String,
    /// Optional sharing metadata (issue #144, REQ-001); `schema = 2` only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meta: Option<Meta>,
    /// Optional typography overrides (issue #144, REQ-002); `schema = 2`
    /// only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub typography: Option<Typography>,
    /// Optional install provenance (issue #144, REQ-008); `schema = 2`
    /// only. Written by the GitHub installer (#145).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    /// Light-variant overrides; absent → built-in light in full (§3.3).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub light: Option<Variant>,
    /// Dark-variant overrides; absent → built-in dark in full (§3.3).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dark: Option<Variant>,
}

/// Optional `[meta]` table of a `schema = 2` manifest (issue #144,
/// REQ-001). Every key is optional; `version` and `min_slate_version`
/// are SemVer strings validated in [`crate::theme::validate`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Meta {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_slate_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
}

/// Optional `[typography]` table of a `schema = 2` manifest (issue
/// #144, REQ-002). Font values reference system-installed families;
/// the numeric bounds are [`BODY_SIZE_PX_RANGE`] and
/// [`LINE_HEIGHT_RANGE`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Typography {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body_font: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heading_font: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mono_font: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body_size_px: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_height: Option<f32>,
}

/// Optional `[source]` table of a `schema = 2` manifest (issue #144,
/// REQ-008) — the install provenance the GitHub installer (#145)
/// records so a theme can be updated manually later.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub r#ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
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

/// Valid range of `typography.body_size_px` (issue #144, REQ-002):
/// inclusive, in CSS pixels.
pub const BODY_SIZE_PX_RANGE: std::ops::RangeInclusive<f32> = 11.0..=28.0;

/// Valid range of `typography.line_height` (issue #144, REQ-002):
/// inclusive line-height multiplier of the font size.
pub const LINE_HEIGHT_RANGE: std::ops::RangeInclusive<f32> = 1.1..=2.2;

/// Built-in default body size in pixels — the mockup's serif body
/// 16px (`markdown_render::palette::BASE_SIZE`).
pub const DEFAULT_BODY_SIZE_PX: f32 = 16.0;

/// Built-in default line-height multiplier — the mockup body's 29.6px
/// leading over its 16px size (29.6 / 16.0 = 1.85).
pub const DEFAULT_LINE_HEIGHT: f32 = 1.85;

/// Fully populated typography for a theme (issue #144, REQ-002): the
/// user `[typography]` values where present, the built-in defaults
/// elsewhere. Produced by [`Theme::resolve_typography`].
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedTypography {
    /// Body font family; empty = the built-in serif probe
    /// (`markdown_render::palette::SERIF_CANDIDATES`).
    pub body_font: String,
    /// Heading font family; empty = follows [`Self::body_font`].
    pub heading_font: String,
    /// Code font family; empty = the gpui-component default mono.
    pub mono_font: String,
    /// Body text size in pixels.
    pub body_size_px: f32,
    /// Line-height multiplier of the font size.
    pub line_height: f32,
}

impl Default for ResolvedTypography {
    fn default() -> Self {
        Self {
            body_font: String::new(),
            heading_font: String::new(),
            mono_font: String::new(),
            body_size_px: DEFAULT_BODY_SIZE_PX,
            line_height: DEFAULT_LINE_HEIGHT,
        }
    }
}

/// A non-blocking validation warning (issue #144, REQ-001/REQ-002):
/// reported next to the validation errors, never fails validation.
#[derive(Debug, Clone, PartialEq)]
pub enum ValidationWarning {
    /// `meta.min_slate_version` requires a newer slate-md than the
    /// running app; the theme still loads.
    MinSlateVersionNewer {
        /// The version the theme declares (SemVer).
        requested: String,
        /// The running app's version ([`crate::theme::SLATE_VERSION`]).
        running: String,
    },
    /// A requested `[typography]` font family is not installed on the
    /// host; the built-in default font serves instead.
    MissingFont {
        /// The offending key, e.g. `typography.body_font`.
        field: &'static str,
        /// The requested family name.
        requested: String,
        /// Human-readable description of the family that serves.
        fallback: String,
    },
}

impl std::fmt::Display for ValidationWarning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ValidationWarning::MinSlateVersionNewer { requested, running } => write!(
                f,
                "meta.min_slate_version: theme requires slate-md {requested}, running {running} \
                 (newer features may be missing; the theme still loads)"
            ),
            ValidationWarning::MissingFont {
                field,
                requested,
                fallback,
            } => write!(
                f,
                "{field}: font family {requested:?} is not installed — falling back to {fallback}"
            ),
        }
    }
}

/// Generates the `present_pairs` helper: the keys actually set in a block,
/// in declaration order, for validation and tests.
macro_rules! block_pairs {
    ($($field:ident => $key:literal),+ $(,)?) => {
        pub(super) fn present_pairs(&self) -> Vec<(&'static str, &String)> {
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
