//! Issue #200 unit tests: the effective-table projection, the capture
//! state machine (modifier-only filtering, conflict blocking, Esc
//! cancel), and the draft mutations (capture apply / per-action
//! Restore). Pure logic — no GPUI, no disk.

use super::*;
use crate::keybindings::{Binding, PresetId};

fn builtins() -> Vec<Binding> {
    vec![
        Binding::new("ctrl-c", "Copy"),
        Binding::new("ctrl-v", "Paste"),
        Binding::new("ctrl-a", "SelectAll"),
    ]
}

fn recording(action: &str) -> CaptureState {
    CaptureState::Recording(action.to_string())
}

fn none_reserved() -> Vec<(String, String)> {
    Vec::new()
}

fn reserved() -> Vec<(String, String)> {
    vec![
        ("ctrl-s".to_string(), "SaveFile".to_string()),
        ("escape".to_string(), "CancelMenu".to_string()),
    ]
}

/// The table mirrors the resolver precedence: user > preset >
/// built-in, first occurrence wins, one owner per chord.
#[test]
fn effective_table_owns_chords_by_precedence() {
    let user = vec![Binding::new("ctrl-c", "Cut")];
    let table = effective_table(&builtins(), PresetId::Default, &user);

    let copy = table.iter().find(|r| r.action == "Copy").unwrap();
    assert!(
        copy.chords.is_empty(),
        "the user override shadows the built-in chord: {copy:?}"
    );
    let cut = table.iter().find(|r| r.action == "Cut").unwrap();
    assert_eq!(cut.chords.len(), 1);
    assert_eq!(cut.chords[0].keys, "ctrl-c");
    assert_eq!(cut.chords[0].source, Source::User);
    assert_eq!(cut.row_source(), Source::User);
}

/// All 43 catalog actions render, sorted chords, empty rows included.
#[test]
fn effective_table_covers_every_catalog_action() {
    let table = effective_table(&builtins(), PresetId::Default, &[]);
    assert_eq!(table.len(), keybindings::CATALOG.len());
    for action in keybindings::CATALOG {
        assert!(
            table.iter().any(|r| r.action == *action),
            "missing row {action}"
        );
    }
    let paste = table.iter().find(|r| r.action == "Paste").unwrap();
    assert_eq!(paste.chords[0].keys, "ctrl-v");
    assert_eq!(paste.chords[0].source, Source::BuiltIn);
}

/// A multi-chord action renders every effective chord; the row badge
/// is the highest tier among them.
#[test]
fn effective_table_groups_multi_chord_actions() {
    let user = vec![
        Binding::new("ctrl-v", "Paste"),
        Binding::new("shift-cmd-v", "Paste"),
    ];
    let table = effective_table(&builtins(), PresetId::Default, &user);
    let paste = table.iter().find(|r| r.action == "Paste").unwrap();
    assert_eq!(paste.chords.len(), 2);
    assert_eq!(paste.chords[0].keys, "ctrl-v");
    assert_eq!(paste.chords[1].keys, "shift-cmd-v");
    assert!(paste.chords.iter().all(|c| c.source == Source::User));
    assert_eq!(paste.row_source(), Source::User);
}

/// The owner lookup agrees with the table.
#[test]
fn effective_owner_finds_the_winning_action() {
    let user = vec![Binding::new("ctrl-c", "Cut")];
    let table = effective_table(&builtins(), PresetId::Default, &user);
    assert_eq!(effective_owner(&table, "ctrl-c"), Some(("Cut", Source::User)));
    assert_eq!(
        effective_owner(&table, "ctrl-v"),
        Some(("Paste", Source::BuiltIn))
    );
    assert_eq!(effective_owner(&table, "ctrl-q"), None);
}

/// Source badges render the design's vocabulary.
#[test]
fn source_labels_match_the_design_vocabulary() {
    assert_eq!(Source::BuiltIn.label(None), "built-in");
    assert_eq!(Source::User.label(None), "user");
    assert_eq!(
        Source::Preset.label(Some(PresetId::Eclipse)),
        "preset(eclipse)"
    );
    assert_eq!(Source::User.rank(), 2);
    assert_eq!(Source::Preset.rank(), 1);
    assert_eq!(Source::BuiltIn.rank(), 0);
}

/// Bare modifiers never complete a capture; real chords do.
#[test]
fn modifier_only_chords_are_detected() {
    for keys in ["ctrl", "shift", "alt", "cmd", "fn", "ctrl-shift", "cmd-alt-ctrl"] {
        assert!(is_modifier_only(keys), "{keys} must be modifier-only");
    }
    for keys in ["c", "ctrl-c", "shift-cmd-v", "escape", "space"] {
        assert!(!is_modifier_only(keys), "{keys} must not be modifier-only");
    }
}

/// While idle, keystrokes are no-ops.
#[test]
fn capture_idle_is_a_noop() {
    let table = effective_table(&builtins(), PresetId::Default, &[]);
    let (state, outcome) =
        capture_transition(&CaptureState::Idle, "ctrl-k", &table, &none_reserved());
    assert_eq!(state, CaptureState::Idle);
    assert_eq!(outcome, CaptureOutcome::Idle);
}

/// A bare modifier keeps the row recording.
#[test]
fn capture_modifier_only_continues_recording() {
    let table = effective_table(&builtins(), PresetId::Default, &[]);
    let (state, outcome) = capture_transition(
        &recording("Copy"),
        "shift",
        &table,
        &none_reserved(),
    );
    assert_eq!(state, recording("Copy"));
    assert_eq!(outcome, CaptureOutcome::Continue);
}

/// A chord owned by another action (any tier) is rejected inline and
/// the row stays in `Recording…` (Decision 4).
#[test]
fn capture_conflicts_with_other_owner() {
    let table = effective_table(&builtins(), PresetId::Default, &[]);
    let (state, outcome) = capture_transition(
        &recording("Paste"),
        "ctrl-c",
        &table,
        &none_reserved(),
    );
    assert_eq!(state, recording("Paste"), "recording continues");
    assert_eq!(
        outcome,
        CaptureOutcome::Conflict {
            owner: "Copy".to_string()
        }
    );
}

/// A user-tier owner conflicts just like a built-in one.
#[test]
fn capture_conflicts_with_user_tier_owner() {
    let user = vec![Binding::new("ctrl-k", "Cut")];
    let table = effective_table(&builtins(), PresetId::Default, &user);
    let (_, outcome) = capture_transition(
        &recording("Paste"),
        "ctrl-k",
        &table,
        &none_reserved(),
    );
    assert_eq!(
        outcome,
        CaptureOutcome::Conflict {
            owner: "Cut".to_string()
        }
    );
}

/// The capturing action's own chord is not a conflict: re-asserting it
/// writes the user override (override / rebind an existing key).
#[test]
fn capture_own_chord_is_accepted_as_override() {
    let table = effective_table(&builtins(), PresetId::Default, &[]);
    let (state, outcome) = capture_transition(
        &recording("Copy"),
        "ctrl-c",
        &table,
        &none_reserved(),
    );
    assert_eq!(state, CaptureState::Idle);
    assert_eq!(
        outcome,
        CaptureOutcome::Accepted {
            action: "Copy".to_string(),
            keys: "ctrl-c".to_string()
        }
    );
}

/// Reserved app-level globals (ctrl-s / escape) are never
/// overridable from the editor map.
#[test]
fn capture_rejects_reserved_app_level_chords() {
    let table = effective_table(&builtins(), PresetId::Default, &[]);
    let (state, outcome) =
        capture_transition(&recording("Copy"), "ctrl-s", &table, &reserved());
    assert_eq!(state, recording("Copy"));
    assert_eq!(
        outcome,
        CaptureOutcome::Conflict {
            owner: "SaveFile".to_string()
        }
    );
}

/// A free chord exits the recording state accepted.
#[test]
fn capture_free_chord_is_accepted() {
    let table = effective_table(&builtins(), PresetId::Default, &[]);
    let (state, outcome) = capture_transition(
        &recording("Copy"),
        "ctrl-k",
        &table,
        &none_reserved(),
    );
    assert_eq!(state, CaptureState::Idle);
    assert_eq!(
        outcome,
        CaptureOutcome::Accepted {
            action: "Copy".to_string(),
            keys: "ctrl-k".to_string()
        }
    );
}

/// Escape cancels the recording through the `CancelMenu` path.
#[test]
fn escape_cancels_capture() {
    assert_eq!(cancel_capture(&recording("Copy")), CaptureState::Idle);
    assert_eq!(
        cancel_capture(&CaptureState::Idle),
        CaptureState::Idle,
        "cancelling while idle is a no-op"
    );
}

/// The pure machine also defines Escape as a cancel transition (the
/// app routes it through `CancelMenu`; see the module doc).
#[test]
fn escape_transition_cancels_recording() {
    let table = effective_table(&builtins(), PresetId::Default, &[]);
    let (state, outcome) =
        capture_transition(&recording("Copy"), "escape", &table, &none_reserved());
    assert_eq!(state, CaptureState::Idle);
    assert_eq!(outcome, CaptureOutcome::Cancelled);
}

/// Captured chords append to the draft; re-asserting the same chord
/// replaces in place (no duplicate user entries).
#[test]
fn apply_capture_appends_and_replaces() {
    let mut draft = vec![Binding::new("ctrl-c", "Copy")];
    apply_capture(&mut draft, "Paste", "ctrl-k");
    assert_eq!(draft.len(), 2);
    assert_eq!(draft[1].keys, "ctrl-k");
    assert_eq!(draft[1].action.as_ref(), "Paste");

    apply_capture(&mut draft, "Paste", "ctrl-k");
    assert_eq!(draft.len(), 2, "no duplicate user entry");
    assert_eq!(draft[1].keys, "ctrl-k");
}

/// Per-action Restore drops exactly that action's user overrides, so
/// the shadowed chord falls back to the lower tier deterministically.
#[test]
fn restore_action_drops_only_its_own_overrides() {
    let mut draft = vec![
        Binding::new("ctrl-c", "Cut"),
        Binding::new("ctrl-k", "Paste"),
    ];
    restore_action(&mut draft, "Cut");
    assert_eq!(draft.len(), 1);
    assert_eq!(draft[0].action.as_ref(), "Paste");

    let table = effective_table(&builtins(), PresetId::Default, &draft);
    assert_eq!(
        effective_owner(&table, "ctrl-c"),
        Some(("Copy", Source::BuiltIn)),
        "the restored chord returns to the built-in layer"
    );
}