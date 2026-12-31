# 스펙: 전사 교정 사전 (Replacements)

자주 잘못 인식되는 이름·제품명·전문 용어를 사용자가 규칙(`from -> to`)으로 등록해 실시간 자막,
파일 전사, 기존 대화에 적용하고, LLM 요약과 온디바이스 TinyASR 바이어싱에 연동하는 계약이다.
SQLite 스키마 마이그레이션 없이 기존 `settings` JSON, `Segment` JSON, `kv` 테이블을 그대로 쓴다.

구현 위치는 코어 `crates/core/src/{replacements,model,settings,insights,store}.rs`,
`crates/core/src/backend/tinyasr.rs`, `crates/core/src/engine/{mod,jobs}.rs`, 바인딩 `crates/ffi/`다.

## 범위

- 포함:
  - 교정 규칙 모델(`ReplacementRule`) 및 정규화(`clean_rules`, 최대 500건)
  - 긴 패턴 우선·단일 패스·비재귀 치환(`apply_replacements`) 및 최초 원문 보존(`Segment.raw_text`)
  - 실시간 전사(`Partial`·확정 `Segment`), 파일 전사(`NO_SPEECH` 판정 이후), 기존 대화 재적용
  - LLM 요약 프롬프트에 교정 매핑 전달 및 선택적 `corrections` 제안 파싱·저장(자동 등록 금지)
  - 제안 수락(규칙 추가 + 해당 대화 재적용 + 제안 제거) / 무시(제안만 제거) / 대화 삭제 시 제안 정리
  - 코어 내장 `TinyASR`의 `set_context_phrases`에만 `from` 바이어싱 힌트 병합(클라우드 `options.terms` 무오염)
- 제외:
  - SQLite 스키마 버전·테이블 변경
  - 정규식 문법 지원 및 단어 경계(`\b`) 강제
  - 제안된 교정의 자동 규칙 등록
  - Deepgram/Gemini `options.terms`에 `from` 오인식어를 섞어 보내는 행위

## 동작 계약

### 1. 데이터 모델과 정규화

```rust
pub struct ReplacementRule {
    pub from: String,
    pub to: String,
    pub ignore_case: bool, // serde 기본값 true
}

pub struct CorrectionSuggestion {
    pub from: String,
    pub to: String,
}
```

- `MAX_RULES = 500`.
- `Settings.replacements: Vec<ReplacementRule>`의 기본값은 빈 목록이다. 구 설정 JSON에 필드가 없어도
  `#[serde(default)]`로 빈 목록으로 읽힌다.
- `clean_rules(rules)`는 저장 전(`Settings::normalized`)에 다음을 수행한다.
  1. `from`, `to` 앞뒤 공백(`trim`) 제거
  2. `from`이 비어 있는 규칙 제거
  3. `from.to_lowercase()` 기준 중복 제거(먼저 적은 항목 유지)
  4. 앞에서부터 `MAX_RULES`(500)건까지만 유지

### 2. 치환 알고리즘 (`apply_replacements`)

- **긴 `from` 우선:** 문자 수(`chars().count()`) 내림차순, 같으면 UTF-8 바이트 수 내림차순으로 정렬한다.
- **단일 패스 비중복 스캔:** 입력을 앞에서부터 한 번만 훑는다. 치환 결과(`to`)를 다시 스캔하지 않으므로
  `A -> B`, `B -> C`가 있어도 `A`는 `B`로만 바뀐다(연쇄·재귀 치환 금지).
- **한국어 조사 보존:** 단어 경계(`\b`)를 강제하지 않아 `리버오미의` → `LibreOmi의`처럼 조사가 자연스럽게
  유지된다.
- **유니코드 안전한 대소문자 무시:** `ignore_case == true`이면 유니코드 `char::to_lowercase()` 스트림으로
  비교한다. 바이트 길이가 달라지는 문자(`İ`, `ß` 등)에서도 원본 문자 경계 단위로만 매칭·슬라이스해
  패닉이나 부분 문자 손상을 막는다. `ignore_case == false`이면 정확히 일치할 때만 치환한다.
- 규칙이 비어 있거나 일치 항목이 없으면 원문을 그대로 돌려준다.

### 3. 원본 보존 (`Segment.raw_text`)

- `Segment`에 `#[serde(skip_serializing_if = "Option::is_none")] pub raw_text: Option<String>`을 둔다.
- 수동 `Deserialize` 구현도 `raw_text`를 선택 필드로 읽어 기존 DB·백업 JSON과 100% 호환된다.
- `apply_to_segments(segments, rules)`는 치환 후 `text`가 실제로 바뀌었을 때만 동작한다.
  - `raw_text`가 `None`이면 치환 직전 `text`를 `raw_text = Some(orig)`에 저장한다.
  - 이미 `raw_text`가 `Some(...)`이면 덮어쓰지 않아 최초 원본을 유지한다.
  - 반환값은 실제로 바뀐 조각 수다.

### 4. 적용 시점

- **실시간 전사(`Core::stt_event`):**
  - `Engine::open`과 `save_settings`·`accept_correction_suggestion` 시 `Shared`의 메모리 캐시
    (`Arc<Vec<ReplacementRule>>`)를 갱신해 매 패킷 DB 조회를 피한다.
  - `SttEvent::Partial`은 표시용 텍스트에 `apply_replacements`를 적용한다.
  - `SttEvent::Segment`는 `apply_to_segments`를 적용한 뒤 `Session`과 `live_segments`에 넘긴다.
- **파일 전사(`jobs::transcribe`):**
  - SD 카드 `NO_SPEECH` 판정 **뒤**, 저장 메시지(`Msg::Transcribed`) 전달 **앞**에
    `apply_to_segments(&mut segments, &settings.replacements)`를 실행한다.
- **기존 대화 재적용(`Engine::apply_replacements_to_conversation`):**
  - DB에서 대화를 읽어 현재 `Settings.replacements`로 `apply_to_segments`를 실행한다.
  - 바뀐 조각이 1개 이상일 때만 대화를 저장하고, `vault_folder`가 설정돼 있으면 `NOTE` 작업을 재큐잉한다.
  - 저장 후 `Topic::Conversations`(및 노트 재큐잉 시 `Topic::Jobs`)를 알린다.

### 5. LLM 요약 연동과 제안 저장소

- `insights::summarize`에 `replacements: &[ReplacementRule]`을 넘긴다.
- 규칙이 있으면 사용자 메시지 헤더에 `Known recognition corrections: [{"from":"...","to":"..."}]`
  한 줄을 붙이고(크기 한도 `budget / 10`), 시스템 지시에 데이터 경계 규칙을 덧붙인다. 규칙이 비어 있으면
  요청 형태를 바꾸지 않는다.
- `schema(true)`에는 `corrections` 배열(`{"from": string, "to": string}`,
  `additionalProperties: false`)을 포함한다(OpenAI `strict: true` 호환을 위해 `required`에도 포함).
- `parse`는 `corrections` 필드가 없거나 형식이 잘못돼도 실패하지 않고 빈 목록으로 처리한다.
- 제안 정규화: `from`·`to` `trim`, 빈 값 제외, `from == to` 제외, 이미 `replacements`에 있는
  `from`(소문자 비교) 제외, `from.to_lowercase()` 기준 중복 제거, 최대 10건 유지.
- LLM이 제안한 항목은 **자동 등록하지 않고** `kv` 테이블의 `correction_suggestions:<conversation_id>`에
  저장한다(비어 있으면 삭제).
- `Engine::correction_suggestions(id)`: 저장된 제안 목록을 돌려준다.
- `Engine::accept_correction_suggestion(id, from, to)`:
  - 한 트랜잭션에서 `Settings.replacements`에 규칙을 추가·저장하고(`clean_rules` 적용), 해당 대화에 즉시
    재적용(`vault_folder` 활성 시 `NOTE` 재큐잉)한 뒤, 해당 제안을 제거한다.
  - 캐시와 TinyASR 힌트를 갱신하고 `Topic::Conversations`, `Topic::Jobs`를 알린다.
- `Engine::dismiss_correction_suggestion(id, from)`: 해당 제안만 제거하고 `Topic::Conversations`를 알린다.
- `Store::delete_conversation(id)`: `correction_suggestions:<id>` 키도 함께 삭제한다.

### 6. TinyASR 바이어싱 힌트 분리

- `TinyAsr`는 `CacheState` 안에 `replacement_hints: Vec<String>`(`from` 목록)을 보관하고
  `set_replacement_hints`로 갱신한다(모델 캐시 재생성 불필요).
- `Engine::open`, `Engine::save_settings`, `Engine::accept_correction_suggestion`에서
  `settings.replacements`의 `from` 목록을 `TinyAsr`에 동기화한다.
- `apply_terms_session` / `apply_terms_file`은 `merge_tinyasr_bias_terms(terms, &hints)` 결과
  (`trim`, 빈 값 제거, 소문자 기준 중복 제거)를 `set_context_phrases`에 전달한다.
- Deepgram/Gemini 등 클라우드 백엔드와 LLM에 전달하는 `options.terms`는 오염시키지 않는다.

### 7. FFI 표면 (`crates/ffi`)

- 노출 타입: `ReplacementRule`, `CorrectionSuggestion`, `Segment.raw_text: Option<String>`,
  `Settings.replacements: Vec<ReplacementRule>`.
- `Core` 메서드:
  - `apply_replacements_to_conversation(id: &str) -> Result<u32, CoreError>`
  - `correction_suggestions(id: &str) -> Result<Vec<CorrectionSuggestion>, CoreError>`
  - `accept_correction_suggestion(id: &str, from: &str, to: &str) -> Result<u32, CoreError>`
  - `dismiss_correction_suggestion(id: &str, from: &str) -> Result<(), CoreError>`

## 수용 기준

| 기준 | 확인 방법 |
|------|-----------|
| 긴 패턴 우선, 단일 패스 비재귀, 한국어 조사 보존, `ignore_case` true/false, 유니코드(한글·이모지·대소문자 길이 변화) 안전성 | `replacements.rs` 단위 테스트 |
| `clean_rules`의 trim, 빈 `from` 제거, 소문자 중복 제거(첫 항목 유지), `MAX_RULES`(500) 제한 | `replacements.rs`, `settings.rs` 단위 테스트 |
| `Segment.raw_text` 최초 원본 유지(재치환 시 덮어쓰지 않음) 및 구 JSON·구 설정 하위 호환 | `replacements.rs`, `model.rs`, `settings.rs` 단위 테스트 |
| 실시간·파일 전사(`NO_SPEECH` 판정 이후) 교정 및 `raw_text` 보존 | `engine/tests.rs` |
| 기존 대화 재적용, 노트 재큐잉, 제안 수락/무시/대화 삭제 시 정리 | `engine/tests.rs` |
| LLM 요약 프롬프트 매핑 포함 및 `corrections` 파싱(있음/없음/중복/빈값/기존 규칙 중복 제거/상한 10건) | `insights.rs` 단위 테스트 |
| TinyASR `from` 힌트 병합 시 클라우드 `options.terms` 무오염 | `replacements.rs`, `engine/tests.rs` |
| FFI 바인딩 왕복 확인 | `CoreBindingTest.kt` |

## 검증 방법

- `./build.sh test --target core`
- `./build.sh test --target app`
- `./build.sh build --platform ios`

## 미결 사항

- Android UI(규칙 편집 화면, 대화 상세의 원문 토글·재적용·제안 카드)는 후속 UI 작업(Part 2)에서 구현한다.
