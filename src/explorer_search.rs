//! Issue #126: the pure explorer-search logic (design §5.4, decision
//! #5) — name filtering of the workspace tree and the recursive
//! Markdown content scan behind the "matches in files" section.
//!
//! Pure logic: no GPUI dependency, fully unit-testable. The scan
//! reuses [`workspace::scan_tree`], so it inherits the explorer's
//! scan rules exactly (hidden and symlinked entries skipped, sorted
//! stable order) — a hit can never point at an entry the tree hides.
//! Name matching is case-insensitive on both sides; content matching
//! is ASCII-case-insensitive per character (a Korean or other
//! caseless query matches its exact forms, like the file-name rules
//! elsewhere in the app).

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::workspace::{self, DirNode};

/// Issue #126: the per-file hit cap — a file with thousands of
/// matching lines still contributes a bounded slice, so one greedy
/// file cannot flood the section.
pub const MAX_HITS_PER_FILE: usize = 20;

/// Issue #126: the total hit cap across all scanned files — the
/// walk stops adding hits (though it still stops reading further
/// files once the cap is reached) so a short query over a large
/// workspace cannot freeze the UI.
pub const MAX_TOTAL_HITS: usize = 200;

/// Issue #126: the truncated context line's character width — long
/// lines are windowed around the match with ellipses (the mockup's
/// `…see spec §3 for details…` form).
pub const CONTEXT_WIDTH: usize = 64;

/// Issue #126: one "matches in files" row — the file, the 1-based
/// line of the match, and the truncated context line for display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentHit {
    /// The matched file's absolute path (as `scan_tree` produced it).
    pub path: PathBuf,
    /// The 1-based line number of the first capped match in the file.
    pub line: usize,
    /// The match's source line, trimmed to [`CONTEXT_WIDTH`] characters
    /// in a window around the match, with `…` ellipses as needed.
    pub context: String,
}

/// Issue #126: whether `name` matches `query` as a case-insensitive
/// substring (Unicode-aware). A whitespace-only or empty query is
/// "no query": everything matches, so clearing the filter restores
/// the unfiltered tree.
pub fn name_matches(name: &str, query: &str) -> bool {
    let query = query.trim();
    if query.is_empty() {
        return true;
    }
    name.to_lowercase().contains(&query.to_lowercase())
}

/// Issue #126: the first character index at which `needle` occurs in
/// `haystack`, comparing ASCII-case-insensitively per character
/// (`eq_ignore_ascii_case` falls back to exact equality for
/// non-ASCII, so caseless scripts match their exact forms). `None`
/// when the needle does not occur; an empty needle matches at 0.
fn find_ignoring_case(haystack: &str, needle: &str) -> Option<usize> {
    let h: Vec<char> = haystack.chars().collect();
    let n: Vec<char> = needle.chars().collect();
    if n.is_empty() {
        return Some(0);
    }
    if n.len() > h.len() {
        return None;
    }
    let start = (0..=(h.len() - n.len()))
        .find(|&s| (0..n.len()).all(|k| h[s + k].eq_ignore_ascii_case(&n[k])))?;
    Some(start)
}

/// Issue #126: the display context line for a match — the line as-is
/// when it fits [`width`] characters, otherwise a window around the
/// match (`width / 3` characters of leading context, then the match),
/// with `…` marking a clipped head and/or tail. `match_char` is the
/// character index [`find_ignoring_case`] resolved.
pub fn truncate_context(line: &str, match_char: usize, width: usize) -> String {
    let chars: Vec<char> = line.chars().collect();
    if chars.len() <= width {
        return line.trim().to_string();
    }
    let start = match_char.saturating_sub(width / 3);
    let end = (start + width).min(chars.len());
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    out.extend(chars[start..end].iter());
    if end < chars.len() {
        out.push('…');
    }
    out
}

/// Issue #126: the directory node at `path` in the scanned tree — the
/// node itself when `path` is its own path, otherwise a recursive
/// search. The scope lookup for search mode; `None` when the scope
/// vanished from the tree (a stale workspace switch).
pub fn find_dir_node<'a>(node: &'a DirNode, path: &Path) -> Option<&'a DirNode> {
    if node.path == path {
        return Some(node);
    }
    node.subdirs.iter().find_map(|sub| find_dir_node(sub, path))
}

/// Issue #126: prune `node` to the rows a search query keeps — a
/// pure clone-level transform the UI renders in place of the live
/// subtree:
///
/// - a file is kept when its name matches the query;
/// - a subdirectory is kept when its own name matches (its children
///   are pruned the same way) **or** any pruned descendant is kept —
///   the "folders containing matches auto-expand" rule: the kept
///   directory renders with its kept children;
/// - an empty or whitespace-only query keeps everything (the caller
///   short-circuits to a plain clone).
///
/// The scope node's own row is never part of this tree — the UI
/// renders the pruned children at the tree top.
pub fn filter_dir(node: &DirNode, query: &str) -> DirNode {
    if query.trim().is_empty() {
        return node.clone();
    }
    let mut kept = DirNode {
        path: node.path.clone(),
        name: node.name.clone(),
        subdirs: Vec::new(),
        files: Vec::new(),
    };
    for file in &node.files {
        let name = file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| file.to_string_lossy().into_owned());
        if name_matches(&name, query) {
            kept.files.push(file.clone());
        }
    }
    for sub in &node.subdirs {
        let pruned = filter_dir(sub, query);
        let self_match = name_matches(&sub.name, query);
        if self_match || !pruned.files.is_empty() || !pruned.subdirs.is_empty() {
            kept.subdirs.push(pruned);
        }
    }
    kept
}

/// Issue #126: collect every subdirectory path in `node` (recursively,
/// excluding the node itself) into `out` — the auto-expanded chevron
/// set search mode installs while the filter is active; the exit
/// restores the pre-search snapshot over it.
pub fn collect_dir_paths(node: &DirNode, out: &mut HashSet<PathBuf>) {
    for sub in &node.subdirs {
        out.insert(sub.path.clone());
        collect_dir_paths(sub, out);
    }
}

/// Issue #126: every Markdown file in the scanned tree, in display
/// order (subdirectories before files at each level — the row order
/// [`workspace::scan_tree`] produces, so hits read top-down like the
/// tree).
fn collect_markdown_files(node: &DirNode, out: &mut Vec<PathBuf>) {
    for sub in &node.subdirs {
        collect_markdown_files(sub, out);
    }
    for file in &node.files {
        if workspace::is_markdown_file(file) {
            out.push(file.clone());
        }
    }
}

/// Issue #126: the content scan — walk `root` with the explorer's own
/// scan rules, read every Markdown file, and collect one hit per
/// matching line (capped per file and in total). An empty query scans
/// nothing: the section shows no hits until the user types.
pub fn scan_content(root: &Path, query: &str) -> Vec<ContentHit> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    let tree = workspace::scan_tree(root);
    let mut files = Vec::new();
    collect_markdown_files(&tree, &mut files);
    let mut hits = Vec::new();
    for path in files {
        if hits.len() >= MAX_TOTAL_HITS {
            break;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let mut per_file = 0usize;
        for (idx, line) in text.lines().enumerate() {
            let Some(match_char) = find_ignoring_case(line, query) else {
                continue;
            };
            hits.push(ContentHit {
                path: path.clone(),
                line: idx + 1,
                context: truncate_context(line, match_char, CONTEXT_WIDTH),
            });
            per_file += 1;
            if per_file >= MAX_HITS_PER_FILE || hits.len() >= MAX_TOTAL_HITS {
                break;
            }
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(path: PathBuf, name: &str, subdirs: Vec<DirNode>, files: Vec<PathBuf>) -> DirNode {
        DirNode {
            path,
            name: name.to_string(),
            subdirs,
            files,
        }
    }

    #[test]
    fn name_matching_is_case_insensitive_and_empty_means_all() {
        assert!(name_matches("Spec.md", "spec"));
        assert!(name_matches("spec.md", "SPEC"));
        assert!(name_matches("docs/spec", "docs"));
        assert!(!name_matches("other.md", "spec"));
        // An empty or whitespace-only query matches everything — the
        // UI relies on this to restore the unfiltered tree.
        assert!(name_matches("anything", ""));
        assert!(name_matches("anything", "   "));
    }

    #[test]
    fn find_ignoring_case_locates_ascii_case_insensitive_matches() {
        assert_eq!(find_ignoring_case("See SPEC §3", "spec"), Some(4));
        assert_eq!(find_ignoring_case("spec", "spec"), Some(0));
        assert_eq!(find_ignoring_case("abc", "d"), None);
        assert_eq!(find_ignoring_case("abc", ""), Some(0));
        // Character-index semantics: "éä " is 3 characters (5 bytes)
        // before the match — the index counts characters, so callers
        // can window `truncate_context` over it safely.
        assert_eq!(find_ignoring_case("éä spec", "spec"), Some(3));
    }

    #[test]
    fn truncate_context_windows_long_lines_around_the_match() {
        let short = "see spec §3";
        assert_eq!(truncate_context(short, 4, CONTEXT_WIDTH), "see spec §3");

        let long = format!("{}SPEC{}", "a".repeat(80), "b".repeat(80));
        let out = truncate_context(&long, 80, 10);
        assert!(out.starts_with('…'), "clipped head marked: {out}");
        assert!(out.ends_with('…'), "clipped tail marked: {out}");
        // The window keeps width characters of content plus ellipses.
        let inner = out.trim_matches('…');
        assert_eq!(inner.chars().count(), 10);
        assert!(inner.contains("SPEC"));

        // A match at the very start clips only the tail.
        let head = truncate_context(&"x".repeat(30), 0, 10);
        assert!(head.starts_with('x'));
        assert!(head.ends_with('…'));
        assert!(!head.starts_with('…'));
    }

    #[test]
    fn truncate_context_windows_multibyte_lines_by_character_index() {
        // A match past CONTEXT_WIDTH characters but far past them in
        // bytes: 150 "é" (300 bytes), a space, then "needle" — the
        // match sits at character index 151 but byte offset 301.
        // find_ignoring_case must resolve the character index, not
        // the byte offset — a byte offset would index past the end of
        // the char vector and panic the window.
        let mut line = "é".repeat(150);
        line.push_str(" needle ");
        line.push_str(&"z".repeat(60));
        assert_eq!(line.find("needle"), Some(301), "the byte offset");
        let m = find_ignoring_case(&line, "needle").expect("match");
        assert_eq!(m, 151, "the character index");
        let ctx = truncate_context(&line, m, CONTEXT_WIDTH);
        assert!(ctx.starts_with('…'), "clipped head marked: {ctx}");
        assert!(ctx.ends_with('…'), "clipped tail marked: {ctx}");
        assert!(ctx.contains("needle"), "the match stays in view");
        let inner = ctx.trim_matches('…');
        assert_eq!(inner.chars().count(), CONTEXT_WIDTH);
    }

    #[test]
    fn filter_dir_keeps_name_matches_and_folders_containing_them() {
        // A root with one folder ("docs", name not matching queries
        // below) holding two files, plus two root-level files — the
        // shape `scan_tree` produces, so the prune rules are tested
        // against realistic trees.
        let docs = dir(
            PathBuf::from("/w/docs"),
            "docs",
            vec![],
            vec![
                PathBuf::from("/w/docs/inner.md"),
                PathBuf::from("/w/docs/notes.md"),
            ],
        );
        let root = dir(
            PathBuf::from("/w"),
            "w",
            vec![docs],
            vec![PathBuf::from("/w/spec.md"), PathBuf::from("/w/other.md")],
        );

        // Query "spec": only the name-matching file survives; the
        // non-matching folder is pruned entirely.
        let pruned = filter_dir(&root, "spec");
        assert_eq!(pruned.files, vec![PathBuf::from("/w/spec.md")]);
        assert!(pruned.subdirs.is_empty());

        // Query "notes": the folder is kept because it *contains* a
        // match, with only the matching file inside — the auto-expand
        // rule; the folder's own name does not match.
        let pruned = filter_dir(&root, "notes");
        assert!(pruned.files.is_empty());
        assert_eq!(pruned.subdirs.len(), 1);
        assert_eq!(pruned.subdirs[0].name, "docs");
        assert_eq!(
            pruned.subdirs[0].files,
            vec![PathBuf::from("/w/docs/notes.md")]
        );

        // A folder whose own name matches is kept even when no child
        // does; its children are pruned to nothing in that case.
        let pruned = filter_dir(&root, "docs");
        assert_eq!(pruned.subdirs.len(), 1);
        assert!(pruned.subdirs[0].files.is_empty());

        // An empty query keeps the whole tree untouched.
        let pruned = filter_dir(&root, "   ");
        assert_eq!(pruned, root);
    }

    #[test]
    fn find_dir_node_locates_the_scope_and_misses_stale_paths() {
        let leaf = dir(PathBuf::from("/w/a/b"), "b", vec![], vec![]);
        let mid = dir(PathBuf::from("/w/a"), "a", vec![leaf], vec![]);
        let root = dir(PathBuf::from("/w"), "w", vec![mid], vec![]);
        assert!(find_dir_node(&root, Path::new("/w")).is_some());
        assert!(find_dir_node(&root, Path::new("/w/a/b")).is_some());
        assert!(find_dir_node(&root, Path::new("/w/gone")).is_none());
    }

    #[test]
    fn collect_dir_paths_lists_nested_subdirectories_only() {
        let leaf = dir(PathBuf::from("/w/a/b"), "b", vec![], vec![]);
        let mid = dir(PathBuf::from("/w/a"), "a", vec![leaf], vec![]);
        let root = dir(PathBuf::from("/w"), "w", vec![mid], vec![]);
        let mut out = HashSet::new();
        collect_dir_paths(&root, &mut out);
        assert_eq!(out.len(), 2);
        assert!(out.contains(&PathBuf::from("/w/a")));
        assert!(out.contains(&PathBuf::from("/w/a/b")));
        assert!(!out.contains(&PathBuf::from("/w")));
    }

    fn temp_tree(tag: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("slate-md-search-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn scan_content_reports_capped_1_based_hits_over_markdown_only() {
        let root = temp_tree("scan");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::create_dir_all(root.join(".hidden")).unwrap();
        fs::write(root.join("a.md"), "alpha\nSPEC beta\nspec again\n").unwrap();
        fs::write(root.join("b.txt"), "spec in text\n").unwrap();
        fs::write(root.join("sub/c.markdown"), "delta\nSpec here\n").unwrap();
        fs::write(root.join(".hidden/h.md"), "spec hidden\n").unwrap();

        let hits = scan_content(&root, "spec");
        // Markdown only (b.txt and .hidden skipped), 1-based lines,
        // subdirectory files before the root's own files (display
        // order), and case-insensitive matching.
        let lines: Vec<(String, usize)> = hits
            .iter()
            .map(|h| {
                (
                    h.path.file_name().unwrap().to_string_lossy().into_owned(),
                    h.line,
                )
            })
            .collect();
        assert_eq!(
            lines,
            vec![
                ("c.markdown".to_string(), 2),
                ("a.md".to_string(), 2),
                ("a.md".to_string(), 3),
            ]
        );
        assert_eq!(hits[1].context, "SPEC beta");
        // An empty query scans nothing.
        assert!(scan_content(&root, "  ").is_empty());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn scan_content_caps_hits_per_file_and_in_total() {
        let root = temp_tree("caps");
        // MAX_HITS_PER_FILE matching lines in one file.
        let many: String = (0..(MAX_HITS_PER_FILE + 5))
            .map(|i| format!("spec line {i}\n"))
            .collect();
        fs::write(root.join("greedy.md"), &many).unwrap();
        fs::write(root.join("z.md"), "spec z\n").unwrap();
        let hits = scan_content(&root, "spec");
        // The greedy file contributes exactly the cap; the total cap
        // (200) is not reached here, so only the per-file cap bites.
        let greedy = hits
            .iter()
            .filter(|h| h.path.ends_with("greedy.md"))
            .count();
        assert_eq!(greedy, MAX_HITS_PER_FILE);
        // The walk order puts the subdirectory-less root's files in
        // sorted path order: greedy.md before z.md — both present.
        assert!(hits.iter().any(|h| h.path.ends_with("z.md")));

        // The total cap: enough one-hit files to exceed MAX_TOTAL_HITS.
        let root2 = temp_tree("total-cap");
        for i in 0..(MAX_TOTAL_HITS + 2) {
            fs::write(root2.join(format!("f{i:03}.md")), "spec\n").unwrap();
        }
        let hits2 = scan_content(&root2, "spec");
        assert_eq!(hits2.len(), MAX_TOTAL_HITS);
        fs::remove_dir_all(&root).ok();
        fs::remove_dir_all(&root2).ok();
    }
}
