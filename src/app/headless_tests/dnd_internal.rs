//! Issue #116: internal drag-and-drop — moving tree items within the
//! explorer (file/folder moves, clash blocks, descendant rules).

use super::dnd_external::probe_center;
use super::explorer::leak_selector;
use super::file_menu::make_dirty;
use super::helpers::{draw_frame, editor_text, open_file, px_f32, seed, unique_temp_dir};
use crate::app::SlateApp;
use gpui::{
    Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    TestAppContext, VisualTestContext, px,
};
use std::fs;

// ---------------------------------------------------------------------------
// Issue #116 — internal drag-and-drop: moving tree items within the
// explorer. Internal drags ride gpui's `on_drag` machinery instead of the
// platform file-drop path: a `MouseDownEvent` on the row records the
// pending press, and a `MouseMoveEvent` past gpui's 2px
// `DRAG_THRESHOLD` (`src/elements/div.rs:51`) turns the row's `on_drag`
// listener into an `active_drag` carrying the row's `PathBuf` payload
// (`src/elements/div.rs:3095-3130`); a later `MouseUpEvent` on the
// hovered target fires its `on_drop::<PathBuf>` listener
// (`src/elements/div.rs:3027-3056`). A release over a target without a
// listener merely cancels the drag — gpui clears `active_drag` on every
// `MouseUpEvent` (`src/window.rs:6993-6997`).

/// Simulates an internal explorer drag: press the left button on the
/// source row, move past gpui's drag threshold to arm the internal drag
/// (the row's `on_drag` listener becomes the `active_drag` carrying the
/// `PathBuf` payload), move onto the target row — the held-button move
/// that arms the drop-target highlight — then release on the target,
/// the MouseUp that fires its `on_drop::<PathBuf>` listener.
fn simulate_internal_drag(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    cx.simulate_event(MouseDownEvent {
        position: from,
        button: MouseButton::Left,
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    });
    // Past `DRAG_THRESHOLD` (2px) the pending mouse down turns into the
    // internal drag; the offset stays small so the arming move reads as
    // the start of a drag, not a jump.
    let armed = Point::new(px(px_f32(from.x) + 4.0), px(px_f32(from.y) + 1.0));
    cx.simulate_event(MouseMoveEvent {
        position: armed,
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::default(),
    });
    // Hover the drop target while the drag is in flight.
    cx.simulate_event(MouseMoveEvent {
        position: to,
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::default(),
    });
    // Release on the target: the MouseUp dispatches the drop.
    cx.simulate_event(MouseUpEvent {
        position: to,
        button: MouseButton::Left,
        modifiers: Modifiers::default(),
        click_count: 1,
    });
    cx.run_until_parked();
}

/// Issue #116 (acceptance 1): dragging a file row onto a folder row
/// moves the file on disk — the old path is gone, the content lands in
/// the folder, the rescan lists it there, and the toast reports the
/// move. The drag must not degenerate into a click: no document opens.
#[gpui::test]
fn dragging_a_file_row_onto_a_folder_row_moves_it(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws116-file");
    fs::create_dir_all(dir.join("docs")).unwrap();
    fs::write(dir.join("docs/keep.md"), "# keep\n").unwrap();
    fs::write(dir.join("a.md"), "# a\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    let from = probe_center(
        cx,
        leak_selector(format!("file-row-{}", dir.join("a.md").display())),
    );
    let to = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", dir.join("docs").display())),
    );
    simulate_internal_drag(cx, from, to);
    draw_frame(&app, cx);

    // The file moved: gone from its old home, content intact in `docs`.
    assert!(!dir.join("a.md").exists(), "the source is gone");
    assert_eq!(fs::read_to_string(dir.join("docs/a.md")).unwrap(), "# a\n");

    // The rescan lists it inside the `docs` node (sorted by name).
    let listed: Vec<String> = cx.update(|_, app_cx| {
        app.read(app_cx)
            .tree
            .as_ref()
            .expect("tree rescanned")
            .subdirs
            .iter()
            .find(|node| node.path == dir.join("docs"))
            .expect("the docs node")
            .files
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    });
    assert_eq!(listed, vec!["a.md".to_string(), "keep.md".to_string()]);

    // The shared toast reports the move, and the drag highlight cleared.
    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    assert_eq!(toast.as_deref(), Some("moved a.md into docs"));
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert!(hover.is_none(), "the highlight cleared on drop");
    // The drag suppressed the row's click — nothing opened.
    let opened = cx.update(|_, app_cx| app.read(app_cx).document.is_some());
    assert!(!opened, "a drag must not degenerate into a click");

    fs::remove_dir_all(&dir).ok();
}

/// Issue #116 (acceptance 1): dragging a folder row onto another folder
/// row moves the whole subtree on disk and the rescan re-parents it.
#[gpui::test]
fn dragging_a_folder_row_moves_the_whole_subtree(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws116-dir");
    fs::create_dir_all(dir.join("docs/nested")).unwrap();
    fs::write(dir.join("docs/nested/deep.md"), "# deep\n").unwrap();
    fs::create_dir_all(dir.join("archive")).unwrap();
    fs::write(dir.join("archive/z.md"), "# z\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    let from = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", dir.join("docs").display())),
    );
    let to = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", dir.join("archive").display())),
    );
    simulate_internal_drag(cx, from, to);
    draw_frame(&app, cx);

    // The subtree moved under `archive`, intact.
    assert!(!dir.join("docs").exists(), "the old folder is gone");
    assert_eq!(
        fs::read_to_string(dir.join("archive/docs/nested/deep.md")).unwrap(),
        "# deep\n"
    );
    assert_eq!(
        fs::read_to_string(dir.join("archive/z.md")).unwrap(),
        "# z\n"
    );

    // The rescan re-parents: `docs` now sits inside `archive`.
    let (root_subdirs, archive_subdirs): (Vec<String>, Vec<String>) = cx.update(|_, app_cx| {
        let tree = app.read(app_cx).tree.as_ref().expect("tree").clone();
        let names = |nodes: &Vec<crate::workspace::DirNode>| {
            nodes
                .iter()
                .map(|n| n.name.clone())
                .collect::<Vec<String>>()
        };
        (
            names(&tree.subdirs),
            names(
                &tree
                    .subdirs
                    .iter()
                    .find(|n| n.name == "archive")
                    .expect("the archive node")
                    .subdirs,
            ),
        )
    });
    assert_eq!(root_subdirs, vec!["archive".to_string()]);
    assert_eq!(archive_subdirs, vec!["docs".to_string()]);

    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    assert_eq!(toast.as_deref(), Some("moved docs into archive"));

    fs::remove_dir_all(&dir).ok();
}

/// Issue #116 (acceptance 2): dropping an item onto its own parent —
/// the header represents the root — is a silent no-op: the disk is
/// untouched and no toast fires.
#[gpui::test]
fn dropping_an_item_on_its_own_parent_is_a_silent_noop(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws116-noop");
    fs::create_dir_all(dir.join("docs")).unwrap();
    fs::write(dir.join("docs/keep.md"), "# keep\n").unwrap();
    fs::write(dir.join("a.md"), "# a\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    let header = probe_center(cx, "explorer-header");

    // The file's current parent is the root (= the header).
    let from = probe_center(
        cx,
        leak_selector(format!("file-row-{}", dir.join("a.md").display())),
    );
    simulate_internal_drag(cx, from, header);
    draw_frame(&app, cx);
    assert!(dir.join("a.md").exists(), "the file stayed put");
    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    assert!(toast.is_none(), "a no-op stays silent");

    // The folder's current parent is the root too.
    let from = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", dir.join("docs").display())),
    );
    simulate_internal_drag(cx, from, header);
    draw_frame(&app, cx);
    assert!(dir.join("docs/keep.md").exists(), "the folder stayed put");
    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    assert!(toast.is_none(), "a no-op stays silent");
    let hover = cx.update(|_, app_cx| app.read(app_cx).drop_hover.clone());
    assert!(hover.is_none(), "the highlight cleared");

    fs::remove_dir_all(&dir).ok();
}

/// Issue #116 (acceptance 3): a name clash at the destination blocks
/// the move — a notice toast explains, and neither item is overwritten
/// or auto-renamed.
#[gpui::test]
fn a_name_clash_blocks_the_move_with_a_toast(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws116-clash");
    fs::create_dir_all(dir.join("docs")).unwrap();
    fs::write(dir.join("a.md"), "root\n").unwrap();
    fs::write(dir.join("docs/a.md"), "docs copy\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    let from = probe_center(
        cx,
        leak_selector(format!("file-row-{}", dir.join("a.md").display())),
    );
    let to = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", dir.join("docs").display())),
    );
    simulate_internal_drag(cx, from, to);
    draw_frame(&app, cx);

    // Both items keep their place and content; no `" (2)"` appears.
    assert_eq!(fs::read_to_string(dir.join("a.md")).unwrap(), "root\n");
    assert_eq!(
        fs::read_to_string(dir.join("docs/a.md")).unwrap(),
        "docs copy\n"
    );
    assert!(!dir.join("docs/a (2).md").exists(), "no auto-rename");

    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    assert_eq!(toast.as_deref(), Some("move blocked: a.md already exists"));
    assert!(
        cx.debug_bounds("toast-notice").is_some(),
        "the notice is painted"
    );

    fs::remove_dir_all(&dir).ok();
}

/// Issue #116 (acceptance 4): moving a folder into one of its own
/// descendants is blocked with a notice toast; the tree stays intact.
#[gpui::test]
fn moving_a_folder_into_its_descendant_is_blocked(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws116-descendant");
    fs::create_dir_all(dir.join("docs/sub")).unwrap();
    fs::write(dir.join("docs/sub/x.md"), "# x\n").unwrap();
    fs::write(dir.join("docs/a.md"), "# a\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| {
            this.set_workspace_root(dir.clone(), cx);
            // Expose `docs/sub` as a drop target row.
            this.expanded.insert(dir.join("docs"));
        });
    });
    cx.run_until_parked();
    draw_frame(&app, cx);

    let from = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", dir.join("docs").display())),
    );
    // Chained joins: `join("docs/sub")` keeps a `/` mid-path on Windows,
    // which never matches the row's backslash separator form.
    let to = probe_center(
        cx,
        leak_selector(format!(
            "folder-row-{}",
            dir.join("docs").join("sub").display()
        )),
    );
    simulate_internal_drag(cx, from, to);
    draw_frame(&app, cx);

    // The tree is untouched on disk.
    assert_eq!(
        fs::read_to_string(dir.join("docs/sub/x.md")).unwrap(),
        "# x\n"
    );
    assert_eq!(fs::read_to_string(dir.join("docs/a.md")).unwrap(), "# a\n");
    assert!(!dir.join("docs/sub/docs").exists());

    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    assert_eq!(
        toast.as_deref(),
        Some("move blocked: docs contains the target")
    );

    fs::remove_dir_all(&dir).ok();
}

/// Issue #116 (acceptance 5): an open document follows the move — the
/// moved file itself remaps to its new path, and a document inside a
/// moved folder is re-rooted under the new parent. The buffer and the
/// dirty state ride along through both moves, and the document bar
/// keeps painting its dirty dot.
#[gpui::test]
fn an_open_document_follows_a_moved_file_and_stays_dirty(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let dir = unique_temp_dir("ws116-doc");
    fs::create_dir_all(dir.join("docs")).unwrap();
    fs::write(dir.join("docs/keep.md"), "# keep\n").unwrap();
    fs::create_dir_all(dir.join("archive")).unwrap();
    fs::write(dir.join("archive/z.md"), "# z\n").unwrap();
    fs::write(dir.join("a.md"), "# a\n").unwrap();

    cx.update(|_, app_cx| {
        app.update(app_cx, |this, cx| this.set_workspace_root(dir.clone(), cx));
    });
    cx.run_until_parked();
    draw_frame(&app, cx);
    open_file(&app, cx, &dir.join("a.md"));
    make_dirty(&app, cx);
    draw_frame(&app, cx);
    assert!(
        cx.debug_bounds("docbar-dirty-dot").is_some(),
        "the dirty dot shows before the move"
    );

    // Move the open file into `docs`.
    let from = probe_center(
        cx,
        leak_selector(format!("file-row-{}", dir.join("a.md").display())),
    );
    let to = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", dir.join("docs").display())),
    );
    simulate_internal_drag(cx, from, to);
    draw_frame(&app, cx);

    // The buffer is untouched by the move — read it outside the state
    // update (the closure may not re-borrow `cx`).
    let buffer = editor_text(&app, cx);
    let (path, saved, dirty) = cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        let doc = shell.document.as_ref().expect("the document survives");
        (
            doc.path.clone(),
            doc.saved_text.clone(),
            shell.is_dirty(app_cx),
        )
    });
    // Chained joins keep the row's separator form on Windows (the read
    // below is a plain fs lookup, so its `/` form resolves the same).
    assert_eq!(
        path,
        dir.join("docs").join("a.md"),
        "the path remaps to the new home"
    );
    assert_eq!(saved, "# a\n", "the saved text is untouched");
    assert!(dirty, "the document stays dirty");
    assert_eq!(buffer, "dirty buffer", "the buffer is untouched");
    assert_eq!(
        fs::read_to_string(dir.join("docs/a.md")).unwrap(),
        "# a\n",
        "the move carries the disk content, not the buffer"
    );
    assert!(
        cx.debug_bounds("docbar-dirty-dot").is_some(),
        "the dirty dot survives the move"
    );

    // Move the folder that now holds the open document.
    let from = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", dir.join("docs").display())),
    );
    let to = probe_center(
        cx,
        leak_selector(format!("folder-row-{}", dir.join("archive").display())),
    );
    simulate_internal_drag(cx, from, to);
    draw_frame(&app, cx);

    let buffer = editor_text(&app, cx);
    let (path, dirty) = cx.update(|_, app_cx| {
        let shell = app.read(app_cx);
        let doc = shell.document.as_ref().expect("the document survives");
        (doc.path.clone(), shell.is_dirty(app_cx))
    });
    assert_eq!(
        path,
        dir.join("archive").join("docs").join("a.md"),
        "a document inside a moved folder is re-rooted"
    );
    assert!(dirty, "still dirty after the folder move");
    assert_eq!(buffer, "dirty buffer");

    fs::remove_dir_all(&dir).ok();
}
