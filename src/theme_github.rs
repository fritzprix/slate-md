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

use std::{fmt, time::Duration};

use crate::theme::Theme;
use crate::theme_manage::THEME_FILE_SUFFIX;

#[cfg(test)]
mod tests;
mod transport;

// Keep every `crate::theme_github::…` consumer path working after the
// move-only split (issue #225): the HTTP boundary lives in `transport`.
pub use transport::{HttpResponse, HttpTransport, UreqTransport};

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
