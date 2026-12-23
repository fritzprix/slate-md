use crate::plantuml::Diagrams;
use crate::surfaces::Surfaces;

use super::*;

/// Per-theme colors for the rendered preview. Fields are hex `u32`
/// consumed through [`gpui::rgb`], matching the `app.rs` palette
/// convention.
#[derive(Clone, Copy, Debug)]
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

    /// Palette for the current theme.
    pub fn for_theme(dark: bool) -> Self {
        if dark {
            Self::dark()
        } else {
            Self::light()
        }
    }
}

// ----- layout constants (mockup option A) -----

/// 68ch measure cap at the 16px base size (mockup content column).
pub(crate) const COL_MAX: f32 = 544.0;

/// Horizontal pane padding (app convention).
pub(crate) const SIDE_PAD: f32 = 16.0;

/// Vertical page padding (mockup `.page` 40px).
pub(crate) const V_PAD: f32 = 40.0;

/// Body text: 16px with 1.85 line height (mockup).
pub(crate) const BASE_SIZE: f32 = 16.0;

pub(crate) const BASE_LH: f32 = 29.6;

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

// ----- shared render context -----

/// Everything the block/inline builders need besides the model itself.
pub(crate) struct Ctx<'a> {
    pub(crate) pal: &'a Palette,
    pub(crate) mono: &'a SharedString,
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
