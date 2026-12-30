# Settings Tabs + Keybinding Editor — Design Document

- status: confirmed
- version: 0.5
- feature-slug: settings-tabs-keybinding-editor
- created: 2026-12-30
- updated: 2026-12-30
- source-issue: #199, #200, #201 (originated from user-provided task text, 2026-12-30)

## 1. Requirement Summary

Two requirements from the user (original Korean):

1. 「현재 setting의 항목이 늘어나서 tab으로 구조화하는 방향 검토」 — the Settings panel keeps growing (Reading, Remote images, Themes + Theme Files & Import + GitHub install, Keybindings with preset/path/Open-file/Reload/warnings — all in one 300px scrollable right rail); review a tab-based restructuring.
2. 「key binding의 경우 action: key 조합 리스트가 표시되고 이것을 사용자가 변경할 수 있도록 하는 그리고 그렇게 설정된 것을 keybinding으로 추출할 수 있게」 — for keybindings: display the action→keys combination list, let the user change bindings in the UI, and extract what was configured as keybindings (persist user `[[binding]]` overrides into the portable `keybindings.toml`).

### Current-state facts (verified in code, 2026-12-30)

- `src/app/settings_panel.rs` (775 lines): single 300px right rail (`w(px(300.))`, left hairline border), collapsible `settings_section(id,label,caption)` blocks in order: Reading (column width rows) → Remote images (fetch toggle) → Themes (+ New Theme, per-theme Duplicate & Edit / Export…, "▾ Theme Files & Import" fold hosting Import, GitHub install, folder/editor access, Rescan) → conditional GitHub-install section → **Keybindings last** (explicit CI fold-stability comment, issue #193: the click-heavy section keeps a stable spot because fold boundaries are platform-metric dependent).
- Keybindings UI today: 4 preset rows (Default / Eclipse / Emacs / Vim; click applies live through the C2 keymap layer and patches the file's `preset` field), muted path row (config dir + `keybindings.toml`), "Open file" row (`ensure_template_file` creates the commented starter once), "Reload" row (re-reads manual edits live), validation warning rows + `settings-message` toast.
- `src/keybindings.rs` (1620 lines): `CATALOG` of 43 bindable action IDs (AddCursorAbove…ToggleCodeActions, Undo); preset tables (Default reproduces built-ins, Eclipse IDE scheme, Emacs readline scheme with Linux/Windows alternates, Vim empty — interceptor-driven); total resolver, precedence **user file > preset > built-in**, first occurrence of (keys, context) wins, one `Warning::DuplicateBinding` per skipped loser; portable `keybindings.toml` = `preset = "..."` + `[[binding]] keys = "..." action = "..."` (gpui keystroke syntax; optional `context = "editor"`), built/saved with `toml_edit` so comments, document order, and formatting survive round-trips; missing file → silent defaults, `Open file` → commented `TEMPLATE`.
- `src/keymap_layer.rs` (458 lines): live deterministic rebuild on preset/selection change (`keybindings::resolve(&[], preset, user).bindings` + built-ins snapshot); merged warnings surface in the panel.
- `src/app/vim_mode.rs`: the Vim preset is an interceptor state machine, **not** keymap-driven (`preset_bindings(Vim)` stays empty by design, OQ-04).
- Test idiom: headless probes drive `settings-*` debug selectors with `scroll_probe_into_panel` (full-visibility centre-click contract) — new UI must keep probe-friendly IDs.

## 2. Goals and Non-Goals

### Goals

- Restructure Settings into a tabbed overlay window with vertical 4-tab navigation (Decision 1, Option B) so the panel stops growing unbounded.
- A keybindings surface that lists the **effective** action→keys bindings (all 43 catalog actions with resolved keys + source: built-in / preset / user).
- In-UI rebinding: change an action's keys inline (Decision 2, Option A); changes apply live in memory and persist on explicit Save (`Save` button or `Ctrl-S`/`Cmd-S`, Decision 3) as user `[[binding]]` overrides in `keybindings.toml` ("extract as keybindings").
- Keep every existing behavior: preset selection rows, path/Open file/Reload, warning list + toast, offline-first, `toml_edit` round-trip fidelity, and Theme Customizer mutual exclusion.
- Keep headless testability (debug-selector probes, full-visibility centre-click idiom), no C-toolchain deps, no remote rendering.

### Non-Goals

- Editing the built-in gpui keymap itself (built-ins stay read-only; user overrides only).
- Rebinding individual keys inside the Vim modal tables (Vim remains interceptor-driven and read-only with an info banner per Decision 5 / OQ-04).
- Multi-key chord *sequences* (leader keys), macros, registers, text objects (OQ-04 deferrals stay).
- Migrating/rewriting existing `keybindings.toml` beyond preserving manual entries and comments.
- Visual redesign of themes/customizer beyond what tabbing forces.

## 3. Users and Flows

Primary users: slate-md users customizing keys; power users migrating between Eclipse/Emacs/Vim schemes; users with existing hand-edited `keybindings.toml`.

Flows:

1. Open Settings → switch between tabs (`General` / `Appearance` / `Keybindings` / `Files & Import`) → adjust reading/theme/keybinding settings.
2. Keybindings → browse the effective binding list (search/filter) → click a key cell to enter `Recording…` → capture a non-conflicting chord → live apply in memory → commit via Save (`Ctrl-S`/`Cmd-S`) to write user `[[binding]]` overrides to `keybindings.toml`.
3. Restore an action to preset/built-in (remove user overrides from draft, persisted on Save).
4. Hand-edit `keybindings.toml` externally → "Open file" / "Reload" flows keep working (Reload while dirty prompts Save/Discard); warnings surface conflicts.
5. Copy the single portable file to another machine (existing design property, unchanged).

## 4. Screen Inventory

| # | Screen | Purpose | New/Modified | Issues |
|---|--------|---------|--------------|--------|
| 1 | Settings shell (tabbed overlay) | Reorganize the growing panel into a 4-tab overlay window | Modified | #199 |
| 2 | Settings → Keybindings (binding list + editor + persistence) | Browse, change, and persist action→keys bindings | New | #200, #201 |

## 5. Per-Screen Design

### 5.1 Settings shell (tabbed) — **Option B confirmed (Decision 1)**

- Purpose: replace the ever-growing 300px right rail with a dedicated overlay settings window; vertical nav isolates each concern so the panel can keep growing without hurting the others.
- Layout: modal-style in-app overlay window (`~920×600`, responsively clamped to viewport bounds such as `min(920px, window_w - 48px)` × `min(600px, window_h - 48px)`) centered over the editor with a dimmed scrim; left vertical nav column (`General` / `Appearance` / `Keybindings` / `Files & Import`); right scrollable content pane per tab. Editor remains visible behind; no layout shift of the editor itself.
- Components and behavior: nav rows (selected row accent-filled per mockup); content panes reuse the existing `settings_section` idiom and row controls:
  - **General**: Reading (column width), Remote images (fetch toggle).
  - **Appearance**: `+ New Theme`, Built-in (Duplicate & Edit), built-in presets (Duplicate & Edit, Export…), and user theme rows (`Edit`, `Export…`, `Delete`, `Update`).
  - **Keybindings**: M1 (#199) migrates the existing Keybindings section intact (4 presets, path, Open file, Reload, warnings) to avoid regressions; M2 (#200) replaces it with the binding table (5.2).
  - **Files & Import**: Import…, Install from GitHub… (including inline GitHub install form), Open Themes Folder, Open in External Editor, Rescan (dedicated tab; no nested fold required).
  - **Shared feedback**: `settings-message` stays visible in an overlay-level footer/banner across tabs; `settings_invalid` surfaces in `Files & Import` (or shared feedback area).
- States: open/closed; per-tab selection; focus trap / editor keystroke guard inside the overlay; Theme Customizer mutual exclusion (clicking `+ New Theme` / `Edit` / `Duplicate & Edit` closes the overlay and opens Customizer; `⚙` remains a no-op while Customizer is open); unsaved-capture state interaction (see 5.2).
- Interaction notes: **ESC closes the overlay when no capture is active** (existing `CancelMenu`-style ESC semantics); while a keybinding row is Recording, ESC cancels the capture first, a second ESC closes the window. Container probe updates to `settings-overlay` with tab probes `settings-tab-{general,appearance,keybindings,files}`, while existing inner row probe IDs (`settings-width-*`, `settings-remote-*`, `settings-theme-*`, `settings-keybinding-preset-*`, etc.) remain stable — keeping the full-visibility centre-click contract.
- Mockups: `mockups/settings-layout-option-b.html` (rejected alternatives: `-option-a.html`, `-option-c.html`)

### 5.2 Settings → Keybindings (binding list + editor) — **Option A confirmed (Decision 2)**

- Purpose: list every catalog action with its effective keys + source; rebind inline; persist user overrides to `keybindings.toml`.
- Layout: full-width table inside the Keybindings tab: ACTION / KEYS (click to rebind) / SOURCE (+ Restore) columns; search filter over the 43 actions; preset selector, Open file, Reload, and Save button in the tab header area; footer shows file path + dirty/saved status (explicit save, superseding the Round-1 mockup's "saved automatically" text) + warning count.
- Components and behavior: per-row key chips (multiple bindings shown); click a key chip/cell → row enters **Recording…** state; next non-modifier keystroke is captured, **conflicting chords are rejected inline** (`"이 키는 이미 <Action>가 사용 중"` — Decision 4, checking the effective `Context::Editor` map and reserved app-level shortcuts such as `ctrl-s`/`cmd-s` and `escape`), the row stays in Recording until a free chord is captured or Esc cancels; captured changes apply **live** in memory via `keymap_layer` draft/rebuild APIs (`active_user_bindings`, `set_user_bindings`) without touching disk, and only persist on **explicit Save** (`Save` button or cross-platform **`Ctrl-S` / `Cmd-S`**; Decision 3), with an `"unsaved changes"` badge until then; preset switches participate in the same explicit-save dirty state so dirty edits are never partially written; user overrides written as `[[binding]]` entries + `preset` field (`toml_edit` round-trip preserves comments/order); per-action **Restore** removes user overrides from the draft (falls back to preset/built-in; persisted on Save); source badges `built-in` / `preset(<name>)` / `user`. Multi-key and rebind semantics handle overriding/unbinding existing keys deterministically so Decision 4 never causes a conflict-block deadlock.
- States: normal; Recording (row highlighted, `"press new keys — Esc cancels"`); conflict-rejected (inline red hint on the key cell, capture continues); dirty (`"unsaved changes"` badge + enabled Save button); saved indicator after write; read-only banner under the Vim preset (Decision 5: `"Vim 모드는 내장 인터셉터로 동작 — 키맵 편집 불필요"`, rows non-interactive).
- Interaction notes: Esc cancels capture (a second Esc closes the overlay, §5.1); modifier-only chords (e.g. bare Shift) are not accepted as bindings — capture continues until a non-modifier key completes a chord; while the Settings overlay is open on the Keybindings tab and not Recording, `Ctrl-S`/`Cmd-S` saves keybindings instead of triggering document `SaveFile` (and while Recording, never accidentally saves the Markdown document); closing the overlay or clicking Reload with dirty changes prompts **Save / Discard** (Discard reverts the live keymap to the last saved/loaded state).
- Mockups: `mockups/keybinding-editor-option-a.html` (rejected alternatives: `-option-b.html`, `-option-c.html`)

## 6. Visual Guidelines

Inherit the existing theme token set (`ThemeColors`: `panel_bg`, `hairline`, `ink`, `muted`, `accent`), the `settings_section` header idiom (label + muted caption), and row styling (`settings_row` / `settings_action_row`, muted `text_xs` for quiet states). Left vertical nav column uses a subtle surface tint with a hairline right border and an accent-filled active tab row (per Decision 1 / `settings-layout-option-b.html`).

## 7. Decision Log

| # | Decision | Options | Choice | Rationale | Mockups | Date |
|---|----------|---------|--------|-----------|---------|------|
| 1 | Settings tab layout | A: rail horizontal 3-tab bar / B: overlay window + left vertical 4-tab nav / C: rail 2-tab segment | **B — overlay settings window + left vertical nav (General / Appearance / Keybindings / Files & Import)** | User choice (round 1, Q1). Most room for the 43-row binding table and per-tab content; vertical nav scales as sections keep growing. Costs: overlay focus/ESC semantics and probe reconstruction vs the 300px rail. | `mockups/settings-layout-option-b.html` (vs `-a`, `-c`) | 2026-12-30 |
| 2 | Keybinding editor interaction model | A: inline rebind table (click key cell → Recording… → capture → live apply + autosave) / B: master-detail list+panel / C: read-only viewer + file edit | **A — inline rebind table with capture state** | User choice (round 1, Q2). Fastest edit loop; keeps the action→keys list as the primary view required by the original request. Costs: capture/Escape/conflict states must be designed (round 2). | `mockups/keybinding-editor-option-a.html` (vs `-b`, `-c`) | 2026-12-30 |
| 3 | Save semantics for rebinding | A: autosave on capture / B: explicit save (live apply + Save button or Cmd-S, unsaved badge) / C: autosave + undo toast | **B — explicit save** | User choice (round 2, Q3). Live preview without touching the file until the user commits; avoids surprise file writes during exploratory rebinding. Unsaved changes shown as a badge; Save/Cmd-S writes user `[[binding]]` overrides via toml_edit. | round-2 interview (no dedicated mockup; Option A mockup footer's "saved automatically" note is superseded) | 2026-12-30 |
| 4 | Conflict UX | A: accept + inline first-wins warning / B: block — reject the chord, show "already used by X", prompt for another key / C: replace-or-keep dialog | **B — block conflicting chords** | User choice (round 2, Q4). Prevents silent dead bindings; capture stays in Recording state until a non-conflicting chord is entered or Esc cancels. Consistent with first-occurrence-wins resolver semantics (the loser simply never gets committed). | round-2 interview | 2026-12-30 |
| 5 | Vim preset scope | A: read-only table + info banner / B: full editing with per-mode contexts / C: defer to implementation | **A — read-only under Vim preset** | User choice (round 2, Q5). Vim is interceptor-driven (OQ-04); its motions/modes are not keymap entries, so the table shows a banner "Vim 모드는 내장 인터셉터로 동작 — 키맵 편집 불필요" and rows are read-only. Keeps the current architecture untouched. | round-2 interview | 2026-12-30 |

## 8. Open Questions

_None._ All resolved:

- ~~Tab layout/placement and taxonomy~~ → Decision 1 (Option B).
- ~~Keybinding editor interaction model~~ → Decision 2 (Option A).
- ~~Capture semantics / save timing~~ → Decisions 3–4 (explicit save; conflict block) + Esc-cancels-capture and modifier-only-chord rules in §5.2.
- ~~Vim preset scope~~ → Decision 5 (read-only + banner).
- Probe strategy → engineering decision recorded in §5.1/§5.2: container probe `settings-overlay` + tab probes `settings-tab-*` while keeping existing inner row IDs stable; new `keybinding-row-*`, `keybinding-capture-*`, `keybinding-save-*` IDs keep the full-visibility centre-click contract. No user decision required.

## 9. Registered Issues

| # | Issue | Title | URL |
|---|-------|-------|-----|
| M1 | #199 | feat(settings): overlay settings window with vertical 4-tab nav (M1) | https://github.com/fritzprix/slate-md/issues/199 |
| M2 | #200 | feat(keybindings): effective-binding table with inline rebind capture (M2) | https://github.com/fritzprix/slate-md/issues/200 |
| M3 | #201 | feat(keybindings): explicit save, toml_edit round-trip, and Restore persistence (M3) | https://github.com/fritzprix/slate-md/issues/201 |

## Change Log

- v0.1 2026-12-30 — initial draft (Phase 1 grasp: requirements + codebase survey).
- v0.2 2026-12-30 — round-1 decisions recorded: Decision 1 = Option B (overlay + vertical nav), Decision 2 = Option A (inline rebind table); §5.1/§5.2 filled with confirmed layouts; Open Questions updated.
- v0.3 2026-12-30 — round-2 decisions recorded: Decision 3 = explicit save (Save/Cmd-S + dirty badge), Decision 4 = conflict block, Decision 5 = Vim read-only banner; §5.2 finalized; Open Questions empty. Awaiting user confirmation → status flip.
- v0.4 2026-12-30 — user confirmed (Q6): status → confirmed. Issue plan (Q7): 3 issues — ① overlay shell ② binding table + capture UI ③ save/persistence.
- v0.5 2026-12-30 — issues registered (#199, #200, #201) and audited: synced header version/source-issue, removed draft/TBD placeholders, resolved `autosave` contradiction in §5.2, added cross-platform `Ctrl-S`/`Cmd-S` routing, M1 Keybindings migration, Customizer interaction, and probe strategy.
