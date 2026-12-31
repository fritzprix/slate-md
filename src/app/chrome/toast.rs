//! The shared bottom-right toast system (issues #114, #115, #116, #125):
//! constants, [`ToastMark`]/[`ToastAction`]/[`ToastNotice`], and the
//! `SlateApp` toast methods. Moved verbatim from the `chrome` module
//! root (issue #227, move-only split).

use super::*;
// ----- shared bottom-right toast (issues #114, #125) ---------------------
//
// One reusable transient notice for the whole shell: `show_toast` sets
// the message and arms an auto-dismiss timer; `toast_notice` renders it
// as a small themed panel pinned bottom-right, painted above every
// other child. Issues #115/#116 (drag-and-drop feedback) reuse the same
// state and renderer through `show_toast`. Issue #125 extends the same
// state with an optional `Undo` action (`show_undo_toast`): the delete
// flow's 5s dark toast per design §5.3 — one toast system, two styles.

/// How long a plain toast stays on screen before its auto-dismiss timer
/// clears it. A replacement toast restarts the window.
pub(crate) const TOAST_DISMISS: Duration = Duration::from_secs(3);

/// Issue #125: how long the delete-undo toast stays on screen (design
/// §5.3, decision #4) — the longer 5s window is the undo affordance;
/// past it the in-app buffer clears and the OS trash is the only
/// recovery path.
pub(crate) const TOAST_UNDO_DISMISS: Duration = Duration::from_secs(5);

/// The toast copy for clicking a non-Markdown file row (issue #114):
/// the editor opens Markdown only, so the click explains instead.
pub(crate) const TOAST_NOT_MARKDOWN: &str = "Markdown-only editor";

/// Issue #123: the toast for committing an inline rename onto a name
/// a sibling already holds — the input stays open for correction (the
/// design §5.1 adopted default; no overwrite, no auto-rename).
pub(crate) const TOAST_NAME_EXISTS: &str = "name already exists";

/// Issue #125: the delete-undo toast's dark palette, lifted verbatim
/// from the chosen mockup `ctx-delete-option-c.html` (`.toast` /
/// `.toast .undo`): `#1f2937` fill, white text, `#93c5fd` Undo link.
/// These stay literal constants like [`DIRTY_AMBER`]/[`BACKDROP`] —
/// the undo toast is not one of the 13 themed chrome keys (design §6).
pub(crate) const TOAST_UNDO_BG: u32 = 0x1f2937;
pub(crate) const TOAST_UNDO_FG: u32 = 0xffffff;
pub(crate) const TOAST_UNDO_LINK: u32 = 0x93c5fd;

/// Issue #135: the PDF export toasts' status-mark colors — the
/// mockup `pdf-export-option-c.html` `.ok{color:#34d399}` success
/// green and the error red. Literal constants like the undo palette
/// above: the toast marks are not one of the 13 themed chrome keys
/// (design §6).
pub(crate) const TOAST_OK_GREEN: u32 = 0x34d399;
pub(crate) const TOAST_ERR_RED: u32 = 0xf87171;

/// Issue #135: the optional status mark that prefixes a toast message
/// — the mockup's colored `✓`/`!` glyph. The glyph renders as its own
/// child so the message stays verbatim for the [`ToastNotice`] Deref
/// assertions (issues #114–#123 tests).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToastMark {
    Success,
    Error,
}

impl ToastMark {
    pub(crate) fn glyph(self) -> &'static str {
        match self {
            Self::Success => "\u{2713}",
            Self::Error => "!",
        }
    }
    pub(crate) fn color(self) -> u32 {
        match self {
            Self::Success => TOAST_OK_GREEN,
            Self::Error => TOAST_ERR_RED,
        }
    }
}

/// Issue #125: the optional action link of the shared toast. Issue
/// #135 extends it with the PDF export's `Show in folder` reveal and
/// the persistent error toast's `Dismiss`; the enum keeps the door
/// open without re-shaping the toast state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ToastAction {
    /// Restore the last trashed file from the in-app buffer
    /// (design §5.3, decision #4).
    Undo,
    /// Issue #135: reveal an exported file in the OS file manager
    /// (the mockup's `Show in folder` link), then dismiss the toast.
    ShowInFolder(std::path::PathBuf),
    /// Issue #135: dismiss the notice by hand — the persistent error
    /// toast's only exit.
    Dismiss,
}

/// Issue #125: the shared toast's content — the message plus the
/// optional action. `action: None` is the plain notice (themed colors,
/// [`TOAST_DISMISS`]); `Some(Undo)` is the dark delete-undo toast
/// (mockup `ctx-delete-option-c.html`, [`TOAST_UNDO_DISMISS`]).
#[derive(Clone)]
pub(crate) struct ToastNotice {
    pub message: String,
    pub action: Option<ToastAction>,
    /// Issue #135: the optional colored status mark; `None` keeps the
    /// pre-#135 look (plain notice or the undo toast).
    pub mark: Option<ToastMark>,
}

/// Issue #125: the toast derefs to its visible message. The toast
/// state grew an optional action, and this keeps every existing
/// `toast.as_deref()` assertion (issues #114–#123 tests) and copy
/// comparison working against the message verbatim.
impl std::ops::Deref for ToastNotice {
    type Target = str;
    fn deref(&self) -> &str {
        &self.message
    }
}

impl SlateApp {
    /// Issue #114: show the shared toast with `message` bottom-right,
    /// auto-dismissed after [`TOAST_DISMISS`]. Calling this while a
    /// toast is visible replaces the message and restarts the window —
    /// assigning the new task drops (and thereby cancels) the previous
    /// wake, the same one-pending-task pattern `PreviewView::stamp_edit`
    /// uses for the preview debounce (issue #71). Issue #125: a plain
    /// toast also drops an unreachable undo buffer — the replaced undo
    /// toast's restore window is gone, and the OS trash is the only
    /// recovery path (decisions #4/#6).
    pub(crate) fn show_toast(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.delete_undo = None;
        self.set_toast(
            ToastNotice {
                message: message.into(),
                action: None,
                mark: None,
            },
            Some(TOAST_DISMISS),
            cx,
        );
    }

    /// Issue #125: show the delete-undo toast (design §5.3, decision
    /// #4) — dark styled with a clickable `Undo` action and the longer
    /// [`TOAST_UNDO_DISMISS`] window. `undo` becomes the in-app restore
    /// buffer ([`Self::delete_undo`]) until the action consumes it, the
    /// timer expires, or a replacement toast drops it.
    pub(crate) fn show_undo_toast(
        &mut self,
        message: impl Into<String>,
        undo: DeleteUndo,
        cx: &mut Context<Self>,
    ) {
        self.delete_undo = Some(undo);
        self.set_toast(
            ToastNotice {
                message: message.into(),
                action: Some(ToastAction::Undo),
                mark: None,
            },
            Some(TOAST_UNDO_DISMISS),
            cx,
        );
    }

    /// Issue #135: the PDF export success toast (mockup
    /// `pdf-export-option-c.html`): the dark pill with the green `✓`
    /// mark, the `Exported <name> (<N> pages)` message, a
    /// `Show in folder` reveal action, and the 5s
    /// [`TOAST_UNDO_DISMISS`] window.
    pub(crate) fn show_pdf_exported_toast(
        &mut self,
        path: &std::path::Path,
        pages: usize,
        cx: &mut Context<Self>,
    ) {
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let plural = if pages == 1 { "page" } else { "pages" };
        self.delete_undo = None;
        self.set_toast(
            ToastNotice {
                message: format!("Exported {file_name} ({pages} {plural})"),
                action: Some(ToastAction::ShowInFolder(path.to_path_buf())),
                mark: Some(ToastMark::Success),
            },
            Some(TOAST_UNDO_DISMISS),
            cx,
        );
    }

    /// Issue #135: the PDF export failure toast — the dark pill with
    /// the red `!` mark and a `Dismiss` action. It stays until
    /// dismissed: an export failure deserves more than a 3s glance,
    /// and the reason may name a diagram the user wants to fix.
    pub(crate) fn show_pdf_error_toast(&mut self, reason: &str, cx: &mut Context<Self>) {
        self.delete_undo = None;
        self.set_toast(
            ToastNotice {
                message: format!("PDF export failed: {reason}"),
                action: Some(ToastAction::Dismiss),
                mark: Some(ToastMark::Error),
            },
            None,
            cx,
        );
    }

    /// Issue #135: clear the toast and its pending dismiss wake right
    /// away — the `Show in folder` and `Dismiss` actions end here.
    pub(crate) fn dismiss_toast(&mut self, cx: &mut Context<Self>) {
        self.toast = None;
        self.toast_task = None;
        self.delete_undo = None;
        cx.notify();
    }

    /// The shared toast engine behind [`Self::show_toast`] and
    /// [`Self::show_undo_toast`]: install `notice`, arm the dismiss
    /// wake, and notify. The wake clears the toast *and* the undo
    /// buffer — expiry ends the restore window (issue #125).
    fn set_toast(
        &mut self,
        notice: ToastNotice,
        dismiss: Option<Duration>,
        cx: &mut Context<Self>,
    ) {
        self.toast = Some(notice);
        // Issue #135: `None` installs a persistent toast — no wake is
        // armed, so only the `Dismiss` action (or a replacement) ends
        // it. The wake clears the toast *and* the undo buffer —
        // expiry ends the restore window (issue #125).
        self.toast_task = dismiss.map(|dismiss| {
            cx.spawn(async move |weak, cx| {
                cx.background_executor().timer(dismiss).await;
                cx.update(|cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.toast = None;
                        this.delete_undo = None;
                        cx.notify();
                    });
                });
            })
        });
        cx.notify();
    }

    /// The toast overlay: a small themed panel pinned bottom-right
    /// (16px margins), styled from [`ThemeColors`] like the rest of the
    /// chrome. The plain variant deliberately has no click handler and
    /// no `occlude` — the notice informs; it must not swallow clicks
    /// meant for the content under it. Issue #125's undo variant adds
    /// the dark mockup palette and one clickable `Undo` link (the only
    /// click target); the panel itself still swallows nothing else.
    pub(crate) fn toast_notice(&self) -> AnyElement {
        let c = self.theme_colors;
        let message = self
            .toast
            .as_ref()
            .map(|notice| notice.message.clone())
            .unwrap_or_default();
        // Issue #135: a mark or any action renders the dark pill
        // (the undo toast's look); `mark: None, action: None` keeps
        // the plain themed notice.
        let mark = self.toast.as_ref().and_then(|notice| notice.mark);
        let action = self.toast.as_ref().and_then(|notice| notice.action.clone());
        let dark = mark.is_some() || action.is_some();
        let mut panel = div()
            .id("toast-notice")
            .debug_selector(|| "toast-notice".to_string())
            .absolute()
            .bottom(px(16.))
            .right(px(16.))
            .max_w(px(420.))
            .px_3()
            .py_2()
            .rounded_sm()
            .text_sm();
        if dark {
            // Issue #125: the dark delete-undo toast (mockup
            // `ctx-delete-option-c.html` `.toast`) — `#1f2937` fill,
            // white text, no border; the message and the `Undo` link
            // sit in one centered row with the mockup's gap. Issue
            // #135: the same pill carries the PDF export toasts'
            // colored status mark and their action links.
            panel = panel
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .bg(rgb(TOAST_UNDO_BG))
                .text_color(rgb(TOAST_UNDO_FG));
            if let Some(mark) = mark {
                panel = panel.child(div().text_color(rgb(mark.color())).child(mark.glyph()));
            }
            panel = panel.child(message);
            if let Some(action) = action {
                let (label, probe_id) = match action {
                    ToastAction::Undo => ("Undo", "toast-undo"),
                    ToastAction::ShowInFolder(_) => ("Show in folder", "toast-show-in-folder"),
                    ToastAction::Dismiss => ("Dismiss", "toast-dismiss"),
                };
                let link_entity = self.entity.clone();
                let probe_id = probe_id.to_string();
                let probe_id_selector = probe_id.clone();
                panel = panel.child(
                    div()
                        .id(probe_id)
                        .debug_selector(move || probe_id_selector.clone())
                        .text_color(rgb(TOAST_UNDO_LINK))
                        .font_weight(FontWeight::SEMIBOLD)
                        .cursor_pointer()
                        .child(label)
                        .on_click(move |_, window, cx| {
                            let _ = link_entity.update(cx, |this, cx| match action.clone() {
                                ToastAction::Undo => this.undo_delete(window, cx),
                                ToastAction::ShowInFolder(path) => {
                                    this.reveal_in_file_manager(&path);
                                    this.dismiss_toast(cx);
                                }
                                ToastAction::Dismiss => this.dismiss_toast(cx),
                            });
                        }),
                );
            }
        } else {
            panel = panel
                .border_1()
                .border_color(rgb(c.hairline))
                .bg(rgb(c.surface))
                .text_color(rgb(c.ink))
                .child(message);
        }
        panel.into_any_element()
    }
}
