# 스펙: 저장소와 작업 대기열

구현은 `crates/core/src/{store,backup,settings,recording}.rs`다.

## 범위

대화, 메모리, 태스크, 채팅, 설정, 사용량, 재시도 대기열, 미전사 녹음, 내보내기 JSON v1. Flutter 앱의
SQLite 파일은 이어받지 않는다(A-7). 비밀은 플랫폼의 비밀 저장소에 둔다.

## 동작 계약

1. 파일은 플랫폼이 준 폴더의 `libreomi.db` 하나다. 스키마 버전은 `PRAGMA user_version`이고 마이그레이션은
   순서대로 덧붙인다. 더 새로운 버전의 파일은 열지 않고 오류를 낸다.
2. 시각은 유닉스 밀리초다. 전사 조각은 대화 행의 JSON 열에 두고 목록은 그 열을 읽지 않는다.
3. 진행 중인 대화의 조각은 올 때마다 `live_segments`에 쓴다. 대화를 마무리할 때 한 트랜잭션으로
   대화 행을 만들고 비운다. 시작할 때 남아 있으면 마무리한다. 전사기를 버릴 때 조각을 받지 못한
   오디오(최근 60초까지)는 녹음 파일로 남겨 나중에 전사한다.
4. 대화 목록은 쪽 단위로 끝까지 볼 수 있다. 검색은 제목, 요약, 전사 텍스트에서 대소문자 없이 찾는다.
5. 새 메모리와 태스크는 이미 있는 것과 같거나 그 일부면 만들지 않는다. 더 자세하면 새로 만든다.
   끝낸 태스크와는 비교하지 않는다. 빈 내용은 만들지 않는다.
6. 대화를 지우면 그 대화의 대기 작업도 지운다. 거기서 나온 메모리와 태스크는 남긴다.
7. 제목과 요약을 고치면 그 대화의 대기 중인 `summarize`를 지운다. 늦게 끝난 요약이 고친 내용을 덮지
   않고, 늦게 전사된 녹음이 더해져 다시 요약해도 메모리와 태스크만 더한다. 사용자가 다시 요약하면 고친 내용도 새 결과로 바뀐다. 노트 폴더가 있으면 노트도 다시 쓴다.
8. 태스크의 알림 번호는 만들 때 정하고 바꾸지 않는다.
9. 대화의 주제는 JSON 배열 열이고 없으면 NULL이다(스키마 3). 다시 요약한 결과에 주제가 없으면 있던 것을
   남긴다. 제목과 요약을 고친 대화도 주제는 새 결과로 바뀐다.
10. 토막 표시는 열 하나다(스키마 4). 1이면 토막, 0이면 사용자가 토막이 아니라고 한 것, NULL이면 판정이 없거나
    토막이 아니다. 요약의 판정은 0을 바꾸지 않고, 제목과 요약을 고친 대화를 토막으로 만들지 않으며, 그 대화에서
    나온 메모리나 태스크가 이미 있으면 토막이 아니다. 고치면 토막 표시가 풀린다. 전사가 더해져도 풀리고 다시
    판정한다. 전사문은 어느 경우에도 그대로다.

### 작업 대기열

- 종류는 `transcribe`(녹음), `summarize`(대화), `note`(Markdown)다. `note`의
  대상은 대화 ID이거나 날짜 노트면 `day:YYYY-MM-DD`다. 종류와 대상마다 하나만 있다.
  다시 등록하면 처음부터 시작하고, 실행 중이던 옛 작업의 완료가 새 작업을 지우지 않는다.
- 재시도 가능한 실패는 60초에서 시작해 두 배씩, 30분까지 늘려 기다린다. 10번 실패하면 멈춘다(보류).
  시도하기 전에 실패한 것으로 먼저 적어, 추론이 앱을 죽여도 켤 때마다 같은 작업으로 다시 죽지 않는다.
- 재시도 불가능한 실패와 설정이 없는 경우는 바로 보류한다. 보류한 작업은 이유와 함께 화면에 보이고,
  설정이나 키를 바꾸거나 사용자가 다시 시도를 누르면 풀린다.
- SD 녹음에서 말을 찾지 못하면 보류하고 파일을 남긴다. 기기의 원본은 옮긴 뒤 이미 지웠다. 이런 작업을 자체
  서버로 다시 시도할 때는 서버에 남은 결과를 먼저 지워 새로 전사하게 한다. 처리 대기열 화면은 이런 녹음을
  확인을 받고 한꺼번에 지울 수 있다.
- 네트워크가 돌아오면 기다리던 작업을 바로 다시 한다.

### 내보내기 JSON v1

- 최상위 키는 `format_version`(1), `app_version`, `exported_at`, `conversations`, `memories`, `tasks`,
  `chat_messages`다. 행은 Flutter 앱이 만든 것과 같고, 대화에만 `source`, `stt_backend`,
  `llm_backend`, `topics`(문자열 배열), `fragment`(1이나 0, 계약 10)가 값이 있을 때 더해진다. 읽을 수 없는 주제만 버리고 대화는 가져온다. 대기열, 설정, 녹음 파일, 키는 넣지 않는다.
- 가져오기는 한 트랜잭션이다. 합치기는 같은 ID를 파일 내용으로 바꾸고, 바꾸기는 네 테이블을 먼저
  비운다. 읽을 수 없는 행은 건너뛰고 세며 이유를 10건까지 알린다. 전사문을 읽을 수 없는 대화도
  건너뛴다.

## 수용 기준과 검증

| 기준 | 검증 |
|------|------|
| Flutter 앱의 내보내기를 가져왔다가 내보내면 같다 | `backup.rs`의 `flutter_export_survives_a_round_trip` |
| 스키마 2의 파일을 열면 대화와 노트 기록이 남는다 | `store.rs`의 `a_version_two_file_is_upgraded` |
| 스키마 3의 파일을 열면 대화가 남고 판정이 없다 | `store.rs`의 `a_version_three_file_is_upgraded` |
| 계약 1–7, 9, 10 | `store.rs`, `backup.rs`, `engine.rs`의 단위 테스트 |
| 목록과 대기열 쿼리가 인덱스를 쓴다 | `store.rs`의 `list_queries_use_indexes` |

## 미결 사항

- 검색은 전체를 훑는다. 데이터가 많아져 느려지면 전문 검색 색인을 넣는다. 1만 건에서 잰 값은
  [`mcp.md`](mcp.md)에 있다.
- DB 파일명은 `weft.db`(`FILE_NAME`)이며 구 `libreomi.db`(`LEGACY_FILE_NAME`)는 자동 이행한다([`rebranding.md`](rebranding.md)).
- 화자 이름(`speaker_names`), 회의 마커/메모(`markers`), 전사 편집·`raw_text` 복원은 [`meeting-session.md`](meeting-session.md) 및 [`diarization.md`](diarization.md)를 따른다.
- 캘린더 날짜 범위·일별 집계 쿼리(`list_queries_use_indexes`)는 [`calendar-view.md`](calendar-view.md)를 따른다.
- **원본 오디오 메타·앵커·가져오기 (`PF-01`, `PF-09`)**:
  - `AudioTimelineSync`는 `retained_audio_anchors:<id>` JSON 키(`anchors: [[stream_ms, wall_ms], ...]`, `total_samples`)로 저장해 macOS·Android가 같은 스키마로 시크한다.
  - FFI `retained_audio_info(id)`는 재생 가능한 원음 경로·실제 WAV 길이·앵커를 반환하며, `is_playable_audio_path`로 비재생 커스텀 `.rec` 파일의 오등록·반환을 차단한다.
  - `transcribed()`가 긴 침묵으로 `others` 대화를 분할할 때 `slice_pcm16_wav`로 각 대화 구간의 WAV 슬라이스와 앵커를 연결한다.
  - `Engine::import_audio_wav(path, started_at)`(FFI 동일)는 16 kHz 모노 PCM16 WAV 헤더를 검증한 뒤 `.rec`로 스트리밍 복사하고 `transcribe` 작업 대기열에 넣는다.
- **로컬 화자 이름 사전 (`SpeakerProfile`, `PF-09`)**: `speaker_profiles` / `save_speaker_profile` / `delete_speaker_profile` / `delete_all_speaker_profiles` FFI가 구현됐으며 JSON 백업에서는 제외한다(자동 음성 임베딩 매칭은 `DQ-2` 대기).
