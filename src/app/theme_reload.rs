//! Issue #150 theme hot-reload wiring: watch start/drain/apply and the
//! builtin fallback (split out of `src/app.rs`).

use super::*;
use crate::theme_watch::{WatchDecision, WatchEventKind};

impl SlateApp {
    // ----- Issue #150: theme hot-reload wiring (design §3) --------------

    /// Issue #150 (design §3): start the themes-directory watcher and
    /// arm the debounced pump task. Best-effort like every config-dir
    /// feature: an unresolvable or unwatchable directory leaves the app
    /// on the manual `Rescan` path unchanged. The pump samples the
    /// channel every [`WATCH_DEBOUNCE`](theme_watch::WATCH_DEBOUNCE),
    /// so an external editor's save burst coalesces into one processing
    /// pass; each pass reads the files' *current* bytes, which makes a
    /// mid-burst pass harmless (the `PreviewView::stamp_edit`
    /// rationale, issue #71). The task rides `spawn_in` so every pass
    /// holds the `Window` the customizer's input resync needs.
    pub(super) fn start_theme_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dir) = crate::theme_manage::themes_dir() else {
            return;
        };
        let _ = std::fs::create_dir_all(&dir);
        // The OS watch is best-effort; the channel and the pump always
        // start, so the decision matrix never depends on the kernel
        // watch being available (and the test seam stays deterministic
        // even when a long test run exhausts the per-user inotify
        // instance cap).
        let (watcher, tx, rx) = theme_watch::start(&dir);
        self.theme_watch = watcher;
        self.theme_watch_tx = Some(tx);
        self.theme_watch_rx = Some(rx);
        self.theme_watch_task = Some(cx.spawn_in(window, async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(theme_watch::WATCH_DEBOUNCE)
                    .await;
                let _ = cx.update(|window, app_cx| {
                    let _ = weak.update(app_cx, |this, app_cx| {
                        this.drain_theme_watch(window, app_cx);
                    });
                });
            }
        }));
    }

    /// Issue #150 test seam (the `inject_github_transport` pattern,
    /// #149): push a watcher event without waiting for the OS watcher —
    /// headless tests drive the decision matrix deterministically.
    #[cfg(test)]
    pub(crate) fn inject_theme_watch_event(&mut self, event: WatchEvent) {
        let Some(tx) = &self.theme_watch_tx else {
            return;
        };
        if let Ok(tx) = tx.lock() {
            let _ = tx.send(event);
        }
    }

    /// Issue #150: one pump pass — drain the watcher channel and run
    /// every queued event through [`Self::process_theme_watch_event`].
    fn drain_theme_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let events: Vec<WatchEvent> = match self.theme_watch_rx.as_ref() {
            Some(rx) => rx.try_iter().collect(),
            None => return,
        };
        for event in &events {
            self.process_theme_watch_event(event, window, cx);
        }
    }

    /// Issue #150 (design §3): one event through the pure
    /// [`theme_watch::decide`] matrix over the live app state, then the
    /// decided action.
    fn process_theme_watch_event(
        &mut self,
        event: &WatchEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dir) = crate::theme_manage::themes_dir() else {
            return;
        };
        let Some(id) = theme_watch::theme_id_from_path(&event.path) else {
            return;
        };
        let customizer_view =
            self.theme_customizer
                .as_ref()
                .map(|state| theme_watch::CustomizerWatchView {
                    theme_id: state.theme_id.clone(),
                    dirty: state.dirty,
                });
        let file_bytes = match event.kind {
            WatchEventKind::Changed => std::fs::read(&event.path).ok(),
            WatchEventKind::Removed => None,
        };
        let last_saved_hash = self
            .theme_customizer
            .as_ref()
            .and_then(|state| state.last_saved_hash);
        let active_id = crate::theme::active_user_theme().map(|theme| theme.id);
        let decision = theme_watch::decide(
            event,
            &dir,
            active_id.as_deref(),
            customizer_view.as_ref(),
            file_bytes.as_deref(),
            last_saved_hash,
        );
        match decision {
            WatchDecision::Ignore => {}
            WatchDecision::RescanAndApplyActive => self.watch_rescan_and_apply(&dir, &id, cx),
            WatchDecision::FallbackBuiltin => self.watch_fallback_builtin(&dir, cx),
            WatchDecision::ReloadCustomizer => self.reload_from_disk(window, cx),
            WatchDecision::Conflict => self.watch_raise_conflict(&event.path, cx),
        }
    }

    /// Issue #150 / REQ-005: refresh the open list surfaces, and when
    /// the changed file serves the active slot, swap in the new content
    /// — or keep the last valid theme applied and toast the parser's
    /// field/line details (an invalid external edit never blanks the
    /// UI). The 200 ms pump lands the repaint well inside the 1-second
    /// acceptance window.
    fn watch_rescan_and_apply(&mut self, dir: &Path, id: &str, cx: &mut Context<Self>) {
        if self.theme_menu.is_some() {
            self.rescan_themes(cx);
        }
        if self.settings_open {
            let out = crate::theme_manage::rescan(dir);
            self.settings_themes = out.themes;
            self.settings_invalid = out.invalid;
        }
        let serves_active = crate::theme::active_user_theme().is_some_and(|theme| theme.id == id);
        if !serves_active {
            return;
        }
        let path = crate::theme_manage::theme_file_path(dir, id);
        match std::fs::read_to_string(&path) {
            Ok(text) => match crate::theme::Theme::from_toml(&text) {
                Ok(theme) => {
                    crate::theme::set_active_user_theme(Some(theme));
                    self.refresh_theme(cx);
                }
                Err(errors) => {
                    self.show_toast(
                        format!(
                            "theme {id:?} changed but did not validate — keeping the last valid version: {}",
                            errors.join("; ")
                        ),
                        cx,
                    );
                }
            },
            Err(err) => {
                self.show_toast(format!("theme {id:?} could not be reloaded: {err}"), cx);
            }
        }
    }

    /// Issue #150 / REQ-005: the active theme file was deleted — fall
    /// back to the built-in cleanly and explain why through the toast.
    fn watch_fallback_builtin(&mut self, dir: &Path, cx: &mut Context<Self>) {
        crate::theme::set_active_user_theme(None);
        self.refresh_theme(cx);
        if self.theme_menu.is_some() {
            self.rescan_themes(cx);
        }
        if self.settings_open {
            let out = crate::theme_manage::rescan(dir);
            self.settings_themes = out.themes;
            self.settings_invalid = out.invalid;
        }
        self.show_toast(
            "the active theme file was deleted — fell back to the built-in theme",
            cx,
        );
    }
}
