# README 사용자 유입 관점 감사 — slate-md (2026-12-28, v0.5.0 기준)

> 감사 대상: 로컬 작업트리 `README.md`(104줄, 미커밋 문서 편집 포함) + GitHub 저장소 메타데이터
> 방법: 퍼널 프레임(발견→첫인상→결정→설치→첫실행→신뢰) + 자산 인벤토리 + 경쟁작(Zettlr, FOSS 마크다운 에디터 README 관행) 벤치마크
> 근거: `gh repo view` / `gh api topics` / `git ls-files` / 자산 실물 확인(`assets/showcase.png`는 placeholder 렌더 확인)

---

## 0. 한눈에 보는 평가

| 퍼널 단계 | 상태 | 핵심 문제 |
|---|---|---|
| 발견 (GitHub 검색/공유) | 🔴 | topics 0개, description이 개발자 지향, 소셜 프리뷰 없음 |
| 첫인상 (hero) | 🔴 | **실제 스크린샷 0장** — hero에 보이는 것이 없음. 배지 0개 |
| 결정 (특징/근거) | 🟡 | 차별점(오프라인·무의존성)이 긴 bullet 속에 묻힘. 체감 근거(용량/성능) 없음 |
| 설치 (다운로드) | 🔴 | 버전·플랫폼 직링크 CTA 없음. Linux glibc 요건 README에 없음 |
| 첫 실행 | 🟡 | quickstart 없음. `docs/showcase.md`(유일한 데모 문서)가 README에서 링크되지 않음(한국어Only) |
| 신뢰·커뮤니티 | 🟡 | CONTRIBUTING 없음. CI/릴리즈 배지로 신뢰 신호 재활용 가능 |

**총평**: 제품 자체의 차별점("순수 Rust로 전 렌더를 오프라인에서, Chromium/TeX/JVM 없이")은 강하지만, README가 그 약속을 **보여주지**(스크린샷 부재)하고 **가져다주지 않으며**(직접 다운로드 CTA 부재) **검색되지 않는다**(topics/설명 부재). 유입 병목은 전부 텍스트·설정 작업으로 해결 가능 — 코드 변경 불요.

---

## 1. P0 — 유입 전환을 직접 막는 결손

### P0-1. 실제 스크린샷/GIF 부재 (최대 임팩트)
- **증상**: README에 이미지 0장. 저장소 유일 PNG인 `assets/showcase.png`는 `scripts/gen-showcase-image.py`가 만든 **"showcase placeholder"**(그라디언트+문자) — 실물 확인 완료. 아이콘(`slate-md-icon.png`)만 존재.
- **유입 영향**: 마크다운 에디터는 "결과물 미리보기"가 구매/설치 결정 변수 1순위. Zettlr·MarkText·Obsidian 모두 hero 스크린샷(및 데모 GIF)을 최상단에 둔다.
- **조치**:
  1. X `:1`에서 앱 기동 후 Split Edit(다이어그램+수식 렌더된 문서) 캡처 → `assets/screenshot-hero.png`(1280×800 내외).
  2. 선택: 다이어그램 줌 뷰어 or Light↔Dark 전환 GIF 1개(`assets/demo.gif`) — 클릭→zoom이 차별점 데모에 최적.
  3. hero 태그라인 바로 아래 삽입(아래 §4 드래프트).
  4. GitHub social preview(1280×640)도 동일 소스로 생성해 저장소 설정에 등록.

### P0-2. 다운로드 CTA 부재 (버전·플랫폼 직링크)
- **증상**: Installation이 "GitHub Releases로 가세요"라는 한 문장 + 미서명 경고 1줄. 최신 버전(v0.5.0)이 README 어디에도 없음.
- **유입 영향**: 방문자가 releases 페이지에서 9개 에셋을 스스로 골라야 함 → 이탈 지점. 배지 1개 + 버튼 1줄로 해결되는 구간.
- **조치**: hero에 `[⬇ Download v0.5.0]` + 릴리즈 배지, Installation 표에 OS별 에셋 직링크와 OS별 첫-실행 경고(아래 §4 드래프트)를 추가. 미서명 처리를 Windows/macOS/Linux 3줄로 구체화(SmartScreen "Run anyway", Gatekeeper 우클릭→Open, Linux chmod/apt).

---

## 2. P1 — 발견·신뢰·설치 실패 방지

### P1-1. GitHub topics 0개 + description 개발자 지향
- **증상**: `gh api topics` = `[]`. description = "Lightweight native Markdown editor built with GPUI (Mermaid, PlantUML, LaTeX)" — "built with GPUI"는 사용자에게 무의미한 구현 정보.
- **조치**:
  - topics(최대 20): `markdown-editor` `markdown` `rust` `gpui` `mermaid` `plantuml` `latex` `offline-first` `live-preview` `markdown-renderer` `desktop-app` `typora-alternative`
  - description 재작성: *"Lightweight native Markdown editor — offline Mermaid, PlantUML & LaTeX rendering, live preview, themes. No Chromium, TeX, or JVM."* (`gh repo edit --description ... --add-topic ...`)

### P1-2. 배지 0개 — CI/릴리즈/ 라이선스 신호 미활용
- **증상**: CI는 매 PR/머지마다 green(방금 v0.5.0 릴리즈 검증), 라이선스는 MIT — 그런데 첫인상에 신호가 없음.
- **조치**: hero에 4–5개: CI(`actions/workflows/ci.yml/badge.svg`), latest release(`img.shields.io/github/v/release/...`), downloads total, License MIT, Rust MSRV. (Zettlr 6개 관행과 동일 수준)

### P1-3. 차별점(Value Proposition)이 구조 속에 묻힘
- **증상**: 태그라인 1줄이 기능 나열형. "100% offline"은 Features 세 번째 bullet의 소제목일 뿐. Features는 4줄+ 구현 디테일 bullet("splices only the edited block's byte range…") 다수 — 체인지로그 톤.
- **유입 영향**: 5초 안에 "나에게 왜 인가"가 안 보이면 이탈. Zettlr는 태그라인+스크린샷+6개 배지+링크 행으로 5초 안에 위치를 규정.
- **조치**: (a) 태그라인을 약속형으로 재작성(§4), (b) **Why slate-md?** 3-bullet 블록 신설 — 100% offline / zero runtime deps(Chromium·TeX·JVM 없음, 단일 네이티브 바이너리) / theme-aware rendering, (c) Features bullet를 1–2줄로 압축하고 디테일은 기존 `docs/features/*`(이미 존재)로 링크 이관.

### P1-4. 시스템 요구사항 누락 — Linux glibc 함정
- **증상**: Linux 바이너리는 glibc ≥ 2.39(Ubuntu 24.04+) 필요 — 릴리즈 노트에만 있고 README에 0회 등장. macOS/Windows 최소 버전도 미기재.
- **유입 영향**: Ubuntu 22.04 사용자가 설치 후 실패 → 별점/이슈로 유입이 이탈로 전환. 설치 전 판단 가능하게 하는 것이 지원 비용 절감.
- **조치**: Installation에 "Requirements" 표 추가(플랫폼별 최소 버전 + glibc floor + unsigned 처리 링크).

### P1-5. Quickstart / 첫 실행 경로 부재
- **증상**: 설치 후 "뭐부터?"가 없음. 유일한 데모 자산인 `docs/showcase.md`(전 렌더러 시연, 한국어)가 README에서 링크되지 않음(0회 참조).
- **조치**: 3-step quickstart 신설 — ① 설치 ② `slate-md docs/showcase.md` 실행(또는 Ctrl+O) ③ Full Rendered에서 다이어그램 클릭→줌. showcase 문서는 영어 버전(또는 영문 소제목) 병행 권장(P2-2).

### P1-6. CONTRIBUTING.md 부재
- **증상**: 기여 유입 경로 없음(issue→branch→PR flow, `cargo check && cargo test`, headless UI 하네스는 이미 자산).
- **조치**: `CONTRIBUTING.md` 1페이지 — 이슈 주도 flow, 테스트 명령, headless UI 테스트 안내, devloops 규칙 요약. README 링크 행에 추가.

---

## 3. P2 — 증폭 항목 (유입 확장)

- **P2-1. Social preview 미설정** — P0-1 스크린샷 소스로 1280×640 생성 후 저장소 설정. 공유 시 링크 미리보기가 첫인상.
- **P2-2. `docs/showcase.md` 한국어 Only** — 글로벌 유입에는 영어 버전이 유효. 번역본(`docs/showcase.en.md`) + README 양쪽 링크.
- **P2-3. 패키지 매니저 배포 없음** — Homebrew cask / winget / AUR / Flathub 부재(Zettlr는 6개 채널). 장기 로드맵으로 README에 "planned" 표기하거나 릴리즈 마일스톤화.
- **P2-4. "By the numbers" 근거 부재** — "Lightweight" 주장의 근거 없음. 실측: 릴리즈 에셋 28–50 MB(압축), 미스트립 바이너리 147 MB. 스트립 빌드 도입 시 수치 개선 + 성능(콜드스타트/RAM) 1줄 추가 권장.
- **P2-5. CHANGELOG.md 부재** — 릴리즈 자동 노트가 대체 중이나 CHANGELOG 링크/파일로 추적성 보강.
- **P2-6. awesome 리스트 등 외부 유입 채널** — awesome-rust / awesome-markdown* 등 등록(저장소 0 star 단계의 discoverability 보완).
- **P2-7. Building-from-source 상세(MSRV 1.99 경위, apt 패키지 목록)가 최상위 섹션** — `docs/BUILD.md`로 이관하고 README는 3줄+링크로 압축(기여자를 위한 정보는 유지하되 위치만).

---

## 4. 드래프트 스니펫 (적용 시 그대로 사용 가능)

### Hero 교체
```markdown
# slate-md

**Lightweight native Markdown editor with live preview — Mermaid, PlantUML, and
LaTeX rendered 100% offline. No Chromium, no TeX, no JVM.**

[![CI](https://github.com/fritzprix/slate-md/actions/workflows/ci.yml/badge.svg)](https://github.com/fritzprix/slate-md/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/fritzprix/slate-md)](https://github.com/fritzprix/slate-md/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/fritzprix/slate-md/total)](https://github.com/fritzprix/slate-md/releases)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Rust 1.99+](https://img.shields.io/badge/rust-1.99%2B-orange.svg)](#building-from-source)

**[ Download v0.5.0 ](https://github.com/fritzprix/slate-md/releases/latest)** —
Windows `setup.exe` · `.zip` — macOS `.dmg` · `.tar.gz` (Intel & Apple Silicon) —
Linux `AppImage` · `.deb` · `.tar.gz`

![slate-md Split Edit — Mermaid, PlantUML and LaTeX rendered offline](assets/screenshot-hero.png)

**Why slate-md?**
- **100% offline** — every diagram and formula renders on local worker threads; zero network calls.
- **Zero runtime dependencies** — native PlantUML renderer, pure-Rust Mermaid/LaTeX; one native GPUI binary instead of an Electron + Chromium + TeX stack.
- **Theme-aware rendering** — diagrams and math re-render in the active theme; four built-in presets plus validated user themes.
```

### Requirements + first-run (Installation 섹션 보강)
```markdown
### Requirements

| Platform | Minimum | Notes |
|---|---|---|
| Windows | 10 x86_64 | unsigned → SmartScreen: *More info → Run anyway* |
| macOS | 11+ | unsigned/notarized pending → right-click → *Open* |
| Linux | glibc ≥ 2.39 (Ubuntu 24.04+) | `chmod +x` AppImage or `apt install ./.deb` |

### Quickstart
1. Install from the table above, or build from source below.
2. Open a folder (`Ctrl/Cmd+O`) — or run `slate-md docs/showcase.md` to see every
   renderer (Mermaid, PlantUML, LaTeX, themes) in one document.
3. Switch to Full Rendered (`Ctrl/Cmd+3`) and click any diagram to zoom.
```

### 저장소 메타데이터 (명령)
```bash
gh repo edit fritzprix/slate-md \
  --description "Lightweight native Markdown editor — offline Mermaid, PlantUML & LaTeX rendering, live preview, themes. No Chromium, TeX, or JVM." \
  --add-topic markdown-editor --add-topic markdown --add-topic rust --add-topic gpui \
  --add-topic mermaid --add-topic plantuml --add-topic latex --add-topic offline-first \
  --add-topic live-preview --add-topic markdown-renderer
```

---

## 5. 우선순위 실행 목록

| # | 항목 | 레버 | 공수 |
|---|---|---|---|
| 1 | 스크린샷 캡처+hero 삽입 (P0-1) | X `:1` 캡처 세션 | 0.5일 |
| 2 | 다운로드 CTA + 배지 + Requirements/Quickstart (P0-2, P1-2, P1-4, P1-5) | README 편집 | 1시간 |
| 3 | topics + description 재작성 (P1-1) | `gh repo edit` | 5분 |
| 4 | Why-slate-md 블록 + Features 압축 (P1-3) | README 재구성 | 2시간 |
| 5 | CONTRIBUTING.md (P1-6) | 신규 작성 | 1시간 |
| 6 | social preview / showcase.en / BUILD.md 이관 / awesome 등록 (P2) | 후속 | 분산 |

> 참고: 로컬 미커밋 README 편집(theme-settings-ux 문서 링크)은 위 재구성 시 통합 필요 — 해당 링크는 untracked 문서 묶음 커밋 여부와 함께 판단.