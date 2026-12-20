//! Proportional scroll synchronization between the Split Edit halves
//! (issue #8; design doc §5.3, decision #10 — option A: proportional).
//!
//! Pure logic: no GPUI dependency, fully unit-testable. The two halves
//! of the split are mapped onto a shared 0–100% "fraction of the
//! document height" axis; scrolling either side moves the other to the
//! same fraction. The mapping is symmetric by construction (`fraction`
//! and [`offset_for_fraction`] are exact inverses), which is what makes
//! the sync work in both directions.
//!
//! Sign conventions (matching gpui): a scroll `offset` is `<= 0.0`
//! pixels — `0.0` at the top, `-max_scroll` at the bottom. A
//! `max_scroll` is the positive scrollable distance (`content height -
//! viewport height`, clamped at 0).

/// Ignore fraction differences at or below this magnitude when deciding
/// whether the other half needs to move. This is also the echo guard:
/// after one side writes the other, the mirrored read-back differs by
/// floating-point noise only and must not bounce the write back.
pub const FRACTION_EPS: f64 = 0.002;

/// Ignore pixel differences at or below this magnitude (sub-pixel
/// rounding between the f64 bookkeeping and gpui's `Pixels` f32).
pub const PIXEL_EPS: f64 = 0.5;

/// The scrollable distance of a pane: `content height - viewport height`,
/// never negative.
pub fn max_scroll(content_height: f64, viewport_height: f64) -> f64 {
    (content_height - viewport_height).max(0.0)
}

/// Where `offset_y` (<= 0) sits as a 0–1 fraction of the scrollable
/// distance. A pane that cannot scroll (max <= 0) is always at 0.
pub fn scroll_fraction(offset_y: f64, max_scroll_y: f64) -> f64 {
    if max_scroll_y <= 0.0 {
        return 0.0;
    }
    let fraction = -offset_y / max_scroll_y;
    fraction.clamp(0.0, 1.0)
}

/// The offset (<= 0) that sits at `fraction` (0–1) of a pane whose
/// scrollable distance is `max_scroll_y`.
pub fn offset_for_fraction(fraction: f64, max_scroll_y: f64) -> f64 {
    if max_scroll_y <= 0.0 {
        return 0.0;
    }
    -fraction.clamp(0.0, 1.0) * max_scroll_y
}

/// The target offset for the destination half when the source half is
/// at `src_fraction`: `Some(target)` if the destination's current
/// offset maps to a different fraction (beyond [`FRACTION_EPS`]),
/// `None` when it already matches — the echo guard that keeps the two
/// directions from ping-ponging.
pub fn synced_target(
    src_fraction: f64,
    dst_offset_y: f64,
    dst_max_scroll: f64,
) -> Option<f64> {
    let dst_fraction = scroll_fraction(dst_offset_y, dst_max_scroll);
    if (src_fraction - dst_fraction).abs() > FRACTION_EPS {
        Some(offset_for_fraction(src_fraction, dst_max_scroll))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fraction_is_zero_at_top_and_one_at_bottom() {
        assert_eq!(scroll_fraction(0.0, 1000.0), 0.0);
        assert_eq!(scroll_fraction(-1000.0, 1000.0), 1.0);
        assert_eq!(scroll_fraction(-500.0, 1000.0), 0.5);
        assert_eq!(scroll_fraction(-250.0, 1000.0), 0.25);
    }

    #[test]
    fn fraction_clamps_out_of_range_offsets() {
        assert_eq!(scroll_fraction(120.0, 1000.0), 0.0); // above the top
        assert_eq!(scroll_fraction(-1400.0, 1000.0), 1.0); // past the bottom
    }

    #[test]
    fn unscrollable_pane_is_always_at_zero() {
        assert_eq!(scroll_fraction(0.0, 0.0), 0.0);
        assert_eq!(scroll_fraction(-250.0, 0.0), 0.0);
        assert_eq!(scroll_fraction(-250.0, -10.0), 0.0);
        assert_eq!(offset_for_fraction(0.7, 0.0), 0.0);
    }

    #[test]
    fn fraction_and_offset_are_exact_inverses() {
        for max in [37.0, 991.5, 4096.0] {
            for fraction in [0.0, 0.13, 0.5, 0.87, 1.0] {
                let offset = offset_for_fraction(fraction, max);
                assert!(offset <= 0.0, "offset must stay non-positive");
                let back = scroll_fraction(offset, max);
                assert!(
                    (back - fraction).abs() < 1e-9,
                    "round trip failed: {fraction} -> {offset} -> {back}"
                );
            }
        }
    }

    #[test]
    fn synced_target_moves_only_when_fractions_differ() {
        // Source at 50% of an 800px range; destination lags at 20% of
        // a 400px range -> destination must move to 50% = -200px.
        let target = synced_target(0.5, -80.0, 400.0);
        assert!((target.unwrap() - -200.0).abs() < 1e-9);

        // Destination already at 50% -> no move (echo guard).
        assert_eq!(synced_target(0.5, -200.0, 400.0), None);

        // Sub-epsilon difference -> no move.
        assert_eq!(synced_target(0.5, -200.4, 400.0), None); // 0.501 vs 0.5
    }

    #[test]
    fn max_scroll_never_goes_negative() {
        assert_eq!(max_scroll(1000.0, 400.0), 600.0);
        assert_eq!(max_scroll(400.0, 400.0), 0.0);
        assert_eq!(max_scroll(100.0, 400.0), 0.0);
    }

    #[test]
    fn sync_is_symmetric_for_unequal_panes() {
        // Editor: 2000px content in a 500px viewport -> max 1500.
        // Preview: 1100px content in a 500px viewport -> max 600.
        let editor_max = max_scroll(2000.0, 500.0);
        let preview_max = max_scroll(1100.0, 500.0);
        // User scrolls the editor to 1/3 of its range.
        let editor_offset = offset_for_fraction(1.0 / 3.0, editor_max);
        let fraction = scroll_fraction(editor_offset, editor_max);
        // Preview follows to the same fraction of its own range...
        let preview_target = synced_target(fraction, 0.0, preview_max).unwrap();
        assert!((preview_target - offset_for_fraction(1.0 / 3.0, preview_max)).abs() < 1e-9);
        // ...and scrolling the preview back to that offset maps to the
        // same editor fraction (both directions agree).
        let back = scroll_fraction(preview_target, preview_max);
        assert!((back - scroll_fraction(editor_offset, editor_max)).abs() < 1e-9);
    }
}