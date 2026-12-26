//! Issue #131: the pure theme model for offline diagram and math
//! rendering.
//!
//! [`DiagramTheme`] is the resolved color mapping the render engines
//! paint with — derived from the same [`Palette`] the preview paints
//! with, so diagrams and math stay readable when the variant flips
//! mid-session. The type is pure data (no GPUI, no engine state):
//! `Copy + Eq + Hash`, and it serializes to a deterministic
//! [`Self::hash_tag`] that the render caches mix into every key. A
//! theme flip therefore re-keys the caches instead of invalidating
//! them: switching back to a theme already rendered in this session
//! serves the cached bytes (design `render-theming-pdf` §5.1).
//!
//! `surface` — the node/participant/note fill — has no Palette field;
//! it is a soft accent tint over the page background (the design's
//! ~8–12% alpha blend). Deriving it keeps the mockup's "tinted card
//! on the page background" look without adding a Palette field the
//! typography mockups never specified.

use sha2::{Digest, Sha256};

use crate::markdown_render::Palette;

/// The `surface` tint strength: `SURFACE_TINT_NUM / SURFACE_TINT_DEN`
/// of the accent blended over the background (design §6: ~8–12%).
const SURFACE_TINT_NUM: u32 = 10;
const SURFACE_TINT_DEN: u32 = 100;

/// The resolved colors one engine paints a diagram or math PNG with.
/// Every field is a hex `u32` (`0xRRGGBB`) matching the [`Palette`]
/// convention; the whole struct is `Copy + Eq + Hash` so it can ride
/// render jobs and seed cache keys without any engine state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DiagramTheme {
    /// `true` when this theme serves a dark palette (selects the
    /// Mermaid appearance for the compiled theme document).
    pub dark: bool,
    /// Page background — the canvas base the PNGs stay transparent over.
    pub bg: u32,
    /// Primary text and diagram labels.
    pub ink: u32,
    /// Muted text, edges, and arrows.
    pub ink_dim: u32,
    /// Node and participant strokes; the Mermaid accent seed.
    pub accent: u32,
    /// Node, participant, activity, state, and note fills — the
    /// derived soft accent tint (see [`Self::from_palette`]).
    pub surface: u32,
    /// Cluster borders and note borders.
    pub border: u32,
}

impl DiagramTheme {
    /// Derive the render theme from the resolved preview palette.
    /// `surface` is the only field with no Palette counterpart: it is
    /// a [`SURFACE_TINT_NUM`]-percent accent tint over `bg`.
    pub fn from_palette(p: &Palette) -> Self {
        Self {
            dark: p.dark,
            bg: p.bg,
            ink: p.ink,
            ink_dim: p.ink_dim,
            accent: p.accent,
            surface: tint(p.accent, p.bg),
            border: p.border,
        }
    }

    /// Deterministic cache tag over every field (the dark flag plus
    /// the six colors, big-endian, in a fixed order). Equal themes
    /// always produce equal tags; any single field difference changes
    /// the tag — the render caches mix this into their keys so a
    /// theme flip re-keys instead of invalidating (design §5.1).
    pub fn hash_tag(&self) -> [u8; 32] {
        let mut h = Sha256::new();
        h.update([u8::from(self.dark)]);
        for color in [
            self.bg,
            self.ink,
            self.ink_dim,
            self.accent,
            self.surface,
            self.border,
        ] {
            h.update(color.to_be_bytes());
        }
        h.finalize().into()
    }
}

/// `fg` blended over `bg` with the design's soft-tint alpha, per
/// channel and truncated (the tint only ever needs 8-bit precision).
fn tint(fg: u32, bg: u32) -> u32 {
    fn channel(fg: u32, bg: u32) -> u32 {
        (fg * SURFACE_TINT_NUM + bg * (SURFACE_TINT_DEN - SURFACE_TINT_NUM)) / SURFACE_TINT_DEN
    }
    ((channel(fg >> 16, bg >> 16) & 0xff) << 16)
        | ((channel((fg >> 8) & 0xff, (bg >> 8) & 0xff) & 0xff) << 8)
        | (channel(fg & 0xff, bg & 0xff) & 0xff)
}

/// `0xRRGGBB` as `#RRGGBB` — the color syntax PlantUML skinparams and
/// the Mermaid theme document both consume.
pub(crate) fn hex6(color: u32) -> String {
    format!("#{:06X}", color & 0x00ff_ffff)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_palette_maps_the_palette_fields() {
        let light = Palette::light();
        let t = DiagramTheme::from_palette(&light);
        assert!(!t.dark);
        assert_eq!(t.bg, light.bg);
        assert_eq!(t.ink, light.ink);
        assert_eq!(t.ink_dim, light.ink_dim);
        assert_eq!(t.accent, light.accent);
        assert_eq!(t.border, light.border);
        let dark = Palette::dark();
        let td = DiagramTheme::from_palette(&dark);
        assert!(td.dark);
        assert_eq!(td.ink, dark.ink);
    }

    #[test]
    fn surface_is_the_soft_accent_tint_over_bg() {
        let t = DiagramTheme::from_palette(&Palette::light());
        // The exact formula, and the design's range: the tint must
        // land within 8–12% of the accent toward the background —
        // i.e. strictly closer to `bg` than `accent` is, per channel.
        assert_eq!(t.surface, tint(t.accent, t.bg));
        for shift in [16u32, 8, 0] {
            let surface_ch = (t.surface >> shift) & 0xff;
            let bg_ch = (t.bg >> shift) & 0xff;
            let accent_ch = (t.accent >> shift) & 0xff;
            let to_bg = surface_ch.abs_diff(bg_ch);
            let to_accent = surface_ch.abs_diff(accent_ch);
            assert!(
                to_bg < to_accent,
                "surface channel {surface_ch:#04x} must sit near the background"
            );
            let blended = (accent_ch * 10 + bg_ch * 90) / 100;
            assert!(
                surface_ch.abs_diff(blended) <= 1,
                "surface channel {surface_ch:#04x} off the 10% blend by more than rounding"
            );
        }
    }

    #[test]
    fn hash_tag_is_stable_and_every_field_is_sensitive() {
        let a = DiagramTheme::from_palette(&Palette::light());
        let b = DiagramTheme::from_palette(&Palette::light());
        assert_eq!(a.hash_tag(), b.hash_tag(), "equal themes must tag equally");
        let dark = DiagramTheme::from_palette(&Palette::dark());
        assert_ne!(a.hash_tag(), dark.hash_tag(), "light and dark must differ");

        let mut t = a;
        t.dark = !t.dark;
        assert_ne!(t.hash_tag(), a.hash_tag(), "dark flag must change the tag");
        let mut t = a;
        t.bg ^= 1;
        assert_ne!(t.hash_tag(), a.hash_tag(), "bg must change the tag");
        let mut t = a;
        t.ink ^= 1;
        assert_ne!(t.hash_tag(), a.hash_tag(), "ink must change the tag");
        let mut t = a;
        t.ink_dim ^= 1;
        assert_ne!(t.hash_tag(), a.hash_tag(), "ink_dim must change the tag");
        let mut t = a;
        t.accent ^= 1;
        assert_ne!(t.hash_tag(), a.hash_tag(), "accent must change the tag");
        let mut t = a;
        t.surface ^= 1;
        assert_ne!(t.hash_tag(), a.hash_tag(), "surface must change the tag");
        let mut t = a;
        t.border ^= 1;
        assert_ne!(t.hash_tag(), a.hash_tag(), "border must change the tag");
    }

    #[test]
    fn hex6_formats_rgb() {
        assert_eq!(hex6(0x1f_29_37), "#1F2937");
        assert_eq!(hex6(0x00_00_00), "#000000");
        assert_eq!(hex6(0xff_ff_ff), "#FFFFFF");
        assert_eq!(hex6(0x00_ff_00), "#00FF00");
    }
}
