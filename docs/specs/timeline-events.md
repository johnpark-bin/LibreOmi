# 스펙: 확장 이벤트·수집원 및 통합 타임라인

[`../17-macos-desktop-plan.md`](../17-macos-desktop-plan.md) `DT-02`–`DT-03`의 기준 스펙이다.
Weft가 삶의 이벤트와 기록을 수집해 개인의 맥락(타임라인·메모리·태스크·지식 노트·MCP)을 축적하는
로컬 우선 플랫폼으로 확장할 수 있도록 코어 경계 안에 수집원(`CaptureSource`)과 통합 타임라인
항목(`TimelineItem`) 추상화를 정의한다.

## 범위

- `crates/core/src/timeline.rs`의 순수 데이터 모델 및 변환 함수
- 1차 수집원: 음성 전사(`OmiBle`, `PhoneMic`, `MacMic`, `MacSystemAudio`, `MacMicAndSystem`,
  `ImportedAudio`, `OmiSdcard`), 수동 메모/마커(`ManualNote`), 읽기 전용 로컬 캘린더(`LocalCalendar`)
- 제외: 사진, 브라우저 기록, 건강·위치, git 커밋 등 2차 이후 수집원의 실제 수집 어댑터 구현

## 동작 계약

1. **기존 모델 보존.** `Conversation`, `Memory`, `Task`, `Marker`, `Vault`, `MCP`를 파괴적으로
   대체하지 않는다. `CaptureSource`와 `TimelineItem`은 저장된 대화·마커·메모리 및 메모리 내 캘린더
   일정을 일관된 시간축 뷰로 투영하는 얇은 공통 계층이다.
2. **`CaptureSource` 열거형.**
   - 직렬화 값은 안정적인 snake_case 문자열로 고정한다(`omi_ble`, `phone_mic`, `mac_mic`,
     `mac_system_audio`, `mac_mic_and_system`, `imported_audio`, `omi_sdcard`, `manual_note`,
     `local_calendar`, `unknown`).
   - 기존 `Conversation.source` 자유 문자열(예: `omi`, `phone`, `sdcard`, `mac_mic`, `mac_system`,
     `mac_mic_and_system`, `file`, 빈 문자열 등)을 손실 없이 매핑하는 `CaptureSource::from_legacy(&str)`와
     정규 문자열 `as_str()`를 제공한다.
   - 알 수 없는 미래 값은 `CaptureSource::Unknown`으로 역직렬화해 구 버전이 깨지지 않게 한다(`#[serde(other)]`).
3. **`TimelineItemKind`와 `TimelineItem`.**
   - `TimelineItemKind`: `VoiceConversation`, `StandaloneNote`, `CalendarOverlay`.
   - `TimelineItem`:
     - `id: String` (출처별 고유 접두사: `conv:<id>`, `note:<id>`, `cal:<calendar_id>:<event_id>`)
     - `source: CaptureSource`
     - `kind: TimelineItemKind`
     - `start_at: i64` (유닉스 밀리초)
     - `end_at: i64` (`>= start_at`)
     - `title: String` (없으면 빈 문자열; 민감 UI 표면에서는 노출 정책을 따른다)
     - `summary: String` (선택 요약)
     - `speaker_labels: Vec<String>` (화자 표시명 목록, 없으면 빈 배열)
     - `tags: Vec<String>` (주제·태그)
     - `read_only_overlay: bool` (로컬 캘린더처럼 DB·백업·외부 전송에 넣지 않는 항목은 `true`)
   - 정렬 규칙: `start_at` 오름차순, 같으면 `end_at` 오름차순, 같으면 `id` 사전순.
   - 필터링·겹침 헬퍼: `[from_ms, until_ms)` 반열린 구간과 겹치는 항목(`item.start_at < until_ms && item.end_at > from_ms`, 0길이 이벤트는 `from_ms <= item.start_at < until_ms`)만 반환한다.
4. **기존 데이터 변환.**
   - `TimelineItem::from_conversation_summary(&ConversationSummary, speaker_labels, topics)`가 기존
     목록 조회 결과를 추가 쿼리 없이 통합 타임라인 항목으로 변환한다.
   - `read_only_overlay == true`인 항목은 **절대 SQLite, JSON 백업, LLM 요약, 외부 API로 자동
     복사/전송하지 않는다**(DA-8).
5. **향후 생활 기록 수집원 추가 계약.**
   새 수집원(예: 수동 텍스트 저널, 웹/문서 클립, 활동 로그)을 추가할 때는 아래 5가지를 모두 충족해야 한다.
   1. **로컬 우선 저장**: 원본 데이터는 기기 로컬 저장소(SQLite 또는 사용자 지정 Vault)에 둔다.
   2. **`EgressPolicy` 준수**: `Standard`/`PrivateOnly`/`DeviceOnly` 전송 정책 가드를 우회하지 않는다.
   3. **opt-in 권한·무계정**: OAuth 외부 계정 없이 동작하며 OS 권한이 필요하면 사용자가 켤 때만 요청한다.
   4. **코어 경계 준수**: 업무 규칙·파싱·정렬·변환은 `crates/core`에 두고 UI·플랫폼 API에 의존하지 않는다.
   5. **하위 호환 노출**: `TimelineItem` 변환, JSON 백업 v1 선택 필드, Markdown 날짜 노트, 읽기 전용
      MCP 도구 노출 시 기존 데이터와 테스트를 깨뜨리지 않는다.

## 수용 기준과 검증

| 기준 | 검증 |
|------|------|
| 모든 기존 `Conversation.source` 값과 알 수 없는 문자열이 손실 없이 매핑·왕복된다 | `crates/core/src/timeline.rs` 단위 테스트 |
| 구간 겹침·자정 넘김·0길이 이벤트·정렬 결정성이 보장된다 | `crates/core/src/timeline.rs` 단위 테스트 |
| `ConversationSummary` → `TimelineItem` 변환이 `read_only_overlay == false`로 동작한다 | `crates/core/src/timeline.rs` 단위 테스트 |

## 미결 사항

- 없음.
