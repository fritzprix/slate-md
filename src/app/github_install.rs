//! Issue #149: the `Install from GitHub…` flow and the manual `Update`
//! action (REQ-007/REQ-008, design §4) — the UI layer over the pure
//! installer core (`src/theme_github.rs`, issue #145) and the theme
//! file manager (`src/theme_manage.rs`).
//!
//! The flow lives inside the Settings panel's `Theme Files & Import`
//! subsection (issue #172): the "Install from GitHub…" row opens an
//! inline input form (the explorer's issue-#66 input pattern), Enter
//! submits it, and discovery + fetch
//! run on the background executor behind the app's injectable
//! [`HttpTransport`] (production: `UreqTransport`; headless tests: a
//! scripted mock — the acceptance seam for 100% offline UI tests).
//! A single-candidate repository installs directly after validation
//! and offers immediate activation (the theme shows in the picker);
//! a multi-candidate repository presents the selection list before
//! any file is written.
//!
//! Network discipline (REQ-009): the transport is touched *only* by
//! an explicit submit / selection click / `Update` click — never on
//! startup, theme switch, or rescan. Every error lands as one
//! actionable message in the picker's message area (the issue-#91
//! item-9 channel), with the raw-URL workaround hint appended to
//! rate-limit errors (M4's deferred-risk mitigation).
//!
//! Form lifecycle: the form dies with Settings (`close_settings`
//! clears it), so a result that lands after Settings closed is
//! dropped — a later open starts a fresh fetch. Escape cancels the
//! form before Settings itself (`on_cancel_menu` order).

use super::*;
use crate::theme::{Source, Theme};
use crate::theme_github::{
    DiscoveredTheme, FetchedTheme, GitHubError, GitHubSpec, HttpTransport, discover, fetch_theme,
    parse_spec,
};
use crate::theme_manage::{self, ManageError, Updated};
use gpui::{
    AnyElement, Entity, InteractiveElement, IntoElement, ParentElement, Styled, Window, div, px,
    rgb,
};
use gpui_component::input::Input;

/// Issue #149: the placeholder of the install form's input — the three
/// accepted spec shapes (REQ-007).
const GITHUB_INSTALL_PLACEHOLDER: &str = "owner/repo, owner/repo@ref, or GitHub URL";

/// Issue #149: the open `Install from GitHub…` form — its input and
/// the current fetch phase.
pub(crate) struct GithubInstallState {
    /// The single-line spec input (issue #66's `InputState` pattern).
    pub(crate) input: Entity<InputState>,
    /// Where the flow stands: awaiting input, fetching, or showing
    /// the multi-theme selection list.
    pub(crate) phase: GithubInstallPhase,
}

/// Issue #149: the install form's phase.
pub(crate) enum GithubInstallPhase {
    /// The input form is shown; Enter submits.
    Form,
    /// Discovery + fetch are in flight on the background executor.
    Fetching,
    /// The repository holds several manifests — the selection list is
    /// shown; `fetching` marks the candidate whose fetch is in flight
    /// (`None` = idle).
    Selection {
        /// The discovered candidates (sorted by path).
        themes: Vec<DiscoveredTheme>,
        /// The in-flight candidate's index, when one is fetching.
        fetching: Option<usize>,
    },
}

/// Issue #149: the outcome of one background fetch — `Single` is ready
/// to install (`spec` is the candidate's fetch target the `[source]`
/// records); `Multiple` feeds the selection list.
pub(crate) enum GithubFetchOutcome {
    /// Exactly one candidate — fetched and validated.
    Single {
        /// The validated theme plus its original manifest text.
        fetched: FetchedTheme,
        /// The candidate's canonical fetch target (a `DirectFile`).
        spec: GitHubSpec,
    },
    /// Several candidates — the UI presents the selection list.
    Multiple(Vec<DiscoveredTheme>),
}

/// Issue #149: discover a spec's candidates and, when exactly one
/// exists, fetch and validate it (design §4's discovery order). Pure —
/// runs inside the background task; unit-reachable through the mock
/// transport in the headless tests.
pub(crate) fn fetch_github_candidate(
    transport: &dyn HttpTransport,
    spec: &GitHubSpec,
) -> Result<GithubFetchOutcome, GitHubError> {
    let found = discover(transport, spec)?;
    match found.as_slice() {
        [] => Err(GitHubError::NoThemesFound),
        [single] => {
            fetch_theme(transport, &single.spec).map(|fetched| GithubFetchOutcome::Single {
                fetched,
                spec: single.spec.clone(),
            })
        }
        many => Ok(GithubFetchOutcome::Multiple(many.to_vec())),
    }
}

/// Issue #149: the `[source]` provenance an install records for one
/// fetch target (REQ-008): `provider = "github"`, the `owner/repo`,
/// the resolved ref (absent for an unpinned `Repo` spec), and the
/// repository-relative manifest path.
pub(crate) fn source_from_spec(spec: &GitHubSpec) -> Source {
    let (owner, repo, git_ref, path) = match spec {
        GitHubSpec::DirectFile {
            owner,
            repo,
            git_ref,
            path,
        } => (
            owner.as_str(),
            repo.as_str(),
            Some(git_ref.as_str()),
            Some(path.as_str()),
        ),
        GitHubSpec::Repo {
            owner,
            repo,
            git_ref,
        } => (owner.as_str(), repo.as_str(), git_ref.as_deref(), None),
    };
    Source {
        provider: Some("github".to_string()),
        repo: Some(format!("{owner}/{repo}")),
        r#ref: git_ref.map(str::to_string),
        path: path.map(str::to_string),
    }
}

/// Issue #149: the user-facing message for a fetch error (REQ-010) —
/// the core's actionable text plus, for rate-limit errors, the raw-URL
/// workaround hint (M4's deferred-risk mitigation: a direct
/// `raw.githubusercontent.com` URL bypasses the Contents API entirely).
pub(crate) fn github_error_message(err: &GitHubError) -> String {
    let mut message = err.to_string();
    if matches!(err, GitHubError::RateLimited { .. }) {
        message.push_str(
            " — workaround: paste the theme's direct raw.githubusercontent.com URL \
             (it bypasses the API rate limit)",
        );
    }
    message
}

/// Issue #149: whether a theme carries a usable GitHub `[source]` —
/// the gate for the picker's manual `Update` button (REQ-008). A
/// hand-corrupted source fails [`crate::theme_manage::update_installed`]'s
/// own validation at click time; this gate only decides visibility.
pub(crate) fn theme_has_github_source(theme: &Theme) -> bool {
    theme.source.as_ref().is_some_and(|source| {
        source.provider.as_deref() == Some("github")
            && source.repo.as_deref().is_some_and(|repo| !repo.is_empty())
            && source.path.as_deref().is_some_and(|path| !path.is_empty())
    })
}

impl SlateApp {
    /// Issue #149: open the `Install from GitHub…` form inside Settings
    /// — a fresh single-line input takes focus (the explorer's
    /// issue-#66 pattern). A no-op when the form is already open.
    /// Issue #199: the form lives in the `Files & Import` tab, so
    /// opening it switches the overlay to that tab.
    pub(crate) fn open_github_install(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.github_install.is_some() {
            return;
        }
        self.settings_tab = settings_panel::SettingsTab::FilesImport;
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder(GITHUB_INSTALL_PLACEHOLDER));
        self.subscribe_github_install(&input, window, cx);
        // Focus mirrors the inline input block (issue #66): the state's
        // focus handle is live before the row renders, and the notify
        // below puts the row on screen.
        input.update(cx, |state, state_cx| state.focus(window, state_cx));
        self.github_install = Some(GithubInstallState {
            input,
            phase: GithubInstallPhase::Form,
        });
        cx.notify();
    }

    /// Issue #149: Escape / the form's `Cancel` — close the form.
    /// Returns whether a form was open (the `on_cancel_menu` order
    /// consumes the Escape). An in-flight fetch's result is dropped
    /// when it lands (the form is gone).
    pub(crate) fn cancel_github_install(&mut self, cx: &mut Context<Self>) -> bool {
        if self.github_install.take().is_none() {
            return false;
        }
        cx.notify();
        true
    }

    /// Issue #149: the form's Enter subscription — keyed on the input's
    /// emitter identity (the issue-#66 guard) so a superseded input's
    /// late events never touch the fresh form.
    fn subscribe_github_install(
        &mut self,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe_in(
            input,
            window,
            |this, emitter, ev: &InputEvent, _window, cx| {
                if this.github_install.as_ref().map(|p| &p.input) != Some(&emitter) {
                    return;
                }
                match ev {
                    InputEvent::PressEnter { .. } => this.submit_github_install(cx),
                    _ => {}
                }
            },
        )
        .detach();
    }

    /// Issue #149: submit the form — parse the spec (pure; an invalid
    /// input shows its error and keeps the form for a correction),
    /// then run discovery + fetch on the background executor. Enter on
    /// empty input cancels the form (the explorer's empty-input rule).
    pub(crate) fn submit_github_install(&mut self, cx: &mut Context<Self>) {
        let Some(install) = self.github_install.as_ref() else {
            return;
        };
        if !matches!(install.phase, GithubInstallPhase::Form) {
            return;
        }
        let raw = install.input.read(cx).value().to_string();
        let trimmed = raw.trim().to_string();
        if trimmed.is_empty() {
            self.github_install = None;
            cx.notify();
            return;
        }
        let spec = match parse_spec(&trimmed) {
            Ok(spec) => spec,
            Err(err) => {
                let message = github_error_message(&err);
                self.set_theme_menu_message(message, cx);
                return;
            }
        };
        if let Some(install) = self.github_install.as_mut() {
            install.phase = GithubInstallPhase::Fetching;
        }
        let transport = self.github_transport.clone();
        let task = cx
            .background_executor()
            .spawn(async move { fetch_github_candidate(&*transport, &spec) });
        let entity = self.entity.clone();
        cx.spawn(async move |_entity, cx| {
            let outcome = task.await;
            cx.update(|cx| {
                let _ = entity.update(cx, |this, cx| this.complete_github_fetch(outcome, cx));
            });
        })
        .detach();
        cx.notify();
    }

    /// Issue #149: the background fetch's landing — install a single
    /// candidate, show the selection list, or surface the error (the
    /// form returns to `Form` so the input survives for a retry). A
    /// result that lands after the form closed is dropped.
    pub(crate) fn complete_github_fetch(
        &mut self,
        outcome: Result<GithubFetchOutcome, GitHubError>,
        cx: &mut Context<Self>,
    ) {
        if self.github_install.is_none() {
            return;
        }
        match outcome {
            Ok(GithubFetchOutcome::Single { fetched, spec }) => {
                self.github_install = None;
                self.install_fetched_theme(fetched, &spec, cx);
            }
            Ok(GithubFetchOutcome::Multiple(themes)) => {
                if let Some(install) = self.github_install.as_mut() {
                    install.phase = GithubInstallPhase::Selection {
                        themes,
                        fetching: None,
                    };
                }
                cx.notify();
            }
            Err(err) => {
                let message = github_error_message(&err);
                if let Some(install) = self.github_install.as_mut() {
                    install.phase = GithubInstallPhase::Form;
                }
                self.set_theme_menu_message(message, cx);
            }
        }
    }

    /// Issue #149: install one validated fetch — `[source]` injected,
    /// id collisions suffixed, atomic write (the issue-#145 core),
    /// then the picker rescans so the theme shows immediately; the
    /// success message offers activation through its row.
    fn install_fetched_theme(
        &mut self,
        fetched: FetchedTheme,
        spec: &GitHubSpec,
        cx: &mut Context<Self>,
    ) {
        let Some(dir) = theme_manage::themes_dir() else {
            self.set_theme_menu_message("theme directory unavailable".to_string(), cx);
            return;
        };
        let source = source_from_spec(spec);
        match theme_manage::install_with_source(&dir, &fetched.text, &source) {
            Ok(installed) => {
                self.rescan_themes(cx);
                let suffix = if installed.renamed {
                    " (id collision — renamed)"
                } else {
                    ""
                };
                self.set_theme_menu_message(
                    format!(
                        "Installed {}{suffix} — select its row to activate",
                        installed.theme.name
                    ),
                    cx,
                );
            }
            Err(err) => self.set_theme_menu_message(err.to_string(), cx),
        }
    }

    /// Issue #149: a selection-list click — fetch and install the
    /// chosen candidate (one at a time; the row shows "installing…"
    /// while its fetch is in flight). The list survives a failed
    /// fetch so the user can retry or pick another.
    pub(crate) fn install_selected_github_theme(&mut self, index: usize, cx: &mut Context<Self>) {
        let candidate = match self.github_install.as_ref() {
            Some(install) => match &install.phase {
                GithubInstallPhase::Selection {
                    themes,
                    fetching: None,
                } => themes.get(index).cloned(),
                _ => None,
            },
            None => None,
        };
        let Some(candidate) = candidate else {
            return;
        };
        if let Some(install) = self.github_install.as_mut() {
            if let GithubInstallPhase::Selection { fetching, .. } = &mut install.phase {
                *fetching = Some(index);
            }
        }
        let transport = self.github_transport.clone();
        let spec = candidate.spec.clone();
        let task = cx
            .background_executor()
            .spawn(async move { fetch_theme(&*transport, &spec).map(|fetched| (fetched, spec)) });
        let entity = self.entity.clone();
        cx.spawn(async move |_entity, cx| {
            let outcome = task.await;
            cx.update(|cx| {
                let _ = entity.update(cx, |this, cx| this.complete_github_selection(outcome, cx));
            });
        })
        .detach();
        cx.notify();
    }

    /// Issue #149: a selection fetch's landing — install the chosen
    /// theme, or keep the list with an actionable error.
    fn complete_github_selection(
        &mut self,
        outcome: Result<(FetchedTheme, GitHubSpec), GitHubError>,
        cx: &mut Context<Self>,
    ) {
        if self.github_install.is_none() {
            return;
        }
        match outcome {
            Ok((fetched, spec)) => {
                self.github_install = None;
                self.install_fetched_theme(fetched, &spec, cx);
            }
            Err(err) => {
                let message = github_error_message(&err);
                if let Some(install) = self.github_install.as_mut() {
                    if let GithubInstallPhase::Selection { fetching, .. } = &mut install.phase {
                        *fetching = None;
                    }
                }
                self.set_theme_menu_message(message, cx);
            }
        }
    }

    /// Issue #149 (REQ-008): the manual `Update` action — re-fetch the
    /// theme's recorded `[source]` on the background worker, replace
    /// the local file atomically (id preserved), rescan, and repaint
    /// when the updated theme is the committed one. One update runs at
    /// a time; on failure the existing file stays byte-for-byte intact
    /// (the issue-#145 core's contract) and the error surfaces in the
    /// picker's message area.
    pub(crate) fn update_theme(&mut self, id: String, cx: &mut Context<Self>) {
        if self.theme_updating.is_some() {
            return;
        }
        let Some(dir) = theme_manage::themes_dir() else {
            self.set_theme_menu_message("theme directory unavailable".to_string(), cx);
            return;
        };
        self.theme_updating = Some(id.clone());
        let transport = self.github_transport.clone();
        let update_id = id.clone();
        let task = cx
            .background_executor()
            .spawn(async move { theme_manage::update_installed(&dir, &update_id, &*transport) });
        let entity = self.entity.clone();
        cx.spawn(async move |_entity, cx| {
            let outcome = task.await;
            cx.update(|cx| {
                let _ = entity.update(cx, |this, cx| this.complete_theme_update(id, outcome, cx));
            });
        })
        .detach();
        cx.notify();
    }

    /// Issue #149: the update's landing — clear the in-flight state,
    /// rescan, message, and repaint when active. "Active" means the
    /// committed theme (the issue-#91 review G2 rule a hover preview
    /// never decides the commit side).
    fn complete_theme_update(
        &mut self,
        id: String,
        outcome: Result<Updated, ManageError>,
        cx: &mut Context<Self>,
    ) {
        self.theme_updating = None;
        match outcome {
            Ok(updated) => {
                let was_committed = match self.theme_menu.as_ref() {
                    Some(menu) => menu.committed_id == id,
                    None => crate::theme::active_theme_id(editor_theme::active_variant(cx)) == id,
                };
                self.rescan_themes(cx);
                self.set_theme_menu_message(format!("Updated {}", updated.theme.name), cx);
                if was_committed {
                    // Review G1: the repaint reads the active slot —
                    // swap in the updated theme *before* repainting,
                    // or the stale pre-update `Theme` keeps the old
                    // colors on screen until the user re-selects the
                    // row (the slot must already hold the theme to
                    // show — `repaint_theme`'s contract).
                    crate::theme::set_active_user_theme(Some(updated.theme));
                    self.refresh_theme(cx);
                }
            }
            Err(err) => {
                // `update_installed` leaves the file untouched on any
                // failure — the message is the whole recovery story.
                self.set_theme_menu_message(format!("Update failed — {err}"), cx);
            }
        }
    }

    /// Issue #149: the install form section rendered inside the picker
    /// panel — the input row (`Form`), the progress line (`Fetching`),
    /// or the multi-theme selection list (`Selection`). `None` when
    /// the form is closed.
    pub(crate) fn github_install_section(&self) -> Option<AnyElement> {
        let install = self.github_install.as_ref()?;
        let c = &self.theme_colors;
        let section = div()
            .id("theme-menu-github-section")
            .flex()
            .flex_col()
            .pb(px(2.));
        let section = match &install.phase {
            GithubInstallPhase::Form => {
                let input = install.input.clone();
                let cancel_entity = self.entity.clone();
                section
                    .child(
                        div()
                            .id("theme-menu-github-input-row")
                            .flex()
                            .flex_row()
                            .items_center()
                            .px_3()
                            .py(px(2.))
                            .child(
                                div()
                                    .id("theme-menu-github-input")
                                    .flex_1()
                                    .child(Input::new(&input)),
                            )
                            .child(theme_action_button(
                                "theme-menu-github-cancel".to_string(),
                                "Cancel",
                                c,
                                move |_, _, cx| {
                                    cancel_entity.update(cx, |this, cx| {
                                        this.cancel_github_install(cx);
                                    })
                                },
                            )),
                    )
                    .child(
                        div()
                            .id("theme-menu-github-hint")
                            .px_3()
                            .text_xs()
                            .text_color(rgb(c.muted))
                            .child(
                                "Accepts owner/repo, owner/repo@ref, or a github.com \
                                 blob / raw.githubusercontent.com URL.",
                            ),
                    )
            }
            GithubInstallPhase::Fetching => section.child(
                div()
                    .id("theme-menu-github-fetching")
                    .px_3()
                    .py(px(2.))
                    .text_xs()
                    .text_color(rgb(c.muted))
                    .child("Fetching from GitHub…"),
            ),
            GithubInstallPhase::Selection { themes, fetching } => {
                let mut section = section.child(
                    div()
                        .id("theme-menu-github-selection-header")
                        .px_3()
                        .py(px(2.))
                        .text_xs()
                        .text_color(rgb(c.muted))
                        .child(format!(
                            "{} themes found — pick one to install:",
                            themes.len()
                        )),
                );
                for (index, candidate) in themes.iter().enumerate() {
                    let installing = *fetching == Some(index);
                    let label = if installing {
                        format!("{} — installing…", candidate.path)
                    } else {
                        candidate.path.clone()
                    };
                    let entity = self.entity.clone();
                    section = section.child(
                        div()
                            .id(format!("theme-menu-github-candidate-{index}"))
                            .px_3()
                            .py(px(2.))
                            .text_sm()
                            .cursor_pointer()
                            .text_color(rgb(if installing { c.muted } else { c.ink }))
                            .when(!installing, |this| {
                                this.hover(|style| style.bg(rgb(c.hover_wash)))
                            })
                            .child(label)
                            .on_click(move |_, _, cx| {
                                entity.update(cx, |this, cx| {
                                    this.install_selected_github_theme(index, cx)
                                })
                            }),
                    );
                }
                section
            }
        };
        Some(section.into_any_element())
    }
}
