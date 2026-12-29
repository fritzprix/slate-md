# Open Text Files — MILESTONES

Companion to [SPEC.md](SPEC.md) and [DESIGN.md](DESIGN.md). Ordered; each
milestone's exit criteria are objective and verifiable. No fixed per-issue
lists — a future planner/PM loop scaffolds issues from the current
milestone, these documents, and the repo state.

## M1: Open any text

**Goal**: text files open and edit through all three entry points, decided
by content, with the size cap, the lossy warning, the first-class row
presentation, and the binary/toast rework — while Markdown behavior is
byte-for-byte unchanged.
**Scope**: REQ-001, REQ-002, REQ-003, REQ-004, REQ-005, REQ-006, REQ-007.
**Depends on**: —.
**Exit criteria**:
- `cargo check && cargo test` green, including: new `file_kind` unit tests
  (NUL window boundaries, empty file, invalid UTF-8, unreadable path → `Err`,
  size boundary exactly-at-cap vs +1); updated `cli.rs` tests (`.txt`
  validates, `.png` fails with the reworded message, oversize fails);
  updated `link_routing` tests (`.txt` → `LocalFile`, `.png` → `Ignored`,
  extensionless → `LocalFile`).
- Headless tests green: row-click opens a `.txt`; binary-row and oversize
  clicks toast and leave a dirty document / overlays untouched without
  prompting the dirty-close dialog; invalid-UTF-8 open (including invalid
  bytes past 8 KiB) shows the lossy warning exactly once;
  `TOAST_NOT_MARKDOWN` no longer referenced anywhere in `src/`.
- Manual smoke: open/edit/save a `.txt`; `slate-md notes.txt` opens it with
  its parent as explorer root; a `.txt` link inside a rendered `.md` opens
  on click.
**Deferred decisions / risks**: ADR-02's mispresumed-binary toast is an
accepted one-extra-click imperfection; ADR-04's save-normalizes-to-UTF-8
consequence is disclosed by the warning toast (OQ-01 defers conversion).

## M2: Rendering-gated editing

**Goal**: non-Markdown documents become an edit-only experience — Text chip
mode bar with shortcut no-ops and last-rendering-mode restore, plain-text
editor highlighting, PDF export gating, and explorer content search across
text files with clear Markdown vs text distinction — proving "rendering is
md-only".
**Scope**: REQ-008, REQ-009, REQ-010, REQ-011.
**Depends on**: M1.
**Exit criteria**:
- Unit tests green: `explorer_search::scan_content` matches `.txt` and
  `.md` files with `is_markdown` set accurately, and skips binaries and
  >20 MiB files.
- Headless tests green: `.txt` document shows the non-interactive Text chip,
  hides the three mode buttons, and skips Markdown preview parsing on open
  and save; ⌘/Ctrl+2 is a no-op; reopening an `.md` document or closing the
  `.txt` restores `last_render_mode`; live rename across `.md` ↔ `.txt`
  updates mode/highlighting and closes Markdown-only overlays; the
  no-document mode bar is unchanged; all three PDF export entry points
  (File menu `-disabled` row, top-bar `PDF ▾` button, `ExportPdf` shortcut)
  block `.txt` with a toast while `.md` still opens the popover; the editor
  highlight language derives from the document path (md → markdown,
  non-md → plain); explorer search hit rows distinguish Markdown (`MD`) vs
  text (`TXT`) hits and clicking a `.txt` hit jumps to the line without
  overwriting `last_render_mode`.
- All pre-existing Markdown tests (open, render, highlight, export, search)
  stay green; `cargo check && cargo test` is the gate.
- Manual smoke: a `.rs` file shows no Markdown highlighting; its File menu
  shows Export PDF muted; an `.md` file's Split Edit, Full Rendered, and
  PDF export behave exactly as before M2.
**Deferred decisions / risks**: the gpui-component `EditorState` runtime
language-switch mechanism is an implementation-time detail (DESIGN C8
note); OQ-02 defers per-language highlighting.

## M3: Production

**Goal**: harden verification, index the documentation, and prove the
feature end-to-end across the CI matrix.
**Scope**: REQ-012 (plus a full regression pass over REQ-001…REQ-011).
**Depends on**: M2.
**Exit criteria**:
- SSOT cross-check recorded: every REQ maps to a DESIGN component and a
  milestone; every milestone's exit criteria verified against actual test
  names; SPEC Open Questions contains only explicitly deferred entries.
- Root `README.md` Feature Docs line links
  `docs/features/open-text-files/{SPEC,DESIGN,MILESTONES}.md` and all
  relative links resolve; `agents.md` module index mentions `file_kind`
  (or the guides are updated per the self-healing protocol).
- CI (`cargo check && cargo test`) green on ubuntu **and** windows for the
  feature branch; release flow (bump + tag) ships the behavior with a
  RELEASE_NOTES entry describing the relaxation and the md-only rendering
  gate.
**Deferred decisions / risks**: none new — OQ-01/OQ-02/OQ-03 remain
deferred with their recorded reasons.
