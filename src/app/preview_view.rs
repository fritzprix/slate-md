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
    App, Context, Entity, IntoElement, ListAlignment, ListScrollEvent, ListState, ParentElement,
    Render, Styled, Window, div, point, px, rgb,
};
use gpui_component::Sizable as _;
use gpui_component::spinner::Spinner;

use super::*;

/// Issue #151: the render-wake poll interval — how often the wake task
/// checks the engines for completions while a submission is in flight.
/// Short enough that a landed render repaints within ~50 ms, long
/// enough to stay cheap while idle; the wake disarms itself as soon as
/// both engines report no pending work.
pub(crate) const RENDER_WAKE_POLL: Duration = Duration::from_millis(50);

/// Issue #258: the virtualized list's overdraw band — how far past the
/// viewport the preview keeps items laid out, in pixels. Generous
/// enough that a fast fling never exposes an unmeasured gap, small
/// enough that a 300 KB document still lays out a few dozen blocks per
/// frame instead of thousands.
pub(crate) const LIST_OVERDRAW: f32 = 240.0;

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
    /// Issue #64: heading anchor store for the Split Edit preview —
    /// wraps the pane's legacy `ScrollHandle` (kept for the
    /// `ScrollAnchor` fallback path). Issue #258: `Arc`-shared with
    /// the per-frame list render closure; heading scrolls go through
    /// the bound list state instead.
    pub(crate) split_store: Arc<markdown_render::AnchorStore>,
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
    /// Issue #258: identity of the open document (its path; `None` for
    /// the closed/empty state). The shell mirrors it here at every
    /// document swap so [`Self::preview_blocks`] can tell a swap from a
    /// same-document edit without reading the shell — forbidden from
    /// inside the shell's own update.
    pub(crate) doc_path: Option<std::path::PathBuf>,
    /// Issue #258: the split preview's virtualized list state — the
    /// pane renders through a [`gpui::List`], so only the viewport's
    /// blocks (plus [`LIST_OVERDRAW`]) are laid out per frame.
    pub(crate) preview_list: ListState,
    /// Issue #258: the Full Rendered pane's virtualized list state —
    /// owned here (both panes share the parse cache) but rendered by
    /// the shell.
    pub(crate) rendered_list: ListState,
    /// Issue #258: the document identity the list states were last
    /// reset for; a mismatch with [`Self::doc_path`] means the buffer
    /// swapped and both lists restart from the top.
    list_doc_id: Option<std::path::PathBuf>,
    /// Issue #258: the block count the list states currently hold —
    /// drives the remeasure-vs-reset decision in
    /// [`Self::sync_list_to_blocks`].
    list_len: usize,
    /// Issue #258: parse generation — bumped by every superseding fresh
    /// parse (sync or async). A large-parse landing carrying a stale
    /// generation is dropped instead of overwriting a newer cache.
    parse_generation: u64,
    /// Issue #258: the buffer text of the in-flight large parse; an
    /// identical buffer never spawns a second task.
    inflight_text: Option<String>,
    /// Issue #258: a large parse is in flight — the panes show the
    /// stale tree (or empty on a swap) plus the quiet loading chip.
    pub(crate) parse_pending: bool,
    /// Issue #258: the pending large-parse landing task; assigning a
    /// new one drops (and cancels) the previous.
    parse_task: Option<Task<()>>,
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
        // Issue #258: the store is shared with the per-frame render
        // closures (a `List` item renderer must be `'static`), hence
        // the `Arc`.
        let split_store = Arc::new(markdown_render::AnchorStore::new(preview_scroll.clone()));
        // Issue #258: the virtualized preview lists — top-aligned with
        // the generous [`LIST_OVERDRAW`] band. The split list carries
        // the preview→editor sync half: the list's scroll handler fires
        // after the scroll applied, so the sync reads the real offset
        // instead of predicting one from a delta.
        let preview_list = ListState::new(0, ListAlignment::Top, px(LIST_OVERDRAW));
        let sync_weak = app.clone();
        preview_list.set_scroll_handler(move |event: &ListScrollEvent, _window, app_cx| {
            if !event.is_scrolled {
                return;
            }
            let Some(app) = sync_weak.upgrade() else {
                return;
            };
            let _ = app.update(app_cx, |this, cx| this.sync_editor_from_preview(cx));
        });
        let rendered_list = ListState::new(0, ListAlignment::Top, px(LIST_OVERDRAW));
        Self {
            app,
            editor,
            split_store,
            plantuml: plantuml::PlantumlEngine::new(),
            surfaces: surfaces::SurfaceEngine::new(),
            parse_cache: None,
            last_edit_at: None,
            parse_now: false,
            debounce_task: None,
            render_wake: None,
            base_dir: None,
            doc_path: None,
            preview_list,
            rendered_list,
            list_doc_id: None,
            list_len: 0,
            parse_generation: 0,
            inflight_text: None,
            parse_pending: false,
            parse_task: None,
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
        // Issue #258: a document swap (path identity changed) restarts
        // both virtualized lists from the top; the fresh parse — sync or
        // async landing — repopulates them with the real tree.
        let doc_swapped = self.doc_path != self.list_doc_id;
        if doc_swapped {
            self.list_doc_id = self.doc_path.clone();
            self.preview_list.reset_with_uniform_height(0, px(0.));
            self.rendered_list.reset_with_uniform_height(0, px(0.));
            self.list_len = 0;
            // Drop the previous document's tree: the swap must never
            // show (or keep showing) another document's blocks, and a
            // same-text swap (a rename) simply re-parses.
            self.parse_cache = None;
        }
        let cached = self.parse_cache.take();
        let guard = self.editor.read(cx);
        let rope = guard.text();
        // Issue #258: the exact buffer is already in flight on a
        // background thread — keep rendering the stale tree (same
        // document) or empty (swap) plus the loading chip, without
        // re-parsing or spawning a second task per frame.
        if self.parse_pending && self.inflight_text.as_ref().is_some_and(|t| rope == t.as_str()) {
            if let Some((text, blocks)) = cached {
                self.parse_cache = Some((text, blocks.clone()));
                return blocks;
            }
            return Vec::new();
        }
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
                self.parse_now = false;
                // Issue #258: large buffers parse off the main thread —
                // the panes keep the stale tree (or empty on a swap)
                // and show the quiet loading chip until the result
                // lands. The generation bump inside supersedes any
                // in-flight parse, so a late landing can never
                // overwrite a newer buffer (close/switch included).
                if text.len() >= markdown_render::LARGE_PARSE_THRESHOLD {
                    let stale = if doc_swapped { None } else { cached };
                    return self.start_async_parse(text, stale, cx);
                }
                self.parse_generation += 1;
                self.inflight_text = None;
                self.parse_pending = false;
                let blocks = markdown::parse(&text);
                let line_px = markdown_render::body_line_height_px(
                    &crate::theme::active_typography(active_variant(cx)),
                );
                self.sync_list_to_blocks(&text, &blocks, line_px);
                self.parse_cache = Some((text, blocks.clone()));
                blocks
            }
        }
    }

    /// Issue #258: hand a large buffer to a background thread. The parse
    /// — plus a syntax-highlight prewarm of every fenced code block, so
    /// the frames after landing never re-run syntect on the main thread
    /// — runs on the background executor; the landing task drops the
    /// result when a newer parse superseded it in the meantime (issue
    /// #258's generation guard: a late landing from a closed or
    /// switched-away document can never overwrite the live cache).
    /// Returns the blocks to render this frame: the stale same-document
    /// tree, or empty when there is none (a swap).
    fn start_async_parse(
        &mut self,
        text: String,
        stale: Option<(String, Vec<Block>)>,
        cx: &mut Context<Self>,
    ) -> Vec<Block> {
        // Dedupe: the exact buffer is already being parsed.
        if self.parse_pending && self.inflight_text.as_deref() == Some(text.as_str()) {
            return stale.map(|(_, blocks)| blocks).unwrap_or_default();
        }
        self.parse_generation += 1;
        let generation = self.parse_generation;
        self.inflight_text = Some(text.clone());
        self.parse_pending = true;
        // The highlight prewarm keys the issue #58 cache by (fence
        // token, ink, dark, content hash) — capture the frame's theme
        // pair so the prewarmed entries are the ones the renderer will
        // ask for.
        let palette = markdown_render::Palette::for_variant(active_variant(cx));
        let ink = palette.code_ink;
        let dark = palette.dark;
        let line_px = markdown_render::body_line_height_px(
            &crate::theme::active_typography(active_variant(cx)),
        );
        let bg = cx.background_executor().spawn(async move {
            let blocks = markdown::parse(&text);
            for block in &blocks {
                if let Block::CodeBlock { info, text, .. } = block {
                    markdown_render::highlighted_runs(text, info.as_deref(), ink, dark);
                }
            }
            (text, blocks)
        });
        self.parse_task = Some(cx.spawn(async move |weak, cx| {
            let (text, blocks) = bg.await;
            cx.update(|app_cx| {
                let _ = weak.update(app_cx, |this, cx| {
                    // A newer parse superseded this one (switch, close,
                    // further edits): drop the stale result.
                    if this.parse_generation != generation {
                        return;
                    }
                    this.parse_pending = false;
                    this.inflight_text = None;
                    this.sync_list_to_blocks(&text, &blocks, line_px);
                    this.parse_cache = Some((text, blocks.clone()));
                    cx.notify();
                    // The Full Rendered pane renders outside this
                    // subtree: wake the shell too.
                    if let Some(app) = this.app.upgrade() {
                        let _ = app.update(cx, |_, app_cx| app_cx.notify());
                    }
                });
            });
        }));
        stale.map(|(_, blocks)| blocks).unwrap_or_default()
    }

    /// Issue #258: reconcile the virtualized list states with a freshly
    /// parsed tree. An unchanged block count remeasures in place — the
    /// proportional scroll anchor survives, so typing mid-document never
    /// jumps; a changed count (paragraph added or removed, or the first
    /// population after a swap) resets with the mean size hint and
    /// restores the pixel scroll offset captured before the reset.
    fn sync_list_to_blocks(&mut self, text: &str, blocks: &[Block], line_px: f32) {
        let len = blocks.len();
        if len == self.list_len {
            self.preview_list.remeasure();
            self.rendered_list.remeasure();
            return;
        }
        // Where the user is, in the scrollbar's negative-y convention —
        // captured before the reset rebuilds the item tree.
        let keep_y = self.preview_list.scroll_px_offset_for_scrollbar().y;
        let mean = markdown_render::estimate_mean_height(text, blocks, line_px);
        self.preview_list
            .reset_with_uniform_height(len, px(mean));
        self.rendered_list
            .reset_with_uniform_height(len, px(mean));
        // Restore the offset on both lists (a no-op before the first
        // layout, where the offset is zero anyway).
        self.preview_list
            .set_offset_from_scrollbar(point(px(0.), keep_y));
        self.rendered_list
            .set_offset_from_scrollbar(point(px(0.), keep_y));
        self.list_len = len;
    }
}

/// Issue #258: the quiet loading chip shown while a large document's
/// background parse is in flight — a dimmed spinner plus label at the
/// top of the preview pane. Both panes render it from their roots; the
/// headless tests probe it through its debug selector.
pub(crate) fn loading_chip(palette: &markdown_render::Palette) -> impl IntoElement {
    div()
        .id("preview-loading")
        .debug_selector(|| "preview-loading".to_string())
        .flex()
        .items_center()
        .gap_2()
        .px_4()
        .pt(px(6.))
        .child(Spinner::new().xsmall().color(rgb(palette.ink_dim).into()))
        .child(
            div()
                .text_color(rgb(palette.ink_dim))
                .text_size(px(13.))
                .child("Rendering…"),
        )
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
        // the split preview.
        let on_link = self.link_dispatcher();
        self.split_store.reset_frame();
        // Issue #258: the heading id → block index map is rebuilt from
        // the full tree every frame — the virtualized list only renders
        // the viewport, but a `#fragment` must reach any heading.
        self.split_store.rebuild_heading_map(&blocks);
        *self.split_store.list.borrow_mut() = Some(self.preview_list.clone());
        // Issue #97: the reading width preset comes from the shell —
        // this cached view only rebuilds on its own notifies, and the
        // shell's setter notifies it when the preset changes. A dead
        // shell handle (never in practice) keeps the `Wide` default.
        let width = self
            .app
            .upgrade()
            .map(|app| app.read(cx).reading_width)
            .unwrap_or_default();
        // Issue #258: the virtualized column — only the viewport's
        // blocks (plus the [`LIST_OVERDRAW`] band) are laid out per
        // frame. The item renderer owns cloned per-frame state: the
        // parsed tree (moved — no extra clone), the theme pair, the
        // engine snapshots (`Arc`; the pure renderers borrow through
        // them), the dispatcher and the anchor store.
        let blocks_arc = Arc::new(blocks);
        let palette_c = palette;
        let typo_c = typo.clone();
        let diagrams_arc = Arc::new(diagrams);
        let surf_arc = Arc::new(surf);
        let store = self.split_store.clone();
        let list = markdown_render::column_list(
            self.preview_list.clone(),
            &palette_c,
            &typo,
            width,
            cx,
            move |ix, _window, app_cx| {
                let Some(block) = blocks_arc.get(ix) else {
                    return div().into_any_element();
                };
                markdown_render::render_block(
                    block,
                    &palette_c,
                    &typo_c,
                    width,
                    &diagrams_arc,
                    &surf_arc,
                    &on_link,
                    &store,
                    app_cx,
                )
            },
        );
        // Issue #64/#71: consume a fragment queued for a freshly
        // opened local-file link — but only once that exact document
        // is the current one (while the dirty-close dialog holds the
        // old document open, the queue must not fire against it).
        // The heading map above covers this document's headings (even
        // the ones the list is not rendering), and the cached shell
        // view cannot register them on our behalf, so the consumption
        // lives here: a match scrolls the list (the pending scroll
        // applies on the list's next layout); a missing heading is a
        // no-op and the queue entry is cleared either way.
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
        // Issue #258: the quiet loading chip while a large parse is in
        // flight; the list keeps the stale (or empty) tree underneath.
        let pending = self.parse_pending;
        div()
            .id("preview-pane")
            .flex_1()
            // Issue #258: this pane is the prepaint root of the cached
            // view — it is laid out under the cached node's definite
            // bounds, so an explicit `w_full` (not auto width) is what
            // makes the column take the pane's full width; `flex_1`
            // keeps the pane's basis at zero for the uncached (inspector
            // picking) path, where the pane itself is the row's flex
            // item and the basis wins over the width.
            .w_full()
            .h_full()
            .bg(rgb(palette.bg))
            .flex()
            .flex_col()
            .children(pending.then(|| loading_chip(&palette)))
            .child(
                div()
                    .id("preview-surface")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .pt(px(PREVIEW_PADDING_Y))
                    .pb(px(PREVIEW_PADDING_Y))
                    .px_4()
                    .child(list),
            )
    }
}
