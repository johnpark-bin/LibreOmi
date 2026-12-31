# 03 — 구조

Weft(구 LibreOmi)의 Rust 코어를 Android 앱, macOS 앱(GPUI, [`17-macos-desktop-plan.md`](17-macos-desktop-plan.md) 계획), iOS 셸, 자체 서버가 함께 쓴다. 작업 순서와 상태는
[`12-native-rewrite-plan.md`](12-native-rewrite-plan.md)와 [`17-macos-desktop-plan.md`](17-macos-desktop-plan.md)에 있다.
리브랜딩(`DT-03`–`DT-04`) 완료 전까지 아래 기존 크레이트명은 `libreomi-*`를 유지하고, 신규 `apps/macos`는 처음부터 `weft-*`로 작성한다.

## 1. 디렉터리와 경계

```
crates/
  core/        libreomi-core (→ weft-core)      업무 규칙·개인 맥락·수집원 추상화 전부. UI·플랫폼 API 없음
  ffi/         libreomi-ffi (→ weft-ffi)        UniFFI 바인딩 (liblibreomi/libweft, Kotlin·Swift 코드 생성)
  server/      libreomi-server (→ weft-server)  자체 서버와 TUI (실행 파일 하나)
apps/
  android/     Kotlin, Jetpack Compose
  macos/       Rust, GPUI 데스크톱 앱 (weft-macos, DT-nn 계획, core에 직접 의존)
  ios/         Swift 셸 (RW-42)
```

- **확장 가능한 수집원·개인 맥락 계층 (예고, `DT-02`–`DT-03`)**: 코어는 삶의 이벤트와 기록을 수집해 개인의
  맥락(타임라인·메모리·태스크·Markdown 노트·MCP)으로 정리한다. 1차 핵심 수집원은 Omi·macOS·휴대폰·파일의
  음성 전사·요약과 로컬 캘린더·수동 메모/마커이며, `CaptureSource`/`TimelineItem` 추상화를 통해 향후 다른
  생활 기록 수집원이 동일한 코어 경계·전송 차단 정책(`EgressPolicy`) 아래에 붙을 수 있게 한다.

| 코드 | 가져다 쓸 수 있는 것 | 쓸 수 없는 것 |
|------|----------------------|----------------|
| `core` | 표준 라이브러리, 순수 Rust·C 라이브러리 (SQLite, Opus, HTTP, WebSocket) | UniFFI, JNI, UI 프레임워크, 다른 크레이트 |
| `ffi` | `core`, UniFFI | 업무 규칙. 타입 변환과 스레드 경계만 둔다 |
| `server` | `core`, 비동기 런타임, TUI 라이브러리 | `ffi` |
| `apps/android` | 생성된 Kotlin 바인딩, AndroidX, 추론 런타임 | SQLite, HTTP 직접 호출 (모델 내려받기는 예외) |
| `apps/macos` | `core`, GPUI, macOS 시스템 프레임워크(`platform/`에 `unsafe` 격리), 로컬 추론 | `ffi`(메인 앱), SQLite 직접 접근, 코어 경계 우회 네트워크 호출 |

데스크톱 클라이언트(`apps/macos`, GPUI)는 `core`에 바로 기댄다. `server`가 `ffi` 없이 `core`만으로 빌드되는 것이
코어가 UI와 플랫폼에 기대지 않는다는 확인이다.

### 코어 모듈

| 모듈 | 맡은 일 |
|------|---------|
| `protocol`, `capture` | GATT 상수와 패킷 파서, BLE 캡처 형식 |
| `audio`, `recording` | Opus 디코드, WAV, 미전사 녹음 파일 |
| `model`, `store`, `backup`, `settings` | 데이터, SQLite, 내보내기 JSON v1, 설정과 사용량 |
| `session` | 녹음 세션 상태 머신. 시계와 입출력이 없는 순수 코드 |
| `insights` | 프롬프트, LLM 응답 해석, 긴 전사문 나누기 |
| `vault` | 대화 노트와 날짜 노트의 렌더링, 쓰기 규칙 |
| `path_rule` | 노트의 경로 틀 검사와 풀기 |
| `sdcard` | SD 카드 전송 상태 머신(펌웨어 3.0.20 이전) |
| `ring` | 링 저장소 전송 상태 머신(3.0.20부터). 기기가 보낸 만큼 지우므로 받은 것은 버리지 않고, 시각이 빈 곳에서 녹음을 나눈다 |
| `backend` | 전사·LLM 계약과 클라우드·자체 서버 클라이언트 |
| `mcp` | 폰이 여는 읽기 전용 MCP 서버. 도구, 프로토콜, 수신, 토큰([`specs/mcp.md`](specs/mcp.md)) |
| `platform` | 플랫폼이 구현하는 인터페이스 |
| `device` | 기기 저장소의 용량, 마지막으로 읽은 기기 상태 |
| `engine` | 위를 묶는다. 스레드, 작업 큐, 결과 반영, 이벤트 |

## 2. 플랫폼 경계

플랫폼은 화면, BLE와 마이크, 서비스, 알림, 권한, 비밀 저장, 폴더 쓰기, 온디바이스 추론을 맡는다.
코어가 플랫폼에 부탁하는 길은 셋이다.

- **인터페이스** (`platform` 모듈): `SecretStore`, `VaultFolder`, `OnDevice`. 코어의 작업 스레드에서
  부르므로 블로킹으로 구현한다.
- **이벤트**: 엔진이 리스너 하나로 상태 변화와 요청(햅틱, 알림, 리마인더 예약, 녹음 시작 요청)을
  보낸다. 받는 쪽은 바로 돌아오고 화면 스레드로 넘긴다. 이벤트 안에서 엔진을 다시 부르지 않는다.
- **전달**: 플랫폼이 BLE 알림과 마이크 PCM을 받은 순서대로 엔진에 넣는다. 연결과 구독은 플랫폼이
  관리하고 코어는 바이트만 본다.

경계의 함수는 모두 동기다. Kotlin은 `Dispatchers.IO`에서 부른다. 오류는 종류를 나눈 예외 하나로
넘어가며, 사용자 문구는 플랫폼이 종류를 보고 정한다. 코어는 사용자에게 보일 문장을 만들지 않는다.

### Android 앱의 플랫폼 계층

| 코드 | 맡은 일 |
|------|---------|
| `device/BleController` | 원하는 기기 하나를 붙들고 연결과 재연결을 코루틴 하나로 차례로 한다. `GattQueue`가 GATT 작업을 하나씩 하고, 콜백이 10초 안에 오지 않으면 연결을 버린다 |
| `device/DeviceOverview` | 연결, 배터리, 저장소, 전송을 한 값으로 모으고 끊긴 동안에는 마지막 값을 내놓는다 |
| `device/SilenceAlert` | 하루 동안 Omi의 소리를 받지 못하면 한 번 알린다. 알람 하나와 `Reminders`의 수신자를 쓴다 |
| `device/SdSync` | 코어의 SD 명령을 기기에 쓴다. 옮기다 끊기면 같은 기기가 돌아왔을 때 이어서 옮긴다 |
| `session/Recorder` | 사용자 조작, 연결 변화, 코어의 사건을 한 줄로 세워 서비스, 입력, 세션을 함께 켜고 끈다 |
| `session/SyncService` | SD 전송 동안의 포그라운드 유지와 웨이크락. 끊기면 5분까지 기다린다 |
| `session/RecordingService` | 포그라운드 유지와 웨이크락만 맡는다. Omi는 `connectedDevice`, 폰 마이크는 `microphone` 유형이다 |
| `platform/McpService` | MCP를 켜 둔 동안의 포그라운드 유지. `specialUse` 유형이고 웨이크락은 잡지 않는다. 여닫기는 `platform/McpServer`가 한다 |
| `widget/StatusWidget` | 세션, 기기, 대기열의 상태를 위젯 하나의 값으로 모아 바뀔 때 밀어 넣는다. 누른 것은 `RecordingSwitch`가 `Recorder`에 넘긴다 |
| `platform/Reminders` | 가장 이른 마감에 알람 하나만 건다. 울리면 그사이 마감된 것을 알리고 다음 것을 건다 |

- 저장한 기기는 앱 화면이 한 번 보인 뒤에 기다린다. 부팅이나 알람으로 깨어난 프로세스는 붙지 않는다.
  앱을 갱신한 뒤에는 화면을 열지 않아도 `ReminderReceiver`가 바로 잇는다. 일시 중지였으면 연결만 한다.
- 사용자가 녹음을 끄면 일시 중지다(`Settings.recording_paused`). 다시 켤 때까지 재연결, 비토글 버튼,
  재부팅으로 시작하지 않고 연결은 유지한다. 저장한 Omi가 없으면 멈추기만 한다. 켜는 길은 앱, 위젯,
  꺼짐 알림, 그리고 `녹음 시작/중단(일시 중지 토글)`을 명시 매핑한 Omi 버튼([`specs/button-actions.md`](specs/button-actions.md),
  OD-9)이고 모두 `Recorder`를 거친다. 연결되지 않았을 때 켜면 서비스를 띄워 5분까지 기기를 기다린다.
- 뜻하지 않게 끊기면 세션을 멈추고 서비스를 5분 남긴다. 다시 붙으면 새 세션을 시작한다.
- 앱이 뒤에 있어 서비스가 막히면 세션을 시작하지 않고 알림으로 알린다. 서비스 없이 시작하면 Android가
  프로세스를 얼려 녹음하는 것처럼만 보인다. 앱이 앞으로 오면 시작한다. 알림이나 위젯을 누른 것은 뒤에서도 된다.
- 녹음하던 프로세스가 죽으면 시스템이 서비스를 다시 띄운다. 녹음은 잇지 않고 위젯과 알림만 바로잡는다.

## 3. 스레드

비동기 런타임은 서버에만 있다. 코어는 스레드와 채널을 쓴다.

| 스레드 | 하는 일 | 규칙 |
|--------|---------|------|
| 엔진 | 세션 명령, 버튼, 오디오, 전사 이벤트를 도착 순서대로 처리한다 | 세션 상태는 이 스레드만 바꾼다. 네트워크를 기다리지 않는다 |
| 작업 | 전사, 요약, Markdown 쓰기를 대기열에서 하나씩 꺼내 한다 | 느린 전사가 요약을 막지 않도록 종류마다 스레드 하나 |
| 전사 연결 | 실시간 WebSocket 하나를 읽고 쓴다 | 세션마다 하나. 끝나면 사라진다 |
| 질문 | LLM 답변을 기다린다 | 끝나면 엔진에 결과를 보낸다 |
| MCP 수신 | 켠 동안 연결을 받는다 | 하나. 연결이 올 때까지 잔다. 엔진과 상태를 나누지 않는다 |
| MCP 요청 | 요청 하나에 답하고 끝난다 | 연결마다 하나, 36개까지 |

엔진의 SQLite 연결은 하나이고 잠금으로 나눠 쓴다. 잠금을 쥔 채 네트워크나 플랫폼을 부르지 않는다. MCP는 읽기
전용 연결을 따로 열어 느린 검색이 녹음의 쓰기를 막지 않게 한다. 그 잠금은 MCP 요청끼리만 기다리므로, 쥔 채로
토큰을 다시 확인한다.

## 4. 세션 상태

```
idle ─start→ starting ─준비됨→ listening ─싱글탭→ asking ─싱글탭→ answering ─답변→ listening
                 └─실패·stop→ idle        listening·asking·answering ─stop→ stopping ─꼬리 조각→ idle
```

- `starting`에서 온 `stop`도 처리한다.
- `stopping`은 전사기가 남은 조각을 낼 때까지(최대 10초) 기다린 뒤 대화를 마무리한다.
- 조각은 올 때마다 `live_segments`에 남긴다. 앱이 죽으면 다음 실행이 남은 대화를 마무리한다.
- 2분 동안 새 조각이 없거나 더블탭(기본 매핑)이면 대화를 저장하고 듣기를 이어 간다. 1회·2회 버튼
  동작은 설정으로 바꿀 수 있고, `녹음 시작/중단` 매핑 시의 일시 중지 토글 예외와 질문 대기 정리 규칙은
  [`specs/button-actions.md`](specs/button-actions.md)에 있다.
- 회의·강의용 `SessionMode::Manual`([`specs/meeting-session.md`](specs/meeting-session.md))에서는 사용자가
  시작과 종료를 직접 제어하며 2분 침묵 자동 분할을 하지 않는다. `listening` ↔ `paused` 대화 내부 일시
  중지/재개 시 같은 대화 ID를 유지하고, 장시간 무음 시 `Effect::IdleRecordingReminder`를 한 번 방출한다.
- 원격 전사가 끊기면 그때부터의 오디오를 녹음 파일로 남긴다. 연결이 돌아오면 파일을 닫고, 나중에
  전사한 조각을 같은 대화에 시각 순서로 합친 뒤 다시 요약한다.
- 답변을 기다리는 동안의 오디오는 전사하지 않는다.

## 5. 저장과 재시도

[`specs/storage.md`](specs/storage.md)가 스키마와 대기열 규칙을 정한다. 대화는 전사만으로 먼저 저장되고
요약과 Markdown은 뒤따른다. 키가 없거나 실패해도 대화는 남는다.

## 6. 처리 구성과 서버

[`specs/processing-backends.md`](specs/processing-backends.md)와
[`specs/server-protocol.md`](specs/server-protocol.md)에 있다. 프롬프트와 결과 해석은 코어에 한 벌만
있으므로 어느 구성이든 같은 규칙으로 요약한다.

## 7. 로그

코어와 서버는 `log` 크레이트로 `key=value` 한 줄을 남긴다. `ffi`가 플랫폼 로그로 넘긴다. 작업 ID, 종류,
걸린 시간, 결과를 남기고 전사 내용, 제목, 키, 주소의 인증 정보, 기기 식별자는 남기지 않는다.

## 8. 검증

- 코어: 모듈 안의 단위 테스트, `crates/core/tests/`의 픽스처 재생과 Flutter 구현이 냈던 기준값 비교, 대역 서버를 쓴
  백엔드 테스트.
- 바인딩: 호스트 JVM에서 Kotlin이 픽스처 세션 하나를 끝까지 처리한다.
- 앱: 단위 테스트, 린트, 에뮬레이터에서 화면 조작.
- 실기기: [`09-device-verification.md`](09-device-verification.md).
