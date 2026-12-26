//! Issue #126: the explorer inline search (design §5.4, decision #5) —
//! the context menu's Search entry opens a filter input at the top of
//! the workspace tree; typing prunes the tree to name matches (folders
//! containing matches auto-expand) and scans Markdown file contents
//! for a "matches in files" section below. Clicking a hit opens the
//! file and moves the editor caret to the matching line. Escape (or
//! Enter) closes the filter and restores the pre-search expansion
//! snapshot.
//!
//! The pure logic (name matching, tree pruning, the content scan)
//! lives in [`crate::explorer_search`]; this module is the GPUI shell
//! around it: the filter input's subscriptions, the debounced scan
//! task, the row renderers, and the hit-open path.

use super::*;
use crate::explorer_search::{self, ContentHit};
use gpui::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, Styled, Window, div, px, rgb,
};
use gpui_component::input::Input;

/// Issue #126: the trailing debounce for the content scan — the scan
/// re-runs [`explorer_search::scan_content`] only after typing pauses
/// for this long, the same pattern as [`PREVIEW_DEBOUNCE`] (issue
/// #58/#71). 150 ms sits at the lower edge of the preview's 150–200 ms
/// window: long enough to swallow a typing burst, short enough that
/// the results feel immediate.
pub(crate) const SEARCH_SCAN_DEBOUNCE: Duration = Duration::from_millis(150);

/// Issue #126: the filter input's placeholder text.
pub(crate) const SEARCH_FILTER_PLACEHOLDER: &str = "filter";

/// Issue #126: the active search-mode state — everything the filter
/// input and the pruned tree render need, plus the pre-search
/// expansion snapshot [`SlateApp::close_search`] restores.
pub(crate) struct ExplorerSearchState {
    /// The folder the context menu's Search entry targeted — the
    /// subtree the filter prunes and the content scan walks.
    pub(crate) scope: PathBuf,
    /// The filter input's state (the row renders [`Input`] over it).
    pub(crate) input: Entity<InputState>,
    /// The query's current text, mirrored from the input on every
    /// `InputEvent::Change` — the scan and the prune read this.
    pub(crate) query: String,
    /// `expanded` as it was when the search opened — restored verbatim
    /// on close so the user's chevrons survive the filter (issue #126:
    /// auto-expansion must not leak into the session state).
    pub(crate) expanded_snapshot: HashSet<PathBuf>,
    /// True while a debounced content scan is in flight — the section
    /// renders its "scanning…" row instead of stale or empty hits.
    pub(crate) scanning: bool,
    /// The content-scan results, cleared on every query change and
    /// replaced when the debounced wake lands (generation-guarded).
    pub(crate) hits: Vec<ContentHit>,
}

impl SlateApp {
    /// Issue #126: the context menu's Search entry — open the filter
    /// input scoped to `dir` (design §5.4, decision #5). The context
    /// menu closes, any open inline input is cancelled (issue #66: it
    /// targets the old paths), and a fresh filter input takes focus at
    /// the top of the tree. Re-entering with a search already open
    /// keeps the original expansion snapshot — the live `expanded`
    /// holds the previous filter's auto-expansions, which must not
    /// leak into the restored state.
    pub(crate) fn open_search_in(
        &mut self,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_context_menu(cx);
        self.cancel_inline_input(cx);
        let expanded_snapshot = match &self.explorer_search {
            Some(existing) => existing.expanded_snapshot.clone(),
            None => self.expanded.clone(),
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(SEARCH_FILTER_PLACEHOLDER));
        self.subscribe_search_input(&input, window, cx);
        // Focus mirrors the inline new-file input's pattern (issue
        // #66): the state's focus handle is live before the row
        // renders, and the notify below puts the row on screen.
        input.update(cx, |state, state_cx| state.focus(window, state_cx));
        // A previous search's pending scan wake is superseded: drop
        // the task and bump the generation so a late wake never
        // paints hits into the new session.
        self.search_scan_generation += 1;
        self.search_scan_task = None;
        self.explorer_search = Some(ExplorerSearchState {
            scope: dir,
            input,
            query: String::new(),
            expanded_snapshot,
            scanning: false,
            hits: Vec::new(),
        });
        cx.notify();
    }

    /// Issue #126: the filter input's subscriptions — the same
    /// emitter-identity guard [`Self::subscribe_inline_input`] uses:
    /// reopening the search (or closing it) drops the previous entity,
    /// and its late events must not touch the fresh session. `Change`
    /// re-prunes the tree and restarts the debounced content scan;
    /// Enter closes the search like Escape. Blur deliberately keeps
    /// the filter open — clicking a hit row moves focus out of the
    /// input without dismissing the search (the hit's `on_click`
    /// fires on the bubble before any blur could close it).
    fn subscribe_search_input(
        &mut self,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe_in(
            input,
            window,
            |this, emitter, ev: &InputEvent, _window, cx| {
                let is_current = this
                    .explorer_search
                    .as_ref()
                    .is_some_and(|search| search.input == *emitter);
                if !is_current {
                    return;
                }
                match ev {
                    InputEvent::Change => this.on_search_changed(cx),
                    InputEvent::PressEnter { .. } => this.close_search(cx),
                    InputEvent::Focus | InputEvent::Blur => {}
                }
            },
        )
        .detach();
    }

    /// Issue #126: one keystroke in the filter — mirror the text,
    /// clear the stale hits, prune the displayed subtree in place
    /// (folders containing name matches auto-expand over the search's
    /// expansion snapshot), and restart the debounced content scan.
    fn on_search_changed(&mut self, cx: &mut Context<Self>) {
        if self.explorer_search.is_none() {
            return;
        }
        {
            let search = self.explorer_search.as_mut().expect("checked above");
            search.query = search.input.read(cx).value().to_string();
            search.hits.clear();
            // The scope node may be missing (a stale workspace switch
            // that `set_workspace_root` should have cleared) — the
            // prune then simply renders nothing.
            if let Some(node) = self
                .tree
                .as_ref()
                .and_then(|tree| explorer_search::find_dir_node(tree, &search.scope))
            {
                let query = search.query.clone();
                let pruned = explorer_search::filter_dir(node, &query);
                // Auto-expand rule: every folder the pruned tree keeps
                // opens over the pre-search snapshot — the snapshot's
                // user chevrons stay, and the exit restores them.
                // An empty query keeps the full tree, where the rule
                // would open every folder: clearing the filter instead
                // restores the snapshot verbatim (issue #126: clearing
                // the query restores the original expansion state).
                let mut expanded = search.expanded_snapshot.clone();
                if !query.trim().is_empty() {
                    explorer_search::collect_dir_paths(&pruned, &mut expanded);
                }
                self.expanded = expanded;
            }
        }
        self.start_search_scan(cx);
        cx.notify();
    }

    /// Issue #126: (re)start the debounced content scan for the live
    /// query. An empty query cancels the pending wake and clears the
    /// in-flight flag — the section shows no hits until the user
    /// types. The wake runs [`explorer_search::scan_content`] on the
    /// background executor (plain file IO — no GPUI state) and applies
    /// its hits only while [`Self::search_scan_generation`] still
    /// matches, so a superseded query, a closed search, or a switched
    /// workspace never paints stale results.
    fn start_search_scan(&mut self, cx: &mut Context<Self>) {
        self.search_scan_generation += 1;
        let generation = self.search_scan_generation;
        let Some(search) = self.explorer_search.as_mut() else {
            self.search_scan_task = None;
            return;
        };
        let query = search.query.trim().to_string();
        let scope = search.scope.clone();
        search.scanning = !query.is_empty();
        if query.is_empty() {
            search.hits.clear();
            self.search_scan_task = None;
            return;
        }
        // Assigning the task drops (and thereby cancels) the previous
        // one — the `toast_task` pattern (issue #114); the generation
        // guard below covers the wake that already landed.
        self.search_scan_task = Some(cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(SEARCH_SCAN_DEBOUNCE).await;
            // This closure resumes on the UI executor, so the blocking
            // file IO is offloaded to the background thread pool —
            // the highlighter parse's pattern (issue #72).
            let hits = cx
                .background_executor()
                .spawn(async move { explorer_search::scan_content(&scope, &query) })
                .await;
            cx.update(|cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.search_scan_generation != generation {
                        return;
                    }
                    if let Some(search) = this.explorer_search.as_mut() {
                        search.hits = hits;
                        search.scanning = false;
                    }
                    cx.notify();
                });
            });
        }));
    }

    /// Issue #126: close the search — Enter on the filter, Escape
    /// (via `on_cancel_menu`), or a workspace switch. The filter row
    /// and the matches section disappear with the state, the pending
    /// scan wake is dropped, and the pre-search expansion snapshot is
    /// restored over the auto-expansions.
    pub(crate) fn close_search(&mut self, cx: &mut Context<Self>) {
        let Some(search) = self.explorer_search.take() else {
            return;
        };
        self.expanded = search.expanded_snapshot;
        self.search_scan_generation += 1;
        self.search_scan_task = None;
        cx.notify();
    }

    /// Issue #126: a "matches in files" hit was clicked — open the
    /// file (through the usual dirty check) and queue its line for the
    /// caret move. The queue survives the dirty-close dialog and is
    /// consumed in `render` only once that exact document is current
    /// (the [`Self::pending_fragment`] pattern, issue #64). Full
    /// Rendered hides the editor caret, so a hit there switches to
    /// Split Edit first. The search itself stays open — the user may
    /// click another hit.
    fn open_search_hit(
        &mut self,
        path: PathBuf,
        line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_line = Some((path.clone(), line));
        if matches!(self.mode, ViewMode::FullRendered) {
            self.set_mode(ViewMode::SplitEdit, window, cx);
        }
        self.request_open_file(path, window, cx);
    }

    /// Issue #126: the search mode's tree rows — the filter input on
    /// top, the pruned subtree in place of the live tree, and the
    /// "matches in files" section below (design §5.4, decision #5).
    /// [`SlateApp::tree_scroll`] delegates here while a search is
    /// open; a missing tree or scope node leaves just the filter row.
    pub(crate) fn search_rows(&self, tint: u32, dirty: bool) -> Vec<AnyElement> {
        let mut rows = vec![self.search_filter_row()];
        let (Some(tree), Some(search)) = (&self.tree, &self.explorer_search) else {
            return rows;
        };
        let Some(node) = explorer_search::find_dir_node(tree, &search.scope) else {
            return rows;
        };
        let pruned = explorer_search::filter_dir(node, &search.query);
        rows.extend(self.search_tree_rows(&pruned, 0, tint, dirty));
        rows.push(self.search_matches_section(Some(&pruned)));
        rows
    }

    /// Issue #126: the filter input row — a single-line [`Input`] at
    /// the top of the tree, indented like the tree's own rows. The
    /// state and its subscriptions live in [`Self::open_search_in`];
    /// this only renders it.
    pub(crate) fn search_filter_row(&self) -> AnyElement {
        let Some(search) = self.explorer_search.as_ref() else {
            return div().id("explorer-search-none").into_any_element();
        };
        div()
            .id("explorer-search-input-row")
            .debug_selector(|| "explorer-search-input-row".to_string())
            .flex()
            .flex_row()
            .items_center()
            .py(px(2.))
            .pl(px(ROW_PAD_LEFT))
            .pr(px(ROW_PAD_LEFT))
            .child(Input::new(&search.input))
            .into_any_element()
    }

    /// Issue #126: the "matches in files" section below the pruned
    /// tree — the content-scan results with their truncated context
    /// lines (design §5.4, decision #5). `pruned` is the tree the
    /// filter currently keeps: when it holds no rows and the scan
    /// found no hits, the section says so explicitly. While a scan is
    /// in flight it renders the loading row instead of stale hits.
    pub(crate) fn search_matches_section(&self, pruned: Option<&DirNode>) -> AnyElement {
        let Some(search) = self.explorer_search.as_ref() else {
            return div().id("explorer-search-section-none").into_any_element();
        };
        // An empty query scans nothing: no section at all — the tree
        // shows the unfiltered contents.
        if search.query.trim().is_empty() {
            return div()
                .id("explorer-search-section-idle")
                .debug_selector(|| "explorer-search-section-idle".to_string())
                .into_any_element();
        }
        let c = self.theme_colors;
        let tree_kept = match pruned {
            Some(node) => !node.files.is_empty() || !node.subdirs.is_empty(),
            None => false,
        };
        let header = div()
            .id("search-matches-header")
            .debug_selector(|| "search-matches-header".to_string())
            .flex()
            .flex_row()
            .items_center()
            .py(px(3.))
            .pl(px(ROW_PAD_LEFT))
            .pr(px(ROW_PAD_LEFT))
            .text_color(rgb(c.muted))
            .child("matches in files")
            .into_any_element();
        let mut rows: Vec<AnyElement> = Vec::new();
        if search.scanning {
            rows.push(
                div()
                    .id("search-scan-loading")
                    .debug_selector(|| "search-scan-loading".to_string())
                    .py(px(3.))
                    .pl(px(ROW_PAD_LEFT + INDENT_STEP))
                    .text_color(rgb(c.muted))
                    .child("scanning…")
                    .into_any_element(),
            );
        } else if search.hits.is_empty() && !tree_kept {
            // Nothing in the tree matched the name, and the scan found
            // nothing in the contents — say so rather than show a bare
            // header.
            rows.push(
                div()
                    .id("search-no-matches")
                    .debug_selector(|| "search-no-matches".to_string())
                    .py(px(3.))
                    .pl(px(ROW_PAD_LEFT + INDENT_STEP))
                    .text_color(rgb(c.muted))
                    .child("no matches")
                    .into_any_element(),
            );
        } else if search.hits.is_empty() {
            // Name matches exist in the tree but no content hit — the
            // tree already shows them; the section stays header-less.
            return div()
                .id("explorer-search-section-nameonly")
                .into_any_element();
        } else {
            for (idx, hit) in search.hits.iter().enumerate() {
                rows.push(self.search_hit_row(idx, hit));
            }
        }
        div()
            .id("explorer-search-section")
            .debug_selector(|| "explorer-search-section".to_string())
            .flex()
            .flex_col()
            .mt(px(4.))
            .pt(px(4.))
            .border_t_1()
            .border_color(rgb(c.hairline))
            .child(header)
            .children(rows)
            .into_any_element()
    }

    /// Issue #126: one "matches in files" row — `file.md:LINE` in the
    /// accent color plus the truncated context line in muted (the
    /// mockup's hit-row shape). Clicking opens the file and moves the
    /// caret to the line through [`Self::open_search_hit`].
    fn search_hit_row(&self, idx: usize, hit: &ContentHit) -> AnyElement {
        let c = self.theme_colors;
        let entity = self.entity.clone();
        let hit_path = hit.path.clone();
        let hit_line = hit.line;
        let label = hit
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| hit.path.to_string_lossy().into_owned());
        div()
            .id(format!("search-hit-{idx}"))
            .debug_selector(move || format!("search-hit-{idx}"))
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .py(px(3.))
            .pl(px(ROW_PAD_LEFT + INDENT_STEP))
            .pr(px(ROW_PAD_LEFT))
            .rounded_sm()
            .cursor_pointer()
            .hover(|style| style.bg(rgb(c.hover_wash)))
            .child(
                div()
                    .text_color(rgb(c.accent))
                    .child(format!("{label}:{hit_line}")),
            )
            .child(
                div()
                    .flex_1()
                    .text_color(rgb(c.muted))
                    .child(hit.context.clone()),
            )
            .on_click(move |_, window, cx| {
                entity.update(cx, |this, cx| {
                    this.open_search_hit(hit_path.clone(), hit_line, window, cx)
                });
            })
            .into_any_element()
    }

    /// Issue #126: the pruned subtree's rows — [`Self::tree_rows`]
    /// mirrored for search mode: a kept subdirectory renders its
    /// children only while its chevron is in [`Self::expanded`] —
    /// with a query, the auto-expand union from
    /// [`Self::on_search_changed`]; with an empty query, the restored
    /// pre-search snapshot — the inline-input rows stay out (search
    /// mode cancelled them on open), and the folder/file rows are
    /// reused verbatim so clicks, right-click menus, and drag
    /// behaviour are identical to the live tree.
    pub(crate) fn search_tree_rows(
        &self,
        node: &DirNode,
        depth: usize,
        tint: u32,
        dirty: bool,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        for sub in &node.subdirs {
            rows.push(self.folder_row(sub, depth));
            // The live tree's rule: a folder's children render only
            // while its chevron is open. With a query, every kept
            // folder is in the auto-expand union, so this is the same
            // set; with an empty query it is the restored snapshot —
            // clearing the filter must not flatten the tree.
            if self.expanded.contains(&sub.path) {
                rows.extend(self.search_tree_rows(sub, depth + 1, tint, dirty));
            }
        }
        let open_path = self.document.as_ref().map(|d| d.path.clone());
        for file in &node.files {
            let is_open = open_path.as_ref() == Some(file);
            rows.push(self.file_row(file, depth, is_open, is_open && dirty, tint));
        }
        rows
    }
}
