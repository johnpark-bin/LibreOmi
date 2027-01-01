# 스펙: Omi 버튼 동작 매핑

Omi의 물리 버튼(1회·2회 누르기)에 연결할 동작을 사용자가 설정하는 계약이다.
BLE 패킷 상수와 파서는 [`../05-omi-ble-protocol.md`](../05-omi-ble-protocol.md)가 원본이며,
계획 근거는 [`../16-operations-ux-plan.md`](../16-operations-ux-plan.md) §2.1(OD-7–OD-9)·§2.2(OA-12)·§2.3(OQ-5)·§5.4다.

구현 위치는 코어 `crates/core/src/{settings,session}.rs`, `crates/core/src/engine/mod.rs`,
바인딩 `crates/ffi/`, 앱 `session/Recorder.kt`, `platform/Notifications.kt`, `ui/{SettingsScreen,DeviceScreen}.kt`다.

## 범위

| BLE 값 | `ButtonEvent` | 매핑 대상 | 비고 |
|-------:|---------------|-----------|------|
| `1` | `SingleTap` | 예 | 기본값: `Ask` |
| `2` | `DoubleTap` | 예 | 기본값: `SaveConversation` |
| `3` | `LongPressStart` | 아니오 | 무시. 최신 펌웨어 전원 종료와 충돌 위험(OD-7) |
| `4` | `SingleTapRelease` | 아니오 | 무시. 독립 제스처가 아님 |
| `5` | `LongPressEnd` | 아니오 | 무시. 길게 누르기 제외와 동일 |
| 그 외 | `Unknown` | 아니오 | 무시 |

- `protocol::parse_button`의 해석과 디바운스 규칙은 바꾸지 않는다.
- 길게 누르기 매핑, 3회 누르기, 새 비즈니스 기능(북마크·음소거 등)은 범위 밖이다.

## 설정 모델 (`ButtonAction`)

`crates/core/src/settings.rs`에 `ButtonAction` 열거형(`#[serde(rename_all = "snake_case")]`)을 두고,
`Settings`에 다음 필드를 더한다(`#[serde(default)]`로 이전 저장값을 무손실로 읽는다).

| 열거형 값 | 직렬화 값 | UI 이름 (한국어 / 영어) | 설명 |
|-----------|-----------|-------------------------|------|
| `None` | `none` | 없음 / None | 아무 반응 없음(햅틱·알림 없음) |
| `ToggleRecording` | `toggle_recording` | 녹음 시작/중단 / Start/stop recording | 일시 중지 토글(녹음 중→일시 중지, 일시 중지·대기→시작) |
| `SaveConversation` | `save_conversation` | 대화 저장 / Save conversation | 현재 대화를 즉시 저장하고 듣기는 유지 |
| `Ask` | `ask` | 질문하기 / Ask | 질문 시작·종료 토글(기존 1회 누르기 동작) |

- `Settings.button_single_tap: ButtonAction` — 기본값 `ButtonAction::Ask`
- `Settings.button_double_tap: ButtonAction` — 기본값 `ButtonAction::SaveConversation`
- `Settings.button_toggle_source: String` — `ToggleRecording` 실행 시 사용할 입력 소스(`"omi"` 기본 | `"phone_mic"` 선택). **위젯 기본 입력 소스(`widget_input_source`)와 완전히 독립**이며, 사용자가 명시적으로 변경하지 않으면 Omi 물리 버튼은 항상 Omi 녹음을 시작/중단한다(`WF-02`).
- 백그라운드 OS 제약: `button_toggle_source == "phone_mic"`일 때 Android 14/15는 백그라운드에서 `FOREGROUND_SERVICE_MICROPHONE` 시작을 금지하므로, 앱이 백그라운드이면 크래시(`SecurityException`) 없이 `recording_alerts`(`IMPORTANCE_HIGH`) 채널의 고우선순위 1탭 복구 알림(`tapToRecord(PHONE_MIC)`)으로 포그라운드 시작을 유도하고 설정 화면에서 이를 사전에 안내한다.
- 기본값에서는 기존 동작(1회=질문하기, 2회=대화 저장)과 완전히 같다.
- `Core::handle(Msg::Button(raw))`는 `protocol::parse_button(&raw)`로 `SingleTap`·`DoubleTap`을 얻은 뒤
  현재 `Settings`의 `ButtonAction`으로 해석해 `session.button_action(action, now)`에 넘긴다.

## 상태별 전이 표

실제 `crates/core/src/session.rs`의 모든 `State`(`Idle`, `Starting`, `Listening`, `Asking`, `Answering`, `Stopping`) ×
일시 중지 여부(`Settings.recording_paused`) × `ButtonAction` 4종의 계약이다.

| `State` | `paused` | `None` | `ToggleRecording` | `SaveConversation` | `Ask` |
|---------|----------|--------|-------------------|--------------------|-------|
| `Idle` | `false` | 무시 | `Effect::ToggleRecording` → `Recorder.turnOn()`(녹음 시작, `Haptic::Medium`) | `Haptic::Long` + `Notice::NothingToSave` | `ask_on_start = Some(now)`, `Effect::RequestStart` → 녹음 시작 후 `Asking` |
| `Idle` | `true` | 무시 | `Effect::ToggleRecording` → `Recorder.turnOn()`(일시 중지 해제·녹음 시작, `Haptic::Medium`, OD-9) | `Haptic::Long` + `Notice::NothingToSave` | `Effect::RequestStart` → `Recorder`가 `pausedTap()` 알림만 표시, 시작 안 함(FD-2) |
| `Starting` | `false` | 무시 | `ask_on_start`·질문 대기 정리 → `Effect::ToggleRecording` → `Recorder.turnOff()`(`Haptic::Long`) | 무시(현재 `session.rs` 계약 유지) | `ask_on_start = Some(now)`(`opened(now)` 시 `Asking` 진입) |
| `Starting` | `true`¹ | 무시 | `ask_on_start`·질문 대기 정리 → `Effect::ToggleRecording` → `Recorder.turnOff()` | 무시 | 무시(시작 경합 중) |
| `Listening` | `false` | 무시 | 질문 대기 정리 → `Effect::ToggleRecording` → `Recorder.turnOff()`(종료·일시 중지, `Haptic::Long`) | `Haptic::Long` + `save_now()`(`Notice::Saving` / `NothingToSave`), `Listening` 유지 | `begin_question()`: `Haptic::Medium`, `Asking` 진입 |
| `Listening` | `true`¹ | 무시 | 질문 대기 정리 → `Effect::ToggleRecording` → `Recorder.turnOff()` | `Haptic::Long` + `save_now()`(`Notice::Saving` / `NothingToSave`) | `begin_question()`: `Haptic::Medium`, `Asking` 진입 |
| `Asking` | `false` | 무시 | **질문 대기 정리** → `Effect::ToggleRecording` → `Recorder.turnOff()`(종료·일시 중지, `Haptic::Long`) | `Haptic::Long` + `save_now()`(`Notice::Saving` / `NothingToSave`), **질문 유지** | `asked_at.is_none()`이면 `Haptic::Short`, `asked_at = Some(now)`, `ask_until = Some(now + ASK_TAIL_MS)`; 이미 종료 대기 중이면 무시 |
| `Asking` | `true`¹ | 무시 | **질문 대기 정리** → `Effect::ToggleRecording` → `Recorder.turnOff()` | `Haptic::Long` + `save_now()`(`Notice::Saving` / `NothingToSave`), 질문 유지 | `asked_at.is_none()`이면 `Haptic::Short`, `asked_at = Some(now)`, `ask_until = Some(now + ASK_TAIL_MS)`; 이미 종료 대기 중이면 무시 |
| `Answering` | `false` | 무시 | 질문 대기 정리 → `Effect::ToggleRecording` → `Recorder.turnOff()`(종료·일시 중지, `Haptic::Long`) | `Haptic::Long` + `save_now()`(`Notice::Saving` / `NothingToSave`), `Answering` 유지 | 무시 |
| `Answering` | `true`¹ | 무시 | 질문 대기 정리 → `Effect::ToggleRecording` → `Recorder.turnOff()` | `Haptic::Long` + `save_now()`(`Notice::Saving` / `NothingToSave`) | 무시 |
| `Stopping` | `false` | 무시 | 무시(정지 중 중복 토글·재시작 경합 방지) | 무시(현재 `session.rs` 계약 유지) | 무시 |
| `Stopping` | `true`¹ | 무시 | 무시(정지 중) | 무시 | 무시 |

¹ 정상 흐름에서는 `turnOff()`가 `setPaused(true)` 뒤 `end()`를 호출하므로 `paused = true`는 `Idle`을 뜻한다.
비정상·전환 중 `paused = true`와 활성 상태가 잠시 겹치면 `ToggleRecording`은 재시작하지 않고 종료 쪽(`turnOff()`)으로 수렴한다.

### 상태 머신 특이사항

- **`Idle` + `Ask` + `paused = true` (`ask_on_start` 잔류 주의):** 현재 `session.rs`는 일시 중지 상태를 모르므로
  `Effect::RequestStart`와 함께 `ask_on_start = Some(now)`를 남긴다. `Recorder`가 `pausedTap()`으로 시작을 막은 뒤
  `ASK_ON_START_MS`(30,000 ms) 안에 사용자가 수동으로 녹음을 켜면 의도치 않게 `Asking`으로 들어갈 수 있다.
  `OP-41`에서 코어 `Msg::Button` 처리 시 `paused` 여부를 참고하거나 시작 거절 시 `ask_on_start`를 비워 이를 막는다.
- **`Starting`·`Stopping` + `SaveConversation`:** 현재 `session.rs`의 `button`은 이 두 상태에서 `DoubleTap`을 무시한다.
  기존 동작 보존을 위해 그대로 둔다.
- **`Asking` + `SaveConversation`:** `save_now()`는 현재까지 모인 조각만 저장하고 `conversation_id`를 새로 열며
  `Asking` 상태와 질문 대기(`question`, `asked_at`, `ask_until`)는 건드리지 않는다.

## 효과, 햅틱, 알림, 질문 정리 계약

### 1. `Effect::ToggleRecording` → `Event::ToggleRecordingRequested`

1. `session.rs`에 `Effect::ToggleRecording`을 추가한다. `Stopping`을 제외한 상태에서 `ButtonAction::ToggleRecording`을 받으면
   `ask_on_start = None`과 질문 대기 정리를 마친 뒤 이 효과를 방출한다.
2. `engine/mod.rs`는 `Effect::ToggleRecording`을 `Event::ToggleRecordingRequested`로 변환해 플랫폼에 전달한다.
3. `Recorder.kt`는 `inbox` 직렬 큐에서 `Event.ToggleRecordingRequested`를 받아 현재 상태로 분기한다.
   - `running != null`(녹음 중): `turnOff()` 실행(`savedDeviceId`가 있으면 `setPaused(true)`, `end()`로 `core.stop()` 호출).
   - `running == null`(일시 중지 또는 대기 중): `button_toggle_source`(기본 `Source.OMI`, 위젯 소스와 독립)를 해석해 `turnOn(target)` 실행(`setPaused(false)` 뒤 `OMI`는 연결됨 또는 저장 기기 없음이면 `begin(Source.OMI)`, 미연결이고 저장 기기 있음이면 `hold(Source.OMI)` 성공 시 `waitForDevice()` + `device.resume()`, `PHONE_MIC`는 `begin(Source.PHONE_MIC)`).
   - 앱이 백그라운드라 포그라운드 서비스 시작이 막히면(`ServiceBlocked` 또는 `SecurityException`) 녹음 중으로 표시하지 않고 `recording_alerts`(`IMPORTANCE_HIGH`) 채널의 `notifications.tapToRecord(source)` 알림을 띄우고 `startWhenVisible = true`로 두며 시작 햅틱(`Haptic::Medium`)을 생략한다.
4. `Recorder`가 `turnOn()`을 시도할 때 `ServiceBlocked`로 막히지 않았다면 `Haptic::Medium`을, `turnOff()`를 실행하면
   `Haptic::Long`을 한 번 울린다. `session.rs`는 `ToggleRecording`에서 직접 `Effect::Haptic`을 방출하지 않는다(중복 진동 방지).

### 2. 햅틱 구분 (OQ-5 기본값)

| 동작 | `Haptic` 값 | 폰 진동(`Recorder.kt`) | Omi 기기(`BleController.kt`, CV1 3.0.21) |
|------|-------------|------------------------|-----------------------------------------|
| `ToggleRecording` → 시작(`turnOn()`) | `Haptic::Medium` | 50 ms | 레벨 `2` (300 ms) |
| `ToggleRecording` → 중단(`turnOff()`) | `Haptic::Long` | 500 ms | 레벨 `3` (500 ms) |
| `Ask` 시작(`begin_question()`) | `Haptic::Medium` | 50 ms | 레벨 `2` (300 ms) |
| `Ask` 종료(1회 다시 누름) | `Haptic::Short` | 20 ms | 레벨 `1` (100 ms) |
| `SaveConversation` | `Haptic::Long` | 500 ms | 레벨 `3` (500 ms) |
| `None` 또는 무시된 이벤트 | 없음 | 없음 | 없음 |

- 시작(`Medium`)과 중단(`Long`)을 길이로 구분해 화면을 보지 않고도 상태를 알 수 있게 한다.
- `ServiceBlocked`로 녹음을 시작하지 못했을 때는 `Medium` 햅틱을 울리지 않는다.

### 3. 알림 계약

- **`paused = true` 중 `Ask` 탭:** `notifications.pausedTap()`(기존 FD-2 일시 중지 알림 유지, 녹음 시작 안 함).
- **`ToggleRecording`으로 일시 중지 전환:** `savedDeviceId`가 있으면 `setPaused(true)`가 기존 상시 알림(`notifications.paused()`)을 띄운다.
- **`ToggleRecording`으로 시작 전환 시 `ServiceBlocked`:** `notifications.tapToRecord()`(눌러 앱을 열면 시작).
- **`SaveConversation`:** `Notice::Saving` / `Notice::NothingToSave` 알림(기존과 동일).

### 4. 질문 중(`State::Asking`) 토글 시 질문 대기 정리 규칙

- `ButtonAction::ToggleRecording`이 `Starting`, `Listening`, `Asking`, `Answering`에서 들어오면
  `ask_on_start`, `ask_until`, `asked_at`, `question`을 즉시 비운다.
- 이어지는 `Recorder.turnOff()` → `end()` → `core.stop()`에서도 동일한 필드가 정리되고,
  전사기가 `Link::Ready`이면 `Stopping`(최대 `STOP_WAIT_MS` = 10,000 ms)으로 꼬리 조각만 저장하고 `Idle`로 간다.
  `Link::Down` 등 비준비 상태이면 즉시 `Idle`로 간다.
- 결과적으로 중단 직전이나 다음 세션에서 지연된 `Effect::Ask` 또는 `Notice::QuestionUnheard`가 발생하지 않는다.
- 이미 전사된 조각은 기존 `stop()` 계약대로 대화에 남아 저장된다.

## UI 접근성과 설정 규칙 (OA-12)

- 버튼 매핑은 `Settings`에 저장되므로 **Omi가 연결돼 있지 않아도(저장 기기가 없어도)** 바꿀 수 있어야 한다.
- 진입 경로는 두 곳 모두 제공한다.
  1. `SettingsScreen`의 기기 섹션(`Omi 버튼` 줄) — 연결 여부·저장 기기 여부와 무관하게 노출.
  2. `DeviceScreen`의 기기 맞춤 설정 섹션 — 기기 연결 중 바로 접근.
- `ButtonSettingsScreen`은 다른 설정 화면과 동일한 `CardScreen` + 3개 `Section` 문법을 따른다.
  1. 제스처 매핑 `Section`: `1회 누르기`와 `2회 누르기` 각각에 `ChoiceLine`(동작별 1줄 설명 포함)으로 4가지 동작(`없음`, `녹음 시작/중단`, `대화 저장`, `질문하기`) 선택 + "길게 누르기는 기기 전원을 끄는 동작이라 바꿀 수 없음" 안내 줄.
  2. 녹음 시작/중단 입력 소스 `Section`: `RadioLine`으로 `Omi`(기본) / `휴대폰 마이크` 선택(위젯 기본 입력 소스와 독립 명시) + `휴대폰 마이크` 선택 시 Android 14/15 백그라운드 제한 경고.
  3. 기본값 복원 `Section`: `Actions` 내 `TextAction`으로 기본값(`1회 = 질문하기`, `2회 = 대화 저장`, `button_toggle_source = "omi"`) 복원(`hasDefaultButtonActions`/`resetButtonActions` 공통).
- 새 문자열은 `values/strings.xml`(영어)과 `values-ko/strings.xml`(한국어)에 함께 넣는다.

## 수용 기준과 검증

| 기준 | 확인 방법 |
|------|-----------|
| `ButtonAction` 기본값(`Ask`, `SaveConversation`)과 구 `Settings` JSON 역직렬화 호환 | `settings.rs` 단위 테스트 |
| `SingleTap`/`DoubleTap` 매핑, 서로 바꾼 매핑, 둘 다 `None`, 길게 누르기·떼기·`Unknown` 무시 | `session.rs` 단위 테스트 |
| 모든 `State`(6종) × `ToggleRecording`/`SaveConversation`/`Ask`/`None` 전이, `Asking` 중 토글 시 질문 대기 정리(`Effect::Ask`·`QuestionUnheard` 미발생) | `session.rs`·`engine/tests.rs` 단위 테스트 |
| `paused = true` 중 `ToggleRecording`은 일시 중지 해제+시작(`Haptic::Medium`), `Ask`는 `pausedTap()`만 표시하고 `ask_on_start`가 남지 않음 | `engine/tests.rs`, `RecorderTest` |
| `ToggleRecording` 중 `button_toggle_source` 독립 동작(`widget_input_source == "phone_mic"`일 때 `Source.OMI` 시작), `ServiceBlocked` 시 녹음 중 미표시·`recording_alerts` `tapToRecord()` 알림·시작 햅틱 생략 | `RecorderTest#toggleRecordingUsesButtonToggleSourceIndependentlyOfWidgetSource` 외 |
| `Event::ToggleRecordingRequested`와 `ButtonAction` FFI 직렬화·바인딩 | `CoreBindingTest` |
| Omi 미연결·저장 기기 없음 상태에서도 `SettingsScreen`에서 버튼 설정 변경 가능, `DeviceScreen` 진입, 기본값 복원, 길게 누르기 안내 문구(한/영, 글자 200%, 가로) | `ScreensTest` |
| 실제 Omi 1회·2회·길게 누르기 전원 동작, 햅틱 길이 체감, 일시 중지 토글 | 실기기([`../09-device-verification.md`](../09-device-verification.md), `OP-60` §13) |

## 미결 사항

- **OQ-5 (햅틱·알림 구분):** 기본값(시작 `Haptic::Medium`, 중단 `Haptic::Long` + 기존 일시 중지 알림)으로 구현한다.
  실기기 체감에서 두 진동 차이가 충분하지 않으면 패턴 진동을 검토한다.
- **`OP-41` 구현 확인:** `paused = true` 중 `Ask` 탭으로 `ask_on_start`가 남지 않게 처리하는 방식(코어에 일시 중지 상태 전달 vs `Recorder`의 거절 피드백)은 `OP-41`에서 확정한다.
