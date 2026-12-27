//! Bundled font assets and the startup registration step (issue #156, M1).
//!
//! Six font families are embedded in the binary so the built-in theme
//! presets' typography works on machines that lack the fonts
//! (SPEC.md: "bundled font families work on a machine without them";
//! DESIGN.md §4):
//!
//! - `Inter` (OFL) — sans-serif default for the Nord / Catppuccin presets
//! - `JetBrains Mono` (OFL) — monospace default for those presets
//! - `IBM Plex Sans` (OFL) — sans for the Gruvbox preset
//! - `IBM Plex Mono` (OFL) — mono for the Gruvbox preset
//! - `Source Serif 4` (OFL) — serif default for the Solarized preset
//! - `Fira Code` (OFL) — mono for the Solarized preset
//!
//! Every file ships its license text next to it under
//! `assets/fonts/licenses/`. The bytes are embedded with
//! [`include_bytes!`] — no file-system dependency at runtime — and handed
//! to the platform text system once at startup via
//! [`register_bundled_fonts`]. Registration failure degrades to the
//! platform fonts (a warning is logged, never a panic); an explicit
//! user-chosen family still outranks the bundled fallbacks downstream
//! (`editor_font_families` / `family_is_installed` in the render layer).

// The family-name constants and `bundled_font_families` have no
// production caller yet — the switcher UI (issue #157) and the font
// pickers consume them; until then the dead-code lint is expected.
#![allow(dead_code)]

use gpui::App;
use std::borrow::Cow;

/// Family name of the Inter font (`Inter-*.ttf`).
pub const INTER: &str = "Inter";
/// Family name of the JetBrains Mono font (`JetBrainsMono-*.ttf`).
pub const JETBRAINS_MONO: &str = "JetBrains Mono";
/// Family name of the IBM Plex Sans font (`IBMPlexSans-*.ttf`).
pub const IBM_PLEX_SANS: &str = "IBM Plex Sans";
/// Family name of the IBM Plex Mono font (`IBMPlexMono-*.ttf`).
pub const IBM_PLEX_MONO: &str = "IBM Plex Mono";
/// Family name of the Source Serif 4 font (`SourceSerif4-*.ttf`).
pub const SOURCE_SERIF_4: &str = "Source Serif 4";
/// Family name of the Fira Code font (`FiraCode-*.ttf`).
pub const FIRA_CODE: &str = "Fira Code";

/// Every family name the bundled font set provides, in a stable order.
///
/// Consumers (tests, docs, future M2 font pickers) should read this
/// instead of hard-coding the list; each entry is also a constant above
/// so theme TOML files and tests reference the same names.
pub const fn bundled_font_families() -> [&'static str; 6] {
    [
        INTER,
        JETBRAINS_MONO,
        IBM_PLEX_SANS,
        IBM_PLEX_MONO,
        SOURCE_SERIF_4,
        FIRA_CODE,
    ]
}

// The embedded binaries. Order matches `bundled_font_families` grouping:
// Inter + JetBrains Mono (Nord / Catppuccin), IBM Plex Sans + Mono
// (Gruvbox), Source Serif 4 + Fira Code (Solarized).

/// Inter Regular / Bold / Italic (Inter 4.x, OFL).
static INTER_REGULAR: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
static INTER_BOLD: &[u8] = include_bytes!("../assets/fonts/Inter-Bold.ttf");
static INTER_ITALIC: &[u8] = include_bytes!("../assets/fonts/Inter-Italic.ttf");

/// JetBrains Mono Regular / Bold / Italic (2.x/3.x, OFL).
static JETBRAINS_MONO_REGULAR: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf");
static JETBRAINS_MONO_BOLD: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf");
static JETBRAINS_MONO_ITALIC: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono-Italic.ttf");

/// IBM Plex Sans Regular / Bold / Italic (Plex 1.x, OFL).
static IBM_PLEX_SANS_REGULAR: &[u8] = include_bytes!("../assets/fonts/IBMPlexSans-Regular.ttf");
static IBM_PLEX_SANS_BOLD: &[u8] = include_bytes!("../assets/fonts/IBMPlexSans-Bold.ttf");
static IBM_PLEX_SANS_ITALIC: &[u8] = include_bytes!("../assets/fonts/IBMPlexSans-Italic.ttf");

/// IBM Plex Mono Regular / Bold / Italic (Plex 2.x, OFL).
static IBM_PLEX_MONO_REGULAR: &[u8] = include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf");
static IBM_PLEX_MONO_BOLD: &[u8] = include_bytes!("../assets/fonts/IBMPlexMono-Bold.ttf");
static IBM_PLEX_MONO_ITALIC: &[u8] = include_bytes!("../assets/fonts/IBMPlexMono-Italic.ttf");

/// Source Serif 4 Regular / Bold / Italic (4.x, OFL).
static SOURCE_SERIF_4_REGULAR: &[u8] = include_bytes!("../assets/fonts/SourceSerif4-Regular.ttf");
static SOURCE_SERIF_4_BOLD: &[u8] = include_bytes!("../assets/fonts/SourceSerif4-Bold.ttf");
static SOURCE_SERIF_4_ITALIC: &[u8] = include_bytes!("../assets/fonts/SourceSerif4-Italic.ttf");

/// Fira Code Regular / Bold (6.x, OFL — no italic in the upstream release).
static FIRA_CODE_REGULAR: &[u8] = include_bytes!("../assets/fonts/FiraCode-Regular.ttf");
static FIRA_CODE_BOLD: &[u8] = include_bytes!("../assets/fonts/FiraCode-Bold.ttf");

/// Every bundled font file as an owned static slice, ready for
/// [`gpui::TextSystem::add_fonts`].
pub fn bundled_fonts() -> Vec<Cow<'static, [u8]>> {
    vec![
        Cow::Borrowed(INTER_REGULAR),
        Cow::Borrowed(INTER_BOLD),
        Cow::Borrowed(INTER_ITALIC),
        Cow::Borrowed(JETBRAINS_MONO_REGULAR),
        Cow::Borrowed(JETBRAINS_MONO_BOLD),
        Cow::Borrowed(JETBRAINS_MONO_ITALIC),
        Cow::Borrowed(IBM_PLEX_SANS_REGULAR),
        Cow::Borrowed(IBM_PLEX_SANS_BOLD),
        Cow::Borrowed(IBM_PLEX_SANS_ITALIC),
        Cow::Borrowed(IBM_PLEX_MONO_REGULAR),
        Cow::Borrowed(IBM_PLEX_MONO_BOLD),
        Cow::Borrowed(IBM_PLEX_MONO_ITALIC),
        Cow::Borrowed(SOURCE_SERIF_4_REGULAR),
        Cow::Borrowed(SOURCE_SERIF_4_BOLD),
        Cow::Borrowed(SOURCE_SERIF_4_ITALIC),
        Cow::Borrowed(FIRA_CODE_REGULAR),
        Cow::Borrowed(FIRA_CODE_BOLD),
    ]
}

/// Registers every bundled font with the running application's text
/// system. Called once at startup (`main.rs`) and in the headless test
/// bootstrap (`headless_tests::seed`).
///
/// The error is returned for the caller to log; callers must not panic on
/// it — the editor keeps working with the platform fonts, and a failed
/// registration only means bundled-family typography silently falls back.
pub fn register_bundled_fonts(cx: &App) -> Result<(), String> {
    let fonts = bundled_fonts();
    cx.text_system()
        .add_fonts(fonts)
        .map_err(|err| format!("bundled font registration failed: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fontdb::Database;

    /// Parses a bundled binary with fontdb and returns every family name
    /// it declares (name records can repeat per platform; dedup by design
    /// of the caller below).
    fn families_in_font(bytes: &[u8]) -> Vec<String> {
        let mut db = Database::new();
        db.load_font_data(bytes.to_vec());
        let mut families = Vec::new();
        for face in db.faces() {
            for (family, _language) in &face.families {
                if !families.contains(family) {
                    families.push(family.clone());
                }
            }
        }
        families
    }

    /// Every embedded file parses and declares exactly its expected family
    /// (SPEC.md REQ-002: "bundled font families work"). This is the real
    /// verification — the headless test platform uses a noop text system
    /// (see `headless_tests`), so registration success there cannot prove
    /// the binaries are valid fonts.
    #[test]
    fn bundled_binaries_parse_and_report_expected_family() {
        let expectations: &[(&[u8], &str)] = &[
            (INTER_REGULAR, INTER),
            (INTER_BOLD, INTER),
            (INTER_ITALIC, INTER),
            (JETBRAINS_MONO_REGULAR, JETBRAINS_MONO),
            (JETBRAINS_MONO_BOLD, JETBRAINS_MONO),
            (JETBRAINS_MONO_ITALIC, JETBRAINS_MONO),
            (IBM_PLEX_SANS_REGULAR, IBM_PLEX_SANS),
            (IBM_PLEX_SANS_BOLD, IBM_PLEX_SANS),
            (IBM_PLEX_SANS_ITALIC, IBM_PLEX_SANS),
            (IBM_PLEX_MONO_REGULAR, IBM_PLEX_MONO),
            (IBM_PLEX_MONO_BOLD, IBM_PLEX_MONO),
            (IBM_PLEX_MONO_ITALIC, IBM_PLEX_MONO),
            (SOURCE_SERIF_4_REGULAR, SOURCE_SERIF_4),
            (SOURCE_SERIF_4_BOLD, SOURCE_SERIF_4),
            (SOURCE_SERIF_4_ITALIC, SOURCE_SERIF_4),
            (FIRA_CODE_REGULAR, FIRA_CODE),
            (FIRA_CODE_BOLD, FIRA_CODE),
        ];
        assert_eq!(expectations.len(), bundled_fonts().len());
        for (bytes, expected_family) in expectations {
            assert!(
                bytes.len() > 100_000,
                "{expected_family}: embedded file suspiciously small ({} bytes) — \
                 did the asset get truncated or a placeholder committed?",
                bytes.len()
            );
            let families = families_in_font(bytes);
            assert!(
                families.iter().any(|family| family == expected_family),
                "{expected_family}: embedded font declares {families:?}, expected {expected_family:?}"
            );
        }
    }

    /// The family list matches the constants and every constant names a
    /// family that at least one embedded file reports.
    #[test]
    fn family_list_covers_every_embedded_family() {
        let families = bundled_font_families();
        let mut declared: Vec<String> = Vec::new();
        for bytes in bundled_fonts() {
            for family in families_in_font(&bytes) {
                if !declared.contains(&family) {
                    declared.push(family);
                }
            }
        }
        for family in families {
            assert!(
                declared.iter().any(|d| d == family),
                "declared family {family:?} missing from embedded fonts ({declared:?})"
            );
        }
        assert_eq!(
            declared.len(),
            families.len(),
            "embedded fonts declare unexpected extra families: {declared:?}"
        );
    }

    /// `bundled_fonts` hands out every embedded file exactly once.
    #[test]
    fn bundled_fonts_returns_all_files() {
        let fonts = bundled_fonts();
        assert_eq!(fonts.len(), 17);
        assert!(fonts.iter().all(|f| f.len() > 100_000));
    }
}
