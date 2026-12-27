//! GitHub theme installer core (issue #145, REQ-007/008/009/010).
//!
//! Pure-logic module: parsing of `owner/repo`, `owner/repo@ref`, and GitHub
//! `blob` / `raw.githubusercontent.com` URLs into canonical fetch targets
//! ([`GitHubSpec`]); the strict REQ-009 guardrails (https-only, host
//! allowlist re-validated on every redirect hop, 256 KiB cap, 10 s timeout,
//! declarative-TOML-only); repository discovery of `*.slate-theme.toml`
//! manifests through the injectable [`HttpTransport`] trait; and validated
//! fetching of a manifest ([`fetch_theme`]).
//!
//! [`UreqTransport`] is the production HTTPS implementation — the only code
//! in this module that opens a socket, and it is exercised exclusively
//! behind an explicit user click (issue #149 wires the picker). Every test
//! in this crate uses a mocked transport, so `cargo test` never touches the
//! network (REQ-010).

use std::{error::Error as _, fmt, io::Read, time::Duration};

use crate::theme::Theme;
use crate::theme_manage::THEME_FILE_SUFFIX;

/// Hard cap per response — theme files and metadata alike (REQ-009).
pub const MAX_THEME_BYTES: usize = 256 * 1024;

/// Per-request network timeout (REQ-009).
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Maximum redirect hops; each hop is re-validated against the allowlist
/// before it is followed (REQ-009).
pub const MAX_REDIRECTS: usize = 3;

/// The only permitted URL scheme (REQ-009).
pub const ALLOWED_SCHEME: &str = "https";

/// The only permitted hosts (REQ-009).
pub const ALLOWED_HOSTS: [&str; 3] = ["github.com", "api.github.com", "raw.githubusercontent.com"];

/// GitHub Contents / repository API base (REQ-007).
pub const API_BASE: &str = "https://api.github.com";

/// A canonical fetch target parsed from user input (design §4).
///
/// * `Repo` — `owner/repo` or `owner/repo@ref`; discovery walks the
///   repository (root first, then `themes/`) for `*.slate-theme.toml`.
/// * `DirectFile` — a `blob` or `raw.githubusercontent.com` URL, or the
///   resolved target of a discovered entry; fetches the exact file with no
///   Contents API call (zero rate-limit cost).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitHubSpec {
    /// `owner/repo`, optionally pinned to a tag, branch, or commit SHA.
    Repo {
        /// Repository owner.
        owner: String,
        /// Repository name.
        repo: String,
        /// Pinned tag/branch/SHA; `None` = default branch.
        git_ref: Option<String>,
    },
    /// A single repository-relative `.slate-theme.toml` path.
    DirectFile {
        /// Repository owner.
        owner: String,
        /// Repository name.
        repo: String,
        /// Tag, branch, or commit SHA the path is resolved against.
        git_ref: String,
        /// Repository-relative path of the manifest.
        path: String,
    },
}

/// Why a GitHub theme operation failed — one actionable message per
/// failure mode (REQ-010).
#[derive(Debug, PartialEq)]
pub enum GitHubError {
    /// The input is none of the supported spec shapes.
    InvalidSpec(String),
    /// The URL host is not on the REQ-009 allowlist.
    DisallowedHost(String),
    /// The URL scheme is not `https`.
    NonHttps(String),
    /// The resource (repository, file, or redirect target) does not exist.
    NotFound(String),
    /// GitHub rate-limited the request (HTTP 403/429); `retry_after` is the
    /// `Retry-After` header in seconds when GitHub sent one.
    RateLimited {
        /// Seconds to wait, parsed from `Retry-After` when present.
        retry_after: Option<u64>,
    },
    /// The request exceeded the 10 s timeout (REQ-009).
    Timeout,
    /// The response exceeded the 256 KiB cap (REQ-009).
    TooLarge {
        /// The cap the response exceeded.
        limit_bytes: usize,
    },
    /// More than [`MAX_REDIRECTS`] redirect hops in a row.
    TooManyRedirects,
    /// A transport-level failure (DNS, connection, malformed payload, …).
    Network(String),
    /// The downloaded manifest failed `Theme::from_toml` (field-path errors).
    InvalidTheme(Vec<String>),
    /// The repository holds no `*.slate-theme.toml` in root or `themes/`.
    NoThemesFound,
    /// The repository holds several themes — the UI must let the user pick
    /// one (REQ-007 multi-theme selection) before installing.
    MultipleThemes(Vec<DiscoveredTheme>),
}

impl fmt::Display for GitHubError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GitHubError::InvalidSpec(input) => write!(
                f,
                "invalid GitHub theme input {input:?} — expected owner/repo, \
                 owner/repo@ref, a github.com blob URL, or a \
                 raw.githubusercontent.com URL"
            ),
            GitHubError::DisallowedHost(host) => write!(
                f,
                "host {host:?} is not on the allowlist \
                 (github.com, api.github.com, raw.githubusercontent.com)"
            ),
            GitHubError::NonHttps(url) => {
                write!(
                    f,
                    "URL {url:?} is not https:// — GitHub theme fetches require HTTPS"
                )
            }
            GitHubError::NotFound(url) => write!(f, "not found: {url}"),
            GitHubError::RateLimited { retry_after } => match retry_after {
                Some(secs) => write!(
                    f,
                    "GitHub rate limit reached — retry after {secs}s (unauthenticated \
                     limits are 60 requests/hour per IP)"
                ),
                None => write!(
                    f,
                    "GitHub rate limit reached — retry later (unauthenticated limits \
                     are 60 requests/hour per IP)"
                ),
            },
            GitHubError::Timeout => write!(
                f,
                "GitHub request timed out after {}s",
                REQUEST_TIMEOUT.as_secs()
            ),
            GitHubError::TooLarge { limit_bytes } => write!(
                f,
                "response exceeds the {limit_bytes}-byte theme size limit"
            ),
            GitHubError::TooManyRedirects => write!(
                f,
                "more than {MAX_REDIRECTS} redirects in a row — refusing to follow"
            ),
            GitHubError::Network(message) => write!(f, "GitHub network error: {message}"),
            GitHubError::InvalidTheme(errors) => {
                write!(f, "theme file failed validation: {}", errors.join("; "))
            }
            GitHubError::NoThemesFound => write!(
                f,
                "no {THEME_FILE_SUFFIX} found in the repository root or themes/"
            ),
            GitHubError::MultipleThemes(themes) => write!(
                f,
                "repository holds {} themes — pick one to install: {}",
                themes.len(),
                themes
                    .iter()
                    .map(|theme| theme.path.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
}

impl std::error::Error for GitHubError {}

/// One raw HTTP response as seen by the fetch layer.
///
/// Every status is returned as `Ok` (including 3xx and 4xx/5xx); the fetch
/// layer classifies statuses via [`status_error`] and follows redirects
/// itself so every hop can be re-validated (REQ-009).
#[derive(Debug, Clone, PartialEq)]
pub struct HttpResponse {
    /// The HTTP status code.
    pub status: u16,
    /// The `Location` header of a redirect, when present.
    pub location: Option<String>,
    /// The `Retry-After` header in seconds, when present and numeric.
    pub retry_after: Option<u64>,
    /// The response body, already capped by the transport.
    pub body: Vec<u8>,
}

/// The injectable network boundary (design §4: "HTTP testability").
///
/// Implementations must:
/// - fetch the given URL once and return **every** status as `Ok`, including
///   3xx (with `location` set) and 4xx/5xx;
/// - enforce `max_bytes` while streaming the body ([`GitHubError::TooLarge`])
///   and the `timeout` budget ([`GitHubError::Timeout`]);
/// - map transport-level failures (DNS, connection, TLS) to
///   [`GitHubError::Network`].
///
/// URL validation (https + allowlist) happens in this module before every
/// call, so transports receive already-approved URLs.
pub trait HttpTransport: Send + Sync {
    /// Fetch `url`, aborting cleanly at `max_bytes` and `timeout`.
    fn get(
        &self,
        url: &str,
        max_bytes: usize,
        timeout: Duration,
    ) -> Result<HttpResponse, GitHubError>;
}

/// Parse one URL into an [`url::Url`], enforcing the REQ-009 scheme and
/// host allowlist. Exact hosts only — `github.com.evil.com` is rejected —
/// and a non-default port is rejected as a host mismatch.
pub fn parse_allowed_url(url: &str) -> Result<url::Url, GitHubError> {
    let parsed = url::Url::parse(url)
        .map_err(|err| GitHubError::InvalidSpec(format!("unparseable URL {url:?}: {err}")))?;
    if parsed.scheme() != ALLOWED_SCHEME {
        return Err(GitHubError::NonHttps(url.to_string()));
    }
    let host = parsed.host_str().unwrap_or_default();
    let allowed = ALLOWED_HOSTS.contains(&host)
        && parsed
            .port_or_known_default()
            .is_none_or(|port| port == 443);
    if !allowed {
        return Err(GitHubError::DisallowedHost(match parsed.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_string(),
        }));
    }
    Ok(parsed)
}

/// Whether `url` is https and on the allowlist (REQ-009). Called before the
/// initial request and again before every redirect hop.
pub fn validate_url(url: &str) -> Result<(), GitHubError> {
    parse_allowed_url(url).map(|_| ())
}

/// Whether `part` is a GitHub owner/repo/name slug (`[A-Za-z0-9._-]+`).
/// `pub(crate)` so `theme_manage::update_installed` can validate a
/// recorded `[source]` against the same rules (review G2).
pub(crate) fn is_slug(part: &str) -> bool {
    !part.is_empty()
        && part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
}

/// Whether `git_ref` is a plausible tag/branch/SHA: non-empty, no `..`
/// segments, slug characters, `/` allowed between segments (branch names).
/// `pub(crate)` for the `[source]` validation in `update_installed` (G2).
pub(crate) fn is_git_ref(git_ref: &str) -> bool {
    !git_ref.is_empty()
        && !git_ref.starts_with('/')
        && !git_ref.ends_with('/')
        && !git_ref
            .split('/')
            .any(|segment| segment.is_empty() || segment == "..")
        && git_ref.split('/').all(is_slug)
}

/// Whether a repository-relative manifest path is safe and well-formed:
/// slug segments, no `..`, no backslash, ends with the theme suffix.
/// `pub(crate)` for the `[source]` validation in `update_installed` (G2).
pub(crate) fn is_manifest_path(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\\')
        && !path.contains("..")
        && path.ends_with(THEME_FILE_SUFFIX)
        && path.split('/').all(is_slug)
}

/// Parse user input into a canonical fetch target (REQ-007).
///
/// Accepted shapes: `owner/repo`, `owner/repo@ref`, bare
/// `https://github.com/owner/repo` URLs, GitHub `blob` URLs, and
/// `raw.githubusercontent.com` URLs. Everything else is rejected with an
/// actionable [`GitHubError::InvalidSpec`], and URL inputs are additionally
/// held to the REQ-009 scheme/host allowlist.
///
/// #149 wires this into the `Themes` picker input; until then it is only
/// exercised by the unit tests below.
#[allow(dead_code)]
pub fn parse_spec(input: &str) -> Result<GitHubSpec, GitHubError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(GitHubError::InvalidSpec(input.trim_end().to_string()));
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return parse_url_spec(trimmed);
    }
    // owner/repo[@ref]
    let (spec_part, git_ref) = match trimmed.split_once('@') {
        Some((_, rest)) if rest.is_empty() => {
            return Err(GitHubError::InvalidSpec(format!(
                "{trimmed:?} has an empty ref after '@'"
            )));
        }
        Some((head, rest)) if !rest.contains('@') => (head, Some(rest)),
        Some(_) => {
            return Err(GitHubError::InvalidSpec(format!(
                "{trimmed:?} contains more than one '@'"
            )));
        }
        None => (trimmed, None),
    };
    let mut segments = spec_part.split('/');
    let (owner, repo) = match (segments.next(), segments.next(), segments.next()) {
        (Some(owner), Some(repo), None) if is_slug(owner) && is_slug(repo) => {
            (owner.to_string(), repo.to_string())
        }
        _ => {
            return Err(GitHubError::InvalidSpec(format!(
                "{trimmed:?} is not owner/repo[@ref]"
            )));
        }
    };
    if let Some(git_ref) = git_ref.as_deref() {
        if !is_git_ref(git_ref) {
            return Err(GitHubError::InvalidSpec(format!(
                "{git_ref:?} is not a usable ref (tag, branch, or SHA)"
            )));
        }
    }
    Ok(GitHubSpec::Repo {
        owner,
        repo,
        git_ref: git_ref.map(str::to_string),
    })
}

/// Parse a `blob` / `raw` / bare-repository URL into a spec.
fn parse_url_spec(url: &str) -> Result<GitHubSpec, GitHubError> {
    let parsed = parse_allowed_url(url)?;
    let segments: Vec<&str> = parsed
        .path_segments()
        .map(|segments| segments.filter(|segment| !segment.is_empty()).collect())
        .unwrap_or_default();
    match parsed.host_str() {
        Some("github.com") => match segments.as_slice() {
            // https://github.com/owner/repo/blob/ref/path/to/file.slate-theme.toml
            [owner, repo, "blob", git_ref, path @ ..]
                if is_slug(owner)
                    && is_slug(repo)
                    && is_slug(git_ref)
                    && is_manifest_path(&path.join("/")) =>
            {
                Ok(GitHubSpec::DirectFile {
                    owner: owner.to_string(),
                    repo: repo.to_string(),
                    git_ref: git_ref.to_string(),
                    path: path.join("/"),
                })
            }
            // https://github.com/owner/repo — a bare repository URL.
            [owner, repo] if is_slug(owner) && is_slug(repo) => Ok(GitHubSpec::Repo {
                owner: owner.to_string(),
                repo: repo.to_string(),
                git_ref: None,
            }),
            _ => Err(GitHubError::InvalidSpec(format!(
                "{url:?} is not a github.com owner/repo or owner/repo/blob/ref/path URL"
            ))),
        },
        Some("raw.githubusercontent.com") => match segments.as_slice() {
            // https://raw.githubusercontent.com/owner/repo/ref/path/to/file.slate-theme.toml
            [owner, repo, git_ref, path @ ..]
                if is_slug(owner)
                    && is_slug(repo)
                    && is_git_ref(git_ref)
                    && is_manifest_path(&path.join("/")) =>
            {
                Ok(GitHubSpec::DirectFile {
                    owner: owner.to_string(),
                    repo: repo.to_string(),
                    git_ref: git_ref.to_string(),
                    path: path.join("/"),
                })
            }
            _ => Err(GitHubError::InvalidSpec(format!(
                "{url:?} is not a raw.githubusercontent.com owner/repo/ref/path URL"
            ))),
        },
        _ => Err(GitHubError::DisallowedHost(
            parsed.host_str().unwrap_or_default().to_string(),
        )),
    }
}

/// The raw content URL of one manifest path at one ref.
pub fn raw_content_url(owner: &str, repo: &str, git_ref: &str, path: &str) -> String {
    format!("https://raw.githubusercontent.com/{owner}/{repo}/{git_ref}/{path}")
}

/// The GitHub Contents API listing URL of a repository directory
/// (`dir = None` = repository root), optionally pinned to a ref.
pub fn contents_api_url(
    owner: &str,
    repo: &str,
    git_ref: Option<&str>,
    dir: Option<&str>,
) -> String {
    let mut url = format!("{API_BASE}/repos/{owner}/{repo}/contents");
    if let Some(dir) = dir {
        url.push('/');
        url.push_str(dir);
    }
    if let Some(git_ref) = git_ref {
        url.push_str("?ref=");
        url.push_str(git_ref);
    }
    url
}

/// The GitHub repository API URL (carries `default_branch`).
pub fn repo_api_url(owner: &str, repo: &str) -> String {
    format!("{API_BASE}/repos/{owner}/{repo}")
}

/// Classify a non-2xx, non-redirect status into an actionable error
/// (REQ-010: distinct messages for 404, rate-limit, and generic failures).
fn status_error(status: u16, retry_after: Option<u64>, url: &str) -> GitHubError {
    match status {
        404 => GitHubError::NotFound(url.to_string()),
        403 | 429 => GitHubError::RateLimited { retry_after },
        _ => GitHubError::Network(format!("HTTP {status} from {url}")),
    }
}

/// One theme discovered in a repository, ready to fetch (REQ-007
/// multi-theme selection list input).
#[derive(Debug, Clone, PartialEq)]
pub struct DiscoveredTheme {
    /// Repository-relative path of the manifest.
    pub path: String,
    /// The canonical fetch target for this manifest.
    pub spec: GitHubSpec,
}

/// Discover the `*.slate-theme.toml` candidates of a spec (design §4).
///
/// For a [`GitHubSpec::Repo`]: list the repository root through the
/// Contents API, falling back to `themes/` when the root holds none; an
/// unpinned ref resolves to the repository default branch (one extra API
/// call). A 404 `themes/` simply means "no such directory". For a
/// [`GitHubSpec::DirectFile`] the spec is its own discovery result — no
/// API call is made.
pub fn discover(
    transport: &dyn HttpTransport,
    spec: &GitHubSpec,
) -> Result<Vec<DiscoveredTheme>, GitHubError> {
    match spec {
        GitHubSpec::DirectFile { path, .. } => Ok(vec![DiscoveredTheme {
            path: path.clone(),
            spec: spec.clone(),
        }]),
        GitHubSpec::Repo {
            owner,
            repo,
            git_ref,
        } => {
            // Filter to valid `*.slate-theme.toml` manifests *before* the
            // emptiness checks (review G1): a realistic repository root
            // holds `README.md` and a `themes/` directory entry, so the
            // raw listing is never empty — checking it first would skip
            // the `themes/` fallback and return `Ok(vec![])`.
            let manifest_paths = |entries: Vec<serde_json::Value>| -> Vec<String> {
                entries
                    .iter()
                    .filter_map(|entry| {
                        let name = entry.get("name")?.as_str()?;
                        let path = entry.get("path")?.as_str()?;
                        if entry.get("type").and_then(|value| value.as_str()) != Some("file") {
                            return None;
                        }
                        if !name.ends_with(THEME_FILE_SUFFIX) || !is_manifest_path(path) {
                            return None;
                        }
                        Some(path.to_string())
                    })
                    .collect()
            };
            let mut paths = manifest_paths(list_contents(
                transport,
                owner,
                repo,
                git_ref.as_deref(),
                None,
            )?);
            if paths.is_empty() {
                match list_contents(transport, owner, repo, git_ref.as_deref(), Some("themes")) {
                    Ok(items) => paths = manifest_paths(items),
                    // A missing themes/ directory is not an error — the
                    // repository simply holds no themes there.
                    Err(GitHubError::NotFound(_)) => {}
                    Err(err) => return Err(err),
                }
            }
            if paths.is_empty() {
                return Err(GitHubError::NoThemesFound);
            }
            let git_ref = match git_ref {
                Some(git_ref) => git_ref.clone(),
                None => default_branch(transport, owner, repo)?,
            };
            let mut found: Vec<DiscoveredTheme> = paths
                .into_iter()
                .map(|path| DiscoveredTheme {
                    spec: GitHubSpec::DirectFile {
                        owner: owner.clone(),
                        repo: repo.clone(),
                        git_ref: git_ref.clone(),
                        path: path.clone(),
                    },
                    path,
                })
                .collect();
            found.sort_by(|left, right| left.path.cmp(&right.path));
            Ok(found)
        }
    }
}

/// List one repository directory through the Contents API.
fn list_contents(
    transport: &dyn HttpTransport,
    owner: &str,
    repo: &str,
    git_ref: Option<&str>,
    dir: Option<&str>,
) -> Result<Vec<serde_json::Value>, GitHubError> {
    let url = contents_api_url(owner, repo, git_ref, dir);
    let response = get_with_redirects(transport, &url)?;
    let value: serde_json::Value = serde_json::from_slice(&response.body).map_err(|err| {
        GitHubError::Network(format!("malformed Contents API response from {url}: {err}"))
    })?;
    match value {
        serde_json::Value::Array(items) => Ok(items),
        // A directory holding a single entry can come back as a bare object.
        serde_json::Value::Object(_) => Ok(vec![value]),
        _ => Ok(Vec::new()),
    }
}

/// Resolve a repository's default branch (one API call; design's
/// "minimize API calls" budget: at most two per repository install).
pub fn default_branch(
    transport: &dyn HttpTransport,
    owner: &str,
    repo: &str,
) -> Result<String, GitHubError> {
    let url = repo_api_url(owner, repo);
    let response = get_with_redirects(transport, &url)?;
    let value: serde_json::Value = serde_json::from_slice(&response.body)
        .map_err(|err| GitHubError::Network(format!("malformed repository response: {err}")))?;
    value
        .get("default_branch")
        .and_then(|value| value.as_str())
        .filter(|branch| !branch.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            GitHubError::Network(format!(
                "repository {owner}/{repo} reports no default_branch"
            ))
        })
}

/// A fetched and validated theme plus its original manifest text (the
/// installer records `[source]` against the exact bytes it fetched).
#[derive(Debug, Clone, PartialEq)]
pub struct FetchedTheme {
    /// The validated theme.
    pub theme: Theme,
    /// The manifest text exactly as fetched (pre-`[source]` injection).
    pub text: String,
}

/// Fetch and validate the manifest of a spec (REQ-007).
///
/// A [`GitHubSpec::Repo`] is discovered first: exactly one candidate is
/// fetched directly; several candidates come back as
/// [`GitHubError::MultipleThemes`] so the UI can present the selection list
/// before any file is written. Every hop — initial URL and each redirect —
/// is re-validated against the https + allowlist rules (REQ-009), at most
/// [`MAX_REDIRECTS`] redirects are followed, and every response is capped at
/// [`MAX_THEME_BYTES`].
pub fn fetch_theme(
    transport: &dyn HttpTransport,
    spec: &GitHubSpec,
) -> Result<FetchedTheme, GitHubError> {
    match spec {
        GitHubSpec::DirectFile {
            owner,
            repo,
            git_ref,
            path,
        } => {
            let url = raw_content_url(owner, repo, git_ref, path);
            let response = get_with_redirects(transport, &url)?;
            parse_fetched(&response)
        }
        GitHubSpec::Repo {
            owner,
            repo,
            git_ref,
        } => {
            let pinned = GitHubSpec::Repo {
                owner: owner.clone(),
                repo: repo.clone(),
                git_ref: git_ref.clone(),
            };
            let found = discover(transport, &pinned)?;
            match found.as_slice() {
                [single] => fetch_theme(transport, &single.spec),
                [] => Err(GitHubError::NoThemesFound),
                many => Err(GitHubError::MultipleThemes(many.to_vec())),
            }
        }
    }
}

/// GET `url` with the REQ-009 redirect discipline: validate the URL, fetch,
/// and on a 3xx re-validate the resolved `Location` and follow — at most
/// [`MAX_REDIRECTS`] hops. The defensive size cap re-checks the transport's
/// streaming abort so an oversized body can never slip through.
fn get_with_redirects(
    transport: &dyn HttpTransport,
    url: &str,
) -> Result<HttpResponse, GitHubError> {
    let mut current = url.to_string();
    let mut hops = 0usize;
    loop {
        validate_url(&current)?;
        let response = transport.get(&current, MAX_THEME_BYTES, REQUEST_TIMEOUT)?;
        match response.status {
            200..=299 => {
                if response.body.len() > MAX_THEME_BYTES {
                    return Err(GitHubError::TooLarge {
                        limit_bytes: MAX_THEME_BYTES,
                    });
                }
                return Ok(response);
            }
            301 | 302 | 303 | 307 | 308 => {
                hops += 1;
                if hops > MAX_REDIRECTS {
                    return Err(GitHubError::TooManyRedirects);
                }
                let location = response
                    .location
                    .as_deref()
                    .map(str::trim)
                    .filter(|location| !location.is_empty())
                    .ok_or_else(|| {
                        GitHubError::Network(format!(
                            "redirect with no Location header from {current}"
                        ))
                    })?;
                let base = url::Url::parse(&current).map_err(|err| {
                    GitHubError::Network(format!("unparseable URL {current:?}: {err}"))
                })?;
                current = base
                    .join(location)
                    .map_err(|err| {
                        GitHubError::Network(format!(
                            "unresolvable redirect target {location:?}: {err}"
                        ))
                    })?
                    .to_string();
            }
            status => return Err(status_error(status, response.retry_after, &current)),
        }
    }
}

/// Turn a capped 2xx response body into a validated theme.
fn parse_fetched(response: &HttpResponse) -> Result<FetchedTheme, GitHubError> {
    let text = String::from_utf8(response.body.clone()).map_err(|err| {
        GitHubError::InvalidTheme(vec![format!("theme file is not valid UTF-8: {err}")])
    })?;
    let theme = Theme::from_toml(&text).map_err(GitHubError::InvalidTheme)?;
    Ok(FetchedTheme { theme, text })
}

/// The production HTTPS transport (REQ-009). The only code in this module
/// that opens a socket; issue #149 wires it into the `Themes` picker, so it
/// stays `allow(dead_code)` until then.
///
/// Redirects are disabled at the agent level (`redirects(0)`) so every hop
/// comes back as a plain response for [`get_with_redirects`] to re-validate;
/// 4xx/5xx statuses are unwrapped from `ureq::Error::Status` and returned as
/// `Ok` so [`status_error`] stays the single classification point.
#[allow(dead_code)]
pub struct UreqTransport;

#[allow(dead_code)]
impl HttpTransport for UreqTransport {
    fn get(
        &self,
        url: &str,
        max_bytes: usize,
        timeout: Duration,
    ) -> Result<HttpResponse, GitHubError> {
        let agent = ureq::AgentBuilder::new()
            .timeout(timeout)
            .redirects(0)
            .build();
        let response = match agent.get(url).call() {
            Ok(response) => response,
            Err(ureq::Error::Status(_, response)) => response,
            Err(err) => return Err(classify_transport_error(err)),
        };
        let location = response
            .header("location")
            .map(|location| location.to_string());
        let retry_after = response
            .header("retry-after")
            .and_then(|value| value.trim().parse::<u64>().ok());
        let status = response.status();
        let body = read_capped(response.into_reader(), max_bytes)?;
        Ok(HttpResponse {
            status,
            location,
            retry_after,
            body,
        })
    }
}

/// Map a ureq transport failure onto the REQ-010 error vocabulary: ureq
/// surfaces timeouts as `ErrorKind::Io` with an `io::ErrorKind::TimedOut`
/// source; everything else is a network failure carrying ureq's message.
fn classify_transport_error(err: ureq::Error) -> GitHubError {
    match err {
        ureq::Error::Transport(transport) => {
            let timed_out = transport
                .source()
                .and_then(|source| source.downcast_ref::<std::io::Error>())
                .is_some_and(|io| io.kind() == std::io::ErrorKind::TimedOut);
            if timed_out {
                GitHubError::Timeout
            } else {
                GitHubError::Network(transport.message().unwrap_or("transport error").to_string())
            }
        }
        ureq::Error::Status(code, _) => GitHubError::Network(format!("HTTP {code}")),
    }
}

/// Stream `reader` to the end, aborting as soon as one byte past `max_bytes`
/// arrives (REQ-009 "streaming abort" — no unbounded buffering).
fn read_capped(mut reader: impl Read, max_bytes: usize) -> Result<Vec<u8>, GitHubError> {
    let mut body = Vec::new();
    reader
        .by_ref()
        .take(max_bytes.saturating_add(1) as u64)
        .read_to_end(&mut body)
        .map_err(|err| {
            if err.kind() == std::io::ErrorKind::TimedOut {
                GitHubError::Timeout
            } else {
                GitHubError::Network(format!("response body read failed: {err}"))
            }
        })?;
    if body.len() > max_bytes {
        return Err(GitHubError::TooLarge {
            limit_bytes: max_bytes,
        });
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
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
            parse_spec(
                "https://github.com/janedoe/nord-slate/blob/v1/themes/nord.slate-theme.toml"
            )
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
            parse_spec(
                "https://raw.githubusercontent.com/o/r/main/../../etc/passwd.slate-theme.toml"
            ),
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
        let transport =
            MockTransport::new(|url| match url {
                "https://api.github.com/repos/o/r/contents?ref=main" => Ok(contents_listing(&[])),
                "https://api.github.com/repos/o/r/contents/themes?ref=main" => Ok(
                    contents_listing(&[file_entry("themes/nord.slate-theme.toml")]),
                ),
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
        let transport =
            MockTransport::new(|url| match url {
                "https://api.github.com/repos/o/r/contents?ref=main" => Ok(contents_listing(&[
                    file_entry("README.md"),
                    serde_json::json!({ "name": "themes", "path": "themes", "type": "dir" }),
                    file_entry("LICENSE"),
                ])),
                "https://api.github.com/repos/o/r/contents/themes?ref=main" => Ok(
                    contents_listing(&[file_entry("themes/nord.slate-theme.toml")]),
                ),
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
}
