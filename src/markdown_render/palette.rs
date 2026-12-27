use serde::{Deserialize, Serialize};

use crate::plantuml::Diagrams;
use crate::surfaces::Surfaces;

use super::*;

/// Per-theme colors for the rendered preview. Fields are hex `u32`
/// consumed through [`gpui::rgb`], matching the `app.rs` palette
/// convention.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    /// `true` when this palette serves a dark theme; selects the
    /// syntax-highlight theme for fenced code blocks.
    pub dark: bool,
    /// Preview pane background.
    pub bg: u32,
    /// Primary body text.
    pub ink: u32,
    /// Muted text: list markers, raw HTML source, image chips.
    pub ink_dim: u32,
    /// Accent: links and task check marks.
    pub accent: u32,
    /// Inline code chip background and foreground.
    pub code_bg: u32,
    pub code_ink: u32,
    /// Fenced code block background and border (warm paper in light).
    pub pre_bg: u32,
    pub pre_border: u32,
    /// Blockquote bar and text.
    pub quote_bar: u32,
    pub quote_ink: u32,
    /// Hairline borders: table grid, rules.
    pub border: u32,
    /// Table header row wash.
    pub table_head_bg: u32,
}

impl Palette {
    /// Light palette: mockup `preview-typography-option-a.html` + §6.
    pub fn light() -> Self {
        Self {
            dark: false,
            bg: 0xffffff,
            ink: 0x1f2937,
            ink_dim: 0x6b7280,
            accent: 0x2563eb,
            code_bg: 0xf3f4f6,
            code_ink: 0x111827,
            pre_bg: 0xf8f5f0,
            pre_border: 0xe7e0d6,
            quote_bar: 0xd1d5db,
            quote_ink: 0x4b5563,
            border: 0xe5e7eb,
            table_head_bg: 0xf9fafb,
        }
    }

    /// Dark palette: §6 dark variants, keeping the warm paper hue for
    /// code blocks.
    pub fn dark() -> Self {
        Self {
            dark: true,
            bg: 0x1a1c22,
            ink: 0xe5e7eb,
            ink_dim: 0x9ca3af,
            accent: 0x60a5fa,
            code_bg: 0x262a33,
            code_ink: 0xe5e7eb,
            pre_bg: 0x26221c,
            pre_border: 0x3a352c,
            quote_bar: 0x4b5563,
            quote_ink: 0x9ca3af,
            border: 0x2e3340,
            table_head_bg: 0x22262e,
        }
    }

    /// Palette for the active variant (issue #80): the resolved
    /// `preview` block of the theme serving `kind`
    /// ([`crate::theme::active_theme`] — the built-in until #82 lands
    /// user themes), with `dark` selecting the syntax-highlight pair for
    /// fenced code blocks exactly as the mode did before.
    pub fn for_variant(kind: crate::theme::VariantKind) -> Self {
        Self::from_resolved(&crate::theme::active_theme(kind).resolve(kind))
    }

    /// Maps a resolved theme's preview block to palette colors.
    /// [`Theme::resolve`](crate::theme::Theme::resolve) populates every
    /// key; an entry that still fails to parse — only reachable for a
    /// theme resolved without [`validate`](crate::theme::validate) —
    /// falls back to [`Palette::light()`]/[`Palette::dark()`], which the
    /// `theme.rs` tests pin byte-identical to the built-in preview
    /// values. Render paths never see `None` and never panic.
    pub fn from_resolved(resolved: &crate::theme::Resolved) -> Self {
        let dark = resolved.kind == crate::theme::VariantKind::Dark;
        let fallback = if dark {
            Palette::dark()
        } else {
            Palette::light()
        };
        let hex = |value: &Option<String>, field: u32| {
            value
                .as_deref()
                .and_then(crate::theme::parse_hex_color)
                .unwrap_or(field)
        };
        let p = &resolved.preview;
        Self {
            dark,
            bg: hex(&p.bg, fallback.bg),
            ink: hex(&p.ink, fallback.ink),
            ink_dim: hex(&p.ink_dim, fallback.ink_dim),
            accent: hex(&p.accent, fallback.accent),
            code_bg: hex(&p.code_bg, fallback.code_bg),
            code_ink: hex(&p.code_ink, fallback.code_ink),
            pre_bg: hex(&p.pre_bg, fallback.pre_bg),
            pre_border: hex(&p.pre_border, fallback.pre_border),
            quote_bar: hex(&p.quote_bar, fallback.quote_bar),
            quote_ink: hex(&p.quote_ink, fallback.quote_ink),
            border: hex(&p.border, fallback.border),
            table_head_bg: hex(&p.table_head_bg, fallback.table_head_bg),
        }
    }
}

// ----- layout constants (mockup option A) -----

/// 68ch measure cap at the 16px base size (mockup content column).
/// Issue #97: this is the `Compact` reading width preset's cap.
pub(crate) const COL_MAX: f32 = 544.0;

/// Issue #97: the `Comfortable` preset's column cap.
pub(crate) const COMFORTABLE_MAX: f32 = 760.0;

/// Issue #97: the `Wide` preset's column cap — the new default.
pub(crate) const WIDE_MAX: f32 = 960.0;

/// Issue #97: the reading width preset for the rendered column. The
/// cap applies to the measure column (`#md-column`) *and* the figure
/// cards, so a wide Mermaid/PlantUML/math PNG grows with the column
/// instead of stopping at the old 544px measure. Persisted to
/// `<config>/ui-state.toml` by `crate::ui_state::UiState`; the wire
/// format is the lowercase variant names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReadingWidth {
    /// The 544px 68ch mockup measure ([`COL_MAX`]).
    Compact,
    /// A 760px middle ground for diagram-heavy documents.
    Comfortable,
    /// The 960px default (issue #97).
    #[default]
    Wide,
    /// No pixel cap: the column fills the pane inside the padding.
    Full,
}

impl ReadingWidth {
    /// The pixel cap this preset applies to the column and the figure
    /// cards; `None` (`Full`) leaves the cap off.
    pub fn cap(self) -> Option<f32> {
        match self {
            Self::Compact => Some(COL_MAX),
            Self::Comfortable => Some(COMFORTABLE_MAX),
            Self::Wide => Some(WIDE_MAX),
            Self::Full => None,
        }
    }
}

/// Horizontal pane padding (app convention).
pub(crate) const SIDE_PAD: f32 = 16.0;

/// Vertical page padding (mockup `.page` 40px).
pub(crate) const V_PAD: f32 = 40.0;

/// Body text: 16px with 1.85 line height (mockup) — the built-in
/// default `body_size_px`; issue #146's [`body_line_height_px`] derives
/// the matching 29.6px leading from it.
pub(crate) const BASE_SIZE: f32 = 16.0;

/// Monospace runs: 13.5px (mockup code size).
pub(crate) const MONO_SIZE: f32 = 13.5;

pub(crate) const MONO_LH: f32 = 23.0;

/// Paragraph bottom margin (mockup `p` margin-bottom).
pub(crate) const PARA_MB: f32 = 20.0;

/// Tighter block spacing inside lists.
pub(crate) const TIGHT_MB: f32 = 6.0;

/// A family nothing installs, so resolving it yields the text system's
/// missing-family fallback (the presence probe compares resolutions).
pub(crate) const PROBE_MISSING: &str = "slate-md-render-probe-missing-family";

/// Serif families tried, in order, for the mockup's typography.
pub(crate) const SERIF_CANDIDATES: &[&str] = &[
    "Georgia",
    "DejaVu Serif",
    "Liberation Serif",
    "Noto Serif",
    "Times New Roman",
    "FreeSerif",
];

// ----- issue #146: theme typography scaling -----

/// Scales a mockup-ladder pixel size by the theme's resolved body
/// size. The built-in default (16px, [`BASE_SIZE`]) is the identity,
/// so an omitted `[typography]` keeps the heading ladder exactly as
/// the mockup defines it.
pub(crate) fn scaled_px(size: f32, typo: &ResolvedTypography) -> f32 {
    size * typo.body_size_px / BASE_SIZE
}

/// The body line height in pixels — the theme's size × multiplier.
/// The built-in defaults (16 × 1.85 = 29.6px) reproduce the mockup
/// body's leading exactly, so an omitted `[typography]` renders it
/// unchanged.
pub(crate) fn body_line_height_px(typo: &ResolvedTypography) -> f32 {
    typo.body_size_px * typo.line_height
}

// ----- shared render context -----

/// Everything the block/inline builders need besides the model itself.
pub(crate) struct Ctx<'a> {
    pub(crate) pal: &'a Palette,
    pub(crate) mono: &'a SharedString,
    /// Issue #146: the active theme's resolved `[typography]` — the
    /// body size / line-height drive the column, and the heading
    /// ladder scales with it ([`scaled_px`]).
    pub(crate) typo: &'a ResolvedTypography,
    /// Issue #146: the probed heading font family — the theme's
    /// `heading_font`, else its `body_font`, each only when installed;
    /// `None` inherits the column's resolved body font (gpui panics on
    /// a missing family, so nothing here is ever unprobed).
    pub(crate) heading_font: &'a Option<SharedString>,
    /// Issue #97: the active reading width preset — the figure card's
    /// cap follows it instead of the hard-coded 544px measure.
    pub(crate) width: ReadingWidth,
    /// Local PlantUML snapshot for this frame (issue #4): cached
    /// diagram images, per-source failures, and global degradation.
    pub(crate) diagrams: &'a Diagrams,
    /// Offline math/Mermaid snapshot for this frame (issue #5):
    /// cached surface PNGs and per-source engine messages.
    pub(crate) surfaces: &'a Surfaces,
    /// `true` inside list items: tighter block spacing.
    pub(crate) tight: bool,
    /// Issue #64: link-click dispatcher — the link element's `on_click`
    /// routes the resolved destination through it (open_url / anchor
    /// scroll / local file open) and stops propagation so the Full
    /// Rendered block row does not start inline editing.
    pub(crate) on_link: LinkDispatcher,
    /// Issue #64: the active preview mode's heading anchor store —
    /// headings register their `ScrollAnchor` here each frame.
    pub(crate) store: &'a AnchorStore,
}

// ----- entry points -----

#[cfg(test)]
mod tests {
    // Named imports, not `use super::*;` — the module glob reaches
    // `gpui::*` through `markdown_render`, and gpui re-exports a `test`
    // attribute macro that would hijack the `#[test]` below (the same
    // trap `headless_tests.rs` documents).
    use super::{COL_MAX, COMFORTABLE_MAX, Palette, ReadingWidth, WIDE_MAX};

    /// Issue #97: the preset caps — the values the column and the
    /// figure cards measure against.
    #[test]
    fn caps_match_the_presets() {
        assert_eq!(ReadingWidth::Compact.cap(), Some(COL_MAX));
        assert_eq!(ReadingWidth::Comfortable.cap(), Some(COMFORTABLE_MAX));
        assert_eq!(ReadingWidth::Wide.cap(), Some(WIDE_MAX));
        assert_eq!(ReadingWidth::Full.cap(), None);
    }

    /// Issue #97: `Wide` is the default — a missing `ui-state.toml`
    /// must land every surface on the 960px column.
    #[test]
    fn wide_is_the_default() {
        assert_eq!(ReadingWidth::default(), ReadingWidth::Wide);
    }

    /// Issue #132: the figure card background contract — `figure_card`
    /// paints `ctx.pal.bg`, so the light palette's `bg` must stay the
    /// old hardcoded `0xffffff` (the light theme renders byte-
    /// identically after the hardcode removal) and the dark palette's
    /// `bg` must not be white (the dark card is seamless with the
    /// page — no white flash on load or theme switch).
    #[test]
    fn figure_card_background_contract() {
        assert_eq!(Palette::light().bg, 0xffffff);
        assert_ne!(Palette::dark().bg, 0xffffff);
        assert!(
            Palette::dark().bg < 0x404040,
            "the dark card must stay dark, got {:#08x}",
            Palette::dark().bg
        );
    }
}
