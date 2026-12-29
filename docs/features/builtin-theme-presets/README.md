# Built-in Developer Theme Presets

SSOT documentation for shipping four curated, developer-favorite built-in theme presets (**Nord**, **Catppuccin**, **Gruvbox**, and **Solarized**) with bundled SIL OFL 1.1 developer fonts and `schema = 2` `[typography]` support in `slate-md`.

## Overview

- **5 built-in choices**: Keeps the existing `Built-in` theme (`Light` / `Dark`) as the fresh-install default and adds 4 read-only embedded presets (`preset-nord`, `preset-catppuccin`, `preset-gruvbox`, `preset-solarized`).
- **Complete Light & Dark coverage**: Every preset populates all four surfaces (`preview`, `chrome`, `editor`, `syntax`) for both Light and Dark variants with **zero WCAG AA contrast warnings**.
- **Consistent cross-platform typography**: Bundles curated SIL OFL 1.1 developer fonts (`Inter`, `JetBrains Mono`, `IBM Plex Sans`, `IBM Plex Mono`, `Source Serif 4`, `Fira Code`) while preserving OS fallback for CJK/Korean and emoji.
- **Backward-compatible `schema = 2`**: Introduces optional `[typography]` while preserving 100% compatibility with existing `schema = 1` user themes and `theme-state.toml`.
- **Full UI integration**: Available in both the `Themes` picker (`Built-in` / `Presets` / `User Themes` with hover preview, `Duplicate`, and `Export`) and the `⚙ Settings` panel.

## Usage (Target Experience)

1. Open the **Themes** picker in the mode bar (or the **⚙ Settings** panel) and hover or click **Nord**, **Catppuccin**, **Gruvbox**, or **Solarized**.
2. Toggle **Light | Dark** in the mode bar to switch between each preset's Light and Dark variant.
3. Click **Duplicate** on any preset to create an editable copy in `<config>/themes/`, or **Export** to save its `.slate-theme.toml` file directly.

## Document Index

- [SPEC.md](SPEC.md) — Problem statement, numbered requirements (`REQ-001`–`REQ-009`), acceptance criteria, non-goals, constraints, and decision log.
- [DESIGN.md](DESIGN.md) — Architecture, component-to-requirement mapping, `schema = 2` `[typography]` & registry contracts, trade-offs, production readiness, and verification strategy.
- [MILESTONES.md](MILESTONES.md) — Ordered delivery milestones (`M1`, `M2`, `M3: Production`) with objective exit criteria.
