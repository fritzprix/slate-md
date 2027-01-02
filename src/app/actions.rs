//! Action handlers and state mutators: save/close, mode switching,
//! variant/reading-width/remote-image settings, file open routing, and the
//! unsaved-changes flows (split out of `src/app.rs`).

use super::*;
use crate::link_routing::{self, LinkTarget};
use crate::markdown_render::ReadingWidth;
use crate::session::SessionState;
use crate::{CancelMenu, ModeRaw, ModeRendered, ModeSplit};
use gpui_component::Theme;

impl SlateApp {
    // ----- actions -------------------------------------------------------

    pub(crate) fn on_save(&mut self, _: &SaveFile, window: &mut Window, cx: &mut Context<Self>) {
        // Issue #200 (DESIGN §5.2): while a keybinding cell records,
        // Ctrl-S must never save the Markdown document by accident.
        // Review G2: the guard only applies while the Settings overlay
        // is open — a stale recording state must never silently swallow
        // document saves once Settings has closed.
        if self.keybinding_capture.recording().is_some() && self.settings_open {
            return;
        }
        // Issue #201 (M3, DESIGN Decision 3): while the Settings
        // overlay is open on the Keybindings tab, Ctrl-S / Cmd-S is
        // the keybindings save — not the document's SaveFile. Review
        // G1 (PR #209): the #199 tab overlay narrows this to the
        // active tab — on any other tab SaveFile keeps its document
        // meaning.
        if self.settings_open && self.settings_tab == settings_panel::SettingsTab::Keybindings {
            self.save_keybindings(cx);
            return;
        }
        // Issue #10: ⌘S during an inline block edit saves the spliced
        // source, so fold the open edit into the buffer first.
        self.commit_block_edit(window, cx);
        let _ = self.save_active(cx);
    }

    /// Issue #113: the Close File action — ⌘W / Ctrl+W and the File
    /// menu's "Close File" row. A dirty document confirms first
    /// (decision #12, extended by issue #113); a clean one returns to
    /// the document empty state; with no document open the action is a
    /// no-op (the menu row renders disabled regardless).
    pub(crate) fn on_close_file(
        &mut self,
        _: &CloseFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Same fold-first contract as [`Self::on_quit`]: the dirty
        // check must see an open inline block edit.
        self.commit_block_edit(window, cx);
        match decide_close(
            CloseIntent::CloseDocument,
            self.document.is_some(),
            self.is_dirty(cx),
        ) {
            CloseDecision::Proceed => {
                if self.document.is_some() {
                    self.close_document(window, cx);
                }
            }
            CloseDecision::Confirm(_) => {
                self.pending_close = Some(PendingClose::CloseDocument);
                cx.notify();
            }
        }
    }

    pub(super) fn on_mode_split(
        &mut self,
        _: &ModeSplit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_mode(ViewMode::SplitEdit, window, cx);
    }

    pub(super) fn on_mode_raw(&mut self, _: &ModeRaw, window: &mut Window, cx: &mut Context<Self>) {
        self.set_mode(ViewMode::RawMarkdown, window, cx);
    }

    pub(super) fn on_mode_rendered(
        &mut self,
        _: &ModeRendered,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_mode(ViewMode::FullRendered, window, cx);
    }

    /// Escape closes an open inline explorer input first (issue #66 —
    /// the input is the most immediate UI element and Escape cancels
    /// it without creating a file; issue #123 extends this to the
    /// in-row rename input), then the diagram zoom viewer when
    /// it is open (issue #12 — the topmost overlay, and the document
    /// was never touched), otherwise dismisses the unified context
    /// menu (issue #123, extending the issue-#7 folder menu), the
    /// theme picker (issue #91), or the
    /// File menu (issue #113) and commits an open inline block edit
    /// (issue #10: "Blur / Escape / Ctrl-Cmd+Enter splices source back"
    /// — the hint line's "cancel" names leaving edit mode; the splice
    /// is the result). Issue #213 extends the bottom of the stack: an
    /// open editor search panel closes last, focus returning to the
    /// editor.
    pub(super) fn on_cancel_menu(
        &mut self,
        _: &CancelMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.cancel_inline_input(cx) {
            return;
        }
        // Issue #149: the GitHub install form's input takes Escape
        // before the picker it renders in — the form closes, the
        // picker stays open.
        if self.cancel_github_install(cx) {
            return;
        }
        // Issue #125: the folder-delete confirm modal dismisses on
        // Escape without deleting (design §5.3 — `Cancel` and Escape
        // are its two dismissal paths). It paints above every other
        // overlay, so it takes Escape before the zoom viewer and the
        // rest of the stack.
        if self.pending_folder_delete.take().is_some() {
            cx.notify();
            return;
        }
        // Issue #126: the explorer search filter closes on Escape once
        // the inline input has had its turn — the pre-search expansion
        // snapshot is restored over the auto-expansions.
        if self.explorer_search.is_some() {
            self.close_search(cx);
            return;
        }
        if self.zoom_viewer.is_some() {
            self.close_zoom_viewer(cx);
            return;
        }
        // Issue #100 item 4: the Settings panel closes on Escape once
        // the earlier items (new-file input, zoom viewer) have had
        // their turn; the remaining cleanups below keep their order —
        // each is a no-op when its element is not open.
        // Issue #173 (REQ-006): layered Escape. An inner customizer
        // popover closes first; an open customizer with no popover is
        // left alone so Escape cannot discard unsaved theme edits.
        // Settings still closes on Escape when the customizer is shut.
        if self.theme_customizer.is_some() {
            if self
                .theme_customizer
                .as_ref()
                .is_some_and(|state| state.active_popover.is_some())
            {
                self.close_customizer_popover(cx);
            }
            return;
        }
        // Issue #200 (M2, DESIGN §5.2): an in-flight keybinding capture
        // cancels on Escape before the Settings overlay closes — one
        // Escape cancels the capture, a second closes the overlay.
        if self.keybinding_capture.recording().is_some() {
            self.cancel_keybinding_capture(cx);
            return;
        }
        // Issue #213 (review G1): capture the higher-priority overlay
        // state before the cleanup sweep — Settings, the inline block
        // edit, and the menus/popovers each consume this Escape, and
        // none of them early-returns (`request_close_settings` may even
        // keep Settings open behind a dirty-draft Save/Discard prompt),
        // so the editor search close below must not run alongside them:
        // one Escape dismisses only the topmost overlay.
        let higher_overlay_open = self.settings_open
            || self.editing_block.is_some()
            || self.context_menu.is_some()
            || self.theme_menu.is_some()
            || self.file_menu_open
            || self.pdf_menu_open;
        if self.settings_open {
            // Issue #201 (M3): a dirty keybinding draft prompts
            // Save / Discard instead of closing silently.
            self.request_close_settings(cx);
        }
        self.commit_block_edit(window, cx);
        self.close_context_menu(cx);
        self.close_theme_menu(cx);
        // Issue #113: the File dropdown (and its recent submenu) closes
        // with the other overlays.
        self.close_file_menu(cx);
        // Issue #134: the PDF export popover closes with the rest.
        self.close_pdf_menu(cx);
        // Issue #213: the editor search panel (Ctrl+F / Cmd+F) sits at
        // the bottom of the overlay stack — it closes only when no
        // higher-priority overlay took this Escape
        // (`higher_overlay_open` above; review G1). When an editor
        // search session is open — whether focus is in the panel's
        // search input or has returned to the document editor (clicking
        // a match moves focus out of the panel) — Escape closes the
        // session and focuses the editor, the contract of the panel's
        // own hide path (`SearchPanel::hide_with_focus` in
        // gpui-component). The panel's built-in `Escape` listener
        // never receives the key: `main.rs` registers `CancelMenu`
        // for `escape` after `gpui_component::init` registered the
        // base `Escape` binding, and same-depth keymap ties resolve to
        // the later registration — so this handler must end the search
        // itself.
        let search_open = self.editor_state.read(cx).search_session().open;
        if search_open && !higher_overlay_open {
            self.editor_state.update(cx, |state, state_cx| {
                state.close_search(state_cx);
                state.focus(window, state_cx);
            });
        }
    }

    /// Mode bar buttons and ⌘1/⌘2/⌘3 keycaps switch the pane instantly
    /// (§5.1); no menu duplication in v1.
    pub(super) fn set_mode(&mut self, mode: ViewMode, window: &mut Window, cx: &mut Context<Self>) {
        // Issue #10: a keybinding-driven mode switch need not blur the
        // inline block editor first; commit any open edit so the target
        // pane shows the spliced source.
        self.commit_block_edit(window, cx);
        // Issue #12: the zoom viewer belongs to the Full Rendered
        // surface; a mode switch dismisses it.
        self.zoom_viewer = None;
        self.hovered_block = None;
        self.mode = mode;
        // Issue #58/#71: the preview must reflect the buffer immediately
        // on a mode switch — clear the debounce window so the next
        // render parses instead of reusing a stale tree, and notify the
        // cached preview view (entering Split Edit must re-render it;
        // the buffer may have changed while it was away).
        self.preview_view.update(cx, |pv, cx| {
            pv.last_edit_at = None;
            cx.notify();
        });
        // Issue #64: a fragment queued for a document that never opened
        // (the close dialog was dismissed, or the target has no
        // heading) must not fire on the next document.
        self.pending_fragment = None;
        // Issue #254 (M2, REQ-004): the view mode is session state —
        // persist eagerly on every switch (ADR-02).
        self.save_session();
        cx.notify();
    }

    /// Issue #97: the reading width preset setter — the contract the
    /// headless tests drive and the (out-of-scope) Settings panel will
    /// call: store the preset, persist it best-effort to
    /// `<config>/ui-state.toml` (a failed save never blocks the change
    /// — the `ThemeState` contract), and redraw both preview surfaces
    /// at once. The cached `PreviewView` only rebuilds on its own
    /// notifies (issue #71), so it gets a direct notify like
    /// [`Self::set_mode`] issues; the shell notify repaints the Full
    /// Rendered pane.
    pub(super) fn set_reading_width(&mut self, width: ReadingWidth, cx: &mut Context<Self>) {
        self.reading_width = width;
        if let Some(dir) = recent::config_dir() {
            let state = ui_state::UiState {
                reading_width: width,
                // Issue #134: the PDF options ride along — `save`
                // writes the whole state file.
                pdf: self.pdf_options,
                // Issue #170: the remote-images setting rides along
                // too — same whole-file contract.
                remote_images: self.remote_images,
            };
            let _ = state.save(&dir);
        }
        self.preview_view.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    /// Issue #170 (REQ-004): the Settings panel's remote-images
    /// toggle. Stores the value, persists it best-effort to
    /// `<config>/ui-state.toml` (the [`Self::set_reading_width`]
    /// contract — a failed save never blocks the change), and redraws
    /// both preview surfaces: the cached `PreviewView` gets a direct
    /// notify, the shell notify repaints the Full Rendered pane. A
    /// no-op when the value is unchanged. The engine needs no cache
    /// surgery on a flip: gated remote destinations record no
    /// failure entry (issue #170's snapshot gate), so flipping the
    /// setting on simply submits the fetches on the next frame.
    pub(crate) fn set_remote_images(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if enabled == self.remote_images {
            return;
        }
        self.remote_images = enabled;
        if let Some(dir) = recent::config_dir() {
            let state = ui_state::UiState {
                reading_width: self.reading_width,
                pdf: self.pdf_options,
                remote_images: enabled,
            };
            let _ = state.save(&dir);
        }
        self.preview_view.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    /// Issue #82 (decision #16; design §6.1/§6.4): the single Light|Dark
    /// control. The switch runs the documented contract — `Theme::change`
    /// reloads the registered config and refreshes every window (the
    /// cached `PreviewView` included), then `apply_active_editor_theme`
    /// re-applies the #81 editor/syntax overrides the change just
    /// reloaded over. A click on the active cell is a no-op. The variant
    /// persists best-effort (§6.3): a failed save never blocks the
    /// switch, and an unresolvable config dir keeps the state in memory
    /// only — the global theme mode *is* that in-memory state.
    pub(crate) fn set_variant(&mut self, variant: VariantKind, cx: &mut Context<Self>) {
        if editor_theme::active_variant(cx) == variant {
            return;
        }
        let mode = match variant {
            VariantKind::Light => ThemeMode::Light,
            VariantKind::Dark => ThemeMode::Dark,
        };
        Theme::change(mode, None, cx);
        editor_theme::apply_active_editor_theme(cx);
        if let Some(dir) = recent::config_dir() {
            let _ = ThemeState::active(variant).save(&dir);
        }
        cx.notify();
    }

    /// Issue #146: the non-blocking fallback notice. Every render
    /// surface probes the active theme's `[typography]` families before
    /// naming them (`markdown_render::code` for the preview,
    /// `editor_theme::apply_active_editor_theme` for the editor), and a
    /// family this machine lacks silently resolves to the built-in
    /// default — this surfaces *which* font fell back, once per theme
    /// change, through the shared bottom-right toast (#114). The key
    /// caches the last announced (theme id, warnings) pair: a steady
    /// state never re-toasts and never resets the dismiss timer.
    pub(super) fn refresh_font_notice(&mut self, cx: &mut Context<Self>) {
        let kind = editor_theme::active_variant(cx);
        let theme = crate::theme::active_theme(kind);
        let warnings = crate::theme::font_warnings(&theme, &|name| {
            markdown_render::family_is_installed(cx, name)
        });
        let key = format!(
            "{}|{}",
            theme.id,
            warnings
                .iter()
                .map(|warning| match warning {
                    crate::theme::ValidationWarning::MissingFont {
                        field, requested, ..
                    } => format!("{field}={requested}"),
                    other => format!("{other:?}"),
                })
                .collect::<Vec<_>>()
                .join(",")
        );
        if self.font_notice_key.as_deref() == Some(key.as_str()) {
            return;
        }
        self.font_notice_key = Some(key);
        let Some(crate::theme::ValidationWarning::MissingFont {
            field,
            requested,
            fallback,
        }) = warnings.first()
        else {
            return;
        };
        let more = (warnings.len() > 1).then(|| format!(" (+{} more)", warnings.len() - 1));
        self.show_toast(
            format!(
                "Font \"{requested}\" ({field}) is not installed — falling back to {fallback}{}",
                more.unwrap_or_default()
            ),
            cx,
        );
    }

    /// Issue #58/#71: stamp the preview debounce from the editor-state
    /// observer. The observer fires for IME preedit updates too (they
    /// emit no `InputEvent`), so preedit rides the same debounce as
    /// committed changes; it also fires for wheel scrolls and
    /// programmatic writes, so only a text change against the parse
    /// cache opens the window — scrolling must not start the debounce.
    /// The wake itself lives in [`PreviewView::stamp_edit`], which
    /// keeps at most one pending task.
    pub(super) fn note_editor_notified(&mut self, cx: &mut Context<Self>) {
        let editor = self.editor_state.clone();
        self.preview_view.update(cx, move |pv, cx| {
            // Issue #71: the dirty check compares the editor's rope
            // against the cached text directly — no per-frame `String`
            // copy of the buffer. An unparsed cache (`None`) counts as
            // "differs": the wake is then harmless, since the first
            // render parses regardless.
            let differs = pv
                .parse_cache
                .as_ref()
                .is_none_or(|(cached_text, _)| editor.read(cx).text() != cached_text.as_str());
            if differs {
                pv.stamp_edit(cx);
            }
        });
    }

    /// Explorer click: a dirty document confirms before being replaced
    /// (decisions #12 + #8); a clean one just swaps in place.
    pub(super) fn request_open_file(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Issue #10: fold an open inline block edit into the buffer
        // before the dirty check so the confirmation sees it.
        self.commit_block_edit(window, cx);
        match decide_close(
            CloseIntent::OpenFile(path.clone()),
            self.document.is_some(),
            self.is_dirty(cx),
        ) {
            CloseDecision::Proceed => self.open_file(path, window, cx),
            CloseDecision::Confirm(intent) => {
                // The open-file path only produces the first two; the
                // issue #113 intents are mapped so the match stays
                // exhaustive without a catch-all.
                self.pending_close = Some(match intent {
                    CloseIntent::OpenFile(target) => PendingClose::SwitchTo(target),
                    CloseIntent::Quit => PendingClose::Quit,
                    CloseIntent::CloseDocument => PendingClose::CloseDocument,
                    CloseIntent::SwitchFolder(dir) => PendingClose::SwitchFolder(dir),
                });
                cx.notify();
            }
        }
    }

    /// Issue #64: route one rendered-view link click. Pure
    /// classification lives in [`link_routing::classify`]; this method
    /// performs the side effect for each target kind:
    /// - external `http(s)`/`mailto` → OS default handler;
    /// - `#fragment` → scroll the active preview's matching heading
    ///   (a missing heading does nothing);
    /// - local Markdown file → open it (through the usual dirty check)
    ///   and queue its `#fragment` for a scroll once the new document
    ///   renders;
    /// - anything else → do nothing.
    pub(super) fn route_link_click(
        &mut self,
        dest: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The document's *folder* (not its file path) is what relative
        // links resolve against (issue #64 review G3).
        let doc_folder = self.document.as_ref().and_then(|doc| doc.path.parent());
        match link_routing::classify(&dest, doc_folder) {
            LinkTarget::External(url) => {
                cx.open_url(&url);
            }
            LinkTarget::Anchor(id) => match self.mode {
                // Issue #71: the split preview's anchors live in the
                // cached preview view now; Full Rendered keeps its own
                // standalone store.
                ViewMode::FullRendered => self.rendered_store.scroll_to(&id, window, cx),
                _ => self
                    .preview_view
                    .update(cx, |pv, cx| pv.split_store.scroll_to(&id, window, cx)),
            },
            LinkTarget::LocalFile { path, fragment } => {
                // Queue the fragment with its target path: the
                // dirty-close dialog may keep the old document open
                // for a while, and `render` consumes the queue only
                // once this exact document is current.
                if let Some(fragment) = fragment {
                    self.pending_fragment = Some((path.clone(), fragment));
                }
                self.request_open_file(path, window, cx);
            }
            LinkTarget::Ignored => {}
        }
    }

    pub(super) fn open_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        // Issue #10: idempotent guard — an inline block edit left open
        // (e.g. reached through the close dialog) is folded into the
        // buffer before the document is swapped.
        self.commit_block_edit(window, cx);
        // Issue #64: opening a different document abandons a queued
        // link fragment aimed at some other target — drop it so it
        // cannot fire on a document the user did not reach through
        // the link.
        let stale_fragment = self
            .pending_fragment
            .as_ref()
            .is_some_and(|(queued, _)| *queued != path);
        if stale_fragment {
            self.pending_fragment = None;
        }
        // Issue #126: opening a different document abandons a queued
        // search-hit line aimed at some other target — the same
        // stale-drop as the fragment above.
        let stale_line = self
            .pending_line
            .as_ref()
            .is_some_and(|(queued, _)| *queued != path);
        if stale_line {
            self.pending_line = None;
        }
        // Issue #12: the diagram zoom viewer belongs to the document
        // being replaced; dismiss it before the swap.
        self.zoom_viewer = None;
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(_) => return,
        };
        let text = String::from_utf8_lossy(&bytes).into_owned();
        // The open file's folder becomes the header [+ New File] target
        // (issue #7).
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                self.selected_folder = Some(parent.to_path_buf());
            }
        }
        let image_base_dir = path.parent().map(Path::to_path_buf);
        // Issue #258: the document identity the preview view's
        // virtualized lists reset on — captured before `path` moves
        // into the `Document`.
        let doc_path = Some(path.clone());
        self.document = Some(Document::open(path, text.clone()));
        self.editor_state.update(cx, |state, state_cx| {
            state.set_value(text, window, state_cx);
        });
        // Issue #58/#71: the programmatic `set_value` above fires
        // editor events (the observer stamps the debounce window for
        // them); clear the window and force a fresh parse for the
        // newly opened file, and notify the cached preview view so it
        // re-renders the new document without waiting for a pause.
        self.preview_view.update(cx, |pv, cx| {
            pv.last_edit_at = None;
            pv.parse_now = true;
            pv.base_dir = image_base_dir;
            pv.doc_path = doc_path;
            cx.notify();
        });
        // Issue #253 (M1): a successfully opened document becomes the
        // latest session (the read-error early return above never gets
        // here, so a failed open does not clobber the saved session).
        self.save_session();
        cx.notify();
    }

    /// Issue #113: close the open document — the [`Self::on_close_file`]
    /// Proceed path and the dialog's resolution
    /// (`complete_close`). Reverses [`Self::open_file`]: empty buffer,
    /// the document empty state, document-bound overlays dismissed.
    pub(crate) fn close_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Idempotent guard like `open_file`: fold any open inline
        // block edit before the buffer is cleared.
        self.commit_block_edit(window, cx);
        self.document = None;
        // Issue #12: the zoom viewer belongs to the document.
        self.zoom_viewer = None;
        self.hovered_block = None;
        // Issue #64: a queued fragment targets the closing document.
        self.pending_fragment = None;
        // Issue #126: a queued search-hit line targets it too.
        self.pending_line = None;
        self.editor_state.update(cx, |state, state_cx| {
            state.set_value(String::new(), window, state_cx);
        });
        // Mirror `open_file`'s preview refresh: the empty state shows
        // regardless of mode, but the cached preview must drop the old
        // document's parse tree.
        self.preview_view.update(cx, |pv, cx| {
            pv.last_edit_at = None;
            pv.parse_now = true;
            pv.base_dir = None;
            // Issue #258: the empty state swaps the document identity —
            // the virtualized lists reset on it.
            pv.doc_path = None;
            cx.notify();
        });
        // Issue #253 (M1): `CloseFile` clears `open_file` while the
        // workspace root stays — the eager save records both (ADR-02).
        self.save_session();
        cx.notify();
    }

    /// Issue #253 (M1, DESIGN §Mutation & Quit Persistence): snapshot
    /// the five session fields from the current app state and persist
    /// them best-effort to `<config_dir>/session.toml` (ADR-02 eager
    /// save). An unresolvable config dir is a no-op; a failed save is
    /// ignored — it must never block a UI interaction. The `expanded`
    /// set is sorted so repeated saves produce a deterministic file.
    pub(crate) fn save_session(&self) {
        let Some(dir) = recent::config_dir() else {
            return;
        };
        let mut expanded: Vec<PathBuf> = self.expanded.iter().cloned().collect();
        expanded.sort();
        let state = SessionState {
            workspace_root: self.workspace_root.clone(),
            open_file: self.document.as_ref().map(|doc| doc.path.clone()),
            expanded,
            mode: self.mode,
            explorer_collapsed: self.explorer_collapsed,
        };
        let _ = state.save(&dir);
    }

    /// Write the buffer to disk; `Ok(())` clears the dirty flag.
    pub(super) fn save_active(&mut self, cx: &mut Context<Self>) -> Result<(), ()> {
        let Some(document) = self.document.clone() else {
            return Err(());
        };
        let text = self.editor_text(cx);
        match std::fs::write(&document.path, text.as_bytes()) {
            Ok(()) => {
                if let Some(doc) = self.document.as_mut() {
                    doc.mark_saved(&text);
                }
                // Clearing the dirty flag does not change the buffer, so no
                // editor change event fires; notify explicitly so the dirty
                // dot disappears right after a successful save.
                // Issue #58/#71: also clear the debounce window — the
                // issue asks for an immediate preview refresh on save —
                // and notify the cached preview view.
                self.preview_view.update(cx, |pv, cx| {
                    pv.last_edit_at = None;
                    cx.notify();
                });
                cx.notify();
                Ok(())
            }
            Err(_) => Err(()),
        }
    }
}
