//! Tests split out of `src/keybindings.rs` (issue #223).

use super::*;

// --- preset tables (REQ-003) --------------------------------------------

#[test]
fn preset_tables_only_reference_catalog_actions() {
    for preset in PresetId::ALL {
        for entry in preset_bindings(preset) {
            assert!(
                CATALOG.contains(&entry.action.as_ref()),
                "preset {preset:?} references non-catalog action {:?}",
                entry.action
            );
            assert_eq!(entry.context, Context::Editor);
            assert!(
                basic_keystroke_syntax(&entry.keys),
                "preset {preset:?} keys {:?} fail the syntax stub",
                entry.keys
            );
        }
    }
}

#[test]
fn representative_emacs_keys() {
    let emacs = preset_bindings(PresetId::Emacs);
    // The MILESTONES representative assertions.
    assert_key(&emacs, "ctrl-k", "DeleteToEndOfLine");
    assert_key(&emacs, "ctrl-a", "MoveHome");
    assert_key(&emacs, "ctrl-e", "MoveEnd");
    assert_key(&emacs, "ctrl-b", "MoveLeft");
    assert_key(&emacs, "ctrl-f", "MoveRight");
    assert_key(&emacs, "ctrl-p", "MoveUp");
    assert_key(&emacs, "ctrl-n", "MoveDown");
    assert_key(&emacs, "ctrl-d", "Delete");
    assert_key(&emacs, "ctrl-w", "DeleteToPreviousWordStart");
    assert_key(&emacs, "ctrl-/", "Undo");
}

#[test]
fn representative_eclipse_keys() {
    let eclipse = preset_bindings(PresetId::Eclipse);
    // The MILESTONES representative assertion.
    assert_key(&eclipse, "ctrl-right", "MoveToNextWord");
    assert_key(&eclipse, "ctrl-left", "MoveToPreviousWord");
    assert_key(&eclipse, "ctrl-c", "Copy");
    assert_key(&eclipse, "ctrl-x", "Cut");
    assert_key(&eclipse, "ctrl-v", "Paste");
    assert_key(&eclipse, "ctrl-z", "Undo");
    assert_key(&eclipse, "ctrl-shift-z", "Redo");
}

#[test]
fn emacs_alternates_protect_selectall_and_search_off_macos() {
    let emacs = preset_bindings(PresetId::Emacs);
    // The emacs preset never rebinds the app-level `ctrl-s`
    // (`SaveFile`) on any platform — SPEC REQ-003 permits
    // shadowing only ctrl-b/ctrl-n/ctrl-w, and REQ-004 requires
    // the app-level shortcuts (⌘/Ctrl+S etc.) to keep working.
    assert!(!emacs.iter().any(|b| b.keys == "ctrl-s"));
    if cfg!(target_os = "macos") {
        // On macOS the built-in map keeps SelectAll on cmd-a and
        // Search on cmd-f; emacs shadows neither.
        assert!(!emacs.iter().any(|b| b.keys == "ctrl-shift-a"));
        assert!(!emacs.iter().any(|b| b.keys == "ctrl-shift-f"));
        return;
    }
    // Linux/Windows: ctrl-a/ctrl-f are shadowed by the emacs
    // bindings, so both actions keep an alternate (F7). The
    // Search alternate avoids the app-level `ctrl-s` —
    // `ctrl-shift-f` is unbound in the built-in map.
    assert_key(&emacs, "ctrl-shift-a", "SelectAll");
    assert_key(&emacs, "ctrl-shift-f", "Search");
}

/// The F7 spot-check (SPEC REQ-003, MILESTONES exit criteria): no
/// preset override may orphan a catalog action the built-in map
/// reaches on the current platform. The check has teeth: the emacs
/// preset shadows the built-in `ctrl-a` → `SelectAll` on
/// Linux/Windows, and without the F7 alternate the resolved set
/// would lose `SelectAll` entirely.
#[test]
fn f7_no_preset_orphans_a_builtin_reachable_action() {
    for preset in [PresetId::Eclipse, PresetId::Emacs] {
        let baseline = builtin_baseline();
        let resolved = resolve(&baseline, preset, &[]);
        for action in CATALOG {
            let builtin_reachable = baseline.iter().any(|b| b.action == *action);
            if !builtin_reachable {
                continue;
            }
            assert!(
                resolved.bindings.iter().any(|b| b.action == *action),
                "preset {preset:?} orphaned built-in-reachable action {action:?}"
            );
        }
    }
}

// --- presets + warnings plumbing ------------------------------------------

#[test]
fn preset_id_parse_round_trips() {
    for preset in PresetId::ALL {
        assert_eq!(PresetId::parse(preset.as_str()), Some(preset));
        assert_eq!(
            PresetId::parse(&preset.as_str().to_uppercase()),
            Some(preset)
        );
    }
    assert_eq!(PresetId::parse("sublime"), None);
    assert_eq!(PresetId::parse(""), None);
}

#[test]
fn warning_display_summaries_are_one_line() {
    let warnings = vec![
        Warning::UnknownAction {
            keys: "ctrl-k".to_string(),
            action: "Nope".to_string(),
        },
        Warning::UnparseableKeys {
            keys: "ctrl- ctrl-j".to_string(),
        },
        Warning::DuplicateBinding {
            keys: "ctrl-c".to_string(),
            kept: binding("ctrl-c", "Cut"),
            skipped: binding("ctrl-c", "Copy"),
        },
        Warning::UnknownPreset {
            value: "sublime".to_string(),
        },
        Warning::FileUnreadable,
        Warning::FieldIgnored {
            field: "theme".to_string(),
        },
    ];
    for warning in &warnings {
        let summary = warning.to_string();
        assert!(!summary.is_empty());
        assert!(!summary.contains('\n'), "one-line summary: {summary:?}");
    }
}
