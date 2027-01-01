# 스펙: 수동 회의 세션·마커·전체 대화 복사·전사 편집

[`../17-macos-desktop-plan.md`](../17-macos-desktop-plan.md) `DT-30`–`DT-34`의 기준 스펙이다.
공적 회의·강의처럼 사람이 시작과 종료를 직접 제어하는 세션 단위, 실시간 북마크·한 줄 메모,
외부/사내 LLM 붙여넣기용 전체 대화 복사, 전사 조각 직접 편집·민감정보 마스킹·원문 복원,
외부 오디오/영상 파일 가져오기와 2차 오디오 보관·회의 분할/병합 계약을 정한다.

## 범위

- `crates/core/src/session.rs`: `SessionMode::AutoSilence | Manual`, 대화 내부 일시 중지/재개, 장시간 무음 알림
- `crates/core/src/{model,store,backup,vault}.rs`: `Marker`, 전사 조각 편집/마스킹(`raw_text` 복원),
  `format_transcript_for_copy`(2종 프리셋)
- `crates/ffi`: 위 API 바인딩 노출
- `apps/macos`·`apps/android`: UI 연동(세션 제어, 마커, 전체 복사, 파일 가져오기, 화면 공유 숨김)
- 2차 확장(`DT-34`): 원본 오디오 선택 보관·구간 재생·재전사·회의 분할/병합·화상회의 감지

## 동작 계약

### 1. 수동 세션 모드 (`SessionMode::Manual`)

- 기존 Omi 웨어러블 기본값인 `SessionMode::AutoSilence`(2분 침묵 시 자동 저장·새 대화 시작)를 유지한다.
- `SessionMode::Manual`(macOS 회의 기본값)에서는:
  1. 사용자가 `Start`로 시작한 단일 대화를 사용자가 `Stop`할 때까지 **2분 침묵에도 절대 분할하지 않는다.**
  2. **대화 내부 일시 중지/재개(`Pause`/`Resume`)**:
     - `listening` 상태에서 `Pause` 명령이 오면 `paused` 하위 상태로 전이하고 오디오 입력 전사를 멈추며 **같은 대화 ID와 `live_segments`를 유지**한다.
     - `Resume` 명령이 오면 같은 대화 ID로 `listening`에 복귀하고 이후 발화를 실제 시각(`start_at`)으로 이어 붙인다.
     - `paused` 상태에서 `Stop` 명령이 오면 정상 마무리(`stopping` → `idle`)하고 대화를 저장한다.
  3. **녹음 잊음 방지 알림(`Effect::IdleRecordingReminder`)**:
     - `Manual` 모드의 `listening` 상태에서 설정 시간(기본 15분 = `900_000 ms`, `0`이면 끔) 동안 새 발화 조각이 없으면 대화를 자르지 않고 `Effect::IdleRecordingReminder { elapsed_ms }`를 **한 번** 방출한다.
     - 새 발화 조각이 오거나 `Pause`/`Resume`/`Stop`이 일어나면 타이머가 재설정된다.

### 2. 실시간 북마크·한 줄 메모 (`Marker`)

- 필드: `{ id: i64, conversation_id: i64, at_ms: i64, kind: MarkerKind, note: String, created_at: i64 }`.
- `MarkerKind`: `Bookmark`(기본), `Decision`, `Action`, `Question` (알 수 없는 값은 `Bookmark`로 안전 폴백).
- 녹음 중(`live`)에는 진행 중인 `live_conversation` 키(또는 `conversation_id = 0` 임시 묶음)에 저장해, 대화가 저장되는 트랜잭션에서 확정된 `conversation_id`로 연결한다. 앱이 강제 종료되어도 마커를 잃지 않는다.
- 저장된 대화에는 언제든 `add_marker`/`update_marker`/`delete_marker`가 가능하다.
- Markdown 대화 노트와 JSON 백업 v1(`markers` 선택 배열)에 포함한다.

### 3. 전체 대화 복사 (`format_transcript_for_copy`)

코어 순수 함수 `format_transcript_for_copy(conv, markers, preset, options) -> String`으로 macOS와 Android가 완전히 같은 결과를 생성한다.

- **프리셋 2종**:
  1. `MeetingFull` (기본, 회의록용 전체):
     - 상단 메타 블록: 제목(있으면), 날짜·시작–종료 시분초(`YYYY-MM-DD HH:mm:ss–HH:mm:ss`), 길이(`mm:ss` 또는 `H:mm:ss`), 참여 화자 목록(이름 변경 반영, 중복 제거).
     - 본문: 전사 조각과 마커를 `start_at` / `at_ms` 기준 시간순 통합 출력.
       - 전사 줄: `[HH:mm:ss] <화자명>: <텍스트>`
       - 마커 줄: `[HH:mm:ss] [<유형>] <메모>` (메모가 비면 `[북마크]`)
     - 옵션: `merge_consecutive_speaker`(기본 `true`, 같은 화자 연속 발화를 공백으로 합침), `use_corrected_text`(기본 `true`, 교정·편집 반영본 사용).
  2. `TranscriptOnly` (전사 본문만):
     - 메타 헤더·시각 없이 `<화자명>: <텍스트>`만 출력(마커 제외).
- 화자 표시명은 `Conversation.speaker_names`에 있으면 그 이름을 쓰고, 없으면 `Speaker <n+1>` / `화자 <n+1>`(로케일별, 기본 `Speaker N` 규칙과 일관)를 쓴다.

### 4. 전사 조각 직접 편집·민감정보 마스킹·원문 복원

- 전사 조각(`Segment`)은 기존 `raw_text: Option<String>`(최초 전사 원문)과 `text: String`(현재 표시본) 계약을 확장한다.
- 사용자가 직접 편집하거나 민감정보를 마스킹(예: `[REDACTED]` 또는 사용자 지정 문자열)하면:
  - 최초 `raw_text`가 `None`일 때만 현재 `text`를 `raw_text`로 보존한다(연속 편집해도 최초 원문 유지).
  - `text`를 편집본/마스킹본으로 갱신한다.
  - `user_edited: bool`(선택 필드, 기본 `false`)을 설정해 자동 교정 사전 재적용이 사용자 편집을 덮어쓰지 않게 한다.
- `restore_segment_raw_text(conversation_id, segment_index)`는 `raw_text`가 있으면 `text`를 최초 원문으로 복원하고 `user_edited = false`로 돌린다.
- 편집·마스킹·복원 후에는 Markdown 노트가 있으면 다시 쓰기를 큐잉한다.

### 5. 외부 오디오/영상 파일 가져오기 (`DT-32`, `PF-09`)

- **macOS 지원 확장자**: `wav`, `m4a`, `mp3`, `mp4`, `mov`, `aac`, `flac`, `caf`.
- **Android SAF(`OpenDocument`) 지원 확장자**: `wav`, `m4a`, `mp3`, `aac`, `flac`, `ogg`, `opus`. `AudioImport.kt`가 `MediaExtractor`+`MediaCodec`으로 스트리밍 디코딩(비디오 트랙·손상·크기 초과 거부, 임시 파일 정리)해 16 kHz 모노 PCM16 WAV를 만든 뒤 `Engine::import_audio_wav(path, started_at)`로 넘긴다.
- 입력은 로컬 16 kHz mono PCM16 WAV로 변환해 코어의 기존 파일 전사 파이프라인(`transcribe`)과 동일한 작업 대기열·`EgressPolicy`·화자 분리·마커·전체 복사 흐름으로 처리한다.

### 6. 2차 확장 계약 (`DT-34`)

- **원본 오디오 보관 정책(`AudioRetention`)**: `DeleteAfterTranscribe`, `Keep1Day`, `Keep7Days`(기본), `Keep30Days`, `KeepUntilDeleted`.
  - 기본값(`Keep7Days`)으로 7일간 원음을 보관해 재전사와 기록 내 전체·구간(`▶ MM:SS`) 동기화 재생을 지원한다. `DeleteAfterTranscribe`를 고르면 전사 완료 즉시 삭제한다.
  - 보관 중인 오디오는 대화 상세에서 "원음 삭제" 버튼으로 즉시 파기할 수 있고, 고정(`Pin`)한 대화는 자동 만료 삭제에서 제외된다.
  - 기록 상세 재생 바는 원음이 없을 때도 빈 공간으로 숨기지 않고 사유와 보관 설정 바로가기를 보여 준다.
  - 녹음 구간 타임스탬프와 원음 프레임 사이를 정확히 맞추기 위해 코어 공통 `AudioTimelineSync`(`retained_audio_anchors:<id>`, `stream_ms ↔ wall_ms`)를 저장하고 FFI `retained_audio_info(id)`로 경로·실제 WAV 길이·앵커를 제공한다. 비재생 `.rec`는 원음으로 등록·반환하지 않으며, 지연 전사 분할(`others`) 시 `slice_pcm16_wav`로 각 대화에 원음 슬라이스를 연결한다.
- **대화 분할/병합**: `split_conversation(id, at_ms)`와 `merge_conversations(first_id, second_id)`(FFI 노출 완료, macOS·Android 모두 분할 경계 선택 및 화자 병합 확인 다이얼로그 지원)는 한 트랜잭션으로 전사 조각·마커·화자 이름을 재정렬하고, 각 대화의 Markdown 노트를 재큐잉한다.
- **화상회의 앱 감지 배너**: 기본 꺼짐(`DQ-8`). 켰을 때도 알림 배너만 띄우고 절대 자동 녹음하지 않는다.

## 수용 기준과 검증

| 기준 | 검증 |
|------|------|
| `Manual` 모드에서 2분 이상 침묵·Pause/Resume에도 단일 대화 유지, 무음 알림 1회 방출, `AutoSilence` 무회귀 | `crates/core/src/session.rs` 단위 테스트 |
| `Marker` 저장·조회·수정·삭제·백업 v1 왕복·노트 반영 | `store.rs`, `backup.rs`, `vault.rs` 단위 테스트 |
| `format_transcript_for_copy` 2종 프리셋, 연속 화자 병합, 마커 시간순 통합, 화자 이름 반영 | `crates/core/src/transcript_format.rs`(또는 `model.rs`) 단위 테스트 |
| 전사 편집·마스킹 후 최초 `raw_text` 보존 및 원문 복원, 자동 교정 미덮어쓰기 | `store.rs`, `replacements.rs` 단위 테스트 |

## 미결 사항

- DQ-3(원본 오디오 보관 기본값): `Keep7Days`(7일 보관 권장, `즉시 삭제`/`1일`/`7일`/`30일`/`직접 삭제` 선택 및 대화 `Pin` 보호).
- DQ-4(글로벌 단축키): 기본 꺼짐, 앱 단축키는 `Cmd+Shift+R`/`P`/`M`/`C`.
- DQ-8(화상회의 감지 배너): 기본 꺼짐.
