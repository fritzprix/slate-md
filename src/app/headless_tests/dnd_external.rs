//! Issue #115: external drag-and-drop copy onto explorer targets (folder
//! row, header, rejected areas, hover-expand dwell).

use super::explorer::leak_selector;
use super::helpers::{draw_frame, px_f32, seed, unique_temp_dir};
use crate::app::{EXTERNAL_DROP_EXPAND_DWELL, SlateApp};
use gpui::{
    ExternalPaths, FileDropEvent, Modifiers, MouseButton, MouseMoveEvent, Pixels, Point,
    TestAppContext, VisualTestContext, px,
};
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

// ----- issue #115: external drag-and-drop copy onto explorer targets ----
//
// Probe mechanics: `folder_row` carries the `folder-row-<path>`
// `debug_selector` and `explorer_header` the static `explorer-header`
// probe (issue #115), so `debug_bounds` reaches the drop targets under
// a runtime temp dir (row selectors go through [`leak_selector`], the
// issue #114 helper). External drags are simulated with the real
// platform events: `FileDropEvent::Entered` arms gpui's internal drag
// (`active_drag` carrying the `ExternalPaths` value, gpui-0.3.0
// `src/window.rs:6671-6688`) and `FileDropEvent::Submit` completes it
// as a MouseUp that gpui dispatches to the hovered element's
// `on_drop::<ExternalPaths>` listener (`src/elements/div.rs:3019-3056`).

/// The centre point of whatever `selector` currently probes.
pub(super) fn probe_center(cx: &mut VisualTestContext, selector: &'static str) -> Point<Pixels> {
    let b = cx.debug_bounds(selector).expect("selector probed");
    Point::new(
        px(px_f32(b.origin.x) + px_f32(b.size.width) / 2.0),
        px(px_f32(b.origin.y) + px_f32(b.size.height) / 2.0),
    )
}

/// Simulates an external drag: the drag enters the window at
/// `position` carrying `paths` (arming the internal drag and the
/// drag-hovered mouse move), then submits there — the MouseUp that
/// fires the hovered element's `on_drop::<ExternalPaths>`.
fn simulate_external_drop(
    cx: &mut VisualTestContext,
    position: Point<Pixels>,
    paths: Vec<PathBuf>,
) {
    cx.simulate_event(FileDropEvent::Entered {
        position,
        paths: ExternalPaths(paths.into_iter().collect()),
    });
    cx.simulate_event(FileDropEvent::Submit { position });
    cx.run_until_parked();
}

/// The workspace fixture shared by the drop tests: `dir` holds one
/// collapsed `docs` subfolder (with `keep.md`) plus `a.md`; `outside`
/// holds the source `note.txt` dragged onto the targets.
struct DropFixture {
    dir: PathBuf,
    docs: PathBuf,
    outside: PathBuf,
}

impl DropFixture {
    fn new(tag: &str) -> Self {
        let dir = unique_temp_dir(&format!("ws{tag}-drop"));
        fs::create_dir_all(dir.join("docs")).unwrap();
        fs::write(dir.join("docs/keep.md"), "# keep\n").unwrap();
        fs::write(dir.join("a.md"), "# a\n").unwrap();
        let outside = unique_temp_dir(&format!("ws{tag}-src"));
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("note.txt"), "note\n").unwrap();
        DropFixture {
            docs: dir.join("docs"),
            dir,
            outside,
        }
    }

    fn note(&self) -> PathBuf {
        self.outside.join("note.txt")
    }

    fn cleanup(self) {
        fs::remove_dir_all(&self.dir).ok();
        fs::remove_dir_all(&self.outside).ok();
    }
}

/// Issue #115 (acceptance 1): dropping an external file onto a folder
/// row copies it into that folder — the source stays put (copy, not
/// move), the in-place rescan lists the new file, the shared toast
/// reports `1 copied`, and the drag highlight clears.
#[gpui::test]
fn dropping_external_file_on_folder_row_copies_into_it(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let fx = DropFixture::new("115a");

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.set_workspace_root(fx.dir.clone(), cx)
        });
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    let docs_center = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", fx.docs.display())),
    );
    simulate_external_drop(cx, docs_center, vec![fx.note()]);
    draw_frame(&app, cx);

    // The file landed in the folder; the source is untouched.
    assert_eq!(
        fs::read_to_string(fx.docs.join("note.txt")).unwrap(),
        "note\n"
    );
    assert!(fx.note().exists(), "a copy, not a move");

    // The rescan lists the new file inside the `docs` node.
    let listed: Vec<String> = cx.update(|_, app_cx| {
        app.read(app_cx)
            .tree
            .as_ref()
            .expect("tree rescanned")
            .subdirs
            .iter()
            .find(|node| node.path == fx.docs)
            .expect("the docs node")
            .files
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    });
    assert_eq!(listed, vec!["keep.md".to_string(), "note.txt".to_string()]);

    // The shared toast reports the outcome, on state and in the frame.
    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    assert_eq!(toast.as_deref(), Some("1 copied"));
    assert!(cx.debug_bounds("toast-notice").is_some(), "toast painted");

    // The drag is over: no stale highlight.
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert!(hover.is_none(), "highlight cleared on drop");

    fx.cleanup();
}

/// Issue #115 (acceptance 1): dropping onto the explorer header copies
/// into the workspace root (the header represents the root).
#[gpui::test]
fn dropping_on_explorer_header_copies_into_workspace_root(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let fx = DropFixture::new("115b");

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.set_workspace_root(fx.dir.clone(), cx)
        });
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    let header_center = probe_center(cx, "explorer-header");
    simulate_external_drop(cx, header_center, vec![fx.note()]);
    draw_frame(&app, cx);

    assert_eq!(
        fs::read_to_string(fx.dir.join("note.txt")).unwrap(),
        "note\n"
    );
    assert!(fx.note().exists(), "a copy, not a move");
    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    assert_eq!(toast.as_deref(), Some("1 copied"));
    // The header hover highlighted the root while dragging, and the
    // drop cleared it.
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert!(hover.is_none());

    fx.cleanup();
}

/// Issue #115 (acceptance 2): dropping onto a file row is rejected —
/// nothing changes on disk (no copy lands in the workspace, the source
/// stays put) and no toast fires: the row carries no drop listener.
#[gpui::test]
fn dropping_on_file_row_is_rejected_without_touching_disk(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let fx = DropFixture::new("115c");

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.set_workspace_root(fx.dir.clone(), cx)
        });
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    let row_center = probe_center(
        cx,
        leak_selector(format!("file-row-{}", fx.dir.join("a.md").display())),
    );
    simulate_external_drop(cx, row_center, vec![fx.note()]);
    draw_frame(&app, cx);

    // The workspace gained nothing; the root listing is unchanged.
    assert!(!fx.dir.join("note.txt").exists(), "no copy landed");
    assert!(fx.note().exists(), "the source is untouched");
    let files: Vec<String> = cx.update(|_, app_cx| {
        app.read(app_cx)
            .tree
            .as_ref()
            .expect("tree")
            .files
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    });
    assert_eq!(files, vec!["a.md".to_string()]);
    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    assert!(toast.is_none(), "a rejected drop stays silent");

    fx.cleanup();
}

/// Issue #115 (acceptance 3): a drag hovering a collapsed folder row
/// auto-expands it after ~0.6 s ([`EXTERNAL_DROP_EXPAND_DWELL`]) — and
/// not before. The hover highlight is active meanwhile.
#[gpui::test]
fn drag_hover_expands_collapsed_folder_after_dwell(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let fx = DropFixture::new("115d");

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.set_workspace_root(fx.dir.clone(), cx)
        });
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    let center = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", fx.docs.display())),
    );
    cx.simulate_event(FileDropEvent::Entered {
        position: center,
        paths: ExternalPaths([fx.note()].into_iter().collect()),
    });

    // Before the dwell elapses the folder stays collapsed.
    cx.background_executor
        .advance_clock(EXTERNAL_DROP_EXPAND_DWELL - Duration::from_millis(200));
    cx.run_until_parked();
    let expanded_early = cx.update(|_, app_cx| app.read(app_cx).expanded.contains(&fx.docs));
    assert!(!expanded_early, "not expanded before the dwell");

    // Past the dwell the folder expands and its child row paints.
    cx.background_executor
        .advance_clock(Duration::from_millis(400));
    cx.run_until_parked();
    draw_frame(&app, cx);
    let expanded = cx.update(|_, app_cx| app.read(app_cx).expanded.contains(&fx.docs));
    assert!(expanded, "expanded after the dwell");
    assert!(
        cx.debug_bounds(leak_selector(format!(
            "file-row-{}",
            fx.docs.join("keep.md").display()
        )))
        .is_some(),
        "the child row is visible"
    );
    // The hover highlight is on the folder row.
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert_eq!(hover.as_ref(), Some(&fx.docs));

    // End the drag; the highlight sweeps away on the next frame.
    cx.simulate_event(FileDropEvent::Exited);
    draw_frame(&app, cx);
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert!(hover.is_none(), "highlight cleared when the drag ended");

    fx.cleanup();
}

/// Issue #115: moving the drag to another collapsed folder replaces the
/// pending expansion — only the folder hovered at the dwell end expands.
#[gpui::test]
fn moving_the_drag_away_cancels_the_pending_expansion(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws115-move");
    fs::create_dir_all(dir.join("alpha")).unwrap();
    fs::write(dir.join("alpha/x.md"), "x\n").unwrap();
    fs::create_dir_all(dir.join("beta")).unwrap();
    fs::write(dir.join("beta/y.md"), "y\n").unwrap();
    let outside = unique_temp_dir("ws115-move-src");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("note.txt"), "note\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    let alpha = dir.join("alpha");
    let beta = dir.join("beta");
    let drag = |position: Point<Pixels>| FileDropEvent::Entered {
        position,
        paths: ExternalPaths([outside.join("note.txt")].into_iter().collect()),
    };

    // Hover `alpha`, then move to `beta` before either dwell elapses.
    let alpha_center = probe_center(cx, leak_selector(format!("folder-row-{}", alpha.display())));
    cx.simulate_event(drag(alpha_center));
    cx.background_executor
        .advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    let beta_center = probe_center(cx, leak_selector(format!("folder-row-{}", beta.display())));
    cx.simulate_event(drag(beta_center));

    // Past both dwells: only the folder hovered at the end expands.
    cx.background_executor
        .advance_clock(EXTERNAL_DROP_EXPAND_DWELL + Duration::from_millis(200));
    cx.run_until_parked();
    let (alpha_open, beta_open) = cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        (
            shell.expanded.contains(&alpha),
            shell.expanded.contains(&beta),
        )
    });
    assert!(!alpha_open, "the abandoned folder stays collapsed");
    assert!(beta_open, "the hovered folder expanded");
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert_eq!(hover.as_ref(), Some(&beta));

    cx.simulate_event(FileDropEvent::Exited);
    draw_frame(&app, cx);
    fs::remove_dir_all(&dir).ok();
    fs::remove_dir_all(&outside).ok();
}

/// Issue #115: a drag that ends without dropping (`Exited`) clears the
/// highlight on the next render — and cancels its pending auto-expand
/// wake with it (the render-time sweep in `SlateApp::render`).
#[gpui::test]
fn drag_exit_clears_highlight_and_pending_expansion(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let fx = DropFixture::new("115e");

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.set_workspace_root(fx.dir.clone(), cx)
        });
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    let center = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", fx.docs.display())),
    );
    cx.simulate_event(FileDropEvent::Entered {
        position: center,
        paths: ExternalPaths([fx.note()].into_iter().collect()),
    });
    // The hover is live and the expansion wake is pending.
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert_eq!(hover.as_ref(), Some(&fx.docs));

    // The drag leaves without dropping: gpui clears the internal drag
    // and refreshes; the sweep clears the highlight in that render.
    cx.simulate_event(FileDropEvent::Exited);
    draw_frame(&app, cx);
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert!(hover.is_none(), "highlight swept when the drag ended");

    // Even past the dwell, the cancelled wake expands nothing.
    cx.background_executor
        .advance_clock(EXTERNAL_DROP_EXPAND_DWELL + Duration::from_millis(200));
    cx.run_until_parked();
    draw_frame(&app, cx);
    let expanded = cx.update(|_, app_cx| app.read(app_cx).expanded.contains(&fx.docs));
    assert!(!expanded, "the cancelled wake never fired");

    fx.cleanup();
}

/// Gatekeeper G2 (PR #121): an ordinary held-button mouse drag — no
/// platform drag armed, `active_drag` is None — must not set
/// `drop_hover`. Before the fix the move listeners armed the highlight
/// on any held-button move and the render sweep cleared it again on the
/// next frame, churning re-renders on splitter/selection drags across
/// the explorer.
#[gpui::test]
fn held_button_move_without_an_active_drag_does_not_highlight(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let fx = DropFixture::new("115g2");

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.set_workspace_root(fx.dir.clone(), cx)
        });
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    let center = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", fx.docs.display())),
    );
    // A left-button-held move with no platform drag behind it.
    cx.simulate_event(MouseMoveEvent {
        position: center,
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::default(),
    });
    // The state is read before any render: the sweep would clear the
    // highlight on the next frame, so only an immediate read can tell
    // "never set" from "set and swept".
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert!(
        hover.is_none(),
        "an ordinary drag must not arm the drop highlight"
    );

    // Control: the same position with a platform drag armed does
    // highlight — the G2 gate keeps the issue #115 behavior.
    cx.simulate_event(FileDropEvent::Entered {
        position: center,
        paths: ExternalPaths([fx.note()].into_iter().collect()),
    });
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert_eq!(
        hover.as_ref(),
        Some(&fx.docs),
        "the armed drag still highlights"
    );

    cx.simulate_event(FileDropEvent::Exited);
    draw_frame(&app, cx);
    fx.cleanup();
}

/// Gatekeeper G3 (PR #121): an active drag moving off a folder row onto
/// a rejected explorer area — a file row, then the empty space below
/// the tree — clears the highlight and cancels the pending auto-expand
/// wake. gpui keeps `active_drag` armed while the drag stays inside the
/// window, so the render-time sweep never fires for this case.
#[gpui::test]
fn drag_over_rejected_explorer_areas_clears_highlight_and_wake(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let fx = DropFixture::new("115g3");

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.set_workspace_root(fx.dir.clone(), cx)
        });
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    let drag = |position: Point<Pixels>| FileDropEvent::Entered {
        position,
        paths: ExternalPaths([fx.note()].into_iter().collect()),
    };

    // Hover the collapsed `docs` row: highlight + pending wake.
    let row = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", fx.docs.display())),
    );
    cx.simulate_event(drag(row));
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert_eq!(hover.as_ref(), Some(&fx.docs));

    // Move onto a file row — a rejected target inside the tree.
    let file = probe_center(
        cx,
        leak_selector(format!("file-row-{}", fx.dir.join("a.md").display())),
    );
    cx.simulate_event(drag(file));
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert!(hover.is_none(), "a file row clears the stale highlight");

    // Move onto the empty space below the tree — the pane's remaining
    // area is covered by the flex-filled tree container.
    let pane = cx.debug_bounds("explorer-pane").expect("pane probed");
    let empty = Point::new(
        px(px_f32(pane.origin.x) + px_f32(pane.size.width) / 2.0),
        px(px_f32(pane.origin.y) + px_f32(pane.size.height) - 4.0),
    );
    cx.simulate_event(drag(empty));
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert!(hover.is_none(), "the empty tree space clears the highlight");

    // Past both dwells: the cancelled wakes expanded nothing.
    cx.background_executor
        .advance_clock(EXTERNAL_DROP_EXPAND_DWELL + Duration::from_millis(200));
    cx.run_until_parked();
    draw_frame(&app, cx);
    let expanded = cx.update(|_, app_cx| app.read(app_cx).expanded.contains(&fx.docs));
    assert!(!expanded, "the cancelled wake never fired");

    // Control: re-hovering the folder row re-arms highlight and wake.
    cx.simulate_event(drag(row));
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert_eq!(
        hover.as_ref(),
        Some(&fx.docs),
        "re-hover re-arms the highlight"
    );

    cx.simulate_event(FileDropEvent::Exited);
    draw_frame(&app, cx);
    fx.cleanup();
}
