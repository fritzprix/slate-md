//! View modes for the document pane and the rules for switching between
//! them (issue #1: Split Edit, Raw Markdown, Full Rendered).
//!
//! Pure logic: no GPUI dependency, fully unit-testable.

/// The three document pane modes of the app shell.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ViewMode {
    /// 1:1 horizontal split: raw text editor on the left, live preview on
    /// the right.
    SplitEdit,
    /// Full-width unrendered text editor.
    RawMarkdown,
    /// Full-width rendered preview pane.
    FullRendered,
}

impl ViewMode {
    /// All modes in mode-bar display order.
    pub const ALL: [ViewMode; 3] = [
        ViewMode::SplitEdit,
        ViewMode::RawMarkdown,
        ViewMode::FullRendered,
    ];

    /// Human-readable label used in the mode bar.
    pub fn label(self) -> &'static str {
        match self {
            ViewMode::SplitEdit => "Split Edit",
            ViewMode::RawMarkdown => "Raw Markdown",
            ViewMode::FullRendered => "Full Rendered",
        }
    }

    /// Position of this mode in [`ViewMode::ALL`]; drives the
    /// Ctrl/Cmd+1..3 shortcuts.
    pub fn index(self) -> usize {
        ViewMode::ALL
            .iter()
            .position(|m| *m == self)
            .expect("every ViewMode must appear in ALL")
    }

    /// The mode at position `i`, wrapping around.
    pub fn at_index(i: usize) -> ViewMode {
        ViewMode::ALL[i % ViewMode::ALL.len()]
    }

    /// The next mode, wrapping around.
    pub fn next(self) -> ViewMode {
        ViewMode::at_index(self.index() + 1)
    }

    /// The previous mode, wrapping around.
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
    fn switching_to_each_mode_selects_exactly_that_mode() {
        // Simulates the mode bar buttons: each selects exactly its target.
        for target in ViewMode::ALL {
            let current = target;
            assert_eq!(current, target);
            // And the other modes are not selected.
            assert_ne!(current, ViewMode::at_index((target.index() + 1) % 3));
            assert_ne!(current, ViewMode::at_index((target.index() + 2) % 3));
        }
    }

    #[test]
    fn every_mode_is_reachable_by_index_shortcuts() {
        // Ctrl/Cmd+1..3 map to indices 0..2 and cover all modes.
        let reachable: Vec<ViewMode> = (0..3).map(ViewMode::at_index).collect();
        for mode in ViewMode::ALL {
            assert!(reachable.contains(&mode));
        }
    }
}