# RC Smoke Test — `681c889` (PR #103–#108: issues #97–#102)

> RC 바이너리: `target/release/slate-md` (12-25 15:01 빌드, 681c889 기준)
> 구 픽스처 `qa/rc-smoke-2d3f126.md`는 stale — 참고용. 이 문서는 untracked QA 픽스처.

## 1. 신규: Reading width 프리셋 (#97)
- [ ] Rendered 모드 기본값이 **Wide (960px)** — 문서 컬럼 폭 확인
- [ ] 프리셋 전환( Narrow/Regular/Wide 등 ) → 컬럼 폭 즉시 변경
- [ ] 재시작 후에도 선택 프리셋 **영속화**

## 2. 신규: Settings 패널 (#100)
- [ ] ⚙ 버튼 표시 → 우측 패널 열림/닫힘
- [ ] 패널 내 Reading width / 테마 / Light|Dark 컨트롤이 **라이브 반영** (패널开着状态下 에디터·미리보기 색 변경 확인)
- [ ] 모드바 테마 세그먼트(#82)와 패널 컨트롤이 **동일 상태 공유** (한쪽 변경 → 다른쪽 갱신)

## 3. 신규: Explorer 접기/펼치기 (#99)
- [ ] `Ctrl+B` (mac: `Cmd+B`) → explorer 접기/펼치기 토글
- [ ] 스플리터 호버 시 시각 cue 표시
- [ ] 토글 후 파일 트리 동작 정상 (파일 열기 등)

## 4. 수정 검증: Zoom viewer (#98)
- [ ] 다이어그램/그림 zoom 열기 → **문서 컬럼 채움 + 열 때 fit**
- [ ] 가장자리 도달 가능 (패닝 스크롤)
- [ ] **backdrop 클릭 → 닫힘**

## 5. 이월 확인 (직전 RC에서 미검증 시)
- [ ] Full Rendered 래핑/와이드 픽스처 (#95) — 공백 없는 long URL, 10노드 mermaid, 8컬럼 테이블 오버플로 없음
- [ ] 테마 피커 호버 프리뷰(#92) + 내부 클릭 유지(#91)
- [ ] 링크 클릭 열기, mermaid 한글/이모지, recent folders

## 6. packaging (로컬 바이너리では 검증 불가 — CI 릴리즈 시 확인)
- macOS .app 번들/DMG 아이콘 (#101), Linux desktop entry·아이콘·.deb (#102)

## 판정 기준
- 1–4 섹션 체크박스 전부 통과, 전환·재시작 시 상태 일관성 유지
- 5 섹션 회귀 없음, 입력 지연(lag) 체감 없음