# 스펙: 자체 서버 프로토콜 v1

폰(코어의 서버 클라이언트)과 `libreomi-server` 사이의 계약이다. 이 문서만으로 양쪽을 따로 만들 수
있어야 한다. 서버는 폰에서 돌리기 어려운 모델을 대신 돌리는 장비다. 기본 상태는 로컬 전용이며, 사용자가
`libreomi-server`에서 클라우드 전사(`gemini`, `deepgram`)나 클라우드 LLM(`openai`, `gemini`, `anthropic`,
`custom`)을 명시적으로 설정하고 API 키를 넣은 경우에만 서버가 해당 업체를 호출·Fallback한다. 요약을 설치된
에이전트(ACP)에 맡기는 것도 사용자가 고른 때에만 켠다([`server.md`](server.md)).

## 범위

연결 시험, 파일 전사, 실시간 전사, LLM 요청, 서버가 닿지 않을 때 폰의 동작을 정한다. 서버 안의 처리와 관리
화면은 [`server.md`](server.md)에 있다. 아래 "공통"부터 "서버가 닿지 않을 때"까지가 동작 계약이다.

## 공통

- 기본 주소는 사용자가 넣은 `http(s)://호스트[:포트]`다. 기본 포트는 7443이다. `http`는 앱이 경고한다.
  외부 접근 경로와 TLS 종단은 사용자가 마련한다(A-8). `tailscale serve`를 권한다.
- 모든 요청에 `Authorization: Bearer <토큰>`과 `X-LibreOmi-Protocol: 1`을 붙인다. 토큰이 없거나 틀리면
  401, 지원하지 않는 버전이면 426이다. 서버가 Tailscale 사용자를 확인하고 목록에 없으면 403이다. 토큰은 TUI가 만들고 서버는 해시만 저장하며 비교는 상수 시간이다.
- 오류 본문은 `{"error": {"code": "<식별자>", "message": "<짧은 설명>"}}`다. 키, 전사 내용, 경로를 넣지
  않는다. 상태 코드의 재시도 여부는 [`processing-backends.md`](processing-backends.md) 계약 2와 같다.
  오류 코드가 `model_not_ready`나 `overloaded`이면 503이다. 아래 "공통 503 오류 코드" 표를 따른다.
- 시각은 유닉스 밀리초, 오디오는 16 kHz 모노다. `codec`은 `opus`(프레임 단위)나 `pcm16`이다.

| HTTP | `error.code` | 뜻 |
|------|--------------|----|
| 503 | `model_not_ready` | 요청을 처리할 수 있는 내부 모델·경로가 아직 준비되지 않았거나 설정되지 않았다 |
| 503 | `overloaded` | 서버의 파일 전사 대기열 또는 실시간 백로그가 설정된 상한에 도달했다 |

`X-LibreOmi-Protocol`은 계속 `1`이다. 이 문서의 `queue` 객체와 `503 overloaded`는 프로토콜 v1의 하위 호환 확장이다.

## `GET /v1/info`

연결 시험에 쓴다.

```json
{
  "name": "libreomi-server",
  "version": "0.1.0",
  "protocol": 1,
  "stt": {"model": "...", "ready": true},
  "llm": {"model": "...", "ready": true},
  "queue": {
    "queued": 2,
    "running": 1,
    "pending_audio_ms": 420000,
    "overloaded": false
  }
}
```

- 모델을 아직 고르지 않았으면 `model`이 `null`이다.
- `queue`는 파일 전사 대기열 상태를 알리는 **선택 객체**다(하위 호환 확장).
  - `queued`: `status == "queued"`인 대기 건수(정수, `>= 0`).
  - `running`: 실행 중인 파일 전사 건수(`0` 또는 `1`).
  - `pending_audio_ms`: `queued`와 `running` 녹음의 추정 오디오 길이 합(밀리초, 정수 `>= 0`). 길이를 읽을 수
    없는 작업은 0으로 더한다.
  - `overloaded`: 현재 대기열이 설정된 상한에 도달해 새 `PUT /v1/recordings/{id}`를 `503 overloaded`로
    거절할 상태인지 여부. 상한이 무제한(기본값)이면 항상 `false`다.
- 구 버전 서버는 `queue`를 보내지 않는다. 앱은 `Option`으로 읽고 없으면 과부하 정보를 모르는 구 버전 서버로
  취급한다. 구 버전 앱은 모르는 필드를 무시한다.

## 파일 전사

`PUT /v1/recordings/{id}?codec=opus&started_at=<ms>&language=<ko|en|빈 값>`

- 본문은 코어의 녹음 파일 형식 `[길이 u32 LE][프레임]…` 그대로다. `id`는 폰이 정한 UUID이고 같은
  녹음은 항상 같은 값이다. 본문은 2 GiB까지이고 넘으면 413이다.
- 폰은 `Expect: 100-continue`를 붙인다. 서버는 거절할 요청의 본문을 받지 않는다.
- 처음이면 저장하고 대기열에 넣어 202와 상태를 준다. 같은 `id`가 이미 있으면 본문을 무시하고 현재
  상태를 200으로 준다. 실패로 끝난 `id`는 새 본문으로 다시 넣는다. 올리다 끊긴 본문은 버린다.
- **과부하 거절(`503 overloaded`).** 과부하 상한(대기 건수 또는 대기 오디오 분, [`server.md`](server.md))이
  설정돼 있고 대기열이 상한에 도달했으면, 새 `id`(또는 실패로 끝난 `id`의 재업로드)를 본문을 받기 전에
  `503 Service Unavailable`과 `{"error": {"code": "overloaded", "message": "..."}}`로 거절한다.
  - **이미 수락된 `id`**(`queued`, `running`, `done`)는 과부하 중에도 거절하지 않고 본문을 무시한 뒤 현재
    상태를 `200 OK`로 돌려준다. `GET /v1/recordings/{id}`와 `DELETE /v1/recordings/{id}`도 과부하 중 항상
    처리한다.
  - **`Expect: 100-continue` 상호작용.** 서버는 인증·버전·쿼리 검사와 기존 `id` 확인 직후, 본문 수신
    전에 과부하 검사를 한다. 거절할 때 본문을 읽지 않으므로 `Expect: 100-continue`를 보낸 앱은 오디오를
    올리지 않고 즉시 2순위 서버나 Fallback으로 넘어간다. 구 버전 앱은 일반 `503` 재시도로 처리한다.
- **서버 내부 Fallback과의 우선순위.**
  - 내부 클라우드 전사 Fallback이 **켜져 있으면**: 서버가 1순위 경로의 미준비·실패를 내부 Fallback으로 직접
    처리한다. 단, 모든 내부 경로가 불가(미설정·미준비)하거나 전역 파일 전사 대기열 과부하 상한을 넘으면
    `503 overloaded`(전역 상한 초과)로 거절해 앱이 2순위 서버로 전환하게 한다.
  - 내부 클라우드 전사 Fallback이 **꺼져 있으면**: 과부하 상한 초과 시 즉시 `503 overloaded`로 거절한다.
    상한이 무제한(기본값)이면 기존처럼 모델이 준비되지 않아도 `202`로 받아 대기열에 둔다.

`GET /v1/recordings/{id}` → `{"id", "status": "queued"|"running"|"done"|"failed", "progress": 0..1,
"segments": [...], "error": {"code", "message", "retryable"}}`

- `segments`는 `done`일 때만 있고 각 조각은 `{"text", "speaker_id", "start_at", "end_at"}`이다.
- 폰은 2초에서 30초까지 늘리며 조회한다. 모르는 `id`는 404이고 폰은 다시 올린다.

`DELETE /v1/recordings/{id}` → 204. 결과와 오디오를 지운다. 실행 중이면 취소한다. 없어도 204다. 폰은
결과를 저장한 뒤 부른다. 말을 찾지 못한 녹음을 다시 시도할 때도 먼저 불러 새로 전사하게 한다.

서버는 전사가 끝나면 오디오를 바로 지운다(A-9). 결과는 폰이 지우거나 7일이 지나면 지운다. 대기열과
결과는 재시작해도 남고, 실행 중이던 작업은 처음부터 다시 한다.

## 실시간 전사

`GET /v1/stream` (WebSocket 업그레이드, 같은 인증 헤더)

| 방향 | 메시지 |
|------|--------|
| 폰 → 서버, 처음 한 번 | 텍스트 `{"type": "start", "codec", "language"}` |
| 폰 → 서버 | 바이너리 `[시작 시각 i64 LE][프레임]` |
| 폰 → 서버, 마지막 | 텍스트 `{"type": "finish"}` |
| 서버 → 폰 | `{"type": "ready"}` 모델이 준비됐다. 이 뒤에 오디오를 보낸다 |
| 서버 → 폰 | `{"type": "segment", "text", "speaker_id", "start_at", "end_at"}` |
| 서버 → 폰 | `{"type": "partial", "text"}` 선택 |
| 서버 → 폰 | `{"type": "error", "code", "message", "retryable"}` 뒤에 닫는다 |
| 서버 → 폰 | `{"type": "done"}` `finish` 뒤 남은 조각을 다 보냈다. 뒤에 닫는다 |

- 서버가 VAD로 발화를 자르고 발화가 끝날 때마다 조각을 보낸다. 조각의 시각은 폰이 준 시각에서 구한다.
  프레임 시각이 1초 넘게 건너뛰면 발화를 끊는다.
- 양쪽은 20초마다 ping을 보내고 60초 동안 아무것도 없으면 끊는다.
- 전사가 실시간보다 느려 60초 넘게 밀리면 서버가 `overloaded`(재시도 가능)로 닫는다.
- **서버 내부 클라우드 전사일 때.** 프로토콜 메시지는 그대로다.
  - **클라우드 전사가 1순위일 때**: 서버가 `libreomi_core::backend::SttBackend::open_live`로 업체에 직접
    스트리밍 중계한다. 업체의 `Ready`를 받으면 폰에 `ready`, `Segment`는 `segment`, `Partial`은 선택적으로
    `partial`, `finish` 뒤 `Finished`는 `done`으로 중계한다. 업체가 `AudioFormat::Pcm16`만 받으면(예: Gemini
    Live) 서버가 Opus를 디코드해 넘긴다. 시작 시 연결에 실패해도 내부 Fallback(예: 로컬 `llama-server`)이
    준비돼 있으면 발화 단위로 이어 받고, 모든 내부 경로가 불가하면 `model_not_ready` 또는
    `overloaded`(모두 `retryable: true`)로 닫는다.
  - **로컬 전사가 1순위이고 클라우드 전사가 Fallback일 때**: 평소에는 `earshot` VAD로 발화를 잘라 로컬
    `llama-server`로 보낸다. 로컬이 미준비·실패하거나 발화 백로그가 60초에 닿기 전에 클라우드
    `SttBackend::transcribe`를 발화 단위로 호출해 같은 `segment`로 돌려준다. 모든 내부 경로가 불가하거나
    백로그가 60초를 넘으면 `model_not_ready` 또는 `overloaded`(`retryable: true`)로 닫는다.
  - 업그레이드 시점에 사용 가능한 내부 STT 경로(1순위 또는 활성 Fallback)가 하나도 없으면 `503 model_not_ready`로
    거절한다.

## LLM

`POST /v1/chat/completions`는 OpenAI Chat Completions의 부분집합이다: `messages`, `max_tokens`,
`response_format`(`json_schema`, `json_object`), 응답의 `choices[0].message.content`와 `usage`.
`model`은 무시하고 서버가 고른 모델(내부 Fallback이 처리했으면 그 모델)을 쓴다. 스트리밍은 없다(`stream: true`는 400).
서버 내부의 모든 LLM 경로(로컬·ACP·설정된 클라우드 Fallback)가 불가하거나 준비되지 않았으면 `503 model_not_ready`다.

## 서버가 닿지 않을 때 폰의 동작 (Q-5, OD-3–OD-5)

- **실시간 전사**는 1순위 활성 서버에 고정한다. 끊기거나 `overloaded`·`model_not_ready`로 닫히면 오디오를
  로컬 녹음 파일로 쌓아 대기열의 우선순위·Fallback 경로로 처리한다.
- **파일 전사·요약·질문**은 `Settings.servers` 우선순위 → 사용자가 명시적으로 설정한 Fallback 백엔드 순으로
  전환한다. Fallback이 비어 있는 기본 상태에서는 다른 구성으로 자동 전환하지 않는다. 전환 조건과 `DELETE`
  대상 서버 규칙은 [`processing-backends.md`](processing-backends.md)를 따른다.
- 결과는 원래 대화에 합치고 다시 요약한다. 화면에 대기 중인 녹음 수와 진행률을 보여 준다.

## 로컬 전용 강제 확장 (`X-Weft-Local-Only: 1`, `DT-10`, `DT-12`)

- `GET /v1/info` 응답에 선택 객체 `egress`를 추가한다(프로토콜 v1 하위 호환 확장):
  ```json
  "egress": {
    "local_only_capable": true,
    "stt_uses_external": false,
    "llm_uses_external": false,
    "llm_uses_acp": false
  }
  ```
  - `local_only_capable`: 이 서버가 요청 단위 로컬 전용 헤더를 강제할 수 있음을 뜻한다(이 확장을 구현한 서버는 항상 `true`).
  - `stt_uses_external`, `llm_uses_external`, `llm_uses_acp`: 현재 서버 설정상 각 단계에 클라우드 또는 ACP 경로가 켜져 있는지(1순위 또는 Fallback 포함).
- **요청 헤더**: `X-Weft-Local-Only: 1` 또는 구 `X-LibreOmi-Local-Only: 1`.
  - 둘 중 하나라도 `1`(또는 `true`)이면 서버는 해당 요청(파일 전사 `PUT /v1/recordings/{id}`, 실시간 `GET /v1/stream`, LLM `POST /v1/chat/completions`)에서 **로컬 `llama-server` 경로만** 사용한다.
  - 클라우드 STT/LLM과 ACP(`claude`, `codex`, `antigravity`) 후보는 1순위든 Fallback이든 **절대 호출하지 않는다.**
  - 로컬 경로가 설정되지 않아 실행할 수 없으면 `403 {"error": {"code": "local_only_required", "message": "..."}}`, 로컬 모델이 설정돼 있으나 로딩 중이면 `503 model_not_ready`를 반환한다.
- **리브랜딩 헤더 듀얼 호환(`DT-03`)**: 서버는 `X-Weft-Protocol: 1` / `X-LibreOmi-Protocol: 1` 및 `X-Weft-Admin: 1` / `X-LibreOmi-Admin: 1`을 모두 수락한다. 클라이언트는 `name`이 `"weft-server"` 또는 `"libreomi-server"`이면 유효 서버로 인정한다.

## 수용 기준과 검증

| 기준 | 검증 |
|------|------|
| 인증, 버전, 크기 제한, 중복 올리기, 끊긴 올리기, 재시작 뒤 대기열, 취소 | 추론 대역을 쓴 `crates/server` 통합 테스트 |
| `/v1/info`의 `queue`, `503 overloaded`(`Expect: 100-continue`·기존 `id` 재조회 제외), 내부 Fallback 우선순위 | 추론·클라우드 대역을 쓴 `crates/server` 통합 테스트 |
| 구 버전 서버(`queue` 없음)·구 버전 앱 호환 | `backend/server.rs`와 `crates/server/tests/protocol.rs` 테스트 |
| 코어 클라이언트와 서버가 함께 동작한다 | 같은 테스트에서 코어의 클라이언트로 부른다 |
| 실제 모델 | Mac에서 픽스처 음성으로 확인 |

## 미결 사항

- Q-4: 집 밖에서 서버에 닿는 방법. 지금은 주소를 직접 넣는다.
- 예고([`../17-macos-desktop-plan.md`](../17-macos-desktop-plan.md) `DT-10`, `DT-12`): `PrivateOnly`(사설망·로컬 전용) 클라이언트 지원을 위한 `GET /v1/info`의 선택 `egress` 필드와 `X-LibreOmi-Local-Only: 1` 요청 헤더(`403 local_only_required` · 클라우드/ACP 차단) 하위 호환 확장은 `DT-10`에서 본문에 반영한다.
