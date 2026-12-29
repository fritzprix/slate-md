# RC Smoke Test — `ff0ad35` (v0.5.0-rc.1 이후 전체: 30 commits / 12 PR — #165–#175 showcase·image·theme-ux + #187 image-cache)

> RC 바이너리: `target/release/slate-md` (12-28 01:17 빌드, `ff0ad35` 기준, `cargo build --release --locked` **EXIT=0 · 14.64s**, `--version` → `slate-md 0.5.0-rc.1`)
> 자동 검증: `cargo check` **EXIT=0 · warnings 0** · `cargo test` **648 passed / 0 failed** (rc.1 era 433에서 +215)
> GUI 기동 프로브: X `:1` — 결과 아래 §7에 기록
> 참고: 이 문서는 untracked QA 픽스처. 직전 픽스처 `qa/rc-smoke-13e99ff.md`(v0.4.0 era)는 stale — 참고용.
> 관련 감사 문서: `qa/showcase-render-issues-0.5.0-rc.1.md` (PL-01–PL-05; PL-01–04는 이번 범위에서 수정 머지됨)

## 0. 범위 (v0.5.0-rc.1..origin/main = 30 commits)
- **Showcase 렌더 수정**: #165 문서(nwdiag·행렬 수식) · #166 PlantUML CJK 폰트(PL-01) · #167 mindmap/WBS 다크 테마(PL-02) · #168 JVM 데몬 에러 PNG 감지(PL-03)
- **이미지 표시 M1–M3**: #169·#170·#171 (로컬 경로·`data:` URI·원격 URL 설정·SVG/WebP/GIF·showcase.asset) + #172 (MAX_BYTES+1 상한), #170 후속 fix(메모이제이션 fontdb 재사용, credential-bearing fetch target 거부)
- **Theme UX**: #173 accordion/Reset/layered Escape · #174 guided picker·stepper·color·syntax schema · #175 회귀 커버리지 + Theme & Settings 문서 정렬
- **이미지 캐시 스래시 수정**: #187 (전용 256 MiB 예산, open document key pinning, dimensions map으로 Pending 박스 예약, worker 1회 RenderImage 구축, RGBA 필드 제거로 엔트리당 메모리减半)

## 1. 신규: showcase 렌더 수정 검증 (#165–#168)
- [ ] `docs/showcase.md` §2.1/2.2/2.6 등 PlantUML **한글 라벨 정상 렌더** — 네모(토푸) 없음 (PL-01/#166)
- [ ] §2.6 mindmap / WBS가 **다크 테마에서 박스+커넥터+텍스트 모두 테마 색**으로 렌더 — 빈 박스 착각 해소 (PL-02/#167)
- [ ] §2.9 nwdiag가 **에러 wall-of-text가 아닌 다이어그램**으로 렌더 (#165 문서 수정)
- [ ] JVM 데몬: 고의 문법 오류 블록 → **에러 PNG가 아닌 한 줄 요약 실패 메시지**, 소스 보존, 이후 정상 블록 렌더 유지 (#168)
- [ ] §3.4 행렬 수식이 **raw 텍스트가 아닌 수식**으로 렌더 (#165)
- [ ] 가드 테스트 `showcase_document_renders_every_surface_offline` 수동 재확인: 다크 테마 포함 전 서피스 오프라인 렌더 (테스트는 통과 — GUI 체감 확인)

## 2. 신규: 이미지 표시 M1–M3 (#169–#172)
- [ ] `![alt](상대로컬경로)` 미리보기 렌더 + **PDF export에도 반영**
- [ ] `data:` URI 이미지 렌더
- [ ] 원격 URL: 설정 **default off → 미フェッチ**(칩/소스 표시), **on → 렌더**
- [ ] SVG / WebP / GIF 포맷 렌더 (정지 GIF 포함)
- [ ] MAX_BYTES 초과 이미지: 경고 표시, 크래시·행 bloating 없음 (#172 상한)
- [ ] credentialbearing fetch target 거부 동작 (fix `9030fdc`) — 사용자 체감 시나리오 재현
- [ ] oversized local-file 테스트와 consistency (fix `fa49393`)

## 3. 신규: 이미지 캐시 스래시 수정 (#187) — **이번 RC의 핵심 리스크 영역**
- [ ] **대형 문서**(디코딩 픽셀 합 > 64 MiB — 예: showcase 고해상도 이미지 다수) 연 뒤 하단까지 스크롤:
  - [ ] 이미지가 한 줄 칩으로 **collapse되지 않음** (evict-re-decode 사이클 정지)
  - [ ] 스크롤 중 블록이 아래 방향으로 **shifting/jitter 없음** (dimensions map이 Pending 박스 예약)
- [ ] 스크롤 정지 후 **CPU idle 복귀** (render-wake timer disarm — `htop`/`pidstat`로 확인)
- [ ] Light↔Dark 전환 시 이미지 레이아웃 **안정** (재배치 없음)
- [ ] 메모리: 이미지 캐시 전용 예산 256 MiB 내 유지, 엔트리당 메모리减半 확인 (RGBA 제거)
- [ ] 문서 닫기→재오픈, 탭 전환 시 캐시 pinning 이상 없음

## 4. 신규: Theme UX (#173–#175)
- [ ] Customizer: accordion 섹션 collapsible · **Reset** · Escape가 열린 picker 먼저 닫고 customizer 유지 (layered Escape)
- [ ] Guided font picker · bounded stepper · color picker `#rrggbb` 양방향 sync · filterable syntax schema list
- [ ] Settings 허브: `Theme Files & Import` (`Import…` / `Install from GitHub…` / `Open Themes Folder` / `Open in External Editor` / `Rescan`) 전부 동작
- [ ] 테마 전환·재시작 시 상태 일관성 (persist) — 이월 항목과 통합 확인

## 5. 이월 회귀 확인 (직전 RC에서 미검증 시)
- [ ] PDF export 다크/라이트 양 테마 (print-light 테마 렌더, toast 피드백)
- [ ] Explorer 파일 조작 5 entries / drag-and-drop / OS trash undo / inline search (#113–#126)
- [ ] CLI: `slate-md <dir>` / `<file.md>` / `--help` / `--version` / 판독 불가 경로 exit 1 (#117)
- [ ] Reading width 프리셋 영속화 · Settings 패널 라이브 반영 · 테마 피커 호버 프리뷰

## 6. packaging (로컬 바이너리로는 검증 불가 — CI 릴리즈 시 확인)
- [ ] 9 assets: `slate-md-<tag>-{linux-x86_64.tar.gz, windows-x86_64.zip, macos-aarch64.tar.gz, macos-x86_64.tar.gz}` + `{windows-x86_64-setup.exe, macos-aarch64.dmg, macos-x86_64.dmg, x86_64.AppImage}` + `slate-md_<version>_amd64.deb`
- [ ] rc.2 태그는 `-` 포함 → **prerelease로 출판** (의도된 동작)

## 7. GUI 기동 프로브 + 원격 CI (준비 단계 자동 실행 결과)
- [x] X `:1`에서 `target/release/slate-md` 기동 — **8초 무크래시 (ALIVE)** 후 종료
- [x] origin/main(`ff0ad35`) CI run **success** (PR #185–#188 모두 green)
- 참고: `libEGL/dri2` 경고는 헤드리스 환경의 표면적 경고 — RC 차단 요소 아님 (이전 프로브와 동일)

## 판정 기준
- 1–4 섹션 체크박스 전부 통과; 특히 §3 대형 문서 시나리오에서 collapse/shift/timer-thrash 재현 **없음**
- 5 섹션 회귀 없음, 입력 지연(lag) 체감 없음
- automated gate: `cargo check` EXIT=0 + `cargo test` 648/648 (준비 단계에서 확인 완료)