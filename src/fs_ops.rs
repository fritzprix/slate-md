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
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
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
mod tests;
