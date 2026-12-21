
use super::*;

use super::inlines::push_text_merge;

/// Issue #5: the inner text of `flat` when it is exactly one
/// `$$ … $$` display-math span, else `None`. The delimiters must hug
/// the trimmed text (no surrounding words), the content must be
/// non-empty, and it must not contain a nested `$$`.
pub(crate) fn display_math_inner(flat: &str) -> Option<&str> {
    let trimmed = flat.trim();
    let inner = trimmed.strip_prefix("$$")?.strip_suffix("$$")?;
    if inner.trim().is_empty() || inner.contains("$$") {
        return None;
    }
    Some(inner.trim())
}

/// Issue #5: push a raw text chunk, splitting out `$ … $` inline math
/// spans. Plain runs merge with a preceding text run (the flex-chip
/// rule); a math span always ends the previous text run.
pub(crate) fn push_text_with_math(chunk: &str, out: &mut Vec<Inline>) {
    let mut from = 0;
    while let Some((open, close)) = find_math_span(chunk, from) {
        push_text_merge(&chunk[from..open], out);
        out.push(Inline::Math(chunk[open + 1..close].to_string()));
        from = close + 1;
    }
    push_text_merge(&chunk[from..], out);
}

/// Issue #5: locate the next `$ … $` inline math span at or after
/// `from`, as byte indices of the two `$` characters. A span opens
/// with `$` followed by a non-space, non-`$` character and closes at
/// the *first* later `$` that is preceded by a non-space and not
/// followed by a digit or `$` — the guard that keeps `$5 and $10`
/// prose literal. `$` pairs never nest: if the first closing
/// candidate fails the guard, this opening is invalid and the scan
/// resumes at the next byte.
pub(crate) fn find_math_span(chunk: &str, from: usize) -> Option<(usize, usize)> {
    let bytes = chunk.as_bytes();
    let mut i = from;
    while i < bytes.len() {
        if bytes[i] != b'$' {
            i += 1;
            continue;
        }
        // Opening guard: the next character must exist and not be
        // space or `$` (the latter keeps `$$` display delimiters
        // literal for the paragraph-level check).
        let Some(next) = bytes.get(i + 1).copied() else {
            i += 1;
            continue;
        };
        if next.is_ascii_whitespace() || next == b'$' {
            i += 1;
            continue;
        }
        // Closing scan: the first `$` after the opening decides.
        let mut j = i + 2;
        let mut found = None;
        while j < bytes.len() {
            if bytes[j] == b'$' {
                let prev = bytes[j - 1];
                let after_ok = !bytes
                    .get(j + 1)
                    .is_some_and(|c| c.is_ascii_digit() || *c == b'$');
                if !prev.is_ascii_whitespace() && prev != b'$' && after_ok {
                    found = Some((i, j));
                }
                break;
            }
            j += 1;
        }
        if let Some(span) = found {
            return Some(span);
        }
        i += 1;
    }
    None
}
