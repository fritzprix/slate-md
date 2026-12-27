//! Issue #148 (M2, REQ-003/REQ-004/REQ-010; design §2): the right-side
//! live Theme Customizer panel.
//!
//! The panel is a plain in-flow child of the body row (the settings
//! panel's pattern — no backdrop, no click catcher), so the document
//! stays visible and usable beside it while every edit previews live.
//! [`CustomizerState`] follows the design §2 contract: `original` is the
//! snapshot at open / last save (Cancel restores it), `draft` is the
//! live edited copy, and every mutation swaps the theme slot and
//! repaints without touching disk or `theme-state.toml`. Save validates
//! the draft, upgrades `schema = 1` → `2` when v2 fields are present,
//! writes atomically through [`theme_manage::write_theme_atomic`],
//! records the SHA-256 of the written bytes in `last_saved_hash`
//! (the #150 watcher's self-write suppression key), and commits the
//! active theme through the #91 `refresh_theme` contract (repaint +
//! `theme-state.toml`).
//!
//! [`ExternalChange`] is the design §3 conflict signal; the watcher
//! that populates it lands with #150, so the field stays `None` here.
//!
//! Entry points (REQ-004): the Themes picker gains `Edit` on user rows
//! and `Duplicate & Edit` on the built-in row, the Settings panel gains
//! a `Customize…` row, and opening the panel closes the mutually
//! exclusive menus (Themes, File, PDF, context menu).
//!
//! Issue #173 (M2, REQ-004/REQ-005/REQ-006): the panel is framed as
//! collapsible accordion sections, overridden typography/color/syntax
//! fields expose `Reset`, `← Settings` returns to the Settings slot
//! without silently discarding dirty edits, and Escape closes an inner
//! popover first while leaving an open customizer in place.
//!
//! Issue #174 (M3, REQ-007–REQ-010): font fields open a searchable
//! Default / Bundled / System picker, numeric typography fields gain
//! bounded steppers and inline range errors, color swatches open an
//! HSL picker kept in sync with `#rrggbb`, and syntax-key add offers a
//! filterable `SYNTAX_NAMES` list.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use super::customizer_pickers::{
    bundled_font_choices, filter_syntax_names, font_selector_fragment, format_hex, hsl_to_rgb,
    matches_query, normalize_system_fonts, numeric_hint, numeric_range_error, rgb_to_hsl,
    step_body_size, step_line_height, system_font_choices,
};
use super::*;
use crate::bundled_fonts;
use crate::theme::{
    self, Chrome, Editor, Meta, Preview, SCHEMA_V2, Syntax, Theme, Typography, Variant,
};
use crate::theme_manage;
use gpui::{Entity, Window};
use gpui_component::input::Input;
use sha2::{Digest, Sha256};

/// Which of the four per-variant color blocks a field belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ColorBlock {
    Preview,
    Chrome,
    Editor,
    Syntax,
}

impl ColorBlock {
    /// The stable field-id prefix (`"<id>:<key>"`) and panel order key.
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Preview => "preview",
            Self::Chrome => "chrome",
            Self::Editor => "editor",
            Self::Syntax => "syntax",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        match id {
            "preview" => Some(Self::Preview),
            "chrome" => Some(Self::Chrome),
            "editor" => Some(Self::Editor),
            "syntax" => Some(Self::Syntax),
            _ => None,
        }
    }
}

/// The 12 [`Preview`] keys — the file key and its panel label. The order
/// here is the panel order and the field-id order (deterministic for the
/// headless tests).
pub(crate) const PREVIEW_KEYS: [(&str, &str); 12] = [
    ("bg", "Background"),
    ("ink", "Ink"),
    ("ink_dim", "Dim ink"),
    ("accent", "Accent"),
    ("code_bg", "Code background"),
    ("code_ink", "Code ink"),
    ("pre_bg", "Pre background"),
    ("pre_border", "Pre border"),
    ("quote_bar", "Quote bar"),
    ("quote_ink", "Quote ink"),
    ("border", "Border"),
    ("table_head_bg", "Table head"),
];

/// The 13 [`Chrome`] keys (file key, panel label).
pub(crate) const CHROME_KEYS: [(&str, &str); 13] = [
    ("accent", "Accent"),
    ("active_keycap_bg", "Active keycap bg"),
    ("active_keycap_fg", "Active keycap fg"),
    ("active_keycap_border", "Active keycap border"),
    ("panel_bg", "Panel background"),
    ("hairline", "Hairline"),
    ("control_border", "Control border"),
    ("surface", "Surface"),
    ("ink", "Ink"),
    ("hover_wash", "Hover wash"),
    ("keycap_bg", "Keycap bg"),
    ("keycap_fg", "Keycap fg"),
    ("muted", "Muted"),
];

/// The 8 [`Editor`] keys (file key, panel label).
pub(crate) const EDITOR_KEYS: [(&str, &str); 8] = [
    ("background", "Background"),
    ("foreground", "Foreground"),
    ("selection", "Selection"),
    ("caret", "Caret"),
    ("active_line", "Active line"),
    ("gutter_background", "Gutter background"),
    ("line_number", "Line number"),
    ("active_line_number", "Active line number"),
];

/// The three text `[typography]` keys (file key, panel label).
const TYPOGRAPHY_TEXT_KEYS: [(&str, &str); 3] = [
    ("body_font", "Body font"),
    ("heading_font", "Heading font"),
    ("mono_font", "Mono font"),
];

/// The two numeric `[typography]` keys (file key, panel label).
const TYPOGRAPHY_NUMBER_KEYS: [(&str, &str); 2] = [
    ("body_size_px", "Body size px"),
    ("line_height", "Line height"),
];

/// The three editable `[meta]` keys (file key, panel label); `name` is
/// the theme-level field and gets its own row above the meta block.
const META_KEYS: [(&str, &str); 3] = [
    ("author", "Author"),
    ("version", "Version"),
    ("description", "Description"),
];

/// Issue #173 (REQ-005): the six accordion sections, in panel order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum CustomizerSection {
    Typography,
    Preview,
    Chrome,
    Editor,
    Syntax,
    Details,
}

impl CustomizerSection {
    pub(crate) const ALL: [Self; 6] = [
        Self::Typography,
        Self::Preview,
        Self::Chrome,
        Self::Editor,
        Self::Syntax,
        Self::Details,
    ];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Typography => "typography",
            Self::Preview => "preview",
            Self::Chrome => "chrome",
            Self::Editor => "editor",
            Self::Syntax => "syntax",
            Self::Details => "details",
        }
    }

    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Typography => "Typography",
            Self::Preview => "Preview Colors",
            Self::Chrome => "Chrome Colors",
            Self::Editor => "Editor Colors",
            Self::Syntax => "Syntax Colors",
            Self::Details => "Details",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Typography => "Fonts, size, and line height for the rendered document",
            Self::Preview => "Colors of the rendered Markdown document",
            Self::Chrome => "Colors of the app chrome, explorer, and panels",
            Self::Editor => "Colors of the source editor",
            Self::Syntax => "Syntax highlight colors for source and code blocks",
            Self::Details => "Theme name and metadata",
        }
    }
}

/// Issue #173 (REQ-006) / design §2: at most one customizer popover is
/// open. M3 fills in the real font/color/syntax pickers; Escape already
/// closes whichever picker is active.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ActivePicker {
    Font { field_id: String },
    Color { field_id: String },
    SyntaxKey,
}

/// Which HSL channel a color-picker stepper adjusts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HslChannel {
    Hue,
    Saturation,
    Lightness,
}

/// Default open sections on customizer launch (REQ-005).
pub(crate) fn default_expanded_sections() -> BTreeSet<CustomizerSection> {
    BTreeSet::from([CustomizerSection::Typography, CustomizerSection::Preview])
}

/// The fixed field ids (name, typography, meta, static color blocks).
/// Syntax keys and the dynamic `syntax:<key>` inputs are added at open.
fn static_field_ids() -> Vec<String> {
    let mut ids = vec!["name".to_string()];
    ids.extend(
        TYPOGRAPHY_TEXT_KEYS
            .iter()
            .chain(TYPOGRAPHY_NUMBER_KEYS.iter())
            .map(|(key, _)| format!("typography:{key}")),
    );
    ids.extend(META_KEYS.iter().map(|(key, _)| format!("meta:{key}")));
    for block in [ColorBlock::Preview, ColorBlock::Chrome, ColorBlock::Editor] {
        ids.extend(color_field_ids(block));
    }
    ids
}

/// The static color field ids of one block (unit-tested for completeness
/// against the key tables).
fn color_field_ids(block: ColorBlock) -> Vec<String> {
    let keys: &[(&str, &str)] = match block {
        ColorBlock::Preview => &PREVIEW_KEYS,
        ColorBlock::Chrome => &CHROME_KEYS,
        ColorBlock::Editor => &EDITOR_KEYS,
        ColorBlock::Syntax => &[],
    };
    keys.iter()
        .map(|(key, _)| format!("{}:{key}", block.id()))
        .collect()
}

/// Design §3: an external change detected on the edited file while the
/// customizer holds it. The #150 watcher populates this; the conflict
/// banner (`Reload from Disk` / `Keep My Edits`) renders from it.
pub(crate) struct ExternalChange {
    /// The changed file — the banner names it (issue #150).
    pub(crate) path: PathBuf,
    /// The disk content as a parsed theme — `Err` = invalid TOML/schema
    /// (the decision matrix keeps the last valid theme on invalid
    /// input, and the banner reports the parse errors).
    pub(crate) disk: Result<Theme, Vec<String>>,
}

/// Issue #148 / design §2: the live customizer state — the design
/// contract fields plus the app-side capture the cancel path and the
/// #91/#100 contracts need.
pub(crate) struct CustomizerState {
    pub(crate) theme_id: String,
    pub(crate) file_path: PathBuf,
    /// The snapshot at open / last save — Cancel restores it.
    pub(crate) original: Theme,
    /// The live edited copy — every mutation previews from this.
    pub(crate) draft: Theme,
    pub(crate) dirty: bool,
    pub(crate) edit_variant: VariantKind,
    /// Design §3 conflict signal (#150 wires the watcher).
    pub(crate) external_conflict: Option<ExternalChange>,
    /// SHA-256 of the last written bytes — the #150 self-write filter.
    pub(crate) last_saved_hash: Option<[u8; 32]>,
    // ---- Issue #148 app-side additions (not in the §2 sketch) ----
    /// The theme slot exactly as it stood when the panel opened
    /// (`None` = the built-in). Cancel restores this with zero writes.
    pub(crate) slot_at_open: Option<Theme>,
    /// The app variant at open — Cancel restores the mode without a
    /// `theme-state.toml` write.
    pub(crate) variant_at_open: VariantKind,
    /// The committed theme id at open — the picker/settings sync key.
    /// Unread until #150's watcher needs it to tell a self-induced
    /// change from an external one.
    #[allow(dead_code)]
    pub(crate) committed_id_at_open: String,
    /// The inline non-blocking message line (save errors, invalid
    /// values on commit, warnings).
    pub(crate) message: Option<String>,
    /// One [`InputState`] per editable field, keyed by field id.
    pub(crate) inputs: BTreeMap<String, Entity<InputState>>,
    /// The "add syntax key" pair at the bottom of the syntax section.
    pub(crate) syntax_key_input: Entity<InputState>,
    pub(crate) syntax_value_input: Entity<InputState>,
    /// Issue #173 (REQ-005): which accordion sections are expanded.
    pub(crate) expanded_sections: BTreeSet<CustomizerSection>,
    /// Issue #173 (REQ-006): the innermost customizer popover, if any.
    pub(crate) active_popover: Option<ActivePicker>,
    /// Issue #174: shared filter input for the font and syntax pickers.
    pub(crate) picker_query: Entity<InputState>,
    /// Issue #173 (REQ-004): `← Settings` on a dirty draft waits for an
    /// explicit discard so unsaved edits are never dropped silently.
    pub(crate) pending_return_to_settings: bool,
    /// True after a successful Save in this customizer session. A clean
    /// `← Settings` then keeps the committed draft instead of restoring
    /// the open-time slot.
    pub(crate) saved_in_session: bool,
}

impl CustomizerState {
    /// WCAG AA contrast warnings of the live draft (design: inline,
    /// non-blocking; `Resolved::contrast_warnings` is the #144 helper).
    pub(crate) fn contrast_warnings(&self) -> Vec<String> {
        self.draft.resolve(self.edit_variant).contrast_warnings()
    }

    /// The missing-font notices of the live draft (REQ-010).
    pub(crate) fn font_warnings(&self, available: &dyn Fn(&str) -> bool) -> Vec<String> {
        theme::font_warnings(&self.draft, available)
            .into_iter()
            .map(|warning| warning.to_string())
            .collect()
    }

    /// The validation errors of the live draft — they block Save, never
    /// the live preview.
    pub(crate) fn validation_errors(&self) -> Vec<String> {
        theme::validate(&self.draft)
    }
}

// ---------------------------------------------------------------------------
// Pure helpers (unit-tested below; no GPUI dependency)
// ---------------------------------------------------------------------------

/// `Ok(None)` = the field clears its override (empty input), `Ok(Some)`
/// = the normalized `#rrggbb` value, `Err` = an invalid color the user
/// must fix (the message names their input).
fn normalize_color(raw: &str) -> Result<Option<String>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let candidate = if trimmed.starts_with('#') {
        trimmed.to_string()
    } else {
        format!("#{trimmed}")
    };
    match theme::parse_hex_color(&candidate) {
        Some(_) => Ok(Some(candidate.to_lowercase())),
        None => Err(format!("invalid color {trimmed:?}")),
    }
}

/// Empty-after-trim text clears the override (`None`); otherwise the
/// trimmed string.
fn trim_to_none(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// SHA-256 of `bytes` — the `last_saved_hash` key (sha2 is already a
/// direct dependency for the #145 installer). `pub(crate)` for the
/// headless tests' save-hash assertion.
pub(crate) fn sha256_hex(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// The design's save rule: a `schema = 1` draft that carries v2 fields
/// (`[meta]` / `[typography]` / `[source]`) upgrades to `schema = 2`
/// before serialization — `validate` rejects those tables on schema 1.
fn upgrade_schema_to_v2(draft: &mut Theme) {
    if draft.schema < SCHEMA_V2
        && (draft.typography.is_some() || draft.meta.is_some() || draft.source.is_some())
    {
        draft.schema = SCHEMA_V2;
    }
}

/// The effective (override-merged, built-in-filled) color map of one
/// resolved block — the panel's display values.
fn resolved_colors(resolved: &theme::Resolved, block: ColorBlock) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let mut push = |key: &str, value: &Option<String>| {
        if let Some(value) = value {
            map.insert(key.to_string(), value.clone());
        }
    };
    match block {
        ColorBlock::Preview => {
            let p = &resolved.preview;
            push("bg", &p.bg);
            push("ink", &p.ink);
            push("ink_dim", &p.ink_dim);
            push("accent", &p.accent);
            push("code_bg", &p.code_bg);
            push("code_ink", &p.code_ink);
            push("pre_bg", &p.pre_bg);
            push("pre_border", &p.pre_border);
            push("quote_bar", &p.quote_bar);
            push("quote_ink", &p.quote_ink);
            push("border", &p.border);
            push("table_head_bg", &p.table_head_bg);
        }
        ColorBlock::Chrome => {
            let c = &resolved.chrome;
            push("accent", &c.accent);
            push("active_keycap_bg", &c.active_keycap_bg);
            push("active_keycap_fg", &c.active_keycap_fg);
            push("active_keycap_border", &c.active_keycap_border);
            push("panel_bg", &c.panel_bg);
            push("hairline", &c.hairline);
            push("control_border", &c.control_border);
            push("surface", &c.surface);
            push("ink", &c.ink);
            push("hover_wash", &c.hover_wash);
            push("keycap_bg", &c.keycap_bg);
            push("keycap_fg", &c.keycap_fg);
            push("muted", &c.muted);
        }
        ColorBlock::Editor => {
            let e = &resolved.editor;
            push("background", &e.background);
            push("foreground", &e.foreground);
            push("selection", &e.selection);
            push("caret", &e.caret);
            push("active_line", &e.active_line);
            push("gutter_background", &e.gutter_background);
            push("line_number", &e.line_number);
            push("active_line_number", &e.active_line_number);
        }
        ColorBlock::Syntax => {
            for (key, value) in &resolved.syntax.0 {
                map.insert(key.clone(), value.clone());
            }
        }
    }
    map
}

/// Writes (or clears, `None`) one color override into the draft's
/// variant block for `kind` — the other variant is never touched (the
/// design's "adds overrides for that mood without corrupting the
/// existing variant").
fn apply_color_override(
    draft: &mut Theme,
    kind: VariantKind,
    block: ColorBlock,
    key: &str,
    value: Option<String>,
) {
    let variant = match kind {
        VariantKind::Light => draft.light.get_or_insert_with(Variant::default),
        VariantKind::Dark => draft.dark.get_or_insert_with(Variant::default),
    };
    match block {
        ColorBlock::Preview => {
            let block = variant.preview.get_or_insert_with(Preview::default);
            match key {
                "bg" => block.bg = value,
                "ink" => block.ink = value,
                "ink_dim" => block.ink_dim = value,
                "accent" => block.accent = value,
                "code_bg" => block.code_bg = value,
                "code_ink" => block.code_ink = value,
                "pre_bg" => block.pre_bg = value,
                "pre_border" => block.pre_border = value,
                "quote_bar" => block.quote_bar = value,
                "quote_ink" => block.quote_ink = value,
                "border" => block.border = value,
                "table_head_bg" => block.table_head_bg = value,
                _ => {}
            }
        }
        ColorBlock::Chrome => {
            let block = variant.chrome.get_or_insert_with(Chrome::default);
            match key {
                "accent" => block.accent = value,
                "active_keycap_bg" => block.active_keycap_bg = value,
                "active_keycap_fg" => block.active_keycap_fg = value,
                "active_keycap_border" => block.active_keycap_border = value,
                "panel_bg" => block.panel_bg = value,
                "hairline" => block.hairline = value,
                "control_border" => block.control_border = value,
                "surface" => block.surface = value,
                "ink" => block.ink = value,
                "hover_wash" => block.hover_wash = value,
                "keycap_bg" => block.keycap_bg = value,
                "keycap_fg" => block.keycap_fg = value,
                "muted" => block.muted = value,
                _ => {}
            }
        }
        ColorBlock::Editor => {
            let block = variant.editor.get_or_insert_with(Editor::default);
            match key {
                "background" => block.background = value,
                "foreground" => block.foreground = value,
                "selection" => block.selection = value,
                "caret" => block.caret = value,
                "active_line" => block.active_line = value,
                "gutter_background" => block.gutter_background = value,
                "line_number" => block.line_number = value,
                "active_line_number" => block.active_line_number = value,
                _ => {}
            }
        }
        ColorBlock::Syntax => {
            let block = variant.syntax.get_or_insert_with(Syntax::default);
            match value {
                Some(value) => {
                    block.0.insert(key.to_string(), value);
                }
                None => {
                    block.0.remove(key);
                }
            }
        }
    }
}

/// Writes (or clears) one `[typography]` field of the draft.
fn apply_typography_field(draft: &mut Theme, key: &str, value: Option<String>) {
    let table = draft.typography.get_or_insert_with(Typography::default);
    match key {
        "body_font" => table.body_font = value,
        "heading_font" => table.heading_font = value,
        "mono_font" => table.mono_font = value,
        "body_size_px" => table.body_size_px = value.and_then(|v| v.parse().ok()),
        "line_height" => table.line_height = value.and_then(|v| v.parse().ok()),
        _ => {}
    }
}

/// Writes (or clears) one `[meta]` field of the draft.
fn apply_meta_field(draft: &mut Theme, key: &str, value: Option<String>) {
    let table = draft.meta.get_or_insert_with(Meta::default);
    match key {
        "author" => table.author = value,
        "version" => table.version = value,
        "description" => table.description = value,
        _ => {}
    }
}

/// The display value of one field id — what its input shows. Pure (no
/// entities, no GPUI) so the unit tests exercise it directly.
fn field_value_for(draft: &Theme, edit_variant: VariantKind, field_id: &str) -> String {
    if let Some(key) = field_id.strip_prefix("syntax:") {
        let resolved = draft.resolve(edit_variant);
        return resolved.syntax.0.get(key).cloned().unwrap_or_default();
    }
    match field_id {
        "name" => draft.name.clone(),
        "typography:body_font" | "typography:heading_font" | "typography:mono_font" => {
            let key = field_id
                .strip_prefix("typography:")
                .and_then(|k| k.split_once('_').map(|(head, _)| head))
                .unwrap_or("body");
            draft
                .typography
                .as_ref()
                .and_then(|t| match key {
                    "body" => t.body_font.clone(),
                    "heading" => t.heading_font.clone(),
                    _ => t.mono_font.clone(),
                })
                .unwrap_or_default()
        }
        "typography:body_size_px" => draft
            .typography
            .as_ref()
            .and_then(|t| t.body_size_px)
            .map(|v| v.to_string())
            .unwrap_or_else(|| theme::DEFAULT_BODY_SIZE_PX.to_string()),
        "typography:line_height" => draft
            .typography
            .as_ref()
            .and_then(|t| t.line_height)
            .map(|v| v.to_string())
            .unwrap_or_else(|| theme::DEFAULT_LINE_HEIGHT.to_string()),
        "meta:author" | "meta:version" | "meta:description" => draft
            .meta
            .as_ref()
            .and_then(|m| match field_id {
                "meta:author" => m.author.clone(),
                "meta:version" => m.version.clone(),
                _ => m.description.clone(),
            })
            .unwrap_or_default(),
        other => {
            let Some((block_id, key)) = other.split_once(':') else {
                return String::new();
            };
            let Some(block) = ColorBlock::from_id(block_id) else {
                return String::new();
            };
            let resolved = draft.resolve(edit_variant);
            resolved_colors(&resolved, block)
                .get(key)
                .cloned()
                .unwrap_or_default()
        }
    }
}

/// The draft variant for `kind`, if the theme file carries one.
fn draft_variant(draft: &Theme, kind: VariantKind) -> Option<&Variant> {
    match kind {
        VariantKind::Light => draft.light.as_ref(),
        VariantKind::Dark => draft.dark.as_ref(),
    }
}

/// The explicit color override of one key in the draft's `kind` variant,
/// or `None` when the field is showing a resolved default.
fn color_override(
    draft: &Theme,
    kind: VariantKind,
    block: ColorBlock,
    key: &str,
) -> Option<String> {
    let variant = draft_variant(draft, kind)?;
    match block {
        ColorBlock::Preview => {
            let preview = variant.preview.as_ref()?;
            match key {
                "bg" => preview.bg.clone(),
                "ink" => preview.ink.clone(),
                "ink_dim" => preview.ink_dim.clone(),
                "accent" => preview.accent.clone(),
                "code_bg" => preview.code_bg.clone(),
                "code_ink" => preview.code_ink.clone(),
                "pre_bg" => preview.pre_bg.clone(),
                "pre_border" => preview.pre_border.clone(),
                "quote_bar" => preview.quote_bar.clone(),
                "quote_ink" => preview.quote_ink.clone(),
                "border" => preview.border.clone(),
                "table_head_bg" => preview.table_head_bg.clone(),
                _ => None,
            }
        }
        ColorBlock::Chrome => {
            let chrome = variant.chrome.as_ref()?;
            match key {
                "accent" => chrome.accent.clone(),
                "active_keycap_bg" => chrome.active_keycap_bg.clone(),
                "active_keycap_fg" => chrome.active_keycap_fg.clone(),
                "active_keycap_border" => chrome.active_keycap_border.clone(),
                "panel_bg" => chrome.panel_bg.clone(),
                "hairline" => chrome.hairline.clone(),
                "control_border" => chrome.control_border.clone(),
                "surface" => chrome.surface.clone(),
                "ink" => chrome.ink.clone(),
                "hover_wash" => chrome.hover_wash.clone(),
                "keycap_bg" => chrome.keycap_bg.clone(),
                "keycap_fg" => chrome.keycap_fg.clone(),
                "muted" => chrome.muted.clone(),
                _ => None,
            }
        }
        ColorBlock::Editor => {
            let editor = variant.editor.as_ref()?;
            match key {
                "background" => editor.background.clone(),
                "foreground" => editor.foreground.clone(),
                "selection" => editor.selection.clone(),
                "caret" => editor.caret.clone(),
                "active_line" => editor.active_line.clone(),
                "gutter_background" => editor.gutter_background.clone(),
                "line_number" => editor.line_number.clone(),
                "active_line_number" => editor.active_line_number.clone(),
                _ => None,
            }
        }
        ColorBlock::Syntax => variant
            .syntax
            .as_ref()
            .and_then(|syntax| syntax.0.get(key).cloned()),
    }
}

/// Issue #173 (REQ-006): true when the active draft carries an explicit
/// override for `field_id` in `edit_variant`.
pub(crate) fn is_field_overridden(
    draft: &Theme,
    edit_variant: VariantKind,
    field_id: &str,
) -> bool {
    if let Some(key) = field_id.strip_prefix("typography:") {
        return draft
            .typography
            .as_ref()
            .is_some_and(|typography| match key {
                "body_font" => typography.body_font.is_some(),
                "heading_font" => typography.heading_font.is_some(),
                "mono_font" => typography.mono_font.is_some(),
                "body_size_px" => typography.body_size_px.is_some(),
                "line_height" => typography.line_height.is_some(),
                _ => false,
            });
    }
    if let Some(key) = field_id.strip_prefix("syntax:") {
        return color_override(draft, edit_variant, ColorBlock::Syntax, key).is_some();
    }
    let Some((block_id, key)) = field_id.split_once(':') else {
        return false;
    };
    let Some(block) = ColorBlock::from_id(block_id) else {
        return false;
    };
    color_override(draft, edit_variant, block, key).is_some()
}

/// Override count shown on a section badge for the current variant.
fn section_override_count(
    draft: &Theme,
    edit_variant: VariantKind,
    section: CustomizerSection,
) -> usize {
    match section {
        CustomizerSection::Typography => TYPOGRAPHY_TEXT_KEYS
            .iter()
            .chain(TYPOGRAPHY_NUMBER_KEYS.iter())
            .filter(|(key, _)| {
                is_field_overridden(draft, edit_variant, &format!("typography:{key}"))
            })
            .count(),
        CustomizerSection::Preview => PREVIEW_KEYS
            .iter()
            .filter(|(key, _)| is_field_overridden(draft, edit_variant, &format!("preview:{key}")))
            .count(),
        CustomizerSection::Chrome => CHROME_KEYS
            .iter()
            .filter(|(key, _)| is_field_overridden(draft, edit_variant, &format!("chrome:{key}")))
            .count(),
        CustomizerSection::Editor => EDITOR_KEYS
            .iter()
            .filter(|(key, _)| is_field_overridden(draft, edit_variant, &format!("editor:{key}")))
            .count(),
        CustomizerSection::Syntax => draft_variant(draft, edit_variant)
            .and_then(|variant| variant.syntax.as_ref())
            .map(|syntax| syntax.0.len())
            .unwrap_or(0),
        CustomizerSection::Details => 1 + META_KEYS.len(),
    }
}

/// Paths recorded by [`open_path_with_default_app`] while tests run
/// (PR #159 finding G1): the test harness must not spawn desktop
/// processes (`xdg-open` / `open` / `explorer`) — it records the
/// requested path instead, so tests can assert on it.
#[cfg(test)]
static RECORDED_OPENS: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// The paths [`open_path_with_default_app`] recorded since the last
/// [`clear_recorded_opens`], in call order. Test-only (PR #159 G1).
#[cfg(test)]
pub(crate) fn recorded_opens() -> Vec<PathBuf> {
    RECORDED_OPENS
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone()
}

/// Empties the [`RECORDED_OPENS`] log. Test-only (PR #159 G1).
#[cfg(test)]
pub(crate) fn clear_recorded_opens() {
    RECORDED_OPENS
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clear();
}

/// Opens `path` with the OS default handler (REQ-004 — the themes
/// folder and the theme file itself). A failed spawn is silent, the
/// same contract as [`crate::app::pdf_flow`]'s reveal helper. Under
/// `#[cfg(test)]` the path is recorded in [`RECORDED_OPENS`] instead of
/// spawned — `cargo test` must never launch desktop file-manager or
/// editor processes on the host (PR #159 finding G1); see
/// [`recorded_opens`].
pub(crate) fn open_path_with_default_app(path: &Path) {
    #[cfg(test)]
    {
        RECORDED_OPENS
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .push(path.to_path_buf());
        return;
    }
    #[cfg(not(test))]
    {
        #[cfg(target_os = "macos")]
        let mut command = {
            let mut command = std::process::Command::new("open");
            command.arg(path);
            command
        };
        #[cfg(target_os = "windows")]
        let mut command = {
            let mut command = std::process::Command::new("explorer");
            command.arg(path.display().to_string());
            command
        };
        #[cfg(all(unix, not(target_os = "macos")))]
        let mut command = {
            let mut command = std::process::Command::new("xdg-open");
            command.arg(path);
            command
        };
        let _ = command.spawn();
    }
}

// ---------------------------------------------------------------------------
// The SlateApp handlers
// ---------------------------------------------------------------------------

impl SlateApp {
    /// The core open (design §2): close the mutually exclusive menus,
    /// capture the cancel/restore state, spawn one input per field, and
    /// start the live preview. `dir` is the themes dir the file lives
    /// in; `theme` is the parsed file (user theme or a fresh duplicate).
    fn open_customizer(
        &mut self,
        theme: Theme,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // REQ-004: opening the customizer dismisses the menus it
        // competes with. `close_theme_menu` also ends any hover
        // preview, so the slot capture below sees the committed state.
        self.close_theme_menu(cx);
        self.close_file_menu(cx);
        self.close_pdf_menu(cx);
        self.close_context_menu(cx);
        // Issue #172 (REQ-004): the customizer replaces Settings in the
        // shared right-side slot. Closing Settings also drops the GitHub
        // install form so it cannot outlive the panel that hosts it.
        self.close_settings(cx);

        let file_path = theme_manage::theme_file_path(&dir, &theme.id);
        let slot_at_open = crate::theme::active_user_theme();
        let variant = editor_theme::active_variant(cx);
        let committed_id = crate::theme::active_theme_id(variant);
        let last_saved_hash = fs::read(&file_path).ok().map(|bytes| sha256_hex(&bytes));
        let draft = theme.clone();
        let syntax_key_input = cx.new(|cx| InputState::new(window, cx).placeholder("key"));
        let syntax_value_input = cx.new(|cx| InputState::new(window, cx).placeholder("#rrggbb"));
        let picker_query = cx.new(|cx| InputState::new(window, cx).placeholder("Filter"));
        self.theme_customizer = Some(CustomizerState {
            theme_id: theme.id.clone(),
            file_path,
            original: theme,
            draft: draft.clone(),
            dirty: false,
            edit_variant: variant,
            external_conflict: None,
            last_saved_hash,
            slot_at_open,
            variant_at_open: variant,
            committed_id_at_open: committed_id,
            message: None,
            inputs: BTreeMap::new(),
            syntax_key_input,
            syntax_value_input,
            expanded_sections: default_expanded_sections(),
            active_popover: None,
            picker_query: picker_query.clone(),
            pending_return_to_settings: false,
            saved_in_session: false,
        });
        self.spawn_field_inputs(window, cx);
        self.subscribe_picker_query(&picker_query, window, cx);
        self.apply_customizer_preview(cx);
        cx.notify();
    }

    /// REQ-004 entry point — the Themes picker's `Edit` on a user row.
    /// A vanished file (deleted between the rescan and the click)
    /// toasts instead of opening.
    pub(crate) fn edit_theme(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dir) = theme_manage::themes_dir() else {
            self.show_toast("theme directory unavailable", cx);
            return;
        };
        match theme_manage::rescan(&dir)
            .themes
            .into_iter()
            .find(|t| t.id == id)
        {
            Some(theme) => self.open_customizer(theme, dir, window, cx),
            None => self.show_toast(format!("no theme file for id {id:?}"), cx),
        }
    }

    /// REQ-003 entry point — `Duplicate & Edit` on a built-in: the
    /// built-in stays pristine, the unique user copy
    /// ([`theme_manage::duplicate_builtin`]'s collision rule) opens in
    /// the customizer.
    pub(crate) fn duplicate_and_edit_builtin(
        &mut self,
        kind: VariantKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dir) = theme_manage::themes_dir() else {
            self.show_toast("theme directory unavailable", cx);
            return;
        };
        match theme_manage::duplicate_builtin(&dir, kind) {
            Ok(theme) => self.open_customizer(theme, dir, window, cx),
            Err(err) => self.show_toast(err.to_string(), cx),
        }
    }

    /// REQ-004 entry point — the Settings panel's `Customize…` row:
    /// the committed user theme opens directly; the built-in goes
    /// through `Duplicate & Edit` (a built-in has no file to edit).
    /// A preset also has no file, so it duplicates into a user copy.
    #[allow(dead_code)] // headless tests still call the Settings customizer entry
    pub(crate) fn customize_active_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let variant = editor_theme::active_variant(cx);
        let id = crate::theme::active_theme_id(variant);
        if id.starts_with("builtin-") {
            self.duplicate_and_edit_builtin(variant, window, cx);
        } else if crate::theme_presets::is_builtin_preset_id(&id) {
            self.duplicate_and_edit_preset(id, window, cx);
        } else {
            self.edit_theme(id, window, cx);
        }
    }

    /// Issue #172 (REQ-003): `Duplicate & Edit` on a preset — the
    /// registry preset stays read-only; the unique user copy opens in
    /// the customizer.
    pub(crate) fn duplicate_and_edit_preset(
        &mut self,
        preset_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dir) = theme_manage::themes_dir() else {
            self.show_toast("theme directory unavailable", cx);
            return;
        };
        match theme_manage::duplicate_preset(&dir, &preset_id) {
            Ok(theme) => self.open_customizer(theme, dir, window, cx),
            Err(err) => self.show_toast(err.to_string(), cx),
        }
    }

    /// Issue #172 (REQ-003): `+ New Theme` duplicates the active theme
    /// (or the built-in when no user/preset theme is active) and opens
    /// the new copy in the customizer.
    pub(crate) fn new_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let variant = editor_theme::active_variant(cx);
        let id = crate::theme::active_theme_id(variant);
        if id.starts_with("builtin-") {
            self.duplicate_and_edit_builtin(variant, window, cx);
            return;
        }
        if crate::theme_presets::is_builtin_preset_id(&id) {
            self.duplicate_and_edit_preset(id, window, cx);
            return;
        }
        let Some(dir) = theme_manage::themes_dir() else {
            self.show_toast("theme directory unavailable", cx);
            return;
        };
        let source = theme_manage::theme_file_path(&dir, &id);
        match theme_manage::import(&dir, &source) {
            Ok(imported) => self.open_customizer(imported.theme, dir, window, cx),
            Err(err) => self.show_toast(err.to_string(), cx),
        }
    }

    /// Design §2 Cancel: restore the slot and the mode exactly as they
    /// stood at open — zero disk writes, zero `theme-state.toml`
    /// writes. The inputs die with the state.
    pub(crate) fn cancel_customizer(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.theme_customizer.take() else {
            return;
        };
        crate::theme::set_active_user_theme(state.slot_at_open);
        let mode = match state.variant_at_open {
            VariantKind::Light => ThemeMode::Light,
            VariantKind::Dark => ThemeMode::Dark,
        };
        gpui_component::Theme::change(mode, None, cx);
        editor_theme::apply_active_editor_theme(cx);
        cx.notify();
    }

    /// The panel's variant switcher: switches which mood the draft edits
    /// **and** what the app live-previews (the document repaints in the
    /// new mood without a `theme-state.toml` write), then re-syncs every
    /// input to the new variant's effective values.
    pub(crate) fn set_edit_variant(
        &mut self,
        kind: VariantKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        {
            let Some(state) = self.theme_customizer.as_mut() else {
                return;
            };
            if state.edit_variant == kind {
                return;
            }
            state.edit_variant = kind;
            state.message = None;
        }
        self.apply_customizer_preview(cx);
        self.resync_inputs(window, cx);
        cx.notify();
    }

    /// The live-preview half of every mutation (design §2): the slot
    /// holds the draft and every window repaints — no disk write, no
    /// state write. The mode follows `edit_variant` so the panel's
    /// variant switcher previews that mood on the document.
    fn apply_customizer_preview(&mut self, cx: &mut Context<Self>) {
        let (draft, variant) = match self.theme_customizer.as_ref() {
            Some(state) => (state.draft.clone(), state.edit_variant),
            None => return,
        };
        let mode = match variant {
            VariantKind::Light => ThemeMode::Light,
            VariantKind::Dark => ThemeMode::Dark,
        };
        crate::theme::set_active_user_theme(Some(draft));
        gpui_component::Theme::change(mode, None, cx);
        editor_theme::apply_active_editor_theme(cx);
        cx.notify();
    }

    /// Applies one field's raw input text to the draft and live-previews
    /// it. `Err` = the value did not apply (invalid color/number) — the
    /// subscription surfaces it inline on Enter/Blur; the `Change`
    /// subscription ignores it silently while the user is mid-typing.
    pub(crate) fn apply_field(
        &mut self,
        field_id: &str,
        raw: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let result = {
            let Some(state) = self.theme_customizer.as_mut() else {
                return Err("the customizer is closed".to_string());
            };
            if field_id == "name" {
                state.draft.name = raw.trim().to_string();
                state.dirty = true;
                Ok(())
            } else if let Some(key) = field_id.strip_prefix("typography:") {
                match key {
                    "body_font" | "heading_font" | "mono_font" => {
                        apply_typography_field(&mut state.draft, key, trim_to_none(raw));
                        state.dirty = true;
                        Ok(())
                    }
                    "body_size_px" | "line_height" => match normalize_number(raw) {
                        Ok(Some(value)) => {
                            apply_typography_field(&mut state.draft, key, Some(value));
                            state.dirty = true;
                            Ok(())
                        }
                        Ok(None) => {
                            apply_typography_field(&mut state.draft, key, None);
                            state.dirty = true;
                            Ok(())
                        }
                        Err(message) => Err(message),
                    },
                    _ => Ok(()),
                }
            } else if let Some(key) = field_id.strip_prefix("meta:") {
                apply_meta_field(&mut state.draft, key, trim_to_none(raw));
                state.dirty = true;
                Ok(())
            } else {
                let Some((block_id, key)) = field_id.split_once(':') else {
                    return Err(format!("unknown field {field_id:?}"));
                };
                let Some(block) = ColorBlock::from_id(block_id) else {
                    return Err(format!("unknown color block {block_id:?}"));
                };
                match normalize_color(raw) {
                    Ok(value) => {
                        apply_color_override(
                            &mut state.draft,
                            state.edit_variant,
                            block,
                            key,
                            value,
                        );
                        state.dirty = true;
                        Ok(())
                    }
                    Err(message) => Err(message),
                }
            }
        };
        if result.is_ok() {
            self.apply_customizer_preview(cx);
        }
        result
    }

    /// The test seam for one color edit (the subscription routes
    /// through the same path): empty clears the override, a bare hex
    /// gains its `#`, invalid input is `Err`.
    #[cfg(test)]
    pub(crate) fn set_draft_color(
        &mut self,
        block: ColorBlock,
        key: &str,
        raw: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let field_id = format!("{}:{key}", block.id());
        self.apply_field(&field_id, raw, cx)
    }

    /// The test seam for one `[typography]` edit.
    #[cfg(test)]
    pub(crate) fn set_draft_typography(
        &mut self,
        field: &str,
        raw: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.apply_field(&format!("typography:{field}"), raw, cx)
    }

    /// The test seam for one `[meta]` edit (the UI goes through
    /// [`apply_field`](Self::apply_field)'s `meta:<key>` ids).
    #[cfg(test)]
    pub(crate) fn set_draft_meta(
        &mut self,
        field: &str,
        raw: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.apply_field(&format!("meta:{field}"), raw, cx)
    }

    /// The test seam for the theme name edit.
    #[cfg(test)]
    pub(crate) fn set_draft_name(
        &mut self,
        raw: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.apply_field("name", raw, cx)
    }

    /// The syntax section's add row: validates the pair, writes the
    /// override into the draft, clears both inputs, and live-previews.
    pub(crate) fn commit_syntax_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (key, value) = {
            let Some(state) = self.theme_customizer.as_ref() else {
                return;
            };
            (
                state.syntax_key_input.read(cx).value().to_string(),
                state.syntax_value_input.read(cx).value().to_string(),
            )
        };
        let key = key.trim().to_string();
        if key.is_empty() {
            self.set_customizer_message("the syntax key must not be empty".to_string(), cx);
            return;
        }
        let normalized = match normalize_color(&value) {
            Ok(Some(value)) => value,
            Ok(None) => {
                self.set_customizer_message("the syntax color must not be empty".to_string(), cx);
                return;
            }
            Err(message) => {
                self.set_customizer_message(message, cx);
                return;
            }
        };
        {
            let Some(state) = self.theme_customizer.as_mut() else {
                return;
            };
            apply_color_override(
                &mut state.draft,
                state.edit_variant,
                ColorBlock::Syntax,
                &key,
                Some(normalized),
            );
            state.dirty = true;
            state.message = None;
        }
        let key_input = self
            .theme_customizer
            .as_ref()
            .map(|state| state.syntax_key_input.clone());
        let value_input = self
            .theme_customizer
            .as_ref()
            .map(|state| state.syntax_value_input.clone());
        if let Some(input) = key_input {
            input.update(cx, |state, state_cx| {
                state.set_value(String::new(), window, state_cx)
            });
        }
        if let Some(input) = value_input {
            input.update(cx, |state, state_cx| {
                state.set_value(String::new(), window, state_cx)
            });
        }
        self.apply_customizer_preview(cx);
        // The added key needs its own input row (spawn skips existing
        // ids and subscribes the new one).
        self.spawn_field_inputs(window, cx);
        cx.notify();
    }

    /// Design §2 Save: validate → schema upgrade → serialize → atomic
    /// write → record the hash → `original = draft`, `dirty = false` →
    /// commit the active theme (repaint + `theme-state.toml`). Validation
    /// errors block the write and surface inline; contrast/font warnings
    /// never do (REQ-010).
    pub(crate) fn save_customizer(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        if let Some(message) = self.pending_customizer_input_error(cx) {
            self.set_customizer_message(message.clone(), cx);
            return Err(message);
        }
        let (id, dir, text) = {
            let Some(state) = self.theme_customizer.as_mut() else {
                return Err("the customizer is closed".to_string());
            };
            if state.draft.name.trim().is_empty() {
                let message = "name must not be empty".to_string();
                state.message = Some(message.clone());
                cx.notify();
                return Err(message);
            }
            // The v2 upgrade runs **before** validation: a `schema = 1`
            // file that gains its first `[typography]`/`[meta]` edit is
            // a valid v2 theme, and `theme::validate` would otherwise
            // reject the v2 fields on the stale `schema = 1`.
            upgrade_schema_to_v2(&mut state.draft);
            let errors = theme::validate(&state.draft);
            if !errors.is_empty() {
                state.message = Some(errors.join("; "));
                cx.notify();
                return Err(errors.join("; "));
            }
            let text = toml::to_string(&state.draft).map_err(|err| format!("serialize: {err}"))?;
            let dir = state
                .file_path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."));
            (state.theme_id.clone(), dir, text)
        };
        if let Err(err) = theme_manage::write_theme_atomic(&dir, &id, &text) {
            let message = err.to_string();
            self.set_customizer_message(message.clone(), cx);
            return Err(message);
        }
        {
            let Some(state) = self.theme_customizer.as_mut() else {
                return Ok(());
            };
            state.last_saved_hash = Some(sha256_hex(text.as_bytes()));
            state.original = state.draft.clone();
            state.dirty = false;
            state.external_conflict = None;
            state.pending_return_to_settings = false;
            state.saved_in_session = true;
            state.message = Some(format!("Saved {id}"));
        }
        // The commit: the slot holds the saved draft, the #91
        // `refresh_theme` contract repaints every window and persists
        // `theme-state.toml` (the acceptance criterion "persists across
        // restarts").
        if let Some(draft) = self
            .theme_customizer
            .as_ref()
            .map(|state| state.draft.clone())
        {
            crate::theme::set_active_user_theme(Some(draft));
        }
        self.refresh_theme(cx);
        // The Settings panel's theme list follows a renamed theme.
        if self.settings_open {
            if let Some(dir) = theme_manage::themes_dir() {
                let out = theme_manage::rescan(&dir);
                self.settings_themes = out.themes;
                self.settings_invalid = out.invalid;
            }
        }
        cx.notify();
        Ok(())
    }

    // ----- Issue #150: hot-reload & conflict handlers (design §3) -------

    /// Issue #150 (design §3): capture an external change on the
    /// edited file while the customizer holds it and is dirty — the
    /// disk version lands in [`ExternalChange`]; the conflict banner
    /// renders from it and the draft stays untouched until the user
    /// chooses (REQ-006: never silently overwrite either side).
    pub(crate) fn watch_raise_conflict(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(state) = self.theme_customizer.as_mut() else {
            return;
        };
        let disk = fs::read_to_string(path)
            .map_err(|err| vec![format!("cannot read {}: {err}", path.display())])
            .and_then(|text| Theme::from_toml(&text));
        state.external_conflict = Some(ExternalChange {
            path: path.to_path_buf(),
            disk,
        });
        cx.notify();
    }

    /// Design §3: load the disk version into the open customizer —
    /// `original = draft = disk`, the dirty flag and the conflict
    /// banner clear, the inputs resync, and the live preview repaints.
    /// `Err` = the disk version did not load; the draft, the message
    /// line, and (when up) the banner stay untouched.
    fn reload_customizer_from_disk(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let (path, id) = match self.theme_customizer.as_ref() {
            Some(state) => (state.file_path.clone(), state.theme_id.clone()),
            None => return Ok(()),
        };
        let bytes = fs::read(&path).map_err(|err| format!("cannot read {id}: {err}"))?;
        let text = String::from_utf8(bytes.clone())
            .map_err(|_| format!("{id} on disk is not valid UTF-8"))?;
        let theme = Theme::from_toml(&text)
            .map_err(|errors| format!("{id} on disk is invalid: {}", errors.join("; ")))?;
        let hash = sha256_hex(&bytes);
        {
            let state = self
                .theme_customizer
                .as_mut()
                .expect("the customizer is open");
            state.original = theme.clone();
            state.draft = theme.clone();
            state.dirty = false;
            state.external_conflict = None;
            // The disk bytes become the self-write baseline: a later
            // event carrying the same content is the app's own state,
            // never a second external edit (design §3).
            state.last_saved_hash = Some(hash);
            state.message = Some(format!("Reloaded {id} from disk"));
        }
        self.apply_customizer_preview(cx);
        self.resync_inputs(window, cx);
        cx.notify();
        Ok(())
    }

    /// REQ-006 **Reload from Disk** — and the design §3 clean-path
    /// reload the watcher drives when the customizer holds the changed
    /// file with no unsaved edits. The disk version replaces the draft;
    /// a disk version that still does not load keeps the banner (when
    /// up) and explains inline.
    pub(crate) fn reload_from_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(message) = self.reload_customizer_from_disk(window, cx) {
            self.set_customizer_message(message, cx);
        }
    }

    /// REQ-006 **Keep My Edits**: dismiss the banner; the draft stays
    /// dirty and untouched — a later Save writes it over the disk
    /// version.
    pub(crate) fn keep_my_edits(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = self.theme_customizer.as_mut() {
            state.external_conflict = None;
        }
        cx.notify();
    }

    /// REQ-004 — `Open Themes Folder`: create the directory when absent
    /// and reveal it with the OS default handler.
    pub(crate) fn open_themes_folder(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = theme_manage::themes_dir() else {
            self.show_toast("theme directory unavailable", cx);
            return;
        };
        if let Err(err) = fs::create_dir_all(&dir) {
            self.show_toast(format!("cannot create the themes dir: {err}"), cx);
            return;
        }
        open_path_with_default_app(&dir);
    }

    /// REQ-004 — `Open in External Editor`: open the committed theme's
    /// file with the OS default handler. The built-in has no file, so
    /// the established built-in-edit path runs first (`Duplicate &
    /// Edit`'s duplicate) and the fresh copy opens.
    pub(crate) fn open_theme_file_externally(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = theme_manage::themes_dir() else {
            self.show_toast("theme directory unavailable", cx);
            return;
        };
        let variant = editor_theme::active_variant(cx);
        let id = crate::theme::active_theme_id(variant);
        let mut path = theme_manage::theme_file_path(&dir, &id);
        if !path.is_file() {
            match theme_manage::duplicate_builtin(&dir, variant) {
                Ok(theme) => path = theme_manage::theme_file_path(&dir, &theme.id),
                Err(err) => {
                    self.show_toast(err.to_string(), cx);
                    return;
                }
            }
        }
        open_path_with_default_app(&path);
    }

    /// Issue #173 (REQ-005): expand or collapse one accordion section.
    /// Field values and dirty state stay untouched.
    pub(crate) fn toggle_customizer_section(
        &mut self,
        section: CustomizerSection,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.theme_customizer.as_mut() else {
            return;
        };
        if !state.expanded_sections.remove(&section) {
            state.expanded_sections.insert(section);
        }
        cx.notify();
    }

    /// Issue #173 (REQ-006): close the innermost customizer popover.
    pub(crate) fn close_customizer_popover(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = self.theme_customizer.as_mut() {
            state.active_popover = None;
        }
        cx.notify();
    }

    /// Test seam: mark an inner picker open so layered Escape can be
    /// asserted before M3 ships the real popover UI.
    #[cfg(test)]
    pub(crate) fn open_customizer_popover(&mut self, picker: ActivePicker, cx: &mut Context<Self>) {
        if matches!(picker, ActivePicker::Font { .. }) {
            self.ensure_system_fonts(cx);
        }
        if let Some(state) = self.theme_customizer.as_mut() {
            state.active_popover = Some(picker);
        }
        cx.notify();
    }

    /// Issue #174 (REQ-007): cache OS font families once per session.
    fn ensure_system_fonts(&mut self, cx: &mut Context<Self>) {
        if self.cached_system_fonts.is_some() {
            return;
        }
        let names = cx.text_system().all_font_names();
        self.cached_system_fonts = Some(normalize_system_fonts(
            names,
            &bundled_fonts::bundled_font_families(),
        ));
    }

    fn picker_query_text(&self, cx: &App) -> String {
        self.theme_customizer
            .as_ref()
            .map(|state| state.picker_query.read(cx).value().to_string())
            .unwrap_or_default()
    }

    fn subscribe_picker_query(
        &mut self,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe_in(
            input,
            window,
            move |this, emitter, ev: &InputEvent, _window, cx| {
                let stale = this
                    .theme_customizer
                    .as_ref()
                    .map(|state| state.picker_query.entity_id())
                    != Some(emitter.entity_id());
                if stale {
                    return;
                }
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            },
        )
        .detach();
    }

    fn clear_picker_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self
            .theme_customizer
            .as_ref()
            .map(|state| state.picker_query.clone())
        else {
            return;
        };
        input.update(cx, |state, state_cx| {
            state.set_value(String::new(), window, state_cx)
        });
    }

    /// Issue #174 (REQ-007): open the searchable font picker for one field.
    pub(crate) fn open_font_picker(
        &mut self,
        field_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_system_fonts(cx);
        self.clear_picker_query(window, cx);
        if let Some(state) = self.theme_customizer.as_mut() {
            state.active_popover = Some(ActivePicker::Font { field_id });
        }
        cx.notify();
    }

    /// Apply a font picker choice. `None` clears the override (Default).
    pub(crate) fn select_customizer_font(
        &mut self,
        family: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(field_id) =
            self.theme_customizer
                .as_ref()
                .and_then(|state| match &state.active_popover {
                    Some(ActivePicker::Font { field_id }) => Some(field_id.clone()),
                    _ => None,
                })
        else {
            return;
        };
        let raw = family.clone().unwrap_or_default();
        let _ = self.apply_field(&field_id, &raw, cx);
        if let Some(input) = self
            .theme_customizer
            .as_ref()
            .and_then(|state| state.inputs.get(&field_id).cloned())
        {
            let display = field_value_for(
                &self.theme_customizer.as_ref().expect("open").draft,
                self.theme_customizer.as_ref().expect("open").edit_variant,
                &field_id,
            );
            input.update(cx, |state, state_cx| {
                state.set_value(display, window, state_cx)
            });
        }
        self.close_customizer_popover(cx);
    }

    /// Issue #174 (REQ-008): step a numeric typography field and clamp.
    pub(crate) fn step_customizer_number(
        &mut self,
        field_id: &str,
        delta: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = field_id.strip_prefix("typography:") else {
            return;
        };
        let current = self
            .theme_customizer
            .as_ref()
            .map(|state| field_value_for(&state.draft, state.edit_variant, field_id))
            .and_then(|raw| raw.parse::<f32>().ok())
            .unwrap_or(match key {
                "body_size_px" => crate::theme::DEFAULT_BODY_SIZE_PX,
                "line_height" => crate::theme::DEFAULT_LINE_HEIGHT,
                _ => return,
            });
        let next = match key {
            "body_size_px" => step_body_size(current, delta),
            "line_height" => step_line_height(current, delta),
            _ => return,
        };
        let raw = if key == "line_height" {
            format!("{next:.2}")
        } else {
            format!("{next:.0}")
        };
        let _ = self.apply_field(field_id, &raw, cx);
        if let Some(input) = self
            .theme_customizer
            .as_ref()
            .and_then(|state| state.inputs.get(field_id).cloned())
        {
            input.update(cx, |state, state_cx| state.set_value(raw, window, state_cx));
        }
        if let Some(state) = self.theme_customizer.as_mut() {
            state.message = None;
        }
    }

    /// Issue #174 (REQ-009): open the color picker for one swatch.
    pub(crate) fn open_color_picker(&mut self, field_id: String, cx: &mut Context<Self>) {
        if let Some(state) = self.theme_customizer.as_mut() {
            state.active_popover = Some(ActivePicker::Color { field_id });
        }
        cx.notify();
    }

    fn apply_picker_color(&mut self, hex: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(field_id) =
            self.theme_customizer
                .as_ref()
                .and_then(|state| match &state.active_popover {
                    Some(ActivePicker::Color { field_id }) => Some(field_id.clone()),
                    _ => None,
                })
        else {
            return;
        };
        if self.apply_field(&field_id, hex, cx).is_ok() {
            if let Some(input) = self
                .theme_customizer
                .as_ref()
                .and_then(|state| state.inputs.get(&field_id).cloned())
            {
                input.update(cx, |state, state_cx| {
                    state.set_value(hex.to_string(), window, state_cx)
                });
            }
            if let Some(state) = self.theme_customizer.as_mut() {
                state.message = None;
            }
        }
    }

    pub(crate) fn select_customizer_swatch(
        &mut self,
        hex: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_picker_color(&hex, window, cx);
    }

    pub(crate) fn adjust_customizer_hsl(
        &mut self,
        channel: HslChannel,
        delta: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(field_id) =
            self.theme_customizer
                .as_ref()
                .and_then(|state| match &state.active_popover {
                    Some(ActivePicker::Color { field_id }) => Some(field_id.clone()),
                    _ => None,
                })
        else {
            return;
        };
        let current = self
            .theme_customizer
            .as_ref()
            .map(|state| field_value_for(&state.draft, state.edit_variant, &field_id))
            .unwrap_or_default();
        let rgb = theme::parse_hex_color(&current).unwrap_or(0x808080);
        let (mut h, mut s, mut l) = rgb_to_hsl(rgb);
        match channel {
            HslChannel::Hue => h = (h + delta).rem_euclid(360.0),
            HslChannel::Saturation => s = (s + delta).clamp(0.0, 1.0),
            HslChannel::Lightness => l = (l + delta).clamp(0.0, 1.0),
        }
        let hex = format_hex(hsl_to_rgb(h, s, l));
        self.apply_picker_color(&hex, window, cx);
    }

    /// Issue #174 (REQ-010): open the syntax-key picker.
    pub(crate) fn open_syntax_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_picker_query(window, cx);
        if let Some(state) = self.theme_customizer.as_mut() {
            state.active_popover = Some(ActivePicker::SyntaxKey);
        }
        cx.notify();
    }

    pub(crate) fn select_syntax_key(
        &mut self,
        key: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(input) = self
            .theme_customizer
            .as_ref()
            .map(|state| state.syntax_key_input.clone())
        else {
            return;
        };
        input.update(cx, |state, state_cx| state.set_value(key, window, state_cx));
        self.close_customizer_popover(cx);
    }

    /// Issue #173 (REQ-006): clear one override, resync its input to the
    /// resolved default, mark the draft dirty, and live-preview.
    pub(crate) fn reset_customizer_field(
        &mut self,
        field_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        {
            let Some(state) = self.theme_customizer.as_mut() else {
                return;
            };
            if !is_field_overridden(&state.draft, state.edit_variant, field_id) {
                return;
            }
            if let Some(key) = field_id.strip_prefix("typography:") {
                apply_typography_field(&mut state.draft, key, None);
            } else if let Some(key) = field_id.strip_prefix("syntax:") {
                apply_color_override(
                    &mut state.draft,
                    state.edit_variant,
                    ColorBlock::Syntax,
                    key,
                    None,
                );
            } else if let Some((block_id, key)) = field_id.split_once(':') {
                let Some(block) = ColorBlock::from_id(block_id) else {
                    return;
                };
                apply_color_override(&mut state.draft, state.edit_variant, block, key, None);
            } else {
                return;
            }
            state.dirty = true;
            state.message = None;
        }
        self.apply_customizer_preview(cx);
        let update = self.theme_customizer.as_ref().and_then(|state| {
            state.inputs.get(field_id).cloned().map(|input| {
                (
                    input,
                    field_value_for(&state.draft, state.edit_variant, field_id),
                )
            })
        });
        if let Some((input, value)) = update {
            input.update(cx, |input_state, input_cx| {
                input_state.set_value(value, window, input_cx)
            });
        }
        cx.notify();
    }

    /// Issue #173 (REQ-004): `← Settings`. A clean draft closes the
    /// customizer and opens Settings. A dirty draft shows an inline
    /// confirmation instead of discarding edits.
    pub(crate) fn request_return_to_settings(&mut self, cx: &mut Context<Self>) {
        let dirty = match self.theme_customizer.as_ref() {
            Some(state) => state.dirty,
            None => return,
        };
        if dirty {
            if let Some(state) = self.theme_customizer.as_mut() {
                state.pending_return_to_settings = true;
            }
            cx.notify();
            return;
        }
        self.leave_customizer_for_settings(false, cx);
    }

    /// Dismiss the dirty `← Settings` confirmation and keep editing.
    pub(crate) fn keep_editing_customizer(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = self.theme_customizer.as_mut() {
            state.pending_return_to_settings = false;
        }
        cx.notify();
    }

    /// Confirm discarding unsaved customizer edits and return to Settings.
    pub(crate) fn discard_and_return_to_settings(&mut self, cx: &mut Context<Self>) {
        self.leave_customizer_for_settings(true, cx);
    }

    /// Close the customizer and open Settings. Discard, and a clean exit
    /// that never saved, restore the open-time slot the same way Cancel
    /// does. After a successful Save the committed draft stays active.
    fn leave_customizer_for_settings(&mut self, discard: bool, cx: &mut Context<Self>) {
        let keep_saved = self
            .theme_customizer
            .as_ref()
            .is_some_and(|state| state.saved_in_session && !state.dirty);
        if discard || !keep_saved {
            self.cancel_customizer(cx);
        } else if self.theme_customizer.take().is_some() {
            cx.notify();
        }
        self.open_settings(cx);
    }

    /// Issue #174 (REQ-008/REQ-009): typed values that never landed in
    /// the draft still block Save, so an out-of-range number or invalid
    /// hex cannot be skipped by leaving the last valid preview in place.
    fn pending_customizer_input_error(&self, cx: &App) -> Option<String> {
        let state = self.theme_customizer.as_ref()?;
        for (field_id, input) in &state.inputs {
            let text = input.read(cx).value().to_string();
            if let Some(key) = field_id.strip_prefix("typography:") {
                if let Some(message) = numeric_range_error(key, &text) {
                    return Some(message);
                }
                continue;
            }
            if field_id == "name" || field_id.starts_with("meta:") {
                continue;
            }
            if !text.trim().is_empty() {
                if let Err(message) = normalize_color(&text) {
                    return Some(message);
                }
            }
        }
        None
    }

    /// Sets the inline message line (the save/validation/error row).
    fn set_customizer_message(&mut self, message: String, cx: &mut Context<Self>) {
        if let Some(state) = self.theme_customizer.as_mut() {
            state.message = Some(message);
        }
        cx.notify();
    }

    /// Spawns one [`InputState`] per field id (static fields + the
    /// union of both variants' resolved syntax keys), seeds each with
    /// the effective display value, and subscribes it to the draft.
    fn spawn_field_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut field_ids = static_field_ids();
        let mut syntax_keys: BTreeSet<String> = BTreeSet::new();
        if let Some(state) = self.theme_customizer.as_ref() {
            for kind in [VariantKind::Light, VariantKind::Dark] {
                syntax_keys.extend(state.draft.resolve(kind).syntax.0.keys().cloned());
            }
        }
        field_ids.extend(syntax_keys.iter().map(|key| format!("syntax:{key}")));
        for field_id in field_ids {
            let exists = self
                .theme_customizer
                .as_ref()
                .is_some_and(|state| state.inputs.contains_key(&field_id));
            if exists {
                continue;
            }
            let input = cx.new(|cx| InputState::new(window, cx));
            let value = match self.theme_customizer.as_ref() {
                Some(state) => field_value_for(&state.draft, state.edit_variant, &field_id),
                None => String::new(),
            };
            input.update(cx, |state, state_cx| {
                state.set_value(value, window, state_cx)
            });
            self.subscribe_field(&input, field_id.clone(), window, cx);
            if let Some(state) = self.theme_customizer.as_mut() {
                state.inputs.insert(field_id, input);
            }
        }
    }

    /// One field's subscription (the folder-menu inline-input pattern):
    /// the emitter-identity guard drops events from inputs a variant
    /// switch or a re-open replaced. `Change` applies live and ignores
    /// mid-typing errors silently; Enter/Blur surface them inline.
    fn subscribe_field(
        &mut self,
        input: &Entity<InputState>,
        field_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe_in(
            input,
            window,
            move |this, emitter, ev: &InputEvent, _window, cx| {
                let stale = this
                    .theme_customizer
                    .as_ref()
                    .and_then(|state| state.inputs.get(&field_id))
                    .map(|current| current.entity_id())
                    != Some(emitter.entity_id());
                if stale {
                    return;
                }
                let text = emitter.read(cx).value().to_string();
                match ev {
                    InputEvent::Change => {
                        if let Some(key) = field_id.strip_prefix("typography:") {
                            if let Some(message) = numeric_range_error(key, &text) {
                                // Keep the last valid preview: do not
                                // apply an out-of-range typed value.
                                this.set_customizer_message(message, cx);
                                return;
                            }
                        }
                        if field_id.contains(':')
                            && !field_id.starts_with("typography:")
                            && !field_id.starts_with("meta:")
                            && normalize_color(&text).is_err()
                            && !text.trim().is_empty()
                        {
                            if let Err(message) = normalize_color(&text) {
                                this.set_customizer_message(message, cx);
                            }
                            return;
                        }
                        let _ = this.apply_field(&field_id, &text, cx);
                        if this
                            .theme_customizer
                            .as_ref()
                            .is_some_and(|state| state.message.is_some())
                        {
                            this.set_customizer_message(String::new(), cx);
                            if let Some(state) = this.theme_customizer.as_mut() {
                                state.message = None;
                            }
                        }
                    }
                    InputEvent::PressEnter { .. } | InputEvent::Blur => {
                        if let Some(key) = field_id.strip_prefix("typography:") {
                            if let Some(message) = numeric_range_error(key, &text) {
                                this.set_customizer_message(message, cx);
                                return;
                            }
                        }
                        if let Err(message) = this.apply_field(&field_id, &text, cx) {
                            this.set_customizer_message(message, cx);
                        }
                    }
                    InputEvent::Focus => {}
                }
            },
        )
        .detach();
    }

    /// Re-seeds every input from the live state (the variant switcher
    /// changes the effective values behind every field).
    fn resync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let updates: Vec<(Entity<InputState>, String)> = match self.theme_customizer.as_ref() {
            Some(state) => state
                .inputs
                .iter()
                .map(|(field_id, input)| {
                    (
                        input.clone(),
                        field_value_for(&state.draft, state.edit_variant, field_id),
                    )
                })
                .collect(),
            None => return,
        };
        for (input, value) in updates {
            input.update(cx, |state, state_cx| {
                state.set_value(value, window, state_cx)
            });
        }
    }

    /// Issue #148: the right-side panel (design §2/§3 layout) — the
    /// settings panel's in-flow pattern: a fixed column beside the
    /// document, no backdrop. Every row is a `debug_selector` probe.
    pub(crate) fn customizer_panel(&self, cx: &App) -> AnyElement {
        let Some(state) = self.theme_customizer.as_ref() else {
            return div().id("theme-customizer-none").into_any_element();
        };
        let c = self.theme_colors;
        let resolved = state.draft.resolve(state.edit_variant);
        let errors = state.validation_errors();
        let mut contrast = state.contrast_warnings();
        contrast
            .extend(state.font_warnings(&|name| markdown_render::family_is_installed(cx, name)));

        let save_entity = self.entity.clone();
        let cancel_entity = self.entity.clone();
        let back_entity = self.entity.clone();

        let mut panel = div()
            .id("theme-customizer-panel")
            .debug_selector(|| "theme-customizer-panel".to_string())
            .flex_none()
            .w(px(360.))
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .px_2()
            .py_2()
            .border_l_1()
            .border_color(rgb(c.hairline))
            .bg(rgb(c.panel_bg))
            .text_color(rgb(c.ink));

        // ----- Header: ← Settings + the edited theme + the dirty marker -----
        panel = panel.child(
            div()
                .id("theme-customizer-header")
                .debug_selector(|| "theme-customizer-header".to_string())
                .flex()
                .flex_col()
                .gap(px(4.))
                .px_2()
                .pb(px(4.))
                .child(customizer_button(
                    "theme-customizer-back".to_string(),
                    "← Settings",
                    false,
                    &c,
                    Box::new(move |_, cx| {
                        back_entity.update(cx, |this, cx| this.request_return_to_settings(cx))
                    }),
                ))
                .child(
                    div()
                        .id("theme-customizer-title")
                        .debug_selector(|| "theme-customizer-title".to_string())
                        .text_sm()
                        .child(format!(
                            "Customize: {}{}",
                            state.draft.name,
                            if state.dirty { " •" } else { "" }
                        )),
                ),
        );

        if state.active_popover.is_some() {
            panel = panel.child(self.customizer_picker_panel(state, &c, cx));
        }

        if state.pending_return_to_settings {
            let discard_entity = self.entity.clone();
            let keep_entity = self.entity.clone();
            let mut confirm_actions = div()
                .id("theme-customizer-return-actions")
                .debug_selector(|| "theme-customizer-return-actions".to_string())
                .flex()
                .flex_row()
                .gap(px(4.));
            confirm_actions = confirm_actions.child(customizer_button(
                "theme-customizer-return-discard".to_string(),
                "Discard edits",
                true,
                &c,
                Box::new(move |_, cx| {
                    discard_entity.update(cx, |this, cx| this.discard_and_return_to_settings(cx))
                }),
            ));
            confirm_actions = confirm_actions.child(customizer_button(
                "theme-customizer-return-keep".to_string(),
                "Keep editing",
                false,
                &c,
                Box::new(move |_, cx| {
                    keep_entity.update(cx, |this, cx| this.keep_editing_customizer(cx))
                }),
            ));
            panel = panel.child(
                div()
                    .id("theme-customizer-return-confirm")
                    .debug_selector(|| "theme-customizer-return-confirm".to_string())
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .mx_2()
                    .mb(px(4.))
                    .px_2()
                    .py(px(4.))
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(c.accent))
                    .bg(rgb(c.hover_wash))
                    .text_xs()
                    .child("Unsaved edits — discard them and return to Settings?")
                    .child(confirm_actions),
            );
        }

        // ----- Conflict banner (issue #150, REQ-006 / design §3) -----
        // At the top of the panel: the external change is named, the
        // disk version's parse errors surface when it is invalid, and
        // the two explicit choices never write until clicked.
        if let Some(conflict) = &state.external_conflict {
            let file_name = conflict
                .path
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| "the theme file".to_string());
            let detail = match &conflict.disk {
                Ok(_) => String::new(),
                Err(errors) => format!(
                    " (invalid on disk: {})",
                    errors.first().map(String::as_str).unwrap_or_default()
                ),
            };
            let reload_entity = self.entity.clone();
            let keep_entity = self.entity.clone();
            let mut conflict_actions = div()
                .id("theme-customizer-conflict-actions")
                .debug_selector(|| "theme-customizer-conflict-actions".to_string())
                .flex()
                .flex_row()
                .gap(px(4.));
            conflict_actions = conflict_actions.child(customizer_button(
                "theme-customizer-conflict-reload".to_string(),
                "Reload from Disk",
                true,
                &c,
                Box::new(move |window, cx| {
                    reload_entity.update(cx, |this, cx| this.reload_from_disk(window, cx))
                }),
            ));
            conflict_actions = conflict_actions.child(customizer_button(
                "theme-customizer-conflict-keep".to_string(),
                "Keep My Edits",
                false,
                &c,
                Box::new(move |_, cx| keep_entity.update(cx, |this, cx| this.keep_my_edits(cx))),
            ));
            panel = panel.child(
                div()
                    .id("theme-customizer-conflict")
                    .debug_selector(|| "theme-customizer-conflict".to_string())
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .mx_2()
                    .mb(px(4.))
                    .px_2()
                    .py(px(4.))
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(c.accent))
                    .bg(rgb(c.hover_wash))
                    .text_xs()
                    .child(format!(
                        "{file_name} changed on disk{detail} — reload it or keep your edits."
                    ))
                    .child(conflict_actions),
            );
        }

        // ----- The variant switcher (REQ-003: toggleable inside the panel) -----
        let mut variant_row = div()
            .id("theme-customizer-variant-row")
            .debug_selector(|| "theme-customizer-variant-row".to_string())
            .flex()
            .flex_row()
            .px_2()
            .pb(px(4.))
            .gap(px(4.));
        for kind in [VariantKind::Light, VariantKind::Dark] {
            let active = state.edit_variant == kind;
            let variant_entity = self.entity.clone();
            variant_row = variant_row.child(customizer_button(
                format!("theme-customizer-variant-{}", kind.as_str()),
                kind.as_str(),
                active,
                &c,
                Box::new(move |window, cx| {
                    variant_entity.update(cx, |this, cx| this.set_edit_variant(kind, window, cx))
                }),
            ));
        }
        panel = panel.child(variant_row);

        // ----- Save / Cancel (design §2) -----
        let mut action_row = div()
            .id("theme-customizer-actions")
            .debug_selector(|| "theme-customizer-actions".to_string())
            .flex()
            .flex_row()
            .px_2()
            .pb(px(4.))
            .gap(px(4.));
        action_row = action_row.child(customizer_button(
            "theme-customizer-save".to_string(),
            "Save",
            true,
            &c,
            Box::new(move |_, cx| {
                save_entity.update(cx, |this, cx| {
                    // Errors surface inline (`state.message`); the
                    // button has nowhere else to report them.
                    this.save_customizer(cx).ok();
                })
            }),
        ));
        action_row = action_row.child(customizer_button(
            "theme-customizer-cancel".to_string(),
            "Cancel",
            false,
            &c,
            Box::new(move |_, cx| cancel_entity.update(cx, |this, cx| this.cancel_customizer(cx))),
        ));
        panel = panel.child(action_row);

        // ----- The inline message line -----
        // Issue #174: a typed out-of-range number or invalid hex is
        // shown even before Save, including when the input change
        // arrived without an InputEvent::Change (programmatic set).
        let pending = self.pending_customizer_input_error(cx);
        if let Some(message) = state.message.clone().or(pending) {
            panel = panel.child(
                div()
                    .id("theme-customizer-message")
                    .debug_selector(|| "theme-customizer-message".to_string())
                    .px_3()
                    .py(px(2.))
                    .text_xs()
                    .text_color(rgb(c.accent))
                    .child(message),
            );
        }

        // ----- Warnings (REQ-010: non-blocking, never gate Save) -----
        for (index, warning) in contrast.iter().enumerate() {
            panel = panel.child(
                div()
                    .id(format!("theme-customizer-warning-{index}"))
                    .debug_selector(move || format!("theme-customizer-warning-{index}"))
                    .px_3()
                    .py(px(1.))
                    .text_xs()
                    .text_color(rgb(c.muted))
                    .child(warning.clone()),
            );
        }

        // ----- Validation errors (block Save only) -----
        for (index, error) in errors.iter().enumerate() {
            panel = panel.child(
                div()
                    .id(format!("theme-customizer-error-{index}"))
                    .debug_selector(move || format!("theme-customizer-error-{index}"))
                    .px_3()
                    .py(px(1.))
                    .text_xs()
                    .text_color(rgb(0xe06c75))
                    .child(error.clone()),
            );
        }

        // ----- Accordion sections (issue #173, REQ-005) -----
        for section in CustomizerSection::ALL {
            let expanded = state.expanded_sections.contains(&section);
            let count = section_override_count(&state.draft, state.edit_variant, section);
            panel = panel.child(self.customizer_accordion_header(section, expanded, count, &c));
            if !expanded {
                continue;
            }
            let body_id = format!("theme-customizer-section-body-{}", section.id());
            let mut body = div()
                .id(body_id.clone())
                .debug_selector({
                    let body_id = body_id.clone();
                    move || body_id.clone()
                })
                .flex()
                .flex_col()
                .mx_2()
                .mb(px(6.))
                .border_1()
                .border_color(rgb(c.hairline))
                .rounded_sm();
            match section {
                CustomizerSection::Typography => {
                    for (key, label) in TYPOGRAPHY_TEXT_KEYS.iter() {
                        let field_id = format!("typography:{key}");
                        body = body.child(self.customizer_font_row(&field_id, label, &c));
                    }
                    for (key, label) in TYPOGRAPHY_NUMBER_KEYS.iter() {
                        let field_id = format!("typography:{key}");
                        body = body.child(self.customizer_number_row(&field_id, label, key, &c));
                    }
                    body = body.child(
                        div()
                            .id("theme-customizer-font-hint")
                            .debug_selector(|| "theme-customizer-font-hint".to_string())
                            .px_2()
                            .py(px(4.))
                            .text_xs()
                            .text_color(rgb(c.muted))
                            .child(
                                "System fonts installed on this computer appear in the picker. Install a font on the OS to use it here.",
                            ),
                    );
                }
                CustomizerSection::Details => {
                    body = body.child(self.customizer_text_row("name", "Display name", &c));
                    for (key, label) in META_KEYS.iter() {
                        let field_id = format!("meta:{key}");
                        body = body.child(self.customizer_text_row(&field_id, label, &c));
                    }
                }
                CustomizerSection::Preview
                | CustomizerSection::Chrome
                | CustomizerSection::Editor
                | CustomizerSection::Syntax => {
                    let block = match section {
                        CustomizerSection::Preview => ColorBlock::Preview,
                        CustomizerSection::Chrome => ColorBlock::Chrome,
                        CustomizerSection::Editor => ColorBlock::Editor,
                        CustomizerSection::Syntax => ColorBlock::Syntax,
                        CustomizerSection::Typography | CustomizerSection::Details => {
                            unreachable!("color sections only")
                        }
                    };
                    let keys: &[(&str, &str)] = match block {
                        ColorBlock::Preview => &PREVIEW_KEYS,
                        ColorBlock::Chrome => &CHROME_KEYS,
                        ColorBlock::Editor => &EDITOR_KEYS,
                        ColorBlock::Syntax => &[],
                    };
                    for (key, label) in keys {
                        let field_id = format!("{}:{key}", block.id());
                        let value = field_value_for(&state.draft, state.edit_variant, &field_id);
                        let swatch = theme::parse_hex_color(&value);
                        body = body.child(self.customizer_color_row(&field_id, label, swatch, &c));
                    }
                    if block == ColorBlock::Syntax {
                        for key in resolved.syntax.0.keys() {
                            let field_id = format!("syntax:{key}");
                            let value =
                                field_value_for(&state.draft, state.edit_variant, &field_id);
                            let swatch = theme::parse_hex_color(&value);
                            body =
                                body.child(self.customizer_color_row(&field_id, key, swatch, &c));
                        }
                        let add_entity = self.entity.clone();
                        let pick_entity = self.entity.clone();
                        let add_row = div()
                            .id("theme-customizer-syntax-add")
                            .debug_selector(|| "theme-customizer-syntax-add".to_string())
                            .flex()
                            .flex_row()
                            .items_center()
                            .px_2()
                            .py(px(2.))
                            .gap(px(4.))
                            .child(
                                div()
                                    .id("theme-customizer-syntax-key")
                                    .w(px(100.))
                                    .child(Input::new(&state.syntax_key_input).w_full()),
                            )
                            .child(customizer_button(
                                "theme-customizer-syntax-pick".to_string(),
                                "Keys",
                                false,
                                &c,
                                Box::new(move |window, cx| {
                                    pick_entity
                                        .update(cx, |this, cx| this.open_syntax_picker(window, cx))
                                }),
                            ))
                            .child(
                                div()
                                    .id("theme-customizer-syntax-value")
                                    .w(px(80.))
                                    .child(Input::new(&state.syntax_value_input).w_full()),
                            )
                            .child(customizer_button(
                                "theme-customizer-syntax-add-button".to_string(),
                                "Add",
                                false,
                                &c,
                                Box::new(move |window, cx| {
                                    add_entity
                                        .update(cx, |this, cx| this.commit_syntax_add(window, cx))
                                }),
                            ));
                        body = body.child(add_row);
                    }
                }
            }
            panel = panel.child(body);
        }

        panel.into_any_element()
    }

    /// One framed accordion header: chevron, title, description, count.
    fn customizer_accordion_header(
        &self,
        section: CustomizerSection,
        expanded: bool,
        count: usize,
        c: &ThemeColors,
    ) -> AnyElement {
        let entity = self.entity.clone();
        let selector = format!("theme-customizer-section-{}", section.id());
        let chevron = if expanded { "▾" } else { "▸" };
        div()
            .id(selector.clone())
            .debug_selector({
                let selector = selector.clone();
                move || selector.clone()
            })
            .flex()
            .flex_col()
            .mx_2()
            .mt(px(6.))
            .px_2()
            .py(px(4.))
            .rounded_sm()
            .border_1()
            .border_color(rgb(c.control_border))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(c.hover_wash)))
            .on_click(move |_, _, cx| {
                entity.update(cx, |this, cx| this.toggle_customizer_section(section, cx))
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(c.ink))
                            .child(format!("{chevron} {}", section.title())),
                    )
                    .child(
                        div()
                            .id(format!("theme-customizer-section-count-{}", section.id()))
                            .debug_selector({
                                let selector =
                                    format!("theme-customizer-section-count-{}", section.id());
                                move || selector.clone()
                            })
                            .text_xs()
                            .text_color(rgb(c.muted))
                            .child(count.to_string()),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(c.muted))
                    .child(section.description().to_string()),
            )
            .into_any_element()
    }

    /// The per-field Reset control, shown only for an explicit override.
    fn customizer_reset_button(&self, field_id: &str, c: &ThemeColors) -> Option<AnyElement> {
        let state = self.theme_customizer.as_ref()?;
        if !is_field_overridden(&state.draft, state.edit_variant, field_id) {
            return None;
        }
        let entity = self.entity.clone();
        let field_id = field_id.to_string();
        Some(customizer_button(
            format!("theme-customizer-reset-{field_id}"),
            "Reset",
            false,
            c,
            Box::new(move |window, cx| {
                let field_id = field_id.clone();
                entity.update(cx, |this, cx| {
                    this.reset_customizer_field(&field_id, window, cx)
                })
            }),
        ))
    }

    /// One label + input row for a text/number field.
    fn customizer_text_row(&self, field_id: &str, label: &str, c: &ThemeColors) -> AnyElement {
        let Some(input) = self
            .theme_customizer
            .as_ref()
            .and_then(|state| state.inputs.get(field_id))
        else {
            return div()
                .id(format!("theme-customizer-row-{field_id}"))
                .into_any_element();
        };
        let input = input.clone();
        let mut row = div()
            .id(format!("theme-customizer-row-{field_id}"))
            .debug_selector(move || format!("theme-customizer-row-{field_id}"))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .px_2()
            .py(px(2.))
            .gap(px(4.))
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .text_color(rgb(c.ink))
                    .child(label.to_string()),
            )
            .child(div().w(px(140.)).child(Input::new(&input).w_full()));
        if let Some(reset) = self.customizer_reset_button(field_id, c) {
            row = row.child(reset);
        }
        row.into_any_element()
    }

    /// One label + swatch + hex input row for a color field.
    fn customizer_color_row(
        &self,
        field_id: &str,
        label: &str,
        swatch_color: Option<u32>,
        c: &ThemeColors,
    ) -> AnyElement {
        let Some(input) = self
            .theme_customizer
            .as_ref()
            .and_then(|state| state.inputs.get(field_id))
        else {
            return div()
                .id(format!("theme-customizer-row-{field_id}"))
                .into_any_element();
        };
        let input = input.clone();
        let selector = format!("theme-customizer-row-{field_id}");
        let swatch_selector = format!("theme-customizer-swatch-{field_id}");
        let swatch_entity = self.entity.clone();
        let swatch_field = field_id.to_string();
        let mut swatch = div()
            .id(swatch_selector.clone())
            .debug_selector({
                let swatch_selector = swatch_selector.clone();
                move || swatch_selector.clone()
            })
            .w(px(12.))
            .h(px(12.))
            .rounded_sm()
            .border_1()
            .border_color(rgb(c.control_border))
            .cursor_pointer()
            .on_click(move |_, _, cx| {
                let field_id = swatch_field.clone();
                swatch_entity.update(cx, |this, cx| this.open_color_picker(field_id, cx));
            });
        if let Some(value) = swatch_color {
            swatch = swatch.bg(rgb(value));
        }
        let mut row = div()
            .id(selector.clone())
            .debug_selector(move || selector.clone())
            .flex()
            .flex_row()
            .items_center()
            .px_2()
            .py(px(2.))
            .gap(px(4.))
            .child(swatch)
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .text_color(rgb(c.ink))
                    .child(label.to_string()),
            )
            .child(div().w(px(90.)).child(Input::new(&input).w_full()));
        if let Some(reset) = self.customizer_reset_button(field_id, c) {
            row = row.child(reset);
        }
        row.into_any_element()
    }

    /// Issue #174 (REQ-007): font row keeps direct typing and adds Pick.
    fn customizer_font_row(&self, field_id: &str, label: &str, c: &ThemeColors) -> AnyElement {
        let Some(input) = self
            .theme_customizer
            .as_ref()
            .and_then(|state| state.inputs.get(field_id))
        else {
            return div()
                .id(format!("theme-customizer-row-{field_id}"))
                .into_any_element();
        };
        let input = input.clone();
        let pick_entity = self.entity.clone();
        let pick_field = field_id.to_string();
        let mut row = div()
            .id(format!("theme-customizer-row-{field_id}"))
            .debug_selector({
                let field_id = field_id.to_string();
                move || format!("theme-customizer-row-{field_id}")
            })
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .px_2()
            .py(px(2.))
            .gap(px(4.))
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .text_color(rgb(c.ink))
                    .child(label.to_string()),
            )
            .child(div().w(px(110.)).child(Input::new(&input).w_full()))
            .child(customizer_button(
                format!("theme-customizer-font-pick-{field_id}"),
                "Pick",
                false,
                c,
                Box::new(move |window, cx| {
                    let field_id = pick_field.clone();
                    pick_entity.update(cx, |this, cx| this.open_font_picker(field_id, window, cx));
                }),
            ));
        if let Some(reset) = self.customizer_reset_button(field_id, c) {
            row = row.child(reset);
        }
        row.into_any_element()
    }

    /// Issue #174 (REQ-008): numeric row with steppers and a range hint.
    fn customizer_number_row(
        &self,
        field_id: &str,
        label: &str,
        key: &str,
        c: &ThemeColors,
    ) -> AnyElement {
        let Some(input) = self
            .theme_customizer
            .as_ref()
            .and_then(|state| state.inputs.get(field_id))
        else {
            return div()
                .id(format!("theme-customizer-row-{field_id}"))
                .into_any_element();
        };
        let input = input.clone();
        let step = if key == "line_height" { 0.05 } else { 1.0 };
        let dec_entity = self.entity.clone();
        let inc_entity = self.entity.clone();
        let dec_field = field_id.to_string();
        let inc_field = field_id.to_string();
        let mut controls = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.))
            .child(customizer_button(
                format!("theme-customizer-step-{field_id}-dec"),
                "−",
                false,
                c,
                Box::new(move |window, cx| {
                    let field_id = dec_field.clone();
                    dec_entity.update(cx, |this, cx| {
                        this.step_customizer_number(&field_id, -step, window, cx)
                    });
                }),
            ))
            .child(div().w(px(72.)).child(Input::new(&input).w_full()))
            .child(customizer_button(
                format!("theme-customizer-step-{field_id}-inc"),
                "+",
                false,
                c,
                Box::new(move |window, cx| {
                    let field_id = inc_field.clone();
                    inc_entity.update(cx, |this, cx| {
                        this.step_customizer_number(&field_id, step, window, cx)
                    });
                }),
            ));
        if let Some(reset) = self.customizer_reset_button(field_id, c) {
            controls = controls.child(reset);
        }
        let mut row = div()
            .id(format!("theme-customizer-row-{field_id}"))
            .debug_selector({
                let field_id = field_id.to_string();
                move || format!("theme-customizer-row-{field_id}")
            })
            .flex()
            .flex_col()
            .px_2()
            .py(px(2.))
            .gap(px(2.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(rgb(c.ink))
                            .child(label.to_string()),
                    )
                    .child(controls),
            );
        if let Some(hint) = numeric_hint(key) {
            row = row.child(
                div()
                    .id(format!("theme-customizer-hint-{field_id}"))
                    .debug_selector({
                        let field_id = field_id.to_string();
                        move || format!("theme-customizer-hint-{field_id}")
                    })
                    .text_xs()
                    .text_color(rgb(c.muted))
                    .child(hint),
            );
        }
        row.into_any_element()
    }

    /// Issue #174: the inline picker panel. Kept in-flow so a scrolled
    /// customizer never clips a floating popover (design M3 fallback).
    fn customizer_picker_panel(
        &self,
        state: &CustomizerState,
        c: &ThemeColors,
        cx: &App,
    ) -> AnyElement {
        let close_entity = self.entity.clone();
        let mut panel = div()
            .id("theme-customizer-popover")
            .debug_selector(|| "theme-customizer-popover".to_string())
            .flex()
            .flex_col()
            .gap(px(4.))
            .mx_2()
            .mb(px(4.))
            .px_2()
            .py(px(4.))
            .rounded_sm()
            .border_1()
            .border_color(rgb(c.control_border))
            .bg(rgb(c.hover_wash))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(div().text_xs().text_color(rgb(c.ink)).child(
                        match &state.active_popover {
                            Some(ActivePicker::Font { .. }) => "Font picker",
                            Some(ActivePicker::Color { .. }) => "Color picker",
                            Some(ActivePicker::SyntaxKey) => "Syntax key picker",
                            None => "Picker",
                        },
                    ))
                    .child(customizer_button(
                        "theme-customizer-popover-close".to_string(),
                        "Close",
                        false,
                        c,
                        Box::new(move |_, cx| {
                            close_entity.update(cx, |this, cx| this.close_customizer_popover(cx));
                        }),
                    )),
            );
        match &state.active_popover {
            Some(ActivePicker::Font { .. }) => {
                panel = panel.child(self.customizer_font_picker(state, c, cx));
            }
            Some(ActivePicker::Color { field_id }) => {
                panel = panel.child(self.customizer_color_picker(state, field_id, c, cx));
            }
            Some(ActivePicker::SyntaxKey) => {
                panel = panel.child(self.customizer_syntax_picker(state, c, cx));
            }
            None => {}
        }
        panel.into_any_element()
    }

    fn customizer_font_picker(
        &self,
        state: &CustomizerState,
        c: &ThemeColors,
        cx: &App,
    ) -> AnyElement {
        let query = self.picker_query_text(cx);
        let bundled = bundled_fonts::bundled_font_families();
        let bundled_choices = bundled_font_choices(&bundled, &query);
        let system = self.cached_system_fonts.clone().unwrap_or_default();
        let system_choices = system_font_choices(&system, &bundled, &query);
        let mut list = div()
            .id("theme-customizer-font-list")
            .debug_selector(|| "theme-customizer-font-list".to_string())
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .id("theme-customizer-picker-query")
                    .debug_selector(|| "theme-customizer-picker-query".to_string())
                    .child(Input::new(&state.picker_query).w_full()),
            );
        if matches_query_default(&query) {
            list = list.child(self.font_choice_row(
                "theme-customizer-font-default".to_string(),
                "Default",
                None,
                c,
            ));
        }
        list = list.child(picker_group_label("Bundled", c));
        for name in bundled_choices {
            let selector = format!(
                "theme-customizer-font-bundled-{}",
                font_selector_fragment(&name)
            );
            list = list.child(self.font_choice_row(selector, &name, Some(name.clone()), c));
        }
        list = list.child(picker_group_label("System", c));
        if system_choices.is_empty() {
            list = list.child(
                div()
                    .id("theme-customizer-font-system-empty")
                    .debug_selector(|| "theme-customizer-font-system-empty".to_string())
                    .text_xs()
                    .text_color(rgb(c.muted))
                    .child("No system fonts listed. Default, bundled, and typed names still work."),
            );
        } else {
            for name in system_choices {
                let selector = format!(
                    "theme-customizer-font-system-{}",
                    font_selector_fragment(&name)
                );
                list = list.child(self.font_choice_row(selector, &name, Some(name.clone()), c));
            }
        }
        list.into_any_element()
    }

    fn font_choice_row(
        &self,
        selector: String,
        label: &str,
        family: Option<String>,
        c: &ThemeColors,
    ) -> AnyElement {
        let entity = self.entity.clone();
        div()
            .id(selector.clone())
            .debug_selector({
                let selector = selector.clone();
                move || selector.clone()
            })
            .px_2()
            .py(px(2.))
            .rounded_sm()
            .cursor_pointer()
            .hover(|style| style.bg(rgb(c.panel_bg)))
            .text_xs()
            .text_color(rgb(c.ink))
            .child(label.to_string())
            .on_click(move |_, window, cx| {
                let family = family.clone();
                entity.update(cx, |this, cx| {
                    this.select_customizer_font(family.clone(), window, cx)
                });
            })
            .into_any_element()
    }

    fn customizer_color_picker(
        &self,
        state: &CustomizerState,
        field_id: &str,
        c: &ThemeColors,
        _cx: &App,
    ) -> AnyElement {
        let current = field_value_for(&state.draft, state.edit_variant, field_id);
        let rgb_value = theme::parse_hex_color(&current).unwrap_or(0x808080);
        let (hue, saturation, lightness) = rgb_to_hsl(rgb_value);
        let mut panel = div()
            .id("theme-customizer-color-picker")
            .debug_selector(|| "theme-customizer-color-picker".to_string())
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .id("theme-customizer-color-current")
                    .debug_selector(|| "theme-customizer-color-current".to_string())
                    .text_xs()
                    .text_color(rgb(c.muted))
                    .child(format!(
                        "{}  H {:.0}  S {:.0}%  L {:.0}%",
                        format_hex(rgb_value),
                        hue,
                        saturation * 100.0,
                        lightness * 100.0
                    )),
            );
        let mut swatches = div()
            .id("theme-customizer-color-swatches")
            .debug_selector(|| "theme-customizer-color-swatches".to_string())
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(4.));
        for (index, hex) in palette_swatches(state).into_iter().enumerate() {
            let entity = self.entity.clone();
            let click_hex = hex.clone();
            let selector = format!("theme-customizer-palette-{index}");
            let fill = theme::parse_hex_color(&hex).unwrap_or(0x808080);
            swatches = swatches.child(
                div()
                    .id(selector.clone())
                    .debug_selector({
                        let selector = selector.clone();
                        move || selector.clone()
                    })
                    .w(px(16.))
                    .h(px(16.))
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(c.control_border))
                    .bg(rgb(fill))
                    .cursor_pointer()
                    .on_click(move |_, window, cx| {
                        let hex = click_hex.clone();
                        entity.update(cx, |this, cx| {
                            this.select_customizer_swatch(hex.clone(), window, cx)
                        });
                    }),
            );
        }
        panel = panel.child(swatches);
        panel = panel.child(self.hsl_stepper_row("Hue", HslChannel::Hue, 10.0, c));
        panel = panel.child(self.hsl_stepper_row("Sat", HslChannel::Saturation, 0.05, c));
        panel = panel.child(self.hsl_stepper_row("Light", HslChannel::Lightness, 0.05, c));
        panel.into_any_element()
    }

    fn hsl_stepper_row(
        &self,
        label: &str,
        channel: HslChannel,
        delta: f32,
        c: &ThemeColors,
    ) -> AnyElement {
        let key = match channel {
            HslChannel::Hue => "hue",
            HslChannel::Saturation => "sat",
            HslChannel::Lightness => "light",
        };
        let dec_entity = self.entity.clone();
        let inc_entity = self.entity.clone();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.))
            .child(
                div()
                    .w(px(40.))
                    .text_xs()
                    .text_color(rgb(c.ink))
                    .child(label.to_string()),
            )
            .child(customizer_button(
                format!("theme-customizer-hsl-{key}-dec"),
                "−",
                false,
                c,
                Box::new(move |window, cx| {
                    dec_entity.update(cx, |this, cx| {
                        this.adjust_customizer_hsl(channel, -delta, window, cx)
                    });
                }),
            ))
            .child(customizer_button(
                format!("theme-customizer-hsl-{key}-inc"),
                "+",
                false,
                c,
                Box::new(move |window, cx| {
                    inc_entity.update(cx, |this, cx| {
                        this.adjust_customizer_hsl(channel, delta, window, cx)
                    });
                }),
            ))
            .into_any_element()
    }

    fn customizer_syntax_picker(
        &self,
        state: &CustomizerState,
        c: &ThemeColors,
        cx: &App,
    ) -> AnyElement {
        let query = self.picker_query_text(cx);
        let present: BTreeSet<String> = state
            .draft
            .resolve(state.edit_variant)
            .syntax
            .0
            .keys()
            .cloned()
            .collect();
        let choices = filter_syntax_names(theme::SYNTAX_NAMES, &query, &present);
        let mut list = div()
            .id("theme-customizer-syntax-list")
            .debug_selector(|| "theme-customizer-syntax-list".to_string())
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .id("theme-customizer-picker-query")
                    .debug_selector(|| "theme-customizer-picker-query".to_string())
                    .child(Input::new(&state.picker_query).w_full()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(c.muted))
                    .child("Pick a schema key, or type a dotted sub-key such as keyword.control."),
            );
        for (name, taken) in choices {
            let entity = self.entity.clone();
            let key = name.clone();
            let selector = format!("theme-customizer-syntax-option-{name}");
            let label = if taken {
                format!("{name} (added)")
            } else {
                name
            };
            list = list.child(
                div()
                    .id(selector.clone())
                    .debug_selector({
                        let selector = selector.clone();
                        move || selector.clone()
                    })
                    .px_2()
                    .py(px(2.))
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(c.panel_bg)))
                    .text_xs()
                    .text_color(rgb(if taken { c.muted } else { c.ink }))
                    .child(label)
                    .on_click(move |_, window, cx| {
                        let key = key.clone();
                        entity.update(cx, |this, cx| {
                            this.select_syntax_key(key.clone(), window, cx)
                        });
                    }),
            );
        }
        list.into_any_element()
    }
}

fn matches_query_default(query: &str) -> bool {
    query.trim().is_empty() || matches_query("Default", query)
}

fn picker_group_label(label: &str, c: &ThemeColors) -> AnyElement {
    div()
        .text_xs()
        .text_color(rgb(c.muted))
        .child(label.to_string())
        .into_any_element()
}

/// Curated quick swatches: the current variant's preview/chrome tones
/// plus a few neutrals, de-duplicated and capped for the picker row.
fn palette_swatches(state: &CustomizerState) -> Vec<String> {
    let resolved = state.draft.resolve(state.edit_variant);
    let mut colors = Vec::new();
    let mut push = |value: &Option<String>| {
        if let Some(value) = value {
            let hex = value.to_ascii_lowercase();
            if theme::parse_hex_color(&hex).is_some() && !colors.iter().any(|seen| seen == &hex) {
                colors.push(hex);
            }
        }
    };
    push(&resolved.preview.bg);
    push(&resolved.preview.ink);
    push(&resolved.preview.accent);
    push(&resolved.preview.code_bg);
    push(&resolved.chrome.accent);
    push(&resolved.chrome.panel_bg);
    push(&resolved.chrome.ink);
    push(&resolved.editor.background);
    push(&resolved.editor.foreground);
    for hex in [
        "#000000", "#ffffff", "#808080", "#ff0000", "#00aa00", "#0066ff",
    ] {
        push(&Some(hex.to_string()));
    }
    colors.truncate(12);
    colors
}

/// Parses a numeric field's raw text: empty clears, otherwise `f32`
/// (range violations are `validate`'s job at Save time, not here — the
/// live preview must keep working while the value is fixed).
fn normalize_number(raw: &str) -> Result<Option<String>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    match trimmed.parse::<f32>() {
        Ok(_) => Ok(Some(trimmed.to_string())),
        Err(_) => Err(format!("invalid number {trimmed:?}")),
    }
}

/// One panel button — the primary (Save) takes the accent fill, the
/// rest carry the control border (the picker action buttons' pattern).
fn customizer_button(
    id: String,
    label: &str,
    primary: bool,
    colors: &ThemeColors,
    on_click: Box<dyn Fn(&mut Window, &mut App)>,
) -> AnyElement {
    let selector = id.clone();
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .px_2()
        .py(px(2.))
        .rounded_sm()
        .border_1()
        .border_color(rgb(colors.control_border))
        .text_xs()
        .cursor_pointer()
        .when(primary, |button| {
            button.bg(rgb(colors.accent)).text_color(rgb(0xffffff))
        })
        .when(!primary, |button| {
            button.hover(|style| style.bg(rgb(colors.hover_wash)))
        })
        .child(label.to_string())
        .on_click(move |_, window, cx| on_click(window, cx))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    // Import by name — no `use super::*;`: the parent's `use super::*;`
    // (app.rs → `gpui::*`) re-exports gpui's `test` attribute macro,
    // and a glob here would make every plain `#[test]` resolve back to
    // `#[gpui::test]` (the headless_tests.rs import-rule rationale).
    use super::{
        CHROME_KEYS, ColorBlock, CustomizerSection, EDITOR_KEYS, PREVIEW_KEYS,
        apply_color_override, apply_meta_field, apply_typography_field, color_field_ids,
        default_expanded_sections, field_value_for, is_field_overridden, normalize_color,
        resolved_colors, sha256_hex, static_field_ids, upgrade_schema_to_v2,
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
}
