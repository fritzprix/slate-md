//! Issue #126: the explorer inline search (folder-scoped filter,
//! content scan, snapshot restore, no-match report).

use super::explorer::leak_selector;
use super::explorer_context_menu::right_click_probe;
use super::helpers::{click_center, draw_frame, seed, unique_temp_dir};
use crate::ModeRendered;
use crate::app::{SEARCH_SCAN_DEBOUNCE, SlateApp};
use crate::view_mode::ViewMode;
use gpui::{Entity, TestAppContext, VisualTestContext};
use std::fs;
use std::path::Path;
use std::time::Duration;

// ---------------------------------------------------------------------------
// Issue #126: the explorer inline search (design §5.4, decision #5) —
// the context menu's Search entry opens a filter input; typing prunes
// the tree to name matches (folders containing matches auto-expand)
// and scans Markdown contents for the "matches in files" section.
// Clicking a hit opens the file and moves the caret to the line.
// Escape closes the filter and restores the pre-search expansion.
// ---------------------------------------------------------------------------

/// The shared issue #126 fixture: `spec.md` (name + content match),
/// `other.md` (no match), and `docs/inner-spec.md` (a name match
/// inside a folder that starts collapsed, plus a content match).
fn seed_search_workspace(dir: &Path) {
    fs::create_dir_all(dir.join("docs")).unwrap();
    fs::write(dir.join("spec.md"), "alpha\nspec beta\n").unwrap();
    fs::write(dir.join("other.md"), "gamma\n").unwrap();
    fs::write(dir.join("docs/inner-spec.md"), "delta\nspec inside\n").unwrap();
}

/// Sets the workspace root through the shell's real entry point and
/// waits for the background tree scan to settle.
fn set_root(app: &Entity<SlateApp>, cx: &mut VisualTestContext, dir: &Path) {
    cx.update(|_, app_cx| {
        let target = dir.to_path_buf();
        app.update(app_cx, |this, cx| this.set_workspace_root(target, cx));
    });
    cx.run_until_parked();
}

/// Opens the search through the real context-menu path: right-click
/// `row_selector`, then click the Search entry. The menu's Search
/// scope is the clicked folder (file rows act on their parent).
fn open_search_via_menu(
    app: &Entity<SlateApp>,
    cx: &mut VisualTestContext,
    row_selector: &'static str,
) {
    right_click_probe(cx, row_selector);
    draw_frame(app, cx);
    click_center(cx, "context-menu-search");
    draw_frame(app, cx);
}

/// Advances past the scan debounce and lets the wake land.
fn settle_search_scan(cx: &mut VisualTestContext) {
    cx.background_executor
        .advance_clock(SEARCH_SCAN_DEBOUNCE + Duration::from_millis(50));
    cx.run_until_parked();
}

/// The Search entry opens the filter row scoped to the clicked folder,
/// with the pre-search expansion snapshot captured (only the root
/// starts expanded — issue #7) and an empty query.
#[gpui::test]
fn search_entry_opens_the_filter_scoped_to_the_clicked_folder(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(SlateApp::new);
    let dir = unique_temp_dir("ws126-open");
    seed_search_workspace(&dir);
    set_root(&app, cx, &dir);
    draw_frame(&app, cx);

    let docs = leak_selector(format!("folder-row-{}", dir.join("docs").display()));
    right_click_probe(cx, docs);
    draw_frame(&app, cx);
    click_center(cx, "context-menu-search");
    draw_frame(&app, cx);

    assert!(
        cx.debug_bounds("explorer-search-input-row").is_some(),
        "the filter row opened"
    );
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        let search = shell.explorer_search.as_ref().expect("search is open");
        assert_eq!(
            search.scope,
            dir.join("docs"),
            "the clicked folder scopes it"
        );
        assert_eq!(
            search.expanded_snapshot.len(),
            1,
            "the snapshot is captured"
        );
        assert!(search.expanded_snapshot.contains(&dir));
        assert!(search.query.is_empty());
        assert!(search.hits.is_empty());
        assert!(!search.scanning);
    });

    fs::remove_dir_all(&dir).ok();
}

/// Typing prunes the tree to name matches — the folder holding a name
/// match auto-expands over the snapshot — and the debounced content
/// scan lists one hit per matching line, subdirectory files before the
/// root's own (display order), capped per file and in total.
#[gpui::test]
fn search_filter_prunes_the_tree_and_scans_file_contents(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(SlateApp::new);
    let dir = unique_temp_dir("ws126-filter");
    seed_search_workspace(&dir);
    set_root(&app, cx, &dir);
    draw_frame(&app, cx);

    // Right-clicking a file row scopes Search to its parent folder —
    // here the workspace root, so the whole tree is in scope.
    let spec_row = leak_selector(format!("file-row-{}", dir.join("spec.md").display()));
    open_search_via_menu(&app, cx, spec_row);
    assert!(
        cx.debug_bounds("explorer-search-input-row").is_some(),
        "the filter row opened"
    );
    cx.update(|_, app_cx| {
        assert_eq!(
            app.read(app_cx).explorer_search.as_ref().unwrap().scope,
            dir,
            "a file row's Search scopes to its parent folder"
        );
    });

    // Typing prunes the tree: name matches stay, everything else goes,
    // and the folder holding a name match auto-expands. While the scan
    // debounces, the section shows its loading row.
    cx.simulate_input("spec");
    draw_frame(&app, cx);
    let inner_row = leak_selector(format!(
        "file-row-{}",
        dir.join("docs").join("inner-spec.md").display()
    ));
    let other_row = leak_selector(format!("file-row-{}", dir.join("other.md").display()));
    let spec_file_row = leak_selector(format!("file-row-{}", dir.join("spec.md").display()));
    assert!(cx.debug_bounds(spec_file_row).is_some(), "spec.md stays");
    assert!(cx.debug_bounds(other_row).is_none(), "other.md is pruned");
    assert!(
        cx.debug_bounds(inner_row).is_some(),
        "the folder holding a name match auto-expands"
    );
    assert!(cx.debug_bounds("search-matches-header").is_some());
    assert!(cx.debug_bounds("search-scan-loading").is_some());

    // Past the debounce the content scan lands.
    settle_search_scan(cx);
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("search-matches-header").is_some(),
        "the section header shows"
    );
    let hit0 = leak_selector("search-hit-0".to_string());
    let hit1 = leak_selector("search-hit-1".to_string());
    let hit2 = leak_selector("search-hit-2".to_string());
    assert!(cx.debug_bounds(hit0).is_some(), "the first hit renders");
    assert!(cx.debug_bounds(hit1).is_some(), "the second hit renders");
    assert!(cx.debug_bounds(hit2).is_none(), "exactly two hits here");
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        let search = shell.explorer_search.as_ref().unwrap();
        assert!(!search.scanning, "the scan settled");
        assert_eq!(search.hits.len(), 2);
        // Subdirectory files come first — the tree's display order.
        assert_eq!(search.hits[0].path, dir.join("docs").join("inner-spec.md"));
        assert_eq!(search.hits[0].line, 2);
        assert_eq!(search.hits[0].context, "spec inside");
        assert_eq!(search.hits[1].path, dir.join("spec.md"));
        assert_eq!(search.hits[1].line, 2);
        assert_eq!(search.hits[1].context, "spec beta");
        // The auto-expansion covers the snapshot, never replaces it.
        assert!(shell.expanded.contains(&dir.join("docs")));
        assert!(shell.expanded.contains(&dir));
    });

    fs::remove_dir_all(&dir).ok();
}

/// Clearing the filter query restores the pre-search expansion
/// snapshot verbatim (issue #126: "clearing the query ... restores
/// the original tree and expansion state"): the auto-expanded folder
/// collapses again, the unfiltered tree renders over the user's
/// chevrons, and the matches section goes idle.
#[gpui::test]
fn clearing_the_filter_restores_the_expansion_snapshot(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(SlateApp::new);
    let dir = unique_temp_dir("ws126-clear");
    seed_search_workspace(&dir);
    set_root(&app, cx, &dir);
    draw_frame(&app, cx);

    // Right-clicking a file row scopes Search to its parent folder —
    // here the workspace root, so the whole tree is in scope.
    let spec_row = leak_selector(format!("file-row-{}", dir.join("spec.md").display()));
    open_search_via_menu(&app, cx, spec_row);

    // Typing prunes the tree; the folder holding a name match
    // auto-expands over the snapshot (only the root starts expanded).
    cx.simulate_input("spec");
    settle_search_scan(cx);
    draw_frame(&app, cx);
    let inner_row = leak_selector(format!(
        "file-row-{}",
        dir.join("docs").join("inner-spec.md").display()
    ));
    assert!(
        cx.debug_bounds(inner_row).is_some(),
        "the auto-expanded folder shows its match"
    );
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert!(
            shell.expanded.contains(&dir.join("docs")),
            "the auto-expansion is live"
        );
    });

    // Clearing the query through the real keystroke path.
    cx.simulate_keystrokes("backspace backspace backspace backspace");
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        let search = shell.explorer_search.as_ref().expect("search stays open");
        assert!(search.query.is_empty(), "the filter is cleared");
        assert!(search.hits.is_empty(), "the stale hits are cleared");
        assert!(!search.scanning);
        // The expansion state is the pre-search snapshot verbatim:
        // only the root — the auto-expanded folder collapsed.
        assert_eq!(shell.expanded.len(), 1, "the snapshot is restored");
        assert!(shell.expanded.contains(&dir));
        assert!(!shell.expanded.contains(&dir.join("docs")));
    });
    draw_frame(&app, cx);
    let other_row = leak_selector(format!("file-row-{}", dir.join("other.md").display()));
    assert!(
        cx.debug_bounds(inner_row).is_none(),
        "the collapsed folder hides its children"
    );
    assert!(
        cx.debug_bounds(other_row).is_some(),
        "the unfiltered tree is back"
    );
    assert!(
        cx.debug_bounds("explorer-search-section-idle").is_some(),
        "the matches section goes idle"
    );

    fs::remove_dir_all(&dir).ok();
}

/// Clicking a hit opens its file and moves the editor caret to the
/// matching line; a hit opened from Full Rendered switches to Split
/// Edit first so the caret is on screen. The search stays open for
/// further hits.
#[gpui::test]
fn search_hit_opens_the_file_and_moves_the_caret(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(SlateApp::new);
    let dir = unique_temp_dir("ws126-hit");
    seed_search_workspace(&dir);
    set_root(&app, cx, &dir);
    draw_frame(&app, cx);

    let spec_row = leak_selector(format!("file-row-{}", dir.join("spec.md").display()));
    open_search_via_menu(&app, cx, spec_row);
    cx.simulate_input("spec");
    draw_frame(&app, cx);
    settle_search_scan(cx);
    draw_frame(&app, cx);

    // Start in Full Rendered — the editor caret is not on screen there.
    cx.dispatch_action(ModeRendered);
    draw_frame(&app, cx);
    cx.update(|_, app_cx| {
        assert_eq!(app.read(app_cx).mode, ViewMode::FullRendered);
    });

    // The second hit is `spec.md:2` (subdirectory files come first).
    let hit1 = leak_selector("search-hit-1".to_string());
    click_center(cx, hit1);
    draw_frame(&app, cx);

    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert_eq!(
            shell.document.as_ref().map(|d| d.path.clone()),
            Some(dir.join("spec.md")),
            "the hit's file is open"
        );
        assert_eq!(
            shell.mode,
            ViewMode::SplitEdit,
            "Split Edit shows the caret"
        );
        assert_eq!(
            shell.editor_state.read(app_cx).cursor_position().line,
            1,
            "the caret sits on the 1-based line 2 (0-based)"
        );
        assert!(shell.pending_line.is_none(), "the queue is consumed");
        assert!(
            shell.explorer_search.is_some(),
            "the search stays open for further hits"
        );
    });

    fs::remove_dir_all(&dir).ok();
}

/// Escape closes the search: the filter row is gone, the expansion set
/// is back to the pre-search snapshot (the auto-expanded folder
/// collapses), and the pending scan wake is dropped.
#[gpui::test]
fn escape_closes_the_search_and_restores_the_expansion(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(SlateApp::new);
    let dir = unique_temp_dir("ws126-escape");
    seed_search_workspace(&dir);
    set_root(&app, cx, &dir);
    draw_frame(&app, cx);

    let spec_row = leak_selector(format!("file-row-{}", dir.join("spec.md").display()));
    open_search_via_menu(&app, cx, spec_row);
    cx.simulate_input("spec");
    draw_frame(&app, cx);
    settle_search_scan(cx);
    draw_frame(&app, cx);

    let inner_row = leak_selector(format!(
        "file-row-{}",
        dir.join("docs").join("inner-spec.md").display()
    ));
    assert!(
        cx.debug_bounds(inner_row).is_some(),
        "the folder is auto-expanded during the search"
    );

    cx.simulate_keystrokes("escape");
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("explorer-search-input-row").is_none(),
        "the filter row closed"
    );
    assert!(
        cx.debug_bounds(inner_row).is_none(),
        "the auto-expanded folder collapsed again"
    );
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert!(shell.explorer_search.is_none(), "the search state is gone");
        assert!(shell.search_scan_task.is_none(), "the wake is dropped");
        assert_eq!(shell.expanded.len(), 1, "the snapshot is restored");
        assert!(shell.expanded.contains(&dir));
        assert!(!shell.expanded.contains(&dir.join("docs")));
    });

    fs::remove_dir_all(&dir).ok();
}

/// A workspace switch cannot leave the search behind — its scope and
/// filter target the old workspace's paths.
#[gpui::test]
fn workspace_switch_closes_the_search(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(SlateApp::new);
    let dir = unique_temp_dir("ws126-switch-a");
    seed_search_workspace(&dir);
    let dir_b = unique_temp_dir("ws126-switch-b");
    fs::create_dir_all(&dir_b).unwrap();
    fs::write(dir_b.join("other.md"), "gamma\n").unwrap();
    set_root(&app, cx, &dir);
    draw_frame(&app, cx);

    let spec_row = leak_selector(format!("file-row-{}", dir.join("spec.md").display()));
    open_search_via_menu(&app, cx, spec_row);
    assert!(
        cx.debug_bounds("explorer-search-input-row").is_some(),
        "the search is open in the first workspace"
    );

    set_root(&app, cx, &dir_b);
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("explorer-search-input-row").is_none(),
        "the filter row closed with the old workspace"
    );
    cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        assert!(shell.explorer_search.is_none());
        assert!(shell.search_scan_task.is_none());
    });

    fs::remove_dir_all(&dir).ok();
    fs::remove_dir_all(&dir_b).ok();
}

/// A query that matches nothing in any file name or content reports
/// "no matches" — the pruned tree is empty and the section says so
/// instead of rendering a bare header.
#[gpui::test]
fn search_query_without_matches_reports_no_matches(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(SlateApp::new);
    let dir = unique_temp_dir("ws126-empty");
    seed_search_workspace(&dir);
    set_root(&app, cx, &dir);
    draw_frame(&app, cx);

    let spec_row = leak_selector(format!("file-row-{}", dir.join("spec.md").display()));
    open_search_via_menu(&app, cx, spec_row);
    cx.simulate_input("zzz");
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("search-scan-loading").is_some(),
        "the scan debounces like any other query"
    );

    settle_search_scan(cx);
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("search-no-matches").is_some(),
        "the section reports the empty result"
    );
    assert!(cx.debug_bounds("search-hit-0").is_none());
    let spec_file_row = leak_selector(format!("file-row-{}", dir.join("spec.md").display()));
    assert!(
        cx.debug_bounds(spec_file_row).is_none(),
        "every tree row is pruned"
    );

    fs::remove_dir_all(&dir).ok();
}
