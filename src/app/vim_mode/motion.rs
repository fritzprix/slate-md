//! The pure motion core (issue #233): text-offset math for the small-vim
//! keystroke handlers — moved verbatim from the `vim_mode` module root
//! (move-only split). Pure functions only: no GPUI, no app state.

use std::ops::Range;

// ---------------------------------------------------------------------------
// Pure motion core (unit-tested below)
// ---------------------------------------------------------------------------

/// The small-vim word predicate: letters, digits, underscore.
pub(super) fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn char_at(text: &str, offset: usize) -> Option<char> {
    text.get(offset.min(text.len())..)?.chars().next()
}

/// The character ending at `offset` (the offset must be a character
/// boundary; snaps down defensively).
fn char_before(text: &str, offset: usize) -> char {
    let mut i = offset.min(text.len()).saturating_sub(1);
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    text[i..].chars().next().unwrap_or(' ')
}

/// The first character offset of the line containing `offset`.
pub(crate) fn line_start(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())]
        .rfind('\n')
        .map(|i| i + 1)
        .unwrap_or(0)
}

/// The last character offset of the line containing `offset` (the
/// newline itself excluded).
pub(crate) fn line_end(text: &str, offset: usize) -> usize {
    let o = offset.min(text.len());
    text[o..].find('\n').map(|i| o + i).unwrap_or(text.len())
}

/// `w` — the start of the next word: skip the current same-class run,
/// then the following opposite-class run.
pub(crate) fn next_word_start(text: &str, offset: usize) -> usize {
    let n = text.len();
    let mut i = offset.min(n);
    let Some(first) = char_at(text, i) else {
        return n;
    };
    let want = is_word_char(first);
    while let Some(c) = char_at(text, i) {
        if is_word_char(c) != want {
            break;
        }
        i += c.len_utf8();
    }
    while let Some(c) = char_at(text, i) {
        if is_word_char(c) {
            break;
        }
        i += c.len_utf8();
    }
    i
}

/// `b` — the previous word start: from inside a word run, the run's
/// start; from a run boundary, the previous word run's start.
pub(crate) fn prev_word_start(text: &str, offset: usize) -> usize {
    let i = offset.min(text.len());
    if i == 0 {
        return 0;
    }
    let in_word = char_before(text, i).is_alphanumeric() || char_before(text, i) == '_';
    // The start of the same-class run ending at `i`.
    let mut run_start = i;
    while run_start > 0 {
        let c = char_before(text, run_start);
        let c_word = c.is_alphanumeric() || c == '_';
        if c_word != in_word {
            break;
        }
        run_start -= c.len_utf8();
    }
    if in_word && run_start < i {
        return run_start;
    }
    // Skip the non-word run backwards, then the word run backwards.
    let mut j = i;
    while j > 0 {
        let c = char_before(text, j);
        if c.is_alphanumeric() || c == '_' {
            break;
        }
        j -= c.len_utf8();
    }
    while j > 0 {
        let c = char_before(text, j);
        if !(c.is_alphanumeric() || c == '_') {
            break;
        }
        j -= c.len_utf8();
    }
    j
}

/// `e` — the end of the next word (the cursor lands on the word's last
/// character). From a word's last character it advances to the next
/// word; with no word ahead it stays put.
pub(crate) fn next_word_end(text: &str, offset: usize) -> usize {
    let n = text.len();
    let start = offset.min(n);
    let mut i = start;
    let in_word = char_at(text, i).is_some_and(is_word_char);
    if in_word {
        // Already at the run's last character? Advance to the next run.
        let c = char_at(text, i).unwrap_or(' ');
        let after = i + c.len_utf8();
        let next_is_word = char_at(text, after).is_some_and(is_word_char);
        if !next_is_word {
            i = after;
        }
    }
    if !char_at(text, i).is_some_and(is_word_char) {
        // Skip the non-word run.
        while let Some(c) = char_at(text, i) {
            if is_word_char(c) {
                break;
            }
            i += c.len_utf8();
        }
    }
    let run_start = i;
    while let Some(c) = char_at(text, i) {
        if !is_word_char(c) {
            break;
        }
        i += c.len_utf8();
    }
    if i > run_start {
        // Step back onto the run's last character.
        let c = char_before(text, i);
        i -= c.len_utf8();
        i
    } else {
        start
    }
}

/// `j` — one line down, same column, clamped to the next line's end
/// (the last line clamps to its own end).
pub(crate) fn move_down(text: &str, offset: usize) -> usize {
    let ls = line_start(text, offset);
    let le = line_end(text, offset);
    let col = offset - ls;
    if le >= text.len() {
        return le;
    }
    let next_ls = le + 1;
    let next_le = line_end(text, next_ls);
    (next_ls + col).min(next_le)
}

/// `k` — one line up, same column, clamped (the first line stays at 0).
pub(crate) fn move_up(text: &str, offset: usize) -> usize {
    let ls = line_start(text, offset);
    if ls == 0 {
        return 0;
    }
    let prev_ls = line_start(text, ls - 1);
    let col = offset - ls;
    let prev_le = line_end(text, prev_ls);
    (prev_ls + col).min(prev_le)
}

/// `h` — one character back, snapped to a character boundary.
pub(crate) fn prev_char(text: &str, offset: usize) -> usize {
    let mut i = offset.min(text.len());
    if i == 0 {
        return 0;
    }
    i -= 1;
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// `l` — one character forward, snapped to a character boundary.
pub(crate) fn next_char(text: &str, offset: usize) -> usize {
    let mut i = (offset + 1).min(text.len());
    while i < text.len() && !text.is_char_boundary(i) {
        i += 1;
    }
    i
}

/// `a` — insert-after-cursor: one character forward, or — at the line
/// end with a newline after — the next line's start.
pub(crate) fn append_target(text: &str, offset: usize) -> usize {
    let le = line_end(text, offset);
    if offset >= le && le < text.len() {
        le + 1
    } else {
        next_char(text, offset)
    }
}

/// The `dd`/`yy`/`cc` line range: the full line plus its trailing
/// newline when one follows (the last line excludes it).
pub(crate) fn line_delete_range(text: &str, offset: usize) -> Range<usize> {
    let ls = line_start(text, offset);
    let le = line_end(text, offset);
    let end = if le < text.len() { le + 1 } else { le };
    ls..end
}
