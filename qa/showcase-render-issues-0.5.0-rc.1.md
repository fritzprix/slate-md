# slate-md v0.5.0-rc.1 — showcase 렌더링 문제점 리포트 (감사 교정본)

- **대상**: `docs/showcase.md` (커밋 `0d2c59c`)를 `target/release/slate-md` (0.5.0-rc.1)로 연 결과
- **검증 방법**: 사용자 스크린샷 + 엔진·의존성 소스 코드 감사(`usvg` 0.49.0, `plantuml-core` 0.6.1, `src/plantuml/*`, `src/markdown/*`, `src/surfaces.rs`) + `plantuml.jar` 직접 재현.
- **상태**: 수정 **미착수** — 실제 수정 대상 4건 이슈 등록 완료(#165–#168).

## 결론 요약

| ID | 증상 | 성격 | 원인 한 줄 | 우선순위 | 이슈 |
|---|---|---|---|---|---|
| PL-01 | PlantUML 한글이 네모 박스(토푸) | 버그 | 네이티브 `fontdb`에 Cousine(Latin 전용)만 매 렌더마다 로드하고 시스템 폰트를 로드하지 않음(`usvg` 자체는 글리프 단위 폴백 지원) | 높음 | #166 |
| PL-02 | mindmap/WBS 다크 theme에서 텍스트 소실 | 버그 | `plantuml-core`의 `plantuml.skin` 기본값(`#F1F1F1` / `#181818`)은 `<style>` 기반인데 `theming.rs`가 레거시 `skinparam`만 주입 → 텍스트(`defaultFontColor`)만 다크 ink로 바뀌어 명도 역전 | 높음 | #167 |
| PL-03 | §2.9 nwdiag 에러 wall-of-text | 문서 버그 + 데몬 UX 버그 | (1) `docs/showcase.md` §2.9에 `nwdiag { … }` 래퍼 누락 등 문법 오류 (2) JVM `-pipe`가 문법 오류를 에러 PNG + stderr `ERROR`로 반환하는데 `daemon.rs`가 EOF에서만 stderr를 반영해 에러 PNG를 정상 캐시 | 중간 | #165(문서), #168(데몬) |
| PL-04 | 행렬 수식(§3.4)이 raw 텍스트로 노출 | 문서 버그 + 테스트 공백 (+ 파서 한계) | `$$` 블록 안 `=` 단독 줄 = setext H1 앵커 → 블록 분할 → `MathBlock` 미생성, 가드 테스트 침묵 통과. 부차: 줄 중간 `\\`가 단일 `\`로 이스케이프(`\\\\` 미적용) | 높음 | #165 |
| PL-05 | 이미지/원시 HTML 미처리 | 설계된 한계(버그 아님) | 이미지 파이프라인은 #2 scope 제외(`[image: alt]` 칩), HTML은 dim 소스 표시가 명세 동작 | 낮음(기능) | #169–#171(이미지), HTML 미생성 |

---

## PL-01 — PlantUML 한글 라벨이 네모 박스로 깨짐 (#166)

**증상**: 2.1 sequence / 2.2 class / 2.6 mindmap 등 한글 라벨이 `□ □ □`. 영문(`slate-md`, `PathBuf`, `(kind, source, theme)`)은 정상. 대조군인 Mermaid 1.9(한글·이모지)는 정상.

**원인** (`src/plantuml/native.rs`):
- `bundled_font_db()`(`native.rs:146-158`)가 매 렌더마다 `merman_export::bundled_font_data()`(Cousine Regular/Bold/Italic — **Latin 전용**)만 로드하고, 시스템 폰트를 로드하지 않는다.
- Mermaid 경로(#65, `src/surfaces.rs::try_system_font_context`)와 PDF 경로(`src/pdf_export/fonts.rs:251`, `db.load_system_fonts()`)만 시스템 폰트를 탐색한다.
- **`usvg` 0.49.0은 글리프 단위 자동 폴백 체인을 지원한다**(`usvg-0.49.0/src/text/layout.rs:1358-1439`, `FontResolver::default_fallback_selector()` in `usvg-0.49.0/src/text/mod.rs:157-205`). 현재 토푸가 뜨는 이유는 `usvg`가 단일 페이스라서가 아니라, `fontdb`에 Cousine 외의 페이스가 없기 때문이다.

**영향**: 한글(또는 CJK) 라벨을 쓰는 **모든** PlantUML 네이티브 렌더.

**수정 방향**:
1. `src/plantuml/native.rs`에서 `Arc<fontdb::Database>`를 `OnceLock`으로 프로세스당 1회 메모이제이션한다.
2. Cousine 번들 페이스를 먼저 로드하고 generic family 5종을 `"Cousine"`으로 유지한 상태에서 `db.load_system_fonts()`를 호출한다.
3. 결과: Latin 글리프는 Cousine이 그대로 처리(메트릭/외형 유지)하고, Cousine이 커버하지 못하는 한글/CJK 글리프만 `usvg` 폴백이 시스템 폰트로 자동 렌더한다.

**리스크**: 프로세스당 최초 1회 시스템 폰트 스캔 비용(`OnceLock`으로 격리); 시스템에 CJK 폰트가 아예 없는 호스트에서는 여전히 토푸(번들 CJK 서브셋이 별도 장기 과제).

---

## PL-02 — mindmap/WBS가 다크 theme에서 "빈 박스"로 보임 (#167)

**증상**: §2.6 mindmap / WBS 노드가 밝은 회색 박스 + 거의 안 보이는 텍스트. 사용자는 Solarized Dark만 정상으로 체감.

**측정 결과** (`plantuml_core::render` SVG & `Palette`/`preset-solarized.slate-theme.toml` 확인):

| theme | ink | rect fill | 텍스트 fill | 대비 |
|---|---|---|---|---|
| dark | `#E5E7EB` | `#F1F1F1` | `#E5E7EB` | ≈1.1:1 (소실) |
| light | `#1F2937` | `#F1F1F1` | `#1F2937` | ≈12.5:1 (정상) |
| solarized dark | `#93A1A1` | `#F1F1F1` | `#93A1A1` | ≈2.3:1 (흐리지만 가시 → "정상" 착각) |

**원인** (`plantuml-core` 0.6.1 & `src/plantuml/theming.rs`):
- `#F1F1F1`은 SVG 출력에 하드코딩된 것이 아니라, `plantuml-core-0.6.1/src/style/plantuml.skin:2,17`의 기본 스킨 규칙(`root { --common-background: #f1f1f1; LineColor #181818; BackGroundColor: var(--common-background); }`)에서 온다.
- `mindmap`(`src/mindmap/box_block.rs:57`)과 `wbs`는 `StyleBuilder`에서 `PName::BackGroundColor`·`PName::LineColor`를 읽는다.
- `src/plantuml/theming.rs`는 레거시 `skinparam`만 주입한다. `plantuml-core-0.6.1/src/style/skinparam.rs`에는 `defaultFontColor`만 `SName::Root`(359행)로 매핑되어 있고 mindmap/WBS 배경용 `skinparam` 매핑이 없다 → **텍스트 색만 다크 ink로 바뀌고 박스(`#F1F1F1`)와 커넥터(`#181818`)는 기본값에 고정**된다.
- `plantuml-core`는 PlantUML의 **`<style> … </style>` 블록을 지원**한다(`wbs/tests.rs:34`, `jsondiagram/tests.rs:34`).

**영향**: `@startmindmap`, `@startwbs` 및 기타 `<style>` 기반 패밀리(JSON/Gantt 등 확인 필요)의 다크 theme 렌더.

**수정 방향**:
1. 취성 높은 SVG 문자열 치환 대신 `src/plantuml/theming.rs`에서 `<style>` 블록으로 `mindmapDiagram`/`wbsDiagram`(및 영향 받는 타 `<style>` 패밀리)의 `BackGroundColor`(`surface`), `LineColor`(`accent`/`ink_dim`), `FontColor`(`ink`)를 주입한다.
2. `has_source_theme()`도 작성자 정의 `<style>` 블록을 감지해 원문을 보존하도록 보완한다(design decision #4).
3. 다크 테마 mindmap/WBS SVG에 `#F1F1F1`이 남지 않고 테마 `surface`가 적용됨을 단위 테스트로 고정한다.

**리스크**: `<style>` 블록이 다른 다이어그램 패밀리 파서에 부작용을 주지 않는지 전체 패밀리(sequence/class/activity/state/gantt/mindmap/wbs/salt/json)에 대해 회귀 테스트 필요.

---

## PL-03 — §2.9 nwdiag 문법 오류 + JVM 데몬의 에러 PNG 캐싱 (#165, #168)

**증상**: §2.9에서 PlantUML 배너 + 주입 `skinparam` 전체 + 소스 에코 + 빨간 에러문이 한 화면에 에러 **이미지**로 출력.

**재현** (`plantuml.jar -pipe -tpng` 직접 실행):
1. **`docs/showcase.md` §2.9 원문**(`nwdiag { … }` 누락 + `web01 - [ Firewall ]`):
   - `exit=200`, stdout: 에러 PNG, stderr: `ERROR / 1 / Maybe you forget 'nwdiag {' in your diagram ? / Some diagram description contains errors`.
2. **유효한 `nwdiag` 문법**(`@startnwdiag\nnwdiag { network Data { web01; db01; db02; } }\n@endnwdiag`):
   - 순정 입력: `exit=0`, `2113 bytes`, stderr 비어 있음.
   - `theme_skinparams` 21줄 + `!pragma layout smetana` 전체 주입: `exit=0`, `2071 bytes`, stderr 비어 있음.
   - 즉 **jar 자체의 문제가 아니라 §2.9의 문법 오류**가 1차 원인이다.

**원인 체인 (2건 분리)**:
1. **문서 문법 오류 (#165)**: `docs/showcase.md:332-339`의 `@startnwdiag` 블록에 `nwdiag { … }` 래퍼가 없고 문법이 잘못됨.
2. **데몬 UX 버그 (#168)**: JVM `-pipe` 모드는 문법 오류 시에도 프로세스를 유지한 채 stdout으로 **에러 PNG**를 내보내고 stderr에 `ERROR` 블록을 기록한다.
   - `Daemon::spawn`(`src/plantuml/daemon.rs:64-79`)은 stderr 리더 스레드가 **EOF 이후에만** `stderr_tail`에 반영(`*tail_c.lock() = acc`가 루프 밖)하므로, 데몬 생존 중에는 에러를 감지할 수 없다.
   - `Daemon::render`(`daemon.rs:97-118`)는 `read_one_image`가 PNG를 돌려주면 무조건 성공(`Outcome::Rendered`)으로 캐시해 에러 이미지를 그대로 노출한다.

**수정 방향**:
1. **문서 (#165)**: `docs/showcase.md` §2.9를 유효한 `nwdiag { … }` 문법으로 수정.
2. **데몬 (#168)**: `daemon.rs` stderr 리더를 증분 반영 + 단조 카운터로 바꾸고, 요청 전후 stderr에서 PlantUML `ERROR` 블록을 감지하면 에러 PNG를 폐기하고 한 줄 요약 메시지로 `Outcome::Failed` 반환(소스 보존).

**리스크**: stderr가 stdout PNG보다 미세하게 늦게 도달할 수 있으므로 요청 완료 직후 짧은 settle 확인이 필요.

---

## PL-04 — 행렬 수식(§3.4)이 raw 텍스트로 노출 + 가드 테스트 공백 (#165)

**증상**: `$$`가 그대로 보이고 행렬 소스가 큰 세리프 폰트(setext H1 스타일)로 노출; 마지막 줄만 본문 폰트.

**원인**:
- `docs/showcase.md:371-377`의 `$$ … $$` 블록 **안 `=` 한 글자 단독 줄**이 CommonMark setext H1 앵커로 해석 → 블록이 `Heading + Paragraph`로 분할.
- `display_math_inner`는 **Paragraph에만** 적용(`src/markdown/blocks.rs:36`) → 어느 쪽도 `Block::MathBlock`이 되지 않아 `collect_surfaces`에 수집되지 않음.
- 결과: **가드 테스트 `showcase_document_renders_every_surface_offline`이 이 블록을 전혀 검사하지 않고 침묵 통과**.
- 부차 결함: §3.4의 줄 중간 `\\`는 CommonMark 백슬래시 이스케이프로 **단일 `\`** 로 치환된다(§3.5–§3.6처럼 `\\\\`를 써야 `latex-rust`에 `\\`로 전달).
- 구조적 참고: `src/markdown.rs`가 `pulldown-cmark`의 `Options::ENABLE_MATH`를 켜지 않고 Paragraph 후처리로 `$$`를 자르기 때문에, 일반 사용자 문서에서도 단독 `=` / `---` 줄이나 `\\`가 들어간 `$$` 블록은 동일하게 깨진다(장기 파서 개선 여지).

**수정 방향 (#165)**:
1. 문서: `=`을 결과 줄 앞에 인라인(`= \begin{pmatrix}…`) + 행 구분자 `\\\\`.
2. 가드 테스트: `docs/showcase.md`의 `$$` 단독 줄 수 / 2 == `SurfaceKind::MathDisplay` 서피스 수 단언 추가.

---

## PL-05 — 이미지 / 원시 HTML 미처리 (버그 아님; 이미지 기능은 #169–#171로 분리)

**증상**: §4.7에서 이미지가 `[image: 쇼케이스 이미지]` 칩, raw HTML은 dim 소스 텍스트.

**원인**: 설계된 범위 제외. `src/markdown_render.rs:33-34` — "Raw HTML renders as dimmed monospace source text; images render as a `[image: alt]` chip (no image pipeline is in #2's scope)". `docs/showcase.md` §5에도 알려진 한계로 문서화됨.

**판단**: 결함 아님. 이미지 파이프라인은 `image-display` 기능(M1 #169, M2 #170, M3 #171; SSOT: `docs/features/image-display/`)으로 별도 분리되었으며, 원시 HTML은 v1 범위 외로 유지.

---

## 부록 — 가드 테스트의 구조적 사각지대

`showcase_document_renders_every_surface_offline`(`src/surfaces.rs:1077-1142`)는 (1) **PNG 바이트가 비어있지 않음**만 검사하고, (2) **`light_theme()`만 실행**한다. 그 결과:
- PL-04: 서피스 자체가 생성되지 않아 침묵 통과.
- PL-02: 다크 테마를 실행하지 않고, 색/대비도 보지 않아 텍스트 소실이 통과.
- PL-01: 유효한 PNG지만 토푸가 박힌 채 통과.

**강화 항목 (각 이슈와 함께 반영)**:
1. `$$` 블록 수 == `MathDisplay` 서피스 수 단언 + 다크 테마 실행 추가 (#165).
2. `native.rs` 공유 `fontdb`의 Cousine 유지 및 CJK 커버리지/렌더 검증 (#166).
3. 다크 테마 mindmap/WBS SVG에서 `#F1F1F1` 미사용 및 테마 `surface` 적용 단언 (#167).
4. JVM 데몬 에러 PNG + stderr `ERROR` 감지 단위 테스트 (#168).
