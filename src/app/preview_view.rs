//! The Split Edit preview: a cached child view (issue #71).
//!
//! Issue #71 moves the live rendered preview (issues #2 + #8) out of
//! the shell's per-frame element tree into its own [`Render`] view,
//! embedded with [`Entity::cached`]: a keystroke notify on
//! [`SlateApp`] then rebuilds only the chrome, while the preview
//! subtree is reused until the preview view itself is notified. The
//! view owns everything the preview needs and nothing the shell needs:
//!
//! - the shared editing engine ([`EditorState`]) and the preview
//!   scroll handle the proportional sync (decision #10) writes into
//!   (issue #8);
//! - the parse cache and the trailing debounce (issues #2/#58): the
//!   unchanged-text check compares the editor's rope against the
//!   cached text without copying the buffer to a `String`, and at
//!   most one debounce wake is ever pending — replacing the stored
//!   [`Task`] cancels the previous one;
//! - the local PlantUML daemon feed and the offline math/Mermaid
//!   surfaces (issues #4/#5), pumped once per preview render;
//! - the render wake (issue #151): one background task polls the two
//!   engines while any submission is in flight, so a completion that
//!   lands between frames still repaints this cached view and the
//!   shell instead of leaving a stale "Rendering…" placeholder;
//! - the heading anchor store for the split pane (issue #64),
//!   including the consumption of a queued `#fragment` — which can
//!   only happen here, because the anchors are registered while this
//!   view renders.
//!
//! The Full Rendered pane stays in the shell (issue #71, item 8): it
//! pumps the same engines through this view's snapshots.

use std::sync::Arc;

use gpui::{
    App, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render, Styled, Window,
    div, px, rgb,
};

use super::*;

/// Issue #151: the render-wake poll interval — how often the wake task
/// checks the engines for completions while a submission is in flight.
/// Short enough that a landed render repaints within ~50 ms, long
/// enough to stay cheap while idle; the wake disarms itself as soon as
/// both engines report no pending work.
pub(crate) const RENDER_WAKE_POLL: Duration = Duration::from_millis(50);

/// The Split Edit preview view (issue #71). See the module header for
/// the ownership layout; every field is owned here so the shell's
/// per-frame rebuilds never touch the preview subtree.
pub(crate) struct PreviewView {
    /// Weak handle to the shell — the preview never outlives it, and
    /// the weak edge keeps the ownership graph acyclic. Upgraded only
    /// inside click/scroll callbacks and the fragment consumption.
    app: WeakEntity<SlateApp>,
    /// The shared editing engine (the same entity the shell's editor
    /// surfaces render); the preview reads its text and scroll metrics
    /// through it.
    editor: Entity<EditorState>,
    /// Scroll state of the preview half (issue #8): the root tracks
    /// this handle so the sync can read user scrolls from it and drive
    /// it from the editor. Clones share the underlying state, which is
    /// how the shell's sync functions reach it across the entity
    /// boundary.
    pub(crate) preview_scroll: ScrollHandle,
    /// Issue #64: heading anchor store for the Split Edit preview —
    /// wraps `preview_scroll`, the handle the root tracks below.
    pub(crate) split_store: markdown_render::AnchorStore,
    /// Issue #4: the local PlantUML pipeline — daemon, SHA-256 cache,
    /// and the per-frame snapshot the preview consumes.
    pub(crate) plantuml: plantuml::PlantumlEngine,
    /// Issue #5: the offline math + Mermaid surfaces — pure-Rust render
    /// worker, SHA-256 cache, and the per-frame snapshot.
    pub(crate) surfaces: surfaces::SurfaceEngine,
    /// Issue #2: parse cache for the rendered preview — the buffer text
    /// the cached blocks were parsed from, plus the parsed block tree.
    pub(crate) parse_cache: Option<(String, Vec<Block>)>,
    /// Issue #58: timestamp of the last editor event feeding the
    /// preview (stamped by the shell's `cx.observe` on the editor
    /// state, which also covers IME preedit). `Some(t)` with
    /// `t.elapsed() < PREVIEW_DEBOUNCE` = edits are flowing: the stale
    /// cached tree keeps rendering. `None` = the next preview refresh
    /// must parse immediately (set by mode switches, file open, and
    /// save).
    pub(crate) last_edit_at: Option<Instant>,
    /// Issue #71: force a fresh parse on the next render regardless of
    /// the debounce window — set by the actions that change the buffer
    /// outside the typing flow (file open, inline block-edit commit),
    /// so they never wait for a pause.
    pub(crate) parse_now: bool,
    /// Issue #71: the single pending debounce wake. Assigning a new
    /// task drops the previous one, and dropping a `Task` cancels it,
    /// so a typing burst never accumulates timers.
    debounce_task: Option<Task<()>>,
    /// Issue #151: the single pending render wake — a background task
    /// that polls the diagram/math engines while submissions are in
    /// flight and notifies this view plus the shell when completions
    /// land; `None` = no wake armed. [`Self::ensure_render_wake`]
    /// arms it whenever `has_pending` goes true.
    pub(crate) render_wake: Option<Task<()>>,
    /// Issue #169: document directory for relative image paths.
    /// Cached here so preview render / nested updates never re-read
    /// `SlateApp` (GPUI forbids that while the shell is updating).
    pub(crate) base_dir: Option<std::path::PathBuf>,
}

impl PreviewView {
    pub(crate) fn new(
        app: WeakEntity<SlateApp>,
        editor: Entity<EditorState>,
        _cx: &mut Context<Self>,
    ) -> Self {
        let preview_scroll = ScrollHandle::new();
        // Issue #64: the store shares `preview_scroll`'s state
        // (ScrollHandle clones share the underlying Rc state, the
        // same mechanism `track_scroll` uses).
        let split_store = markdown_render::AnchorStore::new(preview_scroll.clone());
        Self {
            app,
            editor,
            preview_scroll,
            split_store,
            plantuml: plantuml::PlantumlEngine::new(),
            surfaces: surfaces::SurfaceEngine::new(),
            parse_cache: None,
            last_edit_at: None,
            parse_now: false,
            debounce_task: None,
            render_wake: None,
            base_dir: None,
        }
    }

    /// Issue #58/#71: stamp the trailing debounce. The wake lands
    /// [`PREVIEW_DEBOUNCE`] after the *last* event and notifies this
    /// view; wakes fired mid-burst are harmless — they only notify,
    /// and the debounce window in [`Self::preview_blocks`] still
    /// suppresses the parse. Issue #71: exactly one wake is ever
    /// pending — assigning the new task drops (and thereby cancels)
    /// the previous one.
    pub(crate) fn stamp_edit(&mut self, cx: &mut Context<Self>) {
        // Issue #89: the executor clock is the scheduler clock — the
        // real monotonic clock in production, the deterministic test
        // clock under `#[gpui::test]` — so the debounce window follows
        // `advance_clock` in headless tests with no production change.
        self.last_edit_at = Some(cx.background_executor().now());
        self.debounce_task = Some(cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(PREVIEW_DEBOUNCE).await;
            cx.update(|cx| {
                let _ = weak.update(cx, |_, cx| cx.notify());
            });
        }));
    }

    /// Issue #151: arm the render wake when a diagram/math submission
    /// is in flight and no wake is pending. Completions land on worker
    /// threads, and [`Entity::cached`] suppresses the shell's
    /// incidental redraws of this subtree — without the wake, a render
    /// that finishes after the frame that submitted it would leave the
    /// "Rendering…" placeholder on screen until an unrelated edit
    /// repaints. One task is ever armed; it disarms itself (clears
    /// [`Self::render_wake`]) once both engines report no pending
    /// work, so a typing burst never accumulates wakes.
    pub(crate) fn ensure_render_wake(&mut self, cx: &mut Context<Self>) {
        if self.render_wake.is_some()
            || !(self.plantuml.has_pending() || self.surfaces.has_pending())
        {
            return;
        }
        self.render_wake = Some(cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor().timer(RENDER_WAKE_POLL).await;
                // Drain the engines on the main thread; a completion
                // notifies this view and the shell so the new image
                // paints without waiting for an unrelated edit.
                let pending = cx.update(|app| {
                    let Ok(pending) = weak.update(app, |this, cx| {
                        this.pump_engines(cx);
                        let pending = this.plantuml.has_pending() || this.surfaces.has_pending();
                        if !pending {
                            // The engines went idle: clear the field
                            // so the next frame can re-arm (a stale
                            // `Some` would block this wake's arming).
                            this.render_wake = None;
                        }
                        pending
                    }) else {
                        // The view is gone — nothing left to wake.
                        return false;
                    };
                    pending
                });
                if !pending {
                    break;
                }
            }
        }));
    }

    /// Issue #151: the wake's poll step — drains both engines'
    /// completion channels and notifies on new results: this view
    /// (via `cx.notify`) and the shell through the weak `app` handle
    /// (the Full Rendered pane renders outside this subtree, so its
    /// pump only sees new images on the next shell repaint). Returns
    /// whether at least one result landed.
    fn pump_engines(&mut self, cx: &mut Context<Self>) -> bool {
        let mut done = false;
        self.plantuml.poll();
        if self.plantuml.take_done() {
            done = true;
            cx.notify();
        }
        self.surfaces.poll();
        if self.surfaces.take_done() {
            done = true;
            cx.notify();
        }
        if done {
            if let Some(app) = self.app.upgrade() {
                let _ = app.update(cx, |_, app_cx| app_cx.notify());
            }
        }
        done
    }

    /// Issue #64/#71: the per-frame link dispatcher handed to the
    /// render layer — upgrades the weak `SlateApp` handle inside the
    /// click closure and routes the destination through
    /// [`SlateApp::route_link_click`] (the same pattern
    /// [`SlateApp::link_dispatch`] uses for the Full Rendered pane).
    fn link_dispatcher(&self) -> markdown_render::LinkDispatcher {
        let weak = self.app.clone();
        Arc::new(move |dest: String, window: &mut Window, app_cx: &mut App| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let _ = app.update(app_cx, |this, cx| this.route_link_click(dest, window, cx));
        })
    }

    /// The buffer's parsed block tree, cached by buffer text (issue
    /// #2): the document re-parses only when the text changed;
    /// otherwise the cached tree is reused (cloned for the renderer).
    /// Issue #131: the diagram/math theme for this frame — derived
    /// from the same resolved palette [`Self::render`] paints with,
    /// so every engine call and snapshot agrees on one theme hash.
    pub(crate) fn diagram_theme(&self, cx: &App) -> crate::diagram_theme::DiagramTheme {
        crate::diagram_theme::DiagramTheme::from_palette(&markdown_render::Palette::for_variant(
            active_variant(cx),
        ))
    }

    /// Issue #169: relative image paths resolve against the open
    /// document's directory; an unsaved buffer uses the process CWD
    /// (`None` here).
    pub(crate) fn document_base_dir(&self, _cx: &App) -> Option<std::path::PathBuf> {
        self.base_dir.clone()
    }

    /// Issue #58 adds a trailing debounce on top: while editor events
    /// are still flowing (`last_edit_at` within
    /// [`PREVIEW_DEBOUNCE`]), a *changed* buffer keeps rendering the
    /// stale cached tree instead of re-parsing per keystroke; the wake
    /// scheduled by [`Self::stamp_edit`] re-renders after the pause,
    /// when the window has elapsed and the fresh parse runs. Issue
    /// #71: the unchanged-text and cache-key checks compare the
    /// editor's rope against the cached text directly — no per-frame
    /// `String` copy of the buffer; only a fresh parse (and the
    /// cache-key write) materializes the text. `parse_now` forces the
    /// fresh parse even inside a debounce window.
    pub(crate) fn preview_blocks(&mut self, cx: &mut Context<Self>) -> Vec<Block> {
        let cached = self.parse_cache.take();
        let guard = self.editor.read(cx);
        let rope = guard.text();
        match cached {
            Some((cached_text, blocks)) if rope == cached_text.as_str() => {
                // Unchanged buffer: the cached tree *is* the fresh
                // tree; a forced refresh from an explicit action is
                // consumed here.
                self.parse_now = false;
                self.parse_cache = Some((cached_text, blocks.clone()));
                blocks
            }
            Some((cached_text, blocks))
                if !self.parse_now
                    && self.last_edit_at.is_some_and(|at| {
                        // Issue #89: measure against the executor
                        // (scheduler) clock instead of `elapsed()` so
                        // headless tests can advance the debounce
                        // window; production keeps the same monotonic
                        // time base.
                        cx.background_executor().now().saturating_duration_since(at)
                            < PREVIEW_DEBOUNCE
                    }) =>
            {
                // Issue #58: edits are flowing — show the stale tree
                // rather than re-parse; the debounced wake re-renders.
                self.parse_cache = Some((cached_text, blocks.clone()));
                blocks
            }
            _ => {
                // Issue #71: the only path that copies the buffer to
                // a `String` — the parser and the cache key both need
                // it, and it happens once per settle, not per frame.
                let text = rope.to_string();
                let blocks = markdown::parse(&text);
                self.parse_now = false;
                self.parse_cache = Some((text, blocks.clone()));
                blocks
            }
        }
    }
}

impl Render for PreviewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let blocks = self.preview_blocks(cx);
        // Issue #80: the palette is the resolved `preview` block of the
        // active variant. This view reads the live theme mode every
        // render; a variant switch through `Theme::change` refreshes
        // every window, and gpui re-renders this cached subtree while
        // `window.refreshing` — the new colors land without a restart
        // (a plain `SlateApp` notify would leave them stale).
        let variant = active_variant(cx);
        let palette = markdown_render::Palette::for_variant(variant);
        // Issue #146: the theme's resolved typography rides the same
        // per-frame theme read — a theme switch repaints this cached
        // view with the new fonts, sizes and leading without a restart.
        let typo = crate::theme::active_typography(variant);
        // Issue #131: the diagram/math theme follows the same resolved
        // palette — one source of truth for every engine call and
        // snapshot this frame.
        let theme = crate::diagram_theme::DiagramTheme::from_palette(&palette);
        // Issue #4: feed the local PlantUML daemon, fold finished
        // renders into the cache, and wake exactly one extra frame
        // when new images (or failures) landed.
        self.plantuml.ensure_requests(&blocks, &theme);
        self.plantuml.poll();
        if self.plantuml.take_done() {
            cx.notify();
        }
        let diagrams = self.plantuml.snapshot(&theme);
        // Issue #5: the same feed pattern for the offline math and
        // Mermaid surfaces (pure-Rust worker, SHA-256 cache).
        // Issue #170: the remote-images setting rides the same
        // per-frame shell read as the reading width below — the
        // cached view only rebuilds on its own notifies, and the
        // shell's `set_remote_images` notifies it when the toggle
        // changes. A dead shell handle (never in practice) keeps the
        // offline-first `false` default.
        let remote_images = self
            .app
            .upgrade()
            .map(|app| app.read(cx).remote_images)
            .unwrap_or(false);
        let base_dir = self.document_base_dir(cx);
        self.surfaces
            .ensure_requests(&blocks, &theme, base_dir.as_deref(), remote_images);
        self.surfaces.poll();
        if self.surfaces.take_done() {
            cx.notify();
        }
        let surf = self
            .surfaces
            .snapshot(&theme, base_dir.as_deref(), remote_images);
        // Issue #151: arm the render wake — both engines were just fed
        // above, and their completions land on worker threads with no
        // other notify path. Without the wake, this cached view would
        // keep showing its "Rendering…" placeholders until an
        // unrelated edit repaints it.
        self.ensure_render_wake(cx);
        // Issue #64: per-frame link dispatch and heading anchors for
        // the split preview; the store wraps `preview_scroll`, the
        // handle this view's root tracks below.
        let on_link = self.link_dispatcher();
        self.split_store.reset_frame();
        // Issue #97: the reading width preset comes from the shell —
        // this cached view only rebuilds on its own notifies, and the
        // shell's setter notifies it when the preset changes. A dead
        // shell handle (never in practice) keeps the `Wide` default.
        let width = self
            .app
            .upgrade()
            .map(|app| app.read(cx).reading_width)
            .unwrap_or_default();
        let column = markdown_render::column(
            &blocks,
            &palette,
            &typo,
            width,
            &diagrams,
            &surf,
            &on_link,
            &self.split_store,
            cx,
        );
        // Issue #64/#71: consume a fragment queued for a freshly
        // opened local-file link — but only once that exact document
        // is the current one (while the dirty-close dialog holds the
        // old document open, the queue must not fire against it).
        // The column above registered this document's heading anchors
        // just now, and the cached shell view cannot register them on
        // our behalf, so the consumption lives here: a match scrolls
        // (ScrollAnchor defers the scroll to after this frame paints,
        // when anchor origins are valid); a missing heading is a no-op
        // and the queue entry is cleared either way.
        if let Some(app) = self.app.upgrade() {
            let target = app.update(cx, |this, _| {
                let hit = this.pending_fragment.as_ref().is_some_and(|(path, _)| {
                    this.document.as_ref().is_some_and(|doc| doc.path == *path)
                });
                if hit {
                    this.pending_fragment.take()
                } else {
                    None
                }
            });
            if let Some((_path, id)) = target {
                self.split_store.scroll_to(&id, window, cx);
            }
        }
        let scroll_weak = self.app.clone();
        div()
            .id("preview-pane")
            .flex_1()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.preview_scroll)
            .bg(rgb(palette.bg))
            .on_scroll(
                move |event: &ScrollEvent, window: &mut Window, app_cx: &mut App| {
                    // Convert the delta exactly like the pane's internal
                    // scroll listener does (lines × window line height), so
                    // the predicted offset matches the one the pane applies.
                    let delta_y = f64::from(event.delta.pixel_delta(window.line_height()).y);
                    let Some(app) = scroll_weak.upgrade() else {
                        return;
                    };
                    app.update(app_cx, |this, cx| {
                        this.sync_editor_from_preview(delta_y, cx)
                    });
                },
            )
            .child(
                div()
                    .id("preview-surface")
                    .flex()
                    .flex_col()
                    .items_center()
                    .pt(px(PREVIEW_PADDING_Y))
                    .pb(px(PREVIEW_PADDING_Y))
                    .px_4()
                    .child(column),
            )
    }
}
