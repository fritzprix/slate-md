//! Workspace tree scan for the file explorer (issue #7): the expandable
//! directory tree the explorer panel renders.
//!
//! Scan rules (issue #114 widens the file rule): every non-hidden,
//! non-symlinked regular file is listed — not just `.md`/`.markdown`
//! (case-insensitive) — because the explorer shows the whole folder and
//! greys the rows this editor cannot open (issue #114). Directories and
//! files whose names start with a dot are skipped (`.git`, `.DS_Store`,
//! ...), symlinked entries are skipped (symlink cycles cannot hang the
//! scan), and results are sorted for a stable order.
//!
//! Pure logic: no GPUI dependency, fully unit-testable.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Shared progress counters updated by a background tree scan.
/// Pure atomics: no GPUI dependency, safe to poll from any thread.
#[derive(Debug, Default)]
pub struct ScanProgress {
    /// Regular non-hidden files discovered so far.
    pub files: AtomicUsize,
    /// Non-hidden subdirectories discovered so far (excluding the root).
    pub dirs: AtomicUsize,
}

impl ScanProgress {
    /// Snapshot of `(files, dirs)` discovered so far.
    pub fn snapshot(&self) -> (usize, usize) {
        (
            self.files.load(Ordering::Relaxed),
            self.dirs.load(Ordering::Relaxed),
        )
    }
}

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

/// One directory level of the explorer tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirNode {
    /// Absolute path of this directory.
    pub path: PathBuf,
    /// Directory name (leaf component; full path for root-like paths).
    pub name: String,
    /// Non-hidden, non-symlinked subdirectories, sorted by name. Empty
    /// directories are listed too — the explorer shows the folder
    /// structure, not just folders that happen to hold Markdown files.
    pub subdirs: Vec<DirNode>,
    /// Non-hidden, non-symlinked regular files directly inside this
    /// directory, sorted by path. Issue #114: non-Markdown files are
    /// listed too — the explorer greys those rows and explains the
    /// click instead of opening them.
    pub files: Vec<PathBuf>,
}

impl DirNode {
    /// Display name for a directory: the leaf component, falling back to
    /// the full path for root-like paths (`/`, `C:\`).
    fn display_name(path: &Path) -> String {
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned())
    }
}

/// Recursively scan `root` into a [`DirNode`] tree.
///
/// A missing or unreadable root yields a tree carrying the root's name and
/// no children (the explorer renders it as an empty folder).
pub fn scan_tree(root: &Path) -> DirNode {
    let cancel = AtomicBool::new(false);
    let progress = ScanProgress::default();
    scan_tree_cancellable(root, &cancel, &progress)
        .expect("uncancelled scan_tree always completes")
}

/// Recursively scan `root` into a [`DirNode`] tree, checking `cancel`
/// cooperatively and updating `progress` as entries are discovered.
///
/// Returns `None` if `cancel` becomes `true` before the scan completes.
pub fn scan_tree_cancellable(
    root: &Path,
    cancel: &AtomicBool,
    progress: &ScanProgress,
) -> Option<DirNode> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let mut node = DirNode {
        path: root.to_path_buf(),
        name: DirNode::display_name(root),
        subdirs: Vec::new(),
        files: Vec::new(),
    };
    if fill_dir(root, &mut node, cancel, progress) {
        Some(node)
    } else {
        None
    }
}

fn fill_dir(
    dir: &Path,
    node: &mut DirNode,
    cancel: &AtomicBool,
    progress: &ScanProgress,
) -> bool {
    if cancel.load(Ordering::Relaxed) {
        return false;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return true;
    };
    let mut subdirs: Vec<DirNode> = Vec::new();
    let mut files: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        // Skip symlinks (directories or files) so cycles cannot hang the
        // scan — same rule as the flat scan from issues #1/#6.
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            let name = entry.file_name().to_string_lossy().into_owned();
            // Hidden directories (.git, .obsidian, ...) stay out of the
            // tree entirely.
            if name.starts_with('.') {
                continue;
            }
            progress.dirs.fetch_add(1, Ordering::Relaxed);
            let mut child = DirNode {
                path: path.clone(),
                name,
                subdirs: Vec::new(),
                files: Vec::new(),
            };
            if !fill_dir(&path, &mut child, cancel, progress) {
                return false;
            }
            subdirs.push(child);
        } else if file_type.is_file() {
            // Issue #114: every regular file is listed, not just
            // Markdown — the explorer greys the non-Markdown rows and
            // explains their click. Hidden files (.DS_Store,
            // .gitignore, ...) stay out of the tree, the same rule the
            // hidden directories above follow.
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            progress.files.fetch_add(1, Ordering::Relaxed);
            files.push(path);
        }
    }
    // Stable order: directories by name, files by path (byte-wise, so
    // uppercase names sort before lowercase on every platform).
    subdirs.sort_by(|a, b| a.name.cmp(&b.name));
    files.sort();
    node.subdirs = subdirs;
    node.files = files;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_tree(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "slate-md-ws7-{}-{}",
            tag,
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn touch(path: &Path) {
        fs::write(path, "# hi\n").unwrap();
    }

    #[test]
    fn markdown_extension_is_case_insensitive() {
        assert!(is_markdown_file(Path::new("a.md")));
        assert!(is_markdown_file(Path::new("a.MD")));
        assert!(is_markdown_file(Path::new("a.markdown")));
        assert!(is_markdown_file(Path::new("dir.with.dots/a.markdown")));
        assert!(!is_markdown_file(Path::new("a.txt")));
        assert!(!is_markdown_file(Path::new("noext")));
        assert!(!is_markdown_file(Path::new("a.mdp")));
    }

    /// Issue #114: the tree lists every non-hidden file — `c.txt` sits
    /// next to the Markdown files — plus the folder structure.
    #[test]
    fn tree_lists_all_files_and_subdirs() {
        let root = temp_tree("basic");
        fs::create_dir_all(root.join("sub").join("deep")).unwrap();
        touch(&root.join("a.md"));
        touch(&root.join("b.markdown"));
        touch(&root.join("c.txt")); // issue #114: listed too
        touch(&root.join("D.MD")); // uppercase extension still counts
        touch(&root.join("sub").join("d.md"));
        touch(&root.join("sub").join("deep").join("e.markdown"));
        fs::create_dir(root.join("empty-sub")).unwrap();

        let tree = scan_tree(&root);
        assert_eq!(tree.name, root.file_name().unwrap().to_string_lossy());
        let subdir_names: Vec<&str> = tree
            .subdirs
            .iter()
            .map(|s| s.name.as_str())
            .collect();
        assert_eq!(subdir_names, vec!["empty-sub", "sub"]);
        let root_files: Vec<String> = tree
            .files
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(root_files, vec!["D.MD", "a.md", "b.markdown", "c.txt"]);

        let sub = tree.subdirs.iter().find(|s| s.name == "sub").unwrap();
        assert_eq!(sub.files.len(), 1);
        let deep = sub.subdirs.iter().find(|s| s.name == "deep").unwrap();
        assert_eq!(deep.files.len(), 1);
        assert!(tree
            .subdirs
            .iter()
            .find(|s| s.name == "empty-sub")
            .unwrap()
            .files
            .is_empty());

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn hidden_dirs_are_skipped() {
        let root = temp_tree("hidden");
        fs::create_dir_all(root.join(".hidden")).unwrap();
        fs::create_dir_all(root.join("sub").join(".git")).unwrap();
        touch(&root.join("visible.md"));
        touch(&root.join(".hidden").join("h.md"));
        touch(&root.join("sub").join(".git").join("config"));

        let tree = scan_tree(&root);
        assert_eq!(tree.files.len(), 1);
        // `.hidden` and `sub/.git` never appear in the tree...
        assert!(tree
            .subdirs
            .iter()
            .all(|s| s.name != ".hidden" && s.name != ".git"));
        // ...but the visible `sub` directory is listed (empty of Markdown).
        let names: Vec<&str> = tree.subdirs.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["sub"]);
        assert!(tree.subdirs[0].subdirs.is_empty());
        assert!(tree.subdirs[0].files.is_empty());

        fs::remove_dir_all(&root).ok();
    }

    /// Issue #114: hidden files stay out of the tree — including a
    /// dotfile with a Markdown extension (the hidden rule applies to
    /// files, not just directories) — while every visible file is
    /// listed regardless of extension.
    #[test]
    fn hidden_files_are_skipped() {
        let root = temp_tree("hidden-files");
        touch(&root.join("visible.md"));
        touch(&root.join("note.txt"));
        touch(&root.join(".DS_Store"));
        touch(&root.join(".gitignore"));
        touch(&root.join(".notes.md"));

        let tree = scan_tree(&root);
        let names: Vec<String> = tree
            .files
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["note.txt", "visible.md"]);

        fs::remove_dir_all(&root).ok();
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_entries_are_skipped() {
        let root = temp_tree("symlink");
        fs::create_dir_all(root.join("sub")).unwrap();
        touch(&root.join("real.md"));
        touch(&root.join("note.txt")); // issue #114: non-Markdown, listed
        std::os::unix::fs::symlink(root.join("sub"), root.join("link-dir")).unwrap();
        touch(&root.join("sub").join("inner.md"));
        std::os::unix::fs::symlink(root.join("real.md"), root.join("link.md")).unwrap();

        let tree = scan_tree(&root);
        // The symlinked file is not listed, the regular non-Markdown
        // file is (issue #114)...
        let root_files: Vec<String> = tree
            .files
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(root_files, vec!["note.txt", "real.md"]);
        // ...the symlinked directory is not expanded...
        assert!(tree.subdirs.iter().all(|s| s.name != "link-dir"));
        // ...but the real directory still is.
        assert_eq!(
            tree.subdirs
                .iter()
                .find(|s| s.name == "sub")
                .unwrap()
                .files
                .len(),
            1
        );

        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn missing_root_yields_empty_tree() {
        let root = temp_tree("missing");
        let missing = root.join("does-not-exist");
        let tree = scan_tree(&missing);
        assert!(tree.files.is_empty());
        assert!(tree.subdirs.is_empty());
        assert_eq!(tree.name, "does-not-exist");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn empty_root_yields_empty_tree() {
        let root = temp_tree("empty");
        let tree = scan_tree(&root);
        assert!(tree.files.is_empty());
        assert!(tree.subdirs.is_empty());
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn cancellable_scan_reports_progress_and_honors_cancel() {
        let root = temp_tree("cancellable");
        fs::create_dir_all(root.join("a").join("b")).unwrap();
        touch(&root.join("one.md"));
        touch(&root.join("a").join("two.md"));
        touch(&root.join("a").join("b").join("three.txt"));

        let cancel = AtomicBool::new(false);
        let progress = ScanProgress::default();
        let tree = scan_tree_cancellable(&root, &cancel, &progress).expect("completes");
        assert_eq!(tree.files.len(), 1);
        assert_eq!(progress.snapshot(), (3, 2));

        let cancelled = AtomicBool::new(true);
        let progress_cancelled = ScanProgress::default();
        assert!(scan_tree_cancellable(&root, &cancelled, &progress_cancelled).is_none());
        assert_eq!(progress_cancelled.snapshot(), (0, 0));

        fs::remove_dir_all(&root).ok();
    }
}
