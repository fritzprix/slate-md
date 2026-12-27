//! Issue #174 (M3, REQ-007–REQ-010): pure helpers for the Theme
//! Customizer guided pickers. Font grouping, numeric steppers, color
//! conversion, and syntax-key filtering live here so the panel UI can
//! stay thin and the contracts stay unit-testable without GPUI.

use std::collections::BTreeSet;

use crate::theme::{
    BODY_SIZE_PX_RANGE, DEFAULT_BODY_SIZE_PX, DEFAULT_LINE_HEIGHT, LINE_HEIGHT_RANGE,
};

/// Case-insensitive substring match used by the font and syntax pickers.
pub(crate) fn matches_query(value: &str, query: &str) -> bool {
    let query = query.trim();
    if query.is_empty() {
        return true;
    }
    value.to_lowercase().contains(&query.to_lowercase())
}

/// System families with bundled names removed, sorted, and filtered.
pub(crate) fn system_font_choices(system: &[String], bundled: &[&str], query: &str) -> Vec<String> {
    let bundled_lower: BTreeSet<String> = bundled.iter().map(|name| name.to_lowercase()).collect();
    let mut names: Vec<String> = system
        .iter()
        .filter(|name| !bundled_lower.contains(&name.to_lowercase()))
        .filter(|name| matches_query(name, query))
        .cloned()
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

/// Bundled families filtered by the picker query, in declaration order.
pub(crate) fn bundled_font_choices(bundled: &[&str], query: &str) -> Vec<String> {
    bundled
        .iter()
        .filter(|name| matches_query(name, query))
        .map(|name| (*name).to_string())
        .collect()
}

/// Sorted, de-duplicated system font cache payload.
pub(crate) fn normalize_system_fonts(names: Vec<String>, bundled: &[&str]) -> Vec<String> {
    system_font_choices(&names, bundled, "")
}

/// Clamp-and-step `body_size_px` by `delta` (usually ±1.0).
pub(crate) fn step_body_size(current: f32, delta: f32) -> f32 {
    let next = current + delta;
    next.clamp(*BODY_SIZE_PX_RANGE.start(), *BODY_SIZE_PX_RANGE.end())
}

/// Clamp-and-step `line_height` by `delta` (usually ±0.05), rounded to
/// two decimal places so repeated steps stay on the documented grid.
pub(crate) fn step_line_height(current: f32, delta: f32) -> f32 {
    let next = ((current + delta) * 100.0).round() / 100.0;
    next.clamp(*LINE_HEIGHT_RANGE.start(), *LINE_HEIGHT_RANGE.end())
}

/// Visible range/default hint for a numeric typography field.
pub(crate) fn numeric_hint(key: &str) -> Option<&'static str> {
    match key {
        "body_size_px" => Some("11–28 px, default 16"),
        "line_height" => Some("1.1–2.2, default 1.85"),
        _ => None,
    }
}

/// Immediate range check for typed numeric input. Empty is valid (clears).
pub(crate) fn numeric_range_error(key: &str, raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let Ok(value) = trimmed.parse::<f32>() else {
        return Some(format!("invalid number {trimmed:?}"));
    };
    match key {
        "body_size_px" if !BODY_SIZE_PX_RANGE.contains(&value) => Some(format!(
            "body_size_px must be {}..={} (default {DEFAULT_BODY_SIZE_PX})",
            BODY_SIZE_PX_RANGE.start(),
            BODY_SIZE_PX_RANGE.end()
        )),
        "line_height" if !LINE_HEIGHT_RANGE.contains(&value) => Some(format!(
            "line_height must be {}..={} (default {DEFAULT_LINE_HEIGHT})",
            LINE_HEIGHT_RANGE.start(),
            LINE_HEIGHT_RANGE.end()
        )),
        _ => None,
    }
}

/// `#rrggbb` for a packed `0xRRGGBB` color.
pub(crate) fn format_hex(rgb: u32) -> String {
    format!("#{:06x}", rgb & 0x00ff_ffff)
}

/// RGB (`0xRRGGBB`) → HSL with H in `0..360`, S/L in `0..1`.
pub(crate) fn rgb_to_hsl(rgb: u32) -> (f32, f32, f32) {
    let r = ((rgb >> 16) & 0xff) as f32 / 255.0;
    let g = ((rgb >> 8) & 0xff) as f32 / 255.0;
    let b = (rgb & 0xff) as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let lightness = (max + min) / 2.0;
    let delta = max - min;
    if delta <= f32::EPSILON {
        return (0.0, 0.0, lightness);
    }
    let saturation = if lightness > 0.5 {
        delta / (2.0 - max - min)
    } else {
        delta / (max + min)
    };
    let hue = if (max - r).abs() <= f32::EPSILON {
        ((g - b) / delta) + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() <= f32::EPSILON {
        ((b - r) / delta) + 2.0
    } else {
        ((r - g) / delta) + 4.0
    };
    (hue * 60.0, saturation, lightness)
}

/// HSL → packed `0xRRGGBB`.
pub(crate) fn hsl_to_rgb(hue: f32, saturation: f32, lightness: f32) -> u32 {
    let hue = hue.rem_euclid(360.0) / 360.0;
    let saturation = saturation.clamp(0.0, 1.0);
    let lightness = lightness.clamp(0.0, 1.0);
    if saturation <= f32::EPSILON {
        let channel = (lightness * 255.0).round() as u32;
        return (channel << 16) | (channel << 8) | channel;
    }
    let q = if lightness < 0.5 {
        lightness * (1.0 + saturation)
    } else {
        lightness + saturation - lightness * saturation
    };
    let p = 2.0 * lightness - q;
    let r = hue_to_channel(p, q, hue + 1.0 / 3.0);
    let g = hue_to_channel(p, q, hue);
    let b = hue_to_channel(p, q, hue - 1.0 / 3.0);
    ((r * 255.0).round() as u32) << 16
        | ((g * 255.0).round() as u32) << 8
        | (b * 255.0).round() as u32
}

fn hue_to_channel(p: f32, q: f32, mut t: f32) -> f32 {
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        p + (q - p) * 6.0 * t
    } else if t < 0.5 {
        q
    } else if t < 2.0 / 3.0 {
        p + (q - p) * (2.0 / 3.0 - t) * 6.0
    } else {
        p
    }
}

/// Filter `SYNTAX_NAMES` by query and mark keys already present.
pub(crate) fn filter_syntax_names(
    names: &[&str],
    query: &str,
    present: &BTreeSet<String>,
) -> Vec<(String, bool)> {
    names
        .iter()
        .filter(|name| matches_query(name, query))
        .map(|name| ((*name).to_string(), present.contains(*name)))
        .collect()
}

/// Stable debug selector fragment for a font family name.
pub(crate) fn font_selector_fragment(name: &str) -> String {
    name.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        bundled_font_choices, filter_syntax_names, format_hex, hsl_to_rgb, matches_query,
        normalize_system_fonts, numeric_range_error, rgb_to_hsl, step_body_size, step_line_height,
        system_font_choices,
    };
    use crate::bundled_fonts;
    use std::collections::BTreeSet;

    #[test]
    fn font_groups_dedup_bundled_and_filter() {
        let bundled = bundled_fonts::bundled_font_families();
        let system = vec![
            "Inter".to_string(),
            "Noto Sans".to_string(),
            "noto sans".to_string(),
            "DejaVu Sans".to_string(),
        ];
        let normalized = normalize_system_fonts(system.clone(), &bundled);
        assert_eq!(
            normalized,
            vec!["DejaVu Sans".to_string(), "Noto Sans".to_string()]
        );
        assert_eq!(
            bundled_font_choices(&bundled, "inter"),
            vec!["Inter".to_string()]
        );
        assert_eq!(
            system_font_choices(&system, &bundled, "deja"),
            vec!["DejaVu Sans".to_string()]
        );
        assert!(system_font_choices(&[], &bundled, "").is_empty());
        assert!(matches_query("Source Serif 4", "serif"));
    }

    #[test]
    fn steppers_clamp_to_documented_ranges() {
        assert_eq!(step_body_size(16.0, 1.0), 17.0);
        assert_eq!(step_body_size(28.0, 1.0), 28.0);
        assert_eq!(step_body_size(11.0, -1.0), 11.0);
        assert_eq!(step_line_height(1.85, 0.05), 1.90);
        assert_eq!(step_line_height(2.2, 0.05), 2.2);
        assert_eq!(step_line_height(1.1, -0.05), 1.1);
        assert!(numeric_range_error("body_size_px", "99").is_some());
        assert!(numeric_range_error("line_height", "1.85").is_none());
        assert!(numeric_range_error("body_size_px", "").is_none());
    }

    #[test]
    fn hsl_round_trip_matches_hex() {
        let rgb = 0x336699;
        let (h, s, l) = rgb_to_hsl(rgb);
        let back = hsl_to_rgb(h, s, l);
        assert_eq!(format_hex(back), format_hex(rgb));
        assert_eq!(format_hex(hsl_to_rgb(0.0, 0.0, 0.0)), "#000000");
        assert_eq!(format_hex(hsl_to_rgb(0.0, 0.0, 1.0)), "#ffffff");
    }

    #[test]
    fn syntax_filter_marks_present_keys() {
        let names = ["keyword", "string", "comment"];
        let mut present = BTreeSet::new();
        present.insert("keyword".to_string());
        let filtered = filter_syntax_names(&names, "key", &present);
        assert_eq!(filtered, vec![("keyword".to_string(), true)]);
        let all = filter_syntax_names(&names, "", &present);
        assert_eq!(all.len(), 3);
        assert!(all.iter().any(|(name, taken)| name == "string" && !taken));
    }
}
