//! UI state persistence (issue #97).
//!
//! Pure logic: no GPUI dependency, fully unit-testable. The reading
//! width preset persists to `<config>/ui-state.toml`
//! ([`crate::recent::config_dir`]; precedent: `theme-state.toml`,
//! issue #82). Persistence is best-effort: a failed save must never
//! block the preset change, and a missing, unreadable, or invalid file
//! leaves the caller on its default — the `Wide` preset (issue #97).
//!
//! Deliberately a separate file from `theme-state.toml`: `ThemeState`
//! rejects unknown fields (`deny_unknown_fields`), so the reading
//! width cannot live there without breaking the theme wire format
//! (issue #97 keeps `theme-state.toml`'s format unchanged).

use std::{fs, path::Path};

use serde::{Deserialize, Serialize};

use crate::markdown_render::ReadingWidth;
use crate::pdf_options::PdfOptions;

/// File name inside [`crate::recent::config_dir`].
pub const UI_STATE_FILE: &str = "ui-state.toml";

/// The persisted UI state: one field per setting so far (issue #97,
/// extended by issue #134).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiState {
    /// The reading width preset the rendered column and the figure
    /// cards use.
    pub reading_width: ReadingWidth,
    /// Issue #134: the PDF export options (design §5.4), persisted
    /// next to the reading width. `#[serde(default)]` is required:
    /// `deny_unknown_fields` makes a *missing* known field an error
    /// too, and files written before issue #134 contain only
    /// `reading_width` — the default keeps them loadable without
    /// resetting the reading width (regression-tested below).
    #[serde(default)]
    pub pdf: PdfOptions,
    /// Issue #170 (REQ-004): whether `https://` image sources fetch
    /// through the render worker (default `false` — offline-first,
    /// ADR-01). `#[serde(default)]` keeps files written before
    /// issue #170 loadable with the offline-first default
    /// (regression-tested below).
    #[serde(default)]
    pub remote_images: bool,
}

impl Default for UiState {
    /// The state a missing or invalid file leaves the caller with:
    /// the `Wide` default (issue #97), the PDF options'
    /// `{ LightPrint, A4, Normal, false }` default (issue #134),
    /// and the remote-images setting's `false` default (issue #170,
    /// ADR-01 — no network without the toggle).
    fn default() -> Self {
        Self {
            reading_width: ReadingWidth::default(),
            pdf: PdfOptions::default(),
            remote_images: false,
        }
    }
}

impl UiState {
    /// Load `<dir>/ui-state.toml`. A missing, unreadable, or invalid
    /// file yields `None` — startup keeps the `Wide` default then
    /// (issue #97), the `ThemeState::load` contract.
    pub fn load(dir: &Path) -> Option<Self> {
        let raw = fs::read_to_string(dir.join(UI_STATE_FILE)).ok()?;
        toml::from_str(&raw).ok()
    }

    /// Save to `<dir>/ui-state.toml`, creating the directory when
    /// needed. Best-effort: callers ignore the error — a failed save
    /// must never block the preset change (issue #97).
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        fs::create_dir_all(dir)?;
        let text = toml::to_string(self).map_err(|err| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, err.to_string())
        })?;
        fs::write(dir.join(UI_STATE_FILE), text)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// A unique-per-test directory under the OS temp dir, removed first
    /// so each run starts clean (tests run in parallel threads) — the
    /// `theme_state.rs` pattern.
    fn tmp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join("slate-md-ui-state-tests")
            .join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn save_and_load_round_trip() {
        let dir = tmp_dir("round-trip");
        let state = UiState {
            reading_width: ReadingWidth::Compact,
            pdf: PdfOptions::default(),
            remote_images: false,
        };
        state.save(&dir).unwrap();
        assert_eq!(UiState::load(&dir), Some(state));
        let wide = UiState::default();
        wide.save(&dir).unwrap();
        assert_eq!(UiState::load(&dir), Some(wide));
    }

    #[test]
    fn load_returns_none_when_file_missing() {
        let dir = tmp_dir("missing");
        assert_eq!(UiState::load(&dir), None);
    }

    #[test]
    fn load_returns_none_on_invalid_toml() {
        let dir = tmp_dir("invalid");
        fs::write(dir.join(UI_STATE_FILE), "this is not toml = =").unwrap();
        assert_eq!(UiState::load(&dir), None);
    }

    #[test]
    fn load_rejects_unknown_fields_and_variants() {
        let dir = tmp_dir("strict");
        fs::write(
            dir.join(UI_STATE_FILE),
            "reading_width = \"wide\"\nextra = 1\n",
        )
        .unwrap();
        assert_eq!(UiState::load(&dir), None);
        fs::write(dir.join(UI_STATE_FILE), "reading_width = \"ultra\"\n").unwrap();
        assert_eq!(UiState::load(&dir), None);
        // The serde names are the lowercase variant names — a
        // capitalized variant is rejected, pinning the wire format.
        fs::write(dir.join(UI_STATE_FILE), "reading_width = \"Wide\"\n").unwrap();
        assert_eq!(UiState::load(&dir), None);
    }

    #[test]
    fn load_accepts_the_documented_wire_format() {
        let dir = tmp_dir("wire-format");
        fs::write(dir.join(UI_STATE_FILE), "reading_width = \"comfortable\"\n").unwrap();
        let state = UiState::load(&dir).expect("valid state file");
        assert_eq!(state.reading_width, ReadingWidth::Comfortable);
    }

    #[test]
    fn save_creates_missing_directories() {
        let dir = tmp_dir("nested-parent").join("slate-md");
        UiState::default().save(&dir).unwrap();
        assert!(dir.join(UI_STATE_FILE).is_file());
        assert_eq!(
            UiState::load(&dir).unwrap().reading_width,
            ReadingWidth::Wide
        );
    }

    /// Issue #97: the default state is the `Wide` preset — a missing
    /// or invalid file must land every surface on the 960px column.
    #[test]
    fn default_is_wide() {
        assert_eq!(UiState::default().reading_width, ReadingWidth::Wide);
    }

    /// Issue #134 (regression): a file written before the PDF options
    /// existed — only `reading_width` — must still load. Without the
    /// field's `#[serde(default)]` the strict deserializer rejects the
    /// missing key, `load` returns `None`, and startup would reset the
    /// reading width the user chose.
    #[test]
    fn legacy_file_without_pdf_loads_and_keeps_reading_width() {
        let dir = tmp_dir("legacy-no-pdf");
        fs::write(dir.join(UI_STATE_FILE), "reading_width = \"comfortable\"\n").unwrap();
        let state = UiState::load(&dir).expect("legacy file loads");
        assert_eq!(state.reading_width, ReadingWidth::Comfortable);
        assert_eq!(state.pdf, PdfOptions::default());
        // Issue #170: a file predating the remote-images key keeps
        // the offline-first `false` default — the same
        // `#[serde(default)]` mechanism as the PDF options above.
        assert!(!state.remote_images);
    }

    /// Issue #170 (REQ-004): the remote-images setting defaults off
    /// (ADR-01), survives a save/load round trip, and pins the wire
    /// format — a top-level `remote_images = true/false` boolean
    /// next to `reading_width`.
    #[test]
    fn remote_images_defaults_off_and_round_trips() {
        let dir = tmp_dir("remote-images");
        assert!(!UiState::default().remote_images);

        let state = UiState {
            reading_width: ReadingWidth::Wide,
            pdf: PdfOptions::default(),
            remote_images: true,
        };
        state.save(&dir).unwrap();
        assert_eq!(UiState::load(&dir), Some(state));
        let raw = fs::read_to_string(dir.join(UI_STATE_FILE)).unwrap();
        assert!(
            raw.contains("remote_images = true"),
            "the wire format pins the key: {raw}"
        );

        // Flipping back off round-trips too (the toggle's contract).
        let off = UiState {
            reading_width: ReadingWidth::Wide,
            pdf: PdfOptions::default(),
            remote_images: false,
        };
        off.save(&dir).unwrap();
        assert_eq!(UiState::load(&dir), Some(off));
    }

    /// Issue #134: the PDF options persist next to the reading width —
    /// a full round trip through `save`/`load`, and the wire format
    /// pins the `[pdf]` table with snake_case/lowercase variant names
    /// (the `ReadingWidth` convention extended, design §5.4).
    #[test]
    fn pdf_options_round_trip_and_wire_format() {
        let dir = tmp_dir("pdf-round-trip");
        let state = UiState {
            reading_width: ReadingWidth::Compact,
            pdf: PdfOptions {
                theme: crate::pdf_options::PdfTheme::ActiveTheme,
                paper: crate::pdf_options::PaperSize::Letter,
                margins: crate::pdf_options::PdfMargins::Narrow,
                header_footer: true,
            },
            remote_images: false,
        };
        state.save(&dir).unwrap();
        assert_eq!(UiState::load(&dir), Some(state));

        let raw = fs::read_to_string(dir.join(UI_STATE_FILE)).unwrap();
        assert!(
            raw.contains("[pdf]"),
            "the [pdf] table pins the wire: {raw}"
        );
        assert!(raw.contains("theme = \"active_theme\""), "{raw}");
        assert!(raw.contains("paper = \"letter\""), "{raw}");
        assert!(raw.contains("margins = \"narrow\""), "{raw}");
        assert!(raw.contains("header_footer = true"), "{raw}");
        assert!(raw.contains("reading_width = \"compact\""), "{raw}");
    }

    /// Issue #134: an unknown key or variant inside `[pdf]` rejects the
    /// whole file — `load` yields `None` and startup keeps the
    /// defaults (the best-effort contract, issue #97).
    #[test]
    fn pdf_section_rejects_unknown_keys_and_variants() {
        let dir = tmp_dir("pdf-strict");
        fs::write(
            dir.join(UI_STATE_FILE),
            "reading_width = \"wide\"\n[pdf]\ntheme = \"light_print\"\npaper = \"a4\"\n\
             margins = \"normal\"\nheader_footer = false\nzoom = 2\n",
        )
        .unwrap();
        assert_eq!(UiState::load(&dir), None);

        fs::write(
            dir.join(UI_STATE_FILE),
            "reading_width = \"wide\"\n[pdf]\ntheme = \"Light_Print\"\npaper = \"a4\"\n\
             margins = \"normal\"\nheader_footer = false\n",
        )
        .unwrap();
        assert_eq!(UiState::load(&dir), None);
    }
}
