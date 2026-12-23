use gpui::{
    div, px, rgb, AnyElement,
    InteractiveElement, IntoElement, ParentElement, Styled, Window,
};
use gpui_component::input::Editor;
use super::*;

/// Inline block-edit hint line (issue #10 acceptance copy, verbatim).
/// Issue #50: the apply-shortcut notation follows the platform.
/// Note the tension with the acceptance criteria: the hint says
/// "Esc cancel", while the criteria list "Blur / Escape / Ctrl-Cmd+Enter
/// splices source back" — Escape therefore commits the splice and
/// leaves edit mode ("cancel" names leaving the editor).
#[cfg(target_os = "macos")]
pub(crate) const BLOCK_EDIT_HINT: &str = "Esc cancel · ⌘↵ apply";
#[cfg(not(target_os = "macos"))]
pub(crate) const BLOCK_EDIT_HINT: &str = "Esc cancel · Ctrl+↵ apply";

impl SlateApp {
    /// Pencil click on a rendered block: replace only that block with
    /// the in-place raw editor, loaded with the block's source text and
    /// focused (issue #10 acceptance).
    pub(crate) fn start_block_edit(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        // Re-entry guard (issue #3): clicking the block already under
        // edit is a no-op; switching to another block first commits the
        // open edit, so it is spliced into the buffer instead of being
        // dropped when the inline editor reloads.
        if self.editing_block == Some(i) {
            return;
        }
        self.commit_block_edit(window, cx);
        let source = self.editor_text(cx);
        // Issue #71: the parse cache lives in the preview view.
        let blocks = self.preview_view.update(cx, |pv, cx| pv.preview_blocks(cx));
        let Some(block) = blocks.get(i) else {
            return;
        };
        let range = rendered::content_range(&source, block.range().clone());
        let Some(text) = source.get(range).map(str::to_string) else {
            return;
        };
        // `set_value` clears the editor's undo history and emits no
        // change event: opening the editor never dirties anything by
        // itself — only the commit splice does.
        self.block_editor.update(cx, |state, state_cx| {
            state.set_value(text, window, state_cx);
            state.focus(window, state_cx);
        });
        self.editing_block = Some(i);
        self.hovered_block = None;
        cx.notify();
    }

    /// Splice the inline-edited block back into the source at its byte
    /// range and leave edit mode (blur / Escape / Ctrl-Cmd+Enter).
    /// `replace_all` records the whole replacement as one atomic undo
    /// step — the clean undo boundary of the acceptance criteria — and
    /// every byte outside the block range (including the blank-line
    /// separators) is preserved verbatim. Idempotent: a no-op when no
    /// block edit is open.
    pub(crate) fn commit_block_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.editing_block.take() else {
            return;
        };
        self.hovered_block = None;
        let source = self.editor_text(cx);
        let blocks = markdown::parse(&source);
        if let Some(block) = blocks.get(i) {
            let edited = self.block_editor.read(cx).value().to_string();
            let range = rendered::content_range(&source, block.range().clone());
            let new_text = rendered::splice(&source, range, &edited);
            if new_text != source {
                self.editor_state.update(cx, |state, state_cx| {
                    state.replace_all(new_text, window, state_cx);
                });
                // Issue #71: the splice changes the buffer — refresh the
                // preview immediately. `parse_now` overrides the debounce
                // window the observer's stamp just opened for the
                // `replace_all` events, and the notify wakes the cached
                // preview view.
                self.preview_view.update(cx, |pv, cx| {
                    pv.parse_now = true;
                    cx.notify();
                });
            }
        }
        cx.notify();
    }

    // ----- derived state ----------------------------------------------------

    pub(crate) fn editor_text(&self, cx: &App) -> String {
        self.editor_state.read(cx).value().to_string()
    }

    pub(crate) fn is_dirty(&self, cx: &App) -> bool {
        match &self.document {
            // Issue #71: hand the editor's rope straight to the dirty
            // check — comparing ropes materializes no buffer `String`,
            // and this runs on every render and dirty-dot refresh.
            Some(document) => document.is_dirty(self.editor_state.read(cx).text()),
            None => false,
        }
    }

    // ----- rendering ----------------------------------------------------------

    /// The inline raw editor replacing one block (issue #10): dashed
    /// accent border, monospace source (the code-editor mode renders
    /// monospace by default), and the acceptance hint line. Blur /
    /// Escape / Ctrl-Cmd+Enter commit the splice back into the source.
    pub(crate) fn inline_block_editor(&self) -> AnyElement {
        let c = self.theme_colors;
        div()
            .id("inline-block-edit")
            .flex()
            .flex_col()
            .gap_1()
            .my_2()
            .p_2()
            .rounded_sm()
            .border_1()
            .border_dashed()
            .border_color(rgb(c.accent))
            .bg(rgb(c.surface))
            .child(
                div().min_h(px(48.)).child(
                    Editor::new(&self.block_editor).gutter_style(self.editor_gutter.clone()),
                ),
            )
            .child(
                div()
                    .id("inline-block-hint")
                    .text_size(px(11.))
                    .text_color(rgb(c.muted))
                    .child(BLOCK_EDIT_HINT),
            )
            .into_any_element()
    }

}
