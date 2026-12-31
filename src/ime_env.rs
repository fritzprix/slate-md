//! Issue #205: the pure Linux-X11 XIM environment diagnostic.
//!
//! On Linux X11, `zed-xim`'s `X11rbClient::init` requires a valid
//! `XMODIFIERS=@im=<server>` in the process environment; when it is
//! missing or malformed the client fails immediately with
//! `ClientError::NoXimServer`, which `gpui_platform_linux` swallows
//! with `.ok()` — Korean/CJK composition is dead with no indication
//! why (launching from a terminal, SSH session, IDE terminal, or a
//! minimal WM without desktop-session env propagation is the common
//! shape). [`xim_env_warning`] turns that silent failure into one
//! concise, actionable Settings row.
//!
//! The helper is pure by design: the environment is read through the
//! injected `env` lookup, so unit tests inject every session shape
//! without touching the process env — and the same logic stays quiet
//! on macOS/Windows, where none of the probed variables exist.

/// Returns a concise, actionable warning when the current Linux X11
/// session would leave XIM (Korean/CJK IME) input inactive because
/// `XMODIFIERS` is missing or malformed, and `None` otherwise (Wayland,
/// macOS, Windows, or a properly configured X11 session).
pub fn xim_env_warning(env: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    if !is_x11_session(env) {
        return None;
    }
    let modifiers = env("XMODIFIERS").map(|value| value.trim().to_string());
    // A valid value carries at least one `@im=<non-empty server>`
    // component (colon-separated lists are legal XIM syntax).
    let valid = modifiers.as_deref().is_some_and(|value| {
        value
            .split(':')
            .any(|part| part.starts_with("@im=") && !part["@im=".len()..].trim().is_empty())
    });
    if valid {
        return None;
    }
    let state = match modifiers {
        None => "is not set",
        Some(_) => "is malformed (expected `@im=<server>`)",
    };
    Some(format!(
        "Korean/CJK (XIM) input needs XMODIFIERS=@im=fcitx or XMODIFIERS=@im=ibus in the launch environment — it currently {state} in this X11 session."
    ))
}

/// The X11-session test over the injected environment:
/// `XDG_SESSION_TYPE` wins; without it, `DISPLAY` set while
/// `WAYLAND_DISPLAY` is unset counts as X11 (the SSH/minimal-WM shape).
fn is_x11_session(env: &dyn Fn(&str) -> Option<String>) -> bool {
    match env("XDG_SESSION_TYPE").map(|value| value.trim().to_ascii_lowercase()) {
        Some(session) => session == "x11",
        None => {
            let display = env("DISPLAY").is_some_and(|value| !value.trim().is_empty());
            let wayland = env("WAYLAND_DISPLAY").is_some_and(|value| !value.trim().is_empty());
            display && !wayland
        }
    }
}

#[cfg(test)]
mod tests {
    use super::xim_env_warning;

    /// The injected-environment builder: a `HashMap`-free fixed list
    /// of (name, value) pairs looked up by name.
    fn env_with(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |name: &str| {
            pairs
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        }
    }

    #[test]
    fn x11_with_valid_xmodifiers_is_silent() {
        assert!(
            xim_env_warning(&env_with(&[
                ("XDG_SESSION_TYPE", "x11"),
                ("XMODIFIERS", "@im=fcitx"),
            ]))
            .is_none()
        );
        // A colon-separated list with one valid component counts.
        assert!(
            xim_env_warning(&env_with(&[
                ("XDG_SESSION_TYPE", "x11"),
                ("XMODIFIERS", "@im=none:@im=ibus"),
            ]))
            .is_none()
        );
    }

    #[test]
    fn x11_missing_xmodifiers_warns() {
        let warning = xim_env_warning(&env_with(&[("XDG_SESSION_TYPE", "x11")]))
            .expect("the missing-value warning");
        assert!(warning.contains("XMODIFIERS=@im=fcitx"), "{warning}");
        assert!(warning.contains("is not set"), "{warning}");
    }

    #[test]
    fn x11_malformed_xmodifiers_warns() {
        for bad in ["", "  ", "fcitx", "@im=", "@im= :", "no-at-sign"] {
            let warning = xim_env_warning(&env_with(&[
                ("XDG_SESSION_TYPE", "x11"),
                ("XMODIFIERS", bad),
            ]))
            .unwrap_or_else(|| panic!("the malformed warning for {bad:?}"));
            assert!(warning.contains("malformed"), "{warning}");
        }
    }

    #[test]
    fn wayland_sessions_stay_silent() {
        // Explicit Wayland: silent even with XMODIFIERS missing.
        assert!(
            xim_env_warning(&env_with(&[
                ("XDG_SESSION_TYPE", "wayland"),
                ("DISPLAY", ":0"),
            ]))
            .is_none()
        );
        // Wayland without XDG_SESSION_TYPE: the WAYLAND_DISPLAY
        // heuristic keeps it silent too.
        assert!(
            xim_env_warning(&env_with(&[
                ("DISPLAY", ":0"),
                ("WAYLAND_DISPLAY", "wayland-0"),
            ]))
            .is_none()
        );
    }

    #[test]
    fn display_heuristic_x11_warns_when_xmodifiers_missing() {
        // SSH/minimal-WM shape: DISPLAY set, no XDG_SESSION_TYPE, no
        // WAYLAND_DISPLAY → treated as X11.
        let warning =
            xim_env_warning(&env_with(&[("DISPLAY", ":0")])).expect("the heuristic warning");
        assert!(warning.contains("is not set"), "{warning}");
    }

    #[test]
    fn non_linux_shapes_stay_silent() {
        // macOS/Windows: none of the probed variables exist.
        assert!(xim_env_warning(&env_with(&[])).is_none());
        // A stray DISPLAY without any wayland/x11 marker still needs
        // the value check — with a valid XMODIFIERS it stays silent.
        assert!(
            xim_env_warning(&env_with(&[("DISPLAY", ":0"), ("XMODIFIERS", "@im=ibus"),])).is_none()
        );
    }
}
