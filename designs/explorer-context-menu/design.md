# Explorer Context Menu (New File / New Folder / Delete / Search) — Design Document

- status: confirmed
- version: 0.3
- feature-slug: explorer-context-menu
- created: 2026-12-25
- updated: 2026-12-25
- source-issue: user task text (2026-12-25): "explore에서 마우스 우클릭 context menu (새 파일, 새 폴더, 삭제, 검색)"

## 1. Requirement Summary

Add/extend a mouse right-click context menu in the explorer tree with four capabilities: **New File**, **New Folder**, **Delete**, **Search**.

### Codebase survey (current state)

| Area | Current behavior | Source |
|---|---|---|
| Folder right-click | Context menu already exists: cursor-anchored panel (160px, catcher overlay, Escape dismiss) with a **single "New File" entry** → inline input row (issue #7 decision #11 option C, issue #66) | `src/app/folder_menu.rs`, `src/app/explorer.rs` L362 |
| Inline new-file input | `pending_new_file` row under target folder; Enter creates + opens (`.md` appended when extension-less), Escape/blur cancels | `src/app/folder_menu.rs` |
| Header `[+ New File]` / ⌘N | Create into selected folder / workspace root | `src/app/explorer.rs`, `folder_menu.rs` |
| File rows | Click opens; **no right-click menu** | `src/app/explorer.rs` `file_row` |
| Empty space / header / tree background | **No menu** | — |
| New Folder / Delete / Search | **Not implemented anywhere** | grep: no `new folder`, no tree delete, no search |
| Overlay menu pattern | `folder_menu_overlay`: full-window catcher + absolute panel at `window.mouse_position()`; theme tokens `surface`, `control_border`, `hover_wash`, `ink` | `src/app/folder_menu.rs` |

## 2. Goals and Non-Goals

### Goals

- One coherent right-click context menu system across explorer targets (folder rows, file rows, empty space/header).
- New File and New Folder creation with a consistent inline-input UX.
- Delete with a confirmed, recoverable-enough flow.
- Search entry point from the explorer.

### Non-Goals

- Rename / duplicate / cut-copy-paste menu entries (unless added by interview decision).
- Full-text search engine; OS file-manager integration.
- Context menu outside the explorer (editor area, tabs).
- Multi-select tree rows.

## 3. Users and Flows

Primary user: slate-md author managing Markdown docs.
1. Right-click a folder row → menu with creation/delete/search entries scoped to that folder.
2. Right-click a file row → file-scoped entries.
3. Right-click empty tree space or header → workspace-root entries.
4. New File/New Folder → inline input → Enter commits, Escape cancels.
5. Delete → confirmation/undo per decision → tree refreshes.
6. Search → per decision (filter/overlay) → jump/open result.

## 4. Screen Inventory

| # | Screen | Purpose | New/Modified | Issues |
|---|--------|---------|--------------|--------|
| 1 | Explorer context menu overlay | Target-aware menu: entries, style, states | Modified (extends `folder_menu_overlay`) | TBD |
| 2 | Creation flow (New File / New Folder inline input) | Consistent inline create UX | Modified (extends `pending_new_file` pattern) | TBD |
| 3 | Delete flow (confirm/undo feedback) | Destructive-action safety + recovery | New | TBD |
| 4 | Search UX | Filter/overlay entry from explorer | New | TBD |

## 5. Per-Screen Design

### 5.1 Explorer context menu overlay

- Purpose: one right-click menu system for all explorer targets.
- Layout: **unified 5-entry menu** (decision #1, superseded entry count by decision #7) on folder rows, file rows, and empty tree space: New File · New Folder · Rename · Delete · Search. Visual style (decision #2): the existing `folder_menu_overlay` panel extended — 160px wide, `surface` bg, `control_border` 1px, `rounded_sm`, text-only entries with `hover_wash`, cursor-anchored at `window.mouse_position()`, full-window catcher, Escape dismiss.
- Components and behavior: entries scope to the clicked target — New File/New Folder create **into** the target folder (file row → its parent folder; empty space/header → workspace root); Rename renames the clicked target (file or folder) via an inline rename input on its row (name pre-selected, Enter commits, Escape cancels; a committed name that collides with an existing sibling keeps the input open and toasts "name already exists" — adopted default); Search opens the search UX scoped to the target folder; Delete acts on the clicked target (file → file delete; folder → recursive folder delete). On empty space/header the **Delete and Rename entries are greyed/disabled** (no meaningful target) — the single exception class to the unified menu.
- States: idle / open (panel at cursor) / entry hover / entry disabled (Delete on empty space) / closed via catcher click or Escape.
- Interaction notes: right-click replaces the current folder-only menu; left-click behavior unchanged (toggle/open/select).
- Mockups: `mockups/ctx-targets-option-a.html` (chosen); `ctx-style-option-a.html` (chosen).

### 5.2 Creation flow

- Purpose: New File + New Folder create with inline input under the target folder.
- Layout: decision #3 — New Folder reuses the New File inline-input pattern: after choosing the entry, the target folder expands and a single-line `Input` row renders under it (placeholder `untitled folder`), focused; Enter creates (`untitled folder` when empty; duplicate names get a " 2"-style suffix), Escape/blur cancels; tree refreshes after create. New File keeps its existing behavior (`.md` auto-extension, create + open).
- States: input focused / committed (folder or file created, tree refresh) / cancelled.
- Interaction notes: only one pending input at a time (superseding an entry point closes the previous input, per issue #66 guard).
- Mockups: `mockups/ctx-newfolder-option-a.html` (chosen).

### 5.3 Delete flow

- Purpose: delete file/folder safely with confirmation or undo.
- States: decision #4 — **file**: immediate delete + bottom-right dark toast (`"spec.md" deleted · Undo`, 5s); Undo restores from an in-app buffer. **Folder**: confirm modal (`Delete folder "docs"? Removes the folder and its N files.` + Cancel / red Delete); no undo after confirm.
- Destination (decision #6): every removal goes to the **OS trash**; file deletes additionally keep the in-app Undo — if the Undo window expires the file is still recoverable from the trash.
- Open-document case (decision #8): deleting the file of the open document deletes + closes it; the Undo action restores the file **and reopens the document with its content**.
- Mockups: `mockups/ctx-delete-option-c.html` (chosen); `ctx-delete-option-a/b.html` (alternatives).

### 5.4 Search UX

- Purpose: search entry from the explorer, scoped to the clicked target folder.
- Layout: decision #5 — an inline filter row at the top of the tree (focused on entry) plus, below the filtered tree, a **"matches in files" section**: one row per content hit (`file.md:LINE` in accent + a truncated context line in muted). Filename matches filter the tree live (folders containing matches auto-expand; clearing the filter restores the original tree).
- Components and behavior: content scan runs over `.md` files inside the scope folder (recursive), asynchronously with a loading indicator until results land; clicking a content hit opens the file and scrolls to the matched line; clicking a filtered tree row behaves as today.
- States: filter focused / scanning (loading) / results ready / no matches ("no matches" muted row) / filter cleared → tree restored.
- Interaction notes: Escape closes the filter and restores the tree; search never mutates the tree outside filter mode.
- Mockups: `mockups/ctx-search-option-c.html` (chosen); `ctx-search-option-a/b.html` (alternatives).

## 6. Visual Guidelines

- Existing menu tokens: `surface` bg, `control_border` 1px, `hover_wash` hover, `ink` text, `rounded_sm`, text_sm, 160px panel, cursor-anchored + catcher + Escape dismiss.
- New tokens (pending decision #2): icon column, shortcut hints, destructive color.

## 7. Decision Log

| # | Decision | Options | Choice | Rationale | Mockups | Date |
|---|----------|---------|--------|-----------|---------|------|
| 1 | Target matrix | A unified 4-item / B context-aware matrix / C matrix + global-only search | **A — unified: same 4 entries (New File, New Folder, Delete, Search) on folder rows, file rows, and empty space** | Simplest and most consistent menu; user accepts meaningless combos (Delete greyed on empty space) | ctx-targets-option-a/b/c.html | 2026-12-25 |
| 2 | Menu visual style | A extend plain 160px panel / B rich icons+shortcuts+red delete | **A — extend the existing plain 160px panel, text-only entries** | Visual continuity with the current folder menu; minimal implementation delta | ctx-style-option-a/b.html | 2026-12-25 |
| 3 | New Folder creation UX | A inline input row / B modal dialog / C immediate create + inline rename | **A — inline input row, identical pattern to New File (`pending_new_file` reuse)** | Zero learning cost; consistent interaction language | ctx-newfolder-option-a/b/c.html | 2026-12-25 |
| 4 | Delete flow | A confirm-every / B immediate + undo toast / C smart (file toast, folder modal) | **C — smart: file = immediate delete + 5s Undo toast; folder = confirm modal with child count** | Balances friction and safety by destruction radius | ctx-delete-option-a/b/c.html | 2026-12-25 |
| 5 | Search UX | A inline filter / B overlay results panel / C filter + content matches | **C — inline filter row + "matches in files" content section (grep-style)** | Strongest search power; user accepts scan cost + loading state | ctx-search-option-a/b/c.html | 2026-12-25 |
| 6 | Delete destination (OS level) | OS trash all / permanent / mixed file-perm-folder-trash | **OS trash for every delete; file deletes additionally keep the in-app Undo (5s)** | OS-level recovery safety net for both paths | — | 2026-12-25 |
| 7 | Rename entry | none / add as 5th entry / F2-only | **Yes — add Rename as a 5th unified entry (files and folders); supersedes the 4-entry set of decision #1** | Rename is a basic tree operation; unified menu extended | — | 2026-12-25 |
| 8 | Deleting an open (dirty) document | confirm+close / keep buffer open / delete+close+undo | **Delete + close; the Undo action restores the file and reopens the document (content included)** | Undo safety net removes the need for a pre-confirm | — | 2026-12-25 |

## 8. Open Questions

None — all resolved (OQ-5..8 → decisions #5..8). Adopted defaults recorded in §5.1 (rename collision: input stays open + toast) and §5.4 (scope = target folder, recursive, `.md` content only) — accepted at document confirmation.

## 9. Registered Issues

| # | Issue | Title | URL |
|---|-------|-------|-----|
| 123 | Context menu overlay | feat: unified explorer context menu (5 entries on all targets) | https://github.com/fritzprix/slate-md/issues/123 |
| 124 | Creation flow | feat: inline New Folder creation in explorer | https://github.com/fritzprix/slate-md/issues/124 |
| 125 | Delete flow | feat: smart delete with OS trash and Undo toast | https://github.com/fritzprix/slate-md/issues/125 |
| 126 | Search UX | feat: explorer search with inline filter and content matches | https://github.com/fritzprix/slate-md/issues/126 |

## Change Log

- v0.1 2026-12-25 — initial draft: requirement captured, codebase survey (existing folder menu + inline new-file input), screen inventory, OQ-1..8 seeded.
- v0.2 2026-12-25 — round 1 decisions recorded (#1 unified 4-entry menu, #2 plain panel extend, #3 inline-input New Folder, #4 smart delete); §5.1–5.3 filled; OQ-1..4 resolved, OQ-5..8 open.
- v0.3 2026-12-25 — round 2 decisions recorded (#5 search filter+content, #6 OS trash destination, #7 Rename 5th entry supersedes #1 entry count, #8 delete+close+undo for open docs); §5.1/§5.3/§5.4 finalized; open questions cleared.
- v0.4 2026-12-25 — user confirmed the document (`status: confirmed`); issues #123–#126 created on fritzprix/slate-md (labels ui, enhancement) and recorded in §9.