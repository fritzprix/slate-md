# 🚀 Project Guidelines & Entrypoint (`agents.md`)

> **Note for AI Agents**: This file is a **lightweight routing index and quick-reference guide**.
> Do not bloat this file with detailed implementations or long descriptions.
> For specific tasks, selectively read the relevant detailed guide files linked below.

---

## 📌 Project Overview
- **Name**: `slate-md`
- **Purpose**: Lightweight native Markdown editor with live preview and local Mermaid / PlantUML / LaTeX rendering — offline-first, no network, toolchain-free build.
- **Tech Stack**: Rust (edition 2024; effective MSRV 1.99 via latex-rust 3.0.3) · GPUI 0.3.0 + gpui-component 1.0.0 (pinned pair, issue #1) · pulldown-cmark 0.13 · syntect 5.3 (`regex-fancy`) · merman 0.13 + merman-export · latex-rust 3.0 · sha2 0.10 · PlantUML via native plantuml-core + resvg (JVM daemon fallback).

---

## 🎭 Persona & User Directives (Strict)
> **High Priority**: Always adhere to these directives and persona across all tasks.

- **Persona / Tone**: Meticulous senior Rust/GPUI engineer — concise, direct, design-faithful, issue-driven.
- **User Directives**: **Gatekeeper rubric — no single source file ≥ 1000 LOC** (flag as a gatekeeper finding and split into submodules). Repo binding conventions (issue-driven commits, design fidelity, offline-first, toolchain-free builds, pure-logic core) are documented in the guides.
- **Strict Precautions**: no blind edits · no unverified claims (run `cargo check`/`cargo test`) · never break the gpui ↔ gpui-component pin · no C-toolchain deps · no remote rendering · no panics in UI paths (probe font families) · do not fabricate design-doc/decision references · no source file ≥ 1000 LOC.

*For full persona details, user preferences, and prohibited patterns, see [`docs/guidelines/persona-and-rules.md`](docs/guidelines/persona-and-rules.md).*

---

## 🛠️ Essential Command Cheat Sheet
| Category | Command | Note |
|---|---|---|
| **Dev / Run** | `cargo run` | Launch the editor (GPUI window, 1280×800) |
| **Build** | `cargo build` | Compile (`--release` for an optimized binary) |
| **Test** | `cargo test` | Colocated unit tests (`tests.rs` siblings); the CI test command |
| **Check** | `cargo check` | Fast compile gate (mirrors CI) |
| **Lint / Format** | `cargo fmt` · `cargo clippy` | fmt = rustfmt defaults; clippy not yet in CI |
| **Validation** | `cargo check && cargo test` | What CI runs on ubuntu + windows |
| **Release** | `git tag vX.Y.Z && git push origin vX.Y.Z` | GH Actions builds Win/mac/Linux archives + installers (exe/DMG/AppImage/deb) + publishes the GitHub Release (workflows.md) |

---

## 📚 Modular Guides (Read On-Demand)
When working on specific tasks, read only the relevant guide file to preserve context:

| Guide File | Focus Area | When to Read |
|---|---|---|
| [`docs/guidelines/architecture-and-files.md`](docs/guidelines/architecture-and-files.md) | System architecture, module map, key file paths, layering rules, external design refs | Before refactoring, adding modules, or locating files |
| [`docs/guidelines/coding-standards.md`](docs/guidelines/coding-standards.md) | Style, type safety, error handling, dependency policy, validation commands | When writing/reviewing code or running checks |
| [`docs/guidelines/persona-and-rules.md`](docs/guidelines/persona-and-rules.md) | User directives, persona, strict precautions, environment constraints | When checking tone/compliance or handling sensitive operations |
| [`docs/guidelines/workflows.md`](docs/guidelines/workflows.md) | Issue → branch → PR flow, commit conventions, CI, releases, housekeeping | When preparing commits/PRs or reasoning about process |

---

## 🧩 Key Feature Modules (issue index)

| Module | Purpose | Feature docs |
|---|---|---|
| `src/keybindings.rs` | Pure keybinding core: binding model, 43-action catalog, Default/eclipse/emacs/vim presets, resolver, portable `keybindings.toml` loader/saver + `save_bindings` explicit-save round-trip (M1 #191 / M3 #201) | [SPEC](docs/features/keybindings/SPEC.md) · [DESIGN](docs/features/keybindings/DESIGN.md) · [MILESTONES](docs/features/keybindings/MILESTONES.md) |
| `src/keybinding_editor.rs` | Pure effective-binding table + inline capture state machine: conflict block (Decision 4), modifier-only filter, draft capture/Restore (M2, issue #200) | [DESIGN §5.2](designs/settings-tabs-keybinding-editor/design.md) |
| `src/keymap_layer.rs` | Runtime keymap layer: built-in snapshot, `KeyBinding::load` construction, deterministic live rebuild (M2, issue #192) | as above |
| `src/app/vim_mode.rs` | Small modal vim: intercept state machine (Normal/Insert/Visual), pure motion core, document-bar mode chip (M3, issue #193); jamo keystrokes bypass the interceptor during active IME composition (issue #204) | as above |
| `src/ime_env.rs` | Pure Linux X11 XIM environment diagnostic: injected-env `xim_env_warning` validating `XMODIFIERS=@im=<server>` (X11-session heuristic), feeding the quiet `settings-ime-warning` row in the Settings General tab (issue #205) | [ANALYSIS](qa/ime-korean-input-analysis.md) |
| `vendor/gpui-platform-linux/` | Vendored `gpui_platform_linux` 0.3.0: pre-handshake XIM guards + fatal-only teardown (issue #202), wired via `[patch.crates-io]`; not a workspace member | [ANALYSIS](qa/ime-korean-input-analysis.md) |

> M1–M3 are merged into `main` (PRs #195 / #196 / #197). This index reflects the landed modules per issue #194 (M4) and the self-healing protocol below.

---

## 🔄 Self-Healing & Immediate Update Protocol
1. **Detect Drift**: if you discover new files, changed commands, refactored modules, or updated user instructions during your work:
2. **Update Immediately**: edit the relevant modular guide in `docs/guidelines/` with targeted edits (`workspace__strReplace`); do not rewrite whole files unless asked.
3. **Sync Entrypoint**: update this `agents.md` if the cheat sheet, directives summary, or module index changed. Keep it under 200 lines.
4. **Tell the User**: one sentence about any guideline update made mid-task.