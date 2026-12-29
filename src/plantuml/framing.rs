//! Issue #189: the JVM `-pipe` framing guard.
//!
//! `plantuml.jar -pipe -tpng` closes an `@start<kind>` block only on
//! an exactly matching `@end<kind>` line. Probe-verified against
//! plantuml.jar 1.2023.12 with a persistent daemon (stdin kept open,
//! reads staged like [`super::daemon::Daemon::render`]):
//!
//! - `@startumll … @enduml`, `@startgantt … @enduml`,
//!   `@startmindmap … @enduml`, and an unclosed `@start…` are
//!   consumed without a single stdout byte or EOF — the JVM goes back
//!   to blocking on stdin, and every later request is swallowed
//!   behind it (the permanent wedge, issue #189 root cause 1).
//! - A stray non-matching `@end` between the `@start` and the
//!   matching `@end<kind>` is ignored by the jar (the diagram still
//!   renders), and a trailing stray `@end` after the matched pair is
//!   harmless — both are accepted here.
//! - Two `@start…@end` pairs in one write emit two PNGs, but the
//!   bounded reader keeps only the first — the trailing bytes would
//!   desync the next request, so multi-block inputs are rejected.
//!
//! `plantuml-core`'s `split_blocks` is more tolerant (any `@end<Y>`
//! closes any `@start<X>`; an unknown kind becomes `Unsupported`,
//! which routes to the daemon), so the worker validates the framing
//! here before a source is ever written to the persistent daemon's
//! stdin (issue #189 proposed fix 1). The directive grammar mirrors
//! plantuml-core: `@`/`\` prefixes with case-sensitive keywords, the
//! kind is the trailing ASCII-alphanumeric run, compared
//! case-insensitively. Comments (`' …` and `/' … '/`, via
//! [`super::theming::comment_free_lines`]) never carry directives.

use super::theming::comment_free_lines;

/// Validate that `source` is exactly one properly framed PlantUML
/// diagram for the persistent `-pipe` daemon: a single `@start<kind>`
/// … `@end<kind>` block whose kinds match (case-insensitively), with
/// no unclosed or phantom markers and no second block. `Err` carries
/// the one-line `plantuml: …` message the degraded view shows; the
/// source is then never written to the daemon's stdin.
pub(crate) fn validate_daemon_framing(source: &str) -> Result<(), String> {
    let mut starts: Vec<(String, usize)> = Vec::new();
    let mut ends: Vec<(String, usize)> = Vec::new();
    for (index, line) in comment_free_lines(source).iter().enumerate() {
        if let Some(kind) = start_kind(line) {
            starts.push((kind, index));
        } else if let Some(kind) = end_kind(line) {
            ends.push((kind, index));
        }
    }
    if starts.is_empty() {
        return Err("plantuml: no @start diagram marker found".to_string());
    }
    for (start, start_index) in &starts {
        // The jar ignores stray ends: the block closes on the first
        // end whose kind matches, whenever it appears after the
        // start. A missing match is the wedge — the jar keeps waiting
        // on stdin for an `@end<start>` that never comes.
        let ends_after: Vec<&(String, usize)> =
            ends.iter().filter(|(_, e)| *e > *start_index).collect();
        if ends_after
            .iter()
            .any(|(kind, _)| kind.eq_ignore_ascii_case(start))
        {
            continue;
        }
        return Err(match ends_after.first() {
            // Ends exist but none matches: name the one the author
            // actually wrote (`@starttiming` closed by `@enduml`).
            Some((kind, _)) => format!(
                "plantuml: mismatched diagram markers — @start{start} needs @end{start}, not @end{kind}"
            ),
            None => {
                format!("plantuml: unclosed diagram — @start{start} has no matching @end{start}")
            }
        });
    }
    if starts.len() > 1 {
        return Err(
            "plantuml: multiple diagram blocks in one request — the daemon renders one diagram per request"
                .to_string(),
        );
    }
    Ok(())
}

/// The kind of a `@start<kind>` / `\start<kind>` directive line —
/// plantuml-core's `is_start_directive` grammar: the keyword must be
/// followed by at least one more character ("@start" alone is
/// content). `None` for any other line.
fn start_kind(line: &str) -> Option<String> {
    let after = line.trim_start().strip_prefix(['@', '\\'])?;
    if !after.starts_with("start") || after.len() <= "start".len() {
        return None;
    }
    Some(alnum_suffix(&after["start".len()..]))
}

/// The kind of a `@end<kind>` / `\end<kind>` directive line — a bare
/// `@end` is a valid end directive with an empty kind, exactly as in
/// plantuml-core. `None` for any other line.
fn end_kind(line: &str) -> Option<String> {
    let after = line.trim_start().strip_prefix(['@', '\\'])?;
    if !after.starts_with("end") {
        return None;
    }
    Some(alnum_suffix(&after["end".len()..]))
}

/// The trailing ASCII-alphanumeric run of `s` — PlantUML's diagram
/// kind, the same extraction plantuml-core's `diagram_kind` does.
fn alnum_suffix(s: &str) -> String {
    s.chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect()
}
