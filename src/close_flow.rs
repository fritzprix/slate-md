//! Pure close/quit decision logic and quiet empty-state copy for the app
//! shell (issue #6; design doc §5.1, decisions #9 and #12).
//!
//! Kept free of any GPUI dependency so it is fully unit-testable — the
//! same pattern as `doc`, `view_mode`, and `workspace`. The UI wiring
//! lives in `app.rs`.

use std::path::PathBuf;

// ----- quiet empty-state / chrome copy (mockup alignment) -----
/// Explorer empty state (`empty-state-option-b`): muted hint + a
/// link-style action; no card, illustration, or button (decision #9).
pub const EXPLORER_EMPTY_HINT: &str = "No folder open.";
pub const EXPLORER_EMPTY_ACTION: &str = "Open Folder…";
/// Issue #63: heading above the recently-opened-folders rows in the
/// explorer empty state (hidden when the list is empty).
pub const EXPLORER_RECENT_HEADING: &str = "Recent";
/// Document bar while no document is open (`empty-state-option-b`).
pub const DOCBAR_NO_DOCUMENT: &str = "— no document —";
/// Document-pane empty state (`empty-state-option-b`; §5.1 copy).
pub const DOC_EMPTY_PREFIX: &str = "Open a Markdown file from the explorer, or press ";
/// Issue #50: the notation follows the platform's modifier key.
#[cfg(target_os = "macos")]
pub const DOC_EMPTY_KEYCAP: &str = "⌘N";
#[cfg(not(target_os = "macos"))]
pub const DOC_EMPTY_KEYCAP: &str = "Ctrl+N";
pub const DOC_EMPTY_SUFFIX: &str = "to create one.";
pub const DOC_EMPTY_SECOND_LINE: &str =
    "View modes (Split / Raw / Rendered) become active with a document.";
/// Confirmation dialog (decision #12): three explicit per-file choices.
pub const DIALOG_SAVE: &str = "Save";
pub const DIALOG_DISCARD: &str = "Don't Save";
pub const DIALOG_CANCEL: &str = "Cancel";

/// The unsaved-changes dialog title: "<file> has unsaved changes."
pub fn dialog_title(file_name: &str) -> String {
    format!("{file_name} has unsaved changes.")
}

// ----- close/quit decision logic -----

/// What triggered a close or context switch: replacing the document
/// with another file (single-pane model, decision #8), quitting the
/// app (⌘Q / ✕), closing the document back to the empty state
/// (issue #113 `CloseFile`), or switching the workspace folder
/// (issue #113 `Open Folder…` / `Open Recent ▸`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloseIntent {
    /// Open `path`, replacing the current document.
    OpenFile(PathBuf),
    /// Quit the application.
    Quit,
    /// Close the current document (issue #113).
    CloseDocument,
    /// Switch the workspace to this folder (issue #113). Issue
    /// #142: the switch closes the open document — it belongs to the
    /// old workspace — once the dirty guard resolves.
    SwitchFolder(PathBuf),
}

/// Outcome of [`decide_close`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloseDecision {
    /// No confirmation needed; carry the intent out directly.
    Proceed,
    /// A dirty document must confirm first (decision #12).
    Confirm(CloseIntent),
}

/// Decision #12 (option A): a dirty document is never replaced, closed,
/// left behind by a workspace switch, or quit without an explicit
/// per-file Save / Don't Save / Cancel dialog. A clean or absent
/// document proceeds silently. Issue #113 extends the guarded set with
/// [`CloseIntent::CloseDocument`] and [`CloseIntent::SwitchFolder`];
/// the decision itself stays intent-agnostic — it keys on the document
/// state alone.
pub fn decide_close(intent: CloseIntent, has_document: bool, dirty: bool) -> CloseDecision {
    match (has_document, dirty) {
        (false, _) | (true, false) => CloseDecision::Proceed,
        (true, true) => CloseDecision::Confirm(intent),
    }
}

/// The user's choice in the unsaved-changes dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogChoice {
    /// Save, then carry out the pending close.
    Save,
    /// Discard changes, then carry out the pending close.
    Discard,
    /// Abort: keep editing.
    Cancel,
}

/// A pending close waiting on the dialog (decision #12).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingClose {
    /// Replace the current document with this file.
    SwitchTo(PathBuf),
    /// Quit the app once confirmed.
    Quit,
    /// Close the document once confirmed (issue #113).
    CloseDocument,
    /// Switch the workspace folder once confirmed (issue #113); the
    /// resolution closes the open document before switching
    /// (issue #142).
    SwitchFolder(PathBuf),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_document_is_replaced_without_confirming() {
        assert_eq!(
            decide_close(CloseIntent::OpenFile("/w/b.md".into()), true, false),
            CloseDecision::Proceed
        );
    }

    #[test]
    fn dirty_document_confirms_before_replacement() {
        assert_eq!(
            decide_close(CloseIntent::OpenFile("/w/b.md".into()), true, true),
            CloseDecision::Confirm(CloseIntent::OpenFile("/w/b.md".into()))
        );
    }

    #[test]
    fn dirty_document_confirms_before_quit() {
        assert_eq!(
            decide_close(CloseIntent::Quit, true, true),
            CloseDecision::Confirm(CloseIntent::Quit)
        );
    }

    #[test]
    fn clean_document_quits_without_confirming() {
        assert_eq!(decide_close(CloseIntent::Quit, true, false), CloseDecision::Proceed);
    }

    #[test]
    fn absent_document_proceeds_for_both_intents() {
        assert_eq!(decide_close(CloseIntent::Quit, false, false), CloseDecision::Proceed);
        assert_eq!(
            decide_close(CloseIntent::OpenFile("/w/a.md".into()), false, false),
            CloseDecision::Proceed
        );
    }

    #[test]
    fn dialog_title_names_the_file() {
        assert_eq!(dialog_title("roadmap.md"), "roadmap.md has unsaved changes.");
    }

    #[test]
    fn empty_state_copy_matches_the_mockup() {
        assert_eq!(EXPLORER_EMPTY_HINT, "No folder open.");
        assert_eq!(EXPLORER_EMPTY_ACTION, "Open Folder…");
        assert_eq!(DOCBAR_NO_DOCUMENT, "— no document —");
        // The UI lays the keycap out as its own flex element with a gap;
        // the concatenated copy carries the separating space. Issue #50:
        // the keycap notation follows the platform.
        #[cfg(target_os = "macos")]
        let expected_copy = "Open a Markdown file from the explorer, or press ⌘N to create one.";
        #[cfg(not(target_os = "macos"))]
        let expected_copy = "Open a Markdown file from the explorer, or press Ctrl+N to create one.";
        assert_eq!(
            format!("{DOC_EMPTY_PREFIX}{DOC_EMPTY_KEYCAP} {DOC_EMPTY_SUFFIX}"),
            expected_copy
        );
        assert_eq!(
            DOC_EMPTY_SECOND_LINE,
            "View modes (Split / Raw / Rendered) become active with a document."
        );
        assert_eq!(DIALOG_SAVE, "Save");
        assert_eq!(DIALOG_DISCARD, "Don't Save");
        assert_eq!(DIALOG_CANCEL, "Cancel");
    }

    #[test]
    fn dirty_document_confirms_before_close_and_folder_switch() {
        assert_eq!(
            decide_close(CloseIntent::CloseDocument, true, true),
            CloseDecision::Confirm(CloseIntent::CloseDocument)
        );
        let switch = CloseIntent::SwitchFolder("/w/other".into());
        assert_eq!(
            decide_close(switch.clone(), true, true),
            CloseDecision::Confirm(switch)
        );
    }

    #[test]
    fn clean_document_proceeds_for_close_and_folder_switch() {
        assert_eq!(
            decide_close(CloseIntent::CloseDocument, true, false),
            CloseDecision::Proceed
        );
        let switch = CloseIntent::SwitchFolder("/w/other".into());
        assert_eq!(
            decide_close(switch.clone(), false, false),
            CloseDecision::Proceed
        );
        // Issue #113: Close File with nothing open and a folder switch
        // from the empty state are both no-guards — the decision keys
        // on the document state alone.
        assert_eq!(
            decide_close(CloseIntent::CloseDocument, false, false),
            CloseDecision::Proceed
        );
    }

    #[test]
    fn pending_close_variants_carry_their_target() {
        assert_eq!(
            PendingClose::SwitchTo("/w/a.md".into()),
            PendingClose::SwitchTo("/w/a.md".into())
        );
        assert_ne!(PendingClose::Quit, PendingClose::SwitchTo("/w/a.md".into()));
        assert_eq!(PendingClose::CloseDocument, PendingClose::CloseDocument);
        assert_ne!(PendingClose::CloseDocument, PendingClose::Quit);
        assert_eq!(
            PendingClose::SwitchFolder("/w/a".into()),
            PendingClose::SwitchFolder("/w/a".into())
        );
        assert_ne!(
            PendingClose::SwitchFolder("/w/a".into()),
            PendingClose::SwitchTo("/w/a".into())
        );
    }
}