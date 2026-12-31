# 💻 Coding Standards & Validation (`coding-standards.md`)

> **Note for AI Agents**: Read this guide when writing, refactoring, or reviewing code, ensuring type safety, handling errors, or running test/build validation pipelines.

---

## 🎨 Code Style & Quality Standards

- **Language**: Rust, edition **2024**. `Cargo.toml` declares MSRV **1.85**, but the committed `Cargo.lock` resolves `latex-rust 3.0.3`, which requires **rustc ≥ 1.99** — cargo enforces dependency `rust-version` at resolution time, so the *effective* MSRV is 1.99. Keep the local toolchain current (`rustup update stable`).
- **Formatting**: rustfmt defaults — no `rustfmt.toml` in repo. Run `cargo fmt` before committing.
- **Linting**: no clippy config in repo; CI runs `cargo check` + `cargo test` only. `cargo clippy` is a recommended local pre-push gate.
- **Module layout**: one concern per module. When a top-level module grows, split it into `foo.rs` + `foo/` submodules with a colocated `foo/tests.rs` (pattern established by issues #26–#29).
- **File size limit (gatekeeper rubric)**: no single source file may reach **1000 LOC or more** (`>= 1000` lines). Any PR that adds a source file with `>= 1000` LOC, grows a file to `>= 1000` LOC, or leaves a touched source file at `>= 1000` LOC is a gatekeeper finding — split it into submodules per `docs/guidelines/workflows.md`.
- **Testing**: unit tests colocated as a `tests.rs` sibling wired with `#[cfg(test)]` (no `tests/` integration dir yet). Pure-logic modules must be covered; GPUI view code is validated through the pure helpers it wires.
- **Comment style**: English.
  - Top-level modules keep a `//!` doc comment recording **which issue(s)/decision(s)** shaped them — update it when behavior changes.
  - Comments explain *why* (constraints, pin rationale, sign conventions), not *what*.
  - Non-obvious public items get `///` doc comments (e.g., palette constants citing design doc §6).

---

## 🛡️ Type Safety Principles

- **No `unsafe`**: the crate currently contains zero `unsafe` blocks (verified across all 34 source files); keep it that way.
- Prefer exhaustive `match` and `Option`/`Result` over panicking accessors; avoid `.unwrap()`/`.expect()` on paths reachable from user input or I/O (test code excepted).
- Validate external shapes before use: pulldown-cmark events are handled defensively — unknown/skipped events never panic the parser (see `markdown.rs`).
- **Font safety**: GPUI panics when laying out text in a missing family — resolve/probe families via `TextSystem::resolve_font` before use (see `markdown_render.rs` typography notes).
- **Byte-range invariants**: edits must go through `rendered::splice` so untouched bytes stay untouched.
- Math-span parsing follows the documented guard rules in `markdown/math.rs` (e.g., `$5 and $10` stays literal prose); keep those tests green when touching span logic.

---

## 🚨 Error Handling & Resilience

- **Graceful degradation is mandatory**: a failing engine (missing JRE/jar, absent `dot`, rejected construct) shows source + a one-line hint; it never crashes or blocks the editor.
- **Daemon lifecycle**: the PlantUML daemon is dropped and respawned on unexpected EOF ("clean restart on crash"); unexpected output marks it broken.
- **No render churn**: a failed surface is not resubmitted within the session (issues #4/#5 deterministic-cache philosophy).
- **Logging**: runtime log file `app.log` (gitignored). Keep diagnostics minimal and non-blocking.

---

## 📦 Dependency Policy

- Pin versions with a rationale comment referencing the issue (see the header comments in `Cargo.toml`).
- **Toolchain-free rule**: prefer pure-Rust crates; avoid anything pulling onig/cmake/C compilers (hence `syntect` with `default-features = false` + `regex-fancy`).
- Keep version-coupled crates unified: gpui 0.3.0 ↔ gpui-component 1.0.0 (issue #1); merman ↔ merman-export pinned together (bundled fonts).
- Document load-bearing feature flags: `syntect`, `parity-svg`, `bundled-fonts`, `png`, `font-kit`/`wayland`/`x11`.

---

## 🧪 Testing & Validation Pipeline

Run before declaring any change done:

```bash
# Formatting
cargo fmt

# Compile gate (mirrors CI)
cargo check

# Unit tests (mirrors CI; the shell's test command per the CI comment)
cargo test

# Recommended local lint gate (not yet in CI)
cargo clippy

# Manual smoke test
cargo run
```

CI (`.github/workflows/ci.yml`) runs `cargo check` + `cargo test` on `ubuntu-latest` and `windows-latest` for pushes and PRs targeting `main`.