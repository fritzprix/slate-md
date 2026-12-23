//! Pure link routing and heading anchors for the rendered preview
//! (issue #64): classifies a link destination, builds GitHub-style
//! heading anchor ids with duplicate suffixes, and percent-decodes
//! local paths.
//!
//! Kept free of any GPUI dependency so it is fully unit-testable — the
//! same pattern as `close_flow`, `doc`, `view_mode`, `workspace`, and
//! `recent`. The dispatch wiring (open_url / scroll / file open) lives
//! in `app.rs` and `app/panes.rs`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::markdown::Inline;
use crate::workspace::is_markdown_file;

/// What a rendered-view link click should do (issue #64).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    /// `http://`, `https://`, or `mailto:` — open with the OS default
    /// handler (`App::open_url`).
    External(String),
    /// `#fragment` — scroll the rendered view to the heading whose
    /// anchor matches.
    Anchor(String),
    /// A local Markdown file (relative to the open document's folder,
    /// or absolute), optionally with a `#fragment` to scroll to after
    /// the file opens.
    LocalFile {
        path: PathBuf,
        fragment: Option<String>,
    },
    /// Anything else — or a target that is not a Markdown file, or a
    /// relative link with no document folder to resolve against: do
    /// nothing (issue #64).
    Ignored,
}

/// Classify one link destination (issue #64). `doc_folder` is the open
/// document's parent folder, if any; relative destinations resolve
/// against it.
pub fn classify(dest: &str, doc_folder: Option<&Path>) -> LinkTarget {
    let trimmed = dest.trim();
    if trimmed.is_empty() {
        return LinkTarget::Ignored;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
    {
        return LinkTarget::External(trimmed.to_string());
    }
    if let Some(fragment) = trimmed.strip_prefix('#') {
        return LinkTarget::Anchor(percent_decode(fragment));
    }
    // Local path: split off a trailing `#fragment`, percent-decode, and
    // resolve against the document folder (issue #64).
    let (path_part, fragment) = match trimmed.find('#') {
        Some(ix) => (&trimmed[..ix], Some(percent_decode(&trimmed[ix + 1..]))),
        None => (trimmed, None),
    };
    if path_part.is_empty() {
        return LinkTarget::Ignored;
    }
    let decoded = percent_decode(path_part);
    let joined = if Path::new(&decoded).is_absolute() {
        PathBuf::from(decoded)
    } else {
        match doc_folder {
            Some(folder) => folder.join(decoded),
            // A relative link with no open document folder cannot be
            // resolved — do nothing (issue #64).
            None => return LinkTarget::Ignored,
        }
    };
    if is_markdown_file(&joined) {
        LinkTarget::LocalFile {
            path: joined,
            fragment,
        }
    } else {
        LinkTarget::Ignored
    }
}

/// Decode `%XX` percent escapes in a link path or fragment (issue #64).
/// Invalid escapes (a `%` not followed by two hex digits) are kept
/// verbatim; the decoded bytes are lossily converted to UTF-8.
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let high = (bytes[i + 1] as char).to_digit(16);
            let low = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (high, low) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The anchor id base for one heading's text (issue #64): lowercase,
/// punctuation removed, whitespace turned into `-`, runs of `-`
/// collapsed, leading/trailing `-` trimmed. Unicode letters (e.g.
/// Korean) are kept; a text that reduces to nothing yields `heading`.
pub fn heading_anchor(text: &str) -> String {
    let mut out = String::new();
    let mut last_dash = true; // also suppresses a leading dash
    for ch in text.to_lowercase().chars() {
        if ch.is_alphanumeric() || ch == '_' || ch == '-' {
            if ch == '-' && last_dash {
                continue;
            }
            out.push(ch);
            last_dash = ch == '-';
        } else if ch.is_whitespace() {
            if !out.is_empty() && !last_dash {
                out.push('-');
                last_dash = true;
            }
        }
        // Any other character (punctuation, symbols) is dropped.
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        out.push_str("heading");
    }
    out
}

/// The visible text of a heading's inline runs, for anchor building
/// (issue #64): text and code runs contribute verbatim, containers
/// recurse, images contribute their alt text, breaks become a space,
/// and raw HTML contributes nothing.
pub fn inline_text(children: &[Inline]) -> String {
    let mut out = String::new();
    for inline in children {
        match inline {
            Inline::Text(text) | Inline::Code(text) | Inline::Math(text) => {
                out.push_str(text);
            }
            Inline::SoftBreak | Inline::HardBreak => out.push(' '),
            Inline::Emphasis(children)
            | Inline::Strong(children)
            | Inline::Strikethrough(children)
            | Inline::Link { children, .. } => {
                out.push_str(&inline_text(children));
            }
            Inline::Image { alt, .. } => out.push_str(alt),
            Inline::RawHtml(_) => {}
        }
    }
    out
}

/// Per-document heading anchor ids with GitHub-style duplicate
/// suffixes (issue #64): the first `intro` heading gets `intro`, the
/// second `intro-1`, the third `intro-2`, and so on. The renderer
/// resets it per frame (the assignment order is deterministic, so ids
/// are stable across frames for an unchanged document).
#[derive(Debug, Default)]
pub struct AnchorIds {
    counts: HashMap<String, u32>,
}

impl AnchorIds {
    pub fn new() -> Self {
        Self::default()
    }

    /// Assign the anchor id for one heading occurrence (issue #64).
    pub fn assign(&mut self, text: &str) -> String {
        let base = heading_anchor(text);
        let count = self.counts.entry(base.clone()).or_insert(0);
        let id = if *count == 0 {
            base
        } else {
            format!("{base}-{count}")
        };
        *count += 1;
        id
    }

    /// Drop all counts — called once per render frame.
    pub fn clear(&mut self) {
        self.counts.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_external_schemes() {
        let folder = Path::new("/docs");
        for dest in [
            "http://example.com",
            "https://example.com/a?b=c#d",
            "mailto:someone@example.com",
            "HTTPS://EXAMPLE.COM",
        ] {
            assert_eq!(
                classify(dest, Some(folder)),
                LinkTarget::External(dest.to_string()),
                "dest {dest}"
            );
        }
    }

    #[test]
    fn classify_same_document_anchor() {
        assert_eq!(
            classify("#introduction", Some(Path::new("/docs"))),
            LinkTarget::Anchor("introduction".to_string())
        );
        // Percent escapes in the fragment are decoded.
        assert_eq!(
            classify("#sec%20tion", None),
            LinkTarget::Anchor("sec tion".to_string())
        );
    }

    #[test]
    fn classify_relative_and_absolute_markdown_files() {
        let folder = Path::new("/docs/guides");
        assert_eq!(
            classify("other.md", Some(folder)),
            LinkTarget::LocalFile {
                path: PathBuf::from("/docs/guides/other.md"),
                fragment: None,
            }
        );
        assert_eq!(
            classify("../README.markdown", Some(folder)),
            LinkTarget::LocalFile {
                path: PathBuf::from("/docs/guides/../README.markdown"),
                fragment: None,
            }
        );
        // Absolute paths resolve as-is. `Path::is_absolute` is
        // platform-dependent (a `/...` path carries no prefix on
        // Windows), so use a platform-appropriate absolute root.
        let abs = if cfg!(windows) {
            "C:\\abs\\notes.MD"
        } else {
            "/abs/notes.MD"
        };
        assert_eq!(
            classify(abs, None),
            LinkTarget::LocalFile {
                path: PathBuf::from(abs),
                fragment: None,
            }
        );
        // Percent escapes decode before the markdown check.
        assert_eq!(
            classify("my%20file.md", Some(folder)),
            LinkTarget::LocalFile {
                path: PathBuf::from("/docs/guides/my file.md"),
                fragment: None,
            }
        );
    }

    #[test]
    fn classify_local_file_with_fragment() {
        assert_eq!(
            classify("other.md#sec-1", Some(Path::new("/docs"))),
            LinkTarget::LocalFile {
                path: PathBuf::from("/docs/other.md"),
                fragment: Some("sec-1".to_string()),
            }
        );
    }

    #[test]
    fn classify_ignored_destinations() {
        let folder = Path::new("/docs");
        // Not Markdown, unknown scheme, unresolvable relative, empty.
        for dest in ["image.png", "ftp://example.com/x", "./script.sh", "", "   "] {
            assert_eq!(
                classify(dest, Some(folder)),
                LinkTarget::Ignored,
                "dest {dest:?}"
            );
        }
        // A relative Markdown link with no open document folder.
        assert_eq!(classify("notes.md", None), LinkTarget::Ignored);
    }

    #[test]
    fn percent_decode_basics() {
        assert_eq!(percent_decode("plain"), "plain");
        assert_eq!(percent_decode("my%20file"), "my file");
        // Multi-byte UTF-8 through escapes.
        assert_eq!(percent_decode("%EB%82%98%EB%8A%94"), "나는");
        // Invalid escapes stay verbatim.
        assert_eq!(percent_decode("100%zz"), "100%zz");
        assert_eq!(percent_decode("trailing%"), "trailing%");
    }

    #[test]
    fn heading_anchor_normalization() {
        assert_eq!(heading_anchor("Hello, World!"), "hello-world");
        assert_eq!(heading_anchor("  Spaced   Out  "), "spaced-out");
        assert_eq!(heading_anchor("API Reference (v2)"), "api-reference-v2");
        assert_eq!(heading_anchor("snake_case_kebab"), "snake_case_kebab");
        // Unicode letters survive; spaces become dashes.
        assert_eq!(heading_anchor("안녕 세상"), "안녕-세상");
        // Punctuation-only text falls back to a stable base.
        assert_eq!(heading_anchor("!!!"), "heading");
        assert_eq!(heading_anchor(""), "heading");
    }

    #[test]
    fn anchor_ids_suffix_duplicates() {
        let mut ids = AnchorIds::new();
        assert_eq!(ids.assign("Intro"), "intro");
        assert_eq!(ids.assign("intro"), "intro-1");
        assert_eq!(ids.assign("INTRO!"), "intro-2");
        // Case and punctuation fold into the same base.
        assert_eq!(ids.assign("Intro"), "intro-3");
        // A different base is independent.
        assert_eq!(ids.assign("Other"), "other");
        // Clearing (per frame) restarts the sequence.
        ids.clear();
        assert_eq!(ids.assign("Intro"), "intro");
    }

    #[test]
    fn inline_text_flattens_nested_runs() {
        let children = vec![
            Inline::Text("See ".into()),
            Inline::Strong(vec![Inline::Text("this".into())]),
            Inline::Text(" and ".into()),
            Inline::Code("`that`".into()),
            Inline::Link {
                dest: "x.md".into(),
                children: vec![Inline::Text("those".into())],
            },
            Inline::HardBreak,
            Inline::Image {
                dest: "i.png".into(),
                alt: "pic".into(),
            },
        ];
        assert_eq!(inline_text(&children), "See this and `that`those pic");
    }
}
