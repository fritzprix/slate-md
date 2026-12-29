# File Ops & Menu (CLI open · Explorer drag-and-drop · File menu) — Design Document

- status: confirmed
- version: 0.4
- feature-slug: file-ops
- created: 2026-12-25
- updated: 2026-12-25
- source-issue: user-provided task text (no GitHub issue yet) — see §1

## 1. Requirement Summary

User request (2026-12-25, verbatim):

> - slate-md {path} 를 통해 터미널에서 특정 디렉토리 열기를 지원
> - explore의 디렉토리 drag and drop을 지원, 파일,폴더를 drop 하면 drop 위치에 복사
> - 네비게이션 메뉴? file - 새 파일, 다른 폴더 열기, 종료, 등 기본 기능 제공

Interpretation — three related capabilities around basic file operations:

1. **CLI directory open**: `slate-md <path>` launches the app with that directory opened in the explorer (terminal-driven workflow, replacing manual folder picking).
2. **Explorer drag & drop**: dragging files/folders (from the OS file manager) onto the explorer copies them into the drop location.
3. **File/navigation menu**: an in-app menu exposing basic commands — New File, Open Another Folder, Quit, "etc." (the user is unsure of the exact form — hence "네비게이션 메뉴?").

### Codebase findings (Phase 1 survey)

| Area | Finding | Implication |
|---|---|---|
| CLI | `src/main.rs` has no `std::env::args` handling; `application().run()` ignores argv | CLI open is greenfield: parse args in `main`, seed the initial folder/file into `SlateApp` |
| Actions | `OpenFolder`, `NewFile`, `SaveFile`, `QuitApp`, `ToggleExplorer`, mode actions already exist with Ctrl/Cmd keybindings (`main.rs`) | File menu items mostly dispatch existing actions — low risk |
| Folder picker | `explorer.rs:52` `on_open_folder` → `cx.prompt_for_paths(PathPromptOptions)` (native dialog) | "Open Another Folder" = dispatch `OpenFolder` |
| Menus | Established overlay-menu pattern: `folder_menu.rs` (right-click "New File"), `theme_menu.rs` (full-window click catcher + panel, Escape = `CancelMenu`) | A menu dropdown can reuse this pattern |
| Chrome | Mode bar 46px: left `☰` explorer toggle · center Split/Raw/Rendered segments (keycaps) · right `[Themes] [Light|Dark] [⚙]`; document top bar = filename + dirty dot (amber `#f59e0b`) | Menu entry point must fit this chrome |
| DnD | GPUI 0.3.0 has `Div::on_drop<T>` + `DragMoveEvent` and platform `ExternalPaths` drop support (gpui `window.rs` tests simulate external path drops) | External file drops are feasible without new deps |
| Explorer content | Tree shows `.md`/`.markdown` files only (main.rs doc comment); empty state lists recent folders (#63/#99, `recent.rs`) | Dropped non-Markdown files need an explicit visibility policy |
| New file | Inline `PendingNewFile` input under target folder (#66), header `[+ New File]` button, folder context menu entry | "New File" menu item should reuse this flow |
| Quit | `QuitApp` + native close both run the dirty-document confirmation dialog (decision #12) | Menu "Quit" reuses the same guarded path |

## 2. Goals and Non-Goals

### Goals

- `slate-md <path>` opens the given directory (and, pending decision, file) at startup without extra clicks.
- Dragging files/folders from the OS onto the explorer copies them into the resolved target folder, with a clear drop indicator and conflict handling.
- A menu surfaces the basic commands (New File, Open Folder…, Quit, + decided extras) discoverably, reusing existing actions and the overlay-menu pattern.
- All flows testable in the headless harness (`src/app/headless_tests.rs`) per repo convention.

### Non-Goals

- No file manager replacement: no rename/delete/move UI in the explorer beyond what exists (pending decision on internal drag).
- No multi-window or tab support.
- No new rendering/preview behavior.
- (Pending interview) internal drag-to-move within the tree may be deferred.

## 3. Users and Flows

Primary user: the repo owner (Markdown writer, terminal-comfortable, Ubuntu 24.04 + macOS).

1. **CLI open**: user runs `slate-md ~/notes` in a terminal → window opens with `notes` as explorer root (recent list updated). Pending decisions: file argument, invalid path, multiple args.
2. **DnD copy**: user drags `photo.png` + `spec.md` from the file manager onto the explorer → drop indicator shows the target → drop copies into the target folder → tree refreshes (pending: non-md visibility, conflicts).
3. **Menu**: user opens the File menu (form pending decision) → picks "New File" → inline input flow (existing #66); "Open Folder…" → native picker (existing); "Quit" → dirty-check dialog (existing).

## 4. Screen Inventory

| # | Screen | Purpose | New/Modified | Issues |
|---|--------|---------|--------------|--------|
| 1 | Menu bar / menu dropdown | Expose File (and possibly View/Help) commands | New | TBD |
| 2 | Explorer panel — drag & drop | Drop targets, indicator, conflict states | Modified | TBD |
| 3 | CLI entry (terminal surface) | `slate-md <path>` arg handling + error output | New (behavior spec, no GUI screen) | TBD |

## 5. Per-Screen Design

### 5.1 Menu bar / menu dropdown

- Purpose: discoverable access to basic commands.
- Layout: in-window menu-bar row between the title bar and the mode bar (decision #1, option A) — a single `File` menu; the row reserves space for future menus.
- Components and behavior (decision #2, Standard set): File → **New File** (⌘/Ctrl+N, existing `NewFile` → inline input flow #66), **Open Folder…** (⌘/Ctrl+O, existing `OpenFolder` → native `prompt_for_paths` picker), **Open Recent ▸** (submenu fed by `recent.rs`; click opens that folder and records it), **Save** (⌘/Ctrl+S, existing `SaveFile`), **Close File** (new `CloseFile` action — closes the current document back to the empty state; runs the dirty-document confirmation when dirty), **Quit** (⌘/Ctrl+Q, existing `QuitApp` guarded close). Menu opens on click; dismisses on outside click or Escape (`CancelMenu`).
- States: closed (default) / open (panel + full-window click catcher, `theme_menu.rs` pattern); Save / Close File disabled while no document is open.
- Interaction notes: no View/Help menus in this scope (Full set declined in decision #2); shortcuts mirror the existing keybindings.
- Mockups: `mockups/menu-form-option-a.html`

### 5.2 Explorer panel — drag & drop

- Purpose: copy external files/folders (OS file manager → app) into the tree at a user-chosen location.
- Layout: unchanged tree; drop affordances are row highlights + cursor states (decision #3, option A — strict folder targets).
- Components and behavior: drop targets = **folder rows** and the **explorer header** (header = workspace root, the single exception); hovering a valid target highlights the row (accent background + outline); collapsed folders auto-expand after ~0.6 s dwell; file rows and empty space show a no-drop cursor and reject the drag; on drop, GPUI `Div::on_drop` + `ExternalPaths` copies each payload into the target folder (folders recursively), then the tree refreshes.
- **Conflict handling (decision #5, option B):** a name clash never blocks and never overwrites — the incoming copy gets a " (2)"-style suffix (`spec.md → spec (2).md`); a bottom-right toast summarizes the result ("3 copied · 1 renamed: spec.md → spec (2).md").
- **Non-Markdown visibility (decision #6, option B):** the tree lists **all** files on disk; non-Markdown entries render as greyed italic rows (🖼/📄 icons per type); clicking one shows a "Markdown-only editor" notice toast instead of opening.
- **Internal drag (decision #7, in scope):** tree rows are also drag sources — dragging a row onto a folder target **moves** it (filesystem move, not copy); same target rules and highlight language as external drops. On conflict the move is **blocked with a notice toast** — no auto-rename for moves (decision #9); a document that is open, or open inside a moved folder, **stays open at the new path** (decision #10).
- States: idle / drag-over valid (row highlight) / drag-over invalid (no-drop cursor) / copying·moving / rename-suffix applied + toast / tree refresh.
- Interaction notes: external drops copy (decision #3 targets); internal drags move; both share the target/indicator language.
- Mockups: `mockups/dnd-target-option-a.html`; `mockups/dnd-conflict-option-a/b/c.html`; `mockups/dnd-nonmd-option-a/b.html`.

### 5.3 CLI entry

- Purpose: terminal-driven folder/file open.
- Behavior spec (decision #4): `slate-md <path>…` accepts **multiple paths**, each a directory or a file. Directory → explorer root = that directory (recorded in recents). File → open the file in the document pane and set root to its parent directory. Multiple paths under the single-window model: **last path wins**, ignored paths noted in the terminal (confirmed — decision #11). No args → current behavior (empty state + recents).
- States: success (window opens with root/file set) / invalid path → **terminal error message + exit 1, no window opened** (decision #8, strict) / no args (unchanged). `--help` and `--version` are provided (decision #8).

## 6. Visual Guidelines

- Light-first theme (decision #7 option B); existing tokens: `DIRTY_AMBER #f59e0b`, mode bar height 46px, backdrop `#00000066`.
- Menu dropdowns follow the `theme_menu.rs`/`folder_menu.rs` overlay pattern (panel + click catcher + Escape dismiss).
- Menu-bar row (decision #1): 30px, white background, 1px `#e4e4e7` bottom border; items 12.5px with 4px 10px padding; open/active item `#eef2ff` background + `#1d4ed8` text; dropdown panel white, 8px radius, `0 8px 24px rgba(0,0,0,.14)` shadow, shortcut hints right-aligned in mono 10.5px `#a1a1aa` (mockup `menu-form-option-a.html`).
- Drop target highlight: `#dbeafe` background + 1.5px `#2563eb` inset outline; just-copied/just-moved row gets the same blue outline; non-Markdown rows: `#a1a1aa` italic (mockups `dnd-target-option-a.html`, `dnd-nonmd-option-b.html`).
- Toasts: bottom-right of the window, `#1f2937` background, white 12px text, 8px radius, `0 8px 24px rgba(0,0,0,.3)` shadow; renamed/skipped items highlighted in accent color inside the toast (mockups `dnd-conflict-option-b/c.html`).

## 7. Decision Log

| # | Decision | Options | Choice | Rationale | Mockups | Date |
|---|----------|---------|--------|-----------|---------|------|
| 1 | Menu form | A classic menu bar / B mode-bar ⋯ dropdown / C macOS native + fallback | **A — classic in-window menu bar (File row)** | Editor convention, highest discoverability; user accepted the 30px vertical cost | menu-form-option-a/b/c.html | 2026-12-25 |
| 2 | File-menu command set | Minimal / Standard / Full | **Standard — New File · Open Folder… · Open Recent ▸ · Save · Close File · Quit** | Covers basic file ops without adding View/Help surfaces | menu-form-option-a.html | 2026-12-25 |
| 3 | DnD target rule | A folder-rows-only (+header=root) / B any-row→parent + hint chip | **A — strict folder targets; header = root exception** | Drop position visible at a glance; no surprise resolutions | dnd-target-option-a/b.html | 2026-12-25 |
| 4 | CLI arg scope | dir-only / dir+file / dir+file+multiple | **Directory + file + multiple paths** | Terminal workflow power; single-window semantics default in OQ-1 | — | 2026-12-25 |
| 5 | DnD conflict handling | A confirm dialog / B auto-rename + toast / C skip + toast | **B — auto-rename ("spec (2).md") + result toast** | Non-blocking, never overwrites originals; user accepts duplicate-accumulation risk | dnd-conflict-option-a/b/c.html | 2026-12-25 |
| 6 | Non-Markdown visibility | A md-only tree / B show-all greyed rows / C reject drops | **B — show all files; non-md greyed italic rows, click = notice toast** | Drop results visible in the tree immediately; user accepts tree noise | dnd-nonmd-option-a/b.html | 2026-12-25 |
| 7 | Internal drag scope | out of scope / in scope | **In scope — internal drag-move within the tree** | User extended scope beyond external copy | — | 2026-12-25 |
| 8 | CLI invalid path + flags | strict error+exit / open-with-notice / mkdir -p | **Strict — terminal error + exit 1, no window; `--help`/`--version` provided** | Predictable fail-fast for scripting | — | 2026-12-25 |
| 9 | Internal-move conflict | block+toast / auto-rename / overwrite dialog | **Block the move + notice toast (no auto-rename for moves)** | Moves shouldn't silently duplicate; blocking is explicit | — | 2026-12-25 |
| 10 | Open-document follow on move | follow / close / stale marker | **Follow — document stays open at the new path** | Least surprise; editing continues after move | — | 2026-12-25 |
| 11 | Multi-path semantics | last wins+notice / first wins+notice / reject | **Last path wins + terminal notice for ignored paths** | Confirms OQ-1 default | — | 2026-12-25 |

## 8. Open Questions

None — all resolved: OQ-1 confirmed in round 3 (decision #11); OQ-6 (decision #9) and OQ-7 (decision #10) resolved in round 3.

## 9. Registered Issues

Issue registration **deferred by user (2026-12-25)** — "우선 문서만 전달". No GitHub issues created. Planned list (pending approval):

| # | Planned issue | Scope | Depends on |
|---|---------------|-------|------------|
| 1 | feat: in-window File menu bar | menu-bar row + dropdown + `CloseFile` action (§5.1) | — |
| 2 | feat: drag & drop copy into explorer | external targets/indicator/auto-expand/rename+toast (§5.2) | — |
| 3 | feat: internal drag-move in explorer tree | move + block-on-conflict + open-doc follow (§5.2) | #2 |
| 4 | feat: show all files with greyed non-Markdown rows | tree visibility + click toast (§5.2) | — |
| 5 | feat: CLI path arguments | dir/file/multi-path, strict errors, `--help`/`--version` (§5.3) | — |

## Change Log

- v0.1 2026-12-25 — initial draft: requirements captured, codebase survey, screen inventory, open questions seeded.
- v0.2 2026-12-25 — round 1 decisions recorded (#1 menu bar A, #2 Standard contents, #3 strict folder DnD targets, #4 CLI dir+file+multi); §5.1–5.3 filled; open questions renumbered OQ-1..5.
- v0.3 2026-12-25 — round 2 decisions recorded (#5 auto-rename+toast, #6 show-all greyed non-md, #7 internal drag in scope, #8 strict CLI errors + flags); §5.2–5.3 updated; OQ-6/OQ-7 added for internal-move semantics.
- v0.4 2026-12-25 — round 3 decisions recorded (#9 internal-move block+toast, #10 open-doc follow, #11 multi-path last-wins); open questions cleared; §6 visual tokens filled; document complete pending user confirmation.
- v0.5 2026-12-25 — user confirmed the document (`status: confirmed`); issue registration deferred ("우선 문서만 전달") — planned 5-issue list recorded in §9, not created on GitHub.