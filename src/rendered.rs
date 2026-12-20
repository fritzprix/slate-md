//! Byte-range splice for Full Rendered inline block editing (issue #10).
//!
//! Issue #2's Markdown AST already carries a source byte range for every
//! top-level block. [`splice`] replaces one of those ranges and leaves
//! every other byte of the document untouched, so saving after an inline
//! edit produces a minimal diff. Pure logic: no GPUI dependency.

use std::ops::Range;

/// Content range of a parsed block: [`crate::markdown::Block::range`]
/// with trailing CR/LF stripped so the splice keeps the original line
/// terminators (and blank-line separators) after the block.
pub fn content_range(source: &str, range: Range<usize>) -> Range<usize> {
    let mut end = range.end.min(source.len());
    let start = range.start.min(end);
    while end > start {
        match source.as_bytes()[end - 1] {
            b'\n' | b'\r' => end -= 1,
            _ => break,
        }
    }
    start..end
}

/// Replace `source[range]` with `replacement`; every other byte of
/// `source` is preserved verbatim. Callers pass ranges from
/// [`crate::markdown::Block::range`], which lie on UTF-8 boundaries.
pub fn splice(source: &str, range: Range<usize>, replacement: &str) -> String {
    let mut out = String::with_capacity(source.len() + replacement.len());
    out.push_str(&source[..range.start]);
    out.push_str(replacement);
    out.push_str(&source[range.end..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown;

    fn content<'a>(src: &'a str, block: &markdown::Block) -> &'a str {
        &src[content_range(src, block.range().clone())]
    }

    #[test]
    fn splice_replaces_only_the_range() {
        let src = "keep me\n\nchange me\n\ntoo\n";
        let blocks = markdown::parse(src);
        let out = splice(src, content_range(src, blocks[1].range().clone()), "CHANGED");
        assert_eq!(out, "keep me\n\nCHANGED\n\ntoo\n");
    }

    #[test]
    fn untouched_blocks_survive_byte_for_byte() {
        let src = "# Title\n\nalpha block\n\nbeta block\n\ngamma\n";
        let blocks = markdown::parse(src);
        let out = splice(
            src,
            content_range(src, blocks[2].range().clone()),
            "BETA EDITED",
        );
        let reparsed = markdown::parse(&out);
        assert_eq!(reparsed.len(), 4);
        assert_eq!(content(&out, &reparsed[0]), "# Title");
        assert_eq!(content(&out, &reparsed[1]), "alpha block");
        assert_eq!(content(&out, &reparsed[2]), "BETA EDITED");
        assert_eq!(content(&out, &reparsed[3]), "gamma");
        assert!(out.contains("\n\nalpha block\n\n"));
    }

    #[test]
    fn splice_with_unchanged_text_is_identity() {
        let src = "a\n\nb\n";
        let blocks = markdown::parse(src);
        for block in &blocks {
            let range = content_range(src, block.range().clone());
            let out = splice(src, range.clone(), &src[range]);
            assert_eq!(out, src);
        }
    }

    #[test]
    fn splice_can_empty_a_block() {
        let src = "x\n\ndel\n\nz\n";
        let blocks = markdown::parse(src);
        let out = splice(src, content_range(src, blocks[1].range().clone()), "");
        let reparsed = markdown::parse(&out);
        assert_eq!(reparsed.len(), 2);
        assert_eq!(content(&out, &reparsed[0]), "x");
        assert_eq!(content(&out, &reparsed[1]), "z");
    }

    #[test]
    fn unicode_blocks_use_byte_ranges() {
        let src = "héllo wörld\n\n여러 글자\n";
        let blocks = markdown::parse(src);
        assert_eq!(blocks.len(), 2);
        assert_eq!(content(src, &blocks[0]), "héllo wörld");
        assert_eq!(content(src, &blocks[1]), "여러 글자");
        let out = splice(src, content_range(src, blocks[1].range().clone()), "ok");
        assert_eq!(content(&out, &markdown::parse(&out)[1]), "ok");
        assert!(out.starts_with("héllo wörld"));
    }
}
