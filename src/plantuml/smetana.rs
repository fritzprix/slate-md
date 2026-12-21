use crate::markdown::Block;


/// Returns `source` unchanged when Smetana is not needed or the source
/// already pins any layout (`!pragma layout …`, the user's explicit
/// choice wins); otherwise inserts `!pragma layout smetana` directly
/// after the first `@start…` line — or at the very top when the source
/// has no `@start` marker at all.
pub(crate) fn ensure_smetana(source: &str, smetana: bool) -> String {
    if !smetana || source.contains("!pragma layout") {
        return source.to_string();
    }
    const PRAGMA: &str = "!pragma layout smetana";
    match source.find("@start") {
        Some(at) => {
            let line_end = source[at..]
                .find('\n')
                .map_or(source.len(), |i| at + i);
            let mut out = String::with_capacity(source.len() + PRAGMA.len() + 1);
            out.push_str(&source[..line_end]);
            out.push('\n');
            out.push_str(PRAGMA);
            out.push_str(&source[line_end..]);
            out
        }
        None => format!("{PRAGMA}\n{source}"),
    }
}

// ----- degradation (issue #4 change 4 / acceptance 3) -----

/// `true` when a fence's info string selects PlantUML: the first
/// whitespace-separated token must be exactly `plantuml` (the same
/// first-token rule the highlighter applies, issue #2/#4).
pub fn is_plantuml(info: Option<&str>) -> bool {
    info.and_then(|i| i.split_whitespace().next())
        .is_some_and(|token| token == "plantuml")
}

/// Collect the sources of every `plantuml` code block, including those
/// nested in blockquotes and list items.
pub(crate) fn collect_plantuml<'a>(blocks: &'a [Block], out: &mut Vec<&'a str>) {
    for block in blocks {
        match block {
            Block::CodeBlock { info, text, .. } if is_plantuml(info.as_deref()) => {
                out.push(text);
            }
            Block::BlockQuote { children, .. } => collect_plantuml(children, out),
            Block::List { items, .. } => {
                for item in items {
                    collect_plantuml(&item.blocks, out);
                }
            }
            _ => {}
        }
    }
}
