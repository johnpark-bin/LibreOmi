# 스펙: 자체 서버와 관리 화면

`crates/server`가 만드는 실행 파일 `libreomi-server`의 계약이다. 폰과 주고받는 형식은
[`server-protocol.md`](server-protocol.md), 모델 선정과 파일 해시는
[`../13-model-selection.md`](../13-model-selection.md) §3과 §7.2, 사용법은
[`../manual/server.md`](../manual/server.md)에 있다.

## 범위

프로토콜 v1, 전사와 LLM 추론 프로세스 관리, 모델 내려받기, 토큰, 관리 화면(TUI·웹), 선택적 클라우드
전사(Gemini·Deepgram)·클라우드 LLM(OpenAI·Gemini·Anthropic·Custom)과 역할별 Fallback, 과부하 상한. 대상은
Apple Silicon Mac과 Linux(x86_64·aarch64, NVIDIA CUDA·Vulkan·CPU)다. TLS 종단(`tailscale serve`가 맡는다),
계정, 외부 접근 경로, Whisper 대안 모델은 넣지 않는다. 클라우드 Fallback은 기본 꺼짐이다.

## 구성

| 모듈 | 맡은 일 |
|------|---------|
| `api`, `live` | HTTP와 WebSocket |
| `queue` | 파일 전사 대기열. 작업마다 `<id>.json`과 `<id>.rec` |
| `vad` | 발화 분할 |
| `acp` | 요약을 맡기는 에이전트의 클라이언트 |
| `infer` | 추론 인터페이스 `Inference`와 `llama-server` 관리. 테스트는 이 인터페이스의 대역을 쓴다 |
| `models` | 파일 목록과 내려받기 |
| `config` | 설정(`config.json`), 토큰, 비밀 저장소(`secrets.json`) |
| `admin`, `tui` | 관리 소켓과 그 위의 화면 |
| `web` | 브라우저 관리 화면 |

## 동작 계약

### 실행과 관리

1. `libreomi-server serve`는 화면 없이 돈다. 명령 없이 부르면 관리 화면이 뜬다. 서비스가 떠 있으면 거기에
   붙고, 없으면 같은 프로세스에서 서버를 함께 띄운다. 이때 화면을 닫으면 서버도 끝나므로 먼저 묻는다.
2. 폴더 하나에 서비스 하나만 뜬다. `lock` 파일의 잠금으로 확인한다.
3. 화면은 언제나 폴더 안의 유닉스 소켓 `admin.sock`으로 상태를 읽고 명령을 보낸다. 요청과 응답은 JSON
   한 줄이다. 폴더(0700)와 소켓(0600)의 권한이 인증이며 네트워크에는 열지 않는다.
4. 설정은 `config.json`(0600) 하나다. 임시 파일에 쓴 뒤 바꿔치기한다. 읽을 수 없으면 덮어쓰지 않고
   시작을 거부한다. 설정 변경은 재시작 없이 적용된다.
5. 기본 폴더는 macOS에서 `~/Library/Application Support/libreomi-server`, Linux에서
   `$XDG_DATA_HOME/libreomi-server`(절대 경로일 때, 아니면 `~/.local/share/libreomi-server`)다.
   기본 주소는 `127.0.0.1:7443`이다. 다른 주소는 화면에서 바꾼다. 열지 못하면 3초마다 다시 시도하고
   화면에 이유를 보인다.

### 토큰

6. 토큰은 난수 244비트다. 만든 직후 한 번만 보여 주고 SHA-256만 저장한다. 난수라서 느린 해시를 쓰지
   않는다. 비교는 상수 시간이다.
7. 폐기하면 다음 요청부터 401이고, 열려 있던 실시간 연결은 20초 안에 닫힌다. 여는 주소를 바꿔도 같다.

### Tailscale 사용자

- `users`에 로그인이 있으면 `Tailscale-User-Login` 헤더가 그중 하나여야 한다. 대소문자는 가리지 않는다. 아니면
  토큰을 보기 전에 403(`forbidden_user`)이다. 토큰도 따로 맞아야 한다. 비어 있으면 헤더를 보지 않는다.
- 헤더는 `tailscale serve`가 붙이고 밖에서 온 같은 이름의 헤더는 지운다. 그래서 주소가 loopback일 때만 믿는다.
  관리 화면은 사용자와 loopback 밖의 주소를 함께 저장하지 않고, 설정 파일을 고쳐도 403이다. 이 컴퓨터의 다른
  프로그램은 헤더를 지어낼 수 있으므로 토큰을 없애지 않는다.
- 목록을 바꾸면 열려 있던 실시간 연결은 20초 안에 닫힌다.

근거: <https://tailscale.com/kb/1312/serve#identity-headers>

### 관리 화면

- 모양, 상태의 단계, 문구, 키는 [`14-server-ui-guide.md`](../14-server-ui-guide.md)가 기준이다.
- 맨 위의 상태 한 줄은 서버가 정한다(`admin.rs`의 `Health`). 주소를 열지 못함, 고른 모델의 문제, 준비하는 중, 고른 모델이
  없음, 토큰이 없음 순서로 처음 걸리는 것을 보인다. 전사와 요약 가운데 하나만 골라도 정상이다.

### 웹 관리 화면

- `/admin`은 `web`을 켠 때만 있고(기본 꺼짐, 404) `users`가 있어야 켤 수 있다. 사용자를 모두 지우면 함께 꺼진다.
- 위의 사용자 확인에 더해 `Host`가 `.ts.net`으로 끝나야 한다. DNS rebinding으로 loopback에 닿은 웹 페이지는 헤더를
  지어낼 수 있기 때문이다. 토큰은 받지 않는다.
- `POST /admin/api`는 관리 소켓과 같은 명령과 답을 JSON으로 주고받는다. `X-LibreOmi-Admin` 헤더가 없으면 403이다. 다른
  사이트의 페이지는 CORS 허락 없이 이 헤더를 붙이지 못한다.
- 주소, 사용자, `web`, 클라우드 API 키 입력·삭제는 원격에서 바꿀 수 없다(403). 원격에서 권한을 넓히거나
  스스로 막히지 않게 한다(OQ-1 기본값). 웹에는 공급자별 `configured: bool` 상태와 우선순위·Fallback·모델·과부하
  상한 설정만 둔다.
- 화면은 실행 파일에 든 HTML과 스크립트 하나씩이다. CSP로 밖의 자원과 끼워 넣기를 막고, 서버가 준 글은
  `textContent`로만 넣는다.
- 이 컴퓨터의 다른 프로그램은 헤더와 Host를 지어내 관리할 수 있다. 믿지 못하는 사용자와 함께 쓰는 컴퓨터에서는 켜지 않는다.

### 파일 전사

8. 하나씩, 올라온 순서로 전사한다. 모델이 준비되지 않아도 녹음을 받아 두고(202) 준비되면 시작한다.
9. 오디오는 디스크에 다 쓴 뒤에만 대기열에 넣는다. 본문이 60초 동안 멈추면 끊긴 것으로 본다.
10. 추론이 도중에 죽으면 다시 준비되기를 기다려 같은 발화를 세 번까지 시도한다. 그래도 안 되면
    `inference_failed`(재시도 가능)다. 읽을 수 있는 프레임이 하나도 없으면 `bad_recording`(재시도 불가)이다.
11. 결과를 저장한 뒤 오디오를 지운다. 실패로 끝나도 지운다. 끝난 작업은 7일 뒤 지운다.
12. 실행 중인 작업을 취소하면 결과는 바로 버리지만, 모델은 이미 넘긴 발화(30초 이하)를 마저 처리한다.

### 실시간 전사

13. 모델이 준비되지 않았으면 WebSocket 업그레이드를 503으로 거절한다.
14. 전사를 기다리는 발화의 길이 합이 60초를 넘으면 `overloaded`로 닫는다. 토큰을 폐기하거나 주소를
    바꾸면 `closed`, 60초 동안 받은 것이 없으면 `idle`로 닫는다. 셋 다 재시도 가능이다.
15. 풀 수 없는 Opus 프레임은 앞 프레임 길이만큼의 무음으로 채운다. `partial`은 보내지 않는다.

### 발화 분할

16. VAD는 `earshot` 크레이트다. 순수 Rust이고 가중치(19 KiB)가 들어 있어 ONNX Runtime과 모델 파일이
    필요 없다. 크레이트 문서의 AUROC가 0.93–0.94로 Silero v6(0.94–0.95)에 가깝고 WebRTC VAD(0.65–0.74)보다
    훨씬 높다.
17. 0.64초 쉬면 발화를 끝낸다. 20초가 넘은 발화는 0.1초 쉼에서도 끊고 30초에서는 무조건 끊는다. 전사
    모델의 입력이 35초까지이기 때문이다. 앞에 0.24초, 뒤에 0.16초의 여유를 붙인다.

### 추론

18. 전사와 LLM에 `llama-server`를 하나씩 자식 프로세스로 띄운다. `127.0.0.1`의 빈 포트에만 묶고 실행할
    때마다 새 키를 만들어 환경 변수로 넘긴다. 실행 파일은 고른 런타임(`config.runtime`), 받아 둔 b13678
    (카탈로그 순서: Linux에서는 CUDA 13.5, CUDA 12.8, Vulkan, CPU), `PATH`와 시스템 경로(`/opt/homebrew/bin`,
    `/usr/local/bin`, `/usr/bin`, `~/.local/bin`) 순서로 찾는다. 관리 화면에서 설치된 다른 런타임으로
    전환할 수 있고, Linux에서는 CUDA 등 동봉 공유 라이브러리를 찾을 수 있게 실행 파일의 폴더를
    `LD_LIBRARY_PATH` 앞에 붙인다.
19. 자식이 죽으면 1초에서 30초까지 늘리며 다시 띄운다. 60초 넘게 살아 있었으면 처음부터 센다.
20. 서버가 어떤 식으로 끝나든(SIGKILL 포함) 자식도 끝난다. 서버가 쥔 파이프가 닫히면 자식을 감싼 셸이
    자식에 SIGTERM을, 5초 뒤 SIGKILL을 보낸다.
21. LLM은 문맥 16,384토큰, 사고 과정 끔, 한 번에 요청 하나다. 폰의 요청에서는 `messages`, `max_tokens`,
    `response_format`만 넘긴다. 본문은 4 MiB까지다. 문맥을 넘으면 400 `context_too_long`이다.

### 요약 위임 (ACP)

22. LLM 자리에 로컬 모델 대신 이 컴퓨터의 Claude Code(`claude-haiku`, `claude-sonnet`), Codex(`codex`),
    Antigravity(`antigravity`)를 고를 수 있다. 서버가 Agent Client Protocol v1 클라이언트로서 어댑터
    (`claude-agent-acp`, `codex-acp`)나 `agy acp`를 요청마다 새로 띄우고, 답을 받거나 120초가 지나면 프로세스 묶음을 끝낸다. 한 번에 하나만 돈다. 로컬 LLM은 띄우지
    않는다.
23. **요약할 글이 업체로 나간다.** 관리 화면이 그렇게 알리고, 사용자가 고르기 전에는 켜지지 않는다.
24. 전사문은 믿을 수 없는 글이므로 에이전트의 도구를 끈다. 빈 폴더에서 돌리고, 파일·터미널 기능을 내주지
    않고, MCP 서버를 주지 않고, 허락 요청을 모두 거절한다. 그래도 도구를 부르면 바로 끝내고 실패로 처리한다.
    - Claude: 내장 도구 없음, 사용자·프로젝트 설정 읽지 않음, 세션을 디스크에 남기지 않음.
    - Codex: 전용 `CODEX_HOME`(`<서버 폴더>/codex`)을 써서 사용자의 설정과 MCP 서버가 섞이지 않는다. 로그인도
      따로 한다. 읽기 전용 모드이고 셸, 파일 읽기, 웹, 하위 에이전트를 끈다. 끌 수 없는 `apply_patch`는 읽기
      전용이라 허락을 물어야 하고 서버가 거절한다. 세션은 남기지 않는다.
    - Antigravity: 셸, 파일, 웹 주소, MCP를 거부 규칙으로 막는다. 웹 검색과 하위 에이전트는 막는 설정이 없어 위의
      "부르면 끝낸다"가 맡는다. 대화를 늘 디스크에 남기므로 데이터 폴더(`<서버 폴더>/antigravity`)를 요청마다 새로
      만들고 지운다. 사용자의 설정과 MCP 서버는 읽지 않고, 로그인은 키체인의 것을 쓴다.
25. ACP에는 출력 스키마가 없어 JSON 스키마를 시스템 지시에 적는다. 에이전트의 마지막 메시지만 답으로 쓴다.
    로그인이 풀렸거나 실패하면 503이고 이유를 관리 화면에 보인다. 에이전트가 준 오류 문장에는 전사 내용이
    섞일 수 있어 화면과 로그에 옮기지 않는다.

### 비밀 저장 (`secrets.json`)

- 클라우드 API 키는 `<서버 폴더>/secrets.json`(`0600`)에 따로 저장한다. 임시 파일에 `0600`으로 쓴 뒤 원자적으로
  바꿔치기하고, 읽을 수 없으면 덮어쓰지 않고 시작을 거부한다(`config.json`과 같은 안전 규칙).
- 내용은 공급자 키를 담은 평문 JSON 객체다(`gemini`, `deepgram`, `openai`, `anthropic`, `custom_llm`).
  빈 값으로 저장하면 해당 항목을 지운다. `gemini` 키는 Gemini 전사와 Gemini LLM이 함께 쓴다.
- `config.json`, `admin::Snapshot`, 로그, HTTP 응답·오류 문장에 키 원문을 절대 남기지 않는다. `Snapshot`에는
  공급자별 설정 여부(`configured: bool`)만 싣는다.
- API 키의 입력·교체·삭제는 TUI(로컬 유닉스 소켓 `admin.sock`)에서만 허용하고 `POST /admin/api`에서 키 변경
  명령이 오면 `403`으로 거절한다(OQ-1 기본값).

### 로컬·ACP·클라우드 우선순위와 Fallback

- **역할별 백엔드 구성 (`config.json`, 모두 `#[serde(default)]`).**
  - 기존 `stt_model`, `llm_model`은 그대로 유지한다(Fallback이 비어 있으면 기존 단일 로컬/ACP 동작과 같다).
  - **전사(STT)**: `local`(`TinyASR` 코어 공용 / `llama-server` / `whisper-cli` / `sherpa-onnx v2.0.4` CLI — 6대 군), `gemini`, `deepgram` 가운데 1순위(`stt_primary`, 기본 `local`)와
    선택적 Fallback 목록(`stt_fallbacks`, 기본 `[]`, 1순위·중복 제외)을 둔다. 클라우드 모델명이 비어 있으면
    `weft_core::backend` 기본 모델(`gemini-transcribe-1`/`gemini-transcribe-live-1`, `nova-3`)을 쓴다.
  - **요약(LLM)**: `local`(`llama-server`: `Gemma 4`·`Qwen3/3.5`·`Hy-MT3`), `acp`(`claude-haiku`, `claude-sonnet`, `codex`, `antigravity`),
    `openai`, `gemini`, `anthropic`, `custom`(직접 입력 OpenAI 호환 주소, OQ-6 기본값으로 포함) 가운데
    1순위(`llm_primary`, 기본 `local`)와 선택적 Fallback 목록(`llm_fallbacks`, 기본 `[]`, 1순위·중복 제외)을 둔다.
  - **모델 하위 옵션·공용 화자 구분(`UM-08`)**: `config.json`에 `#[serde(default)]`로 `model_options: OnDeviceModelOptions`, `diarization_enabled`(기본 `true`), `diarization_embedding_model`(`"campplus"`/`"titanet"`), `diarization_threshold`(`0.5`), `diarization_max_speakers`(`0`), `diarization_threads`(`0`)를 저장한다. `admin.rs`의 `SetModelOptions`/`SetDiarizationConfig`로 TUI·웹 양쪽에서 변경 가능하며, `ModelGroup`(`Stt`/`Llm`/`Diarization`/`Runtime`) 3그룹+필터 및 모델 카드 하위 설정으로 노출한다(API 키 `SetSecret`의 웹 `403` 경계 유지).
    클라우드 모델명이 비어 있으면 기본 모델(`gpt-6-luna`, `gemini-3.5-flash-lite`, `claude-haiku-5-5`)을 쓴다.
    `custom`은 `custom_llm_url`과 `custom_llm_model`이 필수이고 키는 선택이다.
- **클라우드 전송 고지.** 전사나 LLM의 1순위·Fallback에 클라우드 공급자가 들어 있으면 TUI와 웹 관리 화면에서
  오디오나 전사문이 외부 업체로 전송되고 비용이 발생할 수 있음을 알린다. 사용자가 직접 고르고 키를 넣기
  전에는 어떤 데이터도 외부로 나가지 않는다.
- **과부하 임계값 (OQ-2 기본값).** `config.json`에 선택 필드 `max_queued_jobs: Option<u32>`(최대 대기
  건수)와 `max_pending_audio_minutes: Option<u32>`(최대 대기·실행 오디오 분)를 둔다. 둘 다 기본값은
  `None`(무제한)이며 `0`도 무제한으로 본다. 값이 설정되면 `queued >= max_queued_jobs` 또는
  `pending_audio_ms >= max_pending_audio_minutes * 60_000`일 때 `/v1/info`의 `queue.overloaded`를 `true`로
  돌리고 새 `PUT /v1/recordings/{id}`를 `503 overloaded`로 거절한다. 내부 Fallback과의 우선순위는
  [`server-protocol.md`](server-protocol.md)를 따른다.

### 코어 백엔드 재사용과 `/v1/chat/completions` 어댑터

- `crates/server`는 이미 의존하는 `libreomi_core::backend::{gemini,deepgram,openai,anthropic}`를 직접
  재사용한다. 중복 HTTP 클라이언트를 만들지 않고 실패 분류·시간 제한·취소 규칙을 공유한다.
- **파일 전사.** 디스크 녹음 파일을 `RecordingFile`로 열어 `SttBackend::transcribe`에 넘긴다
  (`SttOptions { input, language, terms: vec![] }`; 프로토콜 v1은 아직 `terms`를 받지 않는다).
  `Retryable`·`NotConfigured`이면 다음 Fallback 후보를 시도하고, 모든 후보가 실패하면
  `JobError { code: "inference_failed", retryable: true }`다. `Permanent` 입력 오류는 즉시 중단하고
  `retryable: false`다. 완료·실패 뒤 오디오 삭제 규칙(계약 11)은 로컬과 같다.
- **실시간 전사.** 클라우드 1순위면 `SttBackend::open_live` 직접 중계, 로컬 1순위 + 클라우드 Fallback이면
  발화 단위 `SttBackend::transcribe`(메모리 PCM을 짧은 임시 `RecordingFile`로 넘긴 뒤 즉시 삭제)로 처리한다.
  세부 전환 계약은 [`server-protocol.md`](server-protocol.md)를 따른다.
- **`/v1/chat/completions` OpenAI JSON ↔ `LlmRequest` 어댑터.**
  - 요청: `messages`의 `role: "system"`은 `LlmRequest.system`에(여러 개면 줄바꿈으로 연결), `"user"`는
    `LlmMessage { from_user: true, text }`, `"assistant"`는 `LlmMessage { from_user: false, text }`로
    변환한다. 문자열이 아닌 `content`나 알 수 없는 `role`은 `400 bad_request`다. `max_tokens`가 없으면
    기본값 `4_096`을 쓴다. `response_format`이 `{"type": "json_schema", "json_schema": {"schema": S}}`이면
    `LlmRequest.json_schema = Some(S)`, `{"type": "json_object"}`이거나 없으면 `None`이다. 그 밖의
    `response_format`은 `400 bad_request`다. `stream: true`는 `400 no_streaming`, `model`은 무시한다.
  - 응답: `LlmReply`를 `{"object": "chat.completion", "model": <실제 모델>, "choices": [{"index": 0, "message": {"role": "assistant", "content": reply.text}, "finish_reason": "stop"}], "usage": {"prompt_tokens": input_tokens, "completion_tokens": output_tokens, "total_tokens": input_tokens + output_tokens}}`로 돌려준다.
  - 오류: `Retryable`·`NotConfigured`이면 다음 LLM Fallback 후보를 시도하고, 모두 실패하면
    `503 model_not_ready`다. `Permanent` 문맥 초과는 `400 context_too_long`, 그 밖의 거부된 요청은
    `400 bad_request`다. 응답과 로그에는 키·전사 내용·오류 본문 원문을 남기지 않는다.

### 모델 내려받기

26. 한 번에 하나씩 받는다. `.part`에 받고 크기와 SHA-256이 맞을 때만 제 이름으로 바꾼다. 해시가 다르면
    지운다. 제 이름이 아닌 파일은 쓰지 않는다.
27. 받기 전에 남은 크기와 2 GiB의 여유가 디스크에 있는지 본다. 취소하거나 끊기면 `.part`를 남기고 이어
    받는다. 진전이 없는 실패가 다섯 번 이어지면 멈춘다.
28. 처음 받은 모델은 바로 고른다. 이미 고른 모델이 있으면 바꾸지 않는다.

### 로그

29. `key=value` 한 줄이다. 서비스 모드에서는 stderr에 쓰고, 최근 200줄을 화면에서 본다. 전사 내용, 토큰,
    키, 토큰 이름을 남기지 않는다. `llama-server`의 출력은 모델을 올리는 동안의 오류 줄만 쓴다.

## 수용 기준과 검증

| 기준 | 검증 |
|------|------|
| 에이전트의 답, 거절, 로그인 필요, 시간 초과, 종료 | `acp`의 단위 테스트(ACP를 말하는 셸 대역) |
| `server-protocol.md`의 수용 기준 | `crates/server/tests/protocol.rs`. 추론 대역과, 프로토콜을 직접 말하는 클라이언트 |
| 자식 프로세스의 키, 재시작, 종료 | `infer`의 단위 테스트(가짜 `llama-server`, `python3` 필요), 실제 `llama-server`로 수동 확인 |
| 이어받기, 해시 불일치, 취소, 공간 부족 | `models`의 단위 테스트 |
| 토큰 해시, 파일 권한, `secrets.json`(0600)·`Snapshot`/로그 무노출·원격 키 변경 403 | `config`, `admin`, `web`의 단위 테스트 |
| 로컬↔클라우드 STT/LLM Fallback, `overloaded` 임계값, OpenAI JSON ↔ `LlmRequest` 어댑터 | 대역 추론·대역 클라우드 HTTP 서버를 쓰는 `crates/server` 통합 테스트 |
| 화면의 표시와 키 | `tui`의 `TestBackend` 테스트(60×16, 80×24, 120×40), 빈 폴더에서 실제로 띄워 확인 |
| 상태 한 줄의 순서, 웹의 아이콘 | `admin`과 `web`의 단위 테스트 |
| 웹의 모양과 동작 | `scripts/admin_preview.py`로 네 상태를 띄워 360px과 1280px에서 확인 |

실행: `./build.sh test --target server`

수동 확인 (2026-12-24, M4 Pro, 빈 폴더에서 시작):

- 화면에서 런타임 b13678을 받아 해시 확인과 압축 풀기까지 마쳤다. 토큰을 만들고 주소를 바꿨다.
- 로컬에 있던 1.8B GGUF를 LLM 자리에 두고 화면에서 골라 `/v1/chat/completions`의 답을 받았다.
- 자식을 `kill -9`하면 그동안 503이고 약 2초 뒤 다시 준비됐다. 서버를 `kill -9`하면 자식도 사라졌고, 다시
  띄우면 대기 중이던 작업이 남아 있었다. 붙어 있던 화면은 끊김을 알리고 스스로 다시 붙었다.

수동 확인 (2026-12-30, Linux x86_64, NVIDIA GeForce RTX 2060 Max-Q, 드라이버 620.85.02 / CUDA 13.5):

- `libreomi-server serve --dir <임시 폴더>`에서 `admin.sock`으로 `llama.cpp-b13678-cuda-13.5`를 내려받아
  두 아카이브(`llama` + `cudart`)의 해시 검증과 압축 풀기까지 마쳤다.
- 동봉 라이브러리 폴더를 `LD_LIBRARY_PATH`에 넣어 `llama-server --list-devices`로
  `CUDA0: NVIDIA GeForce RTX 2060 with Max-Q Design` 인식을 확인했다.

ACP 확인 (2026-12-24, `claude-agent-acp` 0.119.2, `codex-acp` 2.17.0, Claude Code 2.1.354, Codex 0.177.4,
Antigravity CLI 1.6.3):

- 어댑터를 가짜 업체 주소에 붙여 실제로 나가는 요청을 봤다. Claude는 도구가 0개였다. Codex는 `apply_patch`, MCP
  자료 조회(서버 없음), 시계만 남았다. Codex는 도구를 최상위 `tools`가 아니라 `additional_tools`에 싣는다. 판을
  올리면 여기를 다시 본다.
- Antigravity에 도구를 모두 써 보라고 시켰다. 파일 읽기와 쓰기, 셸은 거부됐고 웹 검색과 하위 에이전트는 실행됐다.
  그래서 도구 호출이 보이면 끝내도록 했다.
- Claude Haiku와 Antigravity로 실제 요약을 마쳤고 프로세스와 세션 기록이 남지 않았다. Codex는 전용 로그인이 필요해 실제
  요약은 확인하지 않았다.

## 미결 사항

- 실제 모델의 전사 정확도, 속도, 두 모델을 함께 올렸을 때의 메모리는
  [`../13-model-selection.md`](../13-model-selection.md) §8로 잰다.
- VAD 임계값은 합성음과 macOS의 `say` 음성으로만 확인했다. Omi 녹음으로 맞춰야 한다.
- 대안 전사 모델 Whisper는 `llama-server`로 돌지 않아 목록에 없다. 기본 모델이 합격선에 못 미치면
  whisper.cpp 서버를 추가한다.
- `DT-10`/`DT-12`: `GET /v1/info`의 `egress` 상태 노출과 `X-Weft-Local-Only: 1`(구 `X-LibreOmi-Local-Only: 1`) 요청 시 클라우드·ACP 호출 차단(`403 local_only_required` 또는 `503 model_not_ready`), TUI·웹 `경로` 탭 외부 전송/로컬 전용 지원 상태 표시는 [`server-protocol.md`](server-protocol.md) 계약을 따른다.
