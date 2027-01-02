# Session Restore

Automatically restores the last open workspace folder, active document, expanded explorer folders, document view mode, and sidebar collapse state when `slate-md` is relaunched.

## Quick Start / Usage

No configuration is required — session restore is always active:

1. Open a folder and a document in `slate-md`, expand folders in the explorer, and choose your preferred view mode (`Split Edit`, `Raw Markdown`, or `Full Rendered`) and sidebar state.
2. Quit and relaunch `slate-md` with no arguments: your previous workspace, open file, and layout state are restored automatically.
3. Launch with a CLI path (`slate-md <path>`): the CLI path takes precedence and becomes the newly saved session.
4. State is stored in `<config_dir>/session.toml` (separate from `ui-state.toml` and `theme-state.toml`). If a previously open folder or file was moved or deleted, `slate-md` degrades silently without error dialogs.

## SSOT Documents

- [SPEC.md](SPEC.md) — Problem statement, numbered requirements (`REQ-001`–`REQ-006`), non-goals, constraints, and decision log.
- [DESIGN.md](DESIGN.md) — Architecture, `session.toml` wire format, Rust module contracts, trade-offs (ADRs), and verification strategy.
- [MILESTONES.md](MILESTONES.md) — Ordered delivery milestones (`M1` → `M2: Production`) with objective exit criteria.
