# Theme Customization & Sharing — Milestones

- **Status**: Confirmed
- **Feature slug**: `theme-customization`
- **Date**: 2026-12-27
- **Companion SSOT**: [SPEC.md](SPEC.md) · [DESIGN.md](DESIGN.md)

Milestones are ordered incrementally so each stage lands a complete, testable slice of value while keeping `main` green and 100% offline-testable.

---

## M1: Manifest Schema v2 & Typography Engine

- **Goal**: Extend the theme data model to standardized `schema = 2` manifests (`[meta]`, `[typography]`, `[source]`) with 100% `schema = 1` backward compatibility, and wire typography customization (body/heading/mono fonts, body size, line height) into the preview and editor surfaces with graceful system-font fallback.
- **REQ Scope**: `REQ-001`, `REQ-002`, `REQ-010`
- **Depends on**: None (builds on existing `src/theme.rs`, `src/editor_theme.rs`, `src/markdown_render/`).
- **Exit Criteria (DoD)**:
  - [ ] `Theme::from_toml` and `toml::to_string` support both `schema = 1` and `schema = 2` (`[meta]`, `[typography]`, `[source]`) with strict validation and field-path errors.
  - [ ] All existing `schema = 1` unit tests pass unchanged; new unit tests cover `schema = 2` round-trip, SemVer checks, `min_slate_version` warning, and typography bounds (`body_size_px`, `line_height`).
  - [ ] Preview and editor surfaces apply resolved typography (fonts, size, line height) and fall back gracefully with a non-blocking warning when a requested system font is absent.
  - [ ] Atomic theme write helper (`write_theme_atomic`) is implemented and unit-tested in `src/theme_manage.rs`.
  - [ ] `cargo check && cargo test` passes offline.
- **Deferred Decisions / Risks**:
  - Exact GPUI font-fallback query behavior across Linux/macOS/Windows should be verified against `fontdb` / GPUI text system during implementation.

---

## M2: In-App Live Theme Customizer

- **Goal**: Ship the right-side live Theme Customizer panel allowing users to visually edit colors, typography, and manifest metadata beside their open document, with live preview, inline WCAG contrast warnings, atomic Save, clean Cancel, and entry points from both `Themes` and `Settings`.
- **REQ Scope**: `REQ-003`, `REQ-004`, `REQ-010`
- **Depends on**: `M1`
- **Exit Criteria (DoD)**:
  - [ ] Right-side customizer panel opens from `Themes` picker (`Edit` / `Duplicate & Edit`) and `⚙ Settings` (`Customize…`), dismissing mutually exclusive menus.
  - [ ] Editing any color block (`preview`, `chrome`, `editor`, `syntax`), typography setting, or `[meta]` field updates the open document and chrome live without writing to disk.
  - [ ] **Cancel** restores the exact pre-edit theme state with zero disk or `theme-state.toml` writes; **Save** validates and writes atomically, upgrading `schema = 1` → `2` only when v2 fields are present.
  - [ ] Built-in themes open via `Duplicate & Edit` into a unique user copy without mutating built-ins.
  - [ ] `Open Themes Folder` / `Open in External Editor` actions work from the picker/customizer.
  - [ ] Inline non-blocking WCAG contrast warnings and missing-font notices display live.
  - [ ] Headless GPUI UI tests verify live preview, Save, Cancel, `Duplicate & Edit`, and entry points; `cargo test` passes.
- **Deferred Decisions / Risks**:
  - Keeping the customizer panel compact and usable for all 41 semantic syntax keys without visual clutter (e.g., collapsible sections or grouped presets) is resolved during UI implementation.

---

## M3: Hot-Reload & Conflict Handling

- **Goal**: Watch `<config>/themes/` for external TOML edits with debounced automatic reload, self-write suppression, resilient invalid-file fallback, and an explicit conflict banner when the in-app customizer holds unsaved edits.
- **REQ Scope**: `REQ-005`, `REQ-006`, `REQ-010`
- **Depends on**: `M2`
- **Exit Criteria (DoD)**:
  - [ ] External saves to the active `<id>.slate-theme.toml` automatically re-parse, validate, and repaint the app within 1 second when the customizer is closed or clean.
  - [ ] Self-writes from the customizer's **Save** action never trigger false conflict banners or redundant reload loops.
  - [ ] Invalid external TOML edits keep the last valid active theme rendered and surface an actionable non-blocking error toast.
  - [ ] External edits while the customizer is `dirty == true` preserve the in-app draft and display the **Reload from Disk / Keep My Edits** banner; both actions behave per `REQ-006`.
  - [ ] Unit tests and headless GPUI tests verify debounce, self-write suppression, invalid-edit recovery, and both conflict banner actions; `cargo test` passes.
- **Deferred Decisions / Risks**:
  - Platform differences in OS file-watcher event coalescing (Linux inotify, macOS FSEvents, Windows ReadDirectoryChangesW) — mitigated by 200ms debounce and content-hash comparison.

---

## M4: Production — GitHub Theme Install & Shareable Spec

- **Goal**: Deliver end-to-end decentralized theme sharing via `Install from GitHub…` (`owner/repo`, `owner/repo@ref`, direct GitHub URLs, multi-theme repository selection), `[source]`-tracked manual **Update**, strict security guardrails, and user-facing manifest documentation.
- **REQ Scope**: `REQ-007`, `REQ-008`, `REQ-009`, `REQ-010`
- **Depends on**: `M1`, `M2`, `M3`
- **Exit Criteria (DoD)**:
  - [ ] `Themes` picker includes `Install from GitHub…` supporting `owner/repo`, `owner/repo@ref`, and GitHub `blob`/`raw` URLs, plus a selection list for multi-theme repositories.
  - [ ] Installed themes record `[source]` metadata and expose a manual **Update** action that atomically updates the local theme while preserving its ID (and keeping the existing file intact on failure).
  - [ ] Security guardrails are enforced and unit-tested: opt-in only, HTTPS + GitHub host allowlist (including redirects), 256 KiB payload limit, 10s timeout, strict TOML schema validation, and safe-ID path checks.
  - [ ] Actionable error messages cover 404, rate-limit (403/429), timeout, size limit, disallowed host, and invalid TOML.
  - [ ] Theme authoring & GitHub sharing guide (with a starter `schema = 2` manifest example) is published in documentation.
  - [ ] All unit tests (with mocked `HttpTransport`) and headless GPUI UI tests pass 100% offline (`cargo check && cargo test`).
- **Deferred Decisions / Risks**:
  - Unauthenticated GitHub Contents API rate limits (60 req/hr/IP) — mitigated by bypassing the API for direct `blob`/`raw` URLs and surfacing clear rate-limit guidance (including pasting a direct raw URL as a workaround).
