# Open Text Files — DESIGN

Companion to [SPEC.md](SPEC.md) and [MILESTONES.md](MILESTONES.md).
Follows the repo layering rule: openability/rendering decisions live in
GPUI-free pure modules with colocated tests; the GPUI shell only wires
them. No new dependencies; no network; no C toolchain.

## Architecture & Components

### C1 — `src/file_kind.rs` (new pure module) → REQ-001, REQ-002, REQ-004

The single authority on "can this file be opened, and how":

```rust
pub const SNIFF_WINDOW: usize = 8 * 1024;            // first 8 KiB
pub const MAX_OPEN_BYTES: u64 = 20 * 1024 * 1024;    // 20 MiB

pub enum FileKind {
    /// Openable text (no NUL byte in the first `SNIFF_WINDOW` bytes).
    /// Full-file UTF-8 validity is checked in `open_file` on the loaded
    /// buffer so invalid UTF-8 past 8 KiB still fires REQ-007.
    Text,
    /// NUL byte inside the sniff window (or a known-binary row presumption).
    Binary,
    /// Metadata size above `MAX_OPEN_BYTES`.
    TooLarge,
}
```

- `probe_head(bytes: &[u8]) -> FileKind` — pure: NUL scan over the given
  head bytes. An empty slice is `FileKind::Text`.
- `classify_path(path: &Path) -> std::io::Result<FileKind>` — IO wrapper:
  `metadata` size → `Ok(TooLarge)` short-circuit; otherwise open + read at
  most `SNIFF_WINDOW` bytes → `Ok(probe_head(...))`. IO errors propagate as
  `Err` rather than `Binary`, so in-app `open_file` keeps its existing
  silent no-op (never showing a false "Binary file" toast on unreadable
  files) and the CLI reports unreadable failures distinctly.
- `is_known_binary_ext(path: &Path) -> bool` — the **presentation-only**
  denylist (ADR-02): common binary containers/formats/executables
  (`png jpg jpeg gif webp bmp ico zip tar gz tgz xz bz2 zst 7z rar exe dll
  so dylib bin dat? pdf doc docx xls xlsx ppt pptx odt epub mp3 wav ogg
  flac m4a aac mp4 mkv mov avi webm wmv ttf otf woff woff2 sqlite db
  sqlite3 jar class wasm pyo pyx pyc dmg iso img deb rpm appimage` — the
  exact list is fixed at implementation; `dat` and other ambiguous
  extensions stay **out** of the list so they presume text and are decided
  by content on click). No-extension files presume text.

Kept GPUI-free like `workspace.rs`, `view_mode.rs`, `close_flow.rs` — fully
unit-testable, CI-covered by `cargo test`.

### C2 — Explorer row presentation & click → REQ-003, REQ-004 (`src/app/explorer.rs`)

`file_row` currently branches on `workspace::is_markdown_file(&path)`
(issue #114). The branch becomes a **binary presumption** branch:

- `!file_kind::is_known_binary_ext(&path)` → 📄 glyph + normal label +
  rename-input idiom unchanged; click routes **every** such row through
  `request_open_file` (dirty guard unchanged). The `markdown` local and the
  `TOAST_NOT_MARKDOWN` else-branch are removed.
- `is_known_binary_ext(&path)` → ◇ glyph + muted italic (unchanged styling);
  click shows the new binary toast (C6).

The tree scan (`src/workspace.rs`) is untouched — it already lists every
non-hidden regular file (issue #114).

### C3 — Central open gate → REQ-001, REQ-002, REQ-007 (`src/app.rs::request_open_file`, `open_file`)

`request_open_file` and `open_file` form the choke point every in-app entry
funnels through (`request_open_file` → dirty guard → `open_file`; also the
CLI initial open and delete-undo restore path).

1. **Pre-guard probe** (`request_open_file`, and defensively at the top of
   `open_file` **before** any state mutation such as `commit_block_edit`,
   clearing `zoom_viewer`, or dropping `pending_fragment`/`pending_line`):
   run `file_kind::classify_path(&path)`:
   - `Ok(FileKind::TooLarge)` → too-large toast, return (current document,
     overlays, and dirty state untouched; no dirty-close prompt);
   - `Ok(FileKind::Binary)` → binary toast, return (untouched);
   - `Err(_)` → silent no-op (existing unreadable-file behavior, no bogus
     binary toast);
   - `Ok(FileKind::Text)` → proceed to dirty guard / full read.
2. **Full read & UTF-8 check** (`open_file`): `std::fs::read(&path)` then
   re-check length against `MAX_OPEN_BYTES` and head against `probe_head`
   (in case the file changed between probe and read). Convert with
   `String::from_utf8` (zero-copy when valid) or `String::from_utf8_lossy`
   when invalid — firing `TOAST_LOSSY_UTF8` once whenever **any** byte in
   the full file is invalid UTF-8 (including past 8 KiB).
3. **Preview refresh gating**: when `is_markdown_file(&path)` is true,
   trigger `preview_view` refresh (`parse_now = true`) as today; when false,
   clear the stale preview cache with `parse_now = false` and skip Markdown
   parsing (same skip in `save_active` for non-Markdown documents) so large
   text/log files never trigger Markdown or diagram parsing.

The size check uses `metadata` **before** the full read so a 2 GB file is
never read into memory to be rejected. The CLI (C4) shares `classify_path`.

### C4 — CLI validation → REQ-005 (`src/cli.rs`)

`validate` replaces the `is_markdown_file` branch with `file_kind`:
a regular file is accepted when `classify_path` yields `Ok(FileKind::Text)`
(the lossy-UTF-8 warning toast is in-app only; the CLI stays silent like
today); `Ok(Binary)` → `CliAction::Fail` with `"<path>: not a directory or
a text file"`; `Ok(TooLarge)` → `"<path>: too large to open (>20 MiB)"`;
`Err(_)` keeps the existing unreadable-file failure. Directory handling,
canonicalization, the mode-000 readability probe (gatekeeper G1, PR #120),
and last-wins semantics are unchanged. `USAGE` text is reworded ("a text
file … opens in the document pane").

### C5 — Link routing → REQ-006 (`src/link_routing.rs`, `src/app.rs::route_link_click`)

`classify` drops the `is_markdown_file` gate for local paths: any
resolvable local path becomes `LinkTarget::LocalFile` **unless**
`file_kind::is_known_binary_ext` says binary (→ `Ignored`, as today).
External/anchor/percent-decode/fragment rules are untouched. The opened
file then passes through the C3 gate, so an extensionless binary link
toasts on click instead of opening garbage.

### C6 — Toasts → REQ-002, REQ-004, REQ-007, REQ-010 (`src/app/chrome.rs`)

- Retire `TOAST_NOT_MARKDOWN` ("Markdown-only editor").
- Add `TOAST_BINARY` — "Binary file — this is a text editor".
- Add `TOAST_TOO_LARGE` — "File too large to open (>20 MiB)".
- Add `TOAST_LOSSY_UTF8` — "Some characters were not valid UTF-8 and were
  replaced — saving normalizes the file to UTF-8".
- Add `TOAST_PDF_NEEDS_MD` — "PDF export needs a Markdown document".

All reuse the existing `show_toast` machinery (shared toast + wake); no new
UI infrastructure.

### C7 — Mode bar & view-mode gating → REQ-008 (`src/app/chrome.rs::mode_bar`, `src/app.rs`)

- New in-session field `last_render_mode: ViewMode` (initialized
  `SplitEdit`, matching today's default at `app.rs:489`); `set_mode`
  records it when the mode is one of the three rendering modes.
- `mode_bar`: when a document is open and `!is_markdown_file(&doc.path)`,
  render a single non-interactive **"Text"** chip (no `on_click`, no
  keycap) instead of the three mode buttons. No document open, or a
  Markdown document open → unchanged three-button bar.
- ⌘/Ctrl+1..3 handlers (`app.rs:823-831`) no-op while a non-Markdown
  document is open; `set_mode` likewise refuses to move a non-Markdown
  document out of the edit view (defense in depth for `search.rs`'s
  FullRendered→SplitEdit fallback at `app/search.rs:257`).
- Opening a document applies the mode rule: Markdown → `last_render_mode`;
  non-Markdown → the Text chip (the effective pane is the full-width
  editor; `last_render_mode` is **not** overwritten). Closing a document
  (`close_document`) restores `self.mode = self.last_render_mode` so the
  no-document mode bar matches the user's rendering mode. The persisted
  `ui-state.toml` schema is unchanged (the mode was never persisted).
- Live rename (`src/app/folder_menu.rs::finish_rename`) and delete-undo
  restore (`folder_menu.rs:772`): when the open document's path crosses the
  `is_markdown_file` boundary (`.md` ↔ non-`.md`), re-apply the mode rule,
  re-apply the editor highlight language (C8), dismiss `zoom_viewer` and
  `pdf_menu_open` when becoming non-Markdown, and trigger a preview refresh
  when becoming Markdown.

### C8 — Editor highlight language → REQ-009 (`src/app/panes.rs`, `src/app.rs`, `src/app/folder_menu.rs`)

`EDITOR_LANGUAGE` ("markdown") stops being a construction-time constant:
the editor language is derived per document — `is_markdown_file(&path)` →
`"markdown"`, otherwise `"text"` (the existing factory maps `"text"` to no
highlighter, `editor_highlight.rs:121`). Both `EditorState` creations
(`app.rs:398` main editor, `app.rs:434` inline block editor), every
document swap, and live renames across `.md` ↔ non-`.md` set the language
accordingly. *Implementation note*: if gpui-component 1.0.0's `EditorState`
exposes no runtime language switch, the language is applied at construction
and re-applied by the existing refresh path on document swap — resolved
during M2 against the pinned component source; the contract (language
derives from the open document's path) is fixed.

### C9 — PDF export gating → REQ-010 (`src/app/file_menu.rs`, `src/app/chrome.rs`, `src/app/pdf_menu.rs`)

Add a single helper `can_export_pdf(&self) -> bool` returning
`self.document.as_ref().is_some_and(|d| workspace::is_markdown_file(&d.path))`
and gate **all three** entry points plus `open_pdf_menu`:
- **File menu `Export PDF…`** (`src/app/file_menu.rs`): muted text, no
  pointer cursor, no hover, `-disabled` probe selector; click shows
  `TOAST_PDF_NEEDS_MD` instead of opening the popover.
- **Top-bar `PDF ▾` button** (`src/app/chrome.rs::pdf_button`): muted text
  when `!can_export_pdf()`; when a non-Markdown document is open, click
  shows `TOAST_PDF_NEEDS_MD` (no popover).
- **Shortcut `⇧⌘E` / `Ctrl+Shift+E`** (`src/app/pdf_menu.rs::on_export_pdf_action`)
  and `open_pdf_menu`: when a non-Markdown document is open, show
  `TOAST_PDF_NEEDS_MD` and return without opening the popover.
Markdown documents: unchanged.

### C10 — Explorer content search & hit distinction → REQ-011 (`src/explorer_search.rs`, `src/app/search.rs`)

- **`src/explorer_search.rs`**: replace `collect_markdown_files` with
  `collect_text_files` — skip `file_kind::is_known_binary_ext(file)` first,
  then accept only `file_kind::classify_path(file)` returning
  `Ok(FileKind::Text)` (automatically skipping NUL binaries, unreadable
  files, and >20 MiB files). Read via `fs::read` + `String::from_utf8_lossy`
  so legacy non-UTF-8 text files are searchable too. Record
  `pub is_markdown: bool` (from `workspace::is_markdown_file`) on
  `ContentHit`.
- **`src/app/search.rs::search_hit_row`**: render each hit row with a
  compact kind badge (`MD` vs `TXT`, with probe selectors
  `search-hit-kind-md` / `search-hit-kind-text`) and distinct filename
  color (`c.accent` for Markdown hits, `c.ink` for non-Markdown text hits)
  so mixed results are immediately distinguishable.
- **`src/app/search.rs::open_search_hit`**: only switch `FullRendered` →
  `SplitEdit` when `is_markdown_file(&path)` is true, so clicking a `.txt`
  hit from `FullRendered` opens edit-only without overwriting
  `last_render_mode`.

### REQ → component map

| REQ | Components |
|---|---|
| REQ-001 | C1 |
| REQ-002 | C1, C3, C4, C6 |
| REQ-003 | C2, C3 |
| REQ-004 | C1, C2, C6 |
| REQ-005 | C1, C4 |
| REQ-006 | C1, C5, C3 |
| REQ-007 | C1, C3, C6 |
| REQ-008 | C7 |
| REQ-009 | C8 |
| REQ-010 | C9, C6 |
| REQ-011 | C1, C10 |
| REQ-012 | all (verification & docs) |

## Data/Interface Contracts

- `FileKind` is `Copy + PartialEq + Eq + Debug` so tests and call sites
  compare exhaustively; adding a variant is a compile-time break for every
  `match` (intended).
- `classify_path` error policy: returns `std::io::Result<FileKind>`. IO
  failure propagates as `Err` — in-app `open_file` treats `Err` as its
  existing silent no-op (never showing a false binary toast); the CLI maps
  `Err` to its strict unreadable failure.
- Toast constants are `&'static str` like the existing ones; copy is
  user-facing English, matching the app's current UI language.
- `last_render_mode` is session-only; no serde, no file.

## Key Trade-offs

- **ADR-01 — Content sniffing over an extension allowlist (D1)**. Rejected:
  a maintained text-extension list (false blocks on unknown extensions,
  e.g. `.kdl`, `.nu`, dotfiles-with-config); sniffing is the git/text-utility
  heuristic and needs no list for the *open* decision.
- **ADR-02 — Row presentation presumes text via a small binary denylist;
  the open decision always sniffs content**. Alternatives rejected:
  (a) scan-time sniffing of every file — synchronous 8 KiB reads per rescan
  over potentially large trees on the UI thread; (b) always-📄 rows — loses
  D10's binary affordance. Accepted imperfection: an ambiguous binary
  (e.g. an extensionless ELF, or a denylist miss) renders 📄 and toasts on
  click — one extra click, never wrong content.
- **ADR-03 — Edit-only non-Markdown documents over a plain-text preview
  passthrough (D3)**. Rejected: a preview pane showing byte-identical text
  is redundant and muddies "rendering is md-only"; a disabled chip explains
  the missing preview at zero ambiguity.
- **ADR-04 — Lenient lossy open + warning over strict UTF-8 rejection
  (D7)**. Rejected strict rejection: it would block the legacy
  CP949/Shift-JIS files the relaxation is partly motivated by. Rejected
  chardetng conversion: new dependency + encoding UI beyond scope (OQ-01).
  Accepted consequence: saving normalizes to UTF-8 (disclosed by the toast).
- **ADR-05 — One global in-session rendering mode over per-document mode
  memory (D8)**. Rejected per-document memory: the mode is a global
  preference today (`self.mode`, not persisted); remembering per file adds
  state without user value. `last_render_mode` exists only so viewing a
  `.txt` does not steal the user's rendering mode.
- **ADR-06 — CLI hard-fails on binary/oversize (F1)**. Rejected
  "open the app without the file": silently dropping an explicit argument
  surprises scripts and users alike; exit 1 with a named path matches the
  issue #117 contract.

## Production Readiness

- **Security**: unchanged local trust model (no confinement, no network);
  the probe is a bounded read (8 KiB + one `metadata` call); lossy
  conversion is display-level only.
- **Recovery/degradation**: every refusal is a toast; `open_file`'s
  existing silent no-op on read errors is preserved; no panic paths — the
  probe is total over `&[u8]`, and UI paths only match exhaustive enums.
- **Observability**: none beyond toasts (offline-first, no telemetry).
- **Compatibility/migration**: none — no persisted schema changes
  (`recent-folders.txt`, `theme-state.toml`, `ui-state.toml` untouched);
  `is_markdown_file` keeps its meaning for every existing caller except
  the open-gate ones.
- **Deployment**: ordinary release flow (version bump + tag → GitHub
  Actions); no feature flag needed — the behavior change is the release.

## Verification & Test Strategy

- **C1 (unit)**: NUL at 0 / `SNIFF_WINDOW-1` / `SNIFF_WINDOW` (undetected →
  text); empty slice; invalid UTF-8 → `Text`; `classify_path` size boundary
  (exactly `MAX_OPEN_BYTES` vs +1) and unreadable path (`Err`, not `Binary`)
  against temp files; denylist spot checks (`.png` binary, `.txt`/no-ext
  text).
- **C4 (unit)**: `.txt` validates to a `CliTarget`; `.png` fails with the
  reworded message; oversize fails; the existing suite (directory root,
  missing, unreadable mode-000, last-wins, flags) stays green.
- **C5 (unit)**: `.txt` → `LocalFile`; `.png` → `Ignored`; extensionless →
  `LocalFile`; anchors/external/percent-decoding unchanged.
- **C10 (unit)**: `scan_content` matches `.txt` and `.md` files with
  accurate `is_markdown` flags; skips binary files (both known-binary ext
  and extensionless NUL) and >20 MiB files.
- **Headless UI (`src/app/headless_tests.rs`)**: row-click opens a `.txt`
  (buffer + document path asserted, preview parse skipped); binary-row and
  oversize clicks toast and leave a dirty document / overlays untouched
  without prompting the dirty-close dialog; invalid-UTF-8 open (both within
  and past 8 KiB) shows the lossy warning once and not per keystroke; mode
  bar shows the Text chip for `.txt`, ⌘2 no-ops, md reopen or
  `close_document` restores `last_render_mode`; renaming an open `.md` ↔
  `.txt` updates mode/highlighting and dismisses Markdown-only overlays; all
  three PDF entry points (File menu `-disabled` row, `PDF ▾` button,
  `ExportPdf` action) block `.txt` with a toast while `.md` opens the
  popover; the `TOAST_NOT_MARKDOWN` string appears nowhere.
- **Regressions**: all existing tests (Markdown open/render/highlight,
  explorer, CLI, links, search, close flow) stay green — `cargo check &&
  cargo test` is the CI gate on ubuntu + windows, unchanged.
- **Manual smoke (M1/M2 exit)**: open/edit/save a `.txt` and a `.log`;
  `slate-md notes.txt` from a terminal; click a `.txt` link inside a
  rendered `.md`; confirm an `.md` document's Split Edit/Full Rendered and
  PDF export are untouched.
