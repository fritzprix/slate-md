//! View modes for the document pane and the rules for switching between
//! them (issues #1 and #6: Split Edit, Raw Markdown, Full Rendered).
//!
//! Pure logic: no GPUI dependency, fully unit-testable. Each mode carries
//! the label shown in the mode bar and its keycap hint — decision #1
//! (option C): keycaps live inside the mode buttons, `⌘1`/`⌘2`/`⌘3`.

use serde::{Deserialize, Serialize};

/// The three document pane modes of the app shell.
///
/// Issue #253 (M1): `Serialize`/`Deserialize` land here so the session
/// wire format (`session.toml`, DESIGN §Data Flow) can persist the
/// active mode as snake_case (`"split_edit"` / `"raw_markdown"` /
/// `"full_rendered"`); M2 / #254 restores it on boot.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewMode {
    /// 1:1 horizontal split: raw text editor on the left, live preview on
    /// the right.
    SplitEdit,
    /// Full-width unrendered text editor.
    RawMarkdown,
    /// Full-width rendered preview pane.
    FullRendered,
}

impl Default for ViewMode {
    /// Issue #253 (M1): the session-restore default — a fresh boot or
    /// a corrupt `session.toml` starts in Split Edit, matching the
    /// app's initial mode (DESIGN §Data Flow).
    fn default() -> Self {
        ViewMode::SplitEdit
    }
}

impl ViewMode {
    /// All modes in mode-bar display order.
    pub const ALL: [ViewMode; 3] = [
        ViewMode::SplitEdit,
        ViewMode::RawMarkdown,
        ViewMode::FullRendered,
    ];

    /// Human-readable label used in the mode bar (mockup copy:
    /// "Split Edit", "Raw Markdown", "Full Rendered").
    pub fn label(self) -> &'static str {
        match self {
            ViewMode::SplitEdit => "Split Edit",
            ViewMode::RawMarkdown => "Raw Markdown",
            ViewMode::FullRendered => "Full Rendered",
        }
    }

    /// Keycap hint shown inside the mode button (decision #1, option C).
    /// Issue #50: the modifier notation follows the platform — `⌘` on
    /// macOS, `Ctrl+` on Windows/Linux — matching what the bindings in
    /// `main.rs` actually accept on each OS.
    pub fn keycap(self) -> &'static str {
        #[cfg(target_os = "macos")]
        const KEYS: [&str; 3] = ["⌘1", "⌘2", "⌘3"];
        #[cfg(not(target_os = "macos"))]
        const KEYS: [&str; 3] = ["Ctrl+1", "Ctrl+2", "Ctrl+3"];
        KEYS[self.index()]
    }

    /// Position of this mode in [`ViewMode::ALL`]; drives the
    /// Ctrl/Cmd+1..3 shortcuts.
    pub fn index(self) -> usize {
        ViewMode::ALL
            .iter()
            .position(|m| *m == self)
            .expect("every ViewMode must appear in ALL")
    }

    // Order-cycling API: exercised by the tests below and kept for the
    // pane issues (#8–#10); the shell wires only the ⌘1..3 direct
    // switches, so these are unused in the binary build.
    /// The mode at position `i`, wrapping around.
    #[allow(dead_code)]
    pub fn at_index(i: usize) -> ViewMode {
        ViewMode::ALL[i % ViewMode::ALL.len()]
    }

    /// The next mode, wrapping around.
    #[allow(dead_code)]
    pub fn next(self) -> ViewMode {
        ViewMode::at_index(self.index() + 1)
    }

    /// The previous mode, wrapping around.
    #[allow(dead_code)]
    pub fn prev(self) -> ViewMode {
        ViewMode::at_index((self.index() + ViewMode::ALL.len() - 1) % ViewMode::ALL.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_distinct_and_stable() {
        let labels: Vec<&str> = ViewMode::ALL.iter().map(|m| m.label()).collect();
        assert_eq!(labels, ["Split Edit", "Raw Markdown", "Full Rendered"]);
    }

    #[test]
    fn keycaps_are_distinct_and_follow_the_platform_notation() {
        // Issue #50: ⌘ on macOS, Ctrl+ on Windows/Linux.
        #[cfg(target_os = "macos")]
        let expected = ["⌘1", "⌘2", "⌘3"];
        #[cfg(not(target_os = "macos"))]
        let expected = ["Ctrl+1", "Ctrl+2", "Ctrl+3"];
        let keycaps: Vec<&str> = ViewMode::ALL.iter().map(|m| m.keycap()).collect();
        assert_eq!(keycaps, expected);
    }

    #[test]
    fn mode_bar_order_matches_keycap_order() {
        // The mode bar renders modes in ALL order; keycaps ascend 1..3.
        #[cfg(target_os = "macos")]
        let prefix = "⌘";
        #[cfg(not(target_os = "macos"))]
        let prefix = "Ctrl+";
        for (i, mode) in ViewMode::ALL.iter().enumerate() {
            assert_eq!(mode.keycap(), format!("{prefix}{}", i + 1));
        }
    }

    #[test]
    fn index_round_trips_through_at_index() {
        for (i, mode) in ViewMode::ALL.iter().enumerate() {
            assert_eq!(mode.index(), i);
            assert_eq!(ViewMode::at_index(i), *mode);
        }
    }

    #[test]
    fn at_index_wraps_around() {
        assert_eq!(ViewMode::at_index(3), ViewMode::SplitEdit);
        assert_eq!(ViewMode::at_index(4), ViewMode::RawMarkdown);
        assert_eq!(ViewMode::at_index(0), ViewMode::SplitEdit);
    }

    #[test]
    fn next_and_prev_cycle_through_all_modes() {
        assert_eq!(ViewMode::SplitEdit.next(), ViewMode::RawMarkdown);
        assert_eq!(ViewMode::RawMarkdown.next(), ViewMode::FullRendered);
        assert_eq!(ViewMode::FullRendered.next(), ViewMode::SplitEdit);
        assert_eq!(ViewMode::SplitEdit.prev(), ViewMode::FullRendered);
        assert_eq!(ViewMode::FullRendered.prev(), ViewMode::RawMarkdown);
        assert_eq!(ViewMode::RawMarkdown.prev(), ViewMode::SplitEdit);
    }

    #[test]
    fn every_mode_is_reachable_by_keycap_shortcuts() {
        // ⌘1..3 (indices 0..2) cover all three modes, one keycap each.
        let reachable: Vec<ViewMode> = (0..3).map(ViewMode::at_index).collect();
        for mode in ViewMode::ALL {
            assert!(reachable.contains(&mode));
        }
    }
}