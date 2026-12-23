//! The open document and its dirty-state tracking (issues #1 and #6).
//!
//! Issue #6 chrome that rides on this module: the document top bar shows
//! only the filename plus a dirty dot (decision #3, option B); the dot
//! mirrors [`Document::is_dirty`], and a dirty document gates replacement
//! or quit behind the confirmation dialog (decision #12, option A).
//!
//! Pure logic: fully unit-testable. The editor's live text lives in the
//! GPUI editor state; [`Document`] owns the path and the text as last
//! written to disk, and dirty state is derived by comparing the two.
//! Issue #71: [`Document::is_dirty`] takes the editor's rope type
//! (re-exported by `gpui_component::input` — no new dependency) and
//! compares it against the saved text without materializing the buffer
//! as a `String`, so the per-frame dirty check copies nothing; the
//! comparison itself stays pure logic, unit-tested below.

use std::path::{Path, PathBuf};

use gpui_component::input::Rope;

/// An open Markdown file: its path plus the text it was last saved with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    /// Absolute or relative path of the file on disk.
    pub path: PathBuf,
    /// The file content as of the last open or save.
    pub saved_text: String,
}

impl Document {
    /// Open `path` with the content just read from disk. A freshly opened
    /// document is clean: its saved text equals its current content.
    pub fn open(path: impl Into<PathBuf>, text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            path: path.into(),
            saved_text: text,
        }
    }

    /// Whether the editor's current text differs from the saved text.
    /// Issue #71: compares the editor's rope against the saved text
    /// directly — no buffer copy per frame.
    pub fn is_dirty(&self, current: &Rope) -> bool {
        *current != self.saved_text
    }

    /// Record that `current_text` has been written to disk, clearing the
    /// dirty flag.
    pub fn mark_saved(&mut self, current_text: &str) {
        self.saved_text = current_text.to_string();
    }

    /// Display name of the file (its final path component); used by the
    /// document top bar and the confirmation dialog title.
    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.to_string_lossy().into_owned())
    }
}

/// Convenience for callers holding only a path: the relative name to show
/// in the UI, falling back to the full path when there is no file name.
///
/// Kept as the shell's root-relative display API (issue #6); the explorer
/// tree (issue #7) shows bare names beneath the folder hierarchy, so no
/// call site remains in the normal build — the unit tests below still
/// cover it.
#[allow(dead_code)]
pub fn display_name(root: Option<&Path>, path: &Path) -> String {
    if let Some(root) = root {
        if let Ok(rel) = path.strip_prefix(root) {
            return rel.to_string_lossy().into_owned();
        }
    }
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Issue #71: `is_dirty` takes the editor's rope; the tests build
    // the same ropes from string literals.
    fn rope(text: &str) -> Rope {
        Rope::from(text)
    }

    #[test]
    fn freshly_opened_document_is_clean() {
        let doc = Document::open("/w/notes.md", "# hello");
        assert!(!doc.is_dirty(&rope("# hello")));
        assert_eq!(doc.saved_text, "# hello");
        assert_eq!(doc.file_name(), "notes.md");
    }

    #[test]
    fn editing_makes_the_document_dirty() {
        let doc = Document::open("/w/notes.md", "# hello");
        assert!(doc.is_dirty(&rope("# hello world")));
        assert!(doc.is_dirty(&rope(""))); // cleared buffer is still dirty
        assert!(!doc.is_dirty(&rope("# hello"))); // unchanged
    }

    #[test]
    fn saving_clears_the_dirty_flag() {
        let mut doc = Document::open("/w/notes.md", "# hello");
        assert!(doc.is_dirty(&rope("# hello v2")));
        doc.mark_saved("# hello v2");
        assert!(!doc.is_dirty(&rope("# hello v2")));
        assert_eq!(doc.saved_text, "# hello v2");
    }

    #[test]
    fn reverting_to_the_saved_text_is_clean_again() {
        let mut doc = Document::open("/w/notes.md", "base");
        assert!(doc.is_dirty(&rope("edited")));
        doc.mark_saved("edited");
        assert!(!doc.is_dirty(&rope("edited")));
        // User edits again, then types back to the saved text.
        assert!(doc.is_dirty(&rope("something else")));
        assert!(!doc.is_dirty(&rope("edited")));
    }

    #[test]
    fn empty_document_lifecycle() {
        let mut doc = Document::open(Path::new("/w/new.md"), "");
        assert!(!doc.is_dirty(&rope("")));
        assert!(doc.is_dirty(&rope("x")));
        doc.mark_saved("x");
        assert!(!doc.is_dirty(&rope("x")));
        assert_eq!(doc.path, Path::new("/w/new.md"));
    }

    #[test]
    fn dirty_check_sees_ropes_and_saved_strings_as_equal_content() {
        // Issue #71: the rope comparison must agree with the old
        // `&str` comparison — equal content (even when the saved text
        // came from a different producer) is clean.
        let mut doc = Document::open("/w/notes.md", "line one\nline two\n");
        assert!(!doc.is_dirty(&rope("line one\nline two\n")));
        doc.mark_saved("line one\nline two\n");
        assert!(!doc.is_dirty(&rope("line one\nline two\n")));
        assert!(doc.is_dirty(&rope("line one\nline TWO\n")));
    }

    #[test]
    fn file_name_falls_back_to_full_path_for_root_like_paths() {
        let doc = Document::open("/w", "text");
        assert_eq!(doc.file_name(), "w");
        let root_doc = Document::open("/", "text");
        assert!(!root_doc.file_name().is_empty());
    }

    #[test]
    fn display_name_prefers_path_relative_to_workspace_root() {
        let root = Path::new("/w");
        // The relative slice keeps the separators of the input path, which
        // differ per platform; compare in normalized form.
        let actual = display_name(Some(root), Path::new("/w/sub/a.md"));
        assert_eq!(actual.replace('\\', "/"), "sub/a.md");
        // Outside the root: fall back to the file name.
        assert_eq!(display_name(Some(root), Path::new("/other/b.md")), "b.md");
        // No root: fall back to the file name.
        assert_eq!(display_name(None, Path::new("/w/c.md")), "c.md");
    }
}