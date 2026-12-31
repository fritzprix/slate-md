//! Unit tests for the pure filesystem helpers (copy/move/rename/count),
//! moved verbatim from the `fs_ops` module root (issue #230, move-only
//! split; the body was the `#[cfg(test)] mod tests` block, dedented by
//! one indent level to sit at module top level).

use super::*;

/// Per-test temp root under the OS temp dir (the `workspace.rs`
/// pattern: unique tag + pid, cleaned before and after).
fn temp_root(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("slate-md-fsops-{tag}-{}", std::process::id()));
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
