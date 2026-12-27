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

## Bundled fonts (SIL Open Font License 1.1)

`slate-md` bundles six font families under the SIL Open Font License
1.1 (slate-md issue #158 — the built-in theme presets' typography).
The full OFL 1.1 text ships in `assets/fonts/licenses/*.txt` and is
redistributed with every binary release. Each family's copyright
notice (verbatim from its license file or the font's name table):

| Family | Copyright | License file |
|---|---|---|
| Inter | Copyright (c) 2016 The Inter Project Authors (https://github.com/rsms/inter) | `assets/fonts/licenses/Inter-OFL.txt` |
| JetBrains Mono | Copyright 2020 The JetBrains Mono Project Authors (https://github.com/JetBrains/JetBrainsMono) | `assets/fonts/licenses/JetBrainsMono-OFL.txt` |
| IBM Plex Sans | Copyright © 2017 IBM Corp. with Reserved Font Name "Plex" | `assets/fonts/licenses/IBMPlexSans-OFL.txt` |
| IBM Plex Mono | Copyright © 2017 IBM Corp. with Reserved Font Name "Plex" | `assets/fonts/licenses/IBMPlexMono-OFL.txt` |
| Source Serif 4 | Copyright 2014 - 2023 Adobe (http://www.adobe.com/), with Reserved Font Name ‘Source’. All Rights Reserved. Source is a trademark of Adobe in the United States and/or other countries. | `assets/fonts/licenses/SourceSerif4-OFL.txt` |
| Fira Code | Copyright 2014-2021 The Fira Code Project Authors (https://github.com/tonsky/FiraCode) | `assets/fonts/licenses/FiraCode-OFL.txt` |

The SIL Open Font License 1.1 text is available at
<https://openfontlicense.org/> and is mirrored in each license file
above. (`FiraCode-LICENSE.txt` carries the upstream install notes;
`FiraCode-OFL.txt` carries the OFL 1.1 text with its copyright line.)

## Other bundled components (permissive licenses)

Listed for completeness; these licenses permit redistribution with
attribution:

- `plantuml-core` 0.6 — MIT — <https://github.com/bjornharrtell/plantuml-rs>
- `resvg` / `usvg` 0.49 — Apache-2.0 OR MIT — <https://github.com/linebender/resvg>