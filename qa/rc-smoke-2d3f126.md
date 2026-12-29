# RC Smoke Test — `2d3f126` (PR #96 + theme series #79–#92)

> RC 바이너리: `target/release/slate-md` (2d3f126 기준)
> 각 섹션을 모드(Split/Rendered) 전환하며 확인. 이 문서는 untracked QA 픽스처 — 필요 없으면 삭제.

## 1. Full Rendered 텍스트 래핑 (PR #96 수정 경로)
- 공백 없는 긴 문자열: `https://example.com/slate-md/release-candidate/integration/verification/qa/fixtures/very-long-unbroken-url-segment-0123456789/abcdef0123456789/segment-two/segment-three/segment-four/final-end-of-the-very-long-unbroken-string`
- 한영 혼합 장문: 릴리즈候选版本构建验证을 위한 래핑 테스트 — GPUI 렌더러가 와이드 픽스처를 피팅할 때 텍스트 오버플로가消失되지 않는지 확인.
- 200자+ 단일 단락: Lorem ipsum dolor sit amet consecutively without any line break opportunity embedded deep inside a paragraph that forces the renderer to wrap at viewport boundary rather than overflowing the pane horizontally.

## 2. 와이드 픽스처 피팅 (PR #96)
### 2.1 와이드 mermaid (10노드 병렬)
```mermaid
flowchart LR
  A[Node-01] --> B[Node-02]
  A --> C[Node-03]
  A --> D[Node-04]
  A --> E[Node-05]
  A --> F[Node-06]
  A --> G[Node-07]
  A --> H[Node-08]
  A --> I[Node-09]
  A --> J[Node-10]
```
### 2.2 와이드 테이블 (8컬럼)
| Col-A | Col-B | Col-C | Col-D | Col-E | Col-F | Col-G | Col-H |
|-------|-------|-------|-------|-------|-------|-------|-------|
| value-01 | value-02 | value-03 | value-04 | value-05 | value-06 | value-07 | value-08 |
| 값-한글 | 数值 | 日本語 | 값-한글 | 数值 | 日本語 | 값-한글 | 数值 |

### 2.3 인라인 수학 + 와이드 블록 수학
인라인 $E = mc^2$ 와 블록:
$$\int_{0}^{\infty} e^{-x^2}\,dx = \frac{\sqrt{\pi}}{2} \quad \text{(wide formula fitting check)}$$

## 3. 테마 시스템 (#79–#92)
- [ ] 모드바 Light|Dark 세그먼트 전환 → 크롬/에디터/미리보기 색 동시 변경 (#82, #80, #81)
- [ ] 테마 피커: 호버 프리뷰 표시 (#92) + **패널 내부 클릭 시 열림 유지** (#91 occlusion 수정 — 회귀 확인)
- [ ] 사용자 테마 TOML 임포트/관리 플로우 (#83 phase 2 — 관리 코어 동작 확인)
- [ ] 전환 후 재시작 → 테마 영속화 (#82)

## 4. 회귀 스폿체크 (이전 이슈)
- [ ] 링크 클릭 열기 (#64) — 위 URL 클릭
- [ ] mermaid 한글/이모지 (#65) — 아래다이어그램에 이모지 포함
- [ ] Recently opened folders (#63) — 폴더 없이 재기동
- [ ] 인라인 코드 높이/리스트 bullet 정렬 (#59)
- [ ] Split 에디터 스크롤 (#57)

```mermaid
flowchart TD
  K[한글 노드 🎨] --> E[emoji test ✅]
  E --> M[math $x^2$ inline]
```

## 판정 기준
- 1·2 섹션: Rendered 모드에서 **수평 오버플로/텍스트 잘림/픽스처 잘림 없음**, Split 모드 전환 시 즉시 반영
- 3 섹션: 모든 체크박스 통과
- 4 섹션: 체크박스 통과 (래그 없음 — 디바운스 체감 확인)