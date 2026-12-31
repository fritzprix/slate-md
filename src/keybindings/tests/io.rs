//! Tests split out of `src/keybindings.rs` (issue #223).

use super::*;

// --- loader (REQ-002, REQ-007) ------------------------------------------

#[test]
fn load_missing_file_yields_silent_defaults() {
    let dir = std::env::temp_dir().join(format!("slate-md-kb-missing-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let result = load(&dir);
    assert_eq!(result.preset, PresetId::Default);
    assert!(result.user_bindings.is_empty());
    assert!(result.warnings.is_empty());
}

#[test]
fn load_malformed_toml_yields_defaults_and_file_unreadable() {
    let dir = std::env::temp_dir().join(format!("slate-md-kb-bad-{}", std::process::id()));
    write_file(&dir, "preset = \n[[binding\nkeys =");
    let result = load(&dir);
    assert_eq!(result.preset, PresetId::Default);
    assert!(result.user_bindings.is_empty());
    assert_eq!(result.warnings, vec![Warning::FileUnreadable]);
}

#[test]
fn load_unreadable_file_yields_defaults_and_file_unreadable() {
    // A directory at the file's path: the read fails on every OS.
    let dir = std::env::temp_dir().join(format!("slate-md-kb-dir-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join(FILE_NAME)).unwrap();
    let result = load(&dir);
    assert_eq!(result.warnings, vec![Warning::FileUnreadable]);
    assert_eq!(result.preset, PresetId::Default);
}

#[test]
fn load_valid_file_parses_preset_and_bindings() {
    let dir = std::env::temp_dir().join(format!("slate-md-kb-ok-{}", std::process::id()));
    write_file(
        &dir,
        "preset = \"emacs\"\n\n[[binding]]\nkeys = \"ctrl-k\"\naction = \"Copy\"\n",
    );
    let result = load(&dir);
    assert_eq!(result.preset, PresetId::Emacs);
    assert_eq!(result.user_bindings, vec![binding("ctrl-k", "Copy")]);
    assert!(result.warnings.is_empty());
}

#[test]
fn load_preset_is_case_insensitive() {
    let dir = std::env::temp_dir().join(format!("slate-md-kb-case-{}", std::process::id()));
    write_file(&dir, "preset = \"Emacs\"\n");
    assert_eq!(load(&dir).preset, PresetId::Emacs);
}

#[test]
fn load_unknown_top_level_field_warns_and_keeps_loading() {
    let dir = std::env::temp_dir().join(format!("slate-md-kb-field-{}", std::process::id()));
    write_file(
        &dir,
        "theme = \"dark\"\npreset = \"eclipse\"\n[[binding]]\nkeys = \"ctrl-k\"\naction = \"Copy\"\n",
    );
    let result = load(&dir);
    assert_eq!(result.preset, PresetId::Eclipse);
    assert_eq!(result.user_bindings, vec![binding("ctrl-k", "Copy")]);
    assert_eq!(
        result.warnings,
        vec![Warning::FieldIgnored {
            field: "theme".to_string()
        }]
    );
}

#[test]
fn load_unknown_preset_falls_back_to_default_and_keeps_bindings() {
    let dir =
        std::env::temp_dir().join(format!("slate-md-kb-unknownpreset-{}", std::process::id()));
    write_file(
        &dir,
        "preset = \"sublime\"\n[[binding]]\nkeys = \"ctrl-k\"\naction = \"Copy\"\n",
    );
    let result = load(&dir);
    assert_eq!(result.preset, PresetId::Default);
    assert_eq!(result.user_bindings, vec![binding("ctrl-k", "Copy")]);
    assert_eq!(
        result.warnings,
        vec![Warning::UnknownPreset {
            value: "sublime".to_string()
        }]
    );
}

#[test]
fn load_unknown_action_skips_entry_with_warning() {
    let dir = std::env::temp_dir().join(format!("slate-md-kb-badaction-{}", std::process::id()));
    write_file(
        &dir,
        "[[binding]]\nkeys = \"ctrl-k\"\naction = \"FlyToMoon\"\n\n[[binding]]\nkeys = \"ctrl-e\"\naction = \"MoveEnd\"\n",
    );
    let result = load(&dir);
    assert_eq!(result.user_bindings, vec![binding("ctrl-e", "MoveEnd")]);
    assert_eq!(
        result.warnings,
        vec![Warning::UnknownAction {
            keys: "ctrl-k".to_string(),
            action: "FlyToMoon".to_string(),
        }]
    );
}

#[test]
fn load_unparseable_keys_skips_entry_with_warning() {
    let dir = std::env::temp_dir().join(format!("slate-md-kb-badkeys-{}", std::process::id()));
    write_file(
        &dir,
        "[[binding]]\nkeys = \"ctrl-k ctrl-j\"\naction = \"Copy\"\n\n[[binding]]\nkeys = \"ctrl-e\"\naction = \"MoveEnd\"\n",
    );
    // The stub rejects whitespace (chords deferred, OQ-01).
    let result = load(&dir);
    assert_eq!(result.user_bindings, vec![binding("ctrl-e", "MoveEnd")]);
    assert_eq!(
        result.warnings,
        vec![Warning::UnparseableKeys {
            keys: "ctrl-k ctrl-j".to_string(),
        }]
    );
}

#[test]
fn load_with_validator_injects_the_keystroke_check() {
    let dir = std::env::temp_dir().join(format!("slate-md-kb-inject-{}", std::process::id()));
    write_file(
        &dir,
        "[[binding]]\nkeys = \"ctrl-k\"\naction = \"Copy\"\n\n[[binding]]\nkeys = \"cmd-q\"\naction = \"Cut\"\n",
    );
    // C2 injects gpui::Keystroke::parse; the test injects a strict
    // predicate that only knows ctrl-k (DESIGN C1).
    let result = load_with_validator(&dir, |keys| keys == "ctrl-k");
    assert_eq!(result.user_bindings, vec![binding("ctrl-k", "Copy")]);
    assert_eq!(
        result.warnings,
        vec![Warning::UnparseableKeys {
            keys: "cmd-q".to_string(),
        }]
    );
}

#[test]
fn load_binding_entry_unknown_field_warns_and_keeps_entry() {
    let dir = std::env::temp_dir().join(format!("slate-md-kb-entryfield-{}", std::process::id()));
    write_file(
        &dir,
        "[[binding]]\nkeys = \"ctrl-k\"\naction = \"Copy\"\nwhen = \"editor\"\n",
    );
    let result = load(&dir);
    assert_eq!(result.user_bindings, vec![binding("ctrl-k", "Copy")]);
    assert_eq!(
        result.warnings,
        vec![Warning::FieldIgnored {
            field: "binding.when".to_string()
        }]
    );
}

#[test]
fn load_binding_entry_missing_fields_are_reported() {
    let dir =
        std::env::temp_dir().join(format!("slate-md-kb-missingfields-{}", std::process::id()));
    write_file(
        &dir,
        "[[binding]]\nkeys = \"ctrl-k\"\n\n[[binding]]\naction = \"Copy\"\n",
    );
    let result = load(&dir);
    assert!(result.user_bindings.is_empty());
    assert_eq!(
        result.warnings,
        vec![
            // No action: the entry's action is unknown ("" names
            // nothing in the catalog).
            Warning::UnknownAction {
                keys: "ctrl-k".to_string(),
                action: String::new(),
            },
            // No keys: the empty keystroke fails validation.
            Warning::UnparseableKeys {
                keys: String::new(),
            },
        ]
    );
}

#[test]
fn load_records_warnings_in_file_order() {
    let dir = std::env::temp_dir().join(format!("slate-md-kb-order-{}", std::process::id()));
    write_file(
        &dir,
        "extra = 1\npreset = \"emacs\"\nmore = 2\n\n[[binding]]\nkeys = \"ctrl-k\"\naction = \"Nope\"\n\n[[binding]]\nkeys = \"ctrl-e\"\naction = \"MoveEnd\"\n",
    );
    let result = load(&dir);
    assert_eq!(result.preset, PresetId::Emacs);
    assert_eq!(result.user_bindings, vec![binding("ctrl-e", "MoveEnd")]);
    assert_eq!(
        result.warnings,
        vec![
            Warning::FieldIgnored {
                field: "extra".to_string()
            },
            Warning::FieldIgnored {
                field: "more".to_string()
            },
            Warning::UnknownAction {
                keys: "ctrl-k".to_string(),
                action: "Nope".to_string(),
            },
        ]
    );
}

#[test]
fn load_non_table_document_is_unreadable() {
    let dir = std::env::temp_dir().join(format!("slate-md-kb-nontable-{}", std::process::id()));
    write_file(&dir, "42\n");
    let result = load(&dir);
    assert_eq!(result.warnings, vec![Warning::FileUnreadable]);
}

#[test]
fn save_preset_round_trips_every_preset() {
    let dir = std::env::temp_dir().join(format!("slate-md-kb-roundtrip-{}", std::process::id()));
    for preset in PresetId::ALL {
        let _ = fs::remove_dir_all(&dir);
        save_preset(&dir, preset).unwrap();
        let result = load(&dir);
        assert_eq!(result.preset, preset, "round-trip for {preset:?}");
        assert!(result.user_bindings.is_empty());
        assert!(result.warnings.is_empty());
    }
}

#[test]
fn save_preset_preserves_comments_and_manual_entries() {
    let dir = std::env::temp_dir().join(format!("slate-md-kb-preserve-{}", std::process::id()));
    write_file(
        &dir,
        "# my hand-written comment\npreset = \"default\" # trailing note\n\n[[binding]]\nkeys = \"ctrl-k\"\naction = \"Copy\"\n",
    );
    save_preset(&dir, PresetId::Emacs).unwrap();
    let text = fs::read_to_string(dir.join(FILE_NAME)).unwrap();
    assert!(text.contains("# my hand-written comment"));
    assert!(text.contains("keys = \"ctrl-k\""));
    assert!(text.contains("action = \"Copy\""));
    assert!(text.contains("emacs"));
    assert!(!text.contains("\"default\""));
    // The patched file still loads: preset + the manual entry.
    let result = load(&dir);
    assert_eq!(result.preset, PresetId::Emacs);
    assert_eq!(result.user_bindings, vec![binding("ctrl-k", "Copy")]);
}

#[test]
fn save_preset_on_missing_file_creates_the_template_then_patches() {
    let dir = std::env::temp_dir().join(format!("slate-md-kb-firstsave-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    save_preset(&dir, PresetId::Eclipse).unwrap();
    let text = fs::read_to_string(dir.join(FILE_NAME)).unwrap();
    // The template's documentation survives the first patch.
    assert!(text.contains("# slate-md keybindings"));
    assert!(text.contains("preset = \"eclipse\""));
    assert_eq!(load(&dir).preset, PresetId::Eclipse);
}

#[test]
fn save_preset_on_corrupt_file_reports_and_keeps_contents() {
    let dir = std::env::temp_dir().join(format!("slate-md-kb-corrupt-{}", std::process::id()));
    write_file(&dir, "preset = \n[[binding\n");
    assert!(save_preset(&dir, PresetId::Emacs).is_err());
    let text = fs::read_to_string(dir.join(FILE_NAME)).unwrap();
    assert!(
        text.contains("[[binding"),
        "the corrupt file is not overwritten"
    );
}

#[test]
fn save_bindings_round_trips_overrides_and_preset() {
    let dir = std::env::temp_dir().join(format!("slate-md-kb-save-rt-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let user = vec![
        binding("ctrl-k", "Copy"),
        binding("ctrl-alt-right", "MoveToNextWord"),
    ];
    save_bindings(&dir, PresetId::Emacs, &user).unwrap();
    let result = load(&dir);
    assert_eq!(result.preset, PresetId::Emacs);
    assert_eq!(result.user_bindings, user, "draft order survives the save");
    assert!(result.warnings.is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn save_bindings_preserves_comments_and_document_order() {
    let dir =
        std::env::temp_dir().join(format!("slate-md-kb-save-comments-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    write_file(
        &dir,
        "# top comment\n\n# comment above the preset\npreset = \"default\"\n\n# comment above the entries\n[[binding]]\nkeys = \"ctrl-k\"\naction = \"Copy\"\n\n# trailing comment\n",
    );
    save_bindings(&dir, PresetId::Eclipse, &[binding("ctrl-j", "Paste")]).unwrap();
    let text = fs::read_to_string(dir.join(FILE_NAME)).unwrap();
    assert!(text.contains("# top comment"), "top comment: {text}");
    assert!(
        text.contains("# comment above the preset"),
        "preset comment: {text}"
    );
    assert!(
        text.contains("# comment above the entries"),
        "binding-section comment keeps its position: {text}"
    );
    assert!(text.contains("# trailing comment"), "trailing: {text}");
    assert!(
        !text.contains("ctrl-k"),
        "the replaced entry is gone: {text}"
    );
    // The `binding` key stays between `preset` and the trailing
    // comment — document order preserved.
    let preset_at = text.find("preset = ").expect("preset field");
    let binding_at = text.find("[[binding]]").expect("binding entries");
    let trailing_at = text.find("# trailing comment").expect("trailing");
    assert!(preset_at < binding_at && binding_at < trailing_at, "{text}");
    let result = load(&dir);
    assert_eq!(result.preset, PresetId::Eclipse);
    assert_eq!(result.user_bindings, vec![binding("ctrl-j", "Paste")]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn save_bindings_empty_draft_removes_the_entries() {
    let dir = std::env::temp_dir().join(format!("slate-md-kb-save-empty-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    write_file(
        &dir,
        "preset = \"default\"\n[[binding]]\nkeys = \"ctrl-k\"\naction = \"Copy\"\n",
    );
    // The committed per-action Restore: an empty draft drops the
    // `binding` key entirely (no stale override on disk).
    save_bindings(&dir, PresetId::Default, &[]).unwrap();
    let text = fs::read_to_string(dir.join(FILE_NAME)).unwrap();
    assert!(!text.contains("[[binding]]"), "no stale entries: {text}");
    let result = load(&dir);
    assert_eq!(result.preset, PresetId::Default);
    assert!(result.user_bindings.is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn save_bindings_on_missing_file_creates_the_template_then_patches() {
    let dir = std::env::temp_dir().join(format!("slate-md-kb-save-first-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    save_bindings(&dir, PresetId::Vim, &[binding("ctrl-k", "Copy")]).unwrap();
    let text = fs::read_to_string(dir.join(FILE_NAME)).unwrap();
    assert!(
        text.contains("# slate-md keybindings"),
        "template docs: {text}"
    );
    assert!(text.contains("ctrl-k") && text.contains("Copy"));
    let result = load(&dir);
    assert_eq!(result.preset, PresetId::Vim);
    assert_eq!(result.user_bindings, vec![binding("ctrl-k", "Copy")]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn save_bindings_on_corrupt_file_reports_and_keeps_contents() {
    let dir = std::env::temp_dir().join(format!("slate-md-kb-save-corrupt-{}", std::process::id()));
    write_file(&dir, "preset = \n[[binding\n");
    assert!(save_bindings(&dir, PresetId::Emacs, &[binding("ctrl-k", "Copy")]).is_err());
    let text = fs::read_to_string(dir.join(FILE_NAME)).unwrap();
    assert!(
        text.contains("[[binding"),
        "the corrupt file is not overwritten: {text}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ensure_template_file_creates_once_and_never_overwrites() {
    let dir = std::env::temp_dir().join(format!("slate-md-kb-template-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    ensure_template_file(&dir).unwrap();
    let path = dir.join(FILE_NAME);
    let first = fs::read_to_string(&path).unwrap();
    assert_eq!(first, TEMPLATE);
    // A second call is a no-op, even after a hand edit.
    fs::write(&path, "# hand edited\npreset = \"emacs\"\n").unwrap();
    ensure_template_file(&dir).unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "# hand edited\npreset = \"emacs\"\n"
    );
    // The template loads as Default with no warnings.
    let _ = fs::remove_dir_all(&dir);
    ensure_template_file(&dir).unwrap();
    let result = load(&dir);
    assert_eq!(result.preset, PresetId::Default);
    assert!(result.user_bindings.is_empty());
    assert!(result.warnings.is_empty());
}

/// The DESIGN `keybindings.toml` contract ("`context` is optional,
/// `"editor"` in v1"): the value `"editor"` (case-insensitive) is
/// accepted silently; only an unsupported value degrades to a
/// `FieldIgnored` warning, and the entry still loads (ADR-02).
#[test]
fn loader_accepts_optional_editor_context_field() {
    let dir = std::env::temp_dir().join(format!("slate-md-kb-context-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    write_file(
        &dir,
        "preset = \"default\"\n\n[[binding]]\nkeys = \"ctrl-k\"\naction = \"Copy\"\ncontext = \"Editor\"\n\n[[binding]]\nkeys = \"ctrl-j\"\naction = \"Paste\"\ncontext = \"sidebar\"\n",
    );
    let result = load(&dir);
    assert_eq!(result.preset, PresetId::Default);
    assert_eq!(
        result.user_bindings,
        vec![binding("ctrl-k", "Copy"), binding("ctrl-j", "Paste")]
    );
    assert_eq!(
        result.warnings,
        vec![Warning::FieldIgnored {
            field: "binding.context".to_string(),
        }]
    );
}
