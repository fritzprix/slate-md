# Theme Customization & Sharing

Hybrid theme customization, standardized `schema = 2` manifests, hot-reload, and opt-in GitHub theme installation for `slate-md`.

## Overview

This feature extends `slate-md`'s existing TOML theme system (`designs/theme-plugin/design.md` v0.6) so users can:

- **Customize themes visually in-app** in a right-side live panel beside their open document (colors + typography + metadata), with instant preview, WCAG contrast warnings, atomic Save, and clean Cancel.
- **Edit `.slate-theme.toml` externally with hot-reload**: changes saved in any external editor apply automatically, with a safe conflict banner if the in-app customizer has unsaved edits.
- **Share and install themes via GitHub**: standardized single-file `schema = 2` manifests (`[meta]`, `[typography]`, `[source]`) that remain 100% backward-compatible with `schema = 1`, installable directly from `owner/repo`, `owner/repo@ref`, or GitHub `blob`/`raw` URLs under strict offline-first security guardrails.

## Quick Start / Usage (Target Workflow)

1. **Customize an existing theme**: Open `Themes` (mode bar) → click **Edit** on a user theme (or **Duplicate & Edit** on Built-in), or click **Customize…** in `⚙ Settings`. Adjust colors or typography while watching the open document update live, then click **Save**.
2. **Edit TOML directly**: Click **Open Themes Folder** to edit `<id>.slate-theme.toml` in your favorite editor; `slate-md` reloads it automatically on save.
3. **Install from GitHub**: Open `Themes` → **Install from GitHub…** → enter `owner/repo`, `owner/repo@v1.0.0`, or a GitHub file URL. Update later via the theme's manual **Update** button.

## SSOT Document Index

- [SPEC.md](SPEC.md) — Problem statement, numbered requirements (`REQ-001`–`REQ-010`) with acceptance criteria, non-goals, constraints, and decision log.
- [DESIGN.md](DESIGN.md) — Architecture, component-to-requirement mapping, `schema = 2` & Rust interface contracts, trade-offs, production readiness, and verification strategy.
- [MILESTONES.md](MILESTONES.md) — Ordered delivery milestones (`M1`–`M4: Production`) with objective exit criteria.
- [GUIDE.md](GUIDE.md) — User-facing Theme Authoring & GitHub Sharing Guide: validated `schema = 2` starter template, repository layouts, install/update flows, rate-limit workaround, and security guardrails (committed to the repo with issue #149 / PR #161).
