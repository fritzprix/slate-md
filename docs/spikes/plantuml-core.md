# Spike: `plantuml-core` as a native PlantUML renderer

> **Issue**: #44 — evaluate `plantuml-core` (pure-Rust PlantUML renderer, MIT) as a
> replacement / fallback for the local PlantUML JVM daemon used by `src/plantuml.rs`.
> **Date**: 2026-12-23 · **Status**: evaluated — **conditional Go** (see §9)
> **Scope**: this is a docs-only spike. No dependency, source, or CI changes are made
> here; adoption would be a follow-up implementation issue.

---

## 1. Question

`src/plantuml.rs` renders PlantUML by spawning a local JVM daemon
(`java -jar <app-data>/plantuml.jar -pipe -tpng …`) that speaks over **stdio
pipes** — each diagram is written to the daemon's stdin and stdout is read
until the terminal `IEND` PNG chunk (`src/plantuml.rs:4`, `:23-25`) — with
graceful degradation
(`RenderConfig` → `Unavailable` → `DiagramView` hint) when no JVM is present
(`src/plantuml.rs:1-31`, `:56`, `:73`, `:163`).

`plantuml-core` 0.6.1 (gitlab.com/…/plantuml-rs, MIT) claims to render PlantUML
diagrams to SVG in pure Rust with no JVM and no network. The spike answers:

1. Which diagram families actually render, with and without its `graphviz` feature?
2. Does it preserve slate-md's offline-first / no-network-includes posture?
3. What do licensing, binary size, dependency count, and MSRV cost?
4. Can its SVG output flow through the existing rasterization path?
5. **Go / No-Go** for adoption, and under which configuration?

## 2. Method

All prototypes lived **outside** the repository (throwaway `/tmp` projects, not
committed):

| Prototype | Purpose |
|---|---|
| `plantuml-spike` | render 7 diagrams × 2 feature variants; error/panic probes; SVG→PNG via resvg |
| `puml-size/{a,b,c}` | release-binary size: resvg-only baseline vs +plantuml-core (graphviz / no-graphviz) |
| `slate-dep-delta` | copy of slate-md's manifest + lockfile with `plantuml-core` added; `cargo tree` diff |

Diagrams exercised: sequence, class, state, activity (modern swimlanes **and**
legacy), component, C4-container (`!include <c4/C4_Container>`). Error probes:
missing bundled include, external URL include.

## 3. API surface (verified)

```rust
plantuml_core::render(&str) -> Result<String /* SVG */, Error>
// Error::{ NoDiagram, Unsupported(String), Syntax(String) }
```

- `BundledResolver` — bundled stdlib only; **no filesystem or network includes**.
- Features: `default = ["graphviz"]`, `graphviz = ["dep:graphviz-pure"]`.
- Crate: plantuml-core 0.6.1, **MIT**, `rust-version = 1.89`, edition 2021,
  repo `bjornharrtell/plantuml-rs`. Deps: `fancy-regex`, `log`, `md-5`, `regex`,
  `zip` + optional `graphviz-pure =1.2.0`.

## 4. Coverage matrix (measured)

SVG size / element counts from the prototype; "empty" = `Ok` with a 6×6, 0-element
SVG (no error surfaced — see §6 risk note):

| Diagram | `graphviz` ON (default) | `graphviz` OFF |
|---|---|---|
| sequence | ✅ 4,003 B / 20 el | ✅ identical (4,003 B / 20 el) |
| class | ✅ 3,037 B / 20 el | ❌ empty (364 B / 0 el) |
| state | ✅ 3,689 B / 19 el | ❌ empty (364 B / 0 el) |
| activity — modern swimlanes | ✅ 2,995 B / 23 el | ✅ identical (2,995 B / 23 el) |
| activity — legacy | ✅ 1,938 B / 9 el | ❌ empty (367 B / 0 el) |
| component | ✅ 2,265 B / 13 el | ❌ empty (370 B / 0 el) |
| C4-container (bundled include) | ✅ 15,292 B / 17 el | ❌ empty (370 B / 0 el) |

Upstream README (v0.6.1) additionally documents support for packet, chart, gantt,
timing, mindmap, WBS, salt, JSON/YAML/HCL, Chen EER, EBNF — with a fidelity report
of 736/846 in-scope fixtures against PlantUML 1.2026.11beta1 (19 accepted diffs;
4 C4/EBNF diagrams miss the layout target; 104 icon-library samples fail because
icon stdlibs are not bundled — note C4 *is* bundled and verified above).

**Finding beyond the crate's own degradation list**: *component* and *C4* diagrams
also render **empty** (not merely degraded) without the `graphviz` feature — the
upstream comment lists class/object/description/state/Chen EER/legacy activity/
JSON/YAML/HCL. Consequence: the no-graphviz variant is **not viable as a sole
renderer** for slate-md, which renders component and C4 diagrams today via the JVM.

## 5. Offline / security posture (verified)

| Probe | Result |
|---|---|
| `!include <does_not_exist/thing>` | `Err(Syntax, "cannot include <does_not_exist/thing> (line 1)")` — clean error, no panic |
| `!include https://example.com/evil.puml` | `Err(Syntax, "Cannot open URL (line 1)")` — **external URL includes blocked; no network I/O** |

The daemon's security property (no remote includes) is preserved by the crate.

## 6. Rasterization (verified)

slate-md already rasterizes Mermaid SVG→PNG with resvg 0.49 / usvg 0.49
(`Cargo.lock:5617`, `:6903`; merman-export chain, `Cargo.toml:65`) and bundles
fonts for it. Verified that **every** SVG produced above rasterizes to PNG with
the same pinned version:

```rust
let opts = resvg::usvg::Options::default();
let tree = resvg::usvg::Tree::from_str(&svg, &opts)?;
resvg::render(&tree, Transform::default(), &mut pixmap.as_mut())?;
```

So an adopted `plantuml-core` path plugs into the existing merman-export
rasterization + bundled-fonts path (`src/surfaces.rs:132-134`, `:161`) and the
`DiagramView::Image(Arc<[u8]>)` PNG-bytes contract (`src/plantuml.rs:103-105`)
with **no new rasterizer dependency**. Empty-SVG diagrams still "rasterize"
(a 6×6 PNG) — silent, hence the guard note below.

## 7. Costs

### 7.1 Binary size (release, x86_64-linux, identical resvg baseline)

| Probe | Contents | Size (B) | Δ vs baseline |
|---|---|---|---|
| A | resvg-only | 5,389,920 | — |
| B | + plantuml-core (default = graphviz) | 25,481,976 | **+20,092,056 (+373%)** |
| C | + plantuml-core (`default-features = false`) | 18,617,976 | +13,228,056 (+245%) |

`graphviz-pure` alone accounts for +6.9 MB (B−C); the +13.2 MB floor is dominated
by the embedded PlantUML stdlib (shipped via `zip`/deflate) plus regex machinery.
For contrast, today's JVM daemon costs **zero** in-binary bytes (external runtime,
already optional). **+20 MB is the single biggest cost of adoption.**

### 7.2 Dependency delta (experiment on slate-md's manifest+lock)

`cargo tree -e normal`: 744 → 764 lines; **+16 unique crates** with the default
feature (`+10` without graphviz): `plantuml-core`, `fancy-regex` 0.20, `log`,
`md-5` 0.11, `zip` 9.10, `zlib-rs`, `zopfli`, `typed-path`, `bit-set`, `bumpalo`,
`constant_time_eq`, `graphviz-pure` + 5 sub-crates. No version conflicts; the
existing lock resolves cleanly with the addition.

### 7.3 Licensing

- `plantuml-core`: **MIT** — compatible.
- `graphviz-pure` 1.2.0 (pulled by the default `graphviz` feature): **EPL-2.0**
  (verified in repo + manifest). File-level weak copyleft; unmodified use in an
  MIT-licensed project is permissible provided the EPL obligations for that
  component are met (source availability — satisfied upstream; document in
  NOTICE/THIRD-PARTY at adoption time). **Unavoidable if full diagram coverage
  is required** (§4): the no-graphviz build cannot render class/state/component/C4.

### 7.4 MSRV

slate-md declares `rust-version = "1.85"` (`Cargo.toml:8`) but the **effective**
MSRV is already ≈1.99 via latex-rust 3.0.3 (`Cargo.toml:50`, agents.md).
plantuml-core declares 1.89 — below the effective floor, so adoption does not move
it. Caveat: the resolver does not enforce `rust-version` for transitive crates
(no `resolver = "3"`), so a genuine 1.85–1.88 toolchain would fail at *compile*
time, not resolve time. Recommend bumping the declared `rust-version` when
adopting (honesty + CI clarity), independent of this crate.

### 7.5 Performance

Upstream claims 1.7 ms/diagram vs Java's 2.6 ms plus ~31 ms one-time init.
Spike timings were debug-build (5–800 ms first-render, C4 heaviest) and are **not**
a benchmark — treat as upstream-reported. The JVM daemon's per-window start cost
remains its real-world disadvantage regardless.

## 8. Integration sketch (if adopted)

- `PlantumlEngine` (`src/plantuml.rs:163`) is a `pub struct` — the app-facing
  pipeline owning the worker thread, the render cache, and the degradation
  state. Add a backend seam inside it: a small trait (or enum dispatch) with
  two implementations — the existing JVM pipe daemon, and a pure-Rust
  `plantuml-core` backend as the **default**; the JVM backend stays the
  fallback for `Err(Unsupported)` and behind the existing degradation hints
  (`RenderConfig`/`Unavailable`/`DiagramView`, `:56`/`:73`/`:103`).
- The render cache stores **PNG bytes** keyed by source SHA-256
  (`src/plantuml.rs:5-6`, `:173`) — rasterize plantuml-core's SVG to PNG
  (resvg 0.49) before caching, so the `DiagramView::Image` contract and the
  cache are reused unchanged.
- **Empty-render guard**: degraded diagrams return `Ok(empty SVG)` without the
  graphviz feature (§4) — always ship the default feature, and/or treat
  0-element SVGs as failures that fall through to the JVM engine.
- No CI change needed: `.github/workflows/ci.yml` already runs
  `cargo check` + `cargo test` on PRs to `main`.

## 9. Go / No-Go

**Conditional GO** — adopt `plantuml-core` 0.6.1 **with the default `graphviz`
feature** as the default PlantUML renderer, keeping the JVM daemon as fallback:

- ✅ Covers every diagram family slate-md renders today (incl. component/C4),
  offline-first preserved (URL includes blocked, §5), same pinned resvg rasterizer,
  no new conflicts, effective MSRV unchanged, no JVM needed on the common path.
- ⚠️ Conditions: (1) accept **+20 MB** binary growth (§7.1) — or defer adoption
  behind an opt-in feature and keep the JVM default until size budget allows;
  (2) document the **EPL-2.0** transitive (`graphviz-pure`, unmodified) in
  NOTICE/THIRD-PARTY (§7.3); (3) bump declared `rust-version` (§7.4);
  (4) implement the empty-render guard (§8).
- ❌ **No-Go** for the `default-features = false` variant as a sole renderer:
  class/state/component/C4/legacy-activity render empty (§4) — silent breakage of
  existing functionality.

**Not decided here** (follow-up implementation issue): feature-gating vs default
adoption, NOTICE wording, and a real benchmark of the SVG→PNG path.