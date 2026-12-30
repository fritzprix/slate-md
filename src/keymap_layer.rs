//! Issue #192 (keybindings M2, DESIGN C2): the GPUI-side keymap
//! application layer — the thin shell between the pure [`keybindings`]
//! decision core (C1) and the running `App`.
//!
//! Responsibilities (DESIGN C2):
//! - **Startup snapshot** ([`init`], called from `main.rs` right after
//!   the `cx.bind_keys` sweep and from the headless `seed_in` mirror):
//!   clone everything currently registered — the gpui-component/gpui-base
//!   built-ins plus the app-level bindings — once, and reuse it for
//!   every later rebuild (F2: gpui has no per-binding removal, only
//!   `clear_key_bindings` + re-registration).
//! - **Deterministic rebuild** ([`rebuild`]): `clear_key_bindings()` then
//!   re-register *snapshot → preset → user overrides* in that order, so
//!   registration order *is* the precedence semantics (gpui 0.3.0
//!   `keymap.rs`: same-depth ties go to the later binding — the issue
//!   #99 lesson). The resolved editor-context bindings are registered
//!   last, which is what makes them win over the app-level shortcuts
//!   (context `None` is treated as the deepest context) while the editor
//!   is focused, and lose outside it.
//! - **Dynamic construction**: runtime strings go through
//!   `KeyBinding::load` (never `KeyBinding::new`, which requires
//!   `&'static str` and panics on parse error), with the action resolved
//!   from gpui's registered-action inventory by catalog ID.
//! - **Live switching / reload** ([`set_preset`], [`reload`]): the
//!   Settings Keybindings rows drive these; the startup snapshot is
//!   reused, so switching twice in one session converges to the same
//!   state (no stale bindings — headless-tested).
//!
//! The load result (preset, user bindings) and the rendered warning list
//! live in a module-level [`LastState`], mirroring the `theme`/`theme_manage`
//! static-slot precedent; [`SlateApp::new`] seeds its settings fields
//! from [`active_preset`] / [`active_warnings`] after [`init`] ran.
//!
//! First-run regression (F6): with no `keybindings.toml` the load is the
//! silent default, the preset table is empty, and the rebuild re-registers
//! exactly the startup snapshot — byte-identical keymap.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{App, KeyBinding, KeyBindingContextPredicate, Keystroke};

use crate::keybindings::{self, Binding, LoadResult, PresetId, Warning};
use crate::recent;

/// The last applied load state (DESIGN: "the snapshot is taken once at
/// startup and reused"; only the preset selection and the file contents
/// change at runtime).
#[derive(Default)]
struct LastState {
    /// The most recent [`keybindings::load_with_validator`] outcome —
    /// `Default`/empty until [`init`] runs.
    load: LoadResult,
    /// File-level warnings plus the resolver's duplicate warnings for
    /// the current preset — what the Settings warnings row renders.
    warnings: Vec<Warning>,
    /// Issue #200 (M2, Decision 3): the in-memory user-override draft
    /// the Settings keybinding table edits live. Seeded from the load
    /// and reset by [`reload`]; disk persistence is #201, so this slot
    /// is the only place unsaved rebinding edits live.
    draft: Vec<Binding>,
    /// Issue #201 (M3, DESIGN Decision 3): the user bindings at the
    /// last save/load point — the dirty baseline. [`is_dirty`] compares
    /// the draft against it; [`save`] advances it on a successful
    /// write; [`discard`] reverts the draft back to it. Seeded from the
    /// load by [`init`] and re-seeded by [`reload`].
    saved_user: Vec<Binding>,
}

thread_local! {
    /// The startup snapshot of the whole keymap (component built-ins +
    /// app bindings), taken once by [`init`] and reused by every
    /// rebuild.
    ///
    /// `thread_local` rather than a `Mutex` static: `KeyBinding` holds
    /// an `Rc<KeyBindingContextPredicate>`, so it is not `Send` and
    /// cannot live behind a shared `Mutex`. gpui's `App` is strictly
    /// single-threaded (every `cx.update` closure runs on the owning
    /// executor / main thread), so a per-thread slot sees exactly the
    /// state a shared static would — and each `#[gpui::test]`'s
    /// executor thread gets its own slot, re-seeded by the headless
    /// `seed_in` mirror.
    static SNAPSHOT: RefCell<Vec<KeyBinding>> = RefCell::new(Vec::new());

    /// This thread's applied load state — see [`LastState`].
    static LAST: RefCell<LastState> = RefCell::new(LastState::default());
}

/// Startup wiring (`main.rs`, after `gpui_component::init` and the app
/// `bind_keys` sweep; the headless `seed_in` mirrors this): snapshot the
/// keymap, load `<config>/keybindings.toml` with the real
/// `Keystroke::parse_with_os` validator (exact gpui parity, DESIGN C1),
/// compute the warning list against the built-in layer, and register the
/// resolved preset + user bindings **last** (the issue #99 tie-break).
pub fn init(cx: &mut App) {
    let snapshot: Vec<KeyBinding> = cx.key_bindings().borrow().bindings().cloned().collect();
    let load = load_config(cx);
    let builtins = snapshot_to_pure(&snapshot);
    let warnings = merged_warnings(&load.warnings, &builtins, load.preset, &load.user_bindings);
    SNAPSHOT.with(|slot| *slot.borrow_mut() = snapshot.clone());
    let draft = load.user_bindings.clone();
    LAST.with(|slot| {
        *slot.borrow_mut() = LastState {
            load,
            warnings,
            // Issue #201: the load point is the dirty baseline — a
            // freshly loaded file is never dirty.
            saved_user: draft.clone(),
            draft,
        }
    });
    rebuild(cx);
    // Issue #193 (keybindings M3): register the vim preset's keystroke
    // interceptor. This is the single startup hook both `main.rs` and
    // the headless `seed_in` mirror run, and the interceptor's C3
    // guards make it inert unless the Vim preset is active — so an
    // unconditional registration is safe for every preset.
    crate::app::vim_mode::register(cx);
    crate::app::keybinding_table::register(cx);
}

/// Apply `preset` live (the Settings preset-row path): update the stored
/// selection, recompute the warning list against the new preset, and
/// rebuild. The user bindings are the ones from the last load — the file
/// is only re-read by [`reload`], never implicitly here.
pub fn set_preset(preset: PresetId, cx: &mut App) {
    let builtins = snapshot_to_pure(&SNAPSHOT.with(|slot| slot.borrow().clone()));
    let user = LAST.with(|slot| {
        let mut last = slot.borrow_mut();
        last.load.preset = preset;
        last.warnings = merged_warnings(
            &last.load.warnings,
            &builtins,
            preset,
            &last.draft,
        );
        last.draft.clone()
    });
    rebuild_with(cx, preset, &user);
}

/// Re-read `<config>/keybindings.toml` from disk and re-apply live (the
/// Settings `Reload` row path): a hand-edited file — new preset, new
/// overrides, new warnings — takes effect without a restart. The
/// file's `preset` field wins over the in-session selection.
pub fn reload(cx: &mut App) {
    let load = load_config(cx);
    let builtins = snapshot_to_pure(&SNAPSHOT.with(|slot| slot.borrow().clone()));
    let warnings = merged_warnings(&load.warnings, &builtins, load.preset, &load.user_bindings);
    let (preset, user) = (load.preset, load.user_bindings.clone());
    LAST.with(|slot| {
        *slot.borrow_mut() = LastState {
            load,
            warnings,
            draft: user.clone(),
            // Issue #201: a reload re-seeds both the draft and the
            // baseline from the file — the state is clean after it.
            saved_user: user.clone(),
        }
    });
    rebuild_with(cx, preset, &user);
}

/// The active preset — the Settings panel seeds its active mark from
/// this at startup (after [`init`] ran).
pub fn active_preset() -> PresetId {
    LAST.with(|slot| slot.borrow().load.preset)
}

/// The rendered warning list (file-level warnings, then resolver
/// duplicates) for the current state.
pub fn active_warnings() -> Vec<Warning> {
    LAST.with(|slot| slot.borrow().warnings.clone())
}

/// Issue #200 (M2, Decision 3): the in-memory user-override draft the
/// Settings keybinding table edits live — never the file contents
/// (persistence is #201).
pub fn active_user_bindings() -> Vec<Binding> {
    LAST.with(|slot| slot.borrow().draft.clone())
}

/// Replace the in-memory user draft and rebuild live (the capture /
/// Restore path): warnings are recomputed against the new draft so the
/// Settings footer count stays truthful.
pub fn set_user_bindings(user: Vec<Binding>, cx: &mut App) {
    let preset = active_preset();
    LAST.with(|slot| {
        let mut last = slot.borrow_mut();
        last.draft = user.clone();
        let builtins = snapshot_to_pure(&SNAPSHOT.with(|s| s.borrow().clone()));
        last.warnings = merged_warnings(&last.load.warnings, &builtins, preset, &user);
    });
    rebuild_with(cx, preset, &user);
}

/// One captured chord → the draft (+ live rebuild). The Settings
/// capture path's single write entry point.
pub fn apply_user_binding(action: &str, keys: &str, cx: &mut App) {
    let mut user = active_user_bindings();
    crate::keybinding_editor::apply_capture(&mut user, action, keys);
    set_user_bindings(user, cx);
}

/// Per-action Restore → drop the action's user overrides (+ live
/// rebuild); the resolver falls back to preset / built-in.
pub fn restore_user_bindings(action: &str, cx: &mut App) {
    let mut user = active_user_bindings();
    crate::keybinding_editor::restore_action(&mut user, action);
    set_user_bindings(user, cx);
}

/// Issue #201 (M3, DESIGN Decision 3): whether the live user draft
/// differs from the last save/load point. The preset is deliberately
/// **not** part of the dirty state: the Settings preset row persists
/// it immediately through [`keybindings::save_preset`] (the M2
/// contract, kept as-is), so a preset switch alone never prompts.
pub fn is_dirty() -> bool {
    LAST.with(|slot| {
        let last = slot.borrow();
        last.draft != last.saved_user
    })
}

/// Issue #201 (M3): the explicit-save write — persist the live draft
/// and the active preset to `<config>/keybindings.toml` via
/// [`keybindings::save_bindings`] (toml_edit round-trip: comments,
/// document order, and formatting survive). On success the saved
/// baseline advances to the draft (dirty → clean). On failure nothing
/// is written and the baseline stays put: the file is left untouched
/// (corrupt contents stay recoverable by hand) and the dirty state is
/// kept for retry.
pub fn save() -> Result<(), String> {
    let dir = recent::config_dir()
        .ok_or_else(|| "config directory unavailable".to_string())?;
    let (preset, draft) = LAST.with(|slot| {
        let last = slot.borrow();
        (last.load.preset, last.draft.clone())
    });
    keybindings::save_bindings(&dir, preset, &draft)?;
    LAST.with(|slot| {
        let mut last = slot.borrow_mut();
        last.saved_user = draft;
    });
    Ok(())
}

/// Issue #201 (M3): discard the live draft back to the last
/// saved/loaded user bindings and rebuild live — the Discard arm of
/// the close/reload Save-Discard prompt (DESIGN Decision 3: no staged
/// edit is ever lost silently, but Discard drops it deliberately).
pub fn discard(cx: &mut App) {
    let saved = LAST.with(|slot| slot.borrow().saved_user.clone());
    set_user_bindings(saved, cx);
}

/// The effective binding table the Settings table renders (issue #200
/// scope: one row per catalog action with effective chords + sources).
pub fn effective_rows() -> Vec<crate::keybinding_editor::EffectiveRow> {
    let builtins = snapshot_to_pure(&SNAPSHOT.with(|slot| slot.borrow().clone()));
    crate::keybinding_editor::effective_table(
        &builtins,
        active_preset(),
        &active_user_bindings(),
    )
}

/// The app-level global chords (registered outside every key context)
/// the editor map can never override — the capture conflict check's
/// reserved list (`ctrl-s` / `cmd-s` / `escape` …), as
/// `(keys, action label)` pairs.
pub fn reserved_app_chords() -> Vec<(String, String)> {
    SNAPSHOT
        .with(|slot| {
            slot.borrow()
                .iter()
                .filter_map(|binding| {
                    if binding.predicate().is_some() {
                        return None;
                    }
                    let keys = binding
                        .keystrokes()
                        .iter()
                        .map(|keystroke| keystroke_to_string(keystroke.inner()))
                        .collect::<Vec<_>>()
                        .join(" ");
                    if keys.is_empty() {
                        return None;
                    }
                    Some((keys, strip_namespace(binding.action().name()).to_string()))
                })
                .collect()
        })
}

/// `clear_key_bindings()` + re-register *snapshot → preset → user*.
fn rebuild(cx: &mut App) {
    let (preset, user) = LAST.with(|slot| {
        let last = slot.borrow();
        (last.load.preset, last.draft.clone())
    });
    rebuild_with(cx, preset, &user);
}

/// The registration body shared by [`rebuild`] and [`set_preset`]:
/// clear, re-register the snapshot, then the preset + user bindings.
fn rebuild_with(cx: &mut App, preset: PresetId, user: &[Binding]) {
    let snapshot = SNAPSHOT.with(|slot| slot.borrow().clone());
    cx.clear_key_bindings();
    cx.bind_keys(snapshot.iter().cloned());
    // Register the *deduplicated* preset + user layers from the
    // resolver (REQ-001 first-occurrence-wins, D6): gpui's keymap is
    // last-wins, so chaining the raw layers would execute the *last*
    // duplicate `(keys, context)` entry at runtime while
    // [`merged_warnings`] reports the *first* as kept — an inversion.
    // The built-in layer is registered separately above (the startup
    // snapshot), so the resolver runs with an empty built-in input
    // here; the duplicate warnings are the display surface's job —
    // [`merged_warnings`] resolves against the real snapshot at
    // `init`/`set_preset`/`reload` time.
    let mut dynamic: Vec<KeyBinding> = Vec::new();
    for binding in keybindings::resolve(&[], preset, user).bindings {
        if let Some(loaded) = dynamic_binding(&binding, cx) {
            dynamic.push(loaded);
        }
    }
    if !dynamic.is_empty() {
        // Registered last → highest precedence on a same-depth tie
        // (gpui 0.3.0 `keymap.rs` precedence order) → the editor-context
        // bindings win over the app-level shortcuts while the editor is
        // focused (DESIGN C2 "Collision behavior").
        cx.bind_keys(dynamic);
    }
}

/// Load `<config>/keybindings.toml` with the real gpui keystroke parser
/// (DESIGN C1: C2 injects `gpui::Keystroke::parse` "to guarantee exact
/// parity with gpui 0.3.0"). Chords stay rejected (OQ-01 deferral — the
/// M1 stub forbids whitespace too): the whole string must parse as one
/// keystroke. An unresolvable config dir degrades to the silent default
/// (first-run contract, F6).
fn load_config(cx: &App) -> LoadResult {
    let Some(dir) = recent::config_dir() else {
        return LoadResult::default();
    };
    let os = cx.platform_info().os;
    keybindings::load_with_validator(&dir, move |keys| {
        !keys.is_empty()
            && !keys.chars().any(char::is_whitespace)
            && Keystroke::parse_with_os(keys, os).is_ok()
    })
}

/// The file-level warnings followed by the resolver's duplicate warnings
/// for the given preset (one [`Warning::DuplicateBinding`] per skipped
/// lower-precedence loser — the built-in layer included, so a user
/// override that shadows a built-in keystroke is surfaced too).
fn merged_warnings(
    load_warnings: &[Warning],
    builtins: &[Binding],
    preset: PresetId,
    user: &[Binding],
) -> Vec<Warning> {
    let resolved = keybindings::resolve(builtins, preset, user);
    let mut warnings = load_warnings.to_vec();
    warnings.extend(resolved.warnings);
    warnings
}

/// Convert the startup snapshot into the pure module's built-in layer:
/// every keymap binding in the editor (`"Input"`) context, with its
/// keystrokes re-serialized into gpui parse syntax and the action
/// namespace stripped (`"input::Copy"` → `"Copy"`). Bindings in other
/// contexts (menus, lists, ...) are not part of the v1 context space
/// (`Context::Editor` only) and do not participate in duplicate
/// detection.
fn snapshot_to_pure(snapshot: &[KeyBinding]) -> Vec<Binding> {
    snapshot
        .iter()
        .filter_map(|binding| {
            let predicate = binding.predicate()?;
            if predicate.to_string() != keybindings::Context::Editor.as_str() {
                return None;
            }
            let keys = binding
                .keystrokes()
                .iter()
                .map(|keystroke| keystroke_to_string(keystroke.inner()))
                .collect::<Vec<_>>()
                .join(" ");
            Some(Binding {
                keys,
                action: strip_namespace(binding.action().name()).into(),
                context: keybindings::Context::Editor,
            })
        })
        .collect()
}

/// Re-serialize a [`Keystroke`] into gpui parse syntax (`"ctrl-k"`,
/// `"cmd-left"`): the modifier run in the canonical order gpui's parser
/// accepts (`ctrl`/`alt`/`shift`/`fn`/`cmd`), then the key. `Keystroke`
/// has no `Display` in 0.3.0, hence the explicit form. `pub(crate)`:
/// the issue #200 capture UI serializes intercepted keystrokes with
/// the same canonical form.
pub(crate) fn keystroke_to_string(keystroke: &Keystroke) -> String {
    let mut out = String::new();
    if keystroke.modifiers.control {
        out.push_str("ctrl-");
    }
    if keystroke.modifiers.alt {
        out.push_str("alt-");
    }
    if keystroke.modifiers.shift {
        out.push_str("shift-");
    }
    if keystroke.modifiers.function {
        out.push_str("fn-");
    }
    if keystroke.modifiers.platform {
        out.push_str("cmd-");
    }
    out.push_str(&keystroke.key);
    out
}

/// Drop the registration namespace from an action name
/// (`"input::Copy"` → `"Copy"`; bare names pass through).
fn strip_namespace(name: &str) -> &str {
    match name.rfind("::") {
        Some(ix) => &name[ix + 2..],
        None => name,
    }
}

/// Build one runtime [`Binding`] into a gpui [`KeyBinding`]: the action
/// comes from gpui's registered-action inventory by catalog ID (the
/// loader already validated it against [`keybindings::CATALOG`], so a
/// miss here is belt-and-braces and skips the entry), and the dynamic
/// strings go through `KeyBinding::load` — never `KeyBinding::new`
/// (DESIGN C2: `new` requires `&'static str` and panics on parse
/// error).
fn dynamic_binding(binding: &Binding, cx: &App) -> Option<KeyBinding> {
    let action = registered_action(&binding.action)?;
    let predicate = Rc::new(KeyBindingContextPredicate::parse(binding.context.as_str()).ok()?);
    KeyBinding::load(&binding.keys, action, Some(predicate), false, None, cx).ok()
}

/// Look a catalog action ID up in gpui's registered-action inventory.
/// Registered names are namespace-qualified (`input::Copy`,
/// `ui::SelectLeft`), so a bare ID matches `input::<id>` first, then
/// any other `::<id>` suffix deterministically (inventory order).
fn registered_action(id: &str) -> Option<Box<dyn gpui::Action>> {
    let namespaced_input = format!("input::{id}");
    let mut fallback: Option<Box<dyn gpui::Action>> = None;
    for data in gpui::generate_list_of_all_registered_actions() {
        let built = if data.name == id || data.name == namespaced_input {
            return (data.build)(serde_json::json!({})).ok();
        } else if data.name.ends_with(&format!("::{id}")) {
            (data.build)(serde_json::json!({})).ok()
        } else {
            continue;
        };
        if fallback.is_none() {
            fallback = built;
        }
    }
    fallback
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{OperatingSystem, TestAppContext};

    gpui::actions!(keymap_layer_tests, [TestAction]);

    /// The serialization round-trips through gpui's own parser, so the
    /// built-in layer's `(keys, context)` tuples compare equal to a
    /// user file's `"ctrl-k"` strings.
    #[test]
    fn keystroke_to_string_round_trips_gpui_syntax() {
        for keys in [
            "ctrl-k",
            "cmd-left",
            "shift-cmd-e",
            "ctrl-alt-right",
            "a",
            "escape",
        ] {
            let os = OperatingSystem::Linux;
            let parsed = Keystroke::parse_with_os(keys, os).expect("test key must parse");
            let serialized = keystroke_to_string(&parsed);
            assert_eq!(serialized, keys);
            let reparsed = Keystroke::parse_with_os(&serialized, os).expect("re-parse");
            assert_eq!(reparsed, parsed);
        }
    }

    #[test]
    fn strip_namespace_drops_the_prefix() {
        assert_eq!(strip_namespace("input::Copy"), "Copy");
        assert_eq!(strip_namespace("ui::SelectLeft"), "SelectLeft");
        assert_eq!(strip_namespace("slate_md::OpenFolder"), "OpenFolder");
        assert_eq!(strip_namespace("Copy"), "Copy");
    }

    /// Only the editor-context bindings become the pure built-in
    /// layer; app-level (context `None`) and foreign contexts stay out.
    #[test]
    fn snapshot_to_pure_keeps_only_editor_context_bindings() {
        let snapshot = vec![
            KeyBinding::new("ctrl-k", TestAction, Some("Input")),
            KeyBinding::new("ctrl-o", TestAction, None),
            KeyBinding::new("shift-cmd-e", TestAction, Some("Editor")),
        ];
        let pure = snapshot_to_pure(&snapshot);
        assert_eq!(pure.len(), 1);
        assert_eq!(pure[0].keys, "ctrl-k");
        assert_eq!(pure[0].action.as_ref(), "TestAction");
        assert_eq!(pure[0].context, keybindings::Context::Editor);
    }

    /// The inventory lookup resolves catalog IDs by namespace-qualified
    /// name and misses cleanly on unknown ones.
    #[test]
    fn registered_action_finds_catalog_ids() {
        let action = registered_action("DeleteToEndOfLine").expect("catalog ID resolves");
        assert!(
            action.name().ends_with("::DeleteToEndOfLine"),
            "got {}",
            action.name()
        );
        assert!(registered_action("NoSuchActionAnywhere").is_none());
    }

    /// The rendered warning list is the file-level warnings followed by
    /// the resolver's duplicates (built-in layer included).
    #[test]
    fn merged_warnings_puts_file_warnings_first() {
        let load_warnings = vec![Warning::FileUnreadable];
        let builtins = vec![Binding::new("ctrl-k", "DeleteToEndOfLine")];
        let user = vec![Binding::new("ctrl-k", "Copy")];
        let merged = merged_warnings(&load_warnings, &builtins, PresetId::Default, &user);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0], Warning::FileUnreadable);
        assert!(
            matches!(&merged[1], Warning::DuplicateBinding { keys, .. } if keys == "ctrl-k"),
            "got {:?}",
            merged[1]
        );
    }

    /// The dynamic construction path: a catalog ID becomes a real
    /// `KeyBinding` in the `"Input"` context via `KeyBinding::load`.
    #[gpui::test]
    fn dynamic_binding_loads_with_editor_context(cx: &mut TestAppContext) {
        cx.update(|app| {
            let binding = Binding::new("ctrl-k", "DeleteToEndOfLine");
            let loaded = dynamic_binding(&binding, app).expect("catalog action builds");
            assert_eq!(
                loaded.predicate().map(|p| p.to_string()),
                Some("Input".to_string())
            );
            assert_eq!(loaded.keystrokes().len(), 1);
            assert!(loaded.action().name().ends_with("::DeleteToEndOfLine"));
        });
    }

    /// G1 regression (REQ-001 / D6): duplicate `(keys, context)` user
    /// entries are deduplicated by the resolver *before* registration —
    /// the first occurrence is what runs, matching what
    /// [`merged_warnings`] reports as kept. gpui's keymap is
    /// last-wins, so chaining the raw layers would execute the *last*
    /// duplicate instead and invert the reported winner.
    #[gpui::test]
    fn rebuild_registers_first_duplicate_user_entry(cx: &mut TestAppContext) {
        let user = vec![
            Binding::new("ctrl-k", "Copy"),
            Binding::new("ctrl-k", "Paste"),
        ];
        cx.update(|app| {
            // `rebuild_with` clears the keymap and re-registers the
            // (empty in tests) snapshot plus the resolved dynamic
            // layers, so every `"Input"`-context `ctrl-k` entry left
            // is one this rebuild placed.
            rebuild_with(app, PresetId::Default, &user);
            let registered: Vec<String> = app
                .key_bindings()
                .borrow()
                .bindings()
                .filter(|b| {
                    b.predicate().map(|p| p.to_string()).as_deref() == Some("Input")
                        && b.keystrokes()
                            .iter()
                            .any(|k| keystroke_to_string(k.inner()) == "ctrl-k")
                })
                .map(|b| b.action().name().to_string())
                .collect();
            assert_eq!(
                registered.len(),
                1,
                "exactly one duplicate may survive dedup: {registered:?}"
            );
            assert!(
                registered[0].ends_with("::Copy"),
                "the first occurrence must win (REQ-001): {registered:?}"
            );
        });
    }

    /// Issue #201 (M3, DESIGN Decision 3): the dirty-state transitions.
    /// A draft edit marks the layer dirty without touching the disk;
    /// `save` persists the draft + preset and advances the baseline
    /// (dirty → clean); `discard` reverts the live draft back to the
    /// baseline (dirty → clean, the staged edit is dropped).
    #[gpui::test]
    fn dirty_save_discard_transitions(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("slate-md-kml-dirty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        recent::set_config_dir_override(Some(dir.clone()));
        cx.update(|app| {
            // A freshly seeded layer: the empty draft matches the
            // empty baseline.
            assert!(!is_dirty(), "a clean layer starts clean");

            // A captured edit is dirty — and writes nothing yet.
            apply_user_binding("Copy", "ctrl-k", app);
            assert!(is_dirty(), "a draft edit marks the layer dirty");
            assert!(
                !dir.join(keybindings::FILE_NAME).exists(),
                "no file write before the explicit save"
            );

            // The explicit save persists draft + preset and clears
            // the dirty state.
            save().expect("the save succeeds");
            assert!(!is_dirty(), "save clears the dirty state");
            let text = std::fs::read_to_string(dir.join(keybindings::FILE_NAME)).unwrap();
            assert!(text.contains("ctrl-k") && text.contains("Copy"), "{text}");
            assert!(text.contains("preset = "), "{text}");

            // A second edit is dirty again; Discard reverts it to the
            // saved baseline live.
            apply_user_binding("Paste", "ctrl-j", app);
            assert!(is_dirty());
            discard(app);
            assert!(!is_dirty(), "discard reverts to the baseline");
            let user = active_user_bindings();
            assert!(
                user.iter()
                    .any(|b| b.keys == "ctrl-k" && b.action.as_ref() == "Copy"),
                "the saved override stays live: {user:?}"
            );
            assert!(
                !user.iter().any(|b| b.keys == "ctrl-j"),
                "the discarded edit is gone: {user:?}"
            );
            // The disk still carries the saved state (discard never
            // writes).
            let text = std::fs::read_to_string(dir.join(keybindings::FILE_NAME)).unwrap();
            assert!(!text.contains("ctrl-j"), "{text}");
        });
        recent::set_config_dir_override(None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
