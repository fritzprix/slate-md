# Theme Customization & Sharing — Design Document

- **Status**: Confirmed
- **Feature slug**: `theme-customization`
- **Date**: 2026-12-27
- **Companion SSOT**: [SPEC.md](SPEC.md) · [MILESTONES.md](MILESTONES.md)

---

## Architecture & Components

The feature extends `slate-md`'s existing layered architecture: **pure-logic core modules** (no GPUI dependency, unit-tested offline) beneath **GPUI shell/UI modules** (`src/app/`, verified with headless structural UI tests).

```mermaid
flowchart TD
    subgraph UI["GPUI Shell (src/app/)"]
        TM["theme_menu.rs (Themes Picker + GitHub Install)"]
        SP["settings_panel.rs (Settings Panel)"]
        TC["theme_customizer.rs (Right-Side Live Editor + Conflict Banner)"]
        APP["app.rs (Active Theme, Repaint, Watcher Wiring)"]
    end

    subgraph Core["Pure-Logic Core (src/)"]
        TH["theme.rs (Schema v1/v2, Typography, Meta, Source, Validation)"]
        TMG["theme_manage.rs (Atomic Write, Import, Export, Rescan, Update)"]
        TW["theme_watch.rs (Debounced Watcher + Self-Write Filter + Conflict Logic)"]
        GH["theme_github.rs (Spec Parser, Allowlist, HttpTransport Trait, Discovery)"]
    end

    subgraph Surfaces["Rendered Surfaces"]
        PV["markdown_render/ (Preview Palette + Typography)"]
        ED["editor_theme.rs (Editor Colors + Mono Font)"]
        CH["chrome.rs (Chrome Palette)"]
    end

    TM --> TC
    SP --> TC
    TM --> GH
    TC --> TH
    TC --> TMG
    GH --> TH
    GH --> TMG
    TW --> TMG
    TW --> APP
    APP --> PV
    APP --> ED
    APP --> CH
```

### Component-to-Requirement Mapping

| Component | Path | Responsibility | Satisfies |
|---|---|---|---|
| **Theme Schema & Typography Resolver** | `src/theme.rs` | Parse/validate `schema = 1` & `schema = 2`, `[meta]`, `[typography]`, `[source]`, numeric bounds, SemVer checks, system font fallback resolution, WCAG contrast warnings. | `REQ-001`, `REQ-002`, `REQ-010` |
| **Surface Typography Wiring** | `src/markdown_render/`, `src/editor_theme.rs`, `src/app/preview_view.rs` | Apply resolved `ResolvedTypography` (`body_font`, `heading_font`, `mono_font`, `body_size_px`, `line_height`) to preview elements and editor font configuration. | `REQ-002` |
| **Theme File Manager** | `src/theme_manage.rs` | Atomic temp-file + rename writes (`write_theme_atomic`), preserve/inject `[source]`, in-place update by ID, safe-ID path validation, OS reveal/open helpers. | `REQ-001`, `REQ-003`, `REQ-004`, `REQ-008`, `REQ-009` |
| **Live Theme Customizer UI** | `src/app/theme_customizer.rs` | Right-side non-modal editor panel (color pickers/hex inputs, typography controls, variant switcher, live WCAG contrast badges, meta fields, Save/Cancel/Reset, conflict banner). | `REQ-003`, `REQ-004`, `REQ-006`, `REQ-010` |
| **Themes Picker & Settings Integration** | `src/app/theme_menu.rs`, `src/app/settings_panel.rs` | Add `Edit` / `Duplicate & Edit`, `Open Themes Folder`, `Install from GitHub…`, `Update` (for sourced themes), and Settings `Customize…` entry point. | `REQ-004`, `REQ-007`, `REQ-008` |
| **Hot-Reload Watcher & Conflict State** | `src/theme_watch.rs`, `src/app.rs` | Debounced `<config>/themes/` watcher, self-write content-hash suppression, auto-repaint on clean external change, conflict signal when customizer is dirty, resilient fallback on invalid external edits. | `REQ-005`, `REQ-006`, `REQ-010` |
| **GitHub Theme Installer** | `src/theme_github.rs` | Parse `owner/repo`, `owner/repo@ref`, and GitHub blob/raw URLs; enforce HTTPS + domain allowlist + 256 KiB cap + 10s timeout; discover single/multi `.slate-theme.toml` files via injectable `HttpTransport` trait; return validated `Theme` + `ThemeSource`. | `REQ-007`, `REQ-008`, `REQ-009`, `REQ-010` |

---

## Data / Interface Contracts

### 1. Theme Manifest v2 TOML Contract (`src/theme.rs`)

`schema = 1` continues to parse identically. `schema = 2` allows the optional `[meta]`, `[typography]`, and `[source]` tables:

```toml
schema = 2
id = "nord-slate"
name = "Nord Slate"

[meta] # optional
author = "Jane Doe"
version = "1.0.0"                # SemVer (MAJOR.MINOR.PATCH)
description = "Calm Arctic palette for long-form Markdown."
license = "MIT"
homepage = "https://github.com/janedoe/nord-slate-theme"
repository = "https://github.com/janedoe/nord-slate-theme"
min_slate_version = "0.5.0"      # optional SemVer; newer → non-blocking warning
tags = ["dark", "nord", "low-contrast"]

[typography] # optional; applies across variants unless omitted (falls back to built-in)
body_font = "Inter"              # system-installed font family
heading_font = "Merriweather"    # system-installed font family
mono_font = "JetBrains Mono"     # system-installed font family
body_size_px = 16.0              # valid range: 11.0..=28.0
line_height = 1.6                # valid range: 1.1..=2.2

[source] # optional; written automatically by GitHub installer
provider = "github"
repo = "janedoe/nord-slate-theme"
ref = "v1.0.0"                   # optional pinned tag/branch/SHA
path = "nord-slate.slate-theme.toml"

[light]                          # optional if [dark] is present
[light.preview]
# ... existing 12 color keys
[light.chrome]
# ... existing 13 color keys
[light.editor]
# ... existing 8 color keys
[light.syntax]
# ... existing semantic syntax keys

[dark]                           # optional if [light] is present
# ... same 4 optional blocks
```

**Validation & Error Behavior**:
- `schema`: must be `1` or `2`. If `schema == 1` and `[meta]`/`[typography]`/`[source]` are present, reject with a clear hint (`"requires schema = 2"`).
- `id`: non-empty, ASCII slug safe as a filename (`^[a-z0-9][a-z0-9_-]*$` or existing `is_safe_id` rules; rejects `/`, `\`, `.`, `..`).
- `typography.body_size_px`: if present, must be finite and within `11.0..=28.0`.
- `typography.line_height`: if present, must be finite and within `1.1..=2.2`.
- `meta.version` / `meta.min_slate_version`: if present, validated as SemVer (`MAJOR.MINOR.PATCH` with optional pre-release).
- Font availability check: queries system font database (reusing `fontdb` / GPUI text system); missing family is **not** a schema error — resolves to built-in default and emits `ValidationWarning::MissingFont { field, requested, fallback }`.
- `#[serde(deny_unknown_fields)]` remains active on all structs to catch typos immediately.

### 2. Live Customizer Draft Contract (`src/app/theme_customizer.rs`)

```rust
pub(crate) struct CustomizerState {
    pub(crate) theme_id: String,
    pub(crate) file_path: PathBuf,
    pub(crate) original: Theme,        // snapshot at open / last save (for Cancel)
    pub(crate) draft: Theme,           // live edited copy
    pub(crate) dirty: bool,
    pub(crate) edit_variant: VariantKind,
    pub(crate) external_conflict: Option<ExternalChange>,
    pub(crate) last_saved_hash: Option<[u8; 32]>, // suppresses self-write watcher bounce
}
```

- **Live preview**: every draft mutation updates the active theme slot and triggers repaint without touching `theme-state.toml` or disk (mirroring the existing hover-preview mechanism in `theme_menu.rs`).
- **Save**: validates `draft` → writes atomically via `write_theme_atomic` → records SHA-256 in `last_saved_hash` → updates `original = draft.clone()`, `dirty = false`, `external_conflict = None` → persists `theme-state.toml`.
- **Cancel**: restores `original` into the active theme slot, triggers repaint, closes panel.

### 3. Hot-Reload & Conflict Contract (`src/theme_watch.rs`)

- Watches `<config>/themes/` using a background file watcher (debounced 200ms) emitting `WatchEvent::Changed(PathBuf)` / `WatchEvent::Removed(PathBuf)` to the GPUI foreground loop.
- **Self-write suppression**: computes SHA-256 of changed file; if it matches `CustomizerState::last_saved_hash`, ignore the event.
- **Decision matrix**:
  - Customizer closed or editing a different theme → rescan & if active theme changed: apply if valid; on invalid TOML, keep last valid active theme and show non-blocking error toast.
  - Customizer open on same theme & `dirty == false` → reload `original` and `draft` cleanly if valid (or show inline error if invalid).
  - Customizer open on same theme & `dirty == true` → set `external_conflict = Some(...)` and render conflict banner (`Reload from Disk` / `Keep My Edits`); never overwrite `draft`.

### 4. GitHub Installer Contract (`src/theme_github.rs`)

```rust
pub enum GitHubSpec {
    Repo { owner: String, repo: String, git_ref: Option<String> },
    DirectFile { owner: String, repo: String, git_ref: String, path: String },
}

pub trait HttpTransport: Send + Sync {
    fn get(&self, url: &str, max_bytes: usize, timeout: Duration) -> Result<HttpResponse, GitHubError>;
}

pub enum GitHubError {
    InvalidSpec(String),
    DisallowedHost(String),
    NonHttps(String),
    NotFound(String),
    RateLimited { retry_after: Option<u64> },
    Timeout,
    TooLarge { limit_bytes: usize },
    Network(String),
    InvalidTheme(Vec<String>),
    NoThemesFound,
}
```

- **Allowlisted hosts**: `github.com`, `api.github.com`, `raw.githubusercontent.com` (scheme must be `https`). Redirect targets are re-validated against the same allowlist before following (max 3 redirects).
- **Discovery order for `Repo { owner, repo, git_ref }`**:
  1. Query GitHub Contents API (`https://api.github.com/repos/{owner}/{repo}/contents` with optional `?ref={ref}`) to list root `*.slate-theme.toml` (and `themes/*.slate-theme.toml` if root has none).
  2. If 1 file found → fetch raw content directly, validate via `Theme::from_toml`, return `InstallCandidate`.
  3. If >1 files found → return `Vec<DiscoveredTheme>` so the UI lets the user pick which theme(s) to install.
  4. If 0 files found → return `GitHubError::NoThemesFound`.
- **Direct file URL** (`blob` or `raw.githubusercontent.com`): bypasses Contents API (zero API rate-limit cost), fetches raw file directly (cap: `256 * 1024` bytes, timeout: `10s`), validates via `Theme::from_toml`.
- **Install & Update**:
  - **Install**: injects `[source]`, resolves `unique_id` on collision, writes atomically to `<config>/themes/<id>.slate-theme.toml`.
  - **Update**: reads `[source]` from existing local theme, re-fetches exact `(repo, ref, path)`, validates, preserves local `id`, and atomically replaces `<config>/themes/<id>.slate-theme.toml`.

---

## Key Trade-offs

| Decision | Chosen Approach | Rejected Alternative | Rationale |
|---|---|---|---|
| **Manifest packaging** | Single-file `.slate-theme.toml` (`schema = 2`) | Multi-file directory (`manifest.toml` + `theme.toml` + assets) | Keeps import/export/sharing frictionless (one file to copy, inspect, or link) and stays 100% compatible with existing `schema = 1` files. |
| **Font customization** | System-installed font family names with graceful fallback | Bundled `.ttf`/`.otf` assets inside theme packages | Avoids binary downloads, font licensing pitfalls, and bloated theme packages while covering the vast majority of desktop font customization needs. |
| **Customizer layout** | Right-side live panel next to document | Modal dialog or full-page settings view | Users must see how color and typography tweaks look on their actual Markdown document in real time. |
| **HTTP testability** | Injectable `HttpTransport` trait in `theme_github.rs` | Hardcoded HTTP client calls inside UI handlers | Guarantees deterministic, 100% offline `cargo test` coverage for every GitHub edge case (404, 403/429 rate-limit, redirects, oversized responses, timeouts). |
| **External conflict handling** | Explicit Reload / Keep banner when dirty | Silent last-write-wins | Prevents accidental loss of unsaved in-app edits or external editor changes. |

---

## Production Readiness

### Security
- **Opt-in network**: No network calls outside explicit `Install from GitHub…` / `Update` user clicks.
- **SSRF & redirect protection**: Strict `https` + host allowlist (`github.com`, `api.github.com`, `raw.githubusercontent.com`) enforced on initial URL and every redirect hop.
- **Bounded I/O**: Hard 256 KiB cap on theme files (streaming read aborts as soon as limit is exceeded) and 10s request timeout.
- **Declarative-only**: Strict `serde(deny_unknown_fields)` TOML parsing + `is_safe_id` filename sanitization; no code execution, no symlinks, no arbitrary file writes outside `<config>/themes/`.

### Recovery & Resilience
- **Atomic writes**: Temp sibling + rename prevents torn files on crash or concurrent watcher reads.
- **Graceful degradation**: Invalid external edits keep the last valid active theme rendered; missing system fonts fall back to defaults with a non-blocking notice; failed GitHub updates leave the existing local file untouched.

### Observability
- User-facing non-blocking toasts and inline validation banners for all error and warning states.
- Structured stderr/app-log diagnostics for watcher errors and GitHub HTTP failures (status code, error kind, host — never logging auth headers or user-local paths unnecessarily).

### Migration & Rollout
- Zero-migration upgrade: existing `schema = 1` user themes and `theme-state.toml` work out of the box.
- When a user edits and saves a `schema = 1` theme in the customizer and adds `[meta]` or `[typography]`, `schema` is cleanly upgraded to `2` on save.

---

## Verification & Test Strategy

| Requirement | Verification Method |
|---|---|
| `REQ-001` | Unit tests in `src/theme.rs`: `schema = 1` regression corpus, `schema = 2` round-trip, `[meta]`/`[source]` validation, invalid SemVer/unknown-field rejection, `min_slate_version` warning. |
| `REQ-002` | Unit tests in `src/theme.rs` (typography bounds, defaults, missing-font warning) + headless UI test verifying preview/editor typography updates on theme switch. |
| `REQ-003` | Headless UI tests in `src/app/headless_tests.rs`: open customizer, mutate color & typography, assert live preview update, assert Cancel reverts cleanly with zero disk writes, assert Save writes atomically and persists. |
| `REQ-004` | Headless UI tests: open customizer from both `Themes` picker and `Settings` panel; verify `Duplicate & Edit` on Built-in creates a new copy; verify mutually exclusive menus close. |
| `REQ-005` | Unit + integration tests in `src/theme_watch.rs` & headless tests: debounced reload on valid external write, fallback preservation + error surface on invalid external write, self-write hash suppression. |
| `REQ-006` | Unit + headless UI tests: trigger external file change while customizer `dirty == true`, assert conflict banner appears, test both `Reload from Disk` and `Keep My Edits` paths. |
| `REQ-007` | Unit tests in `src/theme_github.rs` with mock `HttpTransport`: `owner/repo`, `owner/repo@ref`, `blob` URL, `raw` URL, multi-theme discovery, ID collision suffixing, invalid TOML rejection. |
| `REQ-008` | Unit tests in `src/theme_github.rs` & `src/theme_manage.rs`: `[source]` persistence on install, manual Update replaces file in place keeping local ID, failed Update preserves existing file. |
| `REQ-009` | Unit tests in `src/theme_github.rs`: reject `http://`, reject non-GitHub hosts, reject cross-host redirect, abort >256 KiB payload, handle timeout, reject path-traversal `id`. |
| `REQ-010` | Full `cargo test` run offline verifying all error message mappings, WCAG contrast warnings, and headless UI flows. |
