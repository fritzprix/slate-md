//! Tests split out of `src/keybindings.rs` (issue #223).

use super::*;

// --- catalog (REQ-001) -------------------------------------------------

#[test]
fn catalog_ids_are_unique() {
    let mut seen = std::collections::HashSet::new();
    for id in CATALOG {
        assert!(seen.insert(*id), "duplicate catalog ID {id:?}");
    }
}

/// Fidelity guard (the `theme.rs` precedent): every catalog ID is a
/// registered gpui-base action, so a rename in the pinned dependency
/// fails this test instead of silently shipping a dead catalog.
/// Registered names are namespace-qualified (`input::Copy`,
/// `ui::SelectLeft`), hence the suffix match.
#[test]
fn every_catalog_id_is_a_registered_gpui_base_action() {
    let registered: Vec<&str> = gpui::generate_list_of_all_registered_actions()
        .map(|action| action.name)
        .collect();
    assert!(
        !registered.is_empty(),
        "the gpui action registry is empty — inventory collected nothing"
    );
    for id in CATALOG {
        let namespaced = format!("::{id}");
        assert!(
            registered
                .iter()
                .any(|name| *name == *id || name.ends_with(&namespaced)),
            "catalog ID {id:?} is not a registered gpui-base action"
        );
    }
}
