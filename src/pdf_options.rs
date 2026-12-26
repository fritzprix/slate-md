//! Issue #134: the PDF export options — pure logic, no GPUI
//! dependency, fully unit-testable (design `render-theming-pdf` §5.4).
//!
//! [`PdfOptions`] persists to `<config>/ui-state.toml` next to the
//! reading width ([`crate::ui_state::UiState`]); the wire format pins
//! the variant-name convention of [`crate::markdown_render::ReadingWidth`]
//! (lowercase/snake_case variant names, unknown fields and capitalized
//! variants rejected). Defaults follow design decisions #5 and #8:
//! light (print-friendly) theme, A4, Normal margins, and the
//! filename header / page-number footer OFF.
//!
//! The geometry (#135's offline engine) and the export flow itself are
//! out of scope here — this module only owns the option model, its
//! persistence wire, the popover's chip labels, and the header
//! truncation helper.

use serde::{Deserialize, Serialize};

/// The PDF's color policy (design decision #5): the built-in light
/// print palette, or the app's active theme.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PdfTheme {
    /// The print-friendly light output (decision #5 default).
    #[default]
    LightPrint,
    /// The app's active theme colors.
    ActiveTheme,
}

/// The output paper size (design §5.5: A4 210×297mm, Letter
/// 215.9×279.4mm — the geometry itself belongs to #135's engine).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PaperSize {
    /// A4, 210 × 297 mm (design §5.5 default).
    #[default]
    A4,
    /// US Letter, 215.9 × 279.4 mm.
    Letter,
}

/// The page margins (design §5.5: Narrow 12mm, Normal 20mm default,
/// Wide 28mm).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PdfMargins {
    /// 12 mm.
    Narrow,
    /// 20 mm (design §5.5 default).
    #[default]
    Normal,
    /// 28 mm.
    Wide,
}

/// The persisted export options (design §5.4). The default is
/// `{ LightPrint, A4, Normal, false }` (decisions #5 and #8);
/// `header_footer` has no popover toggle in v1 — #135 owns the
/// filename header + page-number footer rendering behind it.
///
/// `deny_unknown_fields` pins the wire format and mirrors the
/// `ThemeState`/`UiState` convention; [`crate::ui_state::UiState`]
/// gives the field a `#[serde(default)]` so files written before
/// issue #134 (only `reading_width`) still load.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PdfOptions {
    /// The color policy (decision #5).
    pub theme: PdfTheme,
    /// The output paper size.
    pub paper: PaperSize,
    /// The page margins.
    pub margins: PdfMargins,
    /// Filename header + page-number footer (decision #8: off by
    /// default).
    pub header_footer: bool,
}

impl Default for PdfOptions {
    /// The options a missing, unreadable, or invalid file leaves the
    /// caller with: `{ LightPrint, A4, Normal, false }`.
    fn default() -> Self {
        Self {
            theme: PdfTheme::default(),
            paper: PaperSize::default(),
            margins: PdfMargins::default(),
            header_footer: false,
        }
    }
}

impl PdfTheme {
    /// The chip label in the export popover (design §5.4; mockup
    /// `pdf-export-option-c.html`).
    pub fn label(self) -> &'static str {
        match self {
            Self::LightPrint => "Light (print)",
            Self::ActiveTheme => "Active theme",
        }
    }
}

impl PaperSize {
    /// The chip label in the export popover (design §5.4).
    pub fn label(self) -> &'static str {
        match self {
            Self::A4 => "A4",
            Self::Letter => "Letter",
        }
    }
}

impl PdfMargins {
    /// The chip label in the export popover (design §5.4; plain
    /// labels per the mockup).
    pub fn label(self) -> &'static str {
        match self {
            Self::Narrow => "Narrow",
            Self::Normal => "Normal",
            Self::Wide => "Wide",
        }
    }
}

/// Truncates `name` with a trailing ellipsis for the popover header
/// (design §5.4: "truncated with ellipsis"); names that already fit
/// are returned unchanged. Counts characters, not bytes, so CJK file
/// names truncate at glyph boundaries. Pure so the popover's header
/// decision is unit-testable without a window.
pub fn ellipsize(name: &str, max_chars: usize) -> String {
    let count = name.chars().count();
    if count <= max_chars {
        return name.to_string();
    }
    let kept: String = name.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{kept}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Issue #134: the default is the design's `{ LightPrint, A4,
    /// Normal, false }` (decisions #5 and #8) — a missing or invalid
    /// `ui-state.toml` must land every surface on it.
    #[test]
    fn default_is_light_print_a4_normal_without_footer() {
        let options = PdfOptions::default();
        assert_eq!(options.theme, PdfTheme::LightPrint);
        assert_eq!(options.paper, PaperSize::A4);
        assert_eq!(options.margins, PdfMargins::Normal);
        assert!(!options.header_footer);
    }

    /// The chip labels are the design §5.4 / mockup strings.
    #[test]
    fn chip_labels_match_the_design() {
        assert_eq!(PdfTheme::LightPrint.label(), "Light (print)");
        assert_eq!(PdfTheme::ActiveTheme.label(), "Active theme");
        assert_eq!(PaperSize::A4.label(), "A4");
        assert_eq!(PaperSize::Letter.label(), "Letter");
        assert_eq!(PdfMargins::Narrow.label(), "Narrow");
        assert_eq!(PdfMargins::Normal.label(), "Normal");
        assert_eq!(PdfMargins::Wide.label(), "Wide");
    }

    /// The wire format is pinned: snake_case theme variants, lowercase
    /// paper/margin variants, and a capitalized variant, an unknown
    /// field, or an unknown variant is rejected — the `ReadingWidth`
    /// convention (issue #97) extended to the PDF options.
    #[test]
    fn wire_format_is_pinned() {
        let raw = "theme = \"light_print\"\npaper = \"a4\"\n\
                   margins = \"normal\"\nheader_footer = false\n";
        let options: PdfOptions = toml::from_str(raw).expect("documented wire format");
        assert_eq!(options, PdfOptions::default());

        // A capitalized variant is rejected — the wire is lowercase /
        // snake_case, not the Rust spelling.
        assert!(toml::from_str::<PdfOptions>(
            "theme = \"LightPrint\"\npaper = \"a4\"\nmargins = \"normal\"\nheader_footer = false\n"
        )
        .is_err());
        // Unknown field.
        assert!(toml::from_str::<PdfOptions>(
            "theme = \"light_print\"\npaper = \"a4\"\nmargins = \"normal\"\nheader_footer = false\nextra = 1\n"
        )
        .is_err());
        // Unknown variant.
        assert!(
            toml::from_str::<PdfOptions>(
                "theme = \"dark\"\npaper = \"a4\"\nmargins = \"normal\"\nheader_footer = false\n"
            )
            .is_err()
        );
    }

    /// A non-default option set survives the toml round trip — the
    /// persistence contract the popover chips write through.
    #[test]
    fn non_default_options_round_trip() {
        let options = PdfOptions {
            theme: PdfTheme::ActiveTheme,
            paper: PaperSize::Letter,
            margins: PdfMargins::Wide,
            header_footer: true,
        };
        let text = toml::to_string(&options).unwrap();
        let loaded: PdfOptions = toml::from_str(&text).unwrap();
        assert_eq!(loaded, options);
        assert!(
            text.contains("\"active_theme\""),
            "wire pins snake_case: {text}"
        );
        assert!(text.contains("\"letter\""), "wire pins lowercase: {text}");
        assert!(text.contains("\"wide\""), "wire pins lowercase: {text}");
    }

    /// Issue #134: the popover header truncates long file names with a
    /// trailing ellipsis (design §5.4); names that fit are unchanged,
    /// and CJK names truncate at character (not byte) boundaries.
    #[test]
    fn ellipsize_truncates_with_an_ellipsis() {
        assert_eq!(ellipsize("notes.md", 28), "notes.md");
        assert_eq!(ellipsize("notes.md", 8), "notes.md"); // exactly fits
        assert_eq!(ellipsize("notes.md", 7), "notes.…"); // one over: truncated + marker
        let long = "a-very-long-document-file-name-that-exceeds.md";
        let out = ellipsize(long, 28);
        assert!(out.ends_with('…'), "ends with the ellipsis: {out}");
        assert_eq!(out.chars().count(), 28, "total length is capped: {out}");
        // Character-based, not byte-based.
        assert_eq!(ellipsize("한글파일 이름입니다", 5), "한글파일…");
        assert_eq!(ellipsize("", 3), "");
        assert_eq!(ellipsize("abc", 0), "…"); // nothing kept, only the marker
    }
}
