# Theme Customization & Sharing — Specification

- **Status**: Confirmed
- **Feature slug**: `theme-customization`
- **Date**: 2026-12-27
- **Repository**: `slate-md` (brownfield extension of `designs/theme-plugin/design.md` v0.6)

---

## Problem & Goal

### Problem

`slate-md` already supports user themes as validated TOML files (`<config>/themes/<id>.slate-theme.toml`, `schema = 1`) with built-in duplication, import, export, delete, rescan, and hover preview. However, customizing and sharing themes today has three major friction points:

1. **No in-app customization workflow**: Users must duplicate a built-in theme, locate `<config>/themes/` manually on disk, hand-edit hex codes in an external editor, and click `Rescan` to see changes.
2. **Colors only — no typography control**: `schema = 1` covers only color palettes (`preview`, `chrome`, `editor`, `syntax`); users cannot customize font families, body font size, or line height.
3. **No standardized sharing or direct installation**: Theme files lack standard metadata (`author`, `version`, `description`, `license`, `repository`, `min_slate_version`, `tags`), and sharing a theme requires manual file downloads and local imports rather than installing directly from a GitHub repository.

### Goal

Deliver a **hybrid theme customization and sharing system** that preserves `slate-md`'s offline-first, single-file TOML architecture while adding:

- A backward-compatible **Theme Manifest v2** (`schema = 2`) with standard sharing metadata, typography settings, and installation provenance;
- An **in-app live Theme Customizer** in a right-side panel alongside the active document;
- **Automatic hot-reload** with safe conflict handling when `.slate-theme.toml` files are edited externally;
- **Opt-in GitHub installation and manual updates** with strict domain, size, timeout, and declarative-only security guardrails.

---

## Requirements

### REQ-001: Standardized Theme Manifest (`schema = 2`) with `schema = 1` Backward Compatibility

`slate-md` shall standardize the single-file `<id>.slate-theme.toml` format as a shareable theme manifest by supporting `schema = 2` while remaining 100% backward-compatible with existing `schema = 1` files.

- `schema = 2` adds optional top-level `[meta]`, `[typography]`, and `[source]` tables alongside the existing `id`, `name`, `[light]`, and `[dark]` tables.
- `[meta]` optional fields: `author`, `version` (SemVer string), `description`, `license`, `homepage`, `repository`, `min_slate_version` (SemVer string), `tags` (`Vec<String>`).
- Unknown schema versions (e.g., `schema = 0` or `schema = 99`) and unknown fields within known tables are rejected with field-path error messages.

**Acceptance Criteria**
- [ ] All existing valid `schema = 1` `.slate-theme.toml` files load, validate, apply, and export identically without modification.
- [ ] Valid `schema = 2` files with any combination of `[meta]`, `[typography]`, and `[source]` parse, validate, serialize round-trip, and preserve existing color resolution fallbacks.
- [ ] Invalid `version` / `min_slate_version` strings, missing/unsupported `schema` integers, or unknown keys fail validation with actionable field-path errors (e.g., `meta.version: ...`).
- [ ] A theme declaring `min_slate_version` newer than the running app surfaces a non-blocking compatibility warning (never panics or crashes).

### REQ-002: Typography Customization & System Font Fallback

Themes shall optionally customize document and editor typography via `[typography]` in `.slate-theme.toml`.

- Supported optional keys: `body_font` (string), `heading_font` (string), `mono_font` (string), `body_size_px` (f32, bounded e.g. `11.0..=28.0`), `line_height` (f32, bounded e.g. `1.1..=2.2`).
- Font values reference **system-installed font families** only (no bundled font binaries).
- Resolved typography applies to the Markdown preview (body, headings, inline/fenced code) and source editor (mono font / size), while respecting existing reading-width presets.

**Acceptance Criteria**
- [ ] Setting `body_font`, `heading_font`, `mono_font`, `body_size_px`, or `line_height` updates the rendered preview and source editor immediately upon applying the theme.
- [ ] Omitted `[typography]` or omitted individual keys fall back to the built-in default typography.
- [ ] Out-of-range numeric values (`body_size_px` or `line_height`) fail validation with explicit range errors.
- [ ] Specifying a font family not installed on the host OS degrades gracefully to the built-in/system fallback font without crashing and reports a non-blocking fallback notice in the customizer/validation summary.

### REQ-003: In-App Live Theme Customizer Panel

Users shall be able to customize a user theme directly inside `slate-md` through a right-side live editing panel while viewing the open document beside it.

- The customizer edits the active variant (`Light` / `Dark`, toggleable inside the panel) across color groups (`preview`, `chrome`, `editor`, `syntax`), `[typography]`, and `[meta]` (name/author/description/version).
- Every edit previews **live** on the open document and app chrome without writing to disk until the user clicks **Save**.
- Clicking **Cancel** (or dismissing without saving) restores the previously committed theme state completely without writing to disk or `theme-state.toml`.
- Clicking **Save** validates the draft, writes `<id>.slate-theme.toml` atomically, commits the active theme, and keeps the document responsive.
- Built-in themes cannot be overwritten in place; editing a built-in theme first creates an editable user copy (`Duplicate & Edit`).

**Acceptance Criteria**
- [ ] Editing any color (hex input / swatches) or typography control updates the live window immediately while the document remains visible beside the panel.
- [ ] Cancelling after edits reverts all surfaces (chrome, editor, syntax, preview, typography) to the pre-edit state and leaves the `.slate-theme.toml` file untouched.
- [ ] Saving writes a valid `.slate-theme.toml` atomically and persists across app restarts.
- [ ] Live WCAG AA contrast warnings (`ink`/`bg`, `code_ink`/`code_bg`, `accent`/`bg`) display inline as non-blocking warnings while editing and never block saving.
- [ ] Attempting to edit a built-in theme creates a unique user copy (e.g., `builtin-light-2`) and opens that copy in the customizer.

### REQ-004: Customizer Entry Points & External File Access

The customization workflow shall integrate cleanly into existing `Themes` picker and `⚙ Settings` panel controls, while also offering one-click access to the underlying TOML files.

- `Themes` picker provides `Edit` for user themes, `Duplicate & Edit` for built-in themes, and `Open Themes Folder` / `Open in External Editor` actions.
- `⚙ Settings` panel provides a `Customize…` button next to the active theme section that opens the right-side customizer panel.
- Opening the customizer closes mutually exclusive overlay menus (`Themes`, `File`, `PDF`, context menu).

**Acceptance Criteria**
- [ ] Users can launch the customizer from both the `Themes` picker and the `⚙ Settings` panel.
- [ ] Clicking `Open Themes Folder` (or `Edit TOML`) reveals/opens `<config>/themes/` or the selected `.slate-theme.toml` using the OS default handler (creating the directory if absent).
- [ ] Opening the customizer dismisses open popovers/menus cleanly without focus traps.

### REQ-005: Automatic Hot-Reload of User Theme Files

`slate-md` shall watch `<config>/themes/` for external modifications to `*.slate-theme.toml` files and reload them automatically without requiring manual `Rescan`.

- File-system events are debounced (e.g., 150–300ms) so rapid multi-event writes from external editors settle before parsing.
- When the currently active user theme file is modified externally (and the in-app customizer does not hold unsaved edits for that theme), `slate-md` re-parses, validates, and repaints all surfaces automatically.
- When an externally edited file contains invalid TOML or schema errors, `slate-md` keeps the last valid active theme applied and surfaces a non-blocking error toast/status message.

**Acceptance Criteria**
- [ ] Modifying the active `<id>.slate-theme.toml` in an external editor updates the running app's colors and typography automatically within 1 second after save.
- [ ] Adding or deleting a `*.slate-theme.toml` file in `<config>/themes/` updates the theme list on next open (and falls back to Built-in if the active theme file was deleted).
- [ ] Introducing a syntax or schema error into the active theme file does not crash or blank the UI; the previous valid theme stays rendered and an error message identifies the failing field/line.

### REQ-006: Dirty-Editor External Conflict Handling

When the in-app customizer is open with unsaved changes (`dirty == true`) and the underlying `.slate-theme.toml` file changes on disk, `slate-md` shall never silently overwrite either the user's in-app edits or the external file.

- An inline conflict banner appears at the top of the customizer panel offering two explicit choices: **Reload from Disk** (discards in-app draft and loads disk version) or **Keep My Edits** (retains in-app draft; saving later writes the draft to disk).

**Acceptance Criteria**
- [ ] External modification while the customizer has unsaved changes triggers the conflict banner and preserves the in-app draft untouched.
- [ ] Clicking **Reload from Disk** replaces the draft with the external file's contents and clears the conflict banner and dirty flag.
- [ ] Clicking **Keep My Edits** dismisses the conflict banner while keeping the draft dirty; subsequent **Save** persists the draft.
- [ ] External modification while the customizer is open with *no* unsaved changes (`dirty == false`) reloads cleanly without showing a conflict banner.

### REQ-007: GitHub Theme Installation (Single & Multi-Theme Repositories, `@ref`, Direct URLs)

Users shall be able to install shared themes directly from GitHub via an **"Install from GitHub…"** flow in the `Themes` picker.

- Supported input formats:
  1. `owner/repo` — resolves default branch and searches for `slate-theme.toml` or `*.slate-theme.toml` at repository root (or `themes/*.slate-theme.toml`).
  2. `owner/repo@ref` — pins to a specific tag, branch, or commit SHA.
  3. Direct GitHub `blob` or `raw.githubusercontent.com` URL pointing to a `.slate-theme.toml` file.
- When a repository contains multiple valid `.slate-theme.toml` files, the UI presents a selection list so the user can choose one (or more) to install.
- Installation validates the downloaded TOML via the same strict schema pipeline as local `import`, resolves ID collisions with numeric suffixes (`nord` → `nord-2`), writes atomically into `<config>/themes/`, and offers immediate activation.

**Acceptance Criteria**
- [ ] `owner/repo`, `owner/repo@ref`, GitHub `blob` URLs, and `raw.githubusercontent.com` URLs all parse into canonical fetch targets.
- [ ] A single-theme repository installs directly after validation and appears immediately in the `Themes` picker.
- [ ] A multi-theme repository presents a selectable list of discovered themes before writing any file.
- [ ] ID collisions assign a unique numeric suffix without overwriting an existing user theme.
- [ ] Invalid remote TOML files are rejected with field-path errors and leave `<config>/themes/` unchanged.

### REQ-008: Installed Theme Source Tracking & Manual Update

Themes installed from GitHub shall record their origin in an optional `[source]` table so users can manually update them later.

- `[source]` optional fields: `provider` (`"github"`), `repo` (`"owner/repo"`), `r#ref` (`ref` in TOML, optional pinned ref), `path` (repo-relative path to the `.slate-theme.toml` file).
- In the `Themes` picker, themes carrying a valid GitHub `[source]` expose a manual **Update** action that re-fetches from the recorded source, validates the new file, and atomically replaces the local file if valid (keeping the local theme ID intact).
- Updates are **strictly manual** (never automatic background polling).

**Acceptance Criteria**
- [ ] Installing a theme from GitHub records `[source]` metadata in the installed `.slate-theme.toml` (preserving all theme content).
- [ ] Clicking **Update** on a GitHub-installed theme fetches the latest file from the recorded `repo` / `ref` / `path`, validates it, and updates the local file atomically without duplicating the theme ID.
- [ ] If an update fails (network error or invalid remote schema), the existing local theme file remains intact and an error message is shown.

### REQ-009: Opt-In Network Boundary, Domain Allowlist, and Security Guardrails

GitHub theme installation shall preserve `slate-md`'s offline-first security posture.

- **Zero background network traffic**: No HTTP request is ever made on app startup, theme switching, rescan, or normal editing; network calls occur exclusively upon explicit user click of **Install** or **Update**.
- **Strict domain & protocol allowlist**: Only `https://` requests to `github.com`, `api.github.com`, and `raw.githubusercontent.com` are permitted; redirects to non-allowlisted hosts or plain `http://` are rejected.
- **Resource bounds**: Enforce a hard response size limit (**256 KiB** per theme file, bounded metadata response size) and a network timeout (**10 seconds**).
- **Declarative-only enforcement**: Only pure `.slate-theme.toml` data parsed by `Theme::from_toml` is accepted; scripts, binaries, symlinks, and path-traversal IDs are rejected.

**Acceptance Criteria**
- [ ] Non-HTTPS URLs and non-GitHub domains (including via HTTP redirects) are rejected before reading the response body.
- [ ] Responses exceeding 256 KiB or taking longer than 10 seconds abort cleanly with a clear error message and write no partial files.
- [ ] Safe-ID and atomic-write checks prevent path traversal (`../`, `/`, `\`) from remote `id` fields.
- [ ] No network module is invoked during startup, theme selection, or `cargo test`.

### REQ-010: Actionable Diagnostics, Contrast Warnings, and Offline Testability

All new theme customization, hot-reload, and GitHub install paths shall provide clear user feedback and remain 100% testable offline.

- Actionable user-facing error messages for: missing font fallback, TOML syntax/schema errors, WCAG contrast warnings, GitHub 404 / rate-limit (403/429) / timeout / size-limit / domain-rejected errors.
- Diagnostics are logged via standard app logging without leaking credentials or unrelated paths.
- Every pure-logic component (schema v2, typography resolver, GitHub spec parser, HTTP client trait, conflict state machine) is unit-tested offline using mocked transports/temp directories; UI flows are covered by headless GPUI tests.

**Acceptance Criteria**
- [ ] Distinct, human-readable error messages exist for 404, rate-limit, timeout, oversized file, disallowed host, and invalid TOML.
- [ ] `cargo test` passes completely offline with zero live network calls.
- [ ] Unit tests cover `schema = 1/2` compatibility, typography bounds, conflict state transitions, and GitHub fetch error paths.
- [ ] Headless UI tests cover live preview/save/cancel, conflict banner actions, and GitHub install flow states.

---

## Non-Goals

- **Central theme store / remote gallery server**: Sharing happens via decentralized GitHub repositories and `.slate-theme.toml` files; no hosted marketplace or curation backend.
- **Per-document or per-workspace themes**: Global single active theme scope remains unchanged.
- **Executable / scriptable plugins or arbitrary CSS injection**: Themes remain strictly declarative TOML data.
- **Bundled font asset packaging**: Themes reference system-installed font families only; no `.ttf`/`.otf`/`.woff2` files are downloaded or embedded in theme packages.
- **Automatic background update checks**: All GitHub fetches are strictly user-initiated (opt-in).
- **Preview fenced-code syntect theme overrides or PDF/diagram palette overrides**: Out of scope for this feature (existing base16-ocean / palette derivation continues to work automatically from preview colors).

---

## Constraints & Edge Cases

- **Backward compatibility**: Existing `<config>/themes/*.slate-theme.toml` (`schema = 1`) and `<config>/theme-state.toml` files must keep working seamlessly after upgrade.
- **Platform config paths**: Must continue using `crate::recent::config_dir()` across Linux (`XDG_CONFIG_HOME`), macOS (`Application Support`), and Windows (`APPDATA`).
- **Atomic file writes**: Saving from the customizer, installing from GitHub, and updating must write to a sibling temp file and rename atomically (matching `pdf_export::write_atomic`) so the file watcher never observes half-written TOML.
- **Self-triggered watcher events**: Saving from the in-app customizer writes to `<config>/themes/` and will emit OS file-watcher events; the watcher must ignore self-writes (by comparing written content hash / mtime or suppressing during save) so saving never falsely triggers the external-conflict banner.
- **GitHub API rate limits**: Unauthenticated GitHub API requests are rate-limited (60 req/hr per IP). Direct raw URLs (`raw.githubusercontent.com`) and single-file root checks should minimize API calls where possible, and HTTP 403/429 must report a clear rate-limit message.
- **Dark-only / Light-only themes**: Editing a theme that only defines `[light]` while in Dark mode must allow adding `[dark]` overrides cleanly without corrupting `[light]`.

---

## Decision Log

| Date | Decision | Rationale |
|---|---|---|
| 2026-12-27 | Hybrid customization: in-app live visual editor + external TOML open & hot-reload | Serves both casual users (immediate visual tweaking) and power users (editing TOML in their preferred editor) without splitting the SSOT. |
| 2026-12-27 | Include colors (4 blocks) + typography (body/heading/mono fonts, body size, line height) | Typography is the most requested customization beyond colors; keeping font references system-only avoids binary asset packaging complexity. |
| 2026-12-27 | Right-side live panel alongside the document (entry from `Themes` & `Settings`) | Matches existing `Settings` panel pattern (`src/app/settings_panel.rs`) so users see live changes directly on their open Markdown document. |
| 2026-12-27 | Standardize single-file `.slate-theme.toml` as `schema = 2` (100% compatible with `schema = 1`) | Preserves simple single-file sharing while adding `[meta]`, `[typography]`, and `[source]` cleanly. |
| 2026-12-27 | Support `owner/repo`, `owner/repo@ref`, and GitHub blob/raw URLs with multi-theme picker and manual Update | Covers both single-theme repos and community theme collections without requiring a central registry server. |
| 2026-12-27 | Dirty-editor external conflict shows explicit Reload / Keep banner | Prevents silent data loss when users simultaneously have the customizer open and edit the file externally. |
| 2026-12-27 | Opt-in HTTPS GitHub-only network boundary (256 KiB limit, 10s timeout, strict TOML only) | Preserves offline-first guarantees and prevents SSRF, oversized downloads, or arbitrary code execution. |
| 2026-12-27 | Offline CI with mocked HTTP transport + headless GPUI UI tests | Keeps `cargo test` fast, deterministic, and independent of GitHub availability or rate limits. |

---

## Open Questions

None. All product, architectural, security, and milestone decisions are resolved.
