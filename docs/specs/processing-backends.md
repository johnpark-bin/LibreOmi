# 스펙: 처리 백엔드

계약의 코드는 `crates/core/src/backend/mod.rs`다. 모델과 업체의 선정 근거는
[`../13-model-selection.md`](../13-model-selection.md)에 있다.

## 범위

전사(실시간, 파일)와 LLM을 온디바이스, 클라우드, 자체 서버 중에서 단계마다 고른다. 온디바이스 추론은
**이원화 선택 운영**이다: 초경량·실시간 `Telegram TinyASR`은 순수 Rust로 코어(`crates/core`)에 내장하고,
고정확도 `Cohere Transcribe 2 Nano`(및 다국어 고속 대안 `SenseVoice Small`, 기존 호환 `Nemotron 3.5`)와 온디바이스 LLM(`LiteRT-LM`)·macOS 로컬 런타임(`llama-server b13678`, `whisper-cli`)은 플랫폼이
구현한다([`../13-model-selection.md`](../13-model-selection.md) §1·§9, [`../16-operations-ux-plan.md`](../16-operations-ux-plan.md) OD-10–OD-12, [`../23-ondevice-model-switching-plan.md`](../23-ondevice-model-switching-plan.md)).

| 구성 | 실시간 전사 | 파일 전사 | LLM |
|------|-------------|-----------|-----|
| 온디바이스 | 코어 내장 `Telegram TinyASR` (스트리밍+2-pass) 또는 플랫폼 런타임 — Android `sherpa-onnx 2.0.4` (`Cohere Nano`·`SenseVoice`·`Qwen3-ASR 0.6B`·`Whisper small/turbo` VAD 발화 단위 / `Nemotron 160–1120ms` 스트리밍), macOS `llama-server b13678` (`Cohere Transcribe 2 2B Q8`·`Qwen3-ASR 1.7B Q8`)·`whisper-cli` (`Whisper small/large-v3-turbo Q8`)·`sherpa-onnx v2.0.4` CLI (`SenseVoice`·`Cohere Nano`·`Qwen3-ASR 0.6B`·`Nemotron`), 자체 서버 `TinyASR`·`llama-server`·`whisper-cli`·`sherpa-onnx v2.0.4` CLI | 코어 내장 `TinyASR` (`Transcription` 2-pass) 또는 플랫폼 런타임(Android `sherpa-onnx 2.0.4`, macOS·Server `llama-server`/`whisper-cli`/`sherpa-onnx v2.0.4` CLI) | Android `LiteRT-LM`(`Gemma 4 E2B/E4B`) + 심볼 격리 `libweft_llama` (`Gemma 4 E2B GGUF`·`Qwen3.5 2B/4B`·`Hy-MT3 1.8B`, `weft_llama_*` 3심볼만 노출), macOS·Server `llama-server b13678`(`Gemma 4 12B/26B-A4B`·`Qwen3 4B/8B/14B`·`Qwen3.5 4B/9B`·`Hy-MT3 1.8B`) |
| 클라우드 | Gemini Transcribe Live, Deepgram | Gemini Transcribe, Deepgram | Gemini(OpenAI 호환), OpenAI, Claude, 직접 입력한 OpenAI 호환 주소 |
| 자체 서버 | `/v1/stream` | `/v1/recordings` | `/v1/chat/completions` (OpenAI 호환). 서버가 로컬 모델, 에이전트(ACP), 설정된 클라우드로 처리한다 |

**권장 구성은 로컬 전사와 업체 요약이다.** 전사는 폰이나 Mac에서 하고 요약은 OpenAI, Google, Claude에 맡긴다. 로컬
LLM은 자원이 많이 들어 선택지로만 둔다. 기본값은 온디바이스 전사와 클라우드 LLM이고, 키를 넣기 전까지 요약은
보류되며 녹음과 전사는 그대로 된다.

## 동작 계약

1. **전송 조건.** 고른 구성의 키, 주소, 모델이 없으면 `NotConfigured`를 돌려주고 그 대상에는 어떤 요청도 보내지
   않는다. 클라우드 업체의 모델이 비어 있으면 기본 모델을 쓴다. 기본값(Fallback 목록이 비어 있는 상태)에서는 다른
   구성으로 자동 전환하지 않는다. 사용자가 명시적으로 다중 자체 서버 프로파일이나 단계별 Fallback을 설정한 경우에만
   아래 "다중 자체 서버와 Fallback" 계약에 따라 순차 전환한다.
2. **실패 분류.** 연결 실패, 시간 초과, 408, 429, 5xx는 `Retryable`, 그 밖의 4xx와 형식 오류는
   `Permanent`다. 2xx인데 JSON이 아니면 중간의 프록시나 로그인 화면일 수 있어 `Retryable`이다.
   메시지에는 상태 코드와 업체가 준 짧은 이유(200자)만 넣고 키와 전사 내용을 넣지 않는다.
3. **시간 제한.** 모든 요청에 연결 10초, 무응답 제한을 둔다. LLM은 2분, 파일 전사는 업로드를 포함해
   오디오 길이에 비례한 상한을 둔다. 기다리는 동안 1초 안에 취소에 응답한다.
4. **실시간.** `feed`는 네트워크를 기다리지 않는다. 연결이 끊기면 `Interrupted`를 한 번 보내고 1초에서
   30초까지 늘리며 다시 잇고, 이으면 `Ready`를 보낸다. 끊긴 동안 들어온 오디오는 버린다. 보관은 엔진이
   한다. 업체의 세션 시간 제한으로 다시 잇는 것은 끊김으로 알리지 않고 오디오도 잃지 않는다.
   인증 실패처럼 다시 해도 안 되는 오류는 `Failed`다. 첫 연결에 실패해도 `Interrupted`를 보내고 계속
   시도한다. 15초(자체 서버는 60초) 동안 ping의 답도 없으면 끊긴 것으로 본다. `finish` 뒤 8초 안에
   남은 조각을 다 받지 못하면 `Failed(Retryable)`이고, 끊긴 상태에서 `finish`하면 바로 `Finished`다.
5. **시각.** 조각의 `start_at`과 `end_at`은 유닉스 밀리초이고 반드시 있다. 상대 초 `start`와 `end`는
   엔진이 대화 시작을 기준으로 채운다.
6. **조각.** 화자가 바뀔 때마다 나눈다. 업체가 구두점을 주면 쓴다. 화자를 모르면 0이다.
7. **파일 전사.** 일부라도 실패하면 전체가 실패다. 말이 없으면 빈 목록이다. 녹음 전체를 메모리에
   올리지 않는다. Gemini는 55분을 넘는 녹음을 조용한 곳에서 나눠 보낸다. 더 긴 요청에 권장되는
   백그라운드 실행은 전사문을 Google에 저장해야 하기 때문이다. 화자는 15분 이하 녹음에만 붙는다.
8. **사용량.** 클라우드만 센다. 사고 토큰은 출력에 넣는다. 단가를 모르는 모델이 있으면 비용은 "모름"이다.
9. **요약.** 결과는 제목, 요약, 메모리, 태스크, 주제, 토막 판정이다. 전사문의 언어로 쓰게 한다. JSON 스키마를 요청하고,
   서버가 거부하면 스키마 없이 한 번 더 보낸다. 응답에서 첫 JSON 객체를 찾아 읽고, 형식이 어긋난
   항목만 버린다. JSON을 전혀 읽을 수 없으면 `Retryable`이다. 스키마 없이 다시 보내는 일은 상태 코드를
   아는 백엔드가 하고, 나머지는 `insights`가 한다.
   - 전사문은 사용자 메시지에만 넣고, 그 안의 지시를 따르지 말라고 시스템 지시에 적는다.
   - 기한은 대화가 있었던 시각과 기기 시간대를 기준으로 푼다. 시간대가 없거나 `Z`면 현지 시각,
     `+09:00` 같은 표기가 있으면 그대로, 날짜만 있으면 09:00이다. 읽을 수 없으면 기한 없음이다.
   - 작은 모델은 요일을 셈하다 틀리므로 이번 주부터 다다음 주까지의 달력을 시스템 지시에 넣는다. 전사문이
     주로 한국어면 한국어로 쓰라고 정해 준다. 화자 번호는 화면과 같이 1부터 센다.
   - 제목이 비어 있으면 비운 채로 돌려준다.
   - 주제는 대화마다 1–3개를 요청한다. 세 구성이 같은 프롬프트, 스키마, 해석을 쓴다. 최근 대화 200건에서
     자주 쓴 주제를 50개, 400자, 입력 한도의 1/10 안에서 사용자 메시지의 첫 줄에 JSON 배열로 넣고, 같은
     뜻이면 그대로 쓰게 한다. 전사에서 나온 말이라 시스템 지시에는 넣지 않는다.
   - 띄어쓰기, 기호, 대소문자만 다른 주제는 이미 쓴 표기로 맞춘다. 30자를 넘거나 글자가 없는 것은 버린다.
     주제가 없거나 형식이 틀려도 요약은 성공이다.
   - 토막은 맞장구, 추임새, 인사, 잡음뿐인 대화다. 같은 요청의 `fragment`로 판정을 받으므로 호출은 늘지 않는다.
     글자와 숫자가 100자 이하이고 처음부터 끝까지 5분 이하이며 메모리와 태스크가 나오지 않았을 때만 믿는다.
     기준은 코드가 정하므로 모델이 긴 대화를 토막이라고 해도 무시한다. 판정이 없거나 불리언이 아니면 토막이
     아니다. 노트에서 다루는 법은 [`markdown-vault.md`](markdown-vault.md) "토막 대화"에 있다.
10. **긴 전사문.** 백엔드의 입력 한도를 넘으면 조각 경계에서 나눠 따로 요약한 뒤 합친다. 제목과 요약은
    LLM이 합치고, 메모리와 태스크는 같은 것만 빼고 이어 붙인다. 주제는 여러 조각에
    나온 것부터 세 개를 고른다. 토큰은 실패한 때도 쓴 만큼 돌려준다.
11. **질문.** 최신 메모리 20개와 최근 대화 5건(시각, 제목, 요약)을 JSON으로 질문과 함께 사용자
    메시지에 넣는다. 시스템 지시에는 넣지 않는다. 한도를 넘으면 대화, 메모리 순으로 오래된 것부터 뺀다.
12. **이름과 용어.** 설정 `terms`에 사용자가 적은 순서대로 둔다. 저장할 때 제어 문자를 빈칸으로 바꾸고 빈칸을
    줄이며, 비었거나 50자를 넘거나 대소문자만 다른 것은 버리고 100개까지 남긴다. 목록이 비어 있으면 모든 요청이
    목록이 없던 때와 바이트까지 같다.
    - 요약은 사용자 메시지의 첫 줄에, 질문은 기록과 같은 JSON의 `terms`에 넣는다. 시스템 지시에는 목록이 무엇인지만
      적고 내용은 넣지 않는다. 입력 한도의 1/10을 넘으면 뒤에 적은 것부터 뺀다. 나눠 요약한 것을 합치는 요청에는
      넣지 않는다. 세 구성이 같다. 자체 서버도 같은 메시지를 받으므로 프로토콜은 그대로다.
    - 전사는 공식 문서로 지원을 확인한 모델에만 넘긴다. 다른 모델 이름을 넣었으면 넘기지 않는다.

    | 전사 | 인자 | 한도 |
    |------|------|------|
    | Deepgram `nova-3`, `nova-3-*` (실시간, 파일) | 용어마다 `keyterm` 하나, 퍼센트 인코딩 | 합쳐 500토큰. 넘으면 요청이 거절되므로 앞에서부터 500바이트까지만 보낸다(한글 160자쯤) |
    | `gemini-transcribe-1` (파일) | `transcription_config.custom_vocabulary` | 1,000개 |
    | `gemini-transcribe-live-1` (실시간) | `inputAudioTranscription.customVocabulary` | 1,000개 |
    | 온디바이스 (`Telegram TinyASR`) | `ContextGraph` (`set_context_phrases`, Aho-Corasick context biasing; 기본 점수 `DEFAULT_CONTEXT_SCORE = 1.3`) | 한국어 팩(`ko.tzf`)은 한글 발음 표기 용어에 효과적이며, 영문 토큰이 없어 영문 단독 표기는 음차됨 |
    | 온디바이스 (`sherpa-onnx`: `Cohere Nano`·`Nemotron`), 자체 서버 | 없음 | — |

    - Deepgram은 요청의 인자를 사용 기록에 남긴다. 용어를 보낼 때는 `redact_usage=true`를 함께 보내 가린다.
13. 대화에는 실제로 처리한 구성을 남긴다. 구성을 바꿔도 대기 중인 작업은 남고, 새 구성으로 처리한다.
14. 조용히 끊긴 연결은 알아채기까지 시간이 걸린다(15초, 자체 서버 60초). 엔진은 아직 조각으로 돌아오지
    않은 최근 60초의 오디오를 들고 있다가 원격 전사가 끊기면 다시 보내거나 녹음 파일에 넣는다.

## 다중 자체 서버와 Fallback

앱(`crates/core`)이 자체 서버 여러 대와 단계별 예비 처리 경로(Fallback)를 쓰는 계약이다. 서버 쪽의
과부하 응답과 내부 Fallback은 [`server-protocol.md`](server-protocol.md)와 [`server.md`](server.md)에 있다.

### 1. 서버 프로파일과 토큰 저장

- `Settings.servers: Vec<ServerProfile>`에 자체 서버를 우선순위 순(인덱스 `0`이 1순위)으로 저장한다.
- `ServerProfile`의 필드는 `{ id: String, name: String, url: String, enabled: bool }`이다.
  - `id`: 프로파일 고유 식별자. ASCII 영숫자와 하이픈만 쓴다(새로 추가할 때는 UUID 등 고유값).
  - `name`: 사용자에게 보여 줄 이름. 비어 있으면 UI가 `url`의 호스트를 대신 보인다.
  - `url`: `http(s)://호스트[:포트]`. 저장 시 앞뒤 공백과 끝 슬래시를 뗀다.
  - `enabled`: `false`이거나 `url`이 비어 있는 프로파일은 모든 후보 목록에서 건너뛴다.
- **토큰 키.** 각 서버의 토큰은 플랫폼 `SecretStore`에 `server_token:<id>` 키로 저장한다.
  - 서버 프로파일을 삭제하면 해당 `server_token:<id>`도 함께 지운다.
  - FFI는 `has_server_token(id)`, `set_server_token(id, value)`, `test_server_profile(id)`를 노출한다.
    `test_server_profile(id)`는 지정한 서버 1대만 시험하고 Fallback하지 않으며, 응답에 선택 필드 `queue`가
    있으면 함께 돌려준다.
- **구 설정 무손실 자동 이행.**
  - `Settings`를 읽을 때 `servers`가 비어 있고 구 `server_url`(trim 후 비어 있지 않음)이 있으면,
    `ServerProfile { id: "default", name: "", url: server_url, enabled: true }` 한 건을 만들어 `servers`에
    넣는다. 고정 ID `"default"`를 써서 저장 전 반복 로드해도 같은 프로파일로 수렴하게 한다.
  - 구 `SecretKey::ServerToken`(`"server_token"`)에 값이 있고 `"server_token:default"`가 비어 있으면,
    이행 시 `"server_token:default"`로 복사한다. 복사가 성공하기 전에는 기존 `"server_token"`을 지우지 않는다.
  - 저장할 때 `server_url`은 하위 호환을 위해 첫 번째 활성 프로파일의 `url`(활성 프로파일이 없으면 첫 번째
    프로파일의 `url`, `servers`가 비어 있으면 `""`)로 맞춘다. 사용자가 모든 서버를 지워 저장하면
    `servers`와 `server_url`이 모두 비므로 다음 로드에서 되살아나지 않는다.

### 2. 단계별 Fallback 설정과 후보 체인

- `Settings`에 `stt_fallbacks: Vec<Backend>`와 `llm_fallbacks: Vec<Backend>`를 둔다. 기본값은 둘 다 빈 목록
  (`[]`, 자동 전환 없음)이다.
- 저장할 때 각 목록에서 1순위(`stt` / `llm`)와 같은 항목과 중복 항목을 제거하고 사용자가 정한 순서를 유지한다.
- 실행 후보 체인은 `[1순위, ...fallbacks]` 순서로 만들고, `Backend::Server`가 나타나면 그 자리에
  활성(`enabled && !url.is_empty()`) `ServerProfile`들을 `servers` 순서대로 펼친다.
  - 예: `stt = Server`, `servers = [Mac mini, Linux]`, `stt_fallbacks = [Cloud]`이면 후보는
    `[Server(Mac mini), Server(Linux), Cloud]`다.
  - `Backend::Cloud`와 `Backend::OnDevice`는 각각 현재 설정된 클라우드 업체·온디바이스 모델을 쓴다.
- **클라우드 Fallback 안내 (OQ-3 기본값).** UI에서 `stt_fallbacks` 또는 `llm_fallbacks`에 `Backend::Cloud`를
  추가할 때 "앞선 경로가 실패·과부하이면 외부 업체로 전송되고 비용이 발생할 수 있음" 안내를 보인다.
  추가를 막지는 않으며, 포함돼 있으면 클라우드 설정 영역과 개인정보 경고(`gaps()`)에 반영한다.

### 3. 적용 범위와 실시간 고정 (OD-4)

- **실시간 전사(`open_live`).** `servers`의 1순위 활성 서버 1대에 **고정**한다. 연결 실패, 끊김,
  `overloaded`, `model_not_ready`가 와도 실시간 도중 2순위 서버나 Fallback 백엔드로 전환하지 않는다.
  기존 엔진 계약(계약 4, 14)대로 로컬 녹음 파일에 스풀링하고 `transcribe` 대기열에 넣어 아래 전환 규칙으로
  처리한다.
  - 활성 서버가 한 대도 없고 `stt_fallbacks`도 비어 있으면 `NotConfigured`다. `stt_fallbacks`가 있으면
    실시간 연결은 열지 않고 녹음 파일 스풀링 → 대기열 Fallback으로 처리한다(1순위 구성을 무시하고 실시간으로
    클라우드에 바로 보내지 않는다).
- **파일 전사(`transcribe`), 요약(`summarize`), 질문(`ask`).** 위 후보 체인을 순서대로 시도한다.

### 4. 전환 조건과 오류 우선순위 (OA-9)

| 결과 | 동작 | 이유 |
|------|------|------|
| `BackendError::Retryable(_)` (연결 실패, 시간 초과, 408, 429, 5xx, `503 overloaded`, `503 model_not_ready`, 2xx 비-JSON, `inference_failed`) | 다음 후보로 전환 | 일시 장애·과부하·미준비일 수 있다 |
| `BackendError::NotConfigured(_)` (키·토큰·주소·모델 없음) | 다음 후보로 전환 | 그 후보만 아직 준비되지 않았을 수 있다 |
| `BackendError::Cancelled` | 즉시 중단 | 작업이나 앱이 취소됐다 |
| 영구 입력 오류 (`bad_recording`, `bad_codec`, `bad_started_at`, `bad_language`, `bad_id`, `too_large`/413, `unknown codec`, `recording name is not an id`, 로컬 파일 오류) | 즉시 중단 | 다른 후보에 보내도 똑같이 실패한다 |
| `Permanent("no speech was recognized")` (SD 카드 무음 확정) | 즉시 중단 | 정상 응답으로 말 없음을 확정한 결과다 |
| `Permanent` TLS 인증서 검증 실패·`WEFT_CA_BUNDLE` 오류 (`is_tls_permanent_error`) | 다음 후보로 전환 (단일 후보 재시도 없음) | 특정 HTTPS/프록시 경로만 실패할 수 있어 명시 Fallback(`OnDevice`·다른 `Server`) 전환을 허용하고 오디오 거부(`rejected_by_model`)와 분리한다 |
| 그 밖의 `BackendError::Permanent(_)` (예: 후보의 401/403/426 인증·호환 실패) | 즉시 중단 | 잘못된 키·토큰을 숨기고 의도치 않은 클라우드 비용을 내지 않는다 |

- 모든 후보가 실패하면 `Retryable` > `NotConfigured` > `BlockedByPolicy` / `Permanent(TLS)` > `Permanent` 우선순위로 대표 오류를 골라 대기열
  재시도(지수 백오프)에 넘긴다. 예를 들어 1순위 서버가 `503 overloaded`(`Retryable`)이고 클라우드 Fallback이
  키 없음(`NotConfigured`)이면 `Retryable`을 돌려줘야 대기열이 1순위 서버를 계속 다시 시도한다.
- 오류 문구에는 실패한 단계/서버 이름과 짧은 이유(200자 이하)만 넣고 토큰, 키, 전사 내용, 로컬 경로는 넣지 않는다.

### 5. 결과 기록, 사용량, `DELETE` 정리

- **처리 구성 기록.** `Conversation.stt_backend`와 `Conversation.llm_backend`에는 1순위 설정이 아니라
  **실제로 성공한 후보의 `Backend`**(`OnDevice`/`Cloud`/`Server`)를 기록한다.
- **사용량.** `Usage`는 실제 처리한 백엔드가 `Backend::Cloud`일 때만 전사 초·LLM 토큰을 더한다. 앞선 실패
  후보에서는 더하지 않는다(단, 계약 10의 나눠 요약하는 도중 실패한 클라우드 요청에서 이미 돌려받은 토큰은
  기존처럼 더한다).
- **`DELETE /v1/recordings/{id}`.** 파일 전사가 성공한 뒤 결과를 저장하고 보내는 `DELETE`는 **실제 전사한
  서버 프로파일**로 보낸다. 1순위 서버가 아니라 실제 처리한 서버의 오디오·결과가 지워져야 한다.
  - SD 카드 등에서 `no speech was recognized` 뒤 사용자가 다시 시도해 `forget`을 먼저 부를 때는 활성 서버
    목록 전체에 최선 노력으로 보내고(404/204 모두 정상), 개별 실패는 경고 로그만 남기고 진행한다.

## 온디바이스 (이원화: 코어 `TinyASR` + 플랫폼 `sherpa-onnx` / `LiteRT-LM`)

코어 내장 `TinyASR`은 `crates/core/src/backend/tinyasr.rs`에, 플랫폼 모델 내려받기·검증과 `sherpa-onnx`·`LiteRT-LM`
추론은 `apps/android/app/src/main/kotlin/org/libreomi/app/inference/`에 둔다.

1. **설치.** 모델은 앱 내부 저장소의 `models/<id>/`에 둔다. `models/.tmp/<id>/`에서 받고, 크기와 SHA-256을
   확인하고, 목록에 적힌 항목만 풀고(기존 `.tar.bz2`와 `TinyASR`용 단일 `.gz` 해제) 나서 폴더 이름을 바꿔 넣는다.
   실패하거나 취소하거나 도중에 꺼져도 설치된 모델은 그대로다. `..`, 절대 경로, 링크, 크기가 다른 항목이 있는
   압축은 거부한다.
2. **내려받기.** WorkManager가 맡아 화면이나 프로세스가 사라져도 이어지고, 네트워크가 돌아오면 받은 곳부터
   잇는다. 한 바이트도 못 받고 네 번 실패하면 `NETWORK`다. 취소하면 받던 것을 지운다. 끝나지 않은 채 하루가
   지난 것도 지운다. 설치 뒤 1 GB가 남지 않으면 시작하지 않는다.
3. **전사 — 공통 및 플랫폼 (Android `sherpa-onnx 2.0.4` · macOS `llama-server b13678`/`whisper-cli`).** VAD(침묵 0.5초, 최소 발화 0.25초)가 말을 찾은 동안만 인식기를
   돌리고 발화마다 조각 하나를 낸다. 쉬지 않는 말은 25–30초에서 끊는다. 시각은 청크의 `at`으로 맞추고, 1초 넘게
   빠진 곳에서는 발화를 끊는다. 20초 밀리면 `overloaded`, 2초 아래로 따라잡으면 `ready`를 보낸다.
   - Android `KeyedIdlePool<SttPoolKey, PooledRecognizer>`(`IdlePool.kt`, `LocalInference.kt`): 온라인(`OnlineRecognizer`)과 오프라인(`OfflineRecognizer`) 인식기를 단일 키별 풀(유휴 60초 해제)로 관리해 전환 시 두 모델이 동시에 메모리에 상주하지 않게 한다. `fragileFilesFor(model)`로 모델별 손상 가능 파일을 일반화 검증한다.
   - `Cohere Transcribe 2.0 Nano (int8)` (`OfflineRecognizer`, `sherpa-onnx 2.0.4` 내장 `OfflineCohereTranscribeModelConfig`, `numThreads = 2`, `usePunct`/`useItn`): 발화 종료 시 오프라인 디코딩(최대 발화 25초). 명시 언어를 요구하므로 `Settings.speech_language`가 14개 지원 언어면 그대로, 비어 있거나 미지원이면 기기 언어(미지원 시 `"en"`)로 폴백한다.
   - `SenseVoice Small (int8)` (`OfflineRecognizer`, `sherpa-onnx 2.0.4` 내장 `OfflineSenseVoiceModelConfig`, `numThreads = 2`, `useInverseTextNormalization = true`): 한·영·일·중·광둥어 자동 감지(`"auto"`) 및 고속 오프라인 발화 디코딩 대안으로 제공한다.
   - `Nemotron 3.5`: `OP-50` 1차 합성 측정만으로 교체 근거가 부족하므로 `OQ-8` 기본값대로 기존 설치 하위 호환을 위한 비권장 대안으로 유지한다.
   - macOS `llama-server` 감독기(`LlamaSupervisor`, `apps/macos/src/platform/local_runtime.rs`): `llama.cpp b13678` (17.9 MB, SHA-256 검증, `@rpath`용 동일 디렉터리 `.dylib` 상대 심볼릭 링크만 제한 허용)을 `127.0.0.1:0` loopback 전용(`validate_loopback_base_url`) + `--offline -np 1 --cache-ram 0 --no-ui`로 띄운다. 랜덤 토큰은 `LLAMA_API_KEY` 환경변수로만 넘기고 stdin 파이프 워치독 + `Drop` 종료로 고아 프로세스를 차단하며, 대형 모델은 한 번에 1개만 유지하고 유휴 **120초** 뒤 자동 해제한다. `Cohere Transcribe 2 2B Q8`은 VAD 분할(실시간 침묵 0.5초·상한 25초, 파일 침묵 0.65초·상한 30초) + 16 kHz 모노 PCM16 WAV + `POST /v1/audio/transcriptions` multipart로, `Gemma 4 12B/26B-A4B QAT Q4`는 `OpenAi::custom` loopback(`-c 16384 --reasoning off`)으로 실행한다.
   - macOS `whisper-cli` 외부 서브프로세스(`WhisperCliStt`, `apps/macos/src/platform/whisper_stt.rs`): `ggml-large-v3-turbo-q8_0.bin`을 셸 미경유 `Command::new`로 호출해 `unsafe_code = "deny"`·번들 0 증가·`codesign` 무충돌·Homebrew `ggml-metal.so` 가속을 유지한다. VAD 분할(실시간 침묵 0.5초·상한 25초, 파일 침묵 0.65초·상한 30초) → JSON 파싱·환각 필터(`[BLANK_AUDIO]`, `(silence)` 등) → 취소/`Drop` 시 `ChildGuard` 즉시 종료 및 임시 WAV/JSON 즉시 삭제.
4. **전사 — 코어 내장 (`Telegram TinyASR`).**
   - **의존성·라이선스**: `crates.io` 0.1.0(GPL-3.0)은 쓰지 않는다. Apache-2.0 커밋 `c2e03f26442ab2e4b9e14c3919a85eede2f86d84`의
     소스(`src/`, `Cargo.toml`, `LICENSE`, ~780 KB)만 사용한다(원본 저장소 전체 git clone은 `models/` 때문에 약 1.3 GB).
     `#`![deny(unsafe_code)]` 및 `std` 기능만 켜 워크스페이스 `unsafe_code = "forbid"`와 충돌하지 않게 유지한다.
   - **언어팩과 `tinylid`**: 1차 지원 팩은 `ko.tzf.gz`, `en-ru-uk.tzf.gz`, `ja.tzf.gz`, `zh.tzf.gz` 4종과
     `tinylid.bin.gz`, `silero_vad.onnx.gz`다(SHA-256: [`../13-model-selection.md`](../13-model-selection.md) §7.1).
     `Settings.speech_language`가 지정돼 있으면 해당 팩을 바로 열고(미설치 시 `NotConfigured("stt model")`),
     자동 감지(`""`)면 설치된 팩이 1개일 때 바로 사용, 2개 이상일 때 `tinylid` 후보 목록으로 발화 초반 언어를 고른다.
   - **실시간·파일·띄어쓰기·용어**: 실시간은 `tinyasr::Session`(스트리밍 부분 자막 + 침묵/발화 끝 2-pass 확정),
     파일 전사는 `tinyasr::Transcription`(2-pass, 상수 RAM)을 사용한다. 출력 단어 결합 시 반드시 `Word.join`을
     지켜 한국어·중국어 등에서 음절 사이 불필요한 공백을 넣지 않는다. `Settings.terms`가 있으면 `set_context_phrases`
     (`ContextGraph`)로 context biasing을 켠다.
   - **경로 전달**: 플랫폼이 모델 폴더 경로를 코어에 전달하고 추론은 코어가 직접 수행해 Android·iOS(빌드 호환)가
     같은 코드를 공유한다.
5. **LLM.** GPU로 열고 실패하면 CPU로 연다. 드라이버가 프로세스를 죽였을 때도 다음에는 CPU를 쓴다. 컨텍스트는
   입력과 출력을 합쳐 8,192토큰, 입력은 6,000자까지다. 한 번에 하나만 처리한다.
6. **수명.** Android 모델(`TinyASR`, `KeyedIdlePool`의 `sherpa-onnx` 인식기, `LiteRT-LM`)은 처음 쓸 때 올리고 **60초** 쉬면 내린다. macOS `llama-server` 감독기(`Cohere 2B`·`Gemma 4`)는 유휴 **120초** 뒤 자식 프로세스를 종료한다. 쓰는 중에는 내리지 않는다. 비어 있는
   메모리가 모델마다 정한 값보다 적으면 열지 않고 `Retryable`, 파일이 깨졌으면 `Permanent`다. 추론 도중
   네이티브 코드가 메모리를 못 얻으면 프로세스가 끝날 수 있다.
7. **모델 선택.** 설정이 비었거나 모르는 이름이면 기본 모델, 기본 모델이 없으면 받아 둔 모델을 쓴다. 설치가
   끝나면 모델이 없어 멈춘 작업을 다시 한다.

## 수용 기준과 검증

| 기준 | 검증 |
|------|------|
| 정상, 재시도 가능·불가 실패, 취소, 시간 초과, 재연결 | 대역 HTTP·WebSocket 서버를 쓰는 `backend/` 테스트 |
| 계약 9–11 (프롬프트 분리, 관대한 해석, 기한, 나누기와 합치기, 맥락 제한) | 대역 `LlmBackend`를 쓰는 `insights.rs`의 단위 테스트 |
| 계약 12 (정리, 빈 목록의 같은 요청, 인코딩, 한도) | `settings.rs`, `insights.rs`, `backend/deepgram.rs`, `backend/gemini.rs`의 단위 테스트 |
| 다중 서버 이행·우선순위, 실시간 1순위 고정, `503 overloaded`/`model_not_ready`/`NotConfigured` 전환, `bad_recording` 즉시 중단, `Retryable > NotConfigured > Permanent`, `DELETE` 실제 처리 서버 호출 | 대역 서버 2대 + 대역 클라우드를 쓰는 `settings.rs`·`engine/tests.rs` 테스트 |
| 키가 없으면 요청이 나가지 않는다 | 같은 테스트에서 연결 수가 0인지 본다 |
| 온디바이스 1–3, 5 | `apps/android`의 `ModelStoreTest`, `SpeechStreamTest` |
| 온디바이스 실제 모델 | 호스트는 `NativeInferenceTest`, 기기는 `InferenceDeviceTest` ([`../manual/build.md`](../manual/build.md)) |
| 실제 업체 호출 | 소유자 키로 실기기에서 확인 |

## 미결 사항

- 용어 목록이 한국어 전사를 얼마나 고치는지는 실제 키로 재지 않았다. Deepgram에 보내는 바이트 상한은 실제 토큰
  수를 재면 늘릴 수 있다.
- 자체 서버의 전사에는 용어를 넘길 자리가 없다. 넘기려면 `/v1/recordings`와 `/v1/stream`에 필드를 더하고, 서버가
  돌리는 모델이 받는지 확인해야 한다.
- Gemini Live는 조각의 시각을 주지 않아 자막이 온 때로 어림한다.
- 온디바이스의 메모리 기준값(전사 900 MB, LLM은 공개 수치)과 1분 유지는 폰에서 재고 고친다.
- 측정에 따라 기본 모델이 바뀔 수 있다(RW-03, RW-24).

## 3단계 전송 정책(`EgressPolicy`) 및 요약 끄기 (`DT-10`, `DT-11`)

- **`EgressPolicy` (`Settings.egress_policy`, 기본값 `Standard`)**

| 정책 | 온디바이스 | 자체 서버(로컬 추론만) | 자체 서버(클라우드·ACP) | 외부 클라우드(STT/LLM) | 모델 다운로드·MCP |
|------|------------|------------------------|-------------------------|------------------------|-------------------|
| `Standard` | 허용 | 허용 | 허용(서버 설정 따름) | 허용(사용자 설정 따름) | 허용 |
| `PrivateOnly` | 허용 | **허용** (`X-Weft-Local-Only: 1` 필수) | **원천 차단** | **원천 차단** | 모델 다운로드·MCP 허용 |
| `DeviceOnly` | 허용 | **원천 차단** | **원천 차단** | **원천 차단** | 기본 차단(모델 다운로드 일시 해제·loopback MCP 선택 허용) |

- **Fail-Closed 전송 가드.**
  - UI 비활성화만으로 막지 않고 `crates/core/src/engine/providers.rs`의 후보 선택·실행 경계와
    `crates/core/src/backend/server.rs` 클라이언트 경계에서 정책을 강제한다.
  - 허용되지 않는 후보는 체인에서 제외하고, 남은 후보가 없으면 `BackendError::BlockedByPolicy(reason)`를
    반환한다(무한 재시도하지 않고 정책 차단 사유로 보류하며, 사용자가 정책·설정을 바꾸면 즉시 해제한다).
  - `PrivateOnly`에서 `Backend::Server`는 모든 요청에 `X-Weft-Local-Only: 1` 헤더를 붙이며,
    `GET /v1/info`의 `egress.local_only_capable`이 `true`가 아니면(필드 없음·구 버전 서버 포함)
    전송 전에 `BlockedByPolicy`로 차단한다.
  - `DeviceOnly`에서는 모든 원격 STT/LLM/자체 서버 HTTP·WebSocket 연결 시도가 **0회**여야 한다.
- **제공자별 모델 보존 · `/models` 조회 · Custom 추가 HTTP 헤더 (`PF-02`)**:
  - `Settings`는 제공자별 선택 모델을 보존하는 맵(`cloud_llm_models`, `cloud_stt_models`)을 유지하며, 기존 단일 필드(`cloud_llm_model`, `cloud_stt_model`)는 하위 호환을 위해 현재 선택된 제공자 값으로 미러링한다.
  - 코어와 FFI는 OpenAI(`GET /v1/models`), Gemini(`GET /v1beta/openai/models`), Anthropic(`GET /v1/models`), Custom(`GET {url}/models`) 전 제공자의 모델 목록 조회(`list_cloud_llm_models`) 및 연결 테스트(`test_llm`, 현재 `settings.llm` 1순위 백엔드 사용)를 지원하며, `/models` 미지원·오류 시 수동 모델명 입력으로 폴백한다.
  - `Custom` OpenAI 호환 엔드포인트는 `Settings.custom_llm_headers: Vec<CustomHeader>`(및 서버 `Config.custom_llm_headers`, FFI `CustomHeader`·`validate_custom_header`)를 지원한다. 예약 헤더(`RESERVED_CUSTOM_HEADERS`: `Authorization`, `Host`, `Content-Length`, `Transfer-Encoding`)와 CR/LF·비-ASCII·제어 문자는 저장·전송 시 거부하며, 헤더 값 원문은 로그·오류 메시지에 노출하지 않는다.
  - `LlmRequest.session_id: Option<String>`이 주어지면 커스텀 헤더 값 안의 `SESSION_ID_PLACEHOLDER`(`{{session_id}}`)를 요청별 안정 세션 ID로 치환한다(요약·청크 합치기: `conv-<conversation_id>`, 채팅 질문: 안정 `chat-<id>`, 연결 테스트: `test-<id>`, 자체 서버 `RealCloud::llm`은 요청 JSON의 `session_id` 직접 전달). **OpenCode Go** 프리셋 상수는 `OPENCODE_GO_BASE_URL`(`https://opencode.ai/inference/go/openai/v1`), `OPENCODE_GO_SESSION_HEADER`(`x-opencode-session`), `OPENCODE_GO_SESSION_VALUE`(`weft-{{session_id}}`)다.
- **macOS 로컬 ACP 직접 연동 (`Backend::Acp`, `WF-01`·`WF-07`)**:
  - `crates/core/src/backend/acp.rs`(`acp` feature)에서 공용 Agent Client Protocol v1 클라이언트를 제공해 `crates/server`와 `apps/macos`가 중복 없이 공유한다.
  - 코어와 macOS `SettingsTab::Acp` 지원 에이전트(6종): `claude-haiku`, `claude-sonnet`(`claude-agent-acp`), `codex`(`codex-acp`), `antigravity`(`agy`), `opencode`(`opencode acp`), 사용자 지정 ACP 커맨드(`custom`: `acp_custom_command`, `acp_custom_args` — 셸 미사용 `Command::new` 직접 실행, `validate_custom_command` 검증, 비블로킹 `test_acp_llm`). `crates/server/src/acp.rs`는 공용 클라이언트를 재사용(`complete_with_client`)하며 서버 TUI·웹 선택 UI는 현재 기존 4종(`claude-haiku`, `claude-sonnet`, `codex`, `antigravity`)만 노출한다.
  - 도구·파일·터미널을 끄고 허락 요청을 모두 거절하며 전사문은 사용자 메시지에만 넣는다.
  - 외부 AI 제공자로 전송하므로 `EgressPolicy::Standard`에서만 허용하고 `PrivateOnly`·`DeviceOnly`에서는 코어 경계에서 `BlockedByPolicy`로 Fail-Closed 차단한다. `Backend::Acp`는 LLM 전용이며 Android UI에는 노출하지 않는다.
- **요약 끄기(`Backend::Disabled`, 전사 전용).**
  - `Settings.llm`에 `Backend::Disabled`를 허용한다(기본값은 기존 유지).
  - `Disabled`이면 대화 마무리·늦은 전사 합치기 시 `summarize` 작업을 대기열에 넣지 않는다(보류 경고 0건).
  - 전사문·시분초 타임라인·화자 분리·교정 사전·Markdown 노트 쓰기(`note`)는 요약 없이 정상 완료된다.
  - `Backend::Disabled`는 `stt`에는 허용되지 않으며(저장/검증 시 무시 또는 오류), `llm_fallbacks`에서도 제외한다.
- **통합 온디바이스 모델 옵션·공용 화자 구분(`UM-01`–`UM-09`).**
  - `Settings.model_options: OnDeviceModelOptions`(`tinyasr`, `cohere`, `sense_voice`, `whisper`, `qwen_asr`, `nemotron`, `llm`)와 `diarization_enabled`(기본 `true`), `diarization_embedding_model`(`"campplus"` 기본 / `"titanet"`), `diarization_threshold`(기본 `0.5`, `[0.1, 1.5]`), `diarization_max_speakers`(기본 `0`=자동, `0..=20`), `diarization_threads`(기본 `0`=자동, `0..=8`)를 `#[serde(default)]`로 저장하고 `tinyasr_threads`와 양방향 동기화한다.
  - Android `crates/weft-llama`(`libweft_llama.so`)는 `weft_llama_{complete,unload,free_string}` 3심볼만 export하고 `weft_llama_jni.c`가 `RTLD_NOW | RTLD_LOCAL` 지연 로드로 `ggml_`/`llama_` 충돌을 원천 차단하며, `LiteRT-LM`과 공존한다.
  - 자체 화자 분리가 없는 모든 온디바이스 STT 결과는 공용 화자 구분(`pyannote-segmentation-3.0` + `CAM++`/`NeMo TitaNet Large`)이 설치돼 있을 때 자동 배선되고, Android는 `SttSinkHandle.segment_with_speaker` FFI로 `speaker_id`를 SQLite에 영속화한다(미설치 시 오류 없이 건너뛰며 `DeviceOnly` 외부 연결 0회).
- **시스템 인증서(TLS) 및 추가 CA 번들 (`TLS-01`–`TLS-09`).**
  - 모든 외부 HTTPS/WSS 클라이언트(`crates/core` `http.rs`·`live.rs`, `apps/macos` 모델·런타임·`TinyASR` 다운로더, `crates/server` `models.rs`)는 공용 `weft_core::backend::tls`의 단일 `Arc<rustls::ClientConfig>` 빌더로 OS 신뢰 저장소(비-Android `rustls-platform-verifier` + `SharedRustlsConnector`, Android `/apex/com.android.conscrypt/cacerts`·`/system/etc/security/cacerts`·보조 `/data/misc/user/0/cacerts-added` + `AndroidCAStore` FFI `set_extra_ca_ders`)를 기본 신뢰한다.
  - `WEFT_CA_BUNDLE` 또는 `SSL_CERT_FILE` 환경변수가 지정되면 `O_NONBLOCK`으로 연 파일 핸들에서 정규 파일·크기 상한(16 MiB) 검사 후 PEM `CERTIFICATE` 블록을 파싱해 OS 검증기와 병합한다. 누락·비정규 파일·크기 초과·손상된 `CERTIFICATE` 블록·0건이면 조용히 검증을 끄지 않고 fail-closed(`BackendError::Permanent`)로 실패한다.
  - 단일 후보 TLS 인증서 검증 실패·`WEFT_CA_BUNDLE` 오류는 재시도 백오프(5회)·실시간 무한 재연결 없이 즉시 `BackendError::Permanent`로 종료하되, 사용자가 명시 설정한 Fallback 후보(`OnDevice`·다른 `Server` 등)가 있으면 다음 후보로 전환한다(`weft-server`에서도 `rejected_by_model`/`bad_request`로 오분류하지 않고 `tls_error`로 표면화).
  - 실시간 WebSocket(`live.rs`)은 `wss://`에 대해 `ALL_PROXY`/`HTTPS_PROXY`/`HTTP_PROXY`/`NO_PROXY`(`*.`, CIDR, trailing dot, loopback `to_canonical().is_loopback()` 자동 제외) 기반 HTTP `CONNECT` 터널(단일 전체 데드라인, 완료 후 `SO_RCVTIMEO` 복원, Basic 인증 자격 증명 비노출)을 지원하며 오류 문구는 `sanitize_error_reason`으로 정제한다.
  - `206 Partial Content` 이어받기는 코어 공용 `http::is_valid_content_range_206`로 `bytes {have}-{end}/{total}` 형식을 엄격 검증하고 불일치 시 `.part`를 초기화한다(`crates/server/src/models.rs`, `apps/macos/src/platform/offline_models.rs`).
  - 인증서 검증 비활성화(`disable_verification`, `TrustAll`, `X509TrustManager` 우회 등)는 전 플랫폼에서 금지한다. `127.0.0.1` loopback 호출(`agent_no_proxy`, `local_runtime.rs`, `server/infer.rs`)은 환경변수 프록시를 타지 않도록 `proxy(None)`을 유지한다.
  - Android 앱은 `res/xml/network_security_config.xml`(`cleartextTrafficPermitted="false"`, `system` + `user` CA)로 모델 다운로드를 보호하며 인증서 검증 실패만 재시도 없이 `ModelFailure.TLS`로 분류·안내한다(일시적 연결 끊김 `SSLException`은 재시도·이어받기 유지). `Core.open()` 이전과 앱 복귀 시마다 `AndroidCAStore`의 `user:*`·`system:*` CA(별칭 단위 예외 격리, 변경 없을 때 캐시 유지)를 `set_extra_ca_ders` FFI로 코어에 동기화한다.
