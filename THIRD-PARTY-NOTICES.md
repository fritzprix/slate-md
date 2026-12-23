# Third-Party Notices

`slate-md` bundles the following third-party software through its Cargo
dependencies. Components whose licenses require attribution are listed
here first; `Cargo.lock` pins the exact versions shipped.

## graphviz-pure (EPL-2.0)

- **Crate**: `graphviz-pure` 1.2.0 — pulled in by `plantuml-core` 0.6
  with its default `graphviz` feature (slate-md issue #47).
- **License**: Eclipse Public License 2.0 (`EPL-2.0`)
- **Upstream**: <https://github.com/graphviz-pure/graphviz-pure>
- **crates.io**: <https://crates.io/crates/graphviz-pure/1.2.0>
- **Description**: a pure-Rust port of Graphviz 16.1.0 — DOT parsing,
  eight layout engines, and SVG rendering with no C and no FFI. Not
  affiliated with the Graphviz project.
- The full EPL-2.0 text is available at
  <https://www.eclipse.org/legal/epl-2.0/> and in the crate package.

## Other bundled components (permissive licenses)

Listed for completeness; these licenses permit redistribution with
attribution:

- `plantuml-core` 0.6 — MIT — <https://github.com/bjornharrtell/plantuml-rs>
- `resvg` / `usvg` 0.49 — Apache-2.0 OR MIT — <https://github.com/linebender/resvg>