# slate-md 쇼케이스 — Mermaid · PlantUML · LaTeX

> **이 문서를 여는 법**
>
> ```bash
> ./target/release/slate-md docs/showcase.md
> # 또는 소스에서: cargo run -- docs/showcase.md
> ```
>
> 아래 모든 다이어그램과 수식은 **네트워크 없이 이 기계 안에서** 렌더됩니다.
> 브라우저·JS 런타임·헤드리스 Chromium·시스템 TeX·호스트 Graphviz 모두 필요 없습니다.
> 미리보기(Rendered) 모드가 아니면 ⚙ 또는 모드바에서 **Full Rendered**로 전환하세요.

---

## 0. 한눈에 보기 — 무얼, 어떻게 그리나

| 기능 | 트리거 (펜스/구문) | 렌더링 엔진 (모두 순수 Rust) | 화면 결과 |
|---|---|---|---|
| **Mermaid** | ```` ```mermaid ```` | `merman` 0.13 — Shoal 레이아웃 + `resvg` 라스터화 | 테마 색 PNG. **클릭 → 줌 뷰어** |
| **PlantUML** (네이티브) | ```` ```plantuml ```` | `plantuml-core` 0.6 + `graphviz-pure` + `resvg` | 테마 색 PNG. **클릭 → 줌 뷰어** |
| **PlantUML** (네이티브 미지원 패밀리) | 같은 펜스 | JVM 데몬 폴백 `java -jar <app-data>/plantuml.jar -pipe -tpng` | jar+JVM이 있으면 렌더, 없으면 **소스 보존 + 한 줄 안내** |
| **인라인 수식** | `$…$` | `latex-rust` 3.0 — STIX Two Math 폰트 내장 | 테마 잉크색의 **투명 PNG** (문장 안에 인라인) |
| **블록 수식** | `$$…$$` | `latex-rust` 3.0 (display 스타일) | figure card 안의 투명 PNG |
| **코드 하이라이트** | ```` ```rust ```` 등 임의 언어 | `syntect` 5.3 (TextMate, `regex-fancy`) | 앱 테마의 하이라이트 색 |
| **표 / 취소선 / 체크리스트** | GFM 구문 | `pulldown-cmark` 0.13 | 렌더 |

**테마 연동(이슈 #131–#133)** — Light/Dark 전환이나 프리셋(Nord · Catppuccin · Gruvbox · Solarized)
적용 시 모든 Mermaid/PlantUML/수식이 **새 테마 색으로 재렌더**됩니다.
렌더 캐시 키에 테마 해시가 포함되어 있으므로 테마를 되돌리면 캐시가 재사용되고,
다이어그램 줌 뷰어의 캔버스·배경과 figure card 배경도 현재 테마를 따릅니다.

**이 문서에서 직접 확인할 것**

- [ ] 다이어그램 클릭 → 줌 뷰어(25%~400%, `Esc`/`✕`/배경 클릭으로 종료)가 열린다
- [ ] 테마를 바꾸면 다이어그램·수식 색이 함께 바뀐다
- [ ] PDF export(모드바 popover 또는 File 메뉴) → 다이어그램이 **print-light** 테마로 내보내진다
- [ ] Split Edit(소스 | 미리보기)에서 소스를 고치면 미리보기가 즉시 갱신된다

---

## 1. Mermaid — `merman` 0.13 (오프라인, 35개 패밀리 컴파일)

### 1.1 Flowchart — 이 프로젝트의 렌더 경로

```mermaid
flowchart TD
  A[Markdown 소스] --> B{펜스 첫 토큰?}
  B -->|mermaid| C[merman 렌더러]
  B -->|plantuml| D[plantuml-core]
  B -->|rust 등| E[syntect 하이라이트]
  C --> F[PNG 바이트]
  D --> F
  F --> G[SHA-256 캐시]
  G --> H[figure card]
  H -->|클릭| I[줌 뷰어 25-400%]
```

### 1.2 Sequence diagram — 백그라운드 렌더 워커

```mermaid
sequenceDiagram
  participant UI as UI 스레드
  participant W as 렌더 워커
  participant C as 캐시
  UI->>W: (kind, source, theme) 요청
  W->>C: 테마 해시 포함 조회
  alt 캐시 히트
    C-->>W: PNG 바이트
  else 미스
    W->>W: merman / plantuml-core / latex-rust
    W->>C: 저장
  end
  W-->>UI: 프레임당 1회 폴링으로 전달
```

### 1.3 Class diagram — 서피스 엔진

```mermaid
classDiagram
  class SurfaceEngine {
    +new() SurfaceEngine
    +ensure_requests(blocks, theme)
    +poll()
    +snapshot(theme) Surfaces
  }
  class WorkerEngines {
    +mermaid Renderer
    +math_font Font
  }
  class DiagramTheme {
    +bool dark
    +u32 ink
    +hash_tag() [u8;32]
  }
  SurfaceEngine --> WorkerEngines : 워커 스레드
  SurfaceEngine --> DiagramTheme : 캐시 키
```

### 1.4 State diagram — 렌더 상태

```mermaid
stateDiagram-v2
  [*] --> Pending
  Pending --> Rendered : 엔진 성공
  Pending --> Failed : 엔진 오류
  Rendered --> [*]
  Failed --> Pending : 소스 수정
  note right of Failed
    오류 문구는 UI에
    그대로 표시됩니다
  end note
```

### 1.5 ER diagram — 스키마

```mermaid
erDiagram
  DOCUMENT ||--o{ BLOCK : contains
  DOCUMENT {
    string path
    string source
  }
  BLOCK ||--o{ INLINE : holds
  BLOCK {
    string kind
    int range_start
    int range_end
  }
  INLINE {
    string kind
    string text
  }
```

### 1.6 Gantt chart

```mermaid
gantt
  title slate-md 릴리스 준비 (예시)
  dateFormat  YYYY-MM-DD
  section 검증
  로컬 릴리즈 빌드      :done,    b1, 2026-12-27, 1d
  RC 스모크 테스트      :active,  b2, after b1, 2d
  section 배포
  v0.5.0-rc.1 태그     :         b3, after b2, 1d
  최종 v0.5.0          :         b4, after b3, 3d
```

### 1.7 Pie chart

```mermaid
pie
  title 렌더 요청 비중 (예시)
  "Mermaid" : 45
  "PlantUML" : 35
  "LaTeX" : 20
```

### 1.8 Mindmap

```mermaid
mindmap
  root((slate-md))
    렌더링
      Mermaid
      PlantUML
      LaTeX
    테마
      프리셋 4종
      커스터마이저
      GitHub 설치
    익스플로러
      드래그 앤 드롭
      휴지통 삭제
```

### 1.9 한국어 · CJK · emoji (이슈 #65 — 시스템 폰트 폴백)

```mermaid
flowchart LR
  입력한글["한글 라벨 입력"] -->|"오프라인 렌더"| 결과["🎯 결과 확인"]
  결과 --> 재렌더{"테마 변경?"}
  재렌더 -->|예| 다시["테마 색으로 재렌더"]
  재렌더 -->|아니오| 캐시["캐시 재사용"]
```

---

## 2. PlantUML — `plantuml-core` 0.6 (JVM 없이 네이티브)

> 네이티브 렌더러가 구현한 패밀리: **sequence · class · activity(구/베타 문법) · state ·
> gantt · wbs · mindmap · salt · json/yaml/hcl · chart · packet · chen-EER · ebnf ·
> description · crash** 등. `dot` 기반 레이아웃도 호스트 Graphviz 없이 `graphviz-pure`로
> 처리하며, `dot`가 PATH에 없으면 JVM 폴백 입력에 `!pragma layout smetana`가 주입됩니다.

### 2.1 Sequence diagram

```plantuml
@startuml
autonumber
participant "사용자" as U
participant "slate-md" as A
participant "렌더 워커" as W
U -> A : 다이어그램 입력
A -> W : (kind, source, theme)
W -> W : plantuml-core 렌더
W --> A : PNG
A --> U : figure card 표시
@enduml
```

### 2.2 Class diagram

```plantuml
@startuml
skinparam classAttributeIconSize 0
class Document {
  +path: PathBuf
  +source: String
  +blocks(): Vec<Block>
}
class SurfaceEngine {
  +ensure_requests()
  +poll()
}
class DiagramTheme {
  +dark: bool
  +ink: u32
  +hash_tag(): [u8; 32]
}
Document --> SurfaceEngine : 렌더 요청
SurfaceEngine --> DiagramTheme : 캐시 키
@enduml
```

### 2.3 Activity diagram (베타 문법)

```plantuml
@startuml
start
:Markdown 파싱;
if (펜스가 mermaid/plantuml?) then (예)
  :서피스 엔진에 위임;
  :테마 주입 후 렌더;
else (아니오)
  :syntect 하이라이트;
endif
:figure card 또는 코드 블록;
stop
@enduml
```

### 2.4 State diagram

```plantuml
@startuml
[*] --> Loaded
Loaded --> Rendering : 테마 변경
Rendering --> Ready : 엔진 성공
Rendering --> Degraded : 엔진 오류
Degraded --> Rendering : 소스 수정
Ready --> [*]
note right of Degraded
  소스는 보존되고
  한 줄 안내가 표시됩니다
end note
@enduml
```

### 2.5 Gantt chart

```plantuml
@startgantt
Project starts 2026-12-27
[RCD] is 100% complete
[Smoke test] is 50% complete
[Release v0.5.0] starts at [Smoke test]'s end
@endgantt
```

### 2.6 Mindmap / WBS

```plantuml
@startmindmap
* slate-md
** 렌더링
*** Mermaid
*** PlantUML
*** LaTeX
** 테마
*** 프리셋
*** 커스터마이저
** 익스플로러
*** 드래그 앤 드롭
@endmindmap
```

```plantuml
@startwbs
* slate-md
** 문서 파싱
** 렌더 서피스
** 테마 시스템
** 익스플로러
@endwbs
```

### 2.7 Salt — UI 와이어프레임

```plantuml
@startsalt
{
  {T
    + 문서 | + 파일 | + 보기
  }
  {^
    . | Explorer
    .. | Mermaid / PlantUML / LaTeX 미리보기
  }
  {b
   [Rendered] | [Split] | [Source]
  }
}
@endsalt
```

### 2.8 JSON 다이어그램

```plantuml
@startjson
{
  "tag": "v0.5.0-rc.1",
  "prerelease": true,
  "assets": [
    {"name": "slate-md-v0.5.0-rc.1-linux-x86_64.tar.gz"},
    {"name": "slate-md-v0.5.0-rc.1-x86_64.AppImage"}
  ]
}
@endjson
```

### 2.9 네이티브 미지원 → JVM 데몬 폴백 (또는 우아한 감소)

```plantuml
@startnwdiag
nwdiag {
  network Data {
    address = "192.0.2.0/24"
    web01 [address = "192.0.2.1"]
    db01 [address = "192.0.2.2"]
    db02 [address = "192.0.2.3"]
  }
}
@endnwdiag
```

> `@startnwdiag`는 `plantuml-core` 0.6 네이티브 팩토리에 없습니다.
> 이 기계에는 `java` + `~/.local/share/slate-md/plantuml.jar`가 있어 **JVM 데몬 폴백**으로
> 렌더됩니다. jar나 JVM이 없는 환경에서는 다이어그램 자리가 **소스 그대로 + 한 줄 안내**로
> 유지되며 편집기는 멈추지 않습니다(이슈 #4/#47의 우아한 감소 설계).

---

## 3. LaTeX 수식 — `latex-rust` 3.0 (STIX Two Math 내장, 오프라인)

### 3.1 인라인 수식 (`$…$`)

문장 속에 그대로 섞입니다 — 인라인 $E = mc^2$, 오일러 항등식 $e^{i\pi} + 1 = 0$,
피타고라스 $a^2 + b^2 = c^2$, 감마 $\Gamma(n) = (n-1)!$, $\alpha + \beta = \gamma$,
근호 $\sqrt{2} \approx 1.414$, 분수 $\frac{1}{2}$, 서브스크립트 $x_i$,
위 첨자 $2^{10} = 1024$, 총합 $\sum_{i=1}^{n} i = \frac{n(n+1)}{2}$,
적분 $\int_0^1 x dx = \frac{1}{2}$, 극한 $\lim_{x \to 0} \frac{\sin x}{x} = 1$ 까지
모두 로컬 폰트로 그리며, 잉크 색은 현재 테마의 텍스트 색을 따르고 배경은 투명합니다.

### 3.2 블록 수식 (`$$…$$`) — 2차 방정식 해

$$
x = \frac{-b \pm \sqrt{b^2 - 4ac}}{2a}
$$

### 3.3 가우스 적분

$$
\int_{-\infty}^{\infty} e^{-x^2} dx = \sqrt{\pi}
$$

### 3.4 행렬

$$
\begin{pmatrix} a & b \\\\ c & d \end{pmatrix}
\begin{pmatrix} x \\\\ y \end{pmatrix}
= \begin{pmatrix} ax + by \\\\ cx + dy \end{pmatrix}
$$

### 3.5 Cases (조건부 정의)

> **주목할 동작**: `$$ … $$` 블록은 `latex-rust`에 도달하기 전에 마크다운 인라인
> 패스를 거치며, 그 과정에서 CommonMark 백슬래시 이스케이프가 먼저 해소됩니다.
> 그래서 LaTeX 행 구분자 `\\`는 소스에 **백슬래시 네 개(`\\\\`)**로 써야
> 엔진에 `\\`로 전달됩니다. `\,`(얇은 공백)처럼 백슬래시+구두점 조합은
> 소거되므로 공백으로 대체했습니다. 아래 두 예제가 실제 동작을 그대로 보입니다.

$$
f(x) =
\begin{cases}
x^2 & \text{if } x \ge 0 \\\\
-x^2 & \text{if } x < 0
\end{cases}
$$

### 3.6 다항식 전개 — 멀티라인 정렬

$$
\begin{aligned}
(a+b)^2 &= (a+b)(a+b) \\\\
        &= a^2 + 2ab + b^2
\end{aligned}
$$

### 3.7 맥스웰 방정식 — 편미분

$$
\nabla \times \mathbf{E} = -\frac{\partial \mathbf{B}}{\partial t}
$$

### 3.8 테이블 셀 안의 수식 (중첩 서피스)

| 항목 | 수식 | 비고 |
|---|---|---|
| 감쇠 | $e^{-\lambda t}$ | 인라인 수식은 표 셀에서도 렌더됩니다 |
| 감마 함수 | $\Gamma(z) = \int_0^\infty t^{z-1}e^{-t} dt$ | 블록이 아닌 인라인 |
| 이항 정리 | $(x+y)^n = \sum_{k=0}^{n} \binom{n}{k} x^k y^{n-k}$ | — |

### 3.9 인용구 안의 수식

> 블록 수식도 인용구 안에서 동작합니다:
>
> $$ e^{i\pi} + 1 = 0 $$

---

## 4. 기본 마크다운 기능 (GFM)

### 4.1 강조와 인라인 코드

**굵게** · *기울임* · ***굵은 기울임*** · ~~취소선(GFM)~~ · `인라인 코드` ·
**`굵은 코드`** · 자동 링크 <https://gpui.rs>

### 4.2 표 (정렬 지원)

| 렌더링 엔진 | 좌변 | 우변 |
|:------------|:---:|------:|
| merman | Mermaid | PNG |
| plantuml-core | PlantUML | PNG |
| latex-rust | LaTeX | PNG |

### 4.3 체크리스트 (GFM task list)

- [x] Mermaid 렌더 확인
- [x] PlantUML 렌더 확인
- [ ] LaTeX 렌더 확인
- [ ] 테마 전환 시 재렌더 확인
- [ ] PDF export 확인

### 4.4 목록 중첩과 인용

1. 순서 있는 목록
   - 중첩된 항목
     - 더 깊은 중첩
2. 두 번째 항목
   1. 숫자 중첩

> 인용구 안의 **강조**와 `코드`, 그리고 위의 수식처럼
> 다른 서피스의 중첩도 지원합니다.
>> 중첩 인용도 가능합니다.

### 4.5 코드 블록 — 언어별 문법 강조 (syntect)

```rust
pub(crate) fn render_surface(
    kind: SurfaceKind,
    source: &str,
    engines: &mut WorkerEngines,
    theme: &DiagramTheme,
) -> Result<Vec<u8>, String> {
    // 머메이드/수식은 merman·latex-rust로, PlantUML은 별도 파이프라인으로
}
```

```toml
[package]
name = "slate-md"
version = "0.5.0-rc.1"
edition = "2024"
```

```python
def render(math: str) -> bytes:
    """latex-rust 는 C 툴체인 없이 PNG 를 냅니다."""
    return latex_to_png(math, font, options)
```

```json
{ "prerelease": true, "assets": 9 }
```

```bash
cargo build --release --locked
./target/release/slate-md --version
```

### 4.6 링크 — 미리보기에서 클릭 가능

- [slate-md README](../README.md) — **상대 경로는 문서 폴더 기준으로 해석**됩니다
- [GitHub 저장소](https://github.com/fritzprix/slate-md)
- [테마 작성 가이드](features/theme-customization/GUIDE.md)

### 4.7 이미지와 원시 HTML

![쇼케이스 이미지](../assets/showcase.png)

위 이미지는 `scripts/gen-showcase-image.py`가 생성한 플레이스홀더입니다. 아래 참조는
**의도적으로 깨진 경로**로, 파일이 없으면 `[image: alt]` 칩과 실패 사유가 표시됩니다:

![의도적으로 깨진 참조](assets/no-such-showcase-image.png)

<div class="note"><b>원시 HTML</b>은 v1에서는 어두운 소스 텍스트로 표시됩니다.</div>

---

## 5. 알려진 한계 (정직하게)

- **이미지 로드 실패는 칩으로 표시됩니다** — 파일이 없거나 디코딩에 실패한 `![alt](path)`는
  미리보기에서 `[image: alt]` 칩과 사유 텍스트로 표시됩니다(4.7 절의 깨진 참조가 그 예시).
  원격 URL은 설정으로 켜기 전까지 로드하지 않습니다(기본 off).
- **원시 HTML은 렌더하지 않습니다** — 태그는 어두운 소스 텍스트로 표시됩니다.
- **각주·헤더 앵커 미지원** — `pulldown-cmark` 옵션은 표·취소선·체크리스트만 활성화
  (`[^1]` 각주는 일반 텍스트로 보임).
- **PlantUML 네이티브 미지원 패밀리**는 JVM + `plantuml.jar`가 있을 때만 JVM 폴백으로
  렌더됩니다(2.9 절 참고).
- **수식은 줌 뷰어 대상이 아닙니다** — 클릭 줌은 Mermaid/PlantUML 다이어그램만 제공합니다.
- **원격 렌더 경로는 없습니다** — Kroki 같은 외부 서비스 호출 없음(오프라인 정책).

---

## 6. 테스트 체크리스트 (RC 검증용)

- [ ] 1.1–1.9 Mermaid 전 패턴이 figure card로 렌더된다
- [ ] 2.1–2.8 PlantUML 네이티브가 JVM 없이 렌더된다
- [ ] 2.9 nwdiag가 JVM 폴백으로 렌더되거나( jar 있음) 소스+안내로 보존된다
- [ ] 3.1–3.9 수식이 인라인/블록/테이블 셀/인용구에서 깨지지 않고 렌더된다
- [ ] 다이어그램 클릭 → 줌 뷰어, `Esc`로 종료
- [ ] Light ↔ Dark 및 프리셋 4종 전환 시 모든 서피스가 재렌더된다
- [ ] PDF export에서 다이어그램이 print-light 테마로 내보내진다
- [ ] 4.x 마크다운 기능(표·체크리스트·취소선·코드 강조·링크)이 정상 동작한다