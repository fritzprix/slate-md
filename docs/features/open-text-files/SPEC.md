# Open Text Files — SPEC

Feature slug: `open-text-files` · Status: specified, not implemented · Interview date: 2026-12-30

## Problem & Goal

The editor blocks opening anything that is not Markdown: explorer rows for
non-`.md` files are muted and their click shows a "Markdown-only editor"
toast (`src/app/explorer.rs`, issue #114), the CLI rejects any file argument
that is not `.md`/`.markdown` (`src/cli.rs`, issue #117), and local links in
the preview only route Markdown targets (`src/link_routing.rs`, issue #64).
The core `open_file` (`src/app.rs`) already reads *any* file lossily — the
strictness lives entirely at the entry points. Users keep text files
(`.txt`, `.log`, `.json`, configs, source files, …) they cannot open or edit
in the tool they already use for everything Markdown.

**Goal**: text files open and edit through every entry point by default,
decided by content (not extension), while **rendering support stays
Markdown-only** — non-Markdown documents get an edit-only experience with no
preview, no Markdown highlighting, and no PDF export.

## Requirements

### REQ-001 — Text/binary probe (pure module)
A new GPUI-free pure module decides openability from content: a file is
**text** when it holds no NUL byte in its first 8 KiB (an empty file is
text); otherwise it is **binary**. UTF-8 validity is *not* part of the gate —
invalid UTF-8 text opens lossily and is checked across the full loaded buffer
per REQ-007. The probe classifies from a bounded head read, never the whole
file, and surfaces IO errors distinctly from `Binary` so unreadable files are
never misreported as binary.
*Acceptance criteria*: unit tests cover NUL at byte 0, at the last window
byte, just past the window (not detected → text), the empty file, plain
text, invalid-UTF-8 bytes (still `Text`), and unreadable-path IO error
(returns `Err`, not `Binary`).

### REQ-002 — 20 MiB open cap
Files whose metadata size exceeds 20 MiB (20 × 1024 × 1024 bytes) are not
opened; the shared toast reports the file is too large and the current
document (including dirty state, zoom viewer, and pending scroll targets)
stays untouched without prompting the dirty-close dialog.
*Acceptance criteria*: boundary unit tests (exactly 20 MiB opens; 20 MiB + 1
is rejected); a UI-level test asserts the too-large toast, no dirty-close
prompt, and the untouched document.

### REQ-003 — Explorer click opens any text file
Clicking an explorer row opens the file through the usual dirty-document
guard (`request_open_file`) whenever the row is not presumed binary —
regardless of extension. The central open gate (REQ-001/REQ-002/REQ-007) is
the final arbiter: a mispresumed binary toasts on click instead of opening.
*Acceptance criteria*: headless test opens a `.txt` (and e.g. `.log`,
`.json`) through the row-click path; existing Markdown open tests stay green;
clicking a binary row shows the REQ-004 toast and changes no document.

### REQ-004 — Row presentation and binary toast
Rows presumed openable (everything not on a small known-binary extension
denylist — see DESIGN ADR-02) render with the 📄 glyph and normal label
style, identical for Markdown and non-Markdown text. Denylisted rows keep
the ◇ glyph + muted italic label, and their click shows a new binary toast
(e.g. "Binary file — this is a text editor") replacing the retired
`TOAST_NOT_MARKDOWN` ("Markdown-only editor").
*Acceptance criteria*: headless probes assert glyph/style per row class;
the binary toast text is asserted; no code path still references
`TOAST_NOT_MARKDOWN`.

### REQ-005 — CLI accepts text files
`slate-md <path>` keeps its strict pre-window validation: a directory opens
as explorer root; a **text** file (REQ-001/REQ-002 pass) opens in the
document pane with its parent directory as root; anything else — missing,
unreadable, binary, oversize — fails with a stderr message and exit 1. The
failure message is reworded from "not a directory or a Markdown file
(.md/.markdown)" to name text files instead.
*Acceptance criteria*: updated `src/cli.rs` unit tests — a `.txt` path
validates to `CliTarget { root, file }`; a `.png` path fails with the new
message; an oversize file fails; all existing CLI tests (directories,
missing, unreadable, last-wins, flags) stay green.

### REQ-006 — Local links in the preview open text files
A local link in a rendered preview (`[notes](notes.txt)`) routes to
`LocalFile` and opens like REQ-003 when the target is not presumed binary;
known-binary-extension links stay `Ignored` exactly as today. Extensionless
or unknown-extension local links route to `LocalFile` and are decided by the
central gate on click (binary → toast).
*Acceptance criteria*: `src/link_routing.rs` unit tests — `.txt` link →
`LocalFile`, `.png` link → `Ignored`, extensionless link → `LocalFile`;
existing Markdown-link tests stay green; a headless click test opens a
linked `.txt` (fragment queueing unchanged).

### REQ-007 — Lossy-UTF-8 warning
Opening a text file whose full byte content is not valid UTF-8 (including
invalid bytes appearing past the 8 KiB sniff window) loads it with
`String::from_utf8_lossy` (unchanged behavior) **and** shows a one-time
warning toast per open (e.g. "Some characters were not valid UTF-8 and were
replaced — saving normalizes the file to UTF-8"). Valid-UTF-8 opens show no
warning. Saving a lossily-opened file writes the UTF-8-normalized buffer
(documented consequence, not a bug).
*Acceptance criteria*: headless tests write invalid-UTF-8 bytes (both within
the first 8 KiB and past 8 KiB, with no NUL), open each file, and assert the
warning toast; a valid-UTF-8 open asserts no warning toast; the warning does
not re-fire on every keystroke.

### REQ-008 — Edit-only mode for non-Markdown documents
With a non-Markdown document open, the mode bar shows a single
non-interactive **"Text"** chip (no keycap); the ⌘/Ctrl+1..3 shortcuts and
any mode-button clicks are no-ops; the document pane shows the full-width
editor only, and Markdown preview parsing is skipped on open and save. With
a Markdown document open, the mode bar is unchanged and restores the
**last-used rendering mode** (an in-session value; the persisted
`ui-state.toml` schema does not change). Closing a non-Markdown document
restores `last_render_mode` so the no-document mode bar behaves exactly as
today. Renaming an open document across `.md` ↔ non-`.md` updates its mode
and dismisses any Markdown-only overlay (`zoom_viewer`, PDF popover).
*Acceptance criteria*: headless tests — opening a `.txt` shows the Text
chip and hides the three mode buttons; ⌘2 is a no-op; switching back to an
`.md` document or closing the `.txt` restores `last_render_mode`; renaming
an open `.md` to `.txt` (and back) switches mode accordingly; the
no-document mode bar is unchanged.

### REQ-009 — Plain-text editor highlighting for non-Markdown
The source editor's highlight language derives from the open document:
Markdown documents keep `"markdown"` (unchanged); non-Markdown documents
get plain text — no syntax highlighting. Renaming an open document across
`.md` ↔ non-`.md` updates the editor highlight language accordingly. The
highlighter factory already resolves arbitrary syntect tokens, so no grammar
work is needed.
*Acceptance criteria*: unit/headless test asserts the language derivation
per document kind (including live rename); a visual smoke confirms a `.rs`
file shows no Markdown highlighting and an `.md` file is unchanged.

### REQ-010 — PDF export gated to Markdown
With a non-Markdown document open, **all three** PDF export entry points are
gated: the File menu's "Export PDF…" entry is muted (`-disabled` selector)
and its click shows a toast; the top-bar `PDF ▾` button is muted and its
click shows the same toast (no popover); and `⇧⌘E` / `Ctrl+Shift+E`
(`ExportPdf`) does not open the popover (shows the toast or no-ops).
Markdown documents are unaffected.
*Acceptance criteria*: headless test — for a `.txt` document, the File menu
`-disabled` row toasts, clicking `PDF ▾` toasts, and dispatching `ExportPdf`
leaves the popover closed; for an `.md` document, all three still open the
popover.

### REQ-011 — Explorer content search covers text files with visual distinction
In-explorer content search (`src/explorer_search.rs`, `src/app/search.rs`)
expands from Markdown-only to all openable text files (skipping known-binary
extensions, NUL-containing binaries, and files above the 20 MiB cap via
`file_kind::classify_path`). Search hit rows visually distinguish Markdown
hits from non-Markdown text hits so users can scan mixed results at a glance
— e.g. a compact `MD` vs `TXT` kind badge plus distinct filename styling
(Markdown in `accent`, non-Markdown text in normal `ink`). Clicking a
non-Markdown hit opens the file in edit-only mode at the matched line
without overwriting `last_render_mode`.
*Acceptance criteria*: `explorer_search.rs` unit tests assert `.txt` files
are matched, binaries and >20 MiB files are skipped, and `ContentHit`
carries/exposes Markdown vs text classification; headless UI tests assert
distinct kind selectors/badges on Markdown vs `.txt` hit rows and that
clicking a `.txt` hit opens it at the target line without clobbering
`last_render_mode`.

### REQ-012 — Documentation & verification hardening
The SSOT documents cross-check (every REQ maps to a DESIGN component and a
milestone; every milestone has objective exit criteria; README links
resolve); the root `README.md` Feature Docs line links this feature's
docs; the repo guides (`agents.md` module index) mention the new pure
module; CI (`cargo check && cargo test`) is green on ubuntu + windows.
*Acceptance criteria*: the cross-check report is recorded with the
interview artifacts; README relative links resolve to existing files; CI
passes.

## Non-goals

- **No encoding detection or conversion** (no chardetng-style dependency):
  non-UTF-8 files open lossily with a warning (D7); converting them is
  future work (OQ-01).
- **No streaming or paged loading**: the 20 MiB cap (D2) is the bound;
  files above it are refused, not paged (OQ-03).
- **No new "Open File…" dialog**: entry points stay explorer click, CLI,
  and preview links (D5).
- **No per-file view-mode memory**: the rendering mode is one global
  in-session preference (D8, ADR-05).
- **No changes to scan rules**: hidden files/directories and symlinks stay
  skipped in the explorer tree (`src/workspace.rs`, issues #7/#114).
- **No remote rendering and no new dependencies** (dependency policy).
- **No per-language editor highlighting** beyond plain text (OQ-02).

## Constraints & Edge Cases

- **Compatibility**: `is_markdown_file` (`.md`/`.markdown`,
  case-insensitive) keeps its meaning as the *rendering* gate (D4); it is
  no longer the *openability* gate. Persisted state (`recent-folders.txt`,
  `theme-state.toml`, `ui-state.toml`) is untouched.
- **Performance**: the probe reads at most the first 8 KiB plus one
  `metadata` call; row presentation uses the extension denylist only, so
  rescans stay IO-free (ADR-02). `open_file` keeps reading the whole file —
  the 20 MiB cap bounds it.
- **Security**: the local trust model is unchanged (no path confinement);
  lossy conversion is display-level; no network, no toolchain deps.
- **Edge cases**: empty files open as empty text buffers (consistent with
  the New File flow); a BOM is valid UTF-8 and round-trips unchanged;
  files whose size changes between the metadata call and the head read are
  re-decided from the bytes actually read; unreadable files keep the
  existing silent no-op in `open_file` and the strict CLI failure; the
  dirty-document confirmation flow (issue #10/#12) applies to text files
  exactly as to Markdown.

## Decision Log

| # | Decision | Rationale | Date |
|---|---|---|---|
| D1 | Openability decided by content sniffing (no extension allowlist for the open decision) | Predictable; unknown extensions are not falsely blocked | 2026-12-30 |
| D2 | 20 MiB soft cap with a "too large" toast | `open_file` reads whole files; bounds UI blocking by huge logs | 2026-12-30 |
| D3 | Non-Markdown documents are edit-only (no preview modes) | "Rendering support is md-only" — no ambiguous text-rendering semantics | 2026-12-30 |
| D4 | Rendering gate = existing `is_markdown_file` (`.md` + `.markdown`, case-insensitive) | Reuses the established helper; "md extension" read as "Markdown extension" | 2026-12-30 |
| D5 | All three entry points relaxed consistently (explorer, CLI, preview links) | One coherent rule: text files open from anywhere | 2026-12-30 |
| D6 | Non-Markdown editor highlighting = plain text | Matches the rendering-gate principle; minimal change | 2026-12-30 |
| D7 | Lenient UTF-8: NUL-sniff passes → lossy open + one-time warning toast (refines D1's UTF-8 clause: the gate is NUL + size; UTF-8 validity only decides the warning) | Maximizes openability (legacy CP949/Shift-JIS files); loss is disclosed, not silent | 2026-12-30 |
| D8 | Non-Markdown mode bar = single non-interactive "Text" chip; ⌘1..3 inactive; md documents restore the last-used rendering mode (in-session) | Explains the missing preview; keeps the mode a global preference | 2026-12-30 |
| D9 | Export PDF disabled for non-Markdown (muted + toast) | PDF export is rendering-based; consistent with D3/D4 | 2026-12-30 |
| D10 | Openable text rows all render 📄 (first-class); binaries keep ◇ + muted with new toast wording | Text files are first-class documents; binaries stay visually distinct | 2026-12-30 |
| D11 | Milestones: M1 open-any-text → M2 rendering-gated editing → M3 production | Incremental, independently verifiable slices | 2026-12-30 |
| D12 | Slug `open-text-files` | Matches `docs/features/<slug>/` convention | 2026-12-30 |
| D13 | SSOT documents in English | Matches existing `docs/features/*` convention | 2026-12-30 |
| F1 | CLI strictness preserved: binary/oversize/missing/unreadable → stderr + exit 1 | Scripts get a hard failure instead of a silently ignored argument | 2026-12-30 |
| F2 | Preview local links: text targets open; known-binary targets stay ignored | Consistent with REQ-003/REQ-006 presumption rules | 2026-12-30 |
| D14 | Explorer content search expands to text files (subject to `file_kind` binary/size gate) with clear `MD` vs `TXT` visual distinction in hit rows | Consistent with text-first editing while keeping Markdown hits easy to spot in mixed search results | 2026-12-30 |

## Open Questions

- **OQ-01 (deferred)** — Encoding detection/conversion for non-UTF-8 files
  (e.g. a chardetng-based "reopen as …"): deferred because D7 chose the
  lossy + warning path; conversion adds a dependency and UI surface beyond
  this feature's scope.
- **OQ-02 (deferred)** — Per-language editor highlighting via an
  extension→syntect mapping (the D6 alternative): deferred because D6
  chose plain text; the factory already resolves tokens, so the mapping can
  layer on later without rework.
- **OQ-03 (deferred)** — Streaming/paged loading for files above the cap:
  deferred by D2; the 20 MiB bound keeps M1–M2 simple.
