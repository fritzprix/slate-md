//! External drag-and-drop copy for the file explorer (issue #115) and
//! internal drag-and-drop move (issue #116), plus the context-menu
//! helpers of issues #123 (rename) and #125 (delete): pure filesystem
//! helpers that copy externally dropped files and folders into an
//! explorer target directory, move tree items between explorer
//! targets, rename in place, and count the files a folder delete would
//! remove.
//!
//! Copy rules (mirroring the scan rules in `workspace.rs`): symlinks are
//! skipped during the recursive copy (a symlink cycle cannot be followed),
//! copying a directory into itself or any of its descendants is rejected
//! with a `canonicalize` check, and a name clash never overwrites — the
//! copy lands under a `" (2)"`-style suffix before the extension
//! (`spec.md` → `spec (2).md`, folder `assets` → `assets (2)`). One
//! failing item does not abort the drop: it is recorded in the summary
//! and the remaining items still copy.
//!
//! Pure logic: no GPUI dependency, fully unit-testable.

use std::fs;
use std::path::{Path, PathBuf};

/// The outcome of one external drop — what landed, what was auto-renamed,
/// and what failed, in drop order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CopySummary {
    /// Top-level items copied successfully (renamed ones included).
    pub copied: usize,
    /// `(original name, new name)` pairs of the items whose destination
    /// name already existed and got a `" (2)"`-style suffix — recorded
    /// only when the copy actually succeeded (a clashing item that
    /// fails is rolled back and lands in [`CopySummary::failed`] only).
    pub renamed: Vec<(String, String)>,
    /// Names of the items that could not be copied (guard rejection,
    /// missing source, or an I/O error).
    pub failed: Vec<String>,
}

/// Copies every entry of `sources` into the `target` directory.
///
/// Per-item semantics:
/// - a symlink source is skipped — neither copied nor counted as failed
///   (the same rule the explorer scan follows, `workspace.rs`);
/// - a directory source whose canonical path *is* or *contains* the
///   canonical target is rejected: copying into oneself or one's own
///   descendant would chase its own output forever;
/// - an existing destination name gets a `" (2)"`-style suffix before
///   the extension instead of being overwritten;
/// - a copy error is recorded in [`CopySummary::failed`] and the
///   remaining items still copy; a partially created destination is
///   removed so a failed copy leaves nothing behind, and the `" (2)"`
///   rename is not recorded for it either.
///
/// A target that cannot be canonicalized (vanished or unreadable) fails
/// the whole drop: every source is recorded as failed.
pub fn copy_into_target(target: &Path, sources: &[PathBuf]) -> CopySummary {
    let mut summary = CopySummary::default();
    let Ok(target) = fs::canonicalize(target) else {
        summary.failed = sources.iter().map(|p| display_name(p)).collect();
        return summary;
    };
    for src in sources {
        copy_one(&target, src, &mut summary);
    }
    summary
}

/// Copies one source into the (already canonical) `target`, updating the
/// summary. Never panics: every failure mode lands in `summary.failed`.
fn copy_one(target: &Path, src: &Path, summary: &mut CopySummary) {
    let Ok(meta) = fs::symlink_metadata(src) else {
        summary.failed.push(display_name(src));
        return;
    };
    // Symlink sources are skipped — same rule as the explorer scan, so a
    // dropped link (to anything, cycle included) never gets copied.
    if meta.is_symlink() {
        return;
    }
    if meta.is_dir() {
        // Self/descendant guard: reject a target that is the source
        // itself or lives inside it.
        let Ok(src) = fs::canonicalize(src) else {
            summary.failed.push(display_name(&src));
            return;
        };
        if target == src || target.starts_with(&src) {
            summary.failed.push(display_name(&src));
            return;
        }
    }
    let name = display_name(src);
    let plain = target.join(&name);
    let dest = unique_dest(&plain);
    let result = if meta.is_dir() {
        copy_dir_recursive(&src, &dest)
    } else {
        fs::copy(src, &dest).map(|_| ())
    };
    match result {
        Ok(()) => {
            // Gatekeeper G1 (PR #121): the clash rename is recorded only
            // once the copy actually succeeded — an item that fails below
            // is rolled back and must not linger in `renamed` alongside
            // `failed`.
            if dest != plain {
                summary.renamed.push((name, display_name(&dest)));
            }
            summary.copied += 1;
        }
        Err(_) => {
            // `dest` was freshly created by this call (unique_dest
            // guarantees it did not exist), so removing the partial
            // output is always safe.
            if meta.is_dir() {
                let _ = fs::remove_dir_all(&dest);
            } else if dest.exists() {
                let _ = fs::remove_file(&dest);
            }
            summary.failed.push(name);
        }
    }
}

/// Recursively copies the directory `src` into `dest` (created here),
/// skipping symlinked entries — file or directory — so a symlink cycle
/// cannot be followed (the `workspace.rs` scan rule).
fn copy_dir_recursive(src: &Path, dest: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dest)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let to = dest.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_recursive(&entry.path(), &to)?;
        } else if file_type.is_file() {
            fs::copy(entry.path(), &to)?;
        }
    }
    Ok(())
}

/// Resolves a name clash: `path` unchanged when it does not exist,
/// otherwise `" (2)"`, `" (3)"`, … before the extension. Dotfiles and
/// extension-less names keep the suffix at the end (`.gitignore` →
/// `.gitignore (2)`, `Makefile` → `Makefile (2)`), matching
/// [`Path::extension`] semantics.
fn unique_dest(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or(Path::new(""));
    let (stem, ext) = split_name(
        &path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    );
    let mut n = 2;
    loop {
        let suffix = ext
            .as_ref()
            .map(|e| format!(" ({n}).{e}"))
            .unwrap_or_else(|| format!(" ({n})"));
        let candidate = parent.join(format!("{stem}{suffix}"));
        if !candidate.exists() {
            return candidate;
        }
        n += 1;
    }
}

/// Splits a file name into `(stem, extension)` the way [`Path`] does:
/// a leading dot is part of the name, so `.gitignore` has no extension
/// and `archive.tar.gz` splits at the last dot.
fn split_name(name: &str) -> (String, Option<String>) {
    match name.rfind('.') {
        Some(i) if i > 0 => (name[..i].to_string(), Some(name[i + 1..].to_string())),
        _ => (name.to_string(), None),
    }
}

/// The display name of a path: the leaf component, falling back to the
/// full path for root-like paths — the `DirNode::display_name` rule.
fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// The shared toast copy for one drop (issue #115): `"3 copied · 1
/// renamed: spec.md → spec (2).md"`, with a failed part appended the
/// same way when items did not copy (`"· 2 failed: a.md, b.txt"`).
pub fn summary_toast(summary: &CopySummary) -> String {
    let mut parts = vec![format!("{} copied", summary.copied)];
    if !summary.renamed.is_empty() {
        let pairs: Vec<String> = summary
            .renamed
            .iter()
            .map(|(from, to)| format!("{from} → {to}"))
            .collect();
        parts.push(format!(
            "{} renamed: {}",
            summary.renamed.len(),
            pairs.join(", ")
        ));
    }
    if !summary.failed.is_empty() {
        parts.push(format!(
            "{} failed: {}",
            summary.failed.len(),
            summary.failed.join(", ")
        ));
    }
    parts.join(" · ")
}

/// Issue #116: why an internal move was blocked — the disk is untouched
/// either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveBlock {
    /// The target directory already holds an item with the same name.
    /// Unlike the copy path, a move never overwrites and never
    /// auto-renames: the clash blocks the move outright.
    Conflict,
    /// The item is a directory and the target *is* that directory or
    /// lives inside it — moving it there would nest the tree in itself.
    SelfOrDescendant,
}

/// Issue #116: the outcome of one internal move.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoveOutcome {
    /// The move succeeded; carries the item's new path.
    Moved(PathBuf),
    /// The item already sits in the target directory (its current
    /// parent) — a silent no-op: no error, no toast, disk untouched.
    Noop,
    /// The move was blocked; the disk is untouched.
    Blocked(MoveBlock),
    /// The rename failed with an I/O error (missing source or target,
    /// permissions); the disk is untouched.
    Failed,
}

/// Moves `source` into the `target` directory (issue #116).
///
/// Per-item semantics:
/// - an item that already sits in `target` — its current parent *is*
///   the target — is a silent [`MoveOutcome::Noop`];
/// - a directory source whose canonical path *is* or *contains* the
///   canonical target is rejected with
///   [`MoveBlock::SelfOrDescendant`] (the same `canonicalize` guard as
///   [`copy_into_target`]);
/// - an existing destination name blocks the move with
///   [`MoveBlock::Conflict`] — no overwrite, no `" (2)"` suffix (the
///   copy path's auto-rename deliberately does not apply here);
/// - otherwise `std::fs::rename` relocates the item and
///   [`MoveOutcome::Moved`] carries the new path.
///
/// The new path is built from the *given* target (not its canonical
/// form) so callers that derive both source and target from the same
/// workspace root keep one textual path form — the open-document remap
/// and the rescan tree compare paths textually. Symlinked entries are
/// not a special case: the explorer scan never lists them, and a
/// rename moves whatever the source path points at. Never panics.
pub fn move_into_target(source: &Path, target: &Path) -> MoveOutcome {
    let Ok(source_meta) = fs::symlink_metadata(source) else {
        return MoveOutcome::Failed;
    };
    // The canonical form feeds the guards below only — the destination is
    // built from the *given* target so [`MoveOutcome::Moved`] keeps the
    // caller's path form: Windows `canonicalize` adds a `\\?\` verbatim
    // prefix and expands 8.3 short names, and the open-document remap
    // and the rescan tree compare paths textually.
    let Ok(canon_target) = fs::canonicalize(target) else {
        return MoveOutcome::Failed;
    };
    // A same-parent drop is a silent no-op (the issue's first rule).
    if let Some(parent) = source.parent()
        && fs::canonicalize(parent).is_ok_and(|p| p == canon_target)
    {
        return MoveOutcome::Noop;
    }
    if source_meta.is_dir() {
        // Self/descendant guard, exactly like the copy path: reject a
        // target that is the source itself or lives inside it.
        let Ok(src) = fs::canonicalize(source) else {
            return MoveOutcome::Failed;
        };
        if canon_target == src || canon_target.starts_with(&src) {
            return MoveOutcome::Blocked(MoveBlock::SelfOrDescendant);
        }
    }
    let name = display_name(source);
    let dest = target.join(&name);
    // A clash blocks the move — `symlink_metadata` so a broken symlink
    // at the destination still counts as "exists".
    if dest.symlink_metadata().is_ok() {
        return MoveOutcome::Blocked(MoveBlock::Conflict);
    }
    match fs::rename(source, &dest) {
        Ok(()) => MoveOutcome::Moved(dest),
        Err(_) => MoveOutcome::Failed,
    }
}

/// Issue #116: the notice toast for a blocked internal move —
/// `"move blocked: a.md already exists"` or
/// `"move blocked: docs contains the target"`.
pub fn move_block_toast(block: &MoveBlock, source: &Path) -> String {
    let name = display_name(source);
    match block {
        MoveBlock::Conflict => format!("move blocked: {name} already exists"),
        MoveBlock::SelfOrDescendant => format!("move blocked: {name} contains the target"),
    }
}

/// Issue #116: the notice toast for a failed internal rename —
/// `"move failed: a.md"`.
pub fn move_failed_toast(source: &Path) -> String {
    format!("move failed: {}", display_name(source))
}

/// Issue #116: the toast for a successful internal move —
/// `"moved a.md into docs"`.
pub fn move_toast(source: &Path, target: &Path) -> String {
    format!(
        "moved {} into {}",
        display_name(source),
        display_name(target)
    )
}

/// Issue #123: the classification of an inline rename's proposed
/// name — pure logic (no disk access), unit-tested below. The
/// sibling-collision check needs the filesystem and lives in the
/// caller; the issue's adopted default (design §5.1) keeps the input
/// open and toasts `"name already exists"` on a collision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenameCheck {
    /// The name is valid and differs from the current one: carries
    /// the trimmed name for the caller to commit.
    Commit(String),
    /// Empty, whitespace-only, or identical to the current name —
    /// the input cancels silently: no rename, no toast.
    Cancel,
    /// Contains a path separator (`/` or `\`) or is `.`/`..` — the
    /// commit is rejected; the input stays open for correction.
    Invalid,
}

/// Issue #124 (review G1): the shared "single normal component"
/// rejection rule — `.`/`..` or any `/`/`\` anywhere in the name.
/// Both separators are rejected on every platform so a resolved name
/// can never hit [`std::path::Path::join`]'s replace/escape cases (an
/// absolute path replaces the base entirely, `..` traverses upward),
/// where `create_dir` would silently succeed outside the target
/// folder. Shared by [`check_rename_name`] and
/// [`resolve_new_folder_name`] so the rule cannot diverge. The caller
/// must pass an already-trimmed name.
fn is_not_single_component(trimmed: &str) -> bool {
    trimmed == "." || trimmed == ".." || trimmed.contains('/') || trimmed.contains('\\')
}

/// Issue #123: classify `proposed` against the name of the item being
/// renamed (`current_name`, its current file name). Trims first; a
/// name without separators that differs from the current one commits.
pub fn check_rename_name(current_name: &str, proposed: &str) -> RenameCheck {
    let trimmed = proposed.trim();
    if trimmed.is_empty() {
        return RenameCheck::Cancel;
    }
    if trimmed == current_name {
        return RenameCheck::Cancel;
    }
    if is_not_single_component(trimmed) {
        return RenameCheck::Invalid;
    }
    RenameCheck::Commit(trimmed.to_string())
}

/// Issue #123: rename `path` (a file or folder) to `new_name` inside
/// its parent and return the new path. The caller has already passed
/// [`check_rename_name`] and checked the sibling collision; an
/// `Err` here (permissions, a vanished source) leaves the disk
/// untouched. The destination is built from the *given* path — the
/// same caller-form rule [`move_into_target`] documents, so the
/// open-document remap and the rescan tree keep one textual path
/// form on every platform.
pub fn rename_in_parent(path: &Path, new_name: &str) -> std::io::Result<PathBuf> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{} has no parent directory", path.display()),
        )
    })?;
    let dest = parent.join(new_name);
    fs::rename(path, &dest)?;
    Ok(dest)
}

/// Issue #125: the recursive file count for the folder-delete confirm
/// modal (design §5.3, decision #4) — every non-hidden *file* at any
/// depth inside `dir`. The rules mirror the explorer scan
/// (`workspace.rs::fill_dir`): symlinks are skipped (the scan skips
/// them too, so they never render a row), hidden entries (dot-prefixed
/// files and directories) stay out, and subdirectories are walked but
/// not counted themselves — the modal copy counts *files*. An
/// unreadable or missing directory contributes zero instead of
/// failing the count: the modal is informational, and a folder that
/// vanished between the menu click and the confirm simply reports 0.
pub fn count_files_recursive(dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut count = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        let hidden = path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with('.'));
        if hidden {
            continue;
        }
        if file_type.is_dir() {
            count += count_files_recursive(&path);
        } else if file_type.is_file() {
            count += 1;
        }
    }
    count
}

/// Issue #124: the default name the inline new-folder input suggests
/// (design §5.2, decision #3) — empty or whitespace-only input
/// commits this name instead of cancelling (unlike New File, where an
/// empty input cancels).
pub const NEW_FOLDER_DEFAULT_NAME: &str = "untitled folder";

/// Issue #124: resolve the inline new-folder input's text to a folder
/// name that does not clash with a sibling. Pure and unit-tested
/// (`fs_ops::tests`): trims first; empty or whitespace-only input
/// defaults to [`NEW_FOLDER_DEFAULT_NAME`]; when a sibling already
/// holds the resolved name, a numeric suffix with a space is appended
/// until the name is free (`untitled folder 2`, `<name> 3`, …).
/// `existing` carries the sibling names as the caller read them from
/// the directory — files and folders alike, because a file named
/// `docs` blocks creating a folder `docs` beside it.
///
/// Issue #124 (review G1): a name that is not a single normal
/// component — `.`/`..` or containing `/`/`\` (the
/// [`is_not_single_component`] rejection rule, shared with
/// [`check_rename_name`]) — also falls back to the default name. The
/// caller builds the destination with `folder.join(&name)`, where an
/// absolute path replaces `folder` entirely and `..` traverses out of
/// it, so a separator-bearing name would let `create_dir` succeed
/// outside the target folder; the resolved name never carries a
/// separator.
pub fn resolve_new_folder_name(raw: &str, existing: &[String]) -> String {
    let trimmed = raw.trim();
    let base = if trimmed.is_empty() || is_not_single_component(trimmed) {
        NEW_FOLDER_DEFAULT_NAME.to_string()
    } else {
        trimmed.to_string()
    };
    if !existing.iter().any(|name| name == &base) {
        return base;
    }
    let mut suffix = 2u32;
    loop {
        let candidate = format!("{base} {suffix}");
        if !existing.iter().any(|name| name == &candidate) {
            return candidate;
        }
        suffix += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Per-test temp root under the OS temp dir (the `workspace.rs`
    /// pattern: unique tag + pid, cleaned before and after).
    fn temp_root(tag: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("slate-md-fsops-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn touch(path: &Path, text: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, text).unwrap();
    }

    /// Recursive copy: nested files and directories land with their
    /// contents intact; symlinks inside never do.
    #[test]
    fn recursive_copy_carries_nested_trees() {
        let root = temp_root("recursive");
        let src = root.join("src");
        touch(&src.join("a.md"), "# a\n");
        touch(&src.join("sub/deep/b.txt"), "b\n");
        let target = root.join("target");
        fs::create_dir_all(&target).unwrap();

        let summary = copy_into_target(&target, &[src.clone()]);

        assert_eq!(summary.copied, 1);
        assert!(summary.renamed.is_empty());
        assert!(summary.failed.is_empty());
        assert_eq!(
            fs::read_to_string(target.join("src/a.md")).unwrap(),
            "# a\n"
        );
        assert_eq!(
            fs::read_to_string(target.join("src/sub/deep/b.txt")).unwrap(),
            "b\n"
        );
        // The source is untouched — this is a copy, not a move.
        assert!(src.join("a.md").exists());
        let _ = fs::remove_dir_all(&root);
    }

    /// Name clashes auto-rename with `" (2)"`/`" (3)"` suffixes before
    /// the extension — files and folders — and never overwrite.
    #[test]
    fn name_clashes_get_numeric_suffixes() {
        let root = temp_root("rename");
        let target = root.join("target");
        fs::create_dir_all(&target).unwrap();
        touch(&target.join("spec.md"), "original\n");
        fs::create_dir_all(target.join("assets")).unwrap();
        touch(&target.join("assets/keep.txt"), "keep\n");

        let src = root.join("src");
        touch(&src.join("spec.md"), "dropped\n");
        fs::create_dir_all(src.join("assets/nested")).unwrap();
        touch(&src.join("assets/nested/x.md"), "x\n");

        // Two top-level drops: the clashing file and the clashing folder.
        let summary = copy_into_target(&target, &[src.join("spec.md"), src.join("assets")]);

        assert_eq!(summary.copied, 2);
        assert_eq!(
            summary.renamed,
            vec![
                ("spec.md".to_string(), "spec (2).md".to_string()),
                ("assets".to_string(), "assets (2)".to_string()),
            ]
        );
        // The original content survives; the dropped copies landed aside.
        assert_eq!(
            fs::read_to_string(target.join("spec.md")).unwrap(),
            "original\n"
        );
        assert_eq!(
            fs::read_to_string(target.join("spec (2).md")).unwrap(),
            "dropped\n"
        );
        assert_eq!(
            fs::read_to_string(target.join("assets (2)/nested/x.md")).unwrap(),
            "x\n"
        );

        // A third clash continues the sequence.
        let src2 = root.join("src2");
        touch(&src2.join("spec.md"), "again\n");
        let summary2 = copy_into_target(&target, &[src2.join("spec.md")]);
        assert_eq!(
            summary2.renamed[0],
            ("spec.md".to_string(), "spec (3).md".to_string())
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// Extension-less and dotfile names keep the suffix at the end.
    #[test]
    fn suffix_goes_at_the_end_for_extension_less_names() {
        let root = temp_root("suffix");
        let target = root.join("target");
        fs::create_dir_all(&target).unwrap();
        touch(&target.join("Makefile"), "all:\n");
        touch(&target.join(".gitignore"), "x\n");

        let src = root.join("src");
        touch(&src.join("Makefile"), "new:\n");
        touch(&src.join(".gitignore"), "y\n");

        // Both names clash at the top level; the suffix goes last.
        let summary = copy_into_target(&target, &[src.join("Makefile"), src.join(".gitignore")]);

        assert_eq!(summary.copied, 2);
        assert_eq!(
            summary.renamed,
            vec![
                ("Makefile".to_string(), "Makefile (2)".to_string()),
                (".gitignore".to_string(), ".gitignore (2)".to_string()),
            ]
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// The self/descendant guard: a directory dropped into itself or any
    /// of its descendants is rejected — the source tree stays intact and
    /// nothing new is created inside it.
    #[test]
    fn self_and_descendant_copies_are_rejected() {
        let root = temp_root("guard");
        let src = root.join("src");
        touch(&src.join("a.md"), "# a\n");
        touch(&src.join("sub/b.md"), "# b\n");

        // target == src
        let summary = copy_into_target(&src, &[src.clone()]);
        assert_eq!(summary.copied, 0);
        assert_eq!(summary.failed, vec!["src".to_string()]);
        // target is a descendant of src
        let summary = copy_into_target(&src.join("sub"), &[src.clone()]);
        assert_eq!(summary.copied, 0);
        assert_eq!(summary.failed, vec!["src".to_string()]);
        // The source tree gained nothing.
        assert_eq!(fs::read_dir(&src).unwrap().count(), 2);
        assert!(!src.join("sub/sub").exists());

        // Copying a *sub*directory into its parent is fine — no cycle.
        let summary = copy_into_target(&root, &[src.join("sub")]);
        assert_eq!(summary.copied, 1);
        assert!(root.join("sub").join("b.md").exists());
        let _ = fs::remove_dir_all(&root);
    }

    /// Symlinks are skipped: a linked cycle in the source is not
    /// followed, and a top-level symlink source is skipped silently.
    #[cfg(unix)]
    #[test]
    fn symlinks_are_skipped() {
        let root = temp_root("symlink");
        let src = root.join("src");
        touch(&src.join("a.md"), "# a\n");
        // A cycle: src/loop -> src itself.
        std::os::unix::fs::symlink(&src, src.join("loop")).unwrap();
        // A symlinked file.
        std::os::unix::fs::symlink(src.join("a.md"), src.join("link.md")).unwrap();
        let target = root.join("target");
        fs::create_dir_all(&target).unwrap();

        let summary = copy_into_target(&target, &[src.clone()]);

        assert_eq!(summary.copied, 1);
        assert!(target.join("src/a.md").exists());
        assert!(!target.join("src/loop").exists(), "symlink not copied");
        assert!(!target.join("src/link.md").exists(), "symlink not copied");

        // A top-level symlink source is skipped: neither copied nor failed.
        let loose = root.join("loose.md");
        touch(&loose, "# loose\n");
        let link = root.join("link-to-loose.md");
        std::os::unix::fs::symlink(&loose, &link).unwrap();
        let summary = copy_into_target(&target, &[link]);
        assert_eq!(summary.copied, 0);
        assert!(summary.failed.is_empty());
        assert!(summary.renamed.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    /// One failing item does not abort the drop: the missing source is
    /// recorded as failed and the remaining items still copy.
    #[test]
    fn failed_items_do_not_abort_the_rest() {
        let root = temp_root("continue");
        let target = root.join("target");
        fs::create_dir_all(&target).unwrap();

        let good = root.join("good.md");
        touch(&good, "# good\n");
        let missing = root.join("missing.md"); // never created
        let good2 = root.join("good2");
        fs::create_dir_all(&good2).unwrap();
        touch(&good2.join("x.md"), "x\n");

        let summary = copy_into_target(&target, &[good, missing, good2]);

        assert_eq!(summary.copied, 2);
        assert_eq!(summary.failed, vec!["missing.md".to_string()]);
        assert!(target.join("good.md").exists());
        assert!(target.join("good2/x.md").exists());
        assert!(!target.join("missing.md").exists());
        let _ = fs::remove_dir_all(&root);
    }

    /// A vanished target fails the whole drop with every source listed.
    #[test]
    fn vanished_target_fails_every_source() {
        let root = temp_root("vanished");
        let gone = root.join("gone");
        fs::create_dir_all(&root).unwrap();
        let a = root.join("a.md");
        let b = root.join("b.md");
        touch(&a, "a\n");
        touch(&b, "b\n");

        let summary = copy_into_target(&gone, &[a, b]);

        assert_eq!(summary.copied, 0);
        assert_eq!(summary.failed, vec!["a.md".to_string(), "b.md".to_string()]);
        let _ = fs::remove_dir_all(&root);
    }

    /// Gatekeeper G1 (PR #121): a clashing item whose copy fails is
    /// rolled back — the `" (2)"` rename must not linger in `renamed`
    /// next to `failed`. The chmod-000 source makes `fs::copy` fail with
    /// EACCES after `unique_dest` picked the suffixed name (unix only;
    /// a root test run would bypass the permission bits).
    #[cfg(unix)]
    #[test]
    fn a_failed_clashing_copy_is_not_recorded_as_renamed() {
        use std::os::unix::fs::PermissionsExt;

        let root = temp_root("rollback");
        let target = root.join("target");
        fs::create_dir_all(&target).unwrap();
        // The clash: `spec.md` exists, so the drop targets `spec (2).md`.
        touch(&target.join("spec.md"), "original\n");

        let src = root.join("src");
        let unreadable = src.join("spec.md");
        touch(&unreadable, "dropped\n");
        let mut perms = fs::metadata(&unreadable).unwrap().permissions();
        perms.set_mode(0o000);
        fs::set_permissions(&unreadable, perms).unwrap();

        let summary = copy_into_target(&target, &[unreadable.clone()]);

        assert_eq!(summary.copied, 0);
        assert!(
            summary.renamed.is_empty(),
            "the rolled-back clash must not linger in `renamed`: {:?}",
            summary.renamed
        );
        assert_eq!(summary.failed, vec!["spec.md".to_string()]);
        // The failed copy leaves nothing behind and the original survives.
        assert!(!target.join("spec (2).md").exists());
        assert_eq!(
            fs::read_to_string(target.join("spec.md")).unwrap(),
            "original\n"
        );

        // Restore the mode so cleanup walks the tree anywhere.
        let mut perms = fs::metadata(&unreadable).unwrap().permissions();
        perms.set_mode(0o644);
        fs::set_permissions(&unreadable, perms).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    /// The toast copy: copied count, the renamed pairs, and the failed
    /// names, joined with `" · "`.
    #[test]
    fn toast_copy_matches_the_issue_example() {
        let mut summary = CopySummary {
            copied: 3,
            renamed: vec![("spec.md".to_string(), "spec (2).md".to_string())],
            failed: Vec::new(),
        };
        assert_eq!(
            summary_toast(&summary),
            "3 copied · 1 renamed: spec.md → spec (2).md"
        );
        summary.failed = vec!["b.txt".to_string()];
        assert_eq!(
            summary_toast(&summary),
            "3 copied · 1 renamed: spec.md → spec (2).md · 1 failed: b.txt"
        );
        assert_eq!(summary_toast(&CopySummary::default()), "0 copied");
    }

    /// Issue #116: a file move relocates the item — the old path is
    /// gone and the new one carries the content (a move, never a copy).
    #[test]
    fn internal_move_relocates_a_file() {
        let root = temp_root("move-file");
        let src = root.join("src");
        fs::create_dir_all(&src).unwrap();
        touch(&src.join("a.md"), "# a\n");
        let target = root.join("target");
        fs::create_dir_all(&target).unwrap();

        let outcome = move_into_target(&src.join("a.md"), &target);

        assert_eq!(outcome, MoveOutcome::Moved(target.join("a.md")));
        assert!(!src.join("a.md").exists(), "the source is gone");
        assert_eq!(fs::read_to_string(target.join("a.md")).unwrap(), "# a\n");
        let _ = fs::remove_dir_all(&root);
    }

    /// Issue #116: a folder move carries the whole subtree.
    #[test]
    fn internal_move_relocates_a_folder_with_contents() {
        let root = temp_root("move-dir");
        let src = root.join("src");
        touch(&src.join("docs/nested/deep.md"), "# deep\n");
        let archive = root.join("archive");
        fs::create_dir_all(&archive).unwrap();

        let outcome = move_into_target(&src.join("docs"), &archive);

        assert_eq!(outcome, MoveOutcome::Moved(archive.join("docs")));
        assert!(!src.join("docs").exists());
        assert_eq!(
            fs::read_to_string(archive.join("docs/nested/deep.md")).unwrap(),
            "# deep\n"
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// Issue #116 (acceptance 2): dropping an item onto its own parent
    /// folder is a silent no-op — disk untouched, no error.
    #[test]
    fn moving_into_the_same_parent_is_a_silent_noop() {
        let root = temp_root("move-noop");
        touch(&root.join("a.md"), "# a\n");
        touch(&root.join("docs/keep.md"), "# keep\n");

        assert_eq!(
            move_into_target(&root.join("a.md"), &root),
            MoveOutcome::Noop
        );
        assert_eq!(
            move_into_target(&root.join("docs"), &root),
            MoveOutcome::Noop
        );
        assert!(root.join("a.md").exists());
        assert!(root.join("docs/keep.md").exists());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
        let _ = fs::remove_dir_all(&root);
    }

    /// Issue #116 (acceptance 3): a name clash at the destination
    /// blocks the move — no overwrite, no auto-rename; both items keep
    /// their place and content.
    #[test]
    fn a_name_clash_blocks_the_move() {
        let root = temp_root("move-clash");
        let src = root.join("src");
        touch(&src.join("a.md"), "moved\n");
        let target = root.join("target");
        fs::create_dir_all(&target).unwrap();
        touch(&target.join("a.md"), "original\n");
        fs::create_dir_all(target.join("assets")).unwrap();
        fs::create_dir_all(src.join("assets/nested")).unwrap();
        touch(&src.join("assets/nested/x.md"), "x\n");

        // The clashing file blocks.
        assert_eq!(
            move_into_target(&src.join("a.md"), &target),
            MoveOutcome::Blocked(MoveBlock::Conflict)
        );
        assert_eq!(
            fs::read_to_string(target.join("a.md")).unwrap(),
            "original\n"
        );
        // The clashing folder blocks too — and unlike the copy path no
        // `" (2)"` suffix appears.
        assert_eq!(
            move_into_target(&src.join("assets"), &target),
            MoveOutcome::Blocked(MoveBlock::Conflict)
        );
        assert!(!target.join("assets (2)").exists(), "no auto-rename");
        assert!(src.join("assets/nested/x.md").exists(), "source untouched");
        let _ = fs::remove_dir_all(&root);
    }

    /// Issue #116 (acceptance 4): moving a directory into itself or any
    /// of its descendants is blocked; the tree stays intact.
    #[test]
    fn self_and_descendant_moves_are_blocked() {
        let root = temp_root("move-guard");
        touch(&root.join("docs/sub/b.md"), "# b\n");
        touch(&root.join("docs/a.md"), "# a\n");

        // target == source
        assert_eq!(
            move_into_target(&root.join("docs"), &root.join("docs")),
            MoveOutcome::Blocked(MoveBlock::SelfOrDescendant)
        );
        // target is a descendant of the source
        assert_eq!(
            move_into_target(&root.join("docs"), &root.join("docs/sub")),
            MoveOutcome::Blocked(MoveBlock::SelfOrDescendant)
        );
        // The tree gained nothing.
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        assert_eq!(fs::read_dir(root.join("docs")).unwrap().count(), 2);

        // Moving a subdirectory up into its parent is a no-op, not a
        // block — no cycle is involved.
        assert_eq!(
            move_into_target(&root.join("docs/sub"), &root.join("docs")),
            MoveOutcome::Noop
        );
        let _ = fs::remove_dir_all(&root);
    }

    /// Issue #116: a missing source or target fails the move without
    /// panicking, and the disk stays as it was.
    #[test]
    fn missing_source_or_target_fails_the_move() {
        let root = temp_root("move-failed");
        touch(&root.join("a.md"), "# a\n");
        let gone = root.join("gone");
        fs::create_dir_all(&root).unwrap();

        assert_eq!(
            move_into_target(&root.join("missing.md"), &root),
            MoveOutcome::Failed
        );
        assert_eq!(
            move_into_target(&root.join("a.md"), &gone),
            MoveOutcome::Failed
        );
        assert!(root.join("a.md").exists());
        let _ = fs::remove_dir_all(&root);
    }

    /// Issue #116: the move toast copy — success, both block kinds, and
    /// the rename failure.
    #[test]
    fn move_toast_copy() {
        assert_eq!(
            move_toast(Path::new("/w/a.md"), Path::new("/w/docs")),
            "moved a.md into docs"
        );
        assert_eq!(
            move_block_toast(&MoveBlock::Conflict, Path::new("/w/a.md")),
            "move blocked: a.md already exists"
        );
        assert_eq!(
            move_block_toast(&MoveBlock::SelfOrDescendant, Path::new("/w/docs")),
            "move blocked: docs contains the target"
        );
        assert_eq!(move_failed_toast(Path::new("/w/a.md")), "move failed: a.md");
    }

    /// Issue #123: name classification — a valid, changed name commits
    /// (trimmed); empty/whitespace/unchanged cancels silently; path
    /// separators and `.`/`..` are invalid.
    #[test]
    fn rename_name_classification() {
        assert_eq!(
            check_rename_name("a.md", "b.md"),
            RenameCheck::Commit("b.md".to_string())
        );
        assert_eq!(
            check_rename_name("a.md", "  spaced.md  "),
            RenameCheck::Commit("spaced.md".to_string())
        );
        assert_eq!(check_rename_name("a.md", ""), RenameCheck::Cancel);
        assert_eq!(check_rename_name("a.md", "   \t "), RenameCheck::Cancel);
        assert_eq!(check_rename_name("a.md", "a.md"), RenameCheck::Cancel);
        assert_eq!(check_rename_name("docs", "sub/x.md"), RenameCheck::Invalid);
        assert_eq!(check_rename_name("docs", "sub\\x"), RenameCheck::Invalid);
        assert_eq!(check_rename_name("a.md", "."), RenameCheck::Invalid);
        assert_eq!(check_rename_name("a.md", ".."), RenameCheck::Invalid);
        // A separator inside an otherwise valid name is still invalid.
        assert_eq!(
            check_rename_name("a.md", "notes/todo.md"),
            RenameCheck::Invalid
        );
    }

    /// Issue #123: `rename_in_parent` relocates the item and returns
    /// the new path in the caller's given form (no canonicalization —
    /// the #122 Windows path-form rule); a folder rename carries its
    /// whole subtree; a parentless path errors without touching disk.
    #[test]
    fn rename_in_parent_moves_files_and_folders() {
        // A unique tag: `temp_root` keys on tag+pid only, and tests run
        // in parallel threads of one process, so a duplicated tag lets
        // one test's setup/cleanup wipe the other's tree mid-flight
        // (the Windows CI failure on PR #136: `name_clashes_get_numeric_suffixes`
        // saw `copied == 1` because this test's `remove_dir_all` landed
        // between its two copies).
        let root = temp_root("rename-parent");
        touch(&root.join("docs/a.md"), "# a\n");
        touch(&root.join("docs/sub/deep.md"), "# deep\n");

        let new_path = rename_in_parent(&root.join("docs/a.md"), "b.md").unwrap();
        assert_eq!(new_path, root.join("docs/b.md"));
        assert!(!root.join("docs/a.md").exists());
        assert_eq!(fs::read_to_string(&new_path).unwrap(), "# a\n");

        // A folder rename moves the whole subtree; the returned path
        // keeps the given (non-canonical) form.
        let dir_new = rename_in_parent(&root.join("docs"), "docx").unwrap();
        assert_eq!(dir_new, root.join("docx"));
        assert!(!root.join("docs").exists());
        assert_eq!(
            fs::read_to_string(dir_new.join("sub/deep.md")).unwrap(),
            "# deep\n"
        );

        // A bare file name has no parent to rename into.
        let err = rename_in_parent(Path::new("lonely.md"), "x.md").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    }

    /// The folder-delete count (issue #125): every visible file at any
    /// depth counts; hidden entries, symlinks, and the directories
    /// themselves do not; a missing directory reports zero.
    #[test]
    fn count_files_recursive_counts_visible_files_only() {
        let root = temp_root("count");
        let docs = root.join("docs");
        touch(&docs.join("a.md"), "# a\n");
        touch(&docs.join("sub/b.txt"), "b\n");
        touch(&docs.join("sub/deep/c.md"), "# c\n");
        touch(&docs.join(".hidden.md"), "h\n");
        touch(&docs.join("sub/.also-hidden"), "h\n");
        touch(&docs.join(".hiddendir/inside.md"), "h\n");
        // A symlink never counts (the scan skips it). Creation may
        // fail on a Windows runner without developer mode — the
        // assertion holds either way.
        #[cfg(unix)]
        let _ = std::os::unix::fs::symlink(docs.join("a.md"), docs.join("link.md"));
        #[cfg(windows)]
        let _ = std::os::windows::fs::symlink_file(docs.join("a.md"), docs.join("link.md"));

        assert_eq!(count_files_recursive(&docs), 3);
        assert_eq!(count_files_recursive(&docs.join("sub")), 2);
        assert_eq!(count_files_recursive(&root.join("missing")), 0);
    }

    /// Issue #124: empty/whitespace input defaults to `untitled
    /// folder`; a free typed name passes through trimmed; a sibling
    /// collision appends " 2"-style suffixes until the name is free.
    #[test]
    fn new_folder_name_resolution_and_dedup() {
        let none: Vec<String> = Vec::new();
        assert_eq!(resolve_new_folder_name("", &none), "untitled folder");
        assert_eq!(resolve_new_folder_name("   \t ", &none), "untitled folder");
        assert_eq!(resolve_new_folder_name("  docs  ", &none), "docs");

        // The default name itself clashes: suffix from 2.
        let default_taken = vec!["untitled folder".to_string()];
        assert_eq!(
            resolve_new_folder_name("", &default_taken),
            "untitled folder 2"
        );

        // A typed name clashes: "<name> 2", and further clashes walk
        // the suffix series until a free name appears.
        let docs = vec!["docs".to_string()];
        assert_eq!(resolve_new_folder_name("docs", &docs), "docs 2");
        let docs_two = vec!["docs".to_string(), "docs 2".to_string()];
        assert_eq!(resolve_new_folder_name("docs", &docs_two), "docs 3");

        // Only a suffixed sibling exists: the base name is free.
        let only_suffixed = vec!["docs 2".to_string()];
        assert_eq!(resolve_new_folder_name("docs", &only_suffixed), "docs");

        // Files and folders share one sibling namespace — a file
        // named "docs" blocks the folder name just the same.
        let file_named_docs = vec!["docs".to_string()];
        assert_eq!(resolve_new_folder_name("docs", &file_named_docs), "docs 2");
    }

    /// Issue #124 (review G1): a typed name that is not a single
    /// normal component — `.`/`..` or containing `/`/`\` — falls back
    /// to the default name (deduplicated), so `folder.join` can never
    /// replace or escape the target folder: an absolute path replaces
    /// the base entirely and `..` traverses upward, where
    /// `create_dir` would silently succeed *outside* the folder.
    #[test]
    fn new_folder_name_rejects_non_single_components() {
        let none: Vec<String> = Vec::new();
        // The default name is free: plain fallback.
        assert_eq!(
            resolve_new_folder_name("sub/docs", &none),
            "untitled folder"
        );
        assert_eq!(
            resolve_new_folder_name("/tmp/escaped", &none),
            "untitled folder"
        );
        assert_eq!(resolve_new_folder_name("..", &none), "untitled folder");
        assert_eq!(resolve_new_folder_name(".", &none), "untitled folder");
        assert_eq!(resolve_new_folder_name("a\\b", &none), "untitled folder");
        // Whitespace around a separator is trimmed first, still rejected.
        assert_eq!(resolve_new_folder_name("  /x  ", &none), "untitled folder");
        // The default name is taken: the fallback joins the dedup series.
        let default_taken = vec!["untitled folder".to_string()];
        assert_eq!(
            resolve_new_folder_name("../escaped", &default_taken),
            "untitled folder 2"
        );
        // Whatever the input, the resolved name never carries a
        // separator — the join invariant the caller relies on.
        for raw in ["a/b", "a\\b", "..", ".", "/abs/path", "x/"] {
            let resolved = resolve_new_folder_name(raw, &default_taken);
            assert!(
                !resolved.contains('/') && !resolved.contains('\\'),
                "resolved {resolved:?} must be a single component"
            );
        }
        // Valid single components are untouched (regression guard).
        assert_eq!(resolve_new_folder_name("  docs  ", &none), "docs");
    }
}
