//! The `theme_github` unit tests, moved verbatim from the module root
//! (issue #225); gated by `#[cfg(test)] mod tests;` at the facade.
use super::*;
use std::sync::{Arc, Mutex};

// --- mock transport -------------------------------------------------

/// A transport backed by a URL-keyed handler; records every call.
struct MockTransport {
    handler: Arc<dyn Fn(&str) -> Result<HttpResponse, GitHubError> + Send + Sync>,
    calls: Arc<Mutex<Vec<String>>>,
}

impl MockTransport {
    fn new(
        handler: impl Fn(&str) -> Result<HttpResponse, GitHubError> + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            handler: Arc::new(handler),
            calls: Arc::new(Mutex::new(Vec::new())),
        })
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

impl HttpTransport for MockTransport {
    fn get(
        &self,
        url: &str,
        _max_bytes: usize,
        _timeout: Duration,
    ) -> Result<HttpResponse, GitHubError> {
        self.calls.lock().unwrap().push(url.to_string());
        (self.handler)(url)
    }
}

fn ok(body: &[u8]) -> HttpResponse {
    HttpResponse {
        status: 200,
        location: None,
        retry_after: None,
        body: body.to_vec(),
    }
}

fn redirect(status: u16, location: Option<&str>) -> HttpResponse {
    HttpResponse {
        status,
        location: location.map(str::to_string),
        retry_after: None,
        body: Vec::new(),
    }
}

/// Minimal valid theme file (the theme_manage fixture shape).
fn theme_toml(id: &str) -> String {
    format!(
        "schema = 1\nid = \"{id}\"\nname = \"Theme {id}\"\n\n[light]\n\n[light.preview]\nbg = \"#ffffff\"\nink = \"#1f2937\"\n"
    )
}

fn contents_listing(entries: &[serde_json::Value]) -> HttpResponse {
    ok(
        serde_json::to_vec(&serde_json::Value::Array(entries.to_vec()))
            .unwrap()
            .as_slice(),
    )
}

fn file_entry(name: &str) -> serde_json::Value {
    serde_json::json!({ "name": name, "path": name, "type": "file" })
}

// --- spec parsing (REQ-007) ------------------------------------------

#[test]
fn parse_spec_repo_and_ref() {
    assert_eq!(
        parse_spec("janedoe/nord-slate").unwrap(),
        GitHubSpec::Repo {
            owner: "janedoe".into(),
            repo: "nord-slate".into(),
            git_ref: None,
        }
    );
    assert_eq!(
        parse_spec("janedoe/nord-slate@v1.0.0").unwrap(),
        GitHubSpec::Repo {
            owner: "janedoe".into(),
            repo: "nord-slate".into(),
            git_ref: Some("v1.0.0".into()),
        }
    );
    // Branch refs may contain '/'.
    assert_eq!(
        parse_spec("janedoe/nord-slate@release/candidate").unwrap(),
        GitHubSpec::Repo {
            owner: "janedoe".into(),
            repo: "nord-slate".into(),
            git_ref: Some("release/candidate".into()),
        }
    );
    // Surrounding whitespace is trimmed.
    assert!(matches!(
        parse_spec("  janedoe/nord-slate  "),
        Ok(GitHubSpec::Repo { .. })
    ));
}

#[test]
fn parse_spec_blob_and_raw_urls() {
    assert_eq!(
        parse_spec("https://github.com/janedoe/nord-slate/blob/v1/themes/nord.slate-theme.toml")
            .unwrap(),
        GitHubSpec::DirectFile {
            owner: "janedoe".into(),
            repo: "nord-slate".into(),
            git_ref: "v1".into(),
            path: "themes/nord.slate-theme.toml".into(),
        }
    );
    assert_eq!(
        parse_spec(
            "https://raw.githubusercontent.com/janedoe/nord-slate/main/nord.slate-theme.toml"
        )
        .unwrap(),
        GitHubSpec::DirectFile {
            owner: "janedoe".into(),
            repo: "nord-slate".into(),
            git_ref: "main".into(),
            path: "nord.slate-theme.toml".into(),
        }
    );
    // A bare github.com URL is the repository itself.
    assert!(matches!(
        parse_spec("https://github.com/janedoe/nord-slate").unwrap(),
        GitHubSpec::Repo { .. }
    ));
}

#[test]
fn parse_spec_rejects_malformed_input() {
    for input in [
        "",
        "   ",
        "owneronly",
        "a/b/c",
        "owner/repo@",
        "a/b@c@d",
        "owner/ repo",
        "ow ner/repo",
        "owner/../etc",
        "https://github.com/janedoe/nord-slate/tree/main",
        "https://raw.githubusercontent.com/janedoe/nord-slate/main/readme.md",
    ] {
        assert!(
            matches!(parse_spec(input), Err(GitHubError::InvalidSpec(_))),
            "{input:?} should be InvalidSpec"
        );
    }
}

#[test]
fn parse_spec_url_guardrails() {
    // Non-HTTPS and non-allowlisted hosts are rejected before parsing.
    assert_eq!(
        parse_spec("http://github.com/janedoe/nord-slate"),
        Err(GitHubError::NonHttps(
            "http://github.com/janedoe/nord-slate".into()
        ))
    );
    assert_eq!(
        parse_spec("https://gitlab.com/janedoe/nord-slate"),
        Err(GitHubError::DisallowedHost("gitlab.com".into()))
    );
    // A blob path that is not a theme manifest is rejected.
    assert!(matches!(
        parse_spec("https://github.com/o/r/blob/main/README.md"),
        Err(GitHubError::InvalidSpec(_))
    ));
    // Path traversal in the manifest path is rejected (REQ-009).
    assert!(matches!(
        parse_spec("https://raw.githubusercontent.com/o/r/main/../../etc/passwd.slate-theme.toml"),
        Err(GitHubError::InvalidSpec(_))
    ));
}

#[test]
fn validate_url_enforces_scheme_and_host_allowlist() {
    for url in [
        "https://github.com/o/r",
        "https://api.github.com/repos/o/r/contents",
        "https://raw.githubusercontent.com/o/r/main/x.slate-theme.toml",
    ] {
        assert_eq!(validate_url(url), Ok(()), "{url} should be allowed");
    }
    assert_eq!(
        validate_url("http://github.com/o/r"),
        Err(GitHubError::NonHttps("http://github.com/o/r".into()))
    );
    // Exact hosts only: a suffix trick and a non-default port are rejected.
    assert_eq!(
        validate_url("https://github.com.evil.example/o/r"),
        Err(GitHubError::DisallowedHost(
            "github.com.evil.example".into()
        ))
    );
    assert_eq!(
        validate_url("https://github.com:8443/o/r"),
        Err(GitHubError::DisallowedHost("github.com:8443".into()))
    );
    assert!(matches!(
        validate_url("not a url"),
        Err(GitHubError::InvalidSpec(_))
    ));
}

// --- guardrail helpers (REQ-009/REQ-010) ------------------------------

#[test]
fn status_error_maps_codes_to_actionable_messages() {
    assert!(matches!(
        status_error(404, None, "https://x/y"),
        GitHubError::NotFound(_)
    ));
    assert_eq!(
        status_error(403, None, "https://x/y"),
        GitHubError::RateLimited { retry_after: None }
    );
    assert_eq!(
        status_error(429, Some(60), "https://x/y"),
        GitHubError::RateLimited {
            retry_after: Some(60)
        }
    );
    assert!(matches!(
        status_error(500, None, "https://x/y"),
        GitHubError::Network(_)
    ));
    // Every message is human-readable (REQ-010).
    let message = status_error(429, Some(30), "https://x/y").to_string();
    assert!(message.contains("30s"), "message: {message}");
}

#[test]
fn url_builders_format_targets() {
    assert_eq!(
        raw_content_url("o", "r", "main", "themes/x.slate-theme.toml"),
        "https://raw.githubusercontent.com/o/r/main/themes/x.slate-theme.toml"
    );
    assert_eq!(
        contents_api_url("o", "r", None, None),
        "https://api.github.com/repos/o/r/contents"
    );
    assert_eq!(
        contents_api_url("o", "r", Some("v1"), Some("themes")),
        "https://api.github.com/repos/o/r/contents/themes?ref=v1"
    );
    assert_eq!(repo_api_url("o", "r"), "https://api.github.com/repos/o/r");
}

// --- discovery (REQ-007) ----------------------------------------------

#[test]
fn discover_single_theme_with_pinned_ref_makes_no_extra_calls() {
    let spec = GitHubSpec::Repo {
        owner: "o".into(),
        repo: "r".into(),
        git_ref: Some("v1".into()),
    };
    let transport = MockTransport::new(|url| {
        assert!(
            url.starts_with("https://api.github.com/repos/o/r/contents?ref=v1"),
            "{url}"
        );
        Ok(contents_listing(&[file_entry("nord.slate-theme.toml")]))
    });
    let found = discover(&*transport, &spec).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path, "nord.slate-theme.toml");
    assert_eq!(
        found[0].spec,
        GitHubSpec::DirectFile {
            owner: "o".into(),
            repo: "r".into(),
            git_ref: "v1".into(),
            path: "nord.slate-theme.toml".into(),
        }
    );
    // Exactly one call: the pinned ref needs no default-branch lookup.
    assert_eq!(transport.calls().len(), 1);
}

#[test]
fn discover_resolves_default_branch_when_unpinned() {
    let spec = GitHubSpec::Repo {
        owner: "o".into(),
        repo: "r".into(),
        git_ref: None,
    };
    let transport = MockTransport::new(|url| match url {
        "https://api.github.com/repos/o/r/contents" => {
            Ok(contents_listing(&[file_entry("nord.slate-theme.toml")]))
        }
        "https://api.github.com/repos/o/r" => Ok(ok(serde_json::to_vec(
            &serde_json::json!({ "default_branch": "trunk" }),
        )
        .unwrap()
        .as_slice())),
        other => panic!("unexpected URL {other}"),
    });
    let found = discover(&*transport, &spec).unwrap();
    assert_eq!(
        found[0].spec,
        GitHubSpec::DirectFile {
            owner: "o".into(),
            repo: "r".into(),
            git_ref: "trunk".into(),
            path: "nord.slate-theme.toml".into(),
        }
    );
    assert_eq!(transport.calls().len(), 2);
}

#[test]
fn discover_filters_and_sorts_multiple_themes() {
    let spec = GitHubSpec::Repo {
        owner: "o".into(),
        repo: "r".into(),
        git_ref: Some("main".into()),
    };
    let transport = MockTransport::new(|_url| {
        Ok(contents_listing(&[
            file_entry("README.md"),
            file_entry("zeta.slate-theme.toml"),
            serde_json::json!({ "name": "assets", "path": "assets", "type": "dir" }),
            file_entry("alpha.slate-theme.toml"),
        ]))
    });
    let found = discover(&*transport, &spec).unwrap();
    assert_eq!(
        found
            .iter()
            .map(|theme| theme.path.as_str())
            .collect::<Vec<_>>(),
        ["alpha.slate-theme.toml", "zeta.slate-theme.toml"]
    );
}

#[test]
fn discover_falls_back_to_themes_dir() {
    let spec = GitHubSpec::Repo {
        owner: "o".into(),
        repo: "r".into(),
        git_ref: Some("main".into()),
    };
    let transport = MockTransport::new(|url| match url {
        "https://api.github.com/repos/o/r/contents?ref=main" => Ok(contents_listing(&[])),
        "https://api.github.com/repos/o/r/contents/themes?ref=main" => {
            Ok(contents_listing(&[file_entry(
                "themes/nord.slate-theme.toml",
            )]))
        }
        other => panic!("unexpected URL {other}"),
    });
    let found = discover(&*transport, &spec).unwrap();
    assert_eq!(found[0].path, "themes/nord.slate-theme.toml");
}

#[test]
fn discover_falls_back_when_root_holds_non_theme_entries() {
    // Review G1: a realistic repository root holds `README.md` and a
    // `themes/` directory entry — the raw listing is not empty, so the
    // `themes/` fallback must key off the *filtered* manifest list.
    let spec = GitHubSpec::Repo {
        owner: "o".into(),
        repo: "r".into(),
        git_ref: Some("main".into()),
    };
    let transport = MockTransport::new(|url| match url {
        "https://api.github.com/repos/o/r/contents?ref=main" => Ok(contents_listing(&[
            file_entry("README.md"),
            serde_json::json!({ "name": "themes", "path": "themes", "type": "dir" }),
            file_entry("LICENSE"),
        ])),
        "https://api.github.com/repos/o/r/contents/themes?ref=main" => {
            Ok(contents_listing(&[file_entry(
                "themes/nord.slate-theme.toml",
            )]))
        }
        other => panic!("unexpected URL {other}"),
    });
    let found = discover(&*transport, &spec).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path, "themes/nord.slate-theme.toml");
    assert_eq!(
        found[0].spec,
        GitHubSpec::DirectFile {
            owner: "o".into(),
            repo: "r".into(),
            git_ref: "main".into(),
            path: "themes/nord.slate-theme.toml".into(),
        }
    );
}

#[test]
fn discover_reports_no_themes_found_when_root_holds_only_non_themes() {
    // Review G1: the same filtered check must surface
    // `NoThemesFound` — never an empty `Ok(vec![])` — when neither the
    // root nor `themes/` holds a manifest.
    let spec = GitHubSpec::Repo {
        owner: "o".into(),
        repo: "r".into(),
        git_ref: Some("main".into()),
    };
    let transport = MockTransport::new(|url| match url {
        "https://api.github.com/repos/o/r/contents?ref=main" => Ok(contents_listing(&[
            file_entry("README.md"),
            serde_json::json!({ "name": "themes", "path": "themes", "type": "dir" }),
        ])),
        "https://api.github.com/repos/o/r/contents/themes?ref=main" => {
            Ok(contents_listing(&[file_entry("themes/readme.txt")]))
        }
        other => panic!("unexpected URL {other}"),
    });
    assert_eq!(
        discover(&*transport, &spec),
        Err(GitHubError::NoThemesFound)
    );
}

#[test]
fn discover_reports_no_themes_found() {
    let spec = GitHubSpec::Repo {
        owner: "o".into(),
        repo: "r".into(),
        git_ref: Some("main".into()),
    };
    let transport = MockTransport::new(|_url| Ok(contents_listing(&[])));
    assert_eq!(
        discover(&*transport, &spec),
        Err(GitHubError::NoThemesFound)
    );
}

#[test]
fn discover_missing_themes_dir_404_is_not_an_error() {
    let spec = GitHubSpec::Repo {
        owner: "o".into(),
        repo: "r".into(),
        git_ref: Some("main".into()),
    };
    let transport = MockTransport::new(|url| match url {
        "https://api.github.com/repos/o/r/contents?ref=main" => Ok(contents_listing(&[])),
        _ => Err(GitHubError::NotFound(url.to_string())),
    });
    assert_eq!(
        discover(&*transport, &spec),
        Err(GitHubError::NoThemesFound)
    );
}

#[test]
fn discover_missing_repository_is_not_found() {
    let spec = GitHubSpec::Repo {
        owner: "o".into(),
        repo: "r".into(),
        git_ref: None,
    };
    let transport = MockTransport::new(|url| Err(GitHubError::NotFound(url.to_string())));
    assert!(matches!(
        discover(&*transport, &spec),
        Err(GitHubError::NotFound(_))
    ));
}

#[test]
fn discover_direct_file_makes_no_calls() {
    let spec = GitHubSpec::DirectFile {
        owner: "o".into(),
        repo: "r".into(),
        git_ref: "main".into(),
        path: "x.slate-theme.toml".into(),
    };
    let transport = MockTransport::new(|url| panic!("unexpected URL {url}"));
    let found = discover(&*transport, &spec).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].spec, spec);
    assert!(transport.calls().is_empty());
}

// --- fetching (REQ-007/009/010) ---------------------------------------

#[test]
fn fetch_theme_validates_and_preserves_text() {
    let text = theme_toml("nord");
    let expected = text.clone();
    let spec = GitHubSpec::DirectFile {
        owner: "o".into(),
        repo: "r".into(),
        git_ref: "main".into(),
        path: "nord.slate-theme.toml".into(),
    };
    let transport = MockTransport::new(move |_| Ok(ok(expected.as_bytes())));
    let fetched = fetch_theme(&*transport, &spec).unwrap();
    assert_eq!(fetched.theme.id, "nord");
    assert_eq!(fetched.text, text);
}

#[test]
fn fetch_theme_maps_status_failures() {
    let spec = GitHubSpec::DirectFile {
        owner: "o".into(),
        repo: "r".into(),
        git_ref: "main".into(),
        path: "x.slate-theme.toml".into(),
    };
    let not_found = MockTransport::new(|_| {
        Err(GitHubError::NotFound(
            "https://raw.githubusercontent.com/o/r/main/x.slate-theme.toml".into(),
        ))
    });
    assert!(matches!(
        fetch_theme(&*not_found, &spec),
        Err(GitHubError::NotFound(_))
    ));
    let rate_limited = MockTransport::new(|_| {
        Ok(HttpResponse {
            status: 429,
            location: None,
            retry_after: Some(42),
            body: Vec::new(),
        })
    });
    assert_eq!(
        fetch_theme(&*rate_limited, &spec),
        Err(GitHubError::RateLimited {
            retry_after: Some(42)
        })
    );
    let timed_out = MockTransport::new(|_| Err(GitHubError::Timeout));
    assert_eq!(fetch_theme(&*timed_out, &spec), Err(GitHubError::Timeout));
}

#[test]
fn fetch_theme_follows_allowed_redirects() {
    let text = theme_toml("nord");
    let expected = text.clone();
    // A DirectFile spec starts at the raw URL; GitHub may answer with a
    // redirect to a ref-pinned raw URL (relative Location on purpose —
    // it must be resolved against the current hop).
    let spec = GitHubSpec::DirectFile {
        owner: "o".into(),
        repo: "r".into(),
        git_ref: "main".into(),
        path: "x.slate-theme.toml".into(),
    };
    let transport = MockTransport::new(move |url| match url {
        "https://raw.githubusercontent.com/o/r/main/x.slate-theme.toml" => {
            Ok(redirect(302, Some("../abc123/x.slate-theme.toml")))
        }
        "https://raw.githubusercontent.com/o/r/abc123/x.slate-theme.toml" => {
            Ok(ok(expected.as_bytes()))
        }
        other => panic!("unexpected URL {other}"),
    });
    let fetched = fetch_theme(&*transport, &spec).unwrap();
    assert_eq!(fetched.theme.id, "nord");
    assert_eq!(fetched.text, text);
    assert_eq!(transport.calls().len(), 2);
}

#[test]
fn fetch_theme_rejects_redirects_off_the_allowlist() {
    let spec = GitHubSpec::DirectFile {
        owner: "o".into(),
        repo: "r".into(),
        git_ref: "main".into(),
        path: "x.slate-theme.toml".into(),
    };
    let host = MockTransport::new(|_| {
        Ok(redirect(
            302,
            Some("https://evil.example/x.slate-theme.toml"),
        ))
    });
    assert_eq!(
        fetch_theme(&*host, &spec),
        Err(GitHubError::DisallowedHost("evil.example".into()))
    );
    // The disallowed hop is never fetched.
    assert_eq!(host.calls().len(), 1);
    let plain_http = MockTransport::new(|_| {
        Ok(redirect(
            302,
            Some("http://raw.githubusercontent.com/o/r/main/x.slate-theme.toml"),
        ))
    });
    assert!(matches!(
        fetch_theme(&*plain_http, &spec),
        Err(GitHubError::NonHttps(_))
    ));
}

#[test]
fn fetch_theme_stops_after_max_redirects() {
    let spec = GitHubSpec::DirectFile {
        owner: "o".into(),
        repo: "r".into(),
        git_ref: "main".into(),
        path: "x.slate-theme.toml".into(),
    };
    let transport = MockTransport::new(|_| {
        Ok(redirect(
            302,
            Some("https://raw.githubusercontent.com/o/r/main/x.slate-theme.toml"),
        ))
    });
    assert_eq!(
        fetch_theme(&*transport, &spec),
        Err(GitHubError::TooManyRedirects)
    );
    // One initial fetch plus MAX_REDIRECTS hops; the loop stops there.
    assert_eq!(transport.calls().len(), MAX_REDIRECTS + 1);
}

#[test]
fn fetch_theme_redirect_without_location_is_an_error() {
    let spec = GitHubSpec::DirectFile {
        owner: "o".into(),
        repo: "r".into(),
        git_ref: "main".into(),
        path: "x.slate-theme.toml".into(),
    };
    let transport = MockTransport::new(|_| Ok(redirect(302, None)));
    assert!(matches!(
        fetch_theme(&*transport, &spec),
        Err(GitHubError::Network(_))
    ));
}

#[test]
fn fetch_theme_enforces_the_size_cap() {
    let spec = GitHubSpec::DirectFile {
        owner: "o".into(),
        repo: "r".into(),
        git_ref: "main".into(),
        path: "x.slate-theme.toml".into(),
    };
    let oversized = MockTransport::new(|_| Ok(ok(&vec![b'#'; MAX_THEME_BYTES + 1])));
    assert_eq!(
        fetch_theme(&*oversized, &spec),
        Err(GitHubError::TooLarge {
            limit_bytes: MAX_THEME_BYTES
        })
    );
}

#[test]
fn fetch_theme_rejects_invalid_and_non_utf8_bodies() {
    let spec = GitHubSpec::DirectFile {
        owner: "o".into(),
        repo: "r".into(),
        git_ref: "main".into(),
        path: "x.slate-theme.toml".into(),
    };
    let invalid =
        MockTransport::new(|_| Ok(ok("schema = 3\nid = \"x\"\nname = \"X\"\n".as_bytes())));
    match fetch_theme(&*invalid, &spec) {
        Err(GitHubError::InvalidTheme(errors)) => assert!(!errors.is_empty()),
        other => panic!("expected InvalidTheme, got {other:?}"),
    }
    let binary = MockTransport::new(|_| Ok(ok(&[0xff, 0xfe, 0x00, 0x01])));
    assert!(matches!(
        fetch_theme(&*binary, &spec),
        Err(GitHubError::InvalidTheme(_))
    ));
}

#[test]
fn fetch_theme_repo_multiple_candidates_require_a_choice() {
    let spec = GitHubSpec::Repo {
        owner: "o".into(),
        repo: "r".into(),
        git_ref: Some("main".into()),
    };
    let transport = MockTransport::new(|url| match url {
        "https://api.github.com/repos/o/r/contents?ref=main" => Ok(contents_listing(&[
            file_entry("alpha.slate-theme.toml"),
            file_entry("zeta.slate-theme.toml"),
        ])),
        other => panic!("unexpected URL {other}"),
    });
    match fetch_theme(&*transport, &spec) {
        Err(GitHubError::MultipleThemes(themes)) => {
            assert_eq!(themes.len(), 2);
            // No file-level fetch happened before the user chooses.
            assert_eq!(transport.calls().len(), 1);
        }
        other => panic!("expected MultipleThemes, got {other:?}"),
    }
}

#[test]
fn fetch_theme_repo_single_candidate_delegates_to_direct_fetch() {
    let text = theme_toml("nord");
    let spec = GitHubSpec::Repo {
        owner: "o".into(),
        repo: "r".into(),
        git_ref: Some("main".into()),
    };
    let transport = MockTransport::new(move |url| match url {
        "https://api.github.com/repos/o/r/contents?ref=main" => {
            Ok(contents_listing(&[file_entry("nord.slate-theme.toml")]))
        }
        "https://raw.githubusercontent.com/o/r/main/nord.slate-theme.toml" => {
            Ok(ok(text.as_bytes()))
        }
        other => panic!("unexpected URL {other}"),
    });
    let fetched = fetch_theme(&*transport, &spec).unwrap();
    assert_eq!(fetched.theme.id, "nord");
    assert_eq!(transport.calls().len(), 2);
}
