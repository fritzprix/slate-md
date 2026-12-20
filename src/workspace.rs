//! Workspace folder handling: which files belong in the Markdown explorer
//! (issues #1 and #6: list `.md` and `.markdown` files; the explorer's
//! full tree chrome — folders, chevrons, per-row dirty dots — is issue
//! #7, this module only needs the flat file list the shell renders).
//!
//! Pure logic: no GPUI dependency, fully unit-testable.

use std::fs;
use std::path::{Path, PathBuf};

/// File extensions treated as Markdown in the explorer (case-insensitive).
pub const MARKDOWN_EXTENSIONS: [&str; 2] = ["md", "markdown"];

/// Whether `path` has a Markdown extension (`.md` or `.markdown`,
/// case-insensitive).
pub fn is_markdown_file(path: &Path) -> bool {
    match path.extension().and_then(|e| e.to_str()) {
        Some(ext) => MARKDOWN_EXTENSIONS
            .iter()
            .any(|known| ext.eq_ignore_ascii_case(known)),
        None => false,
    }
}

/// Recursively collect Markdown files under `root`, sorted by path for a
/// stable tree order.
///
/// Directories whose names start with a dot (`.git`, `.obsidian`, ...) are
/// skipped, as are symlinked entries (so symlink cycles cannot hang the
/// scan). A missing or unreadable root yields an empty list.
pub fn scan_markdown_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    scan_dir(root, &mut out);
    out.sort();
    out
}

fn scan_dir(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(_) => continue,
        };
        if file_type.is_dir() {
            // Only the directory's own name matters; ancestor components
            // above the scan root (e.g. a `.libragent` temp dir) are not
            // part of the workspace tree.
            let hidden = entry.file_name().to_string_lossy().starts_with('.');
            if !hidden {
                scan_dir(&path, out);
            }
        } else if file_type.is_file() && is_markdown_file(&path) {
            out.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    /// A unique scratch directory for one test; the caller removes it.
    fn temp_tree() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "slate-md-workspace-test-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).expect("create temp tree");
        dir
    }

    fn touch(path: &Path) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent");
        }
        std::fs::write(path, b"# fixture").expect("write fixture");
    }

    #[test]
    fn filters_by_markdown_extension_case_insensitively() {
        assert!(is_markdown_file(Path::new("notes.md")));
        assert!(is_markdown_file(Path::new("notes.markdown")));
        assert!(is_markdown_file(Path::new("notes.MD")));
        assert!(is_markdown_file(Path::new("notes.Markdown")));
        assert!(is_markdown_file(Path::new("a.b.md")));

        assert!(!is_markdown_file(Path::new("notes.txt")));
        assert!(!is_markdown_file(Path::new("notes.mdc")));
        assert!(!is_markdown_file(Path::new("notes.md.txt")));
        assert!(!is_markdown_file(Path::new("md"))); // no extension
        assert!(!is_markdown_file(Path::new(".md"))); // dotfile, no extension
        assert!(!is_markdown_file(Path::new("")));
    }

    #[test]
    fn scan_collects_markdown_files_recursively_and_skips_other_entries() {
        let root = temp_tree();
        touch(&root.join("a.md"));
        touch(&root.join("b.markdown"));
        touch(&root.join("c.txt")); // not markdown
        touch(&root.join("D.MD")); // uppercase extension still counts
        touch(&root.join("sub").join("d.md"));
        touch(&root.join("sub").join("deep").join("e.markdown"));
        touch(&root.join("sub").join("f.txt")); // not markdown
        touch(&root.join(".hidden").join("h.md")); // hidden dir skipped
        touch(&root.join(".git").join("config")); // hidden dir skipped

        let found = scan_markdown_files(&root);
        let names: Vec<String> = found
            .iter()
            .map(|p| {
                p.strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        // `Path` ordering is byte-wise, so uppercase "D.MD" sorts before
        // lowercase names on every platform.
        assert_eq!(
            names,
            vec!["D.MD", "a.md", "b.markdown", "sub/d.md", "sub/deep/e.markdown"]
        );

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn scan_results_are_sorted_for_stable_tree_order() {
        let root = temp_tree();
        touch(&root.join("z.md"));
        touch(&root.join("a.md"));
        touch(&root.join("m").join("x.md"));

        let found = scan_markdown_files(&root);
        let mut sorted = found.clone();
        sorted.sort();
        assert_eq!(found, sorted);

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn missing_root_yields_empty_list() {
        let root = temp_tree();
        let missing = root.join("does-not-exist");
        assert!(scan_markdown_files(&missing).is_empty());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn empty_root_yields_empty_list() {
        let root = temp_tree();
        assert!(scan_markdown_files(&root).is_empty());
        std::fs::remove_dir_all(&root).ok();
    }
}