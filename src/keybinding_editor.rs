//! Issue #200 (keybindings M2, DESIGN §5.2, Decisions 2/4/5): the pure
//! effective-binding-table and inline-rebind-capture core.
//!
//! Responsibilities (all GPUI-free, per the layering rule "pure-core
//! modules never import GPUI"):
//! - **Effective table projection** ([`effective_table`]): one row per
//!   [`keybindings::CATALOG`] action with its effective chords and the
//!   [`Source`] (built-in / preset / user) that owns each chord, using
//!   the same first-occurrence-wins precedence as
//!   [`keybindings::resolve`] (user > preset > built-in).
//! - **Inline capture state machine** ([`CaptureState`],
//!   [`capture_transition`], [`cancel_capture`]): the `Recording…`
//!   lifecycle — modifier-only presses continue the recording, a
//!   reserved app-level chord or a chord owned by another action is
//!   rejected inline (Decision 4: the row stays in `Recording…`), a
//!   free chord (or the capturing action's own chord) is accepted and
//!   exits the recording state.
//! - **Draft mutation** ([`apply_capture`], [`restore_action`]): the
//!   in-memory user-override draft operations the Settings table drives
//!   live; disk persistence is issue #201.
//!
//! Conflict rule (Decision 4, "prevents silent dead bindings"): a
//! captured chord is rejected when the effective map already assigns it
//! to a *different* action (any tier — the first-occurrence-wins
//! resolver would keep the existing owner for that chord in the
//! effective set) or when the chord is a reserved app-level global
//! (e.g. `ctrl-s` / `cmd-s` / `escape`, registered outside the editor
//! context and therefore never overridable from the editor map). The
//! capturing action's own chord is never a conflict: capturing it
//! re-asserts the action with a user-tier override (rebinding /
//! overriding an existing key). Escaping a blocked chord is therefore:
//! re-assert the owning action's chord elsewhere, remove the owner's
//! user overrides with [`restore_action`] (a shadowed key falls back
//! to preset / built-in deterministically), switch preset, or hand-edit
//! `keybindings.toml` — the documented deterministic escape paths, so
//! the conflict block never deadlocks an edit.
//!
//! Esc semantics: while a row records, Escape is routed through the
//! app's `CancelMenu` action path ([`cancel_capture`]), never through
//! [`capture_transition`] — a single Escape cancels the capture and a
//! second one closes the Settings overlay (DESIGN §5.2).

use std::borrow::Cow;

use crate::keybindings::{self, Binding, PresetId};

/// Which layer owns an effective chord — the SOURCE column's badge
/// vocabulary (DESIGN §5.2: `built-in` / `preset(<name>)` / `user`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    BuiltIn,
    Preset,
    User,
}

impl Source {
    /// The resolver precedence rank (higher wins); mirrors the layer
    /// ranks in [`keybindings::resolve`].
    pub fn rank(self) -> u8 {
        match self {
            Source::BuiltIn => 0,
            Source::Preset => 1,
            Source::User => 2,
        }
    }

    /// The badge label; `Preset` renders `preset(<name>)`.
    pub fn label(self, preset: Option<PresetId>) -> String {
        match self {
            Source::BuiltIn => "built-in".to_string(),
            Source::Preset => match preset {
                Some(preset) => format!("preset({})", preset.as_str()),
                None => "preset".to_string(),
            },
            Source::User => "user".to_string(),
        }
    }
}

/// One effective chord of an action with the layer that owns it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveChord {
    /// Keystroke in gpui parse syntax (`"ctrl-c"`).
    pub keys: String,
    /// The layer that currently owns this chord.
    pub source: Source,
}

/// One ACTION row of the effective table: a catalog action and every
/// chord the effective map assigns to it (multiple bindings render as
/// multiple chips).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveRow {
    /// Catalog action ID.
    pub action: String,
    /// The action's effective chords, sorted by keys for determinism.
    pub chords: Vec<EffectiveChord>,
}

impl EffectiveRow {
    /// The row's SOURCE badge: the highest-tier source among the row's
    /// chords (user > preset > built-in).
    pub fn row_source(&self) -> Source {
        self.chords
            .iter()
            .map(|chord| chord.source)
            .max_by_key(|source| source.rank())
            .unwrap_or(Source::BuiltIn)
    }
}

/// One layer of the precedence walk: `(rank, entries)` exactly like
/// [`keybindings::resolve`], so the effective table and the conflict
/// check agree with what the resolver registers. The preset table is
/// owned by the caller (it is computed per call).
fn layers<'a>(
    builtins: &'a [Binding],
    preset_table: &'a [Binding],
    user: &'a [Binding],
) -> [(u8, &'a [Binding]); 3] {
    [(2, user), (1, preset_table), (0, builtins)]
}

/// Project the effective table: first-occurrence-wins over
/// user > preset > built-in (the [`keybindings::resolve`] precedence),
/// then grouped per catalog action. An action without an effective
/// chord still gets a row (empty `chords`) so all 43 catalog actions
/// render.
pub fn effective_table(
    builtins: &[Binding],
    preset: PresetId,
    user: &[Binding],
) -> Vec<EffectiveRow> {
    // chord -> (action, source); first occurrence wins, later
    // duplicates are skipped exactly like the resolver does.
    let preset_table = keybindings::preset_bindings(preset);
    let mut owners: Vec<(String, String, Source)> = Vec::new();
    for (rank, entries) in layers(builtins, &preset_table, user) {
        let source = match rank {
            2 => Source::User,
            1 => Source::Preset,
            _ => Source::BuiltIn,
        };
        for entry in entries {
            let owned = owners
                .iter()
                .any(|(keys, _, _)| keys == &entry.keys && entry.context == keybindings::Context::Editor);
            if owned {
                continue;
            }
            owners.push((entry.keys.clone(), entry.action.to_string(), source));
        }
    }

    keybindings::CATALOG
        .iter()
        .map(|action| {
            let mut chords: Vec<EffectiveChord> = owners
                .iter()
                .filter(|(_, owner, _)| owner.as_str() == *action)
                .map(|(keys, _, source)| EffectiveChord {
                    keys: keys.clone(),
                    source: *source,
                })
                .collect();
            chords.sort_by(|a, b| a.keys.cmp(&b.keys));
            EffectiveRow {
                action: (*action).to_string(),
                chords,
            }
        })
        .collect()
}

/// The effective owner of a chord (action, source), if any. The
/// conflict check's lookup primitive.
pub fn effective_owner<'a>(
    table: &'a [EffectiveRow],
    keys: &str,
) -> Option<(&'a str, Source)> {
    for row in table {
        for chord in &row.chords {
            if chord.keys == keys {
                return Some((row.action.as_str(), chord.source));
            }
        }
    }
    None
}

/// A bare-modifier press (no key segment) never completes a capture
/// (DESIGN §5.2: "modifier-only chords are not accepted as bindings —
/// capture continues"). The check strips the canonical modifier prefix
/// run gpui's parser accepts; an empty remainder is modifier-only.
pub fn is_modifier_only(keys: &str) -> bool {
    let mut rest = keys;
    loop {
        let next = ["ctrl-", "alt-", "shift-", "fn-", "cmd-"]
            .iter()
            .find_map(|prefix| rest.strip_prefix(prefix));
        match next {
            Some(stripped) => rest = stripped,
            None => break,
        }
    }
    if rest.is_empty() {
        // Serialized modifier-only press (`"ctrl-"`, `"cmd-alt-"`).
        return true;
    }
    // Bare modifier name without a key segment (`"shift"`).
    matches!(rest, "ctrl" | "alt" | "shift" | "fn" | "cmd")
}

/// The inline capture lifecycle (DESIGN §5.2 states).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum CaptureState {
    #[default]
    Idle,
    /// The action ID whose key cell is recording.
    Recording(String),
}

impl CaptureState {
    /// The recording action, when a row is recording.
    pub fn recording(&self) -> Option<&str> {
        match self {
            CaptureState::Idle => None,
            CaptureState::Recording(action) => Some(action),
        }
    }
}

/// The result of feeding one keystroke to [`capture_transition`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureOutcome {
    /// A keystroke while idle — nothing to capture.
    Idle,
    /// The row stays in `Recording…` (modifier-only press, or a
    /// rejected chord: the hint carries the inline conflict text).
    Continue,
    /// Escape cancelled the recording without touching the draft.
    Cancelled,
    /// A chord the capture rejected; `owner` is the action (or the
    /// reserved app-level label) already using it.
    Conflict { owner: String },
    /// A free chord (or the action's own chord) accepted; the caller
    /// writes it into the draft via [`apply_capture`].
    Accepted { action: String, keys: String },
}

/// The capture state machine transition for one keystroke chord.
///
/// `reserved` carries the app-level global chords (key, label) that the
/// editor map can never override; an owner in [`effective_table`]
/// other than the capturing action rejects the chord (Decision 4).
/// Escape is deliberately *not* handled here: the app routes Escape
/// through `CancelMenu` into [`cancel_capture`] so one Escape cancels
/// the capture and a second closes the overlay.
pub fn capture_transition(
    state: &CaptureState,
    keys: &str,
    table: &[EffectiveRow],
    reserved: &[(String, String)],
) -> (CaptureState, CaptureOutcome) {
    let Some(action) = state.recording() else {
        return (CaptureState::Idle, CaptureOutcome::Idle);
    };
    if is_modifier_only(keys) {
        return (state.clone(), CaptureOutcome::Continue);
    }
    if keys == "escape" {
        // Escape cancels the recording without touching the draft. The
        // app routes Escape through `CancelMenu` into `cancel_capture`
        // (so one Escape never both cancels and closes); this branch
        // keeps the pure machine total and self-consistent.
        return (CaptureState::Idle, CaptureOutcome::Cancelled);
    }
    if let Some((_, label)) = reserved.iter().find(|(chord, _)| chord == keys) {
        return (
            state.clone(),
            CaptureOutcome::Conflict {
                owner: label.clone(),
            },
        );
    }
    match effective_owner(table, keys) {
        Some((owner, _)) if owner != action => (
            state.clone(),
            CaptureOutcome::Conflict {
                owner: owner.to_string(),
            },
        ),
        _ => (
            CaptureState::Idle,
            CaptureOutcome::Accepted {
                action: action.to_string(),
                keys: keys.to_string(),
            },
        ),
    }
}

/// Escape while recording cancels the capture (the `CancelMenu` path);
/// any other state is unchanged.
pub fn cancel_capture(state: &CaptureState) -> CaptureState {
    match state {
        CaptureState::Recording(_) => CaptureState::Idle,
        CaptureState::Idle => CaptureState::Idle,
    }
}

/// Write a captured chord into the in-memory user draft: an existing
/// user entry for the same `(action, keys)` is replaced in place
/// (re-asserting the action's own chord), otherwise the entry is
/// appended. No disk I/O — persistence is issue #201.
pub fn apply_capture(draft: &mut Vec<Binding>, action: &str, keys: &str) {
    draft.retain(|binding| {
        !(binding.action.as_ref() == action && binding.keys == keys)
    });
    draft.push(Binding {
        keys: keys.to_string(),
        action: Cow::Owned(action.to_string()),
        context: keybindings::Context::Editor,
    });
}

/// Per-action Restore: drop every user draft entry for the action, so
/// the resolver falls back to preset / built-in deterministically.
pub fn restore_action(draft: &mut Vec<Binding>, action: &str) {
    draft.retain(|binding| binding.action.as_ref() != action);
}

#[cfg(test)]
mod tests;