//! Placeholder preview content model for the Split Edit pane (issue #8).
//!
//! The live re-parse / GFM pipeline is issue #2 (blocked); this module is
//! the *interim* content source for the preview half — a minimal line
//! grouping that exists so the confirmed preview typography (design doc
//! §5.3, decision #4: serif body at a 68ch measure with airy leading;
//! `mockups/preview-typography-option-a.html`) and the proportional
//! scroll sync have real, scrollable document content to work with.
//!
//! It is deliberately dumb and swappable: issue #2 replaces
//! [`placeholder_blocks`] with the real renderer's block stream without
//! touching the pane layout or the sync wiring.
//!
//! Pure logic: no GPUI dependency, fully unit-testable.

/// One placeholder preview block, styled per the option-A mockup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreviewBlock {
    /// `# ` line — mockup `.col h1` (30px, 1.3 leading).
    Heading1(String),
    /// `## ` line — mockup `.col h2` (22px, 1.3 leading).
    Heading2(String),
    /// Run of consecutive text lines — mockup `.col p` (16px serif,
    /// 1.85 leading, 20px below). Lines are joined with single spaces
    /// so the paragraph reflows inside the 68ch measure.
    Paragraph(String),
}

/// Group the buffer into placeholder blocks:
///
/// - blank lines separate blocks;
/// - a line starting with `## ` becomes [`PreviewBlock::Heading2`],
///   `# ` becomes [`PreviewBlock::Heading1`] (marker stripped);
/// - any other run of consecutive lines becomes one
///   [`PreviewBlock::Paragraph`], joined with single spaces.
pub fn placeholder_blocks(text: &str) -> Vec<PreviewBlock> {
    let mut blocks: Vec<PreviewBlock> = Vec::new();
    let mut paragraph: Vec<&str> = Vec::new();

    for line in text.lines() {
        let trimmed = line.trim_end();
        if trimmed.trim().is_empty() {
            flush_paragraph(&mut paragraph, &mut blocks);
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("## ") {
            flush_paragraph(&mut paragraph, &mut blocks);
            blocks.push(PreviewBlock::Heading2(rest.trim().to_string()));
        } else if let Some(rest) = trimmed.strip_prefix("# ") {
            flush_paragraph(&mut paragraph, &mut blocks);
            blocks.push(PreviewBlock::Heading1(rest.trim().to_string()));
        } else {
            paragraph.push(trimmed.trim());
        }
    }
    flush_paragraph(&mut paragraph, &mut blocks);
    blocks
}

fn flush_paragraph(paragraph: &mut Vec<&str>, blocks: &mut Vec<PreviewBlock>) {
    if paragraph.is_empty() {
        return;
    }
    let joined = paragraph.join(" ");
    blocks.push(PreviewBlock::Paragraph(joined));
    paragraph.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_text_yields_no_blocks() {
        assert_eq!(placeholder_blocks(""), Vec::new());
        assert_eq!(placeholder_blocks("\n  \n\t\n"), Vec::new());
    }

    #[test]
    fn heading_markers_are_recognized_and_stripped() {
        let blocks = placeholder_blocks("# Roadmap\n## Milestones\n");
        assert_eq!(
            blocks,
            vec![
                PreviewBlock::Heading1("Roadmap".to_string()),
                PreviewBlock::Heading2("Milestones".to_string()),
            ]
        );
    }

    #[test]
    fn deeper_markers_are_plain_paragraph_text() {
        // Only # and ## are mapped; deeper levels stay literal text
        // until the real renderer (issue #2) lands.
        let blocks = placeholder_blocks("### Deep\nbody");
        assert_eq!(
            blocks,
            vec![PreviewBlock::Paragraph(
                "### Deep body".to_string()
            )]
        );
    }

    #[test]
    fn consecutive_lines_group_into_one_paragraph() {
        let blocks = placeholder_blocks("first line\nsecond line\n\nnext para");
        assert_eq!(
            blocks,
            vec![
                PreviewBlock::Paragraph("first line second line".to_string()),
                PreviewBlock::Paragraph("next para".to_string()),
            ]
        );
    }

    #[test]
    fn headings_break_paragraphs() {
        let blocks = placeholder_blocks("intro text\n# Title\nmore text");
        assert_eq!(
            blocks,
            vec![
                PreviewBlock::Paragraph("intro text".to_string()),
                PreviewBlock::Heading1("Title".to_string()),
                PreviewBlock::Paragraph("more text".to_string()),
            ]
        );
    }

    #[test]
    fn line_endings_and_trailing_space_are_normalized() {
        let blocks = placeholder_blocks("a  \r\nb\r\n");
        assert_eq!(
            blocks,
            vec![PreviewBlock::Paragraph("a b".to_string())]
        );
    }
}