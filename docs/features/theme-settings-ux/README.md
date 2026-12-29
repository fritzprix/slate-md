# Theme & Settings UX Redesign

Redesigns the hierarchy and usability of `slate-md`'s theme switching, settings panel, and live theme customizer:

- **Main View (Top Bar)**: Simplifies the `Themes` popover to fast theme switching + hover preview, with a single link to `Settings` for management and customization.
- **Settings Panel (`⚙`)**: Removes the duplicate `Light / Dark` section, visually separates `Reading` and `Themes`, adds `+ New Theme`, and consolidates all theme management and file/GitHub actions.
- **Theme Customizer**: Introduces collapsible accordion sections with clear descriptions, per-field `Reset`, layered `Escape` protection, and guided controls (searchable font picker with OS install hint, bounded numeric steppers, interactive color picker popover, and `SYNTAX_NAMES` picker).

## Quick Start / Usage

1. **Quick switch (Main View)**: Click `Themes` in the top bar to hover-preview and select `Built-in`, `Presets`, or `User Themes`, or click `Light | Dark` to toggle variants.
2. **Manage themes**: Click `⚙` (or `Manage & Customize Themes…` in the `Themes` popover) to open `Settings`, create a theme with `+ New Theme`, or expand `Theme Files & Import` for Import / GitHub Install / Folder / Rescan actions.
3. **Customize**: Click `Edit` or `Duplicate & Edit` to open the `Theme Customizer` in the right-side slot, use the guided font, stepper, color, and syntax pickers with live preview, and click `Save` or `Cancel`.

## SSOT Documents

- [SPEC.md](SPEC.md) — Problem statement, requirements (`REQ-001`–`REQ-011`), non-goals, constraints, and decision log.
- [DESIGN.md](DESIGN.md) — Component architecture, state/UI contracts, trade-offs, production readiness, and verification strategy.
- [MILESTONES.md](MILESTONES.md) — Ordered delivery milestones (`M1`–`M4: Production`) and objective exit criteria.
