//! Theme Customizer state types and pure state transitions (issue #219
//! split of `src/app/theme_customizer.rs`; moved verbatim from the module
//! root — see the root `//!` docs for the feature contract).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use crate::theme::{self, Theme, VariantKind};
use gpui::Entity;
use gpui_component::input::InputState;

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

    pub(super) fn from_id(id: &str) -> Option<Self> {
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
pub(super) const TYPOGRAPHY_TEXT_KEYS: [(&str, &str); 3] = [
    ("body_font", "Body font"),
    ("heading_font", "Heading font"),
    ("mono_font", "Mono font"),
];

/// The two numeric `[typography]` keys (file key, panel label).
pub(super) const TYPOGRAPHY_NUMBER_KEYS: [(&str, &str); 2] = [
    ("body_size_px", "Body size px"),
    ("line_height", "Line height"),
];

/// The three editable `[meta]` keys (file key, panel label); `name` is
/// the theme-level field and gets its own row above the meta block.
pub(super) const META_KEYS: [(&str, &str); 3] = [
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

    pub(super) fn description(self) -> &'static str {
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
pub(super) fn static_field_ids() -> Vec<String> {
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
pub(super) fn color_field_ids(block: ColorBlock) -> Vec<String> {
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
