//! The `theme_manage` unit tests, moved verbatim from the module root
//! (issue #226); gated by `#[cfg(test)] mod tests;` at the facade.
use super::*;

/// Unique scratch dir under the OS temp (theme_state.rs test pattern).
fn tmp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir()
        .join("slate-md-theme-manage-tests")
        .join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Minimal valid theme file in the design §3.1 shape: top-level
/// `schema`/`id`/`name`, one `[light]` variant with a partial preview
/// block. A leading comment pins the verbatim-copy behaviour.
fn theme_toml(id: &str) -> String {
    format!(
        "# {id} fixture theme\nschema = 1\nid = \"{id}\"\nname = \"Theme {id}\"\n\n[light]\n\n[light.preview]\nbg = \"#ffffff\"\nink = \"#1f2937\"\n"
    )
}

/// Write a fixture source file in its own scratch dir; returns the dir
/// and the source path.
fn write_source(name: &str, id: &str) -> (PathBuf, PathBuf) {
    let dir = tmp_dir(name);
    let source = dir.join(format!("{id}{THEME_FILE_SUFFIX}"));
    fs::write(&source, theme_toml(id)).unwrap();
    (dir, source)
}

#[test]
fn import_copies_verbatim_without_collision() {
    let root = tmp_dir("import-verbatim");
    let dir = root.join("themes");
    let (_, source) = write_source("import-verbatim-src", "nord");
    let original = fs::read_to_string(&source).unwrap();

    let imported = import(&dir, &source).unwrap();
    assert!(!imported.renamed);
    assert_eq!(imported.theme.id, "nord");
    // The copy preserves the source bytes verbatim (comments included).
    assert_eq!(
        fs::read_to_string(theme_file_path(&dir, "nord")).unwrap(),
        original
    );
    // The source is left untouched (import is a copy, never a move).
    assert_eq!(fs::read_to_string(&source).unwrap(), original);
}

#[test]
fn import_suffixes_colliding_ids() {
    let root = tmp_dir("import-collision");
    let dir = root.join("themes");
    for attempt in 0..3 {
        let (_, source) = write_source(&format!("import-collision-src{attempt}"), "nord");
        let imported = import(&dir, &source).unwrap();
        let expected = match attempt {
            0 => "nord".to_string(),
            n => format!("nord-{}", n + 1),
        };
        assert_eq!(imported.theme.id, expected);
        assert_eq!(imported.renamed, attempt > 0);
        let file = theme_file_path(&dir, &expected);
        assert!(file.is_file(), "missing {file:?}");
        // The written file re-parses with the suffixed id.
        let reloaded = Theme::from_toml(&fs::read_to_string(file).unwrap()).unwrap();
        assert_eq!(reloaded.id, expected);
    }
}

#[test]
fn import_rejects_invalid_theme() {
    let root = tmp_dir("import-invalid");
    let dir = root.join("themes");
    let src = tmp_dir("import-invalid-src");
    let source = src.join("broken.slate-theme.toml");
    // Unknown key: caught by scan_unknown_keys (issue #79).
    fs::write(
        &source,
        "schema = 1\nid = \"broken\"\nname = \"B\"\nbogus = 1\n\n[light]\n",
    )
    .unwrap();

    let err = import(&dir, &source).unwrap_err();
    match err {
        ManageError::Invalid(errors) => {
            assert!(errors.iter().any(|e| e.contains("bogus")), "{errors:?}");
        }
        other => panic!("expected Invalid, got {other:?}"),
    }
    // Nothing was written: the themes dir was never created.
    assert!(!dir.exists());
}

#[test]
fn import_rejects_path_separator_id() {
    let root = tmp_dir("import-unsafe-id");
    let dir = root.join("themes");
    let src = tmp_dir("import-unsafe-id-src");
    let source = src.join("evil.slate-theme.toml");
    // The id passes Theme validation (non-empty) but must not escape
    // the themes dir.
    fs::write(
        &source,
        "schema = 1\nid = \"a/b\"\nname = \"Evil\"\n\n[light]\n",
    )
    .unwrap();

    let err = import(&dir, &source).unwrap_err();
    assert!(matches!(err, ManageError::Invalid(_)), "{err:?}");
    assert!(!dir.exists());
}

#[test]
fn duplicate_builtin_writes_editable_copy() {
    let dir = tmp_dir("duplicate-builtin").join("themes");
    let theme = duplicate_builtin(&dir, VariantKind::Light).unwrap();
    assert_eq!(theme.id, "builtin-light");
    let path = theme_file_path(&dir, "builtin-light");
    assert!(path.is_file());
    // The copy round-trips through the parser and validates; the
    // absent dark variant is omitted, not serialized as null.
    let reloaded = Theme::from_toml(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(reloaded.id, "builtin-light");
    assert_eq!(reloaded.name, "Built-in Light");
    assert!(reloaded.light.is_some());
    assert!(reloaded.dark.is_none());
}

#[test]
fn duplicate_builtin_second_gets_suffix() {
    let dir = tmp_dir("duplicate-builtin-2").join("themes");
    let first = duplicate_builtin(&dir, VariantKind::Dark).unwrap();
    let second = duplicate_builtin(&dir, VariantKind::Dark).unwrap();
    assert_eq!(first.id, "builtin-dark");
    assert_eq!(second.id, "builtin-dark-2");
    assert!(theme_file_path(&dir, "builtin-dark").is_file());
    assert!(theme_file_path(&dir, "builtin-dark-2").is_file());
}

#[test]
fn export_copies_theme_file() {
    let root = tmp_dir("export");
    let dir = root.join("themes");
    let (_, source) = write_source("export-src", "nord");
    import(&dir, &source).unwrap();

    let dest = root.join("nord-backup.toml");
    export(&dir, "nord", &dest).unwrap();
    assert_eq!(
        fs::read_to_string(&dest).unwrap(),
        fs::read_to_string(&source).unwrap()
    );

    match export(&dir, "ghost", &dest) {
        Err(ManageError::Missing(id)) => assert_eq!(id, "ghost"),
        other => panic!("expected Missing, got {other:?}"),
    }
}

#[test]
fn export_and_delete_reject_unsafe_ids() {
    let dir = tmp_dir("unsafe-ids").join("themes");
    assert!(matches!(
        export(&dir, "../evil", &PathBuf::from("x")),
        Err(ManageError::Invalid(_))
    ));
    assert!(matches!(delete(&dir, "a/b"), Err(ManageError::Invalid(_))));
    assert!(matches!(
        delete(&dir, "ghost"),
        Err(ManageError::Missing(_))
    ));
}

#[test]
fn delete_removes_user_theme() {
    let root = tmp_dir("delete");
    let dir = root.join("themes");
    let (_, source) = write_source("delete-src", "nord");
    import(&dir, &source).unwrap();

    delete(&dir, "nord").unwrap();
    assert!(!theme_file_path(&dir, "nord").exists());
    assert!(matches!(delete(&dir, "nord"), Err(ManageError::Missing(_))));
    // The original source file is untouched.
    assert!(source.is_file());
}

#[test]
fn rescan_reports_valid_and_invalid() {
    let dir = tmp_dir("rescan").join("themes");
    fs::create_dir_all(&dir).unwrap();
    for id in ["zebra", "nord"] {
        fs::write(theme_file_path(&dir, id), theme_toml(id)).unwrap();
    }
    fs::write(dir.join("broken.slate-theme.toml"), "this is not toml [[[").unwrap();
    // Non-theme files are ignored.
    fs::write(dir.join("notes.txt"), "ignore me").unwrap();
    fs::write(dir.join("plain.toml"), "ignore me too").unwrap();

    let out = rescan(&dir);
    // Valid themes come back sorted by file name.
    let ids: Vec<&str> = out.themes.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, ["nord", "zebra"]);
    assert_eq!(out.invalid.len(), 1);
    assert_eq!(out.invalid[0].path, dir.join("broken.slate-theme.toml"));
    assert!(!out.invalid[0].errors.is_empty());
}

#[test]
fn rescan_missing_dir_is_empty() {
    let dir = tmp_dir("rescan-missing").join("does-not-exist");
    let out = rescan(&dir);
    assert!(out.themes.is_empty());
    assert!(out.invalid.is_empty());
}

#[test]
fn unique_id_walks_suffixes() {
    let dir = tmp_dir("unique-id").join("themes");
    fs::create_dir_all(&dir).unwrap();
    assert_eq!(unique_id(&dir, "nord"), "nord");
    fs::write(theme_file_path(&dir, "nord"), "").unwrap();
    assert_eq!(unique_id(&dir, "nord"), "nord-2");
    fs::write(theme_file_path(&dir, "nord-2"), "").unwrap();
    assert_eq!(unique_id(&dir, "nord"), "nord-3");
}

#[test]
fn themes_dir_lives_under_config_dir() {
    // Shape-only assertion; skipped when the config dir does not
    // resolve (CI without a home dir).
    if let Some(dir) = themes_dir() {
        assert!(dir.ends_with("themes"));
    }
}

#[test]
fn restore_selected_theme_resolves_the_stored_id() {
    // Issue #91 startup rules: a valid file resolves; a built-in id,
    // a missing file, an invalid file, or a missing dir all keep the
    // built-in (`None`).
    let root = tmp_dir("restore");
    let dir = root.join("themes");
    fs::create_dir_all(&dir).unwrap();
    fs::write(theme_file_path(&dir, "nord"), theme_toml("nord")).unwrap();
    assert_eq!(
        restore_selected_theme_in(&dir, "nord").map(|t| t.id),
        Some("nord".to_string())
    );
    assert!(restore_selected_theme_in(&dir, "builtin-light").is_none());
    assert!(restore_selected_theme_in(&dir, "builtin-dark").is_none());
    assert!(restore_selected_theme_in(&dir, "ghost").is_none());
    fs::write(dir.join("broken.slate-theme.toml"), "not toml [[[").unwrap();
    assert!(restore_selected_theme_in(&dir, "broken").is_none());
    assert!(restore_selected_theme_in(&dir.join("nope"), "nord").is_none());
}

// ----- issue #156: built-in preset management (REQ-005/006/007) -----

#[test]
fn duplicate_preset_writes_editable_copy_with_stripped_id() {
    let root = tmp_dir("dup-preset");
    let dir = root.join("themes");
    let copied = duplicate_preset(&dir, "preset-nord").unwrap();
    assert_eq!(copied.id, "nord");
    assert_eq!(copied.name, "Nord");
    assert_eq!(copied.schema, crate::theme::SCHEMA_V2);
    let file = theme_file_path(&dir, "nord");
    assert!(file.is_file(), "missing {file:?}");
    let text = fs::read_to_string(&file).unwrap();
    // The registry manifest's comments survive; only the id line
    // changed.
    assert!(text.contains("# Built-in theme preset"));
    assert!(text.contains("id = \"nord\""));
    assert!(!text.contains("id = \"preset-nord\""));
    // The registry entry itself is untouched.
    assert!(crate::theme_presets::is_builtin_preset_id("preset-nord"));
    assert_eq!(
        crate::theme_presets::builtin_preset_by_id("preset-nord").map(|t| t.id),
        Some("preset-nord".to_string())
    );
}

#[test]
fn duplicate_preset_second_gets_suffix() {
    let root = tmp_dir("dup-preset-suffix");
    let dir = root.join("themes");
    assert_eq!(duplicate_preset(&dir, "preset-nord").unwrap().id, "nord");
    assert_eq!(duplicate_preset(&dir, "preset-nord").unwrap().id, "nord-2");
    // A different preset is unaffected by the existing nord copies.
    assert_eq!(
        duplicate_preset(&dir, "preset-catppuccin").unwrap().id,
        "catppuccin"
    );
}

#[test]
fn duplicate_preset_unknown_id_is_missing() {
    let root = tmp_dir("dup-preset-unknown");
    let dir = root.join("themes");
    let err = duplicate_preset(&dir, "preset-ghost").unwrap_err();
    assert!(matches!(err, ManageError::Missing(id) if id == "preset-ghost"));
}

#[test]
fn export_preset_writes_registry_manifest_verbatim() {
    let root = tmp_dir("export-preset");
    let dest = root.join("preset-nord-export.slate-theme.toml");
    export_preset("preset-nord", &dest).unwrap();
    assert_eq!(
        fs::read_to_string(&dest).unwrap(),
        crate::theme_presets::builtin_preset_toml("preset-nord").unwrap()
    );
    let theme = Theme::from_toml(&fs::read_to_string(&dest).unwrap()).unwrap();
    assert_eq!(theme.id, "preset-nord");
    // Unknown preset → Missing; nothing written.
    let err = export_preset("preset-ghost", &dest).unwrap_err();
    assert!(matches!(err, ManageError::Missing(_)));
}

#[test]
fn import_suffixes_reserved_preset_ids() {
    // Issue #156 (REQ-005/007): a user file that reuses a registry
    // id would be unreachable at restore time (the registry resolves
    // `preset-*` ids first), so import suffixes it like any other
    // collision — and the suffixed file stays rescan-visible.
    let root = tmp_dir("import-preset-id");
    let dir = root.join("themes");
    for attempt in 0..2 {
        let src = tmp_dir(&format!("import-preset-id-src{attempt}"));
        let source = src.join("x.slate-theme.toml");
        fs::write(&source, theme_toml("preset-nord")).unwrap();
        let imported = import(&dir, &source).unwrap();
        let expected = match attempt {
            0 => "preset-nord-2".to_string(),
            n => format!("preset-nord-{}", n + 2),
        };
        assert_eq!(imported.theme.id, expected);
        assert!(imported.renamed);
        let reloaded =
            Theme::from_toml(&fs::read_to_string(theme_file_path(&dir, &expected)).unwrap())
                .unwrap();
        assert_eq!(reloaded.id, expected);
        assert_eq!(
            restore_selected_theme_in(&dir, &expected).map(|t| t.id),
            Some(expected)
        );
    }
    // A non-registry `preset-` id is not reserved and stays verbatim.
    let src = tmp_dir("import-preset-id-src2");
    let source = src.join("x.slate-theme.toml");
    fs::write(&source, theme_toml("preset-mine")).unwrap();
    let imported = import(&dir, &source).unwrap();
    assert_eq!(imported.theme.id, "preset-mine");
    assert!(!imported.renamed);
}

#[test]
fn delete_cannot_remove_a_registry_preset() {
    // Presets live in code — no file sits behind a `preset-*`
    // registry id, so delete can only ever fail with Missing. A
    // duplicated copy (a real file) deletes normally.
    let root = tmp_dir("delete-preset");
    let dir = root.join("themes");
    fs::create_dir_all(&dir).unwrap();
    let err = delete(&dir, "preset-nord").unwrap_err();
    assert!(matches!(err, ManageError::Missing(id) if id == "preset-nord"));
    duplicate_preset(&dir, "preset-nord").unwrap();
    delete(&dir, "nord").unwrap();
    assert!(!theme_file_path(&dir, "nord").exists());
}

#[test]
fn restore_prefers_registry_for_preset_ids() {
    // Issue #156 (DESIGN §3 restore order): builtin-* → None;
    // preset-* → registry; anything else → themes-dir rescan.
    let root = tmp_dir("restore-preset");
    let dir = root.join("themes");
    fs::create_dir_all(&dir).unwrap();
    // A user file with a suffixed id coexists with the registry.
    fs::write(
        theme_file_path(&dir, "preset-nord-2"),
        theme_toml("preset-nord-2"),
    )
    .unwrap();
    let restored = restore_selected_theme_in(&dir, "preset-nord").unwrap();
    assert_eq!(restored.id, "preset-nord");
    assert_eq!(restored.name, "Nord");
    assert_eq!(restored.schema, crate::theme::SCHEMA_V2);
    // The suffixed user file still resolves from the dir.
    assert_eq!(
        restore_selected_theme_in(&dir, "preset-nord-2").map(|t| t.id),
        Some("preset-nord-2".to_string())
    );
    // Unknown ids keep the built-in; every registry id resolves.
    assert!(restore_selected_theme_in(&dir, "preset-ghost").is_none());
    for id in crate::theme_presets::PRESET_IDS {
        assert!(restore_selected_theme_in(&dir, id).is_some());
    }
}

// ----- issue #144: atomic theme persistence -----

/// Count `*.tmp` siblings in `dir` (the atomic write's temp files).
fn temp_leftovers(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".tmp"))
        .collect()
}

#[test]
fn write_theme_atomic_round_trips_and_leaves_no_temp() {
    let dir = tmp_dir("atomic-ok");
    write_theme_atomic(&dir, "atomic", &theme_toml("atomic")).expect("atomic write");
    let path = theme_file_path(&dir, "atomic");
    assert!(path.is_file());
    let reloaded = Theme::from_toml(&fs::read_to_string(&path).unwrap()).expect("valid");
    assert_eq!(reloaded.id, "atomic");
    // A second write replaces the file in place, still atomically.
    write_theme_atomic(&dir, "atomic", &theme_toml("atomic")).expect("atomic rewrite");
    assert!(path.is_file());
    assert!(
        temp_leftovers(&dir).is_empty(),
        "temp files left behind: {:?}",
        temp_leftovers(&dir)
    );
}

#[test]
fn write_theme_atomic_cleans_up_when_rename_fails() {
    let dir = tmp_dir("atomic-rename-fail");
    // A directory at the final path makes the rename fail (file →
    // directory on every supported platform).
    fs::create_dir(theme_file_path(&dir, "blocked")).unwrap();
    let err = write_theme_atomic(&dir, "blocked", &theme_toml("blocked"))
        .expect_err("rename onto a directory must fail");
    assert!(matches!(err, ManageError::Io(_)), "{err:?}");
    assert!(
        temp_leftovers(&dir).is_empty(),
        "temp files left behind: {:?}",
        temp_leftovers(&dir)
    );
    // The failing target is untouched.
    assert!(theme_file_path(&dir, "blocked").is_dir());
}

#[test]
fn write_theme_atomic_rejects_unsafe_id() {
    let dir = tmp_dir("atomic-unsafe");
    for bad in ["../escape", "a/b", "", "."] {
        let err = write_theme_atomic(&dir, bad, &theme_toml("x")).expect_err(bad);
        assert!(matches!(err, ManageError::Invalid(_)), "{bad}: {err:?}");
    }
    assert!(temp_leftovers(&dir).is_empty());
}

#[test]
fn import_and_duplicate_use_the_atomic_writer() {
    let dir = tmp_dir("atomic-callers");
    let root = tmp_dir("atomic-source");
    let source = root.join("nord.slate-theme.toml");
    fs::write(&source, theme_toml("nord")).unwrap();
    let imported = import(&dir, &source).expect("import");
    assert_eq!(imported.theme.id, "nord");
    assert!(theme_file_path(&dir, "nord").is_file());
    let dup = duplicate_builtin(&dir, VariantKind::Light).expect("duplicate");
    assert_eq!(dup.id, "builtin-light");
    assert!(theme_file_path(&dir, "builtin-light").is_file());
    assert!(temp_leftovers(&dir).is_empty());
}

// --- issue #145: install-with-source & manual update ------------------

/// A GitHub `[source]` table for the installer tests.
fn github_source(repo: &str, git_ref: Option<&str>, path: &str) -> crate::theme::Source {
    crate::theme::Source {
        provider: Some("github".into()),
        repo: Some(repo.into()),
        r#ref: git_ref.map(str::to_string),
        path: Some(path.into()),
    }
}

/// Closure-backed mock transport (the theme_github test pattern) so the
/// update tests stay 100% offline (REQ-010).
struct MockTransport {
    handler: std::sync::Arc<
        dyn Fn(&str) -> Result<crate::theme_github::HttpResponse, crate::theme_github::GitHubError>
            + Send
            + Sync,
    >,
    calls: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl MockTransport {
    fn new(
        handler: impl Fn(
            &str,
        )
            -> Result<crate::theme_github::HttpResponse, crate::theme_github::GitHubError>
        + Send
        + Sync
        + 'static,
    ) -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self {
            handler: std::sync::Arc::new(handler),
            calls: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
        })
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

impl crate::theme_github::HttpTransport for MockTransport {
    fn get(
        &self,
        url: &str,
        _max_bytes: usize,
        _timeout: std::time::Duration,
    ) -> Result<crate::theme_github::HttpResponse, crate::theme_github::GitHubError> {
        self.calls.lock().unwrap().push(url.to_string());
        (self.handler)(url)
    }
}

fn ok_response(body: &str) -> crate::theme_github::HttpResponse {
    crate::theme_github::HttpResponse {
        status: 200,
        location: None,
        retry_after: None,
        body: body.as_bytes().to_vec(),
    }
}

#[test]
fn install_with_source_records_provenance_and_upgrades_schema() {
    let dir = tmp_dir("install-source");
    // The fixture is schema = 1; [source] is a v2 table, so the write
    // must upgrade the schema (issue #144 contract).
    let text = theme_toml("nord");
    let source = github_source(
        "janedoe/nord-theme",
        Some("v1.0.0"),
        "nord.slate-theme.toml",
    );
    let installed = install_with_source(&dir, &text, &source).expect("install");
    assert_eq!(installed.theme.id, "nord");
    assert!(!installed.renamed);
    let written = fs::read_to_string(&installed.path).expect("written file");
    let reparsed = Theme::from_toml(&written).expect("valid");
    assert_eq!(reparsed.schema, crate::theme::SCHEMA_V2);
    let recorded = reparsed.source.expect("[source]");
    assert_eq!(recorded.provider.as_deref(), Some("github"));
    assert_eq!(recorded.repo.as_deref(), Some("janedoe/nord-theme"));
    assert_eq!(recorded.r#ref.as_deref(), Some("v1.0.0"));
    assert_eq!(recorded.path.as_deref(), Some("nord.slate-theme.toml"));
    // The remote file's comment and formatting survive the AST edit.
    assert!(written.contains("# nord fixture theme"), "{written}");
    assert!(written.contains("[light.preview]"), "{written}");
    assert!(temp_leftovers(&dir).is_empty());
}

#[test]
fn install_with_source_suffixes_colliding_ids() {
    let dir = tmp_dir("install-collision");
    // A pre-existing user theme occupies the id.
    fs::write(theme_file_path(&dir, "nord"), theme_toml("nord")).unwrap();
    let source = github_source("janedoe/nord-theme", None, "nord.slate-theme.toml");
    let installed = install_with_source(&dir, &theme_toml("nord"), &source).expect("install");
    assert!(installed.renamed);
    assert_eq!(installed.theme.id, "nord-2");
    // The existing file is untouched (no [source], original id).
    let original = fs::read_to_string(theme_file_path(&dir, "nord")).unwrap();
    assert!(!original.contains("[source]"));
    // The written file carries the suffixed id and the recorded source.
    let written = fs::read_to_string(&installed.path).unwrap();
    let reparsed = Theme::from_toml(&written).unwrap();
    assert_eq!(reparsed.id, "nord-2");
    assert_eq!(
        reparsed.source.expect("[source]").repo.as_deref(),
        Some("janedoe/nord-theme")
    );
    assert!(temp_leftovers(&dir).is_empty());
}

#[test]
fn install_with_source_rejects_unsafe_and_invalid_input() {
    let dir = tmp_dir("install-reject");
    let source = github_source("o/r", None, "p.slate-theme.toml");
    // Path-traversal id (REQ-009): rejected before anything is written.
    let traversal = theme_toml("nord").replace("id = \"nord\"", "id = \"../escape\"");
    let err = install_with_source(&dir, &traversal, &source).expect_err("must reject");
    assert!(matches!(err, ManageError::Invalid(_)), "{err:?}");
    // Malformed TOML: rejected with the parser's message.
    let err =
        install_with_source(&dir, "schema = 99\nid = \"x\"\n", &source).expect_err("must reject");
    assert!(matches!(err, ManageError::Invalid(_)), "{err:?}");
    // The themes dir stayed empty.
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
}

#[test]
fn update_installed_replaces_content_preserving_id_and_source() {
    let dir = tmp_dir("update-ok");
    let source = github_source(
        "janedoe/nord-theme",
        Some("v1.0.0"),
        "nord.slate-theme.toml",
    );
    let installed = install_with_source(&dir, &theme_toml("nord"), &source).expect("seed");
    assert_eq!(installed.theme.id, "nord");

    // The remote v2 file uses a different id/name and new colors.
    let remote = "schema = 2\nid = \"upstream-id\"\nname = \"Upstream Nord\"\n\n[light]\n\n[light.preview]\nbg = \"#000000\"\nink = \"#eeeeee\"\n";
    let transport = MockTransport::new(move |url| {
        assert_eq!(
            url,
            "https://raw.githubusercontent.com/janedoe/nord-theme/v1.0.0/nord.slate-theme.toml",
            "the exact recorded (repo, ref, path) must be re-fetched"
        );
        Ok(ok_response(remote))
    });
    let updated = update_installed(&dir, "nord", &*transport).expect("update");
    assert_eq!(updated.theme.id, "nord");
    let written = fs::read_to_string(&updated.path).unwrap();
    let reparsed = Theme::from_toml(&written).unwrap();
    // Local id and local [source] are preserved; remote content wins.
    assert_eq!(reparsed.id, "nord");
    assert_eq!(reparsed.name, "Upstream Nord");
    let kept = reparsed.source.expect("[source]");
    assert_eq!(kept.r#ref.as_deref(), Some("v1.0.0"));
    assert_eq!(kept.repo.as_deref(), Some("janedoe/nord-theme"));
    assert_eq!(
        reparsed
            .light
            .and_then(|variant| variant.preview)
            .and_then(|preview| preview.bg)
            .as_deref(),
        Some("#000000")
    );
    assert_eq!(transport.calls().len(), 1);
    assert!(temp_leftovers(&dir).is_empty());
}

#[test]
fn update_installed_failure_leaves_the_file_intact() {
    let dir = tmp_dir("update-fail");
    let source = github_source("janedoe/nord-theme", Some("v1"), "nord.slate-theme.toml");
    let installed = install_with_source(&dir, &theme_toml("nord"), &source).expect("seed");
    let before = fs::read_to_string(&installed.path).unwrap();

    // Transport failure (404): the file is untouched, error is actionable.
    let failing = MockTransport::new(|_| {
        Err(crate::theme_github::GitHubError::NotFound(
            "https://raw.githubusercontent.com/janedoe/nord-theme/v1/nord.slate-theme.toml".into(),
        ))
    });
    let err = update_installed(&dir, "nord", &*failing).expect_err("must fail");
    assert!(
        matches!(
            err,
            ManageError::Remote(crate::theme_github::GitHubError::NotFound(_))
        ),
        "{err:?}"
    );
    assert_eq!(fs::read_to_string(&installed.path).unwrap(), before);

    // Invalid remote TOML: same guarantee — the fetch layer's
    // InvalidTheme surfaces through Remote, and the file survives.
    let invalid = MockTransport::new(|_| Ok(ok_response("schema = 2\nid = \"x\"\n")));
    let err = update_installed(&dir, "nord", &*invalid).expect_err("must fail");
    assert!(
        matches!(
            err,
            ManageError::Remote(crate::theme_github::GitHubError::InvalidTheme(_))
        ),
        "{err:?}"
    );
    assert_eq!(fs::read_to_string(&installed.path).unwrap(), before);
    assert!(temp_leftovers(&dir).is_empty());
}

#[test]
fn update_installed_requires_a_github_source() {
    let dir = tmp_dir("update-no-source");
    // A plain theme without [source].
    fs::write(theme_file_path(&dir, "local"), theme_toml("local")).unwrap();
    let transport = MockTransport::new(|_| panic!("must not fetch"));
    let err = update_installed(&dir, "local", &*transport).expect_err("must fail");
    assert!(matches!(err, ManageError::Invalid(_)), "{err:?}");
    // An unknown id is Missing.
    assert!(matches!(
        update_installed(&dir, "ghost", &*transport),
        Err(ManageError::Missing(_))
    ));
    // A non-GitHub provider is rejected.
    let dir2 = tmp_dir("update-other-provider");
    let text = format!(
        "{}\n[source]\nprovider = \"gitlab\"\nrepo = \"o/r\"\npath = \"x.slate-theme.toml\"\n",
        theme_toml("gl")
    );
    fs::write(theme_file_path(&dir2, "gl"), &text).unwrap();
    let err = update_installed(&dir2, "gl", &*transport).expect_err("must fail");
    assert!(matches!(err, ManageError::Invalid(_)), "{err:?}");
}

#[test]
fn update_installed_resolves_default_branch_when_unpinned() {
    let dir = tmp_dir("update-unpinned");
    let source = crate::theme::Source {
        provider: Some("github".into()),
        repo: Some("janedoe/nord-theme".into()),
        r#ref: None,
        path: Some("nord.slate-theme.toml".into()),
    };
    install_with_source(&dir, &theme_toml("nord"), &source).expect("seed");
    let remote = theme_toml("nord").replace("Theme nord", "Updated Nord");
    let transport = MockTransport::new(move |url| match url {
        "https://api.github.com/repos/janedoe/nord-theme" => {
            Ok(ok_response("{\"default_branch\": \"trunk\"}"))
        }
        "https://raw.githubusercontent.com/janedoe/nord-theme/trunk/nord.slate-theme.toml" => {
            Ok(ok_response(&remote))
        }
        other => panic!("unexpected URL {other}"),
    });
    let updated = update_installed(&dir, "nord", &*transport).expect("update");
    assert_eq!(updated.theme.name, "Updated Nord");
    // Two calls: default-branch resolution + the raw fetch.
    assert_eq!(transport.calls().len(), 2);
}

#[test]
fn update_installed_validates_id_and_source_before_transport() {
    // Review G2: an unsafe id is rejected at entry — neither the file
    // path nor the read happens, and the transport is never touched.
    let dir = tmp_dir("update-validate-id");
    let transport = MockTransport::new(|_| panic!("must not fetch"));
    assert!(matches!(
        update_installed(&dir, "../escape", &*transport),
        Err(ManageError::Invalid(_))
    ));

    // A hand-edited or corrupted `[source]` never puts an unvalidated
    // fragment on the wire: every component is checked against
    // parse_spec's slug/ref/manifest-path rules before any transport
    // call, and the file survives byte-for-byte.
    let cases: [(&str, &str, &str, Option<&str>); 5] = [
        ("noslash", "nodash", "nord.slate-theme.toml", None),
        ("deep", "o/r/extra", "nord.slate-theme.toml", None),
        ("suffix", "o/r", "nord.txt", None),
        ("traversal", "o/r", "../nord.slate-theme.toml", None),
        ("ref", "o/r", "nord.slate-theme.toml", Some("v1/../v2")),
    ];
    for (name, repo, path, git_ref) in cases {
        let dir = tmp_dir(&format!("update-validate-{name}"));
        let mut text = format!(
            "{}[source]\nprovider = \"github\"\nrepo = \"{repo}\"\npath = \"{path}\"\n",
            theme_toml(name)
        );
        if let Some(git_ref) = git_ref {
            text.push_str(&format!("ref = \"{git_ref}\"\n"));
        }
        let file = theme_file_path(&dir, name);
        fs::write(&file, &text).unwrap();
        let before = fs::read_to_string(&file).unwrap();
        let err = update_installed(&dir, name, &*transport).expect_err("must reject");
        assert!(matches!(err, ManageError::Invalid(_)), "{name}: {err:?}");
        assert_eq!(fs::read_to_string(&file).unwrap(), before, "{name}");
    }
}
