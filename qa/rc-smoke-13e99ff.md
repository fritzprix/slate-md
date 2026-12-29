# RC Smoke Test — `13e99ff` (v0.4.0 이후 전체: #113–#126 explorer/cli + #131–#135 render-theming-pdf)

> RC 바이너리: `target/release/slate-md` (12-27 08:06 빌드, `13e99ff` 기준, `cargo build --release` EXIT=0)
> 자동 검증: `cargo test` **433 passed / 0 failed** · GUI 기동 프로브 OK (X `:1`, 1280×800 창 생성 · 8s 무크래시)
> 구 픽스처 `qa/rc-smoke-681c889.md` · `qa/rc-smoke-2d3f126.md`는 stale — 참고용. 이 문서는 untracked QA 픽스처.
> 참고: 빌드 경고 1건 — `src/rendered.rs:38 apply_block_edit` dead_code (RC 차단 요소 아님, 정리 후보).

## 1. 신규: PDF export (#134–#135)
- [ ] 모드바 PDF export popover opens → 현재 문서 PDF 내보내기 동작
- [ ] File menu 의 PDF entry 도 동일 export 실행
- [ ] export 성공/실패 **toast 피드백** 표시
- [ ] PDF 내 diagram 이 **print-light 테마**로 렌더 (다크 테마 문서에서도 읽ible)
- [ ] 외부 도구 없이 동작 (offline pure-Rust engine — JRE/phantomjs 불필요)
- [ ] figure card 배경이 PDF 에도 테마 반영 (#132 연계)

## 2. 신규: 테마 팔로잉 렌더 (#131–#133)
- [ ] Mermaid / PlantUML / math PNG 가 Light↔Dark 전환 시 **테마 색으로 재렌더**
- [ ] PlantUML 블록 주석(`/' ... '/`) 안의 테마 지시문이 오탐지되지 않음
- [ ] figure card 배경이 미리보기 배경과 **seamless** (양 테마, #132)
- [ ] diagram zoom viewer 캔버스·backdrop 이 현재 테마와 일치 (#133)
- [ ] Light→Dark flip 후에도 figure card cap/geometry 유지 (#132 회귀 테스트와 수렴 확인)

## 3. 신규: Explorer 파일 조작 (#113–#126)
- [ ] 통합 context menu — 파일/폴더/빈 영역 모두에서 5 entries (#123)
- [ ] 트리가 **내부** drag-and-drop move (#116) · 외부 앱에서 folder row/header 로 **copy** (#115)
- [ ] smart delete → **OS trash** 이동 + undo toast (#125)
- [ ] inline New Folder 생성 + 형제 이름 dedup (#124)
- [ ] ancestor rename 시 selected_folder 하위 경로 remap (#123 fix)
- [ ] inline search filter — 내용 매치 포함, 입력 중 지연 없음 (#126)
- [ ] non-Markdown 파일 greyed row 표시 + shared toast (#113)
- [ ] File menu bar + CloseFile 동작 (#114)

## 4. 신규: CLI (#117)
- [ ] `slate-md <dir>` → explorer root 로 디렉터리 오픈
- [ ] `slate-md <file.md>` → 문서 패널 오픈 + 부모 dir 가 explorer root
- [ ] `--help` / `--version` 정상 (exit 0)
- [ ] 판독 불가 경로는 GPUI窗前 exit 1 + stderr 안내

## 5. 이월 확인 (직전 RC에서 미검증 시)
- [ ] Reading width 프리셋 영속화 (#97), Settings 패널 라이브 반영 (#100)
- [ ] 테마 피커 호버 프리뷰 (#92) + 내부 클릭 유지 (#91)
- [ ] Full Rendered 래핑/와이드 픽스처 (#95) 오버플로 없음

## 6. packaging (로컬 바이너리では 검증 불가 — CI 릴리즈 시 확인)
- Win setup `.exe` / macOS `.dmg` / Linux AppImage·`.deb` 아티팩트 (release.yml)

## 판정 기준
- 1–4 섹션 체크박스 전부 통과, 테마 전환·재시작 시 상태 일관성 유지
- 5 섹션 회귀 없음, 입력 지연(lag) 체감 없음
- PDF export 가 다크/라이트 양 테마에서 깨지지 않음