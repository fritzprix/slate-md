//! Theme state persistence (issue #82; design doc §6.3, decision #16).
//!
//! Pure logic: no GPUI dependency, fully unit-testable. The active theme
//! id and the selected variant persist to `<config>/theme-state.toml`
//! ([`crate::recent::config_dir`]; precedent: the recent folders, issue
//! #63). Persistence is best-effort: a failed save must never block the
//! variant switch, and a missing, unreadable, or invalid file leaves the
//! caller on its default — the Light pin (decision #7).

use std::{fs, path::Path};

use serde::{Deserialize, Serialize};

use crate::theme::VariantKind;

/// File name inside [`crate::recent::config_dir`].
pub const THEME_STATE_FILE: &str = "theme-state.toml";

/// The persisted theme state: the id of the theme serving the active
/// variant plus the variant itself. Issue #91: the id is the selected
/// user theme's id when the picker selected one
/// ([`crate::theme::active_theme`]), the built-in's otherwise.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeState {
    /// Id of the theme serving the active variant.
    pub theme_id: String,
    /// The variant the mode-bar segment selected.
    pub variant: VariantKind,
}

impl ThemeState {
    /// Load `<dir>/theme-state.toml`. A missing, unreadable, or invalid
    /// file yields `None` — startup keeps the Light pin then (issue #82,
    /// design §6.3).
    pub fn load(dir: &Path) -> Option<Self> {
        let raw = fs::read_to_string(dir.join(THEME_STATE_FILE)).ok()?;
        toml::from_str(&raw).ok()
    }

    /// Save to `<dir>/theme-state.toml`, creating the directory when
    /// needed. Best-effort: callers ignore the error — a failed save
    /// must never block the switch (issue #82).
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        fs::create_dir_all(dir)?;
        let text = toml::to_string(self).map_err(|err| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, err.to_string())
        })?;
        fs::write(dir.join(THEME_STATE_FILE), text)
    }

    /// Issue #91: build the state from an explicit theme id + variant —
    /// the pair the picker persists when a selection changes.
    pub fn new(theme_id: String, variant: VariantKind) -> Self {
        Self { theme_id, variant }
    }

    /// The state to persist for `variant` (design §6.3): the id of the
    /// theme serving it + the variant. Issue #91: with a user theme
    /// selected, that theme's id is recorded; the built-in's otherwise —
    /// `ThemeState::active` starts recording the loaded theme's id
    /// unchanged, as the field doc above always intended.
    pub fn active(variant: VariantKind) -> Self {
        Self::new(crate::theme::active_theme(variant).id, variant)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// A unique-per-test directory under the OS temp dir, removed first
    /// so each run starts clean (tests run in parallel threads) — the
    /// `recent.rs` pattern.
    fn tmp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join("slate-md-theme-state-tests")
            .join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn save_and_load_round_trip() {
        let dir = tmp_dir("round-trip");
        let state = ThemeState::active(VariantKind::Dark);
        state.save(&dir).unwrap();
        assert_eq!(ThemeState::load(&dir), Some(state));
    }

    #[test]
    fn load_returns_none_when_file_missing() {
        let dir = tmp_dir("missing");
        assert_eq!(ThemeState::load(&dir), None);
    }

    #[test]
    fn load_returns_none_on_invalid_toml() {
        let dir = tmp_dir("invalid");
        fs::write(dir.join(THEME_STATE_FILE), "this is not toml = =").unwrap();
        assert_eq!(ThemeState::load(&dir), None);
    }

    #[test]
    fn load_rejects_unknown_fields_and_variants() {
        let dir = tmp_dir("strict");
        fs::write(
            dir.join(THEME_STATE_FILE),
            "theme_id = \"builtin-light\"\nvariant = \"light\"\nextra = 1\n",
        )
        .unwrap();
        assert_eq!(ThemeState::load(&dir), None);
        fs::write(
            dir.join(THEME_STATE_FILE),
            "theme_id = \"builtin-light\"\nvariant = \"solar\"\n",
        )
        .unwrap();
        assert_eq!(ThemeState::load(&dir), None);
        // The serde names are the lowercase `as_str` values — a
        // capitalized variant is rejected, pinning the wire format.
        fs::write(
            dir.join(THEME_STATE_FILE),
            "theme_id = \"builtin-dark\"\nvariant = \"Dark\"\n",
        )
        .unwrap();
        assert_eq!(ThemeState::load(&dir), None);
    }

    #[test]
    fn load_accepts_the_documented_wire_format() {
        let dir = tmp_dir("wire-format");
        fs::write(
            dir.join(THEME_STATE_FILE),
            "theme_id = \"builtin-dark\"\nvariant = \"dark\"\n",
        )
        .unwrap();
        let state = ThemeState::load(&dir).expect("valid state file");
        assert_eq!(state.theme_id, "builtin-dark");
        assert_eq!(state.variant, VariantKind::Dark);
    }

    #[test]
    fn save_creates_missing_directories() {
        let dir = tmp_dir("nested-parent").join("slate-md");
        ThemeState::active(VariantKind::Light).save(&dir).unwrap();
        assert!(dir.join(THEME_STATE_FILE).is_file());
        assert_eq!(ThemeState::load(&dir).unwrap().variant, VariantKind::Light);
    }

    #[test]
    fn active_records_the_builtin_theme_ids() {
        // Issue #82: no user themes yet — the persisted id is the
        // built-in serving the variant (#83 swaps the source).
        assert_eq!(
            ThemeState::active(VariantKind::Light).theme_id,
            "builtin-light"
        );
        assert_eq!(
            ThemeState::active(VariantKind::Dark).theme_id,
            "builtin-dark"
        );
        assert_eq!(
            ThemeState::active(VariantKind::Dark).variant,
            VariantKind::Dark
        );
    }
}
