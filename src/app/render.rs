//! Root view orchestration: the dialog-resolution and document-column
//! builders, the main split, and the `Focusable` / `Render` impls (split out of
//! `src/app.rs`).

use super::*;
use crate::ToggleExplorer;
use gpui_base::input::Position;
use gpui_component::input::Editor;
use gpui_component::{h_resizable, resizable_panel};

impl SlateApp {
    // ----- dialog resolution (decision #12) --------------------------------

    /// Right column (80%): the minimal document bar (decision #3,
    /// option B) above the mode pane.
    pub(super) fn document_column(&self, dirty: bool, preview: Option<AnyElement>) -> AnyElement {
        // Issue #12: the zoom viewer's dimmed backdrop covers the
        // document column (doc bar + body) like the mockup's
        // `.doc`-relative `.overlay`, leaving the mode bar and explorer
        // visible; it paints last so nothing overlaps it.
        let mut column = div()
            .id("document-column")
            // Issue #98: test-build probe for the zoom modal's fill
            // assertions (no-op outside debug/test builds). Issue #99:
            // the headless tests also read the column bounds to assert
            // the toggle widens it.
            .debug_selector(|| "document-column".to_string())
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(self.theme_colors.surface))
            .child(self.doc_bar(dirty))
            // Issue #57: a `flex_1` item defaults to `min-height: auto`
            // (CSS/Taffy semantics), which resolves to the content size —
            // without a floor of 0 the body grows to the full document
            // height and the inner `overflow_y_scroll` panes get zero
            // scroll distance. `min_h_0` keeps it bounded by the column.
            .child(
                div()
                    .id("doc-body")
                    .flex_1()
                    .min_h_0()
                    .child(self.document_body(preview)),
            );
        if self.zoom_viewer.is_some() {
            column = column.child(self.zoom_viewer_overlay());
        }
        column.into_any_element()
    }

    /// The mode pane. Issue #2 replaces the Split Edit preview half and
    /// the Full Rendered pane with the live rendered preview; Raw
    /// Markdown keeps the full-width editor. Issue #10 wraps each Full
    /// Rendered block with the hover/pencil inline-edit affordance.
    fn document_body(&self, preview: Option<AnyElement>) -> AnyElement {
        if self.document.is_none() {
            // Modes "become active with a document" (§5.1): the quiet
            // empty state shows until a file is open, whatever the mode.
            return self.doc_empty_state().into_any_element();
        }
        match self.mode {
            ViewMode::SplitEdit => div()
                .id("doc-pane-split")
                .size_full()
                .flex()
                .flex_row()
                .child(
                    div()
                        .id("editor-half")
                        .flex_1()
                        .h_full()
                        .border_r_1()
                        .border_color(rgb(self.theme_colors.hairline))
                        // Issue #49: the multi-line `Input` defaults to
                        // `h_auto` with a 2-row minimum; a relative height
                        // lets the editor fill the pane.
                        .child(
                            Editor::new(&self.editor_state)
                                .gutter_style(self.editor_gutter.clone())
                                .h(relative(1.)),
                        ),
                )
                .child(preview.expect("preview built for SplitEdit"))
                .into_any_element(),
            ViewMode::RawMarkdown => div()
                .id("doc-pane-raw")
                .size_full()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id("editor-raw")
                        .flex_1()
                        .h_full()
                        // Issue #49: same fix as `#editor-half` above.
                        .child(
                            Editor::new(&self.editor_state)
                                .gutter_style(self.editor_gutter.clone())
                                .h(relative(1.)),
                        ),
                )
                .into_any_element(),
            ViewMode::FullRendered => div()
                .id("doc-pane-rendered")
                .size_full()
                .child(preview.expect("preview built for FullRendered"))
                .into_any_element(),
        }
    }

    // ----- Document column and main split (issues #1 + #2; the Split
    // Edit preview pane itself lives in `preview_view`, issue #71) -----

    /// The main 1:4 split (issue #1; §5.1 "fixed by #1"): explorer 20%
    /// by default, draggable within a usable range. `preview` carries the
    /// issue #2 rendered preview for the modes that show it.
    /// Issue #99: collapse or expand the explorer. A hidden panel
    /// keeps its preferred size in [`ResizableState`] (gpui-base
    /// `src/resizable/mod.rs` reports preferred sizes while a panel is
    /// hidden), so expanding again restores the width the user had
    /// before collapsing.
    pub(crate) fn toggle_explorer(&mut self, cx: &mut Context<Self>) {
        self.explorer_collapsed = !self.explorer_collapsed;
        // Issue #254 (M2, REQ-004): the sidebar collapse flag is
        // session state — persist eagerly (ADR-02).
        self.save_session();
        cx.notify();
    }

    fn on_toggle_explorer(
        &mut self,
        _: &ToggleExplorer,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_explorer(cx);
    }

    pub(super) fn main_split(
        &self,
        window: &mut Window,
        dark: bool,
        dirty: bool,
        preview: Option<AnyElement>,
    ) -> AnyElement {
        // Issue #98: the width formula lives in `explorer_width` so the
        // zoom viewer's body-fit computation reserves the same pane.
        let total_width = f32::from(window.bounds().size.width);
        let explorer = explorer_width(total_width);

        h_resizable("main-split")
            .with_state(&self.resize_state)
            // Issue #99: the design system's default hover indicator
            // (a 20px pill at 0.35 opacity, gpui-component
            // `src/resizable.rs`) is hard to see against the
            // explorer's own hairline border, so this group's handle
            // wears a stronger hover cue. The hit area, cursor, drag
            // and size range stay the built-in ones.
            .with_handle_appearance(main_split_handle_appearance())
            .child(
                resizable_panel()
                    // Issue #99: collapsing hides the panel; the state
                    // keeps its preferred size, so re-expanding
                    // restores the user's width.
                    .visible(!self.explorer_collapsed)
                    .size(px(explorer))
                    .size_range(px(MIN_EXPLORER)..px(MAX_EXPLORER))
                    .child(self.explorer_pane(dark, dirty)),
            )
            .child(resizable_panel().child(self.document_column(dirty, preview)))
            .into_any_element()
    }
}

impl Focusable for SlateApp {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SlateApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Issue #199: consume the Settings overlay's focus transitions
        // BEFORE the vim snapshot, so the chip guard sees the
        // post-transition focus state in the same frame. Opening takes
        // keyboard focus to the shell (editor keystrokes cannot leak
        // behind the scrim); closing restores the editor focus when a
        // document is open and the customizer did not take the slot —
        // the pre-overlay UX always left the editor as the focused
        // surface, and the click that closes the overlay may already
        // have moved focus elsewhere.
        if self.settings_open && self.settings_focus_pending {
            self.settings_focus_pending = false;
            window.focus(&self.focus_handle, cx);
        }
        if !self.settings_open
            && self.settings_focus_return
            && self.theme_customizer.is_none()
            && self.document.is_some()
        {
            self.settings_focus_return = false;
            self.editor_state.update(cx, |state, cx| {
                let handle = state.focus_handle(cx).clone();
                window.focus(&handle, cx);
            });
        }
        // Issue #193 (keybindings M3): per-frame vim snapshot — stores
        // the app entity for the keystroke interceptor (registered in
        // `keymap_layer::init`; it cannot capture the entity because
        // init runs before the window opens), resets the modal state
        // on a document swap, and computes the document-top-bar mode
        // chip state (DESIGN D9) that `doc_bar` renders.
        vim_mode::sync(self, window, cx);
        // Issue #200 (keybindings M2): per-frame capture-interceptor
        // snapshot — same entity-slot pattern as the vim interceptor.
        keybinding_table::sync(self, cx);
        // Issue #80: refresh the resolved chrome colors before any
        // builder reads them — every frame, from the one theme source
        // (the gpui-component mode). Repaint contract: a variant switch
        // goes through `Theme::change`/`Theme::update`, which refreshes
        // every window; gpui then re-renders the cached `PreviewView`
        // subtree (`window.refreshing` bypasses the view cache, gpui
        // 0.3.0 `src/view.rs:550`) and this view re-resolves its colors
        // below — no restart. A plain `cx.notify()` here would repaint
        // the chrome but leave the cached preview stale, so nothing may
        // rely on it for a variant switch (#82 owns the switcher).
        self.theme_colors = ThemeColors::active(cx);
        // Issue #169: keep the preview's image base dir in sync with
        // the open document without a nested `SlateApp` read.
        let image_base_dir = self
            .document
            .as_ref()
            .and_then(|doc| doc.path.parent().map(Path::to_path_buf));
        self.preview_view.update(cx, |pv, _| {
            pv.base_dir = image_base_dir.clone();
        });
        // Issue #133: the preview palette follows the same single theme
        // source every frame — the zoom viewer's modal body and scrim
        // read this snapshot (design §5.3), so a flip while the viewer
        // is closed makes the next open render in the new theme.
        self.preview_palette =
            markdown_render::Palette::for_variant(editor_theme::active_variant(cx));
        // Issue #146: the non-blocking fallback notice for theme fonts
        // this machine lacks — keyed, so it announces once per theme
        // change and never resets the toast dismiss timer every frame.
        self.refresh_font_notice(cx);
        // Issue #115: stale drag-hover sweep. When a platform file drag
        // ends without a drop (`Exited`/`Ended`), gpui clears the
        // internal drag and refreshes the window (gpui-0.3.0
        // `src/window.rs:6707-6719`) — this render *is* that refresh, so
        // the highlight and its pending auto-expand wake disappear here
        // without any event ever reaching a row again.
        if self.drop_hover.is_some() && !cx.has_active_drag() {
            self.drop_hover = None;
            // Dropping the task cancels the pending expansion (the
            // `toast_task` pattern).
            self.drop_hover_task = None;
        }
        let c = self.theme_colors;
        let dirty = self.is_dirty(cx);
        // Issue #81: keep the gutter line-number colors on the active
        // variant. The global editor/syntax overrides ride
        // `editor_theme::apply_active_editor_theme` (startup + after every
        // `Theme::change`); only these per-editor colors are cached here,
        // and only until the variant or the active theme id changes
        // (issue #91 — the theme slot swaps the gutter palette too).
        let variant = editor_theme::active_variant(cx);
        let theme_id = crate::theme::active_theme_id(variant);
        if self.editor_variant != Some(variant)
            || self.editor_theme_id.as_deref() != Some(theme_id.as_str())
        {
            self.editor_variant = Some(variant);
            self.editor_theme_id = Some(theme_id);
            self.editor_gutter = editor_theme::gutter_style(variant);
        }
        let mode_bar = self.mode_bar(variant);
        // Issue #113: the 30px in-window menu bar renders above the
        // mode bar — the `File` trigger lives here; the dropdown
        // itself is an overlay added to the root below.
        let menu_bar = self.menu_bar();
        // The rendered preview (issue #2) is built once per frame for the
        // modes that show it; other modes pass `None` and stay
        // allocation-free. Issue #71: Split Edit embeds the preview as
        // a *cached child view* — keystroke notifies on this view
        // rebuild only the chrome; the preview subtree is reused until
        // `PreviewView` itself is notified. The cached style must give
        // the subtree a definite size (a cached view is laid out from
        // its style, not measured from its contents). Full Rendered
        // still builds its standalone scrolling pane here, with issue
        // #10 inline block editing.
        let preview = match self.mode {
            ViewMode::SplitEdit => Some(
                self.preview_view
                    .clone()
                    .cached(StyleRefinement::default().flex_1().h_full())
                    .into_any_element(),
            ),
            ViewMode::FullRendered => Some(self.full_rendered_pane(cx)),
            ViewMode::RawMarkdown => None,
        };
        // Issue #64/#71: consume a fragment queued for a freshly opened
        // local-file link — but only once that exact document is the
        // current one (while the dirty-close dialog holds the old
        // document open, the queue must not fire against it), and only
        // for Full Rendered here: `full_rendered_pane` above built this
        // document's heading anchors synchronously, so a match scrolls
        // now (ScrollAnchor defers the scroll to after this frame
        // paints, when anchor origins are valid); a missing heading is
        // a no-op and the queue entry is cleared either way. Split Edit
        // consumes the queue inside `PreviewView::render` (issue #71),
        // whose cached subtree registers the anchors when it renders —
        // the shell view cannot see those anchors.
        if let ViewMode::FullRendered = self.mode {
            if let Some((path, id)) = self.pending_fragment.clone() {
                if self.document.as_ref().is_some_and(|doc| doc.path == path) {
                    self.pending_fragment = None;
                    self.rendered_store.scroll_to(&id, window, cx);
                }
            }
        }
        // Issue #126: consume a queued search-hit line — but only once
        // that exact document is the current one (while the dirty-close
        // dialog holds another document open, the queue must not fire
        // against it). The caret move focuses and reveals the line; a
        // hit opened from Full Rendered already switched to Split Edit
        // (`open_search_hit`), so the editor is on screen here.
        if let Some((path, line)) = self.pending_line.clone()
            && self.document.as_ref().is_some_and(|doc| doc.path == path)
        {
            self.pending_line = None;
            self.editor_state.update(cx, |state, state_cx| {
                state.set_cursor_position(
                    Position::new((line.saturating_sub(1)) as u32, 0),
                    window,
                    state_cx,
                );
            });
        }
        // Issue #31: one theme source (the app theme toggle, same as the
        // render palette) drives the explorer open-row tint.
        let dark = gpui_component::Theme::global(cx).mode.is_dark();
        let split = self.main_split(window, dark, dirty, preview);
        // The unified context menu (issue #123, extending issue #7)
        // renders above the shell; the unsaved-changes dialog renders
        // last so it paints above everything and is never blocked by
        // the menu's click catcher.
        let menu_overlay = if self.context_menu.is_some() {
            Some(self.context_menu_overlay(window))
        } else {
            None
        };
        // Issue #91: the theme picker renders like the folder menu —
        // above the shell, below the dialog.
        let theme_menu_overlay = if self.theme_menu.is_some() {
            Some(self.theme_menu_overlay())
        } else {
            None
        };
        // Issue #113: the File dropdown renders in the same stack —
        // above the shell, below the dialog.
        let file_menu_overlay = if self.file_menu_open {
            Some(self.file_menu_overlay())
        } else {
            None
        };
        // Issue #134: the PDF export popover renders in the same
        // stack — above the shell, below the dialog.
        let pdf_menu_overlay = if self.pdf_menu_open {
            Some(self.pdf_menu_overlay())
        } else {
            None
        };
        let dialog = if self.pending_close.is_some() {
            Some(self.close_dialog())
        } else {
            None
        };
        // Issue #125: the folder-delete confirm modal paints above the
        // unsaved-changes dialog (which itself paints above every
        // menu) — the destructive action awaiting confirmation takes
        // the topmost slot.
        let folder_dialog = if self.pending_folder_delete.is_some() {
            Some(self.folder_delete_dialog())
        } else {
            None
        };

        let mut root = div()
            .id("slate-root")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(c.surface))
            .text_color(rgb(c.ink))
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_open_folder))
            .on_action(cx.listener(Self::on_new_file))
            .on_action(cx.listener(Self::on_save))
            // Issue #113: ⌘W / Ctrl+W closes the document.
            .on_action(cx.listener(Self::on_close_file))
            .on_action(cx.listener(Self::on_mode_split))
            .on_action(cx.listener(Self::on_mode_raw))
            .on_action(cx.listener(Self::on_mode_rendered))
            .on_action(cx.listener(Self::on_quit))
            .on_action(cx.listener(Self::on_cancel_menu))
            // Issue #99: Ctrl/Cmd+B toggles the explorer.
            .on_action(cx.listener(Self::on_toggle_explorer))
            // Issue #134: ⇧⌘E / Ctrl+Shift+E toggles the PDF export
            // popover.
            .on_action(cx.listener(Self::on_export_pdf_action));
        root = root.child(menu_bar.into_any_element());
        root = root.child(mode_bar);
        // Issue #199 (design §5.1, Decision 1): the main split and the
        // Settings overlay. The body row keeps the document column and
        // (when open) the Theme Customizer in-flow; the Settings overlay
        // is an absolutely-positioned child of the `body-wrap` below the
        // mode bar — a dimmed scrim covers the body area only, so the
        // `⚙` button stays clickable to close, and the document column
        // keeps its full width (no more 300px squeeze).
        let mut body = div()
            .id("body-row")
            .flex()
            .flex_row()
            .flex_1()
            .w_full()
            .min_h_0()
            .child(div().id("document-area").flex_1().min_w_0().child(split));
        // Issue #172 (REQ-004): the customizer owns the in-flow right
        // slot; the Settings overlay never renders beside it (the
        // `open_settings` guards keep the two mutually exclusive).
        if self.theme_customizer.is_some() {
            body = body.child(self.customizer_panel(cx));
        }
        let mut body_wrap = div()
            .id("body-wrap")
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(body);
        if self.settings_open && self.theme_customizer.is_none() {
            // Issue #200 (M2): the keybinding search input needs the
            // window — create it lazily on the first Settings render.
            if self.keybinding_search_input.is_none() {
                self.open_keybinding_search(window, cx);
            }
            body_wrap = body_wrap.child(self.settings_overlay(window, cx));
        }
        root = root.child(body_wrap.into_any_element());
        if let Some(menu) = menu_overlay {
            root = root.child(menu);
        }
        if let Some(menu) = theme_menu_overlay {
            root = root.child(menu);
        }
        if let Some(menu) = file_menu_overlay {
            root = root.child(menu);
        }
        // Issue #134: the PDF export popover paints above the menus
        // (they are mutually exclusive, so the order is cosmetic).
        if let Some(menu) = pdf_menu_overlay {
            root = root.child(menu);
        }
        if let Some(dialog) = dialog {
            root = root.child(dialog);
        }
        // Issue #125: the folder-delete confirm modal stacks above the
        // unsaved-changes dialog, below the toast.
        if let Some(dialog) = folder_dialog {
            root = root.child(dialog);
        }
        // Issue #114: the shared toast is the last child — it paints
        // above the menus and the dialog backdrop, pinned bottom-right
        // by `toast_notice`'s absolute positioning.
        if self.toast.is_some() {
            root = root.child(self.toast_notice());
        }
        root
    }
}
