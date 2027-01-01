# 16 — 기록·대기열·처리 탄력성·버튼 설정 계획과 작업 현황

대화 기록의 시분초 타임라인, 처리 대기열의 진행률·예상 남은 시간(ETA) 표시, 다중 자체 서버 우선순위와
앱·서버 처리 Fallback 구성, Omi 버튼 이벤트별 동작 매핑 설정, 온디바이스 전사 모델 이원화(`Telegram TinyASR` +
`Cohere Transcribe 2 Nano`)를 구현하는 작업의 계획이자 진행 장부다.
이 문서만 읽고 별도 세션이 작업을 이어 갈 수 있어야 하므로, 작업을 진행하면 같은 브랜치에서 §8의 상태·검증
근거와 §9.3의 진행 기록을 갱신한다.

- 작성: 2026-12-31. 소유자 요구와 확인 답변은 §2.1에 옮겨 적었다.
- 재작성 계획([`12-native-rewrite-plan.md`](12-native-rewrite-plan.md), `RW-nn`)과 기능 확장 계획
  ([`15-feature-expansion-plan.md`](15-feature-expansion-plan.md), `FX-nn`) 위에 이어지는 작업이다. 이 문서의
  작업은 `OP-nn`이다. 기존 문서와 어긋나는 규칙은 §2.4가 기준이다.
- 대상은 Android 앱(`apps/android`), Rust 코어(`crates/core`, `crates/ffi`), 자체 서버(`crates/server`)다.

## 1. 목표

1. **대화 기록 타임라인 시분초 표시.** 기록 목록, 대화 상세(헤더와 전사 조각), Markdown 날짜 노트의
   시간순 항목에 시분초(`HH:mm:ss`) 단위 시각을 남겨, 사용자가 구글 캘린더 같은 외부 일정 기록과
   대조해 대화의 맥락을 정확히 식별할 수 있게 한다.
2. **처리 대기열 진행률·예상 남은 시간·Progress UI.** 밀린 녹음이나 대량 처리 대기열이 쌓였을 때 단순
   남은 건수만 보여 주는 대신, 전체 진행률(백분율·완료/전체 건수·진행 막대), 현재 처리 중인 작업의
   진행 상태, 최근 처리 속도 기준의 최종 완료까지 예상 남은 시간(ETA)을 가시적으로 보여 준다.
3. **다중 자체 서버 우선순위와 처리 구성 Fallback (앱 + `libreomi-server`).**
   - 앱에 자체 서버 여러 대(예: Mac mini 1순위, Linux 서버 2순위)를 등록하고 우선순위대로 처리하게 한다.
   - 대기열(파일 전사·요약)과 질문에서 앞선 서버가 과부하·장애·연결 불가 상태이면 다음 순위 서버나
     사용자가 명시적으로 설정한 Fallback 백엔드로 자동 전환한다.
   - `libreomi-server`에서도 로컬 모델과 클라우드 전사(Gemini·Deepgram), 로컬·ACP와 클라우드
     LLM(OpenAI·Gemini·Claude) 사이의 우선순위와 Fallback을 구성할 수 있게 한다.
4. **Omi 버튼 이벤트별 동작 매핑 설정.** Omi의 1회·2회 누르기에 고정된 동작(질문하기·대화 저장)을
   설정으로 풀어, 사용자가 각 제스처에 `없음`, `녹음 시작/중단(일시 중지 토글)`, `대화 저장(요약)`,
   `질문하기`를 자유롭게 선택할 수 있게 한다.
5. **온디바이스 전사 이원화(`Telegram TinyASR` + `Cohere Transcribe 2 Nano`).** 휴대폰 자체 전사를
   초경량·상시 실시간 프로필(`Telegram TinyASR`, `ko`/`en`/`ja`/`zh` + `tinylid` + 용어 바이어싱, 순수 Rust 코어)과
   고정확도·한영 혼용 프로필(`Cohere Transcribe 2 Nano int8`, 오프라인 발화 단위, `sherpa-onnx`) 두 가지로
   모두 도입하고, 사전 실측 결과를 근거로 사용자가 상황에 맞게 둘 중 하나를 선택해 운영할 수 있게 한다.

## 2. 확정, 가정, 미결

### 2.1 확정 (소유자 요구와 답변, 2026-12-31)

| ID | 내용 |
|----|------|
| OD-1 | 대화 기록 타임라인의 시분초(`HH:mm:ss`) 표기는 **앱 화면 전체**(기록 목록의 날짜·시분초 범위, 대화 상세 헤더의 시작–종료 시분초, 상세 전사 조각별 시분초)와 **Markdown 날짜 노트의 시간순 항목**까지 확장한다 |
| OD-2 | 처리 대기열은 대량 작업이 쌓였을 때 남은 건수 외에 **진행률(숫자와 Progress 막대)**과 현재 처리 속도 기준의 **최종 완료까지 예상 남은 시간(ETA)**을 보여 준다 |
| OD-3 | 앱에 자체 서버를 **여러 대** 등록하고 **우선순위**에 따라 처리할 수 있게 한다(예: Mac mini 1순위 → Linux 서버 2순위) |
| OD-4 | 앱의 다중 자체 서버 우선순위와 단계별 처리 구성 Fallback은 **파일 전사·요약 대기열(및 단건 질문)**에 적용한다. **실시간 전사는 1순위 활성 서버에 고정**하고, 끊기거나 과부하로 닫히면 기존처럼 로컬 녹음 파일에 쌓아 대기열의 우선순위·Fallback 경로로 처리한다 |
| OD-5 | 처리 구성 Fallback은 사용자가 명시적으로 설정한 경로로만 전환한다. Fallback을 설정하지 않은 기본 상태에서는 다른 구성(특히 클라우드)으로 자동 전환하지 않는다 |
| OD-6 | `libreomi-server`는 로컬 모델뿐 아니라 **클라우드 전사(Gemini·Deepgram)**와 **클라우드 LLM API(OpenAI·Gemini·Claude)** 직접 호출을 지원하며, 로컬 모델·ACP·클라우드 사이의 우선순위와 Fallback을 설정할 수 있다 |
| OD-7 | Omi 버튼 사용자 설정의 대상 이벤트는 **1회 누르기(`SingleTap`)와 2회 누르기(`DoubleTap`)**다. 길게 누르기(`LongPressStart`/`LongPressEnd`)는 펌웨어의 기기 전원 종료와 충돌할 위험이 있어 제외한다 |
| OD-8 | Omi 버튼에 연결할 수 있는 동작은 **`없음`**, **`녹음 시작/중단(일시 중지 토글)`**, **`대화 저장(요약)`**, **`질문하기`** 네 가지다. 기본값은 기존 동작(1회=질문하기, 2회=대화 저장)을 유지한다 |
| OD-9 | 버튼에 `녹음 시작/중단(일시 중지 토글)`이 매핑된 경우, 일시 중지 중 그 버튼을 누르면 일시 중지를 풀고 녹음을 시작하며 녹음 중에 누르면 일시 중지 상태로 전환한다. `질문하기` 등 다른 동작은 기존 일시 중지 보호 규칙([`15`](15-feature-expansion-plan.md) FD-2)을 유지한다 |
| OD-10 | 휴대폰 온디바이스 전사는 **`Telegram TinyASR`**(초경량·실시간 스트리밍+2-pass, 한·영·일·중 중심)과 **`Cohere Transcribe 2 Nano`**(고정확도·14언어·한영 혼용, 오프라인 발화 단위) **두 방식을 모두 도입**해 사용자가 설정에서 둘 중 하나를 선택해 운영할 수 있게 한다 |
| OD-11 | `Telegram TinyASR`는 순수 Rust 라이브러리(`dkaraush/tinyasr`, Apache-2.0)를 `crates/core`에 직접 통합하고, 한국어·영어·일본어·중국어 팩 + `tinylid` 언어 감지 + 이름·용어 목록(`terms`) context biasing을 지원한다 |
| OD-12 | 두 온디바이스 모델 도입 전·중에는 동일한 한국어·소음·한영 혼용·영어·무음 음성으로 사전 실측을 수행해 [`13-model-selection.md`](13-model-selection.md)에 근거를 남기고, 기존 `Nemotron`의 유지·교체와 기본 추천 모델을 실측으로 확정한다 |

### 2.2 가정 (틀리면 소유자가 고친다)

| ID | 가정 | 근거 |
|----|------|------|
| OA-1 | 앱의 시분초 타임라인은 `HistoryScreen`과 `ConversationScreen`(헤더·전사 조각)에 적용한다. `MemoriesScreen`, `DeviceScreen` 마지막 확인 시각, `TasksScreen` 마감 시각이 쓰는 `Clock.past`·`Clock.due`는 기존 간결한 표기를 유지한다 | 구글 캘린더 대조 요구는 대화 기록 화면에 집중돼 있다. 시각은 기존 원칙([`15`](15-feature-expansion-plan.md) FX-40)대로 24시간제다 |
| OA-2 | `HistoryScreen` 목록에서는 어제·며칠 전·지난 날짜의 대화도 날짜와 함께 시작–종료 시분초(`HH:mm:ss–HH:mm:ss`, 길이가 0이면 시작 시분초만)를 함께 보인다 | 현재 `Clock.past`는 어제 이후 시각을 생략해 과거 대화의 정확한 시간대를 목록에서 바로 확인할 수 없다 |
| OA-3 | 전사 조각별 시분초는 `ConversationScreen`에서만 보이고 `LiveScreen` 실시간 자막은 기존처럼 간결하게 둔다. `start_at`이 없는 옛 백업 조각은 `conversation.created_at + round(segment.start * 1000)`로 계산하고, 둘 다 없으면 시각을 생략한다 | `LiveScreen`은 실시간 가독성이 우선이고([`11-ui-guide.md`](11-ui-guide.md) §1), `Segment.start_at`은 구 백업에서 `None`일 수 있다(`model.rs`) |
| OA-4 | Markdown 날짜 노트의 "시간순" 항목(`HH:mm:ss–HH:mm:ss`), 접힌 토막 줄(`짧은 대화 N건: HH:mm:ss, …`), "이어진 주제"의 시각을 모두 `HH:mm:ss`로 통일한다. 대화 노트의 파일 이름 `{time}`(`HHmm`)과 frontmatter(`created`, `duration`)는 호환을 위해 바꾸지 않는다 | 날짜 노트는 앱 구간을 멱등하게 다시 쓸 수 있다(`specs/markdown-vault.md`). 파일 이름을 바꾸면 기존 Obsidian 링크가 깨진다 |
| OA-5 | 처리 대기열의 진행률과 ETA는 코어(`crates/core/src/engine/jobs.rs`)가 집계해 FFI로 노출한다. 배치 카운터는 활성·대기 작업이 0이 될 때 초기화되며, **보류(`held`) 작업은 진행률 분모에서 분리**해 따로 표기한다 | 업무 규칙은 코어에 둔다([`03-architecture.md`](03-architecture.md) §1). 보류 건을 분모에 넣으면 진행 막대가 영원히 100%에 닿지 못한다 |
| OA-6 | 완료 표본이 아직 없고 진행 중인 작업의 세부 진행률도 없을 때는 ETA를 "계산 중"으로 표시하거나 숨기고 가짜 숫자를 만들지 않는다. `transcribe`는 오디오 길이(초)당 처리 시간(RTF)의 지수이동평균(EWMA) × 남은 오디오 총길이로, `summarize`·`note`는 건당 소요 시간의 EWMA × 남은 건수로 추정한다 | [`11-ui-guide.md`](11-ui-guide.md) §8과 [`14-server-ui-guide.md`](14-server-ui-guide.md) §2의 "가짜 진행률을 만들지 않는다" 원칙. 녹음 파일 길이가 10초–1시간으로 편차가 커 건수 평균만으로는 오차가 크다 |
| OA-7 | 다중 자체 서버 프로파일은 `Settings`에 우선순위 순서 목록(`id`, `name`, `url`, `enabled`)으로 두고, 각 서버의 토큰은 플랫폼 `SecretStore`에 `server_token:<id>` 키로 저장한다. 기존 단일 `server_url` + `server_token`은 첫 로드·저장 시 무손실로 1순위 프로파일로 자동 이행한다 | `KeystoreSecrets`는 임의 문자열 키를 이미 받는다(`platform/KeystoreSecrets.kt`). 기존 설치의 설정과 토큰을 잃지 않아야 한다 |
| OA-8 | 서버 과부하 판정을 위해 자체 서버 프로토콜 v1을 **하위 호환 확장**한다. `GET /v1/info`에 선택 필드 `queue`를 더하고, 서버 파일 전사 대기열이 설정된 상한을 넘으면 새 `PUT /v1/recordings/{id}`에 `503`(`code: "overloaded"`)을 돌려준다(이미 수락된 `id` 재조회는 그대로 200). 확장 필드가 없는 구 버전 서버와도 호환된다 | 현재 `upload`는 대기열이 아무리 쌓여도 `202`를 반환해 앱이 Mac mini의 과부하를 감지하고 Linux 서버로 돌릴 신호가 없다(`crates/server/src/api.rs`) |
| OA-9 | 앱의 파일 전사·요약·질문 Fallback은 `Retryable`(연결 실패·시간 초과·`429`·`5xx`·`503 overloaded`/`model_not_ready`)과 대상 미준비(`NotConfigured` 또는 서버 해당 역할 모델 없음) 시 다음 후보로 넘어간다. `bad_recording` 같은 입력 자체의 영구 오류는 다른 백엔드로 넘겨도 같으므로 즉시 중단한다. 파일 전사가 성공하면 실제 처리한 서버에 `DELETE /v1/recordings/{id}`를 보내 정리한다 | `DELETE`를 1순위 서버가 아니라 실제 처리한 서버로 보내야 오디오·결과가 정리되고, 무의미한 영구 실패 연쇄를 막는다 |
| OA-10 | `libreomi-server`의 클라우드 API 키는 서버 데이터 폴더의 `0600` 전용 파일(`secrets.json` 등)에 저장하고, `admin.rs`의 `Snapshot`·로그·HTTP 오류에는 키 원문이 아니라 설정 여부(`bool`)만 남긴다. 키 입력·삭제는 민감한 접속 설정과 같이 **TUI에서만** 허용하고 웹 관리 화면에는 상태 표시와 우선순위·Fallback 전환만 둔다 | [`specs/server.md`](specs/server.md)의 "원격에서 권한·보안 경계를 넓히지 않는다" 원칙과 로그 비밀 금지 원칙 |
| OA-11 | `libreomi-server`의 클라우드 전사·LLM 호출은 `crates/core/src/backend/`의 클라이언트를 재사용한다. 서버가 클라우드로 전송하도록 설정되면 관리 화면과 앱의 고지 문안([`08-dev-workflow.md`](08-dev-workflow.md) §8, `PrivacyScreen.kt`)에 그 사실을 알린다 | `crates/server`는 이미 `libreomi-core`에 의존한다. 중복 HTTP 클라이언트를 두지 않고 실패 분류와 보안 규칙을 공유한다 |
| OA-12 | Omi 버튼 매핑 설정은 `Settings`에 저장되므로 Omi가 연결돼 있지 않아도 바꿀 수 있게 `SettingsScreen`(기기 섹션)과 `DeviceScreen` 양쪽에서 진입할 수 있게 한다 | `DeviceScreen`은 연결이 끊겨 있고 마지막 값도 없으면 설정 항목을 열지 못한다(`DeviceScreen.kt`) |
| OA-13 | `Telegram TinyASR`는 `crates.io` 0.1.0(GPL-3.0)을 쓰지 않고, Apache-2.0으로 전환된 2026-12-29 이후 git 커밋(`c2e03f26442ab2e4b9e14c3919a85eede2f86d84`) 또는 이후 Apache-2.0 정식 `crates.io` 릴리스를 고정해 사용한다 | LibreOmi는 MIT 라이선스이며 `crates.io` 0.1.0은 전환 전 GPL-3.0 배포본이다([`13-model-selection.md`](13-model-selection.md) §2.1·§7.1) |
| OA-14 | `Telegram TinyASR`의 1차 지원 언어팩은 한국어(`ko.tzf.gz`), 영어(`en-ru-uk.tzf.gz`), 일본어(`ja.tzf.gz`), 중국어(`zh.tzf.gz`) 4종과 `tinylid.bin.gz` + `silero_vad.onnx.gz`로 시작한다. 사용자는 필요한 언어팩만 선택해 받을 수 있으며, `speech_language`가 지정되면 해당 팩을 바로 쓰고 자동 감지(`""`)면 설치된 팩 후보 안에서 `tinylid`로 고른다 | 4종을 전부 받아도 ~145 MiB이며, 단일 언어 세션(`one_lang`) 제약 하에서 사용자가 주로 쓰는 4개 언어에 집중하는 것이 실용적이다 |
| OA-15 | `Cohere Transcribe 2 Nano`는 `sherpa-onnx` v2.0.4 이후 정식 릴리스(또는 승인 AAR)로 붙일 계획이었으나, **2027-01-01 `javap` 실측으로 `sherpa-onnx 2.0.4` AAR에 `OfflineCohereTranscribeModelConfig`·`OfflineSenseVoiceModelConfig`·`OfflineRecognizer`가 이미 내장돼 있음을 확인**해 버전 변경 없이 `OfflineSherpaSpeech.kt`로 연결했다([`23-ondevice-model-switching-plan.md`](23-ondevice-model-switching-plan.md) `OM-04`–`OM-06`). `litert-community/cohere-transcribe-2.0-nano`는 영어 고정이라 쓰지 않는다 | 2027-01-01 `sherpa-onnx-2.0.4.aar` `javap` 실측 정정 |
| OA-16 | `TinyASR`가 `crates/core` 안에서 동작하면 Android 앱은 모델 파일의 내려받기·SHA-256 검증·압축 해제·경로 전달만 담당하고, 실제 추론은 `crates/core`가 실행해 Android·iOS(빌드 호환)·향후 데스크톱이 같은 코드를 공유한다 | [`03-architecture.md`](03-architecture.md) §1의 코어 공유 원칙과 `dkaraush/tinyasr`의 무의존 순수 Rust 구조 |

### 2.3 미결

기본값이 있는 항목은 그 값으로 진행하고, 소유자가 달리 정하면 이 표와 관련 작업을 고친다.

| ID | 질문 | 기본값 | 영향받는 작업 |
|----|------|--------|---------------|
| OQ-1 | `libreomi-server` 웹 관리 화면(`/admin`)에서도 클라우드 API 키 입력·삭제를 허용할지 | OA-10 (TUI에서만 입력·삭제, 웹에는 설정 여부와 우선순위·Fallback 설정만) | OP-34 |
| OQ-2 | `libreomi-server` 파일 전사 과부하(`overloaded`) 기본 문턱값(대기 건수 또는 대기 오디오 길이) | 기본값은 제한 없음(기존 동작 유지), 사용자가 TUI·웹에서 대기 건수(예: 3–5건) 또는 대기 오디오 분(예: 15분)을 설정하면 초과 시 `503 overloaded` 응답 | OP-30, OP-32, OP-34 |
| OQ-3 | 앱에서 Fallback 후보로 `클라우드`를 추가할 때 별도 확인/경고를 둘지 | 추가 시 "앞선 경로가 실패·과부하이면 외부 업체로 전송되고 비용이 발생할 수 있음" 안내 표시. 기본 Fallback 목록은 비어 있음 | OP-30, OP-33 |
| OQ-4 | 대량 처리 대기열의 진행률·ETA를 Android 알림으로도 띄울지 | 앱 화면(`QueueScreen` 상단 요약 카드 + `SettingsScreen` 대기열 줄)에만 표시하고 상시 알림은 두지 않는다 | OP-21 |
| OQ-5 | Omi 버튼 `녹음 시작/중단(토글)`의 햅틱·알림 구분 | 시작=`Haptic::Medium`(50 ms), 중단(일시 중지)=`Haptic::Long`(500 ms) + 기존 일시 중지 알림으로 손끝과 알림 양쪽에서 구분 | OP-40, OP-42 |
| OQ-6 | `libreomi-server` 클라우드 LLM에 `Custom`(직접 입력 OpenAI 호환 주소)도 포함할지 | OpenAI·Gemini·Anthropic 3사를 기본 지원하고, `libreomi-core`의 `OpenAi::custom`과 같은 구조로 Custom도 선택 가능하게 `OP-30`에서 확정 | OP-30, OP-32, OP-34 |
| OQ-7 | `OP-52` 시점에도 `sherpa-onnx` 정식 릴리스(>v2.0.4)가 나오지 않았을 때 직접 빌드한 고정 커밋 AAR을 넣을지, 정식 릴리스를 기다릴지 | **결정(2027-01-01): `sherpa-onnx 2.0.4` 유지(`build.gradle.kts` 미변경)** — `javap` 실측으로 `2.0.4` AAR에 `OfflineRecognizer`·`OfflineCohereTranscribeModelConfig`·`OfflineSenseVoiceModelConfig`가 이미 내장돼 있음을 확인해 [`docs/23-ondevice-model-switching-plan.md`](23-ondevice-model-switching-plan.md)(`OM-04`–`OM-06`)에서 버전 변경 없이 연결 완료 | OP-52 · OM-04–OM-06 |
| OQ-8 | `TinyASR`와 `Cohere Transcribe 2 Nano`가 모두 들어온 뒤 기존 `Nemotron 3.5`를 카탈로그에 남길지 제거할지 | **결정(2027-01-01): 유지**하되 앱에서 권장 모델(`TinyASR`)을 명확히 제안한다 | OP-50, OP-53 |

### 2.4 다른 문서와 어긋나는 곳의 정리

| 어긋남 | 정리 | 반영 시점 |
|--------|------|-----------|
| [`12-native-rewrite-plan.md`](12-native-rewrite-plan.md) Q-5와 [`specs/processing-backends.md`](specs/processing-backends.md) 계약 1, [`specs/server-protocol.md`](specs/server-protocol.md) Q-5는 "다른 구성으로 자동 전환하지 않는다"고 한다 | OD-3·OD-4·OD-5로 확장한다. 기본값(Fallback 미설정)은 자동 전환 없음이지만, 사용자가 다중 자체 서버 우선순위나 Fallback 체인을 명시 설정하면 대기열과 질문에서 순차 전환한다. 실시간 전사는 1순위 서버 고정을 유지한다 | 이 계획에서 12·스펙에 예고 표시, 구현 시 `OP-30`·`OP-31`에서 스펙 본문 개정 |
| [`12-native-rewrite-plan.md`](12-native-rewrite-plan.md) §5.4와 [`specs/server-protocol.md`](specs/server-protocol.md) 상단은 서버가 "업체의 API 키를 맡거나 클라우드 API를 중계하지 않는다"고 한다 | OD-6으로 개정한다. 사용자가 `libreomi-server`에서 클라우드 전사·LLM을 명시적으로 설정하고 키를 넣으면 서버가 호출·Fallback할 수 있다. 기본 꺼짐이며 관리 화면과 앱 고지에 외부 전송을 알린다 | 이 계획에서 12·스펙에 예고 표시, 구현 시 `OP-30`·`OP-32`·`OP-34`에서 스펙·고지 개정 |
| [`12-native-rewrite-plan.md`](12-native-rewrite-plan.md) D-3, `README.md`, `SUMMARY.ko.md`, [`10-design-principles.md`](10-design-principles.md) §1은 자체 서버를 Apple Silicon Mac 전용으로 적었다 | Linux 지원이 이미 병합돼([`specs/server.md`](specs/server.md)) Apple Silicon Mac과 Linux로 통일했다 | 이 계획 커밋에서 바로 해소 |
| [`15-feature-expansion-plan.md`](15-feature-expansion-plan.md) FD-2·FAC-2와 [`03-architecture.md`](03-architecture.md) §2는 "끈 뒤에는 기기 재연결, 버튼, 재부팅으로 녹음이 시작되지 않는다"고 한다 | OD-9로 좁힌다. `질문하기` 등 비토글 버튼은 일시 중지 중 시작하지 않지만, 사용자가 `녹음 시작/중단(일시 중지 토글)`을 명시 매핑한 버튼은 일시 중지를 해제하고 녹음을 시작한다 | 이 계획에서 15에 표시, 구현 시 `OP-40`·`OP-42`에서 `03-architecture.md`·`09-device-verification.md` 개정 |
| [`specs/markdown-vault.md`](specs/markdown-vault.md) "날짜 노트" 5와 "토막 대화" 4는 시간순 표기를 `HH:mm–HH:mm`으로 정한다 | OD-1·OA-4로 `HH:mm:ss–HH:mm:ss`(토막·이어진 주제는 `HH:mm:ss`)로 확장한다. 기존 `vault/daily.rs` 단위 테스트의 시각 기대값은 요청된 동작 변경으로 근거를 남기고 갱신한다([`08-dev-workflow.md`](08-dev-workflow.md) §3.1) | `OP-10` |
| [`05-omi-ble-protocol.md`](05-omi-ble-protocol.md) "Button events" 표는 1=질문, 2=저장으로 고정 기재한다 | OD-7·OD-8에 따라 1·2는 기본 매핑이며 설정으로 바꿀 수 있음을 표에 반영하고 상세 계약은 `docs/specs/button-actions.md`로 연결한다 | `OP-40` |
| [`specs/processing-backends.md`](specs/processing-backends.md) 상단은 "온디바이스 추론은 플랫폼이 구현", 계약 12는 "온디바이스 전사 용어 목록 없음"으로 적는다 | OD-10·OD-11·OA-16으로 확장한다. `TinyASR`는 순수 Rust 크레이트로 `crates/core`가 직접 실행하며 `ContextGraph` context biasing으로 `terms`를 지원한다. `sherpa-onnx`(`Cohere Nano`, `Nemotron`)와 `LiteRT-LM`은 기존처럼 플랫폼 `OnDevice`로 실행한다 | 이 계획에서 스펙에 예고 표시, 구현 시 `OP-50`·`OP-51`에서 스펙 본문 개정 |
| [`AGENTS.md`](../AGENTS.md) §2는 "`sherpa-onnx`의 버전은 전용 이슈 없이 바꾸지 않는다"고 정한다 | 그대로 유지한다. `OP-52`(`Cohere Transcribe 2 Nano`) 착수 전 전용 이슈 등록 또는 소유자 승인을 거쳐 버전을 올린다. `OP-51`(`TinyASR`)은 `sherpa-onnx`를 건드리지 않는다 | `OP-52` |

## 3. 범위와 제외

**범위.** 앱 대화 기록 목록·상세(헤더와 전사 조각)와 Markdown 날짜 노트의 시분초 타임라인, 코어·FFI·앱의
처리 대기열 진행률·ETA·Progress UI, 앱의 다중 자체 서버 프로파일·우선순위와 대기열·질문 Fallback,
자체 서버 프로토콜 v1 과부하 신호 확장, `libreomi-server`의 로컬↔클라우드 전사·로컬/ACP↔클라우드 LLM
Fallback 및 TUI·웹 관리 화면, Omi 1회·2회 버튼 동작 매핑 설정과 코어·앱 반영, 온디바이스 전사
이원화(`Telegram TinyASR` 순수 Rust 통합 + `Cohere Transcribe 2 Nano` `sherpa-onnx` 통합·사전 실측·모델 선택 UI),
이에 따른 스펙·UI 가이드·고지 문안·매뉴얼·다국어·실기기 검증 절차 갱신.

**제외.**

| 제외 | 이유 | 다시 볼 때 |
|------|------|------------|
| 구글 캘린더 API 직접 연동 및 일정 자동 매칭 | 재작성 계획 §3, [`specs/upstream-features.md`](specs/upstream-features.md) UF-07(보류). 이번 목표는 사용자가 시분초 타임라인으로 직접 대조할 수 있게 하는 것 (OAuth 없는 기기 로컬 캘린더 선택 표시는 [`17-macos-desktop-plan.md`](17-macos-desktop-plan.md) `DT-40`–`DT-43`이 다룬다) | 사용자가 OAuth 기반 캘린더 API 연동을 별도 요청할 때 |
| 실시간 WebSocket 전사 도중 다른 서버·클라우드로의 무중단 전환 | OD-4. 실시간은 1순위 서버에 고정하고 끊기면 로컬 녹음 후 대기열 Fallback으로 처리해 복잡도와 오디오 유실 위험을 줄인다 | 대기열 Fallback만으로 지연이 불편할 때 |
| 다중 서버 간 능동 로드 밸런싱(라운드로빈·가중 분산) 및 헬스 체크 백그라운드 폴링 | 요구는 우선순위 기반 Fallback이다. 상시 폴링은 폰 배터리와 네트워크를 소모한다 | 여러 서버에 동시 분산 처리가 필요할 때 |
| Omi 길게 누르기(`LongPress`)·3회 누르기 매핑 | OD-7. 길게 누르기는 펌웨어 전원 종료와 충돌 위험이 있고, 3회 누르기는 펌웨어 이벤트가 없다 | 펌웨어 동작을 실기기에서 안전하게 확인한 뒤 |
| Omi 버튼의 새 비즈니스 기능(예: 북마크, 태그 달기, 기기 음소거) | OD-8. 기존 검증된 기능 조합에 집중한다 | 펌웨어 3.0.23+ 음소거(UF-04)나 북마크 기능이 생길 때 |
| `Telegram TinyASR`의 75개 전체 언어팩 일괄 등록 | OA-14. 한국어·영어·일본어·중국어 4종을 우선 지원하고 검증한다 | 추가 언어팩 수요가 생길 때 |
| `Cohere Transcribe 2 Nano`의 LiteRT(.litertlm) 경로 | OA-15. 현재 공개 변환본은 영어 고정이라 한국어를 지원하지 않는다 | 다국어 LiteRT 변환·세션 언어 지원이 공식화될 때 |
| `libreomi-server` TUI·웹의 다국어(영어) 지원 | [`15-feature-expansion-plan.md`](15-feature-expansion-plan.md) FA-11 유지 | 소유자가 서버 영어를 요청할 때 |
| iOS 앱 UI 구현 및 `v*` 태그·릴리스·Play 게시 | [`AGENTS.md`](../AGENTS.md) §1–§2. iOS는 코어·FFI 변경 후 빌드 가능 상태만 유지한다 | 소유자가 요청할 때 |

## 4. 제약

- [`AGENTS.md`](../AGENTS.md) §2의 금지 사항과 [`08-dev-workflow.md`](08-dev-workflow.md)의 브랜치,
  커밋, 병합, 회귀 테스트 규칙을 그대로 따른다.
- **코어의 경계.** 타임라인 렌더링(`vault/daily.rs`), 대기열 진행률·ETA 계산, 다중 서버·Fallback
  선택과 재시도 정책, 버튼 이벤트→동작 해석은 코어(`crates/core`)에 둔다. Android 앱은 SQLite를 직접
  읽거나 HTTP 요청을 직접 보내지 않는다([`03-architecture.md`](03-architecture.md) §1).
- **명시적 전송과 비밀 보호.** 사용자가 Fallback이나 서버 클라우드 구성을 켜기 전에는 어떤 오디오·전사문도
  외부 업체로 보내지 않는다. 앱의 서버 토큰과 클라우드 키는 `KeystoreSecrets`에, `libreomi-server`의
  클라우드 키는 `0600` 파일에 저장하고 로그·스냅샷·오류 문장·문서에 남기지 않는다.
- **하위 호환성.**
  - `Settings` JSON은 `#[serde(default)]`로 이전 버전 저장값을 깨지 않고 읽으며, 단일 `server_url` +
    `SecretKey::ServerToken`은 첫 로드/저장 시 1순위 서버 프로파일로 무손실 이행한다.
  - 자체 서버 프로토콜 v1(`X-LibreOmi-Protocol: 1`)은 선택 필드·표준 `503` 오류 코드로 확장해 구 버전
    앱과 구 버전 서버가 서로 깨지지 않는다.
  - SQLite 스키마를 올릴 필요가 생기면 `MIGRATIONS` 뒤에 덧붙이고 이전 버전 업그레이드 테스트와
    `list_queries_use_indexes` 확인을 함께 넣는다([`10-design-principles.md`](10-design-principles.md) §3).
- **BLE 프로토콜 상수**는 [`05-omi-ble-protocol.md`](05-omi-ble-protocol.md)에만 적고 `crates/core/src/protocol.rs`
  한 곳만 가진다.
- **문자열과 UI 기준.** Android 앱의 모든 새 문자열은 `values/strings.xml`과 `values-ko/strings.xml`에
  함께 넣는다. 화면 구성·접근성·글자 200%·다크·가로 검증은 [`11-ui-guide.md`](11-ui-guide.md)를,
  서버 TUI·웹 양쪽 동시 반영과 기호·키 기준은 [`14-server-ui-guide.md`](14-server-ui-guide.md)를 따른다.
- **실기기 안전.** 소유자의 실기기와 Omi에서 기기 녹음 삭제, 앱 데이터 삭제, `DemoActivity --ez seed true`,
  `ScreensTest`를 실행하지 않는다([`11-ui-guide.md`](11-ui-guide.md) §9). 에뮬레이터는 `-no-audio`로 켠다.
- **온디바이스 모델 라이선스·의존성 제약.**
  - `dkaraush/tinyasr`는 반드시 Apache-2.0 전환 이후 커밋(`c2e03f26442ab2e4b9e14c3919a85eede2f86d84` 이상)
    또는 이후 Apache-2.0 정식 `crates.io` 릴리스만 사용한다(`crates.io` 0.1.0 GPL-3.0 금지). 워크스페이스
    `unsafe_code = "forbid"`와 충돌하지 않음을 확인하고, 모델 파일은 [`13-model-selection.md`](13-model-selection.md) §7.1의
    커밋 고정 URL과 SHA-256으로 검증한다.
  - `sherpa-onnx` 버전 변경(`OP-52`)은 [`AGENTS.md`](../AGENTS.md) §2에 따라 전용 이슈 또는 소유자 승인
    없이 진행하지 않는다.

## 5. 기능별 설계

세부 계약은 각 스펙 작업(`OP-10`, `OP-30`, `OP-40`)에서 확정해 `docs/specs/`에 반영한다.

### 5.1 대화 기록 타임라인 시분초 (`OP-10`, `OP-11`)

- **기록 목록 (`HistoryScreen.kt`, `Texts.kt`)**:
  - `Clock`에 대화 기록 전용 시각 포맷터를 추가한다(기존 `Clock.past`는 `MemoriesScreen`, `DeviceScreen` 등
    다른 화면의 회귀를 막기 위해 유지한다).
  - 오늘의 대화는 `오늘 HH:mm:ss–HH:mm:ss`(길이가 0이면 `오늘 HH:mm:ss`), 어제·2–6일 전·그 이전 날짜도
    날짜 표기 뒤에 시작–종료 시분초를 붙인다(예: `어제 14:05:12–14:18:40`, `2026년 12월 29일 09:30:04–09:42:19`).
  - 종료 시각은 `createdAt + durationMs`로 계산한다. 자정을 넘기는 대화도 시작 날짜 기준의 종료 시각을
    자연스럽게 표기한다(예: `23:55:10–00:12:05`).
- **대화 상세 (`ConversationScreen.kt`, `LiveScreen.kt`)**:
  - 상세 헤더는 `Clock.full`에 시분초와 종료 시각을 포함한 범위(`2026년 12월 31일 14:05:12–14:18:40`)를
    표시한다. SD 카드 추정 시각 표식(`date_estimated`)은 그대로 유지한다.
  - 전사 목록의 `SegmentRow`에 선택적 시각 표시 인자(예: `timestamp: String? = null`)를 추가한다.
    `ConversationScreen`에서는 각 조각의 `startAt`(없으면 `createdAt + round(start * 1000)`)을 `HH:mm:ss`로
    전달해 화자 배지 옆(또는 발화 상단 보조 줄)에 `tabular` 정렬 감각으로 읽기 쉽게 배치하고, `LiveScreen`은
    기존처럼 `null`로 넘겨 실시간 화면 밀도를 유지한다.
- **Markdown 날짜 노트 (`crates/core/src/vault/daily.rs`, `docs/specs/markdown-vault.md`)**:
  - `daily.rs`의 `clock` 포맷을 `%H:%M`에서 `%H:%M:%S`로 바꿔 시간순 항목(`- HH:mm:ss–HH:mm:ss [[…]]`),
    접힌 토막 줄(`- 짧은 대화 2건: HH:mm:ss, …`), 이어진 주제 목록의 시각을 모두 초 단위까지 기록한다.
  - 대화 노트의 `created` frontmatter(`%Y-%m-%dT%H:%M:%S`)와 본문 전사 줄(`HH:mm:ss`)은 이미 초 단위를
    쓰고 있으므로 그대로 유지한다. 경로 틀의 `{time}`(`HHmm`)도 기존 파일 이름·링크 호환을 위해 유지한다.

### 5.2 처리 대기열 진행률·ETA·Progress UI (`OP-20`, `OP-21`)

- **코어 진행 상태 모델 (`crates/core/src/engine/jobs.rs`, `crates/core/src/backend/server.rs`, `crates/ffi/src/types.rs`)**:
  - 작업 실행 중 코어가 다음 정보를 메모리에 유지하고 `Topic::Jobs` 변경 이벤트와 함께 `queue_progress()`
    스냅샷으로 FFI에 노출한다.
    - **배치 집계**: 종류별(`transcribe`, `summarize`, `note`) 및 전체의 `completed`(현재 배치에서 끝난 건수),
      `active`(현재 실행 중인 건수, 종류별 0 또는 1), `queued`(자동 처리 대기·재시도 대기 건수),
      `held`(사용자 조치가 필요한 보류 건수). `active + queued == 0`이 되면 배치 완료 카운터를 초기화한다.
    - **현재 실행 중인 작업**: 작업 ID, 종류, 시작 시각, 세부 진행률(`Option<f32>`, `0.0..=1.0`).
      - 자체 서버 파일 전사는 `GET /v1/recordings/{id}`의 `progress` 값을 콜백으로 올려 실시간 반영한다.
      - 온디바이스 파일 전사가 프레임 진행률을 제공할 수 있으면 연동하고, 클라우드 전사·요약·노트처럼
        단계 내부 진행률을 모르는 작업은 `None`(흐르는 막대)으로 둔다.
    - **예상 남은 시간(ETA, `Option<i64>` 밀리초)**:
      - `transcribe`: `RecordingFile::duration_ms()`(또는 `WaitingRecording.duration_ms` 캐시)로 남은 대기
        녹음의 총 오디오 길이를 구하고, 최근 완료된 전사 작업의 실시간 배수(`처리 시간 / 오디오 길이`)
        EWMA(예: α=0.3)를 적용한다. 현재 실행 중인 전사 작업에 세부 진행률 `p > 0.05`와 경과 시간 `elapsed`가
        있으면 현재 작업의 남은 시간(`elapsed * (1 - p) / p`)도 반영한다.
      - `summarize`·`note`: 최근 완료된 같은 종류 작업의 소요 시간 EWMA × 남은 건수.
      - 표본이 0건이고 신뢰할 만한 진행률도 없으면 `None`을 반환한다(OA-6).
      - 처리 구성이나 대상 서버가 바뀌어 처리 속도가 크게 달라질 때는 EWMA 표본을 초기화해 낡은 추정치가
        남지 않게 한다.
- **Android UI (`QueueScreen.kt`, `SettingsScreen.kt`)**:
  - `QueueScreen` 상단에 **진행 요약 카드**를 둔다(대기·실행 작업이 1건 이상일 때):
    - 전체 진행률 숫자(`35% · 7 / 20 완료`)와 결정적 `LinearProgressIndicator`(진행률을 알 수 없을 때는
      불확정 막대).
    - 예상 남은 시간 줄(`약 4분 남음` 또는 표본 수집 중이면 `남은 시간 계산 중`).
    - 단계별 대기 요약(`전사 8 · 요약 5 · 노트 0`), 보류 건이 있으면 별도 경고 배지(`보류 2건`).
  - 각 `JobCard`에서 현재 실행 중인 작업은 "처리 중" 상태와 개별 진행 막대(자체 서버 전사 `progress` 등)를
    표시한다. 녹음 작업 카드에는 녹음 길이도 함께 보여 대량 대기열의 규모를 가늠하게 한다.
  - `SettingsScreen`의 `처리 대기열` 줄 보조 문구도 대기·처리 중일 때 진행률과 남은 시간을 짧게 요약한다
    (예: `처리 중 35% (7/20) · 약 4분 남음`, 보류가 있으면 보류 건수를 함께 안내).

### 5.3 다중 자체 서버 우선순위와 처리 구성 Fallback (`OP-30`–`OP-35`)

#### A. 앱 측 다중 자체 서버 및 Fallback (`OP-30`, `OP-31`, `OP-33`)

- **서버 프로파일 모델 (`crates/core/src/settings.rs`, `crates/ffi/src/types.rs`)**:
  - `ServerProfile { id: String, name: String, url: String, enabled: bool }` 목록을 `Settings.servers`에
    우선순위 순(인덱스 0이 1순위)으로 저장한다.
  - 각 서버의 토큰은 `SecretStore`에 `server_token:<id>` 키로 저장하고, FFI에 `has_server_token(id)`,
    `set_server_token(id, value)`, `test_server_profile(id)`를 제공한다.
  - 기존 `server_url`과 `SecretKey::ServerToken`만 있는 구 설정을 읽으면 자동으로 기본 프로파일 1건으로
    이행하고, 저장 시 일관된 형식을 유지한다(서버 삭제 시 해당 토큰도 삭제).
- **단계별 Fallback 설정 (`Settings`)**:
  - 기존 `stt: Backend`, `llm: Backend`를 1순위로 유지하면서, 선택적인 `stt_fallbacks: Vec<Backend>`와
    `llm_fallbacks: Vec<Backend>`(중복과 1순위 제외, 기본 빈 목록)를 둔다.
  - 예를 들어 1순위가 `Server`(서버 목록: `Mac mini` → `Linux server`), Fallback이 `[Cloud]`라면:
    - **실시간 전사(OD-4)**: 1순위 활성 서버(`Mac mini`, 비활성·미설정이면 다음 활성 서버)에만 연결한다.
      끊기거나 `overloaded`가 오면 기존 엔진 규칙대로 녹음 파일로 스풀링하고 `transcribe` 대기열에 넣는다.
    - **파일 전사(`transcribe`)·요약(`summarize`)·질문(`ask`)**:
      1. 1순위 구성이 `Server`이면 활성 서버 목록을 우선순위 순서대로 시도한다(`Mac mini` → `Linux server`).
      2. 모든 활성 서버가 `Retryable`(연결 불가·시간 초과·`503 overloaded`·`503 model_not_ready`·`5xx`)이거나
         해당 역할 모델 미설정으로 실패하면, 사용자가 지정한 Fallback 백엔드(`Cloud` 또는 `OnDevice`)를 순서대로
         시도한다.
      3. 어느 경로에서든 성공하면 `Conversation.stt_backend` / `llm_backend`에 **실제 처리한 백엔드**를
         기록하고(클라우드 사용량 집계도 실제 클라우드로 처리된 건만 집계), 파일 전사 뒤 `DELETE /v1/recordings/{id}`는
         **실제 전사한 서버**로 호출한다.
      4. 모든 후보가 실패하면 가장 대표적인 원인을 대기열 오류로 남기고 기존 지수 백오프 재시도를 수행한다.
- **처리 구성 UI (`ProcessingScreen.kt`, `Processing.kt`, `PrivacyScreen.kt`)**:
  - 자체 서버 섹션을 **서버 목록 관리**(추가·이름/주소/토큰 편집·활성 토글·위/아래 순서 이동·삭제·서버별
    연결 시험)로 확장한다. 연결 시험 결과에는 모델 상태와 함께 서버가 알려 주는 대기열 상태도 보인다.
  - 전사·요약 각각에 "예비 처리 경로(Fallback)" 선택을 둔다(기본: 없음). Fallback에 클라우드가 포함되면
    해당 클라우드 설정 섹션을 노출하고 외부 전송·비용 안내를 보인다.

#### B. 자체 서버 프로토콜 v1 확장 및 `libreomi-server` Fallback (`OP-30`, `OP-32`, `OP-34`, `OP-35`)

- **프로토콜 v1 하위 호환 확장 (`docs/specs/server-protocol.md`)**:
  - `GET /v1/info` 응답에 선택 객체 `queue`: `{"queued": <n>, "running": <0|1>, "pending_audio_ms": <ms>, "overloaded": <bool>}`
    를 추가한다.
  - 서버가 파일 전사 과부하 기준을 초과한 상태에서 새 `id`의 `PUT /v1/recordings/{id}`가 오면(이미 수락된
    `id`의 재시도·조회는 제외) `503 Service Unavailable`과 `{"error": {"code": "overloaded", "message": "..."}}`를
    반환한다. 앱은 `Expect: 100-continue`를 보내므로 오디오 본문을 올리기 전에 즉시 거절을 받고 2순위
    서버로 넘어간다.
- **`libreomi-server` 로컬·ACP·클라우드 우선순위 및 Fallback (`crates/server/src/{config,infer,queue,live,api,admin,tui}.rs`, `web/`)**:
  - **역할별 백엔드 체인 설정 (`Config`)**:
    - **전사(STT)**: 로컬 모델(`llama-server`)과 클라우드 전사(`gemini`, `deepgram`, 모델명 지정 가능) 중
      1순위와 선택적 Fallback(예: `로컬 → 클라우드` 또는 `클라우드 → 로컬`)을 설정한다.
    - **요약(LLM)**: 로컬 모델(`llama-server`), ACP 에이전트(`claude-haiku`, `claude-sonnet`, `codex`,
      `antigravity`), 클라우드 LLM API(`openai`, `gemini`, `anthropic`, 선택적으로 `custom`) 중 1순위와
      선택적 Fallback을 설정한다.
    - **과부하 임계값**: 파일 전사 대기 건수 또는 대기 오디오 길이 상한을 설정할 수 있다(기본 무제한).
      로컬 전사가 1순위이고 클라우드 전사 Fallback이 설정돼 있으면, 로컬 전사가 과부하·미준비·추론
      실패일 때 서버가 클라우드 전사로 넘길지, 아니면 앱에 `503 overloaded`를 돌려 다음 자체 서버로
      넘기게 할지 동작 우선순위를 `OP-30` 스펙에 명확히 적는다(예: 서버 내부 Fallback이 켜져 있으면
      서버가 직접 Fallback 처리, 꺼져 있거나 모든 내부 경로가 불가하면 `503 overloaded`/`model_not_ready`
      응답으로 앱이 2순위 서버로 전환).
  - **클라우드 호출 재사용과 변환**:
    - `crates/core/src/backend/{gemini,deepgram,openai,anthropic}`를 `crates/server`에서 재사용한다.
    - 파일 전사는 `RecordingFile`을 그대로 `SttBackend::transcribe`에 넘기고, 실시간 전사는 서버가
      `live.rs`에서 받은 오디오를 `SttBackend::open_live` 또는 발화 단위 전사로 연결한다(실시간에서
      클라우드 전사가 1순위일 때의 경로는 `OP-30`에서 확정).
    - LLM은 `/v1/chat/completions` OpenAI JSON 요청을 `LlmRequest`로 변환해 `LlmBackend::complete`로
      호출하고 다시 OpenAI 응답 JSON(`choices[0].message.content`, `usage`)으로 돌려준다.
  - **비밀 저장과 관리 화면 (`admin.rs`, `tui.rs`, `web/admin.html`, `web/admin.js`)**:
    - 클라우드 API 키는 `<서버 폴더>/secrets.json`(`0600`)에 보관한다. `Snapshot`에는 공급자별
      `configured: bool`만 싣고, 로그와 오류 응답에 키 원문을 남기지 않는다.
    - TUI와 웹 관리 화면 모두에서 전사·요약의 1순위/Fallback 구성, 과부하 상한, 클라우드 전송 고지를
      보이고 바꿀 수 있게 한다([`14-server-ui-guide.md`](14-server-ui-guide.md) §1). API 키 입력·삭제는
      OQ-1 기본값에 따라 TUI에서만 처리하고 웹에는 설정 여부만 보인다.

### 5.4 Omi 버튼 이벤트별 동작 매핑 설정 (`OP-40`–`OP-42`)

- **도메인 모델 (`crates/core/src/settings.rs`, `crates/core/src/session.rs`)**:
  - `ButtonAction` 열거형:
    - `None` (없음 — 무시)
    - `ToggleRecording` (녹음 시작/중단 — 일시 중지 토글)
    - `SaveConversation` (대화 저장/요약)
    - `Ask` (질문하기 시작/종료 토글)
  - `Settings` 필드:
    - `button_single_tap: ButtonAction` (기본값: `ButtonAction::Ask`)
    - `button_double_tap: ButtonAction` (기본값: `ButtonAction::SaveConversation`)
    - `LongPressStart`, `SingleTapRelease`, `LongPressEnd`, `Unknown`은 매핑 대상이 아니며 기존처럼 무시한다(OD-7).
- **상태 머신과 플랫폼 동작 (`session.rs`, `engine/mod.rs`, `Recorder.kt`, `Notifications.kt`)**:
  - `Core::handle(Msg::Button)`에서 `parse_button(&raw)`로 얻은 `SingleTap`/`DoubleTap`을 현재 `Settings`의
    `ButtonAction`으로 해석해 `session.button_action(action, now)`에 넘긴다.
  - 동작별 계약:
    - `ButtonAction::None`: 아무 효과 없음(햅틱·알림 없음).
    - `ButtonAction::Ask`: 기존 `SingleTap` 동작 그대로(`Idle`이면 `RequestStart` + `ask_on_start`, `Listening`이면
      `Asking`, `Asking`이면 질문 종료). `Recorder`는 일시 중지 중 `Event::StartRequested`를 받으면 기존
      FD-2대로 `pausedTap()` 알림만 내고 녹음을 시작하지 않는다.
    - `ButtonAction::SaveConversation`: 기존 `DoubleTap` 동작 그대로(듣는 중·질문 중·답변 중이면 `save_now()` +
      `Haptic::Long` + `Notice::Saving`/`NothingToSave`, `Idle`이면 `NothingToSave`).
    - `ButtonAction::ToggleRecording`: 새 `Effect::ToggleRecording` → `Event::ToggleRecordingRequested`를
      방출한다. `Recorder`가 이를 받으면:
      - 현재 녹음 중(`running != null`)이면 `turnOff()`(일시 중지 ON + 세션 종료 + `Haptic::Long`).
      - 현재 녹음 중이 아니고 일시 중지 중이거나 대기 중이면 `turnOn()`(일시 중지 해제 + Omi 녹음 시작 +
        `Haptic::Medium`).
      - 앱이 백그라운드라 포그라운드 서비스 시작이 막히면 기존 `ServiceBlocked` 처리(`tapToRecord()` 알림)를
        그대로 따른다.
  - 질문 중(`State::Asking`)에 `ToggleRecording`이 들어오면 세션을 멈추며 질문 대기 상태도 정리한다.
- **UI (`SettingsScreen.kt`, `DeviceScreen.kt`, 새 화면 또는 섹션)**:
  - `DeviceScreen`의 "기기 맞춤 설정"과 `SettingsScreen`의 "기기" 섹션에서 버튼 설정(`Omi 버튼`)에 접근할 수
    있게 한다(OA-12).
  - `1회 누르기`와 `2회 누르기` 각각에 `ChoiceLine`으로 4가지 동작을 고르게 하고, 기본값 복원 동작과
    "길게 누르기는 기기 전원을 끄는 동작이라 바꿀 수 없음" 안내 문구를 함께 보인다.

### 5.5 온디바이스 전사 이원화 — `Telegram TinyASR` + `Cohere Transcribe 2 Nano` (`OP-50`–`OP-53`)

- **사전 실측과 스펙 확정 (`OP-50`)**:
  - [`13-model-selection.md`](13-model-selection.md) §8의 평가 음성 묶음(`ko-quiet`, `ko-noisy`, `ko-en` 한영 혼용,
    `en`, `silence`, 선택적으로 `ja`·`zh`)으로 `Telegram TinyASR`(Rust CLI/테스트, `terms` 바이어싱 포함/제외
    비교)와 `Cohere Transcribe 2 Nano`(GGUF 또는 ONNX)를 비교 측정해 §9에 기록한다.
  - 특히 확인해야 할 핵심 질문: (1) `TinyASR`가 Omi 소음 환경과 한영 혼용 문장에서 실용 수준인지, `terms`
    바이어싱이 영어 기술 용어를 얼마나 살려 주는지, (2) `Cohere Nano`의 폰 메모리·속도(RTF)·발화 지연이
    [`13-model-selection.md`](13-model-selection.md) §8.6 합격선에 드는지.
  - 실측 결과를 바탕으로 [`specs/processing-backends.md`](specs/processing-backends.md)에 온디바이스 전사
    이원화 계약(코어 내장 `TinyASR` vs 플랫폼 `sherpa-onnx`, 모델별 기능 차이, 메모리·다운로드 기준)을
    반영한다.
- **`Telegram TinyASR` 순수 Rust 코어 통합 (`OP-51`)**:
  - `crates/core`에 `dkaraush/tinyasr`(Apache-2.0 커밋 고정)를 의존성으로 추가하고, 새 온디바이스 백엔드
    모듈(예: `crates/core/src/backend/tinyasr.rs`)에서 `SttBackend`(실시간 `open_live` + 파일 `transcribe`)를
    구현한다.
  - **모델 저장과 전달**: Android 앱의 `ModelCatalog.kt`·`ModelStore.kt`가 `TelegramMessenger/TinyASR`의
    `.gz` 파일(`ko.tzf.gz`, `en-ru-uk.tzf.gz`, `ja.tzf.gz`, `zh.tzf.gz`, `tinylid.bin.gz`, `silero_vad.onnx.gz`)을
    SHA-256 검증 후 압축 해제해 앱 내부 모델 폴더에 저장하고, `Core` 초기화 또는 `OnDevice` 경로 조회로
    코어에 폴더 경로를 넘긴다(기존 `ModelStore`는 `.tar.bz2`와 단일 파일만 다루므로 단일 `.gz` 해제와 크기·해시
    검증을 추가한다).
  - **언어 선택과 `tinylid`**:
    - `Settings.speech_language`가 `"ko"`, `"en"`, `"ja"`, `"zh"` 등으로 지정돼 있으면 해당 언어팩으로
      `tinyasr::Session` / `Transcription`을 바로 연다(해당 팩이 설치돼 있지 않으면 `NotConfigured("stt model")`).
    - 자동 감지(`""`)면 설치된 언어팩 목록을 후보로 `tinyasr::lid::Model`에 넘겨 발화 초반 음성에서 언어를
      고른 뒤 해당 팩으로 전사한다(설치된 언어팩이 1개뿐이면 `tinylid` 없이 바로 그 팩을 쓴다).
  - **실시간·파일·용어 바이어싱**:
    - 실시간은 `tinyasr::Session`(스트리밍 부분 자막 `Partial` + 침묵/발화 종료 시 2-pass 확정 `Segment` +
      단어 시각)을 사용하고, 파일 전사는 `tinyasr::Transcription`(전체 문맥 2-pass, 상수 RAM)을 사용한다.
    - `Settings.terms`가 비어 있지 않으면 `ContextGraph`에 넣어 context biasing을 켠다.
    - 모델은 유휴 시간(예: 1분) 뒤 메모리에서 내려 기존 온디바이스 수명 규칙([`specs/processing-backends.md`](specs/processing-backends.md)
      온디바이스 5)과 맞춘다.
- **`Cohere Transcribe 2 Nano` `sherpa-onnx` 통합 (`OP-52`)**:
  - [`AGENTS.md`](../AGENTS.md) §2에 따라 전용 이슈/소유자 승인을 받은 뒤 `apps/android/app/build.gradle.kts`의
    `fetchSherpa`를 `sherpa-onnx` 정식 릴리스(>v2.0.4) 또는 검증된 고정 커밋 AAR(SHA-256 고정)로 갱신한다.
  - `apps/android/.../inference/SherpaSpeech.kt`와 `LocalInference.kt`에 `OfflineRecognizer` 경로를 추가해
    `cohere-encoder.int8.onnx`·`cohere-decoder.int8.onnx`·`tokens.txt` + `silero_vad.onnx`로 발화 단위 전사를
    실행한다(`SpeechStream`이 VAD로 발화를 자르고 발화 종료 시 오프라인 디코딩해 `Segment` 방출).
  - 모델 카드의 제약(4초 미만 짧은 발화에서 `language=auto` 오류 +2.29%p)을 고려해, `speech_language`가 지정되면
    명시 언어를 전달하고 자동 감지 시 짧은 발화 병합·완화 규칙을 적용한다.
  - `ModelCatalog.kt`에 `cohere-transcribe-2.0-nano-int8`(516 MB, `memoryBytes` 실측 반영)을 등록한다.
- **온디바이스 모델 선택·언어팩 관리 UI (`OP-53`)**:
  - `ProcessingScreen.kt`의 `OnDeviceSection`과 `ModelsScreen.kt`에서 사용자가 온디바이스 전사 모델로
    `Telegram TinyASR (초경량·실시간)`과 `Cohere Transcribe 2 Nano (고정확도·한영 혼용)` 중 하나(필요 시 기존
    `Nemotron` 포함)를 선택·전환할 수 있게 한다.
  - 각 모델 카드에 용량·메모리·특징(실시간 자막 지원 여부, 한영 혼용 적합성, 용어 목록 지원)을 두 언어로
    표기하고, `TinyASR`를 골랐을 때는 `ko`/`en`/`ja`/`zh` 언어팩을 개별 내려받기·삭제할 수 있게 한다.
  - `ProcessingScreen.kt`의 말하는 언어(`speech_language`) 선택지에 `ja`(일본어)·`zh`(중국어)를 추가하거나
    모델별 지원 언어와 맞춘다. Apache-2.0 모델·런타임 고지를 앱 라이선스 화면/문서에 반영한다.

## 6. 영향받는 코드

2026-12-31 기준이다. `K`는 `apps/android/app/src/main/kotlin/org/libreomi/app/`다.

| 위치 | 현재 하는 일 | 바뀌는 것 | 작업 |
|------|--------------|-----------|------|
| `crates/core/src/vault/daily.rs` | 날짜 노트 시간순 `HH:mm–HH:mm` 렌더링 | `%H:%M:%S` 초 단위 타임라인·토막·주제 시각 | OP-10 |
| `K/ui/Texts.kt` | `Clock.past`·`Clock.full`(`HH:mm`) | 대화 기록용 시분초 범위 포맷터, 조각 시각 포맷터 | OP-11 |
| `K/ui/HistoryScreen.kt`, `ConversationScreen.kt`, `LiveScreen.kt` | 목록 상대 날짜, 상세 분 단위 헤더, 시각 없는 `SegmentRow` | 목록·상세 헤더 시작–종료 시분초, 상세 `SegmentRow` 조각별 시분초 | OP-11 |
| `crates/core/src/engine/jobs.rs`, `engine/mod.rs`, `backend/server.rs`, `recording.rs` | 작업 실행·재시도, 서버 폴링(진행률 미노출) | 배치 완료/대기/보류 집계, 서버 전사 진행률 콜백, EWMA 속도·ETA 산출 | OP-20 |
| `crates/ffi/src/lib.rs`, `crates/ffi/src/types.rs` | `Job`, `Settings`, `SecretKey`, `ServerInfo`, `Event` 바인딩 | `QueueProgress`, `ServerProfile`, 서버별 토큰 API, `ButtonAction`, `ToggleRecordingRequested` | OP-20, OP-31, OP-41 |
| `K/ui/QueueScreen.kt`, `SettingsScreen.kt` | 대기열 카드 나열, 대기 건수 문구 | 대기열 상단 진행률·ETA·단계별 요약 카드, 실행 중 카드 진행 막대, 설정 줄 요약 | OP-21 |
| `crates/core/src/settings.rs`, `crates/core/src/engine/providers.rs` | 단일 `server_url`·`ServerToken`, 고정 백엔드 생성 | 다중 `ServerProfile` 우선순위·이행, 단계별 Fallback 체인, 서버별 토큰 조회 | OP-31 |
| `crates/core/src/engine/jobs.rs`, `engine/mod.rs` | 단일 백엔드 실행 | 대기열·질문의 다중 서버→Fallback 순차 실행, 실제 처리 백엔드·서버 기록 및 `forget` | OP-31 |
| `K/ui/ProcessingScreen.kt`, `Processing.kt`, `PrivacyScreen.kt` | 단일 서버 입력란, 단계별 단일 선택, 고지 화면 | 다중 서버 관리·우선순위·개별 시험, 단계별 Fallback 설정, 고지 문안 갱신 | OP-33 |
| `crates/server/src/config.rs`, `infer.rs`, `api.rs`, `queue.rs`, `live.rs` | 로컬 `llama-server`·ACP 추론, 무제한 대기열 수락 | `secrets.json`(0600), 클라우드 전사·LLM 백엔드 연동, 역할별 우선순위·Fallback, 과부하 `503 overloaded`·`/v1/info` 큐 상태 | OP-32 |
| `crates/server/src/admin.rs`, `tui.rs`, `web.rs`, `web/admin.html`, `web/admin.js` | 모델·ACP·토큰·대기열 TUI/웹 관리 | 클라우드 키(TUI)·우선순위·Fallback·과부하 상한 설정과 상태 표시 | OP-34 |
| `crates/core/src/session.rs`, `engine/mod.rs` | `SingleTap`=질문, `DoubleTap`=저장 하드코딩 | `ButtonAction` 기반 해석, `Effect::ToggleRecording` 방출 | OP-41 |
| `K/session/Recorder.kt`, `K/platform/Notifications.kt` | `StartRequested` 처리(일시 중지 시 차단) | `ToggleRecordingRequested` 처리(일시 중지 토글, 햅틱·알림 구분) | OP-42 |
| `K/ui/DeviceScreen.kt`, `SettingsScreen.kt`, 버튼 설정 UI | 마이크 게인·LED·기기 정보 | 1회·2회 버튼 동작 매핑 설정 UI(미연결 시에도 접근 가능) | OP-42 |
| `Cargo.toml`, `crates/core/Cargo.toml`, `crates/core/src/backend/`(새 `tinyasr.rs`), `engine/providers.rs` | 온디바이스 전사를 플랫폼 `OnDevice`에만 위임 | `dkaraush/tinyasr`(Apache-2.0 커밋) 순수 Rust 통합, `ko`/`en`/`ja`/`zh` + `tinylid` + `terms` 바이어싱 | OP-51 |
| `apps/android/app/build.gradle.kts`, `K/inference/{ModelCatalog,ModelStore,LocalInference,SherpaSpeech,SpeechStream}.kt` | `sherpa-onnx` v2.0.4, `OnlineRecognizer`(Nemotron) 전용, `.tar.bz2` 압축 해제 | `.gz` 모델 해제·TinyASR 팩 관리·경로 전달(`OP-51`), `sherpa-onnx` 갱신·`OfflineRecognizer`(Cohere Nano)(`OP-52`) | OP-51, OP-52 |
| `K/ui/{ModelsScreen,ProcessingScreen,Processing}.kt`, `assets/licenses/` | 단일 온디바이스 STT 선택, `ko`/`en` 언어 선택 | TinyASR/Cohere Nano 이원화 선택·언어팩 관리 UI, `ja`/`zh` 언어 선택, Apache-2.0 라이선스 고지 | OP-53 |
| `apps/android/app/src/main/res/values*/strings.xml`, `K/ui/Texts.kt` | 영어·한국어 문자열, 실패 문구 | 새 UI 문자열(양 언어), `overloaded`·Fallback·온디바이스 모델 관련 문구 | OP-11, OP-21, OP-33, OP-42, OP-53, OP-60 |
| `docs/specs/{markdown-vault,processing-backends,server-protocol,server}.md`, 새 `docs/specs/button-actions.md`, `docs/{03,05,08,09,11,13,14}-*.md`, `docs/manual/server.md`, `README.md` | 기존 스펙·가이드·매뉴얼 | 작업별 동작 계약·모델 실측·UI 기준·고지·매뉴얼·실기기 절차 갱신 | 각 작업, OP-60 |

## 7. 수용 기준과 회귀 검증

### 7.1 전체 수용 기준

| ID | 기준 | 확인 방법 |
|----|------|-----------|
| OAC-1 | 기록 목록에서 오늘·어제·지난 날짜의 대화가 날짜와 시작–종료 시분초(`HH:mm:ss–HH:mm:ss`)로 보이고, 대화 상세 헤더와 전사 조각 각각에 `HH:mm:ss`가 표시된다. `start_at`이 없는 옛 백업 대화와 자정을 넘기는 대화도 깨지지 않는다 | `ScreenLogicTest`, `ScreensTest`(두 언어·글자 200%·가로) |
| OAC-2 | Markdown 날짜 노트의 시간순 항목, 접힌 토막 줄, 이어진 주제 시각이 `HH:mm:ss`로 쓰이고 같은 입력에 바이트가 같다. 대화 노트의 파일 이름 규칙과 frontmatter는 바뀌지 않는다 | `vault/daily.rs`·`vault.rs` 단위 테스트 |
| OAC-3 | 처리 대기열에 여러 작업이 있을 때 `QueueScreen`에 전체 진행률(숫자와 막대), 완료/전체 건수, 단계별 대기 수, 보류 건수 분리 표시가 나온다. 표본이 쌓이면 최근 처리 속도 기준 ETA가 갱신되고, 표본이 없을 때는 가짜 ETA를 보이지 않는다 | 코어 `engine/tests.rs`, `ScreenLogicTest`, `ScreensTest` |
| OAC-4 | 자체 서버 파일 전사가 진행 중일 때 서버의 `progress`가 앱 대기열 화면에 반영되고, 실행 중 작업 완료마다 배치 진행률이 앞으로 간다. 모든 활성·대기 작업이 끝나면 배치가 초기화된다 | 코어 통합 테스트(대역 서버), `ScreensTest` |
| OAC-5 | 앱에 자체 서버 2대 이상을 우선순위대로 등록·편집·순서 변경·개별 연결 시험·삭제할 수 있다. 기존 단일 `server_url`과 `server_token` 설정은 업그레이드 시 유실 없이 1순위 서버로 이행된다 | `settings.rs` 단위 테스트, `CoreBindingTest`, `ScreensTest` |
| OAC-6 | 1순위 서버가 연결 불가·`503 overloaded`·`503 model_not_ready`·`5xx`를 반환하면 파일 전사·요약·질문이 자동으로 2순위 서버, 이어서 사용자가 설정한 Fallback 백엔드로 전환된다. 실제 처리한 백엔드와 서버가 기록되고, 완료 뒤 `DELETE`가 해당 서버로 나간다 | 대역 HTTP 서버 2대+클라우드 대역을 쓰는 코어 통합 테스트 |
| OAC-7 | 실시간 전사는 1순위 활성 서버만 사용하고, 끊기거나 `overloaded`로 닫히면 로컬 녹음으로 쌓인 뒤 대기열 Fallback으로 처리된다. Fallback을 설정하지 않은 기본 상태에서는 다른 백엔드로 자동 전환되지 않는다 | `engine/tests.rs` 통합 테스트 |
| OAC-8 | `libreomi-server`에서 로컬↔클라우드 전사(Gemini·Deepgram)와 로컬/ACP↔클라우드 LLM(OpenAI·Gemini·Claude)의 우선순위·Fallback과 과부하 상한을 설정할 수 있다. 1순위가 불가·실패·과부하이면 설정된 Fallback으로 처리하거나 `503 overloaded`를 반환한다. API 키는 `0600` 파일에만 저장되고 `Snapshot`·로그·오류에 노출되지 않는다 | `crates/server` 단위·통합 테스트(대역 클라우드 서버 포함), `tui` 테스트, `scripts/admin_preview.py` |
| OAC-9 | Omi의 1회·2회 누르기를 각각 `없음`, `녹음 시작/중단(일시 중지 토글)`, `대화 저장(요약)`, `질문하기`로 설정할 수 있고, 기본값은 기존(1회=질문하기, 2회=대화 저장)이다. Omi가 끊긴 상태에서도 설정을 바꿀 수 있다 | `settings.rs`·`session.rs` 단위 테스트, `ScreensTest` |
| OAC-10 | `녹음 시작/중단(일시 중지 토글)`에 매핑된 버튼을 누르면 녹음 중에는 일시 중지(종료)되고, 일시 중지 중에는 일시 중지가 풀리며 녹음이 시작된다(햅틱·알림 구분). `없음`은 아무 반응이 없고, `질문하기`는 일시 중지 중 녹음을 시작하지 않는다. 길게 누르기는 무시한다 | `session.rs` 단위 테스트, `RecorderTest`, 실기기 확인 |
| OAC-11 | 새 UI 문구가 영어·한국어 양쪽에 빠짐없이 들어가고, 개인정보 고지 화면과 [`08-dev-workflow.md`](08-dev-workflow.md) §8이 서버 클라우드 전송 및 앱 Fallback을 반영한다 | `./build.sh test`(Android 린트 포함), `ScreensTest` |
| OAC-12 | 새 기능을 기본값으로 둔 상태(서버 1대, Fallback 없음, 버튼 기본 매핑)에서 기존 녹음·전사·요약·노트·위젯·MCP·SD 전송 동작이 바뀌지 않는다 | §7.2 전체 회귀 검증 |
| OAC-13 | `Telegram TinyASR`와 `Cohere Transcribe 2 Nano`의 동일 평가 음성 실측 결과(CER/WER, 한영 혼용, 무음 환각, RTF, 메모리)가 [`13-model-selection.md`](13-model-selection.md) §9에 기록돼 있다 | `OP-50` 측정 기록 |
| OAC-14 | `Telegram TinyASR`가 `crates/core`에서 순수 Rust로 동작해 `ko`/`en`/`ja`/`zh` 실시간 스트리밍+2-pass 및 파일 전사, `tinylid` 자동 언어 선택, `Settings.terms` context biasing이 단위·통합 테스트로 확인되고, iOS 셸 빌드도 깨지지 않는다 | `./build.sh test --target core`, `CoreBindingTest`, `./build.sh build --platform ios` |
| OAC-15 | `Cohere Transcribe 2 Nano int8`이 갱신된 `sherpa-onnx`의 `OfflineRecognizer` 경로로 발화 단위 전사를 수행하고, 모델 파일 손상·메모리 부족 시 앱이 죽지 않고 오류를 분류한다 | `ModelStoreTest`, `SpeechStreamTest`, `NativeInferenceTest` / `InferenceDeviceTest` |
| OAC-16 | 사용자가 `ModelsScreen`·`ProcessingScreen`에서 `Telegram TinyASR`(언어팩 개별 관리 포함)과 `Cohere Transcribe 2 Nano`를 내려받고 전환해 비행기 모드(키·네트워크 없음)에서 온디바이스 전사를 끝까지 실행할 수 있다 | `ScreensTest`, 실기기(Galaxy Z Fold7) 비행기 모드 확인 |

### 7.2 회귀 검증 방법

- **로컬 검증 명령([`AGENTS.md`](../AGENTS.md) §3, [`08-dev-workflow.md`](08-dev-workflow.md) §2)**:
  - 코어 변경: `./build.sh test --target core`
  - 서버 변경: `./build.sh test --target server`
  - 바인딩·Android 앱 변경: `./build.sh test --target app`과 `./build.sh build`
  - 코어·바인딩 변경 후 병합 전: `./build.sh build --platform ios` (macOS), `./build.sh test`, `./scripts/build_test.sh`
- **유지해야 하는 기존 계약과 테스트**:
  - 대화 노트와 경로 규칙: `vault.rs`·`path_rule.rs` 테스트가 기본값에서 수정 없이 통과해야 한다.
  - 날짜 노트(`vault/daily.rs`): `HH:mm` → `HH:mm:ss` 변경은 OD-1에 따른 의도된 동작 변경이다. 기존 테스트의
    시각 문자열 기대값만 초 단위로 갱신하고, 자정·표식 보호·외부 수정·토막 접기·멱등성 단언은 유지한다
    ([`08-dev-workflow.md`](08-dev-workflow.md) §3.1).
  - 백업·저장소: `backup.rs`의 `flutter_export_survives_a_round_trip`, `store.rs`의 스키마 업그레이드 및
    `list_queries_use_indexes` 테스트가 그대로 통과해야 한다.
  - 세션·일시 중지: `session.rs`, `engine/tests.rs`, `RecorderTest`에서 기본 버튼 매핑과 뜻하지 않은 끊김 뒤
    자동 재시작·일시 중지 보호가 그대로 통과해야 한다.
  - 서버 프로토콜: `crates/server/tests/protocol.rs`의 기존 테스트가 확장 없이도 모두 통과해야 한다.
  - 화면: `ScreenLogicTest`, `ThemeTest`, 에뮬레이터의 `ScreensTest`, [`11-ui-guide.md`](11-ui-guide.md) §9
    (영어·한국어, 글자 200%, 라이트·다크, 세로·가로), 서버 화면은 [`14-server-ui-guide.md`](14-server-ui-guide.md) §7
    (TUI 60×16·80×24·120×40, 웹 360·800·1280px).
- **실기기 검증**: Omi 실제 버튼(1회·2회·길게 누르기 전원 동작), 햅틱 구분, 일시 중지 토글, 실제 Mac mini +
  Linux 서버 2대 간 과부하·장애 전환, 대량 SD 동기화 직후 대기열 진행률·ETA 관측, 비행기 모드에서
  `Telegram TinyASR`(한/영/일/중 + `tinylid` + `terms`)와 `Cohere Transcribe 2 Nano`의 온디바이스 전사·전환·RAM/발열은
  자동 테스트로 대신할 수 없다. `OP-60`에서 [`09-device-verification.md`](09-device-verification.md)에 새 절(§13)을
  추가하고 수행한 기기·펌웨어·커밋·관측값을 남긴다.

## 8. 작업 목록

상태는 `대기`, `진행`, `차단`, `완료` 중 하나다. `차단`이면 "남은 쟁점"에 무엇을 누가 풀어야 하는지 적는다.
`완료`는 완료 조건을 모두 충족하고 검증 근거를 적은 뒤에만 쓴다.

### 8.1 순서와 의존 관계

```mermaid
flowchart LR
  OP10[OP-10 날짜 노트 시분초] --> OP11[OP-11 앱 타임라인 시분초]
  OP20[OP-20 코어 대기열 진행률·ETA] --> OP21[OP-21 앱 대기열 Progress UI]
  OP30[OP-30 다중 서버·Fallback 스펙] --> OP31[OP-31 코어 다중 서버·Fallback] & OP32[OP-32 서버 과부하·클라우드 Fallback]
  OP31 --> OP33[OP-33 앱 처리 구성 UI]
  OP32 --> OP34[OP-34 서버 TUI·웹 관리 화면]
  OP31 & OP32 & OP33 & OP34 --> OP35[OP-35 앱·서버 통합 검증·매뉴얼]
  OP40[OP-40 버튼 매핑 스펙] --> OP41[OP-41 코어·FFI 버튼 매핑] --> OP42[OP-42 앱 Recorder·버튼 설정 UI]
  OP50[OP-50 온디바이스 실측·스펙] --> OP51[OP-51 코어 TinyASR 통합]
  OP50 --> OK1{{sherpa-onnx 버전 승인}} --> OP52[OP-52 앱 Cohere Nano 통합]
  OP51 & OP52 --> OP53[OP-53 온디바이스 모델 선택 UI]
  OP11 & OP21 & OP35 & OP42 & OP53 --> OP60[OP-60 다국어·가이드·실기기 런북·통합 회귀]
```

- **독립 갈래**: A(타임라인 `OP-10`–`OP-11`), B(대기열 `OP-20`–`OP-21`), C(처리 탄력성 `OP-30`–`OP-35`),
  D(Omi 버튼 `OP-40`–`OP-42`), E(온디바이스 전사 이원화 `OP-50`–`OP-53`)는 서로 독립이라 병렬로 진행할 수 있다.
- **충돌 주의 지점**: `OP-20`과 `OP-31`은 둘 다 `crates/core/src/engine/jobs.rs`와 `crates/core/src/backend/server.rs`,
  `crates/ffi/src/types.rs`를 건드린다. `OP-31`·`OP-41`·`OP-51`은 `crates/core/src/settings.rs`와
  `crates/core/src/engine/providers.rs`, `OP-33`·`OP-53`은 `ProcessingScreen.kt`를 함께 고친다. 병렬로 진행할
  때는 worktree를 나누고 인터페이스 경계를 맞춘 뒤 순차 rebase·병합한다.

### 8.2 A — 대화 기록 타임라인 시분초

#### OP-10 · Markdown 날짜 노트 시분초 타임라인 확장
- **상태**: 완료
- **선행**: 없음
- **할 일**: [`specs/markdown-vault.md`](specs/markdown-vault.md)의 날짜 노트 시간순·토막·이어진 주제 시각
  계약을 `HH:mm:ss`로 갱신한다. `crates/core/src/vault/daily.rs`의 시각 포맷을 `%H:%M:%S`로 바꾸고,
  자정 넘김·0초 대화·토막 접기·이어진 주제·멱등성 테스트를 갱신·보강한다.
- **완료 조건**: OAC-2. `vault.rs`·`path_rule.rs` 기존 테스트는 수정 없이 통과하고 `vault/daily.rs`의
  갱신 사유가 커밋 본문에 적혀 있다.
- **검증**: `./build.sh test --target core`.
- **검증 근거**: 커밋 `95d78b2`. `./build.sh test --target core` 통과(`libreomi-core` 단위 249 passed, 0 failed, 1 ignored; 통합 `mcp` 11 passed 등 전체 통과). `vault.rs`·`path_rule.rs` 기존 테스트 수정 없이 통과, `vault/daily.rs` 신규 경계 테스트(`seconds_are_kept_for_zero_duration_midnight_and_shared_topics`) 통과.
- **남은 쟁점**: —

#### OP-11 · Android 기록 목록·대화 상세 시분초 타임라인 UI
- **상태**: 완료
- **선행**: OP-10 (앱과 날짜 노트의 시각 표기 규칙을 맞춘다)
- **할 일**: `Texts.kt`에 대화 목록·상세 헤더·전사 조각용 시분초 포맷터를 추가한다(기존 `Clock.past`·`Clock.due`
  유지). `HistoryScreen.kt` 카드에 날짜와 시작–종료 시분초 범위를, `ConversationScreen.kt` 헤더에 시작–종료
  시분초 범위를, `LiveScreen.kt`의 `SegmentRow`에 선택적 조각 시각 표시를 넣어 대화 상세에서만 각 조각의
  `HH:mm:ss`를 보인다. `ScreenLogicTest`와 `ScreensTest`에 오늘/어제/지난 날짜·자정 넘김·`start_at` 누락
  경우를 추가하고 [`11-ui-guide.md`](11-ui-guide.md) §9를 확인한다.
- **완료 조건**: OAC-1. 두 언어·글자 200%·가로 화면에서 시각 문자열이 잘리거나 겹치지 않는다.
- **검증**: `./build.sh test --target app`, 에뮬레이터 `ScreensTest`.
- **검증 근거**: 커밋 `18f2e38`(병합 `c9e6566`). `./build.sh test --target app`, `./build.sh build`, `libreomi-ui`(Android 15) 에뮬레이터 `ScreensTest` 전체 39/39 통과.
- **남은 쟁점**: 두 언어·글자 200%·다크·가로 화면 수동 시각 확인 및 실기기 구글 캘린더 대조는 `09-device-verification.md` §13.1에서 수행한다.

### 8.3 B — 처리 대기열 진행률·ETA·Progress UI

#### OP-20 · 코어·FFI 대기열 진행률·처리 속도·ETA 집계
- **상태**: 완료
- **선행**: 없음
- **할 일**: `crates/core/src/engine/jobs.rs`와 `engine/mod.rs`에 배치 진행률 집계(종류별·전체 완료/실행/대기/보류
  건수, 현재 실행 중인 작업 ID·세부 진행률)와 처리 속도 EWMA(전사는 오디오 길이 기반 RTF, 요약·노트는 건당
  소요 시간) 기반 ETA 계산을 추가한다. `backend/server.rs`의 파일 전사 폴링이 서버의 `progress`를 콜백으로
  엔진에 전달하게 하고, `WaitingRecording`에 오디오 길이(`duration_ms`)를 노출한다. `crates/ffi/`에
  `QueueProgress` 스냅샷과 조회 함수를 추가한다. 표본 0건일 때 ETA가 `None`인지, 보류 작업이 분모에서
  빠지는지, 배치 종료 후 초기화되는지, 백엔드 변경 시 속도 표본이 초기화되는지 단위 테스트로 확인한다.
- **완료 조건**: OAC-3의 코어 부분, OAC-4의 코어 부분.
- **검증**: `./build.sh test --target core`, `./build.sh test --target app`(바인딩 테스트), `./build.sh build --platform ios`(macOS).
- **검증 근거**: `feat/2026-12-31-queue-progress`에서 `recording.rs`(`DurationCache`), `backend/server.rs`(`transcribe_with_progress`), `engine/progress.rs`(`QueueProgress`·EWMA α=0.3·보류 제외·배치 초기화·단계별 초기화), `engine/{mod,jobs}.rs`, `ffi/{types,lib}.rs`(`WaitingRecording.duration_ms`·`queue_progress()`) 구현. `./build.sh test --target core` 통과(unit 258/0/1 ignored, mcp 11, replay 3, ffi 4), `./build.sh test --target app` 통과(`CoreBindingTest` 포함).
- **남은 쟁점**: `./build.sh build --platform ios`는 통합 시 확인. 온디바이스 파일 전사의 프레임 단위 진행률 전달은 `OnDevice` 트레이트 확장이 필요해 범위 밖으로 두고 완료 표본으로 ETA를 산출한다. 기존 `engine::tests::a_long_offline_recording_is_split_at_silences`에서 첫 실행 때 비결정적 타이밍 실패가 1회 있었고 재실행에서 통과함(변경과 무관한 기존 `offline(&[])` 경합).

#### OP-21 · Android 처리 대기열 Progress·ETA UI
- **상태**: 완료
- **선행**: OP-20
- **할 일**: `QueueScreen.kt` 상단에 전체 진행률 카드(백분율·완료/전체·`LinearProgressIndicator`·ETA 또는
  "계산 중"·단계별 대기 요약·보류 건수 분리)를 추가한다. 현재 실행 중인 `JobCard`에 진행 상태와 세부
  진행 막대(또는 흐르는 막대), 녹음 길이를 표시한다. `SettingsScreen.kt`의 처리 대기열 줄에도 진행률과
  ETA 요약을 반영한다. 영어·한국어 문자열을 함께 추가하고 `ScreenLogicTest`·`ScreensTest`를 보강한다.
- **완료 조건**: OAC-3, OAC-4. [`11-ui-guide.md`](11-ui-guide.md) §8–§9 기준 충족(가짜 진행률 없음, 글자 200%·다크·가로 확인).
- **검증**: `./build.sh test --target app`, `./build.sh build`, 에뮬레이터 `ScreensTest`.
- **검증 근거**: 커밋 `5a0b91c`(병합 `df25115`). `./build.sh test --target app`, `./build.sh build`, `libreomi-ui`(Android 15) 에뮬레이터 `ScreensTest` 전체 39/39 통과.
- **남은 쟁점**: 글자 200%·다크·가로 수동 시각 확인 및 실기기 대량 SD 동기화 관측은 `09-device-verification.md` §13.2에서 수행한다. `OQ-4`(상시 알림 미표시 기본값).

### 8.4 C — 다중 자체 서버 우선순위와 처리 구성 Fallback

#### OP-30 · 다중 서버·Fallback·프로토콜 v1 과부하 확장 스펙 확정
- **상태**: 완료
- **선행**: 없음
- **할 일**: [`specs/processing-backends.md`](specs/processing-backends.md), [`specs/server-protocol.md`](specs/server-protocol.md),
  [`specs/server.md`](specs/server.md), [`08-dev-workflow.md`](08-dev-workflow.md) §8을 개정해 다음 계약을 확정한다:
  1. 앱 다중 자체 서버 프로파일과 토큰 키(`server_token:<id>`) 이행 규칙.
  2. 대기열·질문 Fallback 전환 조건(재시도 가능 오류·과부하·미준비 vs 입력 영구 오류)과 실시간 1순위 고정(OD-4).
  3. `/v1/info`의 선택 `queue` 필드와 `PUT /v1/recordings/{id}`의 `503 overloaded` 조건(하위 호환).
  4. `libreomi-server`의 전사(로컬↔Gemini·Deepgram)·LLM(로컬·ACP↔OpenAI·Gemini·Anthropic·선택 Custom)
     우선순위·Fallback과 `503 overloaded`의 상호작용, `secrets.json`(0600) 보안 규칙, 개인정보 고지 문안.
  5. 클라우드 API 인자·응답 형식은 구현 시점의 공식 문서와 기존 `crates/core/src/backend/` 구현을 대조한다.
- **완료 조건**: 스펙만으로 `OP-31`과 `OP-32`를 병렬 구현할 수 있고, OQ-1·OQ-2·OQ-3·OQ-6의 적용 규칙이
  명확히 적혀 있다.
- **검증**: 문서 검토 및 링크 확인.
- **검증 근거**: `docs/specs/{processing-backends,server-protocol,server}.md`, `docs/08-dev-workflow.md` §8 개정(OP-50 예고 문구 유지). 상대 링크 검사 및 `git diff --check` 통과, `crates/core/src/backend/`·`crates/server/src/{api,config,live,queue,infer,admin}.rs` 시그니처·오류 코드 대조 완료.
- **남은 쟁점**: OQ-1·OQ-2·OQ-3·OQ-6은 기본값으로 스펙에 확정했으며, 기본값 변경이 필요할 때만 소유자가 조정한다. `OP-31`·`OP-32` 구현 시점의 외부 업체 API 문서 변동은 각 작업에서 재확인한다.

#### OP-31 · 코어·FFI 다중 자체 서버 프로파일 및 Fallback 실행 엔진
- **상태**: 완료
- **선행**: OP-30
- **할 일**: `crates/core/src/settings.rs`에 `ServerProfile` 목록과 `stt_fallbacks`·`llm_fallbacks`를 추가하고
  구 `server_url` + `server_token`의 무손실 자동 이행을 구현한다. `engine/providers.rs`, `engine/jobs.rs`,
  `engine/mod.rs`에서:
  - 실시간 전사는 1순위 활성 서버만 열도록 고정한다(OD-4).
  - 파일 전사·요약·질문은 활성 서버 목록(우선순위 순) → Fallback 백엔드 목록 순으로 시도하고, 실제 처리한
    백엔드·사용량·`forget` 대상 서버를 정확히 반영한다.
  - `crates/ffi/`에 서버별 토큰(`has_server_token`, `set_server_token`)과 서버별 연결 시험(`test_server_profile`)을
    노출한다.
  - 대역 서버 2대 + 대역 클라우드로 1순위 연결 불가·`503 overloaded`·`503 model_not_ready`·`500`·입력 영구
    실패·구 설정 이행·기본값(Fallback 꺼짐) 회귀를 단위·통합 테스트로 검증한다.
- **완료 조건**: OAC-5의 코어 부분, OAC-6, OAC-7.
- **검증**: `./build.sh test --target core`, `./build.sh test --target app`(바인딩 테스트), `./build.sh build --platform ios`(macOS).
- **검증 근거**: `feat/2026-12-31-multi-server-core`에서 `settings.rs`(`ServerProfile`, `stt_fallbacks`/`llm_fallbacks`, `server_url` 미러링·무손실 이행), `backend/{http,server}.rs`(`QueueInfo`, `ServerInfo.queue`, `503 overloaded` 코드 폴백), `engine/{providers,jobs,mod,progress}.rs`(실시간 1순위 고정·`SpoolOnly` Fallback, 파일 전사·요약·질문 체인 실행, 실제 백엔드·`Usage`·`DELETE` 대상 서버 반영, `no speech` 재시도 시 활성 서버 전체 최선 노력 `forget`, `servers`/Fallback 변경 시 EWMA 초기화), `ffi/{types,lib}.rs`(`ServerProfile`, `QueueInfo`, `has_server_token`, `set_server_token`, `test_server_profile`), Android 최소 호환(`ScreenLogicTest.kt`, `CoreBindingTest.kt`) 구현. `mise exec -- ./build.sh test --target core` 통과(unit 285/0/1 ignored, mcp 11, replay 3, ffi 4), `./build.sh test --target app` 통과(`generateBindings`·`testDebugUnitTest`·`lintDebug`), `./build.sh build --platform ios` 통과(`apps/ios/build/Debug-iphoneos/LibreOmi.app`).
- **남은 쟁점**: Android 다중 서버·Fallback UI(`ProcessingScreen.kt`, `Processing.kt`, `PrivacyScreen.kt`, `strings.xml`)는 `OP-33`, 실제 다중 `libreomi-server` 인스턴스 통합 검증·매뉴얼은 `OP-35`에서 진행한다. 구 `set_secret(ServerToken, ...)`은 `OP-33` 전환 전 호환을 위해 `"server_token"`과 `"server_token:default"`에 함께 반영한다.

#### OP-32 · `libreomi-server` 과부하 신호 및 로컬·ACP↔클라우드 Fallback 엔진
- **상태**: 완료
- **선행**: OP-30
- **할 일**: `crates/server/src/{config,infer,queue,live,api}.rs`에 다음을 구현한다:
  - `secrets.json`(0600) 저장소(키 원문 로그·스냅샷 금지).
  - 전사(로컬 `llama-server` ↔ 클라우드 Gemini·Deepgram)와 LLM(로컬 `llama-server`·ACP ↔ 클라우드
    OpenAI·Gemini·Anthropic·선택 Custom)의 우선순위·Fallback 구성. `libreomi_core::backend`를 재사용하고
    `/v1/chat/completions` OpenAI JSON ↔ `LlmRequest` 어댑터를 둔다.
  - `/v1/info`의 `queue` 요약과 파일 전사 과부하 상한 초과 시 `503 overloaded` 응답(이미 수락된 `id`는
    그대로 유지).
  - 대역 추론과 대역 클라우드 HTTP 서버로 로컬 실패/미준비/과부하 시 클라우드 Fallback, 클라우드 실패 시
    로컬 Fallback, `503 overloaded` 응답, 키 파일 권한(0600)·로그 무노출을 단위·통합 테스트로 검증한다.
- **완료 조건**: OAC-8의 서버 엔진 부분. 기존 `crates/server/tests/protocol.rs` 전체 통과.
- **검증**: `./build.sh test --target server`.
- **검증 근거**: `crates/server/src/{config,cloud,lib,queue,api,live,admin,web}.rs` 및 `crates/server/tests/fallback.rs` 구현(`crates/core` 무수정). `mise exec -- ./build.sh test --target server` 통과(rustfmt·clippy 경고 0, unit 37/37 + main 1/1 + `fallback.rs` 5/5 + 기존 `protocol.rs` 무수정 23/23).
- **남은 쟁점**: TUI·웹 관리 화면 UI 배선은 `OP-34`에서 `admin::Command::{SetSttRouting,SetLlmRouting,SetOverloadLimits,SetSecret}` 및 `Snapshot::{secrets,queue,cloud_enabled}`를 연결한다. 실제 Gemini/Deepgram/OpenAI/Anthropic API 키 종단 간 호출은 소유자 실환경 확인(`OP-60`)이 필요하다.

#### OP-33 · Android 처리 구성 UI — 다중 서버 관리 및 단계별 Fallback
- **상태**: 완료
- **선행**: OP-31
- **할 일**: `ProcessingScreen.kt`와 `Processing.kt`를 확장해 자체 서버 목록(추가·편집·활성 토글·우선순위
  위/아래 이동·삭제·서버별 토큰 입력·서버별 연결 시험 및 대기열 상태 표시)과 전사/요약 단계별 예비 처리
  경로(Fallback) 설정 UI를 만든다. 클라우드 Fallback 선택 시 외부 전송·비용 안내를 보이고, `PrivacyScreen.kt`의
  고지 문안과 `gaps()` 경고를 갱신한다. 영어·한국어 문자열을 함께 넣고 `ScreenLogicTest`·`ScreensTest`를
  추가한다.
- **완료 조건**: OAC-5, OAC-11의 앱 부분. [`11-ui-guide.md`](11-ui-guide.md) §8–§9 기준 충족.
- **검증**: `./build.sh test --target app`, `./build.sh build`, 에뮬레이터 `ScreensTest`.
- **검증 근거**: 커밋 `432ba64`(병합 `6e4dfad`) + `OP-60`에서 `ScreensTest.kt`의 `com.sun.net.httpserver.HttpServer`(Android ART 미지원)를 `java.net.ServerSocket`으로 교체하고 `SemanticsActions.OnClick`·두 번째 다이얼로그 `isDialog()` 한정 수정. `./build.sh test --target app`, `./build.sh build`, `libreomi-ui`(Android 15) 에뮬레이터 `ScreensTest`(전체 38/39 + 수정 테스트 1/1 = 39/39) 통과.
- **남은 쟁점**: 두 언어·글자 200%·다크·가로 수동 시각 확인 및 실제 Mac mini + Linux 2대 전환은 `09-device-verification.md` §13.3에서 수행한다. `OQ-3`(기본값).

#### OP-34 · `libreomi-server` 관리 화면(TUI·웹) Fallback·클라우드 설정
- **상태**: 완료
- **선행**: OP-32
- **할 일**: `crates/server/src/{admin,tui,web}.rs`와 `web/{admin.html,admin.js}`에 전사·요약의 1순위·Fallback
  선택, 클라우드 업체·모델 설정, 과부하 상한 설정, 클라우드 전송 고지를 TUI와 웹 양쪽에 함께 추가한다.
  클라우드 API 키 입력·삭제는 OQ-1 기본값에 따라 TUI에서만 처리하고 웹에는 설정 상태만 표시한다.
  [`14-server-ui-guide.md`](14-server-ui-guide.md)를 갱신하고 `tui` `TestBackend` 테스트(60×16·80×24·120×40)와
  `scripts/admin_preview.py` 확인을 마친다.
- **완료 조건**: OAC-8의 관리 화면 부분. TUI·웹 기능 동등성([`14-server-ui-guide.md`](14-server-ui-guide.md) §1)과
  비밀 무노출 검증.
- **검증**: `./build.sh test --target server`, `scripts/admin_preview.py`(360·800·1280px).
- **검증 근거**: `crates/server/src/{tui,web}.rs`, `crates/server/web/{admin.html,admin.js}`, `scripts/admin_preview.py`, `docs/14-server-ui-guide.md` 구현·갱신. `./build.sh test --target server` 통과(rustfmt·clippy 경고 0, unit 41/41 + main 1/1 + `fallback.rs` 5/5 + `protocol.rs` 23/23), `node --check crates/server/web/admin.js`·`py_compile scripts/admin_preview.py` 통과, `agent-browser` + `admin_preview.py`로 `#routing`·`#jobs` 360/800/1280px 가로 넘침 없음·클라우드 고지(`empty`/`ready`/`broken`)·비밀 읽기 전용·인라인 검증 오류 유지 확인.
- **남은 쟁점**: OQ-1(현재 기본값: 웹 읽기 전용 + `SetSecret` 403). 밝은/어두운 테마·글자 200%·키보드 전용 전체 조작 수동 점검 및 실제 API 키 입력 후 종단 간 확인은 `OP-60`에서 함께 수행한다.

#### OP-35 · 앱 ↔ 다중 `libreomi-server` 통합 검증 및 매뉴얼 갱신
- **상태**: 완료
- **선행**: OP-31, OP-32, OP-33, OP-34
- **할 일**: 실제 `libreomi-server` 인스턴스 2개(예: 포트 분리한 로컬 테스트 2대)와 코어 클라이언트를 붙여
  1순위 서버 중지·과부하(`503 overloaded`) 시 2순위 서버로 자동 전환되고, 2순위 서버에서 전사 완료 후
  `DELETE` 정리까지 끝나는 종단 간 통합 테스트를 추가한다. [`docs/manual/server.md`](manual/server.md)와
  `README.md`(150줄 이내)에 다중 서버 우선순위·Fallback·서버 클라우드 설정 절차를 반영한다.
- **완료 조건**: OAC-6·OAC-8의 종단 간 통합 검증 통과, 매뉴얼과 코드 일치.
- **검증**: `./build.sh test --target core`, `./build.sh test --target server`, `README.md` 줄 수 확인.
- **검증 근거**: `crates/server/tests/multi_server_e2e.rs`(실제 `libreomi-server` HTTP 인스턴스 2대 + `libreomi_core::{Engine, Server}` 연결: `overloaded_primary_fails_over_to_secondary_and_cleans_only_secondary`, `stopped_primary_fails_over_to_secondary_and_reports_queue_info`), `docs/manual/server.md`(다중 서버 우선순위·Fallback, `경로` 탭·과부하 상한·TUI 전용 `secrets.json` `0600`·클라우드 전송 고지), `README.md`(130줄) 갱신. `mise exec -- ./build.sh test --target server` 통과(unit 41/41, main 1/1, `fallback.rs` 5/5, `multi_server_e2e.rs` 2/2, `protocol.rs` 23/23), 상대 링크·`git diff --check` 통과.
- **남은 쟁점**: 실제 Mac mini + Linux 서버 2대 환경 및 `OP-33` Android 처리 구성 UI 통합 확인은 `OP-60`의 실기기/통합 절차로 남긴다.

### 8.5 D — Omi 버튼 이벤트별 동작 매핑 설정

#### OP-40 · Omi 버튼 동작 매핑 스펙 작성
- **상태**: 완료
- **선행**: 없음
- **할 일**: `docs/specs/button-actions.md`를 새로 작성해 대상 이벤트(1회·2회 누르기, 길게 누르기 제외 근거),
  4가지 동작(`None`, `ToggleRecording`, `SaveConversation`, `Ask`)의 상태별 전이 표(`Idle`·`Starting`·
  `Listening`·`Asking`·`Answering`·`Stopping` × 일시 중지 여부), 햅틱·알림 계약, 기본값, 수용 기준을
  적는다. [`05-omi-ble-protocol.md`](05-omi-ble-protocol.md)의 "Button events" 표와
  [`03-architecture.md`](03-architecture.md) §2·§4를 함께 갱신하고 `README.md` 문서 지도에 스펙을 등록한다.
- **완료 조건**: 스펙만으로 `OP-41`과 `OP-42`를 모호함 없이 구현할 수 있다. OD-7·OD-8·OD-9가 반영돼 있다.
- **검증**: 문서 검토, 링크 및 `README.md` 150줄 이내 확인.
- **검증 근거**: `docs/specs/button-actions.md` 작성, `05-omi-ble-protocol.md`·`03-architecture.md` §2·§4·`README.md` 갱신. `session.rs`·`protocol.rs`·`engine/mod.rs`·`Recorder.kt`·`BleController.kt` 실제 심볼 대조, `README.md` 129줄 확인, 상대 링크 검증 및 `git diff --check` 통과.
- **남은 쟁점**: OQ-5(기본값 `Medium`/`Long` 진동으로 진행, 실기기 체감 확인 필요). `OP-41`에서 `paused = true` 중 `Ask` 탭의 `ask_on_start` 잔류 처리 방식 확정 필요.

#### OP-41 · 코어·FFI Omi 버튼 매핑과 `ToggleRecording` 이벤트
- **상태**: 완료
- **선행**: OP-40
- **할 일**: `crates/core/src/settings.rs`에 `ButtonAction`과 `button_single_tap`·`button_double_tap`(기본값
  `Ask`, `SaveConversation`)을 추가한다. `crates/core/src/session.rs`가 `ButtonEvent` 대신 `ButtonAction`을
  받아 처리하도록 리팩터링하고 `Effect::ToggleRecording`을 추가한다. `engine/mod.rs`와 `crates/ffi/`에
  `Event::ToggleRecordingRequested`와 `ButtonAction`을 노출한다. 모든 상태·동작 조합(질문 중 토글, 1회·2회
  서로 바꾼 매핑, 둘 다 `None`, 길게 누르기 무시, 구 설정 기본값 로드)의 단위 테스트를 추가한다.
- **완료 조건**: OAC-9의 코어 부분, OAC-10의 코어 부분.
- **검증**: `./build.sh test --target core`, `./build.sh test --target app`(바인딩 테스트), `./build.sh build --platform ios`(macOS).
- **검증 근거**: `settings.rs`(`ButtonAction`, `button_single_tap`·`button_double_tap` 기본 `Ask`/`SaveConversation`), `session.rs`(`button_action`, `set_recording_paused`, `Effect::ToggleRecording`, `clear_question`), `engine/mod.rs`(`Event::ToggleRecordingRequested`, `Msg::SetPaused`, 설정 기반 매핑), `ffi/{types,platform}.rs` 노출, Android 최소 스텁(`Recorder.kt`·`ScreenLogicTest.kt`·`CoreBindingTest.kt`) 및 단위·바인딩 테스트 추가. `./build.sh test --target core` 통과(`libreomi-core` 266 passed/0 failed/1 ignored, `mcp` 11, `replay` 3, `libreomi-ffi` 4), `./build.sh test --target app` 통과(`generateBindings`·`testDebugUnitTest`·`lintDebug`).
- **남은 쟁점**: `./build.sh build --platform ios` 미실행. Android `Recorder.kt` 실제 일시 중지 토글·버튼 설정 UI는 `OP-42`에서 구현한다. 병렬 테스트 실행 시 기존 `engine::tests::a_long_offline_recording_is_split_at_silences`에서 간헐적 타이밍 경합(`recordings` 조회 시점) 1회 관측, 재실행 시 통과(OP-41 범위 외).

#### OP-42 · Android `Recorder` 일시 중지 토글 및 버튼 설정 UI
- **상태**: 완료
- **선행**: OP-41
- **할 일**: `Recorder.kt`에서 `Event.ToggleRecordingRequested`를 처리해 녹음 중이면 `turnOff()`(일시 중지
  전환 + `Haptic::Long`), 일시 중지·대기 중이면 `turnOn()`(일시 중지 해제 및 녹음 시작 + `Haptic::Medium`)을
  수행하고 서비스 차단 시 기존 `tapToRecord()`로 안내한다. `SettingsScreen.kt`(기기 섹션)과 `DeviceScreen.kt`에서
  열 수 있는 버튼 설정 UI를 만들어 1회·2회 누르기 동작 선택, 기본값 복원, 길게 누르기 전원 안내를
  제공한다. 영어·한국어 문자열을 함께 넣고 `RecorderTest`와 `ScreensTest`를 추가한다.
- **완료 조건**: OAC-9, OAC-10의 자동·에뮬레이터 검증 부분.
- **검증**: `./build.sh test --target app`, `./build.sh build`, 에뮬레이터 `RecorderTest`·`ScreensTest`.
- **검증 근거**: 커밋 `a057c03`(병합 `6d003ea`). `./build.sh test --target app`, `./build.sh build`, `libreomi-ui`(Android 15) 에뮬레이터 `RecorderTest` 10/10·`ScreensTest` 39/39 통과.
- **남은 쟁점**: 실제 Omi 기기의 1회·2회·길게 누르기 전원 동작과 햅틱 체감(`OQ-5`)은 `09-device-verification.md` §13.5에서 확인한다.

### 8.6 E — 온디바이스 전사 이원화 (`Telegram TinyASR` + `Cohere Transcribe 2 Nano`)

#### OP-50 · 온디바이스 전사 사전 실측 및 스펙 확정
- **상태**: 완료
- **선행**: 없음
- **할 일**: [`13-model-selection.md`](13-model-selection.md) §8의 평가 절차로 `Telegram TinyASR`(`ko`/`en`/`ja`/`zh` +
  `tinylid`, `terms` 바이어싱 포함/제외)와 `Cohere Transcribe 2 Nano`(GGUF 또는 ONNX)의 한국어·소음·한영 혼용·
  영어·무음 정확도와 속도·메모리를 비교 측정해 [`13-model-selection.md`](13-model-selection.md) §9에 기록한다.
  [`specs/processing-backends.md`](specs/processing-backends.md)에 코어 내장 `TinyASR`와 플랫폼 `sherpa-onnx`
  `Cohere Nano`의 온디바이스 전사 이원화 계약(언어팩, `tinylid`, `terms` 바이어싱, 짧은 발화 완화, 메모리·유휴
  해제 기준)을 반영하고, `Nemotron` 유지·교체 방침(OQ-8)을 확정한다.
- **완료 조건**: OAC-13. 스펙만으로 `OP-51`과 `OP-52`를 병렬 구현할 수 있다.
- **검증**: 측정 스크립트(`score.py`) 실행 기록, 문서 검토 및 링크 확인(평가 음성·정답은 커밋 금지).
- **검증 근거**: 2026-12-31 M4 Pro 합성 음성 1차 비교(`say` + 핑크 노이즈·15초 무음, 평가 음성 미커밋) 결과를 `13-model-selection.md` §9에 기록(TinyASR 6개 파일 SHA-256 일치, `ko-quiet`/`ko-noisy` 2.88% vs Nano 0.96%, `ko-en` 42.11% vs 41.05%, `en` 2.86% 동일, `ja` 3.23% 동일, `zh` 4.55% vs 0.00%, `silence` 0자 동일, RTF 0.023–0.039/144.8 MB vs 0.023–0.129/589.9 MiB, `tinylid` 100%, `Word.join`·한글 `terms` 동작 확인). `specs/processing-backends.md` 온디바이스 이원화 계약 및 `dkaraush/tinyasr` 벤더링(원본 저장소 1.3 GB 회피) 기준 반영.
- **남은 쟁점**: OQ-7 (`sherpa-onnx` 최신 정식 릴리스는 2026-12-31 여전히 `v2.0.4` → `OP-52` 승인 필요), OQ-8 (`Nemotron`은 `OP-53`까지 비권장 유지). 실제 Omi 녹음(특히 한영 혼용) 측정은 `OP-60`에서 보강한다.

#### OP-51 · Rust 코어·FFI `Telegram TinyASR` 통합 (`ko`/`en`/`ja`/`zh` + `tinylid` + `terms`)
- **상태**: 완료
- **선행**: OP-50
- **할 일**: `crates/core`에 `dkaraush/tinyasr`(Apache-2.0 커밋 `c2e03f26442ab2e4b9e14c3919a85eede2f86d84` 이상
  또는 이후 Apache-2.0 정식 릴리스; `crates.io` 0.1.0 GPL-3.0 금지)를 추가하고 `crates/core/src/backend/tinyasr.rs`에
  실시간(`Session`: 스트리밍+2-pass)·파일(`Transcription`) `SttBackend`를 구현한다.
  - `ko`/`en`/`ja`/`zh` 언어팩 + `tinylid` 자동 언어 선택(설치된 팩 후보 기준) + `Settings.terms` `ContextGraph`
    context biasing을 연결하고, 유휴 시간 뒤 메모리에서 내린다.
  - `apps/android/.../inference/ModelCatalog.kt`·`ModelStore.kt`에 `.gz` 압축 해제·SHA-256 검증(`13-model-selection.md` §7.1)
    과 `TinyASR` 언어팩 4종 + `tinylid` + `silero_vad` 항목을 추가하고, 모델 폴더 경로를 코어에 전달한다.
  - 단위·통합 테스트(언어 지정/자동 감지, `terms` 바이어싱, 미설치 언어팩 `NotConfigured`, 유휴 해제, iOS 셸 빌드)를
    넣는다.
- **완료 조건**: OAC-14. `Cargo.toml`의 `unsafe_code = "forbid"`와 `./build.sh build --platform ios`가 깨지지 않는다.
- **검증**: `./build.sh test --target core`, `./build.sh test --target app`, `./build.sh build --platform ios`(macOS).
- **검증 근거**: `feat/2026-12-31-tinyasr-core`에서 `vendor/tinyasr/`(Apache-2.0 커밋 `c2e03f26`, ~808 KB, `models/`·`web/`·`include/`·`.git/` 제외, `ORIGIN.md` 추가), `crates/core/src/backend/tinyasr.rs`(`TinyAsr`, `Word.join`, `ko`/`en`/`ja`/`zh` + `tinylid` + `terms`, 평면/`ModelStore` 레이아웃 탐색, 60초 유휴 해제), `engine/{providers,mod}.rs`, `crates/ffi/src/lib.rs`(`set_tinyasr_dir`), `ModelStore.kt`(단일 `.gz` 검증·원자적 해제), `ModelCatalog.kt`(`TINYASR_CATALOG` 6종), `ModelStoreTest.kt`, `crates/core/tests/tinyasr_models.rs` 구현. `./build.sh test --target core` 통과(unit 267/0/1 ignored, mcp 11, replay 3, ffi 4), `./build.sh test --target app` 통과(`BUILD SUCCESSFUL`), `./build.sh build --platform ios` 통과(`apps/ios/build/Debug-iphoneos/LibreOmi.app`). 실제 모델 release 통합 테스트(`TINYASR_MODELS_DIR`)에서 `idle_eviction_never_unloads_active_lease` 및 `real_models_transcribe_live_lid_and_terms`(`ko`/`en`/`ja`/`zh` 파일·`tinylid` 자동·실시간 + `terms`, 11.01s) 통과.
- **남은 쟁점**: `vendor/tinyasr`의 `src/kernels.rs`·`src/par.rs`가 ARM NEON·스레드풀에서 제한적 `#[allow(unsafe_code)]`를 쓰므로 `vendor/tinyasr/Cargo.toml`은 `unsafe_code = "deny"`(`dead_code = "allow"`, `clippy::all = "allow"`)로 맞추고 워크스페이스 `crates/`의 `unsafe_code = "forbid"`는 그대로 유지한다. Android `ModelDownloads`·`ProcessingScreen`·`ModelsScreen` 연동(`TINYASR_CATALOG` 다운로드·고아 제외·`core.setTinyasrDir(modelRoot(context))` 호출)은 `OP-53`에서 연결한다. `ja` 합성 음성(`Kyoko`) 첫 단어 `おはようございます。`가 VAD 온셋에서 생략됨(실기기 Omi 음성으로 `OP-60`에서 확인).

#### OP-52 · Android `sherpa-onnx` `Cohere Transcribe 2 Nano` 오프라인 전사 통합
- **상태**: 완료 (`2027-01-01` `sherpa-onnx 2.0.4` 내장 실측 정정 → `docs/23` `OM-04`–`OM-06`에서 버전 변경 없이 구현)
- **선행**: OP-50 (`sherpa-onnx` 버전 변경 승인 불필요 — `2.0.4` 유지)
- **할 일**: (기존 계획: v2.0.4 이후 릴리스로 갱신) → 실제 수행: `apps/android/app/build.gradle.kts`의 `sherpaVersion = "2.0.4"`를 그대로 유지하고 내장 `OfflineRecognizer` (`OfflineCohereTranscribeModelConfig`·`OfflineSenseVoiceModelConfig`) + `Silero VAD` 발화 단위 전사 경로와 `ModelCatalog.kt` 정본(`Cohere Nano` 5파일+VAD 555,938,197 B, `SenseVoice Small` 2파일+VAD 240,193,589 B)을 연결한다.
- **완료 조건**: OAC-15. 기존 `Nemotron` 경로(유지 시)와 `LiteRT-LM` LLM 경로가 회귀하지 않는다.
- **검증**: `./build.sh test --target app`, `./build.sh build`, `git diff -- apps/android/app/build.gradle.kts`(0줄).
- **검증 근거**: 2027-01-01 `javap` 실측으로 `sherpa-onnx-2.0.4.aar` `classes.jar` 내 `OfflineRecognizer`, `OfflineCohereTranscribeModelConfig`, `OfflineSenseVoiceModelConfig` 내장 확인(`build.gradle.kts` 0줄 diff). [`docs/23-ondevice-model-switching-plan.md`](23-ondevice-model-switching-plan.md) `OM-04`(`ModelCatalog.kt` 정본 등록), `OM-05`(`OfflineSherpaSpeech.kt`·`KeyedIdlePool`·`fragileFilesFor`), `OM-06`(`CohereNanoPendingCard` 제거 및 `ModelsScreen`/`ProcessingScreen` 전환 UI) 완료.
- **남은 쟁점**: 실기기(`SM-F966N`) 실제 모델 파일 다운로드·전사 확인 및 `memoryBytes` 실측은 `docs/23` `OM-07`·`OM-12` 및 [`09-device-verification.md`](09-device-verification.md) §13.6에서 수행한다.

#### OP-53 · Android 온디바이스 전사 모델 선택·언어팩 관리 UI 및 고지 갱신
- **상태**: 완료 (`OP-52` 정정 후 `docs/23` `OM-06`으로 `Cohere Nano`·`SenseVoice` 전환 UI 마감)
- **선행**: OP-51, OP-52
- **할 일**: `ModelsScreen.kt`·`ProcessingScreen.kt`·`Processing.kt`를 확장해 사용자가 `Telegram TinyASR`(초경량·실시간·
  한/영/일/중 언어팩 개별 내려받기·용어 바이어싱)과 `Cohere Transcribe 2 Nano`(고정확도·14언어·한영 혼용·발화 단위)
  중 하나를 비교·내려받기·전환할 수 있게 한다. `speech_language` 선택지에 `ja`·`zh`를 지원 모델에 맞춰 추가하고,
  Apache-2.0 라이선스 고지와 [`specs/processing-backends.md`](specs/processing-backends.md) 계약 12·`README.md`를
  갱신한다. 영어·한국어 문자열을 함께 넣고 `ScreenLogicTest`·`ScreensTest`를 추가한다.
- **완료 조건**: OAC-16의 자동·에뮬레이터 검증 부분, [`11-ui-guide.md`](11-ui-guide.md) §8–§9 기준 충족.
- **검증**: `./build.sh test --target app`, `./build.sh build`, 에뮬레이터 `ScreensTest`.
- **검증 근거**: 1차 `TinyASR` + 현행 `Nemotron` 커밋 `f9af8a9`(병합 `0d358af`, `ScreensTest` 39/39) + 2차 `docs/23` `OM-06` 커밋 `f9dc699`(병합 `b850d55`: `CohereNanoPendingCard` 제거, `Cohere Transcribe 2.0 Nano`·`SenseVoice Small`·`Nemotron 3.5` 실제 `ModelCard`/`ChoiceLine`·미설치 바로가기·Cohere 언어 폴백 안내·`ScreenLogicTest`/`ScreensTest` 갱신).
- **남은 쟁점**: `OQ-8`(현행 `Nemotron` 비권장 구버전 유지). 비행기 모드 실기기 확인 및 `SenseVoice` 라이선스 고지 점검은 `docs/23` `OM-07`·`OM-12`와 `09-device-verification.md` §13.6에서 수행한다.

### 8.7 F — 통합 검증·다국어·문서·실기기 런북

#### OP-60 · 다국어 전수 점검, 가이드·실기기 런북 갱신 및 전체 회귀
- **상태**: 진행
- **선행**: OP-11, OP-21, OP-35, OP-42, OP-53
- **할 일**:
  - 모든 새 화면·알림·오류 문구가 영어(`values/strings.xml`)와 한국어(`values-ko/strings.xml`)에
    일치하게 들어가 있는지 점검한다.
  - [`11-ui-guide.md`](11-ui-guide.md) §8 화면 표, [`09-device-verification.md`](09-device-verification.md)에
    새 실기기 확인 절(§13: 시분초 타임라인 대조, 대량 대기열 진행률·ETA, Mac mini + Linux 서버 2대 전환 및
    서버 클라우드 Fallback, Omi 버튼 녹음 토글·일시 중지 해제·길게 누르기 미간섭, 비행기 모드에서
    `Telegram TinyASR` vs `Cohere Transcribe 2 Nano` 전환·한영 혼용·RAM/발열)을 추가한다.
  - 전체 검증 명령(`./scripts/build_test.sh`, `./build.sh test`, `./build.sh build`, `./build.sh build --platform ios`)을
    실행해 OAC-11·OAC-12·OAC-16을 확인하고, [`SUMMARY.ko.md`](../SUMMARY.ko.md)를 최신화한다.
- **완료 조건**: OAC-1–OAC-16의 자동 검증 전부 통과, 실기기 확인이 남은 항목만 명확히 `09-device-verification.md` §13과
  "남은 쟁점"에 정리돼 있다.
- **검증**: [`08-dev-workflow.md`](08-dev-workflow.md) §2의 로컬 검증 명령 전체.
- **검증 근거**: `values/strings.xml` vs `values-ko/strings.xml` `en=767 / ko=767` 누락 0건. `./scripts/build_test.sh` 43건 통과. `./build.sh test` 전체 통과(Rust **375 passed / 0 failed / 2 ignored** + Android `testDebugUnitTest`·`lintDebug` `BUILD SUCCESSFUL`). `./build.sh build`(`app-debug.apk`), `./build.sh build --platform ios`(`LibreOmi.app`) 통과. 에뮬레이터 `libreomi-ui`(Android 15) `RecorderTest` 10/10, `ScreensTest` 39/39(38/39 + `multiServerProfilesAddReorderToggleTestAndDelete` 수정 후 1/1). `docs/11-ui-guide.md` §8·`docs/09-device-verification.md` §13·`SUMMARY.ko.md` 갱신.
- **남은 쟁점**: 실기기 조작(`09-device-verification.md` §13.1–13.6: Omi 버튼, 실제 Mac mini + Linux 서버 2대, 실제 API 키, 비행기 모드 온디바이스 비교·`ja` 첫 어절 누락 확인)과 수동 UI 점검(글자 200%·다크·가로)은 소유자와 함께 수행한다. (`OP-52`·`OP-53`의 `Cohere Nano`·`SenseVoice` 배선은 2027-01-01 `sherpa-onnx 2.0.4` 내장 실측 정정 후 [`docs/23`](23-ondevice-model-switching-plan.md) `OM-04`–`OM-06`에서 완료.)

## 9. 인계

### 9.1 세션을 시작할 때

1. [`AGENTS.md`](../AGENTS.md)와 이 문서를 읽는다. 맡을 작업의 "할 일"과 아래 표의 문서를 읽는다.
2. §8에서 선행이 모두 `완료`인 `대기` 작업을 고른다. `진행`인 작업이 있으면 §9.3의 마지막 기록부터
   이어 간다.
3. 작업마다 [`08-dev-workflow.md`](08-dev-workflow.md) §2.1 규칙의 브랜치를 만들고 첫 커밋에서 상태를
   `진행`으로 바꾼다.

| 작업 | 먼저 읽을 문서 |
|------|----------------|
| 모든 작업 | [`03-architecture.md`](03-architecture.md), [`10-design-principles.md`](10-design-principles.md), [`08-dev-workflow.md`](08-dev-workflow.md) §2–§3 |
| OP-10–OP-11 | [`specs/markdown-vault.md`](specs/markdown-vault.md), [`11-ui-guide.md`](11-ui-guide.md) |
| OP-20–OP-21 | [`specs/storage.md`](specs/storage.md), [`specs/server-protocol.md`](specs/server-protocol.md), [`11-ui-guide.md`](11-ui-guide.md) §8–§9 |
| OP-30–OP-35 | [`specs/processing-backends.md`](specs/processing-backends.md), [`specs/server-protocol.md`](specs/server-protocol.md), [`specs/server.md`](specs/server.md), [`14-server-ui-guide.md`](14-server-ui-guide.md), [`11-ui-guide.md`](11-ui-guide.md), [`manual/server.md`](manual/server.md), [`08-dev-workflow.md`](08-dev-workflow.md) §8 |
| OP-40–OP-42 | [`05-omi-ble-protocol.md`](05-omi-ble-protocol.md), [`15-feature-expansion-plan.md`](15-feature-expansion-plan.md) §2.1(FD-2)·§5.2, [`11-ui-guide.md`](11-ui-guide.md), [`09-device-verification.md`](09-device-verification.md) §4·§12 |
| OP-50–OP-53 | [`13-model-selection.md`](13-model-selection.md) §1–§2·§7–§9, [`specs/processing-backends.md`](specs/processing-backends.md), [`03-architecture.md`](03-architecture.md) §1–§2, [`11-ui-guide.md`](11-ui-guide.md) §8–§9 |
| OP-60 | [`11-ui-guide.md`](11-ui-guide.md) §8–§9, [`14-server-ui-guide.md`](14-server-ui-guide.md) §7, [`09-device-verification.md`](09-device-verification.md) |

### 9.2 작업하면서, 끝낼 때

- 직접 구현한다. 서로 독립인 갈래(§8.1)는 필요할 때 하위 에이전트에 맡길 수 있다. 맡길 때는 작업 ID,
  이 문서 경로, 완료 조건을 주고 worktree를 나눈다([`08-dev-workflow.md`](08-dev-workflow.md) §2.1).
  결과는 맡긴 쪽이 직접 검증하고 이 문서를 고친다.
- 완료 조건을 충족하면 해당 작업의 **검증 근거**에 실행한 명령·결과 요약·커밋 해시(실기기라면 기기와
  펌웨어)를 적고 상태를 `완료`로 바꾼다. 못 한 검증은 이유와 함께 **남은 쟁점**에 적는다.
- 소유자만 풀 수 있는 일(실기기 손 조작, 미결 답변, API 키 입력)에 막히면 상태를 `차단`으로 바꾸고
  필요한 것을 적은 뒤 독립인 다른 작업으로 넘어간다.
- 가정이 틀렸거나 미결(§2.3)이 풀리면 §2와 영향받는 작업의 내용을 같은 브랜치에서 함께 고친다. 작업을
  쪼개거나 더하면 §8.1의 그림도 고친다.
- 병합은 [`08-dev-workflow.md`](08-dev-workflow.md) §2.4(`backup/` 참조 → rebase → `--no-ff` 병합 → 재검증)를
  따른다. `push`, 태그, 릴리스는 소유자가 요청할 때만 한다.

### 9.3 진행 기록

새 줄을 아래에 덧붙인다. 지난 줄은 고치지 않는다.

| 날짜 | 작업 | 한 일 | 근거 |
|------|------|-------|------|
| 2026-12-31 | — | 계획 문서 작성, 소유자 확인(OD-1–OD-9) 반영, 기존 계획·지침 충돌 정리. 구현 없음 | 이 문서를 추가한 커밋 |
| 2026-12-31 | — | 온디바이스 전사 이원화(`Telegram TinyASR` + `Cohere Transcribe 2 Nano`, OD-10–OD-12, OP-50–OP-53) 및 `13-model-selection.md` 평가 반영. 최종 통합 작업을 `OP-60`으로 조정 | 이 갱신을 추가한 커밋 |
| 2026-12-31 | OP-40 | `docs/specs/button-actions.md` 작성, `05-omi-ble-protocol.md`·`03-architecture.md` §2·§4·`README.md` 문서 지도 갱신 | 이 작업을 담은 커밋 |
| 2026-12-31 | OP-30 | 다중 자체 서버·Fallback·프로토콜 v1 과부하 확장(`queue`, `503 overloaded`, `/v1/stream` 내부 클라우드 전환)·`libreomi-server` `secrets.json`(0600)·OpenAI↔`LlmRequest` 어댑터·개인정보 고지 문안 스펙 확정(OP-50 예고 문구 유지) | 이 갱신을 추가한 커밋 |
| 2026-12-31 | OP-50 | M4 Pro 합성 음성 1차 비교(`Telegram TinyASR` vs `Cohere Transcribe 2 Nano Q8_0`), TinyASR 6개 파일 해시 검증, `Word.join`·한글 `terms`·1.3 GB 저장소 벤더링 기준 확인 및 `processing-backends.md` 이원화 계약 확정 | 이 갱신을 추가한 커밋 |
| 2026-12-31 | OP-10 | 날짜 노트 시간순·토막·이어진 주제 시각을 `HH:mm:ss`로 확장하고 `docs/specs/markdown-vault.md` 갱신, `vault/daily.rs` 테스트 기대값 갱신 및 경계 테스트 추가. `./build.sh test --target core` 통과 | `95d78b2` |
| 2026-12-31 | OP-11 | Android `Texts.kt` 시분초 포맷터·보조 함수, `HistoryScreen`·`ConversationScreen`·`LiveScreen`(`SegmentRow`) 타임라인 UI, 한영 문자열, `ScreenLogicTest`·`ScreensTest` 추가. `./build.sh test --target app`·`compileDebugAndroidTestKotlin` 통과(에뮬레이터 `ScreensTest`·시각 확인 미실행) | `ebedabe` |
| 2026-12-31 | OP-20, OP-21 | 코어·FFI 대기열 진행률·EWMA ETA·`duration_ms` 집계(`engine/progress.rs`, `backend/server.rs`, `recording.rs`, `ffi/`)와 Android 대기열 요약 카드·개별 진행 막대·설정 줄 요약 구현 및 양 언어 문자열·테스트 추가 | `feat/2026-12-31-queue-progress` |
| 2026-12-31 | OP-32 | `libreomi-server` `secrets.json`(0600)·`Config` 라우팅/과부하 확장·`/v1/info` `queue`·`503 overloaded`·`libreomi_core::backend` 재사용 STT/LLM/실시간 Fallback·OpenAI↔`LlmRequest` 어댑터·웹 `SetSecret` 403 경계 구현 및 통합 테스트 통과(`crates/core` 무수정) | `./build.sh test --target server` (unit 37, main 1, fallback 5, protocol 23 통과) |
| 2026-12-31 | OP-41 | 코어·FFI `ButtonAction`, `button_single_tap`/`button_double_tap`, `session.button_action`, `set_recording_paused`(`ask_on_start` 잔류 방지), `Effect::ToggleRecording`→`Event::ToggleRecordingRequested` 구현, Android 최소 스텁·단위·바인딩 테스트 추가. `./build.sh test --target core`·`--target app` 통과 | `feat/2026-12-31-button-actions-core` |
| 2026-12-31 | OP-51 | `vendor/tinyasr/`(Apache-2.0 커밋 `c2e03f26`) 벤더링, 코어 `backend/tinyasr.rs`·`providers.rs`·`engine/mod.rs`·FFI `set_tinyasr_dir`, Android `ModelStore.kt` 단일 `.gz` 해제·`ModelCatalog.kt`(`TINYASR_CATALOG` 6종)·`ModelStoreTest.kt`, 실제 모델 통합 테스트(`tinyasr_models.rs`). core/app 테스트·iOS 빌드·실제 모델 통합 테스트 통과 | `feat/2026-12-31-tinyasr-core` |
| 2026-12-31 | OP-42 | Android `Recorder` 일시 중지 토글(`Haptic::Medium`/`Long`, `ServiceBlocked` 햅틱 생략·`tapToRecord()`, `Ask` 일시 중지 차단 유지), `ButtonSettingsScreen`(미연결 `SettingsScreen`·`DeviceScreen` 진입, 기본값 복원, 길게 누르기 안내), 영/한 문자열 및 `ScreenLogicTest`·`RecorderTest`·`ScreensTest` 추가 | `feat/2026-12-31-button-actions-ui` |
| 2026-12-31 | OP-34 | `libreomi-server` TUI(탭 6 `경로`, 키 입력 `•` 마스킹·삭제 확인, `대기열` 상한·과부하 요약)·웹(`#routing`, 읽기 전용 키 상태, `dirty` 폼 보호, `#jobs` 요약)·`admin_preview.py`·`14-server-ui-guide.md` 갱신 및 `TestBackend` 60×16·80×24·120×40·`agent-browser` 360·800·1280px 검증 통과 | `./build.sh test --target server` (unit 41, main 1, fallback 5, protocol 23 통과) |
| 2026-12-31 | OP-31 | 코어·FFI `ServerProfile`·`stt_fallbacks`/`llm_fallbacks`·`QueueInfo`(`ServerInfo.queue`), 구 `server_url`/`server_token` 무손실 이행, 실시간 1순위 고정·`SpoolOnly` Fallback, 파일 전사·요약·질문 순차 전환 및 실제 백엔드/`Usage`/`DELETE` 반영, `has_server_token`/`set_server_token`/`test_server_profile` 바인딩·테스트 구현. core/app 테스트·iOS 셸 빌드 통과 | `feat/2026-12-31-multi-server-core` |
| 2026-12-31 | OP-35 | `crates/server/tests/multi_server_e2e.rs`(실제 `libreomi-server` 2대 ↔ `libreomi_core::{Engine, Server}`: 1순위 과부하 `503 overloaded`/중지→2순위 전환, `DELETE` 정리, 1순위 무오염, `/v1/info` `queue` 조회) 추가, `docs/manual/server.md`·`README.md`(130줄) 갱신 | `test/2026-12-31-multi-server-e2e` |
| 2026-12-31 | OP-33 | Android 다중 자체 서버 관리(추가·편집·토글·순서 이동·삭제·서버별 토큰/연결 시험·`QueueInfo`), 단계별 Fallback UI(클라우드 외부 전송·비용 안내·OD-4 안내), `privacy_sends_body`·`gaps()`·`Texts.kt` 보강, 영/한 문자열 및 `ScreenLogicTest`·`ScreensTest` 추가. `./build.sh test --target app`·`compileDebugAndroidTestKotlin` 통과(에뮬레이터·APK 미실행) | `feat/2026-12-31-multi-server-ui` |
| 2026-12-31 | OP-53 | 1차(`TinyASR` + 현행 `Nemotron`, `OP-52` 승인 대기): `ModelDownloads` `DOWNLOAD_CATALOG` 통합·`AppGraph` `setTinyasrDir`, `ModelsScreen`·`ProcessingScreen`·`Processing` 모델 전환·언어팩/보조 관리·`ja`/`zh`·`gaps()`, `AboutScreen`·`assets/licenses/tinyasr.txt` Apache-2.0 고지, 영/한 문자열 및 `ScreenLogicTest`·`ScreensTest` 추가. `./build.sh test --target app`·`compileDebugAndroidTestKotlin` 통과(에뮬레이터·APK·`OP-52` 대기) | `feat/2026-12-31-on-device-model-ui` |
| 2027-01-01 | OP-52·OP-53 정정 | `sherpa-onnx-2.0.4.aar` `javap` 실측으로 `OfflineRecognizer`·`OfflineCohereTranscribeModelConfig`·`OfflineSenseVoiceModelConfig` 내장 확인(`build.gradle.kts` 미변경). `OQ-7`/`OA-15`/`OP-52` 실측 정정 및 `docs/23` `OM-04`–`OM-06` 완료에 맞춰 `OP-52`·`OP-53` `완료` 갱신 | `docs/2027-01-01-om08-doc-alignment` |
| 2026-12-31 | OP-60 | 영/한 767건 정합성, `build_test.sh` 43건, `./build.sh test`(Rust 375/0/2·Android 유닛/린트), APK·iOS 빌드, 에뮬레이터 `RecorderTest` 10/10·`ScreensTest` 39/39(`ScreensTest.kt` `ServerSocket`·`OnClick`·`isDialog` 수정 포함), `11-ui-guide.md` §8·`09-device-verification.md` §13·`SUMMARY.ko.md` 갱신. `OP-52`는 `sherpa-onnx` 승인으로 `차단` 표시 | `75abbc3` (`1a7f0f4`) |
