# 스펙: 자체 서버 프로토콜 v1

폰(코어의 서버 클라이언트)과 `libreomi-server` 사이의 계약이다. 이 문서만으로 양쪽을 따로 만들 수
있어야 한다. 서버는 폰에서 돌리기 어려운 모델을 대신 돌리는 장비다. 현재 구현은 업체의 API 키를 맡거나
클라우드 API를 중계하지 않고, 사용자가 고르면 요약을 설치된 에이전트에 맡긴다([`server.md`](server.md)).
사용자가 명시적으로 설정하는 서버 측 클라우드 전사·LLM과 Fallback 확장은
[`../16-operations-ux-plan.md`](../16-operations-ux-plan.md) OP-30에서 개정 예정이다.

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
  모델이 아직 준비되지 않았으면 503이다.
- 시각은 유닉스 밀리초, 오디오는 16 kHz 모노다. `codec`은 `opus`(프레임 단위)나 `pcm16`이다.

## `GET /v1/info`

연결 시험에 쓴다. `{"name", "version", "protocol": 1, "stt": {"model", "ready"}, "llm": {"model", "ready"}}`.
모델을 아직 고르지 않았으면 `model`이 `null`이다.

## 파일 전사

`PUT /v1/recordings/{id}?codec=opus&started_at=<ms>&language=<ko|en|빈 값>`

- 본문은 코어의 녹음 파일 형식 `[길이 u32 LE][프레임]…` 그대로다. `id`는 폰이 정한 UUID이고 같은
  녹음은 항상 같은 값이다. 본문은 2 GiB까지이고 넘으면 413이다.
- 폰은 `Expect: 100-continue`를 붙인다. 서버는 거절할 요청의 본문을 받지 않는다.
- 처음이면 저장하고 대기열에 넣어 202와 상태를 준다. 같은 `id`가 이미 있으면 본문을 무시하고 현재
  상태를 200으로 준다. 실패로 끝난 `id`는 새 본문으로 다시 넣는다. 올리다 끊긴 본문은 버린다.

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

## LLM

`POST /v1/chat/completions`는 OpenAI Chat Completions의 부분집합이다: `messages`, `max_tokens`,
`response_format`(`json_schema`, `json_object`), 응답의 `choices[0].message.content`와 `usage`.
`model`은 무시하고 서버가 고른 모델을 쓴다. 스트리밍은 없다(`stream: true`는 400).

## 서버가 닿지 않을 때 폰의 동작 (Q-5)

- 녹음은 계속한다. 오디오를 녹음 파일로 쌓고 닿으면 올린다. 현재 구현은 다른 구성으로 바꾸지 않는다
  (다중 서버 우선순위·대기열 Fallback과 과부하 응답 확장은 [`../16-operations-ux-plan.md`](../16-operations-ux-plan.md) OP-30에서 개정 예정).
- 결과는 원래 대화에 합치고 다시 요약한다. 화면에 대기 중인 녹음 수를 보여 준다.

## 수용 기준과 검증

| 기준 | 검증 |
|------|------|
| 인증, 버전, 크기 제한, 중복 올리기, 끊긴 올리기, 재시작 뒤 대기열, 취소 | 추론 대역을 쓴 `crates/server` 통합 테스트 |
| 코어 클라이언트와 서버가 함께 동작한다 | 같은 테스트에서 코어의 클라이언트로 부른다 |
| 실제 모델 | Mac에서 픽스처 음성으로 확인 |

## 미결 사항

- Q-4: 집 밖에서 서버에 닿는 방법. 지금은 주소를 직접 넣는다.
