# 원인 분석 리포트 — 편집창에서 한글 입력 불가

> **상태**: 분석 완료 · **이 머신에서 라이브 재현으로 근본 원인 확정**(2026-12-31) — XIM 핸드셰이크는 성립하나 프로토콜 파싱 오류로 폐기됨 · 진단 결정트리 동봉
> **대상 버전**: v0.5.0(현재 릴리즈) / `main`(v0.6.0 초안, keybindings M1–M4 포함)
> **조사일**: 2026-12-30 · 조사 방법: 저장소 코드 + Cargo.lock 고정 버전 크레이트 소스(~/.cargo/registry) 전수 검증 + **이 머신 라이브 재현(2026-12-31)**

---

## 1. 요약 (TL;DR)

0. **[라이브 확정 근본 원인]** 이 머신(X11 + fcitx5 + `XMODIFIERS=@im=fcitx` 모두 충족)에서 "한글 입력 불가"를 재현하고 인과 체인을 확정했다:
   gpui의 `FocusIn` 핸들러가 **XIM 핸드셰이크 완료 전에** `enable_ime()`를 호출해 `CreateIc{im_id: 0}`을 전송 → fcitx5가 에러 코드 필드 **0**인 XIM `Error` 메시지(opcode 20)로 응답 → zed-xim 0.3.0의 `ErrorCode` 열거형(1부터 시작)이 0을 파싱 못 함 → `ReadProtocol` 오류 → gpui 이벤트 펌프의 `Err` 분기가 **프로세스 생애 동안 XIM 클라이언트를 폐기**(`take_xim()`) → 이후 모든 키가 XIM을 우회해 원시 삽입 → 한글 합성 불가. 앱에 logger가 없어 이 유일한 `ERROR` 라인은 사용자에게 보이지 않는다(무음 실패). 상세 §3-C1-a, §4.1, §7 E19–E27.

1. **편집기는 자체 텍스트 입력 계층이 없다.** 문서 에디터는 gpui-component `Editor`(1.0.0) → gpui-base `InputBaseState` → **gpui 0.3.0 플랫폼 IME 파이프라인**에 전적으로 의존한다. 따라서 "한글 입력 불가"는 앱 코드의 버그라기보다 **플랫폼 IME 연결 실패**일 가능성이 가장 높다.
2. **gpui 0.3.0의 IME 코드는 4개 플랫폼 모두 구현되어 있다**(Wayland `text-input-v3`, X11 XIM, Windows `WM_IME`, macOS `NSTextInputContext`). 코드 경로 자체는 결함이 확인되지 않았다.
3. 그러나 두 Linux 경로 모두 **실패가 무음(silent)**이다:
   - **X11**: `XMODIFIERS` 환경변수가 없으면 XIM 초기화가 `NoXimServer`로 즉시 실패하고 `.ok()`로 삼켜진다 → IME가 아예 붙지 않음. IME(fcitx5/ibus)가 떠 있어도 앱 프로세스环境与에 `XMODIFIERS`가 없으면 작동 안 함.
   - **Wayland**: 컴포지터가 `zwp_text_input_manager_v3`를 제공하지 않거나 IME 프로세스가 없으면 `text_input=None` → 무음 비활성.
4. **v0.6.0의 Vim 프리셋**(M3, #193)은 Normal/Visual 모드에서 무장식 printable 키를 interceptor가Consuming한다. 한글 자모 키(r·t·a·q·s·d·f·g·h·j·k·l…)가 vim motion 키와 크게 겹쳐 **Vim 프리셋 사용 시 한글 입력이 의도와 다르게 깨진다**. 단, **v0.5.0 릴리즈 바이너리에는 없으므로** 보고자가 릴리즈 빌드를 썼다면 이 원인은 배제된다.
5. 부차적 후보: **한글 폰트 폴백 실패(토푸 □)** — "입력이 안 됨"이 아니라 "입력됐지만 안 보임"일 수 있음. 증상으로 구분 가능(§5).
6. **진단 공백**: 앱에 logger가 없어(`main.rs`에 logger 미설치) XIM/Wayland IME 연결 실패 로그가 어디에도 남지 않는다. `RUST_LOG`도 subscriber가 없어 무효.

**가장 유력한 단일 원인( Linux X11 사용자 기준)**: 이 머신에서는 위 C1-a 체인(핸드셰이크 성립 후 파싱 오류로 폐기)이 라이브 재현으로 확정되었다. 다른 환경에서는 `XMODIFIERS` 미설정(C1-b)이 여전히 유효한 하위 원인이다.

---

## 2. 입력 경로 아키텍처 (검증됨)

```
물리 키 → OS IME (fcitx5 / ibus / macOS IME / Windows IME)
   │
   ├─[X11]    XIM 프로토콜 (zed-xim)          ─┐
   ├─[Wayland] zwp_text_input_v3              ├→ gpui_platform_linux
   ├─[Windows] WM_IME_STARTCOMPOSITION/COMPOSITION → gpui_platform_windows
   └─[macOS]  NSTextInputContext handleEvent:  → gpui_platform_macos
                                │
                    PlatformInputHandler (gpui window.rs)
                    replace_text_in_range / replace_and_mark_text_in_range
                                │
                    gpui-base InputBaseState (ime_marked_range, state.rs:509)
                                │
                    gpui-component Editor (문서 에디터, src/app.rs:1363/1382)
```

플랫폼별 구현 상태 (모두 구현 확인됨):

| 플랫폼 | IME 메커니즘 | 구현 위치 (고정 버전 소스) | 상태 |
|---|---|---|---|
| Linux X11 | XIM (`zed-xim` 0.3.0) | `gpui_platform_linux-0.3.0/src/linux/x11/{client,xim_handler,window}.rs` | 구현됨 · **환경 의존** |
| Linux Wayland | `zwp_text_input_v3` | `.../linux/wayland/{client,window}.rs:1502,2285` | 구현됨 · **컴포지터/IME 의존** |
| Windows | `WM_IME_*` (IMM32) | `gpui_platform_windows-0.3.0/src/events.rs:154-155,728-777` | 구현됨 |
| macOS | `NSTextInputContext` | `gpui_platform_macos-0.3.0/src/window.rs:3030-3095` | 구현됨 |

앱 측 확인 사항:

- 문서 에디터 2곳(Split Edit / Raw Markdown) 모두 `gpui_component::input::Editor` (`src/app.rs:1363,1382`), 블록 편집도 동일 (`src/app/block_edit.rs:128`). 자체 키 입력 처리 없음.
- 에디터 focus 시 입력 핸들러 등록: gpui-base `input/base/element.rs:4936` `window.handle_input(ElementInputHandler::new(...))` — IME 이벤트가 `InputBaseState`에 도달하는 경로 정상.
- `InputBaseState::accepts_text_input` = 포커스 여부 (`gpui-base .../input/base/state.rs:5535`) — Wayland IME 활성화 게이트(`query_accepts_text_input`) 통과 조건 정상.
- 앱 레벨 키바인딩은 전부修长키 기반(`ctrl-o`, `cmd-s` 등, `src/main.rs:154-195`) — 무장식 문자 키와 충돌 없음. Default 프리셋은 비어 있음(`keybindings.rs`).
- preedit(표시 텍스트) 저장/렌더링: `InputBaseState.ime_marked_range` (state.rs:509-510, 2767, 3033-3037) — CJK 테스트 포함(`중`/`你` 케이스, state.rs:7627 등).

---

## 3. 후보 원인 상세 (우선순위)

### C1 — [Linux X11] XIM 미연결 ★라이브 확정 (C1-a 근본 원인 / C1-b 환경 케이스)

#### C1-a — [라이브 확정] 핸드셰이크 성립 후 프로토콜 파싱 오류로 XIM 폐기 (이 머신)

인과 체인(모든 단계 실측, §4.1):

1. **조기 `CreateIc`**: `gpui_platform_linux-0.3.0/src/linux/x11/client.rs:1068-1077` — `FocusIn` 이벤트 핸들러가 즉시 `enable_ime()` 호출. 이때 XIM 핸드셰이크(`handle_open`에서 `im_id` 확정)는 아직 완료되지 않아 `create_ic(xim_handler.im_id = 0, …)`이 나간다(`client.rs:822-864`). 전송 순서 로그 실측: `Connect` → **`CreateIc{input_method_id: 0, ic_attributes: []}`** → `Open`.
2. **fcitx5의 응답**: 에러 코드 필드가 0인 XIM `Error` 메시지(opcode 20, format-8). 원시 바이트 덤프 실측: `[20, 0, 0, 0, 0, …]`.
3. **zed-xim 0.3.0 파싱 실패**: `zed-xim-parser-0.3.0/src/parser.rs:630-652` — `ErrorCode` 열거형은 1부터 시작(`BadAlloc=1` … `LocaleNotSupported=16`, `BadSomething=999`); 0은 `_ => Err(invalid_data("ErrorCode", repr))` → `ClientError::ReadProtocol`(`zed-xim-0.3.0/src/client.rs:36`).
4. **gpui의 치명적 폐기**: `client.rs:791-799` 이벤트 펌프 `Err(err)` 분기 — `log::error!("XIMClientError: …")` 후 `state.take_xim()`으로 XIM 클라이언트를 **폐기**. 이후 재시도 없음(`has_xim()` 영구 false, `client.rs:1953-1955`).
5. **결과**: 모든 키 이벤트가 `if !state.has_xim()` 분기(`client.rs:755-759`)로 `handle_event` → 원시 삽입 → 한글 불가. fcitx5 IC 목록에 `frontend:xim` IC 0개(fcitx5-diagnose DBus 덤프 실측: 15개 IC 전부 dbus/ibus).
6. **무음**: 앱에 logger 부재 → 위 4의 유일한 `ERROR` 라인이 사용자에게 불투명.

**프로브가 재현하지 않은 이유**: 독립 프로브(`.libragent/tmp/xim-probe`)는 핸드셰이크 완료 후에만 `create_ic`를 전송 → fcitx가 im_id=0 요청을 무시 → Error 없음. 트리거는 **FocusIn이 핸드셰이크와 같은 이벤트 배치에 도달하는 타이밍**이다.

#### C1-b — [환경 케이스] `XMODIFIERS` 부재 → 즉시 NoXimServer

**증거 체인:**

1. `zed-xim-0.3.0/src/x11rb.rs:423-425` — XIM 이름 결정:
   ```rust
   let var = std::env::var("XMODIFIERS").ok();
   let var = var.as_ref().and_then(|n| n.strip_prefix("@im="));
   let im_name = im_name.or(var).ok_or(ClientError::NoXimServer)?;
   ```
   `XMODIFIERS`가 없거나 `@im=` 형태가 아니면 **즉시 실패**.
2. `gpui_platform_linux-0.3.0/src/linux/x11/client.rs:495`:
   ```rust
   let ximc = X11rbClient::init(Rc::clone(&xcb_connection), x_root_index, None).ok();
   ```
   실패가 `.ok()`로 삼켜짐 → `ximc=None` → 이후 모든 키 이벤트가 XIM 우회(`client.rs:767-790`의 `if !state.has_xim()` 분기) → **한글 IME 이벤트가 앱에 도달할 경로가 전혀 없음**. 로그 없음.
3. XIM이 연결된 경우의 파이프라인은 정상이 확인됨: 이벤트 펌프 `filter_event` → IM 소비 시 드롭(이중입력 없음, `client.rs:767-775`), 미소비 시 `xim_handle_event`가 IM으로 전달(`client.rs:1534-1560`), preedit/commit 콜백 → `handle_ime_preedit/commit`(`x11/window.rs:1245-1300`) → `replace_and_mark_text_in_range` / `replace_text_in_range`.

**왜 보고자에게 발생했는가:** `XMODIFIERS`는 데스크톱 세션이 설정하는 환경변수다. GUI 세션에서 실행하면 보통inherit되지만, **터미널/SSH/IDE 단말/데몬에서 실행**하거나 세션 구성이 없는 경우(일부 WM, 컨테이너, 원격 데스크톱) 누락된다. 이 개발 머신조차 셸에는 `XMODIFIERS`가 없지만 `gnome-shell` 환경에는 `XMODIFIERS=@im=fcitx`가 있고 `XIM_SERVERS=@server=fcitx`가 등록되어 있다(xprop 검증) — 즉 **실행 경로에 따라 결과가 갈리는 전형적인 취약점**.

**증상 패턴:** 한글 IME를 켠 상태에서 r·t·n 등 **라틴 자모(두벌식 물리키)가 그대로 입력**되거나, IME 전환 표시만 뜨고 아무것도 커밋되지 않음. 영문 입력은 정상.

### C2 — [Linux Wayland] `text-input-v3` 미지원 컴포지터 또는 미실행 IME

**증거 체인:**

1. `wayland/client.rs:1994-1999` — seat capability 수신 시 `zwp_text_input_manager_v3` global로부터 `text_input` 생성. 매니저 global이 없으면 `None` → IME 없음(무음).
2. 활성화 게이트: `wayland/window.rs:1081-1104` `update_ime_enabled()` — 매 프레임(`window.rs:976`) 입력 핸들러의 `query_accepts_text_input()`(=에디터 포커스)로 `enable_ime`/`disable_ime` 결정. 정상.
3. 이벤트 처리 정상이 확인됨: `CommitString` → 1바이트 ASCII는 합성 KeyDown, 그 외(한글 등)는 `handle_ime(InsertText)` → `replace_text_in_range`(`client.rs:2305-2330`); `PreeditString`/`Done` → `SetMarkedText`/`DeleteText`(`client.rs:2333-2370`).

**제약 조건:**
- 컴포지터가 `zwp_text_input_manager_v3` **+** IM이 `zwp_input_method_v2`를 구현해야 함. GNOME(mutter)/KDE(kwin)/Hyprland는 지원, 다수 wlroots 계열(구형 sway 등)은 미지원 또는 추가 설정 필요.
- IM 프로세스(fcitx5/ibus)가 실행 중이어야 함.
- macOS와 달리 Linux에는 `prefers_ime_for_printable_keys` 기반 "printable 키를 IME 우선 라우팅" 메커니즘이 없다(该 헬퍼는 `gpui_platform_macos/window.rs:3051`에서만 소비). Linux는 원시 키 이벤트와 IME 이벤트를 병렬 처리한다.

**부수 리스크(컴포지터 의존):** 외부 IME 조합 중 원시 키 이벤트가 클라이언트에도 전달되는 컴포지터에서는, `handle_input`(`wayland/window.rs:1619-1644`)의 2단계(수식키 없는 `key_char` 직접 삽입)가 원시 라틴 문자를 함께 삽입해 **이중 입력**(예: `rtn한`)이 될 수 있다. 이 gpui 빌드에서 `composing` 플래그는 원시 키 경로에서 필터링되지 않는다(`client.rs` 전체 grep: 포인터 클릭 리셋 경로 2560에서만 사용). 보고자 증상에 "라틴+한글 이중 입력"이 포함되면 이 항목.

### C3 — [v0.6.0+/Vim 프리셋] keystroke interceptor가 조합 키를 삼킴

**증거 체인:**

1. `src/app/vim_mode.rs:244-306` `handle_keystroke` — Vim 프리셋 활성 + 문서 오픈 + 에디터 포커스 + 오버레이 없음일 때 `cx.intercept_keystrokes`가 모든 keymap dispatch之前에 발화.
2. Normal/Visual 모드에서 무장식 printable 키는 `modal_key`로 보내져 consumed → `cx.stop_propagation()`(`vim_mode.rs:293-303`). Insert 모드에서는 Escape만 소비.
3. 한글 자모 키는 vim motion/명령 키와 크게 겹침(`r t a q s d f g h j k l w b e 0 $ ...`). Normal 모드에서 한글을 치면 일부 키가 motion(`g`→gg 대기, `i/a/o`→Insert 진입 등)으로 해석되고 나머지는 "vim-like" 무음 소비된다.
4. 다만 IME 커밋은 키 디스패치와 별개 경로(text-input/XIM → `replace_text_in_range`)로 도착하므로 텍스트 자체는 삽입될 수 있다 → **증상: 깨진 motion 효과 + предedit 혼란**. X11 XIM에서는 조합 중 키가 IM이 소비하므로 interceptor가 보지 못하지만, Wayland 원시 키 병행 전달 환경에서는 충돌 가능.
5. gpui에는 이 용도의 헬퍼가 있으나 **호출자가 없다**: `Keystroke::is_ime_in_progress`(`gpui-0.3.0/src/platform/keystroke.rs:256`) — interceptor IME 인식 수정의 자연스러운 후킹 지점.

**적용 범위 한정:** keybindings M3는 `main`(#197, 2026-12-30 merge) onward. **v0.5.0 릴리즈 바이너리에는 없음** → 보고자가 릴리즈 빌드 사용 시 배제.

### C4 — [모든 플랫폼] 한글 폰트 미설치 → 토푸(□)

- 번들 폰트는 Latin 전용(Cousine/Inter/JetBrains Mono 등)이고 한글/CJK는 **OS 폴백 체인에 의존**한다(`docs/features/builtin-theme-presets/SPEC.md:66,187`, issue #65/#166 계열의 에디터 측 잔여 리스크).
- 한글 폰트가 없는 최소 설치 환경에서 입력 자체는成功하지만 `□□`로 보인다. "입력이 안 된다"는 표현은 이 Cases에서도 쓸 수 있으므로 **증상 구분 필수**(§5): 커서 뒤 글리프가 보이는가.
- 확인: `fc-list :lang=ko` (Linux) /字体probe — 에디터 테마의 font family가 시스템에 없으면 `refresh_font_notice`ト스트가 뜨지만(#146), 폴백 글리프 부재는 별도 경고가 없다.

### C5 — 부차적/장기 리스크

| 항목 | 내용 | 위치 |
|---|---|---|
| 단일 문자 커밋의 KeyDown 합성 |Wayland IME 커밋이 1바이트(예: IME 통과 라틴 `a`)면 `key`로 합성 KeyDown → 사용자 `keybindings.toml`의 무장식 바인딩과 충돌 가능 | `wayland/client.rs:2313-2326` |
| 무장식 사용자 바인딩 vs IME | M1 로더는 무장식 키(`"x"` 등)를 허용 → Wayland 병행 전달 환경에서 조합 중 키가 바인딩에 소비될 수 있음(X11 XIM은 IM이 선소비라 무해) | `keymap_layer.rs` / `keybindings.rs` |
| 진단 공백 | logger 미설치 → XIM `NoXimServer`, wayland error 로그 무류실. `RUST_LOG` 무효 | `src/main.rs`(logger 없음), `zed-xim x11rb.rs:427` |
| XIM 초기화 시점 고정 | XIM은 앱 시작 시 1회 초기화 — 세션 중 `XMODIFIERS` 설정 후에도 재시작 전까지.IM 재시작도 앱 재시작 필요 | `x11/client.rs:495` |

---

## 4. 검증된 대조군 (이 개발 머신)

- 세션: `XDG_SESSION_TYPE=x11`, GNOME(ubuntu), `fcitx5` 실행 중.
- `gnome-shell`/`fcitx5` 프로세스 환경: `XMODIFIERS=@im=fcitx`, `GTK_IM_MODULE=fcitx` 설정됨.
- 루트 윈도우: `XIM_SERVERS(ATOM) = @server=fcitx` (xprop 확인) → XIM 서버 등록完好.
- **결론(라이브 재현 후 수정)**: 이 머신에서 XIM 연결(트랜스포트 수준)은 성립하나 C1-a의 파싱 오류 체인으로 폐기된다 — §4.1 참조. 구 C1-b(`XMODIFIERS` 부재)는 터미널에서 `env -u XMODIFIERS`로 실행하면 재현되지만, 이 머신에서는 원인이 아니었다(모든 실행에 설정됨).

### 4.1 라이브 재현 결과 (2026-12-31, 이 머신)

| 단계 | 결과 |
|---|---|
| 독립 XIM 프로브(zed-xim 0.3.0 + x11rb, RustConnection / XCBConnection 두 모드) | 핸드셰이크 완료(`connected=true`), TRANSPORT `@transport=X/`가 zed-xim 게이트 통과 |
| fcitx5 5.1.7 DBus IC 목록(앱 실행 중) | IC 15개, **`frontend:xim` 0개** |
| 앱 + 임시 env_logger | `Try connect fcitx` → `XConnected server on …` → `XIMClientError: Can't read xim message: Invalid Data ErrorCode: 0` |
| zed-xim 소스 패치(원시 바이트 덤프) | 실패 메시지 = format-8 XIM `Error` opcode 20, code=0; 바로 앞에 `CreateIc{im:0}` 전송 |
| strace 해석 재검토 | XIM은 X 연결 위에서 멀티플렉스(`@transport=X/`) — 별도 소켓 connect가 애초에 없으므로 이전 "fcitx 소켓 미연결" 관측은 실패의 증거가 아님 |
| XIM 폐기 후 키 입력 | raw `fkn` 삽입(합성 불가) — 사용자 증상과 일치 |
| 독립 프로브에서 전역 hangul 지정 | 새 XIM IC는 비활성(IM) 상태로 시작해 키가 forward(통과)됨 — per-IC 상태 모델. C1-a가 해소된 뒤에도 앱 창 내 트리거 키 전환이 필요함(별도 UX 항목) |

---

## 5. 증상 → 원인 결정트리 (진단 절차)

```
Q1. 입력 시 화면에 무엇이 보이는가?
 ├─ 아무것도 안 뜸 / 라틴 자모(r,k,n…)만 뜸
 │   → IME 미연결. Q2로.
 ├─ □□ (토푸) 로 보임
 │   → C4(폰트). `fc-list :lang=ko`로 한글 폰트 확인.
 ├─ 라틴+한글 이중 입력 (예: "rtn한")
 │   → C2 부수 리스크(Wayland 원시 키 병행 전달). 컴포지터 확인.
 └─ preedit은 뜨는데 커밋이 안 들어감
     → 입력 핸들러/포커스 계통 — RUST_LOG+logger 설치 후 재현.

Q2. (IME 미연결) 환경 확인:
 a. echo $XDG_SESSION_TYPE          → x11 / wayland 구분
 b. [x11]  echo $XMODIFIERS         → 비어 있으면 C1 확정(즉시 수정:
    desktop 파일/셸 프로파일에서 export XMODIFIERS=@im=fcitx 또는 @im=ibus)
 c. [x11]  xprop -root XIM_SERVERS  → @server=... 없으면 IM의 XIM 프론트엔드 미등록
 d. [wayland] IM 프로세스: pgrep -a 'fcitx|ibus'
 e. [wayland] 컴포지터가 text-input-v3 지원 여부(GNOME/KDE/Hyprland=지원,
    그 외 확인 필요) + IM이 wayland im 모듈 실행 중인지
 f. 앱 실행 경로: 데스크톱 메뉴 vs 터미널 vs SSH/IDE — 환경변수 상속 차이
 g. 버전 확인: v0.5.0이면 C3 배제, main 빌드면 Settings→Keybindings에서
    프리셋이 Vim인지 확인(C3) — Default로 전환해 재 test
```

**보고자에게 회신할 질문 체크리스트:**
1. OS + 세션 타입(`echo $XDG_SESSION_TYPE`), DE/WM
2. IME 종류와 실행 여부(`pgrep -a fcitx5 ; pgrep -a ibus-daemon`)
3. `echo $XMODIFIERS` 값과 **앱을 실행한 방법**(데스크톱 메뉴/터미널/기타)
4. 사용 바이너리 버전(`slate-md --version`) — 릴리즈(v0.5.0) vs main 빌드
5. 정확히 보이는 것: (a) 무응답 (b) 라틴 자모 (c) □ 토푸 (d) 이중 입력 (e) preedit만 표시
6. 다른 입력창(탐색기 rename, 검색, 설정)에서 한글은 입력되는가 — "편집창에서만"인지 여부

---

## 6. 권장 조치

### 단기 (진단/해결, 코드 변경 없음)
1. 위 체크리스트로 보고자 환경 확인 → 대부분 C1/C2로 수렴.
2. C1 확정 시: 앱 실행 환경에 `XMODIFIERS=@im=<ime>` 설정(데스크톱 entry의 `Environment=` 또는셸 프로파일). fcitx5의 XIM addons 활성화 확인.
3. C4 확정 시: `fc-list :lang=ko`로 한글 폰트 설치 안내.

### 중기 (앱 측 수정 제안 — issue 등록 가치 있음)
1. **logger 설치**(`env_logger` 등, `main.rs`): XIM `NoXimServer`/wayland IME 상태를 가시화. 현재는 완전 무음.
2. **XIM 폴백 감지**: `XMODIFIERS`가 없어도 루트 윈도우 `XIM_SERVERS` property로 IM 서버를 열거해 자동 연결 시도(또는 최소 1회 경고 toast).
3. **IME 상태 surfacing**: 설정/경고 영역에 "IME 미연결" 상태 표시(C1/C2를 사용자가 스스로 진단 가능하게).
4. **Vim interceptor IME 인식**(C3, v0.6.0 범위): `Keystroke::is_ime_in_progress`(`gpui keystroke.rs:256`, 현재 호출자 0)를 `handle_keystroke` 진입 가드에 추가하거나, 조합 중 키 소비를 보류.
5. upstream(zed-industries/gpui) 보고: Wayland 원시 키 병행 전달 시 이중 입력 가능성(§C2), `composing` 플래그의 원시 키 경로 미반영.
6. **XIM 폐기 내성(upstream gpui, C1-a根治)**: 이벤트 펌프 `Err` 분기에서 연결 치명 오류(`NoXimServer`/window 오류)에서만 XIM을 폐기하고, `ReadProtocol` 파싱 오류에서는 클라이언트를 유지할 것. 또는 `enable_ime()` 진입 가드로 `xim_handler.connected`(또는 `im_id != 0`)일 때만 `create_ic` 전송.
7. **zed-xim 에러 코드 내성**: `ErrorCode::read`에서 미지정 코드(0 포함)를 오류가 아닌 `BadSomething`으로 매핑해 핸드셰이크 전체가 죽지 않게 할 것.
8. **upstream 이슈 제출**: zed-industries/gpui(또는 Riey/xim-rs)에 §3-C1-a + §4.1 재현 체인 첨부.

### 장기
- 헤드리스 테스트 하네스에 IME 시뮬레이션 seam 추가(현재 `set_pending_input` seam이 IME 부재를 우회, `headless_tests.rs:5070,9081` — preedit/commit 경로가 테스트 커버리지 밖).

---

## 7. 부록 —证据索引 (고정 버전 소스 기준)

| # | 주장 | 위치 |
|---|---|---|
| E1 | 에디터 = gpui-component Editor, 자체 입력 없음 | `src/app.rs:1363,1382`, `src/app/block_edit.rs:128` |
| E2 | XIM 이름 = XMODIFIERS, 없으면 NoXimServer | `zed-xim-0.3.0/src/x11rb.rs:423-425` |
| E3 | XIM 실패 무음 삼킴 | `gpui_platform_linux-0.3.0/src/linux/x11/client.rs:495` |
| E4 | XIM 이벤트 펌프(filter/forward/commit/preedit) | 같은 파일 `:767-790, 1520-1600`; `x11/window.rs:1245-1300` |
| E5 | Wayland text-input 생성 매니저 의존 | `.../wayland/client.rs:1994-1999` |
| E6 | Wayland IME 활성화 게이트(매 프레임) | `.../wayland/window.rs:976, 1081-1104` |
| E7 | Wayland commit/preedit/done → InputHandler | `.../wayland/client.rs:2285-2370`; `window.rs:1502-1527` |
| E8 | 원시 키 직접 삽입 경로(propagate 후 key_char) | `.../wayland/window.rs:1619-1644` |
| E9 | Windows IME | `gpui_platform_windows-0.3.0/src/events.rs:154-155, 728-777` |
| E10 | macOS IME 우선 라우팅(macOS 전용) | `gpui_platform_macos-0.3.0/src/window.rs:3030-3095` |
| E11 | accepts_text_input = 포커스 | `gpui-base-1.0.0/src/input/base/state.rs:5535` |
| E12 | 입력 핸들러 등록(paint 시) | `gpui-base-1.0.0/src/input/base/element.rs:4936` |
| E13 | preedit 저장(ime_marked_range) + CJK 테스트 | `gpui-base-1.0.0/src/input/base/state.rs:509,2767,3033,7627` |
| E14 | vim interceptor Consuming가드 | `src/app/vim_mode.rs:244-306` |
| E15 | is_ime_in_progress 헬퍼(호출자 없음) | `gpui-0.3.0/src/platform/keystroke.rs:256-262` |
| E16 | 앱 바인딩 전수修长키 | `src/main.rs:154-195` |
| E17 | logger 미설치 | `src/main.rs`(해당 없음), `zed-xim x11rb.rs:427`(log::info 무 subscriber) |
| E18 | 대조군 환경(X11+fcitx5+XMODIFIERS) | `xprop -root XIM_SERVERS`, `/proc/<gnome-shell>/environ` |
| E19 | FocusIn → enable_ime → create_ic(im_id=0) | `gpui_platform_linux-0.3.0/src/linux/x11/client.rs:1068-1077, 822-864` |
| E20 | 펌프 Err 분기의 XIM 폐기(take_xim) | 같은 파일 `:791-799` |
| E21 | has_xim 게이트 → 원시 삽입 | 같은 파일 `:755-759, 1953-1955` |
| E22 | ErrorCode 열거형 1..16/999, 0 → InvalidData | `zed-xim-parser-0.3.0/src/parser.rs:630-652` |
| E23 | ReadProtocol 메시지 포맷 | `zed-xim-0.3.0/src/client.rs:36` |
| E24 | TRANSPORT 게이트 `@transport=X/`(X 멀티플렉스 트랜스포트) | `zed-xim-0.3.0/src/x11rb.rs:505-526` |
| E25 | 라이브 로그: XConnected → XIMClientError | `/tmp/slate_log.log`(임시 env_logger 빌드) |
| E26 | 실패 메시지 원시 바이트 `[20,0,0,0,0,…]` + 전송 순서 Connect→CreateIc{im:0}→Open | zed-xim 소스 패치 덤프(`/tmp/slate_log2.log`, `/tmp/slate_log3.log`) |
| E27 | 프로브: 두 연결 모드 모두 핸드셰이크 성공; fcitx IC 목록에 xim IC 0 | `.libragent/tmp/xim-probe`, fcitx5-diagnose DBus 덤프 |