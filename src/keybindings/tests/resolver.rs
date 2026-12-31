//! Tests split out of `src/keybindings.rs` (issue #223).

use super::*;

// --- resolver (REQ-001, D6) --------------------------------------------

#[test]
fn resolve_default_preset_reproduces_the_builtin_map() {
    // REQ-003 acceptance: the Default preset yields the same
    // resolved bindings as the untouched built-in map (F6).
    let baseline = builtin_baseline();
    let resolved = resolve(&baseline, PresetId::Default, &[]);
    assert!(resolved.warnings.is_empty());
    assert_eq!(resolved.bindings, baseline);
    assert!(preset_bindings(PresetId::Default).is_empty());
}

#[test]
fn resolve_applies_user_over_preset_over_builtin_precedence() {
    let baseline = vec![binding("ctrl-k", "DeleteToEndOfLine")];
    // The emacs preset maps ctrl-k → DeleteToEndOfLine too; a user
    // override on the same keys must win (D6).
    let user = vec![binding("ctrl-k", "Copy")];
    let resolved = resolve(&baseline, PresetId::Emacs, &user);
    // Exactly one ctrl-k survives — the user entry — while the rest
    // of the emacs table keeps its other keys.
    let ctrl_k: Vec<&Binding> = resolved
        .bindings
        .iter()
        .filter(|b| b.keys == "ctrl-k")
        .collect();
    assert_eq!(ctrl_k.len(), 1);
    assert_eq!(ctrl_k[0].action.as_ref(), "Copy");
    assert_eq!(
        resolved.warnings,
        vec![
            // user beats preset ...
            Warning::DuplicateBinding {
                keys: "ctrl-k".to_string(),
                kept: binding("ctrl-k", "Copy"),
                skipped: binding("ctrl-k", "DeleteToEndOfLine"),
            },
            // ... and both beat the built-in entry.
            Warning::DuplicateBinding {
                keys: "ctrl-k".to_string(),
                kept: binding("ctrl-k", "Copy"),
                skipped: binding("ctrl-k", "DeleteToEndOfLine"),
            },
        ]
    );
}

#[test]
fn resolve_first_wins_duplicate_emits_one_warning_per_skipped_entry() {
    let baseline = vec![binding("ctrl-c", "Copy")];
    // The user layer duplicates itself: the first occurrence wins,
    // the second is skipped with exactly one warning.
    let user = vec![
        binding("ctrl-c", "Cut"),
        binding("ctrl-c", "Paste"),
        binding("ctrl-k", "DeleteToEndOfLine"),
    ];
    let resolved = resolve(&baseline, PresetId::Default, &user);
    let duplicates: Vec<&Warning> = resolved
        .warnings
        .iter()
        .filter(|warning| matches!(warning, Warning::DuplicateBinding { .. }))
        .collect();
    assert_eq!(duplicates.len(), 2, "one warning per skipped duplicate");
    assert!(resolved.warnings.contains(&Warning::DuplicateBinding {
        keys: "ctrl-c".to_string(),
        kept: binding("ctrl-c", "Cut"),
        skipped: binding("ctrl-c", "Paste"),
    }));
    // The built-in ctrl-c → Copy lost to the user entry.
    assert!(resolved.warnings.contains(&Warning::DuplicateBinding {
        keys: "ctrl-c".to_string(),
        kept: binding("ctrl-c", "Cut"),
        skipped: binding("ctrl-c", "Copy"),
    }));
    // Registration order: no built-ins survive, then user entries
    // in input order (the built-in layer kept nothing here).
    let keys: Vec<&str> = resolved.bindings.iter().map(|b| b.keys.as_str()).collect();
    assert_eq!(keys, vec!["ctrl-c", "ctrl-k"]);
    assert_eq!(resolved.bindings[0].action.as_ref(), "Cut");
}

#[test]
fn resolve_output_order_is_builtin_then_preset_then_user() {
    let baseline = vec![binding("ctrl-o", "Noop1")];
    let user = vec![binding("ctrl-u", "Noop2")];
    let emacs = preset_bindings(PresetId::Emacs);
    let resolved = resolve(&baseline, PresetId::Emacs, &user);
    // All three layers use disjoint keys here: nothing is dropped as
    // a duplicate, and the registration order is built-in, preset,
    // user (DESIGN "Resolver output").
    let keys: Vec<&str> = resolved.bindings.iter().map(|b| b.keys.as_str()).collect();
    assert_eq!(keys.len(), 1 + emacs.len() + 1);
    assert_eq!(keys[0], "ctrl-o");
    assert_eq!(
        keys[1..1 + emacs.len()],
        emacs.iter().map(|b| b.keys.as_str()).collect::<Vec<_>>()[..]
    );
    assert_eq!(keys[keys.len() - 1], "ctrl-u");
}

#[test]
fn resolve_is_total_over_inputs() {
    // No panics on any combination, including empty layers.
    for preset in PresetId::ALL {
        let resolved = resolve(&[], preset, &[]);
        if preset == PresetId::Default {
            assert!(resolved.bindings.is_empty());
        } else {
            assert_eq!(
                resolved.bindings.len(),
                preset_bindings(preset).len(),
                "preset {preset:?} with empty layers"
            );
        }
        assert!(resolved.warnings.is_empty());
    }
    // Duplicated user entries on every preset keep the first.
    let user = vec![binding("ctrl-k", "Copy"), binding("ctrl-k", "Cut")];
    for preset in PresetId::ALL {
        let resolved = resolve(&[], preset, &user);
        let ctrl_k: Vec<&Binding> = resolved
            .bindings
            .iter()
            .filter(|b| b.keys == "ctrl-k")
            .collect();
        assert_eq!(ctrl_k.len(), 1, "exactly one ctrl-k for {preset:?}");
        assert_eq!(
            ctrl_k[0].action.as_ref(),
            "Copy",
            "first wins for {preset:?}"
        );
        for warning in &resolved.warnings {
            if let Warning::DuplicateBinding { keys, .. } = warning {
                assert_eq!(keys, "ctrl-k", "only ctrl-k duplicates for {preset:?}");
            }
        }
        // Everything besides the one surviving user entry comes
        // from the preset table minus its own ctrl-k (if any).
        let preset_entries = preset_bindings(preset);
        assert_eq!(
            resolved.bindings.len(),
            1 + preset_entries.iter().filter(|b| b.keys != "ctrl-k").count(),
            "binding count for {preset:?}"
        );
    }
}
