# 스펙: 기존 구현 감사 (RW-01)

> **지난 기록이다.** Flutter 코드는 2026-12-25에 지웠다(RW-41). 여기서 가리키는 `lib/`, `test/`, `android/`, `ios/`의
> 파일은 커밋 `6631a3c`에서 볼 수 있다.

[`12-native-rewrite-plan.md`](../12-native-rewrite-plan.md) RW-01의 산출물이다. Flutter 구현을 전부 읽어
유지할 동작, 결함, 테스트를 적었다. 재작성은 이 문서를 동작 기준으로 쓰고, 항목을 처리할 때마다
표를 고친다.

- 기준 커밋은 `570d1a8`(Dart 코드는 `579725c`와 같다)이고 줄 번호도 그 커밋 기준이다. A절의 경로는
  `lib/`를 생략했다.
- "재현함"은 임시 테스트를 돌려 확인했다는 뜻이고 "코드 확인"은 코드 경로로만 확인했다는 뜻이다.
  실기기로 확인한 항목은 없다.
- 처리 방침은 "Flutter에서 지금 수정", "재작성에 반영", "폐기" 중 하나다. 반영한 위치는 끝의
  "반영 위치"에 적는다.

# A. 코어 영역

## 유지할 동작

### core

| ID | 파일 | 동작 계약 |
|----|------|-----------|
| KB-C01 | `core/clock.dart`, `core/ids.dart` | 시각과 ID 생성기를 주입할 수 있다. ID는 UUID v4다. 저장된 알림 ID가 없는 태스크의 알림 ID는 `created_at(ms) & 0x7fffffff`다(`core/ids.dart:41`). DB 마이그레이션과 가져오기도 같은 식을 쓴다. |
| KB-C02 | `core/log.dart`, `core/result.dart` | 로그 줄은 `[LibreOmi/<태그>] <메시지>`이고 출력처를 바꿔 끼울 수 있다. `Result`는 성공 값 또는 실패(메시지, 원인)다. `Result`는 `lib/`에서 쓰이지 않는다(DF-C47). |
| KB-C03 | `core/models.dart`, `core/models/transcript_segment.dart` | 조각 JSON: `text`, `speaker_id`(int), `start`·`end`(초, double), `is_user`(bool), 선택 `start_at`·`end_at`(epoch ms). 벽시계 값이 null이면 키를 쓰지 않는다. 읽을 때 `speaker_id`가 없으면 `speaker`, 그것도 없으면 0이다. 빠진 `text`는 빈 문자열, 시간은 0, `is_user`는 false다. |
| KB-C04 | `core/models/conversation.dart` | 필드는 `id`, `created_at`(ms), `title`, `summary`, `segments`다. 전사 텍스트는 조각마다 `Speaker {n}: {text}`를 줄바꿈으로 잇는다(`:25`). 길이는 첫 조각 `startAt`과 마지막 조각 `endAt`이 모두 있으면 그 차이이고 음수는 0으로 만든다. 하나라도 없으면 상대 초의 차이이며 음수 보정이 없다. 표시 형식은 `45s`, `5m 23s`, `5m`, `1h 3m`, `1h`다. |
| KB-C05 | `core/models/memory.dart`, `core/models/task.dart`, `core/models/chat_message.dart` | 메모리 `category` 기본값은 `fact`다. 추출된 것은 `fact`, 손으로 넣은 것은 `manual`이다. 태스크는 `description`, `due_date`, `source_conversation_id`, `notification_id`가 null일 수 있고 완료 여부는 0/1이다. 채팅의 `is_user`는 1과 true를 모두 받고 `conversation_id`는 null일 수 있다. |

### device, BLE

| ID | 파일 | 동작 계약 |
|----|------|-----------|
| KB-C06 | `device/omi_gatt.dart` | UUID는 `:15-38`에 있고 원본은 `docs/05-omi-ble-protocol.md`다. UUID 정규화: 공백과 `{}`를 떼고 소문자로 바꾼다. 4자리와 8자리는 Bluetooth SIG 기본 UUID로 확장하고 32자리에는 대시를 넣는다. 그 밖의 값은 그대로 돌려주며 예외를 던지지 않는다. |
| KB-C07 | `device/omi_gatt.dart` | 코덱(ID: fps / 프레임 샘플 / 바이트): 1 pcm8: 100/160/160, 20 opus: 100/160/80, 21 opusFS320: 50/320/120(`:90-145`). 모르는 ID는 null이다. 최소 MTU는 86이다(`:153`, 83바이트 알림 + ATT 3바이트). |
| KB-C08 | `device/omi_gatt.dart` | 오디오 알림은 `[index lo][index hi][frameIndex][payload]`다. 길이 3 이하는 버리고, 나머지는 앞 3바이트를 떼어 한 프레임으로 본다. |
| KB-C09 | `device/omi_gatt.dart` | 버튼은 앞 4바이트를 uint32 LE로 읽는다. 1 싱글탭, 2 더블탭, 3 길게 누름 시작, 4 싱글탭 해제, 5 길게 누름 끝, 그 외 unknown. 4바이트 미만은 null이다. |
| KB-C10 | `device/omi_gatt.dart` | 저장소 목록은 int32 LE(부호 있음)의 나열이고 4바이트가 안 되는 꼬리는 무시한다. 읽기·삭제 명령은 6바이트 `[명령, 파일 번호, 오프셋 BE 4바이트]`, 정지는 `0x03` 한 바이트다. |
| KB-C11 | `device/omi_gatt.dart` | 저장소 응답은 길이로 가른다. 1바이트: 0 준비, 3 크기 오류, 4 비어 있음, 100 완료, 그 외 오류. 83바이트: `[3바이트 헤더][len][데이터]`이고 `len`을 남은 79바이트로 자른다. 440바이트: `[len][데이터]` 반복, `len=0`은 1바이트 패딩이다. 끝 레코드 처리는 DF-C11을 본다. 그 밖의 길이는 unknown이다. |
| KB-C12 | `device/omi_gatt.dart`, `device/omi_ble_device.dart` | 기기 정보 문자열은 끝의 NUL을 떼고 UTF-8로 관대하게 디코드한 뒤 trim한다. 응답하지 않은 필드는 빈 문자열이다. |
| KB-C13 | `services/ble_service.dart` | 스캔은 15초, 어댑터 준비 대기는 5초다. 이름이 비어 있지 않고 소문자로 `omi`를 포함하는 기기만 RSSI 내림차순으로 낸다. 서비스 UUID로 거르지 않는다. |
| KB-C14 | `services/ble_service.dart`, `services/ble/gatt_retry.dart` | 사용자 연결은 먼저 기존 구독과 자동 연결 요청을 정리하고 `autoConnect=false`, 제한 10초로 연결한다. GATT 133과 257만 다시 시도하고 최대 3회, 대기는 1초와 2초다(`gatt_retry.dart:12-31`). 다른 오류는 바로 실패한다. |
| KB-C15 | `services/ble_service.dart` | 연결 뒤 순서: 끊김 감시 → Android에서 MTU 512 요청(실패하면 현재 값 사용) → 86 미만이면 연결 거부와 `lastError` 기록 → 서비스 탐색 1회와 캐릭터리스틱 캐시 → 오디오 캐릭터리스틱이 없으면 실패 → 버튼이 있으면 구독 → connected. 오디오는 세션이 시작할 때만 구독한다. |
| KB-C16 | `services/ble_service.dart`, `services/ble/connection_ownership.dart` | 저장된 기기는 `autoConnect=true`로 요청만 걸고 어댑터를 10초까지 기다린다. 반환값은 연결 여부가 아니라 요청을 걸었는지다. 걸어 둔 동안 상태는 disconnected다. 이미 연결됐거나 다른 연결을 설정 중이면 걸지 않는다. 명시적 해제와 수동 연결은 요청을 취소한다. |
| KB-C17 | `services/ble_service.dart`, `services/ble/connection_ownership.dart` | 서비스는 연결을 하나만 가진다. 실패한 시도는 자기가 소유자이거나 소유자가 없을 때만 공용 상태를 초기화한다. 다른 기기가 소유자면 자기 링크만 놓는다. |
| KB-C18 | `services/ble/reconnect_backoff.dart` | 재연결 간격은 5, 10, 20, 40, 60초(상한)이고 ±10% 지터를 준다(`:20-24`). 연결되면 초기화한다. |
| KB-C19 | `services/ble_service.dart` | 스트리밍 중 연결 우선순위는 high, 멈추면 balanced다. 실패해도 오디오를 막지 않는다. 마이크 게인과 LED는 0–100 한 바이트로 자른다. 햅틱은 1(20ms), 2(50ms), 3(500ms)이다. 읽기 실패는 null이다. 오디오 패킷 길이 변화는 스트림당 5번까지, 패킷 수는 1,000개마다 기록한다. |
| KB-C20 | `device/omi_device.dart`, `device/omi_storage.dart`, `device/omi_ble_device.dart` | 세션은 전송 방식을 모르는 기기 인터페이스만 쓴다. 저장소 객체는 항상 있고 `list()`가 빈 목록이면 SD 미지원이다. 목록은 `[전체 바이트, 오프셋]`이다. 기본 파일 번호는 1이고 읽기 명령은 0, 삭제는 1이다. |
| KB-C21 | `device/device_manager.dart` | 오디오·버튼·배터리 스트림은 재연결해도 구독이 유지된다. 전달은 동기라 오디오와 버튼의 순서를 바꾸지 않는다. 같은 기기의 중복 connected 이벤트는 무시한다. 사용자 연결이 성공했을 때만 기기 ID와 이름을 저장하고, 이름은 스캔 이름을 먼저 쓴다. |
| KB-C22 | `device/ble_session_capture.dart`, `device/fake_omi_device.dart` | 캡처 파일은 JSONL이고 한 줄은 `{"t": 시작부터 ms, "ch": "audio"\|"button"\|"battery"\|"storage", "b": base64 원본 바이트}`다. 빈 줄과 깨진 줄은 건너뛴다. 캡처 실패가 연결을 끊지 않는다. 재생기는 오디오와 저장소 이벤트를 각 스트림이 시작된 뒤에만 낸다. |

### audio

| ID | 파일 | 동작 계약 |
|----|------|-----------|
| KB-C23 | `audio/audio_source.dart`, `audio/omi_audio_source.dart` | 청크는 바이트, 인코딩(opus·pcm16), 수신 시각을 가진다. 소스는 멈춘 뒤 다시 시작할 수 있고 동기로 낸다. 패킷 번호는 uint16이고 65535 다음은 0이다. 건너뛰면 공백 수를 세고 로그는 5번까지만 남긴다. |
| KB-C24 | `audio/audio_routing.dart` | 인코딩이 같으면 그대로 보낸다. opus를 pcm16 백엔드에 보낼 때는 디코드한다. pcm16을 opus 백엔드에 보내는 조합은 버린다. |
| KB-C25 | `audio/opus_decoder.dart`, `services/opus_decoder_service.dart` | 16 kHz mono로 디코드해 PCM16 LE를 낸다. 네이티브 라이브러리는 프로세스에서 한 번만 연다. 디코드에 실패한 프레임은 버리고 계속한다. |
| KB-C26 | `audio/phone_mic_source.dart`, `audio/mic_recorder.dart`, `services/mic_service.dart` | 폰 마이크는 PCM16, 16 kHz, mono다. 시작 실패는 준비 단계에서 예외로 드러난다. 이미 녹음 중이면 시작은 아무 일도 하지 않는다. |
| KB-C27 | `audio/wav.dart` | 쓰기는 44바이트 표준 헤더, 16 kHz mono 16비트다. 읽기는 청크를 차례로 훑고 홀수 크기 뒤 패딩 1바이트를 건너뛴다. `data` 크기가 파일보다 크면 있는 만큼 쓴다. PCM(태그 1)이 아니거나 `fmt `·`data`가 없으면 이유를 담은 예외다. |

### session, 마무리 큐

| ID | 파일 | 동작 계약 |
|----|------|-----------|
| KB-C28 | `session/session_state.dart`, `session/recording_session.dart` | 상태는 idle, listening, holdToAsk, answering, finalizing이다. finalizing은 순간 상태이며 원래 상태(listening 또는 holdToAsk)로 돌아가고, 정지 중이면 idle로 간다. idle이 아닐 때 시작하면 오류다. |
| KB-C29 | `session/recording_session.dart` | 시작 순서: 전사기 생성 → 조각·오류 구독 → 전사기 시작 → 전송 열기 → (opus면) 디코더 준비 → 소스 구독 → 새 대화 → listening. 어느 단계든 실패하면 연 것을 모두 닫고 idle로 남으며 예외를 다시 던진다. 연 적 없는 전송은 닫지 않는다. |
| KB-C30 | `session/recording_session.dart`, `session/silence_detector.dart` | 조각이 올 때마다 침묵 타이머를 2분으로 다시 건다(`silence_detector.dart:30`). 조각이 하나도 없으면 타이머가 걸리지 않는다. 만료되면 대화를 저장하고 바로 새 대화를 연다. 저장을 기다리는 동안에도 듣기는 멈추지 않는다. |
| KB-C31 | `session/button_handler.dart` | 싱글탭은 질문 시작·종료 토글, 더블탭은 즉시 저장이다. 나머지는 무시한다. 앞 명령이 끝날 때까지 새 이벤트를 버리며, 이 구간에는 LLM 답변 대기가 포함된다. |
| KB-C32 | `session/recording_session.dart` | 더블탭: 폰과 기기에 long 햅틱, 조각이 없으면 "저장할 대화 없음" 알림, 있으면 알림 뒤 저장한다. 질문 중에 저장해도 질문은 이어진다. 햅틱과 알림은 저장을 막지 않는다. |
| KB-C33 | `session/recording_session.dart` | 질문 시작은 medium, 종료는 short 햅틱이다. idle에서 싱글탭하면 먼저 녹음을 시작하고, 실패하면 idle에 남는다. 종료 탭 뒤 1.5초를 더 기다려 꼬리 조각을 받는다(`:155`). 질문 조각은 대화에도 들어간다. 빈 질문은 LLM을 부르지 않고 안내한다. 답변 중 들어온 오디오는 버린다. 실패해도 listening으로 돌아온다. 도중에 세션이 끝났으면 상태를 되살리지 않는다. 질문과 답은 채팅 기록에도 남긴다. |
| KB-C34 | `session/recording_session.dart` | `pcmTap`이 걸려 있으면 디코드한 PCM을 그쪽으로만 보내고 전사기에는 보내지 않는다(설정 화면의 오디오 시험). |
| KB-C35 | `session/conversation_finalizer.dart` | 순서: 제목이 비었으면 `Conversation YYYY-MM-DD HH:MM`을 넣음 → DB 저장 → 목록 갱신 → 요약 대기열 등록. 대기열 등록 실패는 대화 저장을 되돌리지 않는다. 실시간과 SD 가져오기가 같은 경로를 쓴다. |
| KB-C36 | `session/conversation_finalizer.dart` | 결과 반영: 대화가 지워졌으면 조용히 끝낸다. trim한 제목이 비어 있지 않으면 바꾸고 요약을 저장한다. 메모리와 태스크는 비슷한 것이 없을 때만 새로 만든다. 기한이 있는 태스크는 리마인더를 건다. 실패는 큐로 올린다. |
| KB-C37 | `services/finalization_queue.dart` | 대화마다 활성 대기 행은 하나다. 보류된 행은 새 등록 때 지우고 새로 만든다. 실패 n회 뒤 대기는 30초×2^n, 상한 30분이라 60, 120, 240, 480, 960, 1800초다(`:35-52`). 최대 10회다(`:130`). |
| KB-C38 | `services/finalization_queue.dart` | 429, 5xx, 소켓·시간 초과·HTTP 전송 오류는 재시도한다. 그 밖은 바로 `attempts=10`으로 보류한다. 60초마다, 그리고 네트워크가 돌아올 때 처리한다. 한 번에 하나의 처리만 돈다. 한 행의 실패가 다른 행을 막지 않는다. LLM 클라이언트는 시도마다 새로 만들어 최신 설정을 쓴다. |

### SD 카드

| ID | 파일 | 동작 계약 |
|----|------|-----------|
| KB-C39 | `services/sdcard_sync_service.dart` | 대기 데이터: 전체가 0 이하이거나 오프셋이 전체보다 크면 없음이다. 길이(초)는 `(전체-오프셋)/프레임 바이트/fps`이고 10초 미만이면 없음으로 본다(`:211-220`). 시작 시각은 `현재 - 길이`로 추정한다. |
| KB-C40 | `services/sdcard_sync_service.dart`, `services/sdcard_transfer.dart` | 순서: 스트림 구독 → 읽기 명령(현재 오프셋) → 5초 안에 첫 데이터 → 완료 코드 100 → 파일 저장 → 기기 삭제 명령. 전체 제한은 `길이 + 60초`다. 실패하면 정지 명령을 보내고 기기 데이터를 지우지 않는다. |
| KB-C41 | `services/sdcard_transfer.dart` | 진행량은 83바이트 패킷에 80, 440바이트 패킷에 440을 더한다. 진행률은 0–1로 자르고 줄지 않는다. 남은 시간은 `round(경과초/진행률×(1-진행률))`이고 경과나 진행률이 0이면 없다. |
| KB-C42 | `services/sdcard_sync_service.dart` | 취소는 실패로 알리지 않는다. 정지 명령을 보내고 구독을 정리하며 대기 중인 전송을 바로 끝낸다. 취소된 전송의 뒤늦은 처리는 새 전송에 영향을 주지 않는다. |
| KB-C43 | `services/sdcard_sync_service.dart` | 파일은 `<앱 지원 디렉터리>/sdcard/sdcard_audio_{codec}_16000_1_{unix초}.bin`이고 내용은 `[길이 int32 LE][프레임]` 반복이다. 목록은 수정 시각 내림차순이다. |
| KB-C44 | `session/sdcard_import.dart` | 길이가 0 이하이거나 파일 끝을 넘으면 거기서 멈추고 앞부분을 쓴다. 녹음 시각은 파일 이름의 unix 초(9–11자리), 없으면 수정 시각이다. `opus`가 이름에 든 파일만 받는다. 텍스트가 없으면 예외라서 원본이 남는다. 제목은 `SD Card Recording`이다. 조각의 벽시계는 녹음 시각에 상대 초를 더해 다시 계산한다. 임시 WAV는 항상 지운다. |

### data

| ID | 파일 | 동작 계약 |
|----|------|-----------|
| KB-C45 | `data/db.dart` | 파일 `libreomi.db`, 스키마 v6. `conversations(id PK, created_at NOT NULL, title, summary, transcript)`: `transcript`는 조각 배열 JSON 문자열. `memories(id PK, content NOT NULL, category NOT NULL, created_at NOT NULL, source_conversation_id)`. |
| KB-C46 | `data/db.dart` | `tasks(id PK, title NOT NULL, description, due_date, created_at NOT NULL, source_conversation_id, is_completed NOT NULL DEFAULT 0, notification_id)`. `chat_messages(id PK, conversation_id, text NOT NULL, is_user NOT NULL, created_at NOT NULL, seq)`. `pending_finalizations(id PK, conversation_id, transcript, attempts DEFAULT 0, next_attempt_at, last_error, created_at)`. 시각은 모두 epoch ms다. 외래 키와 보조 인덱스는 없다. |
| KB-C47 | `data/db.dart` | 마이그레이션: v2 memories, v3 tasks, v4 pending_finalizations, v5 chat_messages와 `notification_id` 채움, v6 `seq=rowid`. 각 단계는 다시 돌려도 안전하다. A-7에 따라 새 앱은 이 파일을 이어받지 않으므로 마이그레이션 코드는 옮기지 않아도 된다. |
| KB-C48 | `data/conversation_repo.dart`, `data/memory_repo.dart`, `data/task_repo.dart` | 저장은 ID 기준 덮어쓰기다. 정렬과 기본 한도: 대화 `created_at DESC` 50건, 메모리 `created_at DESC` 100건, 태스크 `is_completed ASC, due_date ASC, created_at DESC` 100건. SQLite라서 기한 없는 태스크가 기한 있는 것보다 앞선다. |
| KB-C49 | `data/memory_repo.dart`, `data/task_repo.dart` | 중복 판정: 소문자로 바꾸고 trim한 뒤 같거나 한쪽이 다른 쪽을 포함하면 중복이다. 태스크는 미완료만 비교한다. |
| KB-C50 | `data/conversation_repo.dart` | 채팅 맥락은 최근 10건을 `--- Conversation from {현지 시각} ---`, `Title:`, `Summary:`, `Transcript:` 블록으로 만들어 빈 줄로 잇는다(`:59-72`). |
| KB-C51 | `data/chat_repo.dart` | 채팅은 `seq`로 정렬하고 최신 500건을 오래된 것부터 돌려준다. `seq`는 트랜잭션 안에서 최댓값+1이다. 같은 ID를 다시 저장하면 기존 `seq`를 유지한다. |
| KB-C52 | `data/finalization_repo.dart` | 처리 대상은 `attempts < 최대` 이고 `next_attempt_at <= 현재`이며 `next_attempt_at, created_at` 오름차순이다. 다음 시각을 주지 않으면 기존 값을 유지한다. |
| KB-C53 | `data/export_import.dart` | 내보내기 v1 최상위 키: `format_version`(1), `app_version`, `exported_at`(ISO 8601), `conversations`, `memories`, `tasks`, `chat_messages`. 행은 DB 열 그대로이고 대화의 `transcript`는 문자열로 든 JSON이다. 대화·메모리·태스크는 `created_at, id`, 채팅은 `seq, created_at, id` 오름차순이다. 대기열과 설정은 넣지 않는다. 파일 이름은 `libreomi-export-YYYYMMDD-HHMM.json`이다. |
| KB-C54 | `data/export_import.dart` | 가져오기는 한 트랜잭션이다. merge는 ID로 추가·덮어쓰기, replace는 네 테이블을 비우고 넣는다. `format_version`이 없으면 1로 읽고 모르는 버전은 거부한다. 네 키가 모두 없거나 값이 배열이 아니면 문서 전체를 거부한다. 잘못된 행은 건너뛰고 세며 이유는 10건까지 남긴다. |
| KB-C55 | `data/export_import.dart` | 필수 값: 모든 행의 `id`와 `created_at`, 메모리 `content`, 태스크 `title`. `transcript`가 문자열이 아니면 `segments` 배열을 받고, 둘 다 없으면 빈 값이다. `notification_id`가 없으면 KB-C01의 식으로 만든다. merge에서 새 채팅은 기존 기록 뒤에 놓고 이미 있는 ID는 자리를 유지한다. |

### LLM

| ID | 파일 | 동작 계약 |
|----|------|-----------|
| KB-C56 | `intelligence/llm_client.dart` | 인터페이스는 `summarize(전사, 현재 시각)`과 `chat(질문, 맥락)` 둘이다. 결과는 제목, 요약, 메모리 문자열 목록, 태스크(제목, 설명, 기한)다. 실패는 재시도 가능과 불가능 두 가지다. 제목이 비면 `Untitled Conversation`, 제목 없는 태스크는 버리고, 읽을 수 없는 기한은 null이다. |
| KB-C57 | `intelligence/openai_client.dart` | 429와 500 이상, 소켓·시간 초과·HTTP 전송 오류는 재시도 가능이다. 다른 상태 코드와 형식 오류는 재시도 불가다. |
| KB-C58 | `services/llm_endpoint.dart` | 기본 주소는 `https://api.openai.com/v1`이다. 앞뒤 공백과 끝 슬래시를 떼고 `/v1`은 붙이거나 떼지 않는다. 경로는 `/chat/completions`, `/models`다. 프리셋은 openai, openrouter, ollama, custom이다(`:50-88`). 모델 이름은 옮기지 말고 RW-03 결과를 쓴다. |
| KB-C59 | `services/openai_service.dart` | 요청은 `Authorization: Bearer`와 JSON이다. 채팅은 `max_tokens` 1000, 요약은 700이고 `response_format: json_object`를 붙인다. 요약이 400, 404, 415, 422로 거부되면 `response_format`을 빼고 한 번 더 보낸다(`:42`). |
| KB-C60 | `services/openai_service.dart` | 요약 프롬프트(`:151-197`): 시스템 메시지에 현재 시각(`YYYY-MM-DD HH:MM`), JSON 형식 예시, 추출 규칙을 넣고 사용자 메시지는 `Analyze this conversation:` 뒤에 전사문이다. 형식은 `{title, summary, memories: [문자열], tasks: [{title, due_date: ISO 8601 또는 null}]}`다. 메모리는 오래 기억할 이름·취향·개인 정보만, 태스크는 할 일과 약속이다. "tonight"은 18시, "tomorrow morning"은 다음 날 9시로 추정한다. 없으면 빈 배열이다. |
| KB-C61 | `services/llm_endpoint.dart`, `services/openai_service.dart` | 응답이 순수 JSON이 아니면 첫 `{`부터 짝이 맞는 객체를 찾는다. 코드 펜스, 앞 문장, 문자열 안의 중괄호와 이스케이프를 처리한다. |
| KB-C62 | `services/openai_service.dart` | 채팅 시스템 프롬프트는 일반 비서 역할 뒤에 맥락을 붙인다(`:94-103`). 사용량은 `usage.prompt_tokens`, `usage.completion_tokens`로 집계하고 형식이 이상하면 0으로 본다. 연결 시험은 `/models`를 조회하고 예외를 던지지 않으며 오류 본문을 200자까지 보여 준다. |

### 전사

| ID | 파일 | 동작 계약 |
|----|------|-----------|
| KB-C63 | `transcription/transcriber.dart` | 실시간 전사기는 한 번만 쓴다. 받는 인코딩을 밝히고 조각과 오류를 스트림으로 낸다. 시작 전과 정지 뒤의 입력은 무시한다. 파일 전사기는 16 kHz mono PCM16 WAV를 받아 조각 목록을 돌려준다. |
| KB-C64 | `services/deepgram_service.dart`, `transcription/deepgram_streaming.dart` | `wss://api.deepgram.com/v1/listen`에 `model`, `language`, `punctuate=true`, `diarize=true`, `sample_rate=16000`, `encoding`, `channels=1`을 붙인다. 인증은 서브프로토콜 `token, <키>`다. Omi는 opus 프레임 그대로, 마이크는 `linear16`이다. 중간 결과는 요청하지 않는다. |
| KB-C65 | `services/deepgram/deepgram_parser.dart` | `type`이 `Results`면 `channel.alternatives[0].words`를 화자별로 묶어 화자마다 조각 하나를 만든다. 순서는 화자가 처음 나온 순서, 시간은 첫 단어 `start`와 마지막 단어 `end`, 화자가 없으면 0이다. 조각에 벽시계는 없다. `is_final`인 결과의 `duration/60`만 사용량에 더한다. |
| KB-C66 | `transcription/deepgram_prerecorded.dart` | `POST https://api.deepgram.com/v1/listen`, `Authorization: Token <키>`, `Content-Type: audio/wav`. 2xx가 아니거나 JSON 객체가 아니면 예외(본문은 200자까지)다. 말이 없으면 빈 목록이다. 사용량은 `metadata.duration/60`이다. 단어 묶는 규칙은 KB-C65와 같다. |
| KB-C67 | `transcription/isolate_channel.dart` | 워커에는 요청·응답과 단방향 알림이 있고 메시지는 한 번에 하나씩 도착 순서로 처리한다. 결과 이벤트는 그 요청의 응답보다 먼저 도착한다. 알림 처리 오류는 이벤트로, 워커가 죽으면 스트림 오류로 알리고 대기 중인 요청은 실패시킨다. 닫을 때 2초까지 기다린다. |
| KB-C68 | `transcription/sherpa_worker.dart`, `transcription/sherpa_streaming.dart` | 스트리밍 인식: 스레드 2개, 끝점 감지 사용, greedy 디코딩. 끝점 규칙은 플러그인 1.12.19 기본값(침묵 2.4초, 1.2초, 최대 20초)이다. 끝점마다 결과를 내고 초기화하며 빈 텍스트는 내지 않는다. `startAt`은 발화 첫 청크의 시각, `endAt`은 끝점을 만든 청크의 끝이다. `startTime`·`endTime`은 발화 기준 초다. 화자는 항상 0이다. |
| KB-C69 | `transcription/vad.dart` | Silero VAD: 임계값 0.5, 최소 침묵 0.5초, 최소 발화 0.25초, 창 512, 최대 발화 20초, 스레드 1, 버퍼 30초(`:26-37`). 버퍼는 최대 발화보다 커야 한다. |
| KB-C70 | `transcription/offline_worker.dart`, `transcription/offline_batch.dart` | VAD가 자른 발화마다 인식기를 한 번 부른다. 타이머로 자르지 않는다. 한 발화에서 오류가 나도 다음 발화를 처리한다. 시간은 세션 첫 청크 시각에 샘플 위치를 더해 구한다. 정지와 flush는 진행 중인 발화를 내보낸다. Whisper는 언어를 지정하고 `task=transcribe`, SenseVoice는 지원 언어가 아니면 `auto`, 역정규화(ITN)를 켠다. |
| KB-C71 | `transcription/offline_file_transcriber.dart` | 파일 전사는 두 온디바이스 모드 모두 오프라인 인식기를 쓴다. 16 kHz mono 16비트가 아니면 거부한다. 32,000바이트(1초)씩 넣고 flush한 뒤 정지한다. |
| KB-C72 | `transcription/model_catalog.dart` | 모델 목록과 크기는 `:126-258`에 있다: 스트리밍 Zipformer 영어·한국어, Whisper tiny·base, SenseVoice int8, Silero VAD. 기본 오프라인 모델은 Whisper tiny다. 온디바이스 언어는 en, ko이고 모르는 값은 en, 모르는 모델 ID는 기본 모델로 바꾼다. 목록 자체는 RW-03 결과로 대체한다. |
| KB-C73 | `transcription/model_store.dart` | 위치는 `<앱 지원 디렉터리>/models/<id>/`다. 단계는 다운로드 → 압축 해제 → 검증 → 완료다. `.tmp/<id>`와 `.staging-<id>`에서 작업하고 필요한 파일만 꺼낸다. 필요한 파일이 모두 있고 비어 있지 않으면 설치된 것으로 본다. 검증을 통과한 뒤에만 기존 모델을 바꾼다. 취소하거나 실패하면 기존 모델이 남고 임시 파일을 지운다. 서로 다른 모델은 동시에 받을 수 있다. 최상위 폴더 밖 경로와 `..`가 든 항목은 풀지 않는다. 목록에 없는 폴더도 보여 주고 지울 수 있다. |

## 결함과 구조 문제

심각도: 높음은 데이터 유실이나 핵심 기능 정지, 중간은 결과 오류나 복구 불가, 낮음은 정리 대상이다.

### 데이터 유실과 세션 정지

| ID | 위치 | 문제와 근거 | 심각도 | 처리 방침 |
|----|------|-------------|--------|-----------|
| DF-C01 | `session/recording_session.dart:311-326`, `:676-686` | 정지할 때 대화를 먼저 저장하고, 조각 구독을 끊은 뒤 전사기를 멈춘다. 온디바이스 전사기는 정지할 때 마지막 발화를 내보내므로(`sherpa_worker.dart:259`, `offline_worker.dart:363`) 그 발화가 항상 버려진다. BLE가 끊길 때도 같은 경로다. 재현함: 정지 시 `tail`을 내는 전사기로 돌리면 저장된 조각은 앞의 하나뿐이다. | 높음 | Flutter에서 지금 수정 |
| DF-C02 | `services/deepgram_service.dart:81-92`, `:134-137`; `session/recording_session.dart:283-285` | WebSocket이 닫히면 `_isConnected`만 false가 되고 이후 오디오를 조용히 버린다. 재연결, KeepAlive, 버퍼가 없고 정상 종료(`onDone`)는 오류도 알리지 않는다. 세션은 오류를 로그로만 남겨 화면은 계속 듣는 중이다. 네트워크가 한 번 바뀌면 그 세션의 나머지가 전사되지 않는다. 코드 확인. | 높음 | Flutter에서 지금 수정 |
| DF-C03 | `services/sdcard_sync_service.dart:316-319`, `:392-402`; `services/sdcard_transfer.dart:148-150` | 완료 코드를 받으면 받은 양을 확인하지 않고 기기 데이터를 지운다. 모르는 길이의 패킷도 세거나 알리지 않고 버린다. 재현함: 400,000바이트 중 프레임 하나와 모르는 패킷 하나만 보내고 완료를 보내면 성공으로 끝나고 삭제 명령이 나간다. | 높음 | Flutter에서 지금 수정 |
| DF-C04 | `services/ble_service.dart:807-828`; `services/sdcard_sync_service.dart:209`, `:503`; `session/sdcard_import.dart:211-223` | 코덱 읽기가 실패하거나 모르는 ID면 pcm8로 간주한다. 그 상태로 SD를 동기화하면 opus 데이터가 `pcm8` 이름으로 저장되고 기기에서는 지워진다. 가져오기는 pcm8을 항상 거부하므로 앱 안에서 복구할 수 없다. 파일 이름과 삭제는 재현함(DF-C03과 같은 시험), 거부는 코드 확인. | 높음 | Flutter에서 지금 수정 |
| DF-C05 | `transcription/offline_file_transcriber.dart:155-173`, `:223-236` | 일부 발화의 디코드가 실패해도 조각이 하나라도 있으면 성공을 돌려준다. 워커가 죽는 스트림 오류는 처리기가 없고, 뒤이은 flush와 stop은 예외를 삼킨다. 호출자는 성공이면 원본 `.bin`을 지운다(`controllers/sdcard_controller.dart`의 `processFile`). 재현함: 워커 오류가 있어도 조각 1개로 정상 반환한다. | 높음 | Flutter에서 지금 수정 |
| DF-C06 | `services/openai_service.dart:69-83`; `services/finalization_queue.dart:186-211`; `session/recording_session.dart:450-460`, `:532` | LLM 호출에 시간 제한이 없다. 응답이 오지 않으면 질문 중인 세션은 answering에 머물며 오디오를 계속 버리고 버튼도 막힌다. 요약 큐는 `_draining`이 풀리지 않아 재시작할 때까지 멈춘다. 코드 확인. | 높음 | Flutter에서 지금 수정 |
| DF-C07 | `session/recording_session.dart:604-631`, `:311-326`; `session/conversation_finalizer.dart:86-89` | 저장 전에 메모리의 대화를 비운다. DB 저장이 실패하면 대화를 되찾을 수 없다. 정지 중이면 정리 단계도 건너뛰어 전사기와 전송이 열린 채 남고, 컨트롤러의 `_isListening`이 true로 남아 다시 시작할 수 없다. 목록 갱신 콜백이 던져도 같고, 이때는 요약 등록도 빠진다. 재현함: DB 오류 뒤 상태 idle, 대화 없음, 전사기 미정지. | 높음 | 재작성에 반영 |
| DF-C08 | `session/recording_session.dart:200`, `:503-516` | 진행 중인 대화는 메모리에만 있다. 2분 침묵이나 정지 전에 프로세스가 죽으면 그때까지의 조각을 모두 잃는다. 쉬지 않고 말하면 대화 길이에 상한이 없다. 새 코어는 조각이 올 때마다 저장하고 시작할 때 미완료 대화를 마무리한다. 코드 확인. | 높음 | 재작성에 반영 |
| DF-C09 | `session/recording_session.dart:261-312`; `controllers/session_controller.dart:603-604`; `controllers/device_controller.dart`의 connected 처리 | 시작이 끝날 때까지 상태가 idle이라 그 사이의 정지는 무시된다. 모델을 여는 동안 기기가 끊기면 세션은 끊긴 기기로 listening이 된다. 다시 연결돼도 이미 듣는 중으로 보고 새 링크의 오디오를 켜지 않는다. 앞부분은 재현함(시작 중 정지 뒤 상태가 listening), 재연결 부분은 코드 확인. | 중간 | 재작성에 반영 |
| DF-C10 | `services/ble_service.dart:650-680` | 오디오 구독이 실패하거나 캐릭터리스틱이 없어도 정상 반환한다. 세션은 오디오 없이 listening이 된다. 오류를 올려 KB-C29의 되돌리기를 타게 해야 한다. 코드 확인. | 중간 | 재작성에 반영 |
| DF-C11 | `device/omi_gatt.dart:416` | 440바이트 패킷의 마지막 레코드가 끝에 정확히 닿으면 버린다. 이후 기기 데이터를 지우므로 그 프레임은 잃는다. 기존 테스트가 이 동작을 고정하고 있다. 83바이트 패킷은 `len`이 80이면 79바이트로 잘려 프레임이 깨진다. 실제 펌웨어의 레코드 배치는 부록 B-1의 덤프로 확인한다. | 중간 | 재작성에 반영 |
| DF-C12 | `services/sdcard_sync_service.dart:247-265`, `:291-355`, `:539-551` | 구독 시작을 기다리는 동안 취소하면, 취소 처리가 끝난 뒤 읽기 명령을 보낸다. 정지 명령은 그 전에 나가 기기는 듣는 곳 없이 전송한다. 취소 오류도 처리되지 않은 비동기 오류가 된다. 재현함: `startStream, stopRead, stopStream, startRead` 순서. 또 진행 중 표시를 대기 데이터 조회 뒤에 세워 연속 호출이 동시에 들어갈 수 있다(코드 확인). | 중간 | 재작성에 반영 |
| DF-C13 | `services/sdcard_sync_service.dart:357-379`, `services/sdcard_transfer.dart:52` | 프레임을 완료까지 메모리에만 쌓고 재개가 없다. 전송 중 끊기면 처음부터 다시 받는다. 첫 데이터 뒤에 멈추면 `길이+60초`가 지나야 알며, 1시간 녹음이면 약 61분이다. 새 코어는 받는 대로 파일에 쓰고 무응답 제한과 오프셋 재개를 둔다. 코드 확인. | 중간 | 재작성에 반영 |
| DF-C14 | `services/sdcard_sync_service.dart:526-536`; `session/sdcard_import.dart:196-207` | 기기 삭제가 실패(false)해도 성공으로 끝나 다음 동기화에서 같은 녹음을 다시 받는다. 가져오기는 매번 새 ID를 만들어 대화가 중복된다. 저장과 `.bin` 삭제 사이에 앱이 죽어도 같다. 파일 이름이나 내용 해시로 중복을 막아야 한다. 코드 확인. | 중간 | 재작성에 반영 |
| DF-C15 | `session/sdcard_import.dart:156-177`; `services/sdcard_sync_service.dart:570-608`; `transcription/offline_file_transcriber.dart:182-199` | 이슈 #74. `.bin`, PCM, WAV를 전부 메모리에 올린다. 1시간 opus를 계산하면 `.bin` 약 30MB, PCM과 WAV 사본 각 약 115MB이고, 온디바이스 전사는 WAV를 다시 읽어 모든 청크를 워커 큐에 넣는다. `readAudioFile`은 프레임 경계를 없애 디코드할 수 없는 데이터를 돌려주며 `lib/`에서 부르는 곳이 없다. 프레임 단위 디코드와 큐 상한이 필요하다. 코드 확인, 실측 없음. | 중간 | 재작성에 반영 |

### LLM과 요약

| ID | 위치 | 문제와 근거 | 심각도 | 처리 방침 |
|----|------|-------------|--------|-----------|
| DF-C16 | `services/finalization_queue.dart:213-224`, `:291-302` | 재시도 불가로 분류되면 바로 보류된다. 보류 목록을 읽는 함수는 부르는 곳이 없고 수동 재시도도 없다. 키가 틀려 401이 나면 키를 고쳐도 그 대화는 요약되지 않는다. DB 오류처럼 일시적인 반영 실패와 한 번의 깨진 JSON도 바로 보류된다. 코드 확인. | 높음 | 재작성에 반영 |
| DF-C17 | `controllers/session_controller.dart`의 `_enqueueFinalization`; `session/conversation_finalizer.dart:94-98` | LLM 키가 없으면 대기열에 넣지 않고, 등록에 실패하면 로그만 남긴다. 나중에 키를 넣어도 요약되지 않은 대화를 찾는 과정이 없다. 요약 상태를 대화에 저장해야 한다. 코드 확인. | 중간 | 재작성에 반영 |
| DF-C18 | `intelligence/llm_client.dart:50`; `services/openai_service.dart:257` | `memories`에 문자열이 아닌 항목이 있으면 반영 도중 타입 오류가 난다. 제목은 저장된 뒤라 태스크가 하나도 만들어지지 않고 작업은 보류된다. 재현함: `_TypeError`, 제목 반영됨, 태스크 0건. | 중간 | 재작성에 반영 |
| DF-C19 | `session/conversation_finalizer.dart:122-182` | 제목, 메모리, 태스크, 리마인더를 한 트랜잭션으로 쓰지 않는다. 리마인더 예약이 던지면 뒤의 태스크가 빠지고 작업이 보류된다. 코드 확인. | 중간 | 재작성에 반영 |
| DF-C20 | `services/openai_service.dart:93-104`; `session/recording_session.dart:474-477` | 질문용 시스템 지시문을 `context`로 넘겨 프롬프트 안에 "사용자의 최근 대화 기록"으로 들어간다. 실제 대화 내용은 전달되지 않는다. 시스템 지시와 맥락을 인터페이스에서 나눈다. 코드 확인. | 중간 | 재작성에 반영 |
| DF-C21 | `services/openai_service.dart:151-191`; `data/conversation_repo.dart:59-72` | 전사문 길이 제한과 분할이 없다. 요약 출력은 700토큰으로 고정돼 잘리면 JSON을 읽지 못해 보류된다. 채팅 맥락은 전사문 10건 전체다. 작은 온디바이스 모델에서 더 문제가 된다. 코드 확인. | 중간 | 재작성에 반영 |
| DF-C22 | `services/openai_service.dart:159-184` | 프롬프트가 영어 고정이고 출력 언어를 지정하지 않는다. 한국어 대화의 제목과 요약이 어느 언어로 나올지 정해지지 않는다(A-5). 코드 확인. | 중간 | 재작성에 반영 |
| DF-C23 | `session/conversation_finalizer.dart:82-83`; `intelligence/llm_client.dart:44`; `services/openai_service.dart:255`; `session/sdcard_import.dart:29`; `session/recording_session.dart:383-486` | 기본 제목 세 가지와 알림 문구가 영어로 고정돼 있다. 일부는 DB에 저장된다. 코어는 빈 제목이나 종류를 저장하고 화면이 문구를 정한다. 코드 확인. | 낮음 | 재작성에 반영 |
| DF-C24 | `intelligence/openai_client.dart`, `services/openai_service.dart`, `services/deepgram_service.dart` | LLM은 OpenAI 호환 한 종류, 클라우드 전사는 Deepgram 한 곳뿐이다. 온디바이스 LLM이 없다. LLM 서비스가 설정과 사용량 집계를 직접 참조한다(`openai_service.dart:65`, `:292`). 코드 확인. | 중간 | 재작성에 반영 |
| DF-C25 | `controllers/library_controller.dart`의 `deleteConversation`; `services/finalization_queue.dart:186-205` | 대화를 지워도 대기 행과 그 안의 전사문이 남는다. 이후 처리 때 지운 대화의 전사문이 LLM 업체로 전송된다. 코드 확인. | 중간 | 재작성에 반영 |

### 전사

| ID | 위치 | 문제와 근거 | 심각도 | 처리 방침 |
|----|------|-------------|--------|-----------|
| DF-C26 | `services/deepgram/deepgram_parser.dart:81-87`, `:115` | `punctuate=true`를 요청하지만 단어의 `word`만 이어 붙인다. `transcript`는 비었는지만 보고 `punctuated_word`는 저장소 어디에서도 읽지 않아 구두점이 사라진다. 실시간과 파일 경로가 같다. 코드 확인. | 중간 | 재작성에 반영 |
| DF-C27 | `services/deepgram/deepgram_parser.dart:97-128` | 한 결과에서 화자가 A, B, A로 바뀌면 A의 말이 하나로 합쳐져 순서가 사라진다. 기존 테스트가 이 동작을 고정한다. 화자가 바뀔 때마다 조각을 나눈다. 코드 확인. | 중간 | 재작성에 반영 |
| DF-C28 | `transcription/sherpa_worker.dart:68-73`, `transcription/offline_worker.dart:229-232`, `services/deepgram/deepgram_parser.dart:116` | `start`·`end`의 기준이 다르다: 스트리밍 sherpa는 발화, 오프라인은 세션, Deepgram은 소켓 연결 기준이다. Deepgram 조각에는 벽시계도 없다. 백엔드 계약에서 기준을 하나로 정한다. 코드 확인. | 중간 | 재작성에 반영 |
| DF-C29 | `session/recording_session.dart:283-285`; `transcription/sherpa_streaming.dart:149-151`; `transcription/offline_batch.dart:194-196` | 온디바이스 워커가 죽어도 세션은 로그만 남기고 listening을 유지한다. 전사기 상태(정상, 재연결 중, 실패)를 세션 상태로 올려야 한다. DF-C02의 온디바이스 쪽이다. 코드 확인. | 중간 | 재작성에 반영 |
| DF-C30 | `transcription/sherpa_worker.dart:477-489`, `transcription/offline_worker.dart:528-541` | 워커 입력 큐에 상한이 없다. 디코드가 실시간보다 느리면 초당 32kB씩 쌓이고 밀린 정도를 알 수 없다. 코드 확인. | 중간 | 재작성에 반영 |
| DF-C31 | `audio/omi_audio_source.dart:83-95`, `services/opus_decoder_service.dart:48-69` | 패킷이 빠지거나 디코드에 실패하면 그 시간을 채우지 않아 이후 시간이 당겨진다. 공백 수(`gapCount`)는 읽는 곳이 없다. 디코드 오류 로그는 프레임마다 나온다. 코드 확인. | 낮음 | 재작성에 반영 |
| DF-C32 | `services/mic_service.dart:59-64`, `audio/phone_mic_source.dart:53`, `session/recording_session.dart:299` | 마이크 스트림이 오류나 종료로 끊겨도 로그만 남고 녹음 중 상태가 유지된다. 세션도 소스 오류 처리기를 달지 않는다. 코드 확인. | 중간 | 재작성에 반영 |
| DF-C33 | `controllers/session_controller.dart`의 `startListening`; `audio/omi_audio_source.dart:21` | 실시간 경로는 기기 코덱을 읽지 않고 opus로 가정한다. 코덱 조회는 SD 동기화에서만 쓴다. `docs/05-omi-ble-protocol.md`는 모르는 코덱이면 거부하라고 적는다. 코드 확인. | 중간 | 재작성에 반영 |
| DF-C34 | `transcription/model_store.dart:423-464`, `transcription/model_catalog.dart:93-106` | 받은 파일의 해시나 크기를 확인하지 않는다. 이어받기와 빈 공간 확인이 없다. 취소는 다음 청크가 올 때만 확인하고 시간 제한이 없어, 서버가 멈추면 취소되지 않는다. 코드 확인. | 중간 | 재작성에 반영 |
| DF-C35 | `transcription/model_store.dart:273-319`, `transcription/model_catalog.dart:283-299`, `services/sdcard_sync_service.dart:434-498` | 옛 저장 위치와 옛 설정값의 이전 코드다. 공개 릴리스가 없었으므로(A-7) 새 앱에 필요 없다. | 낮음 | 폐기 |

### 저장소

| ID | 위치 | 문제와 근거 | 심각도 | 처리 방침 |
|----|------|-------------|--------|-----------|
| DF-C36 | `data/export_import.dart:385-391`; `core/models/conversation.dart:88-93` | 가져오기가 `transcript` 문자열의 JSON을 확인하지 않는다. 깨진 행 하나가 들어가면 대화 목록 조회 전체가 예외로 실패한다. 재현함: 깨진 행과 정상 행을 가져온 뒤 목록 조회가 `FormatException`이다. | 중간 | 재작성에 반영 |
| DF-C37 | `data/memory_repo.dart:55-68`, `data/task_repo.dart:64-77`; `data/export_import.dart:401-405` | 내용이 빈 메모리가 하나라도 있으면 모든 새 메모리가 중복으로 판정돼 버려진다. 빈 값은 가져오기로 들어올 수 있다. 태스크 제목도 같다. 재현함: 빈 메모리를 가져온 뒤 새 문장이 중복으로 나온다. | 중간 | 재작성에 반영 |
| DF-C38 | `data/memory_repo.dart:55-68`, `data/task_repo.dart:64-77` | 포함 관계만으로 중복을 정해 `Buy milk`가 있으면 `Buy milk and eggs`를 버린다. 매번 전체 행을 읽는다. 새 규칙은 RW-13에서 정한다. 코드 확인. | 낮음 | 재작성에 반영 |
| DF-C39 | `data/conversation_repo.dart:34`, `data/memory_repo.dart:30`, `data/task_repo.dart:40`; `controllers/library_controller.dart` | 화면은 기본 한도로만 읽고 다음 쪽이 없다. 51번째 대화와 101번째 메모리·태스크는 앱에서 볼 수 없다. 내보내기에는 모두 들어간다. 코드 확인. | 중간 | 재작성에 반영 |
| DF-C40 | `data/db.dart:50-87` | 정렬과 대기열 조회에 쓰는 보조 인덱스가 없다. 대화 목록이 전사문 전체를 매번 읽고 해석한다. 조각을 별도 테이블로 두면 DF-C08도 함께 풀린다. 코드 확인, 시간 실측 없음. | 낮음 | 재작성에 반영 |
| DF-C41 | `data/export_import.dart` | 내보내기는 공유하는 JSON 하나뿐이다. 폴더 누적과 Markdown이 없다(목표 2). 문서 전체를 메모리에서 만든다. | 중간 | 재작성에 반영 |
| DF-C42 | `core/ids.dart:41-42`, `session/conversation_finalizer.dart:158-172` | 알림 ID가 생성 시각에서 나와 같은 밀리초에 만든 두 태스크가 같은 ID를 가진다. 뒤의 리마인더가 앞의 것을 대신한다. 별도 일련번호를 쓴다. 코드 확인. | 낮음 | 재작성에 반영 |

### 기기와 SD 표시

| ID | 위치 | 문제와 근거 | 심각도 | 처리 방침 |
|----|------|-------------|--------|-----------|
| DF-C43 | `services/ble_service.dart:293-294` | 이름에 `omi`가 들어가면 통과하므로 `Xiaomi` 기기도 목록에 나온다. `docs/05-omi-ble-protocol.md`가 권하는 서비스 UUID 확인이 빠져 있다. 스캔 스트림은 제한 시간이 지나도 끝났다고 알리지 않는다. 코드 확인. | 낮음 | 재작성에 반영 |
| DF-C44 | `services/ble_service.dart:76-77`; `device/omi_ble_device.dart:29` | 배터리 알림을 구독하지 않는다. `batteryStream`에 값을 넣는 곳이 없고 배터리는 조회할 때만 갱신된다. 코드 확인. | 낮음 | 재작성에 반영 |
| DF-C45 | `services/sdcard_sync_service.dart:643-650` | 동기화한 파일의 길이를 `크기/800`으로 구한다. 코덱 상수(80바이트×100fps=8,000바이트/초)의 10분의 1이라 10배 넘게 길게 표시된다. `opusFS320` 파일도 `opus`로 분류한다. 코드 확인. | 낮음 | 재작성에 반영 |
| DF-C46 | `services/sdcard_sync_service.dart:222` | 녹음 시작을 `동기화 시각 - 길이`로 추정한다. 동기화 전에 시간이 지났거나 녹음이 여러 번이면 날짜가 틀린다. 프로토콜에 시각이 있는지 RW-02에서 확인하고, 없으면 추정값임을 표시한다. 코드 확인. | 낮음 | 재작성에 반영 |

### 구조와 정리

| ID | 위치 | 문제와 근거 | 심각도 | 처리 방침 |
|----|------|-------------|--------|-----------|
| DF-C47 | `core/result.dart`; `omi_gatt.dart:109`, `:210`; `gatt_retry.dart:83`; `finalization_queue.dart:65-85`, `:291-302`; `llm_client.dart:80`; `sherpa_worker.dart:129`; `model_catalog.dart:367`; `sdcard_sync_service.dart:175`, `:570`, `:611` | `lib/` 안에서 부르거나 만드는 곳이 없는 코드다. 이름 검색으로 확인했다. | 낮음 | 폐기 |
| DF-C48 | `session/conversation_finalizer.dart:146`, `:176`, `:184`; `session/recording_session.dart:478`; `services/openai_service.dart:137`, `:239`; `services/ble_service.dart:113` | 메모리·태스크 내용, 대화 제목, 답변, LLM 오류 본문, 기기 ID를 로그에 남긴다. `docs/10-design-principles.md` §3과 어긋난다. 담당 범위의 `debugPrint` 줄은 140개이고 `Log`를 쓰는 파일은 3개다. 코드 확인. | 중간 | 재작성에 반영 |
| DF-C49 | `services/ble_service.dart`, `opus_decoder_service.dart`, `mic_service.dart`, `deepgram_service.dart`, `openai_service.dart` | 업스트림 서비스 다섯 개가 어댑터 뒤에 남아 있다. BLE와 마이크는 프로세스 단일 객체라 가짜로 바꾸기 어렵고 BLE 서비스 테스트가 없다. `ble_service.dart`는 `Platform.isAndroid`도 직접 쓴다. | 중간 | 재작성에 반영 |
| DF-C50 | `device/ble_session_capture.dart:58-109` | 캡처에 코덱, MTU, 연결 상태가 남지 않는다. 버튼은 원본이 아니라 다시 만든 4바이트이고 모르는 값은 0이 된다. RW-02의 픽스처에는 이 값을 `logcat`으로 따로 적어야 한다. 오디오 원문이 담기므로 그대로 커밋할 수 없다. 코드 확인. | 중간 | 재작성에 반영 |
| DF-C51 | `docs/03-architecture.md` §1 | 프롬프트 파일(`intelligence/prompts.dart`)이 있다고 적었지만 실제 프롬프트는 `openai_service.dart`와 `recording_session.dart:43`에 있다. RW-04에서 문서를 바꾼다. | 낮음 | 재작성에 반영 |

## 테스트 대응표

건수는 `test(` 호출 수다. 네이티브 테스트는 환경 변수가 없으면 건너뛰고, 그때 등록하는 자리표시 테스트도 건수에 들어 있다.

| 파일 | 확인하는 것 | 옮길 작업 | 새 테스트 위치 |
|------|-------------|-----------|----------------|
| `test/core/clock_test.dart` | 4건. 실제 시계, 고정 시계, 누적 전진 | RW-10 | 폐기: 시각을 인자로 받는다 |
| `test/core/ids_test.dart` | 2건. UUID v4 형식, 매번 다른 값 | RW-12 | 폐기: `uuid` 크레이트가 만든다 |
| `test/core/log_test.dart` | 3건. 태그 접두어, 호출 전 무출력 | RW-10 | 폐기: `log` 크레이트를 쓴다 |
| `test/core/result_test.dart` | 7건. 성공·실패 값과 fold. 쓰는 곳이 없어 폐기 후보(DF-C47) | RW-10 | 폐기(DF-C47) |
| `test/core/models/conversation_test.dart` | 10건. 조각 JSON 왕복, 벽시계가 없거나 null인 옛 형식, 길이 계산의 우선순위와 음수 보정 | RW-12 | `model.rs` |
| `test/device/omi_gatt_test.dart` | 67건. UUID 정규화, 코덱, MTU 경계 85/86, 저장소 목록·명령, 헤더 길이 경계, 버튼 값, 저장소 응답 세 종류, 끝 레코드 누락 고정(DF-C11), 기기 정보 디코드 | RW-11 | `protocol.rs`. UUID 정규화는 폐기 |
| `test/device/fake_omi_device_test.dart` | 18건. 캡처 줄 왕복, 깨진 줄 건너뜀, 합성 픽스처 200패킷 재생, 스트림 시작 전 차단 | RW-11 | `capture.rs`, `replay.rs` |
| `test/device/fixture_replay_test.dart` | 5건. 프레임 200개의 순서와 헤더 제거, 100번 공백 감지, 오디오와 버튼의 상대 순서 | RW-11 | `replay.rs` |
| `test/device/ble_session_capture_test.dart` | 4건. 꺼짐, 이벤트당 한 줄, 중복 시작, 파일 열기 실패 | RW-21 | `BleCaptureTest` |
| `test/device/device_manager_test.dart` | 12건. 스캔 전달, 성공 때만 기기 저장, 저장 기기 요청과 거부, 재연결 뒤 스트림 유지, 캡처 시작·정지 | RW-21 | 실제 무선이 필요해 실기기로 본다([`09`](../09-device-verification.md) §11.1, §11.4–11.7 통과) |
| `test/services/ble/connection_ownership_test.dart` | 3건. 소유자, 무소유, 다른 소유자일 때의 정리 범위 | RW-21 | 폐기: 원하는 기기가 하나다 |
| `test/services/ble/gatt_retry_test.dart` | 15건. 133·257만 재시도, 오류 문자열에서 상태 추출, 재시도 횟수와 대기 수 일치 | RW-21 | `PoliciesTest` |
| `test/services/ble/reconnect_backoff_test.dart` | 9건. 5–60초 단계, 상한, 초기화, 지터 범위 | RW-21 | `PoliciesTest` |
| `test/audio/audio_routing_test.dart` | 4건. 인코딩 조합 네 가지 | RW-11 | `engine/tests.rs` |
| `test/audio/audio_source_test.dart` | 1건. 청크 필드 보관 | RW-11 | 폐기: 청크 클래스가 없다 |
| `test/audio/omi_audio_source_test.dart` | 10건. 헤더 제거, 짧은 패킷, 정지·재시작, 공백 세기, uint16 순환, 로그 상한 | RW-11 | `protocol.rs`, `engine/tests.rs` |
| `test/audio/phone_mic_source_test.dart` | 6건. PCM16 청크, 준비 실패와 스트림 오류, 중복 시작, 정지 | RW-22 | `RecorderTest` |
| `test/audio/wav_test.dart` | 6건. 44바이트 헤더, 왕복, 추가 청크, 잘린 파일, 지원하지 않는 형식 | RW-11 | `audio.rs` |
| `test/session/button_handler_test.dart` | 6건. 버튼과 명령 대응, 처리 중 이벤트 차단과 해제 | RW-13 | `session.rs` |
| `test/session/silence_detector_test.dart` | 10건. 2분 기본값, 재설정, 만료, 취소, 해제 | RW-13 | `session.rs` |
| `test/session/recording_session_test.dart` | 28건. 시작·정지 순서, 단계별 시작 실패, 침묵 저장, 질문 전체 전이, 답변 중 오디오 차단, 답변·대기 중 끊김, 더블탭, 픽스처 재생. 정지 때의 꼬리 발화와 저장 실패는 확인하지 않는다(DF-C01, DF-C07) | RW-13 | `session.rs`, `engine/tests.rs` |
| `test/session/conversation_finalizer_test.dart` | 10건. 임시 제목, 등록 실패에도 저장, 제목·요약 반영, 중복 제거, 리마인더 1회, 지워진 대화 | RW-13 | `engine/tests.rs`, `store.rs`. |
| `test/session/sdcard_import_test.dart` | 10건. 프레임 분리, 잘린 끝, 길이 0, 파일 이름 시각, 전체 가져오기, 무음 실패, 임시 파일 삭제, 코덱 거부 | RW-13 | `recording.rs`, `engine/tests.rs`. |
| `test/services/finalization_queue_test.dart` | 15건. 대기 단계, 오류 분류, 중복 등록, 보류 행 교체, 성공 뒤 삭제, 최대 횟수, 한 행 실패의 격리 | RW-13 | `engine/jobs.rs`, `store.rs`, `backend/http.rs` |
| `test/services/sdcard_transfer_test.dart` | 13건. 상태 코드, 바이트 계산, 모르는 길이 무시, 진행률과 남은 시간의 경계 | RW-26 | `sdcard.rs`, `SdSyncTest` |
| `test/services/sdcard_sync_service_test.dart` | 8건. 39프레임 저장, 취소와 정지 명령, 취소 뒤 재시도, 옛 파일 이전, 목록. 첫 시험은 100,000바이트를 신고하고 39프레임만 보내도 기기 삭제를 기대하므로 DF-C03을 고치면 입력을 바꿔야 한다 | RW-26 | `sdcard.rs`, `SdSyncTest` |
| `test/data/test_db.dart` | 도우미. 메모리 DB와 데스크톱용 SQLite 설정 | RW-12 | 폐기: 테스트마다 `store.rs`가 연다 |
| `test/data/db_test.dart` | 15건. v6 스키마, v1–v5에서 올리기, 재실행 안전, 새 설치와 올린 DB의 열 일치. 마이그레이션 부분은 A-7에 따라 폐기 후보 | RW-12 | `store.rs` |
| `test/data/chat_repo_test.dart` | 14건. 같은 밀리초의 순서, 재저장 때 자리 유지, 한도에서 최신 유지, 삭제 | RW-12 | `store.rs` |
| `test/data/conversation_repo_test.dart` | 7건. 왕복, 정렬과 한도, 덮어쓰기, 삭제, 맥락 문자열 형식 | RW-12 | `store.rs`, `insights.rs` |
| `test/data/memory_repo_test.dart` | 8건. 왕복, 정렬, 수정, 중복 판정 네 경우 | RW-12 | `store.rs` |
| `test/data/task_repo_test.dart` | 11건. 왕복, 세 단계 정렬, 완료 처리, 알림 ID 대체값, 완료된 것을 뺀 중복 판정 | RW-12 | `store.rs` |
| `test/data/finalization_repo_test.dart` | 7건. 왕복, 처리 대상 조건, 시도 갱신과 기존 시각 유지 | RW-12 | `store.rs` |
| `test/data/export_import_test.dart` | 17건. 파일 이름, 왕복, 추가·교체 방식, 대기열 제외, 잘못된 문서와 행, 버전 없는 파일, 채팅 순서 | RW-12 | `backup.rs` |
| `test/intelligence/llm_client_test.dart` | 9건. 결과 해석, 빠진 값의 기본값, 잘못된 태스크와 기한 | RW-14 | `insights.rs` |
| `test/intelligence/openai_client_test.dart` | 23건. 상태 코드별 분류, 주소 조합, JSON 모드 거부 뒤 한 번 재시도, 코드 펜스와 앞 문장, 사용량 형식 오류, 연결 시험 | RW-14 | `backend/openai.rs`, `backend/http.rs`, `engine/tests.rs` |
| `test/services/llm_endpoint_test.dart` | 18건. 주소 정규화, 프리셋 찾기, JSON 객체 추출 | RW-14 | `backend/openai.rs`, `insights.rs` |
| `test/services/deepgram/deepgram_parser_test.dart` | 14건. 중간·최종 결과, 화자 묶기 고정(DF-C27), 이상한 형식, 과금 분, 접속 주소 | RW-14 | `backend/deepgram.rs`, `backend/http.rs` |
| `test/services/deepgram/deepgram_service_test.dart` | 6건. 끊김을 한 번 알리고 재연결, 그동안의 오디오 보관과 상한, 끊긴 동안 정지, 마지막 결과 수신, 재연결 뒤 시각 | RW-14 | `backend/live.rs`, `backend/deepgram.rs`. 보관은 `engine/tests.rs`의 `a_short_gap_is_replayed_and_a_long_one_is_transcribed_later`, `audio_sent_into_a_dead_connection_is_not_lost` |
| `test/transcription/deepgram_streaming_test.dart` | 11건. 조각 순서, 오류 전달, 정지 뒤 무시, 인코딩 대응. 끊김과 재연결은 확인하지 않는다(DF-C02) | RW-14 | `backend/deepgram.rs`, `backend/live.rs` |
| `test/transcription/deepgram_prerecorded_test.dart` | 9건. 요청 형식, 화자 분리, 사용량, 실패 메시지에 키가 없음, 빈 결과, 연결 정리 | RW-14 | `backend/deepgram.rs` |
| `test/transcription/isolate_channel_test.dart` | 7건. 왕복, 이벤트가 응답보다 먼저 옴, 오류 전달, 닫기, 워커 사망 | RW-24 | 폐기: 아이솔레이트가 없다 |
| `test/transcription/sherpa_streaming_test.dart` | 17건. 모델 위치와 언어, 조각 변환, 오류, 시작 실패, 정지 | RW-24 | `SpeechStreamTest` |
| `test/transcription/sherpa_worker_test.dart` | 15건. PCM 변환, 끝점마다 조각 하나, 빈 텍스트, 시각 계산, 정지 때 꼬리 배출, 초기화 | RW-24 | `SpeechStreamTest` |
| `test/transcription/offline_batch_test.dart` | 22건. 모델·언어 보정, 조각 변환, 오류, 시작 실패, 정지 | RW-24 | `SpeechStreamTest` |
| `test/transcription/offline_worker_test.dart` | 18건. 발화별 디코드, 시각 계산, 오류 뒤 계속 처리, flush와 정지, 모델별 설정, 파일 이름 해석 | RW-24 | `SpeechStreamTest` |
| `test/transcription/offline_file_transcriber_test.dart` | 8건. 청크 크기, flush 뒤 정지, 형식 거부, 모델 없음, 조각 없는 오류. 일부만 성공한 경우는 확인하지 않는다(DF-C05) | RW-24 | `crates/ffi/src/on_device.rs` |
| `test/transcription/vad_test.dart` | 10건. 샘플과 시각 변환, 기본값, 버퍼와 최대 발화의 관계 | RW-24 | `SpeechStreamTest` |
| `test/transcription/model_catalog_test.dart` | 26건. ID 중복, 주소와 폴더 이름 일치, 필요한 파일, 알 수 없는 값의 기본값 | RW-24 | 폐기: 목록이 상수 셋이다 |
| `test/transcription/model_store_test.dart` | 20건. 설치, 진행률, 취소, 실패 때 기존 모델 유지, 동시 설치, 빈 파일, 임시 파일 정리, 옛 위치 이전 | RW-24 | `ModelStoreTest` |
| `test/transcription/model_store_network_test.dart` | 1건. 실제 주소에서 받아 크기까지 확인(`LIBREOMI_NETWORK_TESTS=1`) | RW-24 | `InferenceDeviceTest` |
| `test/transcription/offline_file_transcriber_native_test.dart` | 2건. 실제 Whisper와 VAD로 WAV를 전사해 조각이 있고 시간순인지 확인 | RW-24 | `NativeInferenceTest`, `InferenceDeviceTest` |
| `test/transcription/offline_worker_native_test.dart` | 2건. 2분 음성을 시계가 아니라 침묵에서 자르는지 확인 | RW-24 | `NativeInferenceTest` |
| `test/transcription/sense_voice_native_test.dart` | 2건. 한 모델로 한국어와 영어를 한 세션에서 전사 | RW-24 | 폐기: 쓰지 않는 모델 |
| `test/transcription/sherpa_korean_native_test.dart` | 2건. 한국어 스트리밍 모델이 열리고 멈추지 않는지 확인 | RW-24 | `NativeInferenceTest` |
| `test/transcription/sherpa_native_test.dart` | 3건. 실제 워커로 샘플 WAV를 전사하고 전사기 인터페이스로 조각을 받음 | RW-24 | `NativeInferenceTest` |
| `test/support/localized_app.dart` | 도우미. 화면 테스트에 문자열과 언어 설정을 넣는다. 코어와 무관하다 | RW-20 | 폐기: Compose 테스트가 리소스를 쓴다 |

# B. 앱 영역

## 유지할 동작

### 시작과 공통

| ID | 파일 | 동작 계약 |
|----|------|-----------|
| KB-A01 | `lib/main.dart` | 시작 순서: 설정 초기화, 알림 초기화, 표시 언어 결정, 고지 화면 여부 결정, 첫 화면. 설정이나 알림 초기화가 실패해도 앱은 뜬다. |
| KB-A02 | `lib/main.dart` | `permissions_rationale_shown`이 false이거나 읽을 수 없으면 고지 화면이 첫 화면이다. 계속을 누르면 홈으로 바뀌고 그 뒤에 알림 권한을 요청한다. 이미 본 설치는 첫 프레임 뒤에 알림 권한만 요청하고 결과는 무시한다. BLE와 마이크 권한은 시작할 때 요청하지 않는다. |
| KB-A03 | `lib/main.dart` | 부트스트랩 순서: 이전 프로세스가 남긴 포그라운드 서비스를 내린다(기기 리스너 연결 전에 끝나야 한다). 기기 컨트롤러 초기화. 대화·메모리·태스크 로드. 채팅 로드. 모델 저장소의 옛 설치 이전과 임시 파일 정리(실패해도 계속). 마지막으로 세션 초기화와 요약 재시도 큐 시작. |
| KB-A04 | `lib/main.dart` | 다크 테마 하나만 쓴다. 배경 #0A0A0A, primary #6C5CE7, secondary #A29BFE, surface #1E1E1E, 스낵바와 메뉴 #2D2D2D. 카드 모서리 16에 흰색 5% 테두리, 버튼과 입력 모서리 12, 버튼 글자 16sp w600, 앱바 투명·가운데 정렬·20sp w600, 스낵바는 떠 있는 형태. 앱 이름 `LibreOmi`는 번역하지 않는다. |
| KB-A05 | `lib/main.dart` | 버튼 질문을 듣는 동안 어느 화면에서든 검정 70% 막, 마이크 원, "듣는 중"과 "다시 누르면 종료" 문구를 덮는다. |

### 화면

| ID | 파일 | 동작 계약 |
|----|------|-----------|
| KB-A10 | `lib/pages/home_page.dart` | 하단 탭 다섯 개: 실시간, 기록, 메모리, 태스크, 설정. 탭을 바꿔도 각 화면 상태가 남는다. 실시간 탭 앱바에는 고지 화면 아이콘이 항상 있고, 배터리 값을 알면 배지를 보인다(20 초과 녹색, 20 이하 빨강). |
| KB-A11 | `lib/pages/home_page.dart` | 연결 전: 안내, 키가 없을 때 설정으로 가는 경고 카드, Omi 카드, 폰 마이크 카드. Omi 카드를 누르면 BLE 권한을 요청하고 스캔한다. 결과마다 이름, ID, 연결 버튼이 있다. 연결 중 표시는 사용자가 시작한 연결에만 나온다. |
| KB-A12 | `lib/pages/home_page.dart` | 연결됐거나 폰 마이크를 쓰는 중: 머리말(폰 마이크면 중지, Omi면 연결 해제), 상태 배너(모델 로딩, 듣는 중, 듣지 않음), 자막 조각이 있을 때만 나오는 "지금 저장", 큰 시작·중지 버튼(중지 빨강, 시작 보라), 자막 목록. 자막은 화자 배지 5색을 돌려 쓰고 조각 수를 보인다. 조각이 없으면 말소리를 기다린다고 알린다. |
| KB-A13 | `lib/pages/home_page.dart` | 권한 거부는 스낵바로 알린다. 영구 거부면 스낵바에 앱 설정 열기 액션이 붙는다. 권한 요청이나 시작이 예외를 던져도 스낵바로 알린다. |
| KB-A14 | `lib/pages/home_page.dart`, `lib/platform/battery_optimization.dart` | 사용자가 처음 듣기를 시작할 때 배터리 최적화 제외 안내를 설치당 한 번 보인다(나중에, 계속). 계속이면 시스템 대화상자를 연다. 거절하면 제조사 안내로 가는 액션을 보인다. 어떤 선택이든 듣기는 시작한다. |
| KB-A15 | `lib/pages/conversations_page.dart` | 대화 목록. 제목, 요약, 전사문을 대소문자 없이 검색한다. 길게 누르거나 아이콘으로 선택 모드에 들어가 전체 선택과 확인 후 삭제를 한다. 당겨서 새로고침, 밀어서 삭제. 빈 목록과 검색 결과 없음은 다른 문구다. 날짜는 오늘 HH:mm, 어제, n일 전(7일 미만), 그 밖은 날짜. 길이도 보인다. |
| KB-A16 | `lib/pages/conversation_detail_page.dart` | 날짜(24시간), 길이, 요약, 화자별 전사문. 글자를 선택하면 앱바나 선택 메뉴로 메모리에 추가하고 원본 대화 ID를 함께 저장한다. |
| KB-A17 | `lib/pages/memories_page.dart` | 메모리 카드 목록, 편집(빈 값이나 같은 값이면 저장하지 않음), 확인 후 삭제, 밀어서 삭제, 새로고침, 상대 시각, 빈 상태. |
| KB-A18 | `lib/pages/tasks_page.dart` | 대기와 완료 두 절과 개수. 탭하면 완료를 바꾼다. 마감은 오늘, 내일, 7일 안 요일, 그 밖 월/일에 시각을 붙이고 지난 마감은 빨강이다. 확인 후 삭제와 밀어서 삭제. 빈 상태. |
| KB-A19 | `lib/pages/chat_page.dart` | 참고하는 대화 수 배너, 말풍선, 생각 중 표시, 입력, 전체 지우기, 빈 상태 안내. 현재 진입 경로가 없다(DF-A02). |
| KB-A20 | `lib/pages/stats_page.dart` | 대화 수, 메모리 수, 완료/전체 태스크, 최근 7일 대화. 단어 수, 녹음 시간, 첫 대화. 메모리 출처(자동, 수동). API 예상 비용: Deepgram 분, LLM 토큰, 합계. 모델 단가가 없으면 비용은 0이 아니라 "—"이고 단가 설정을 안내한다. 확인 후 사용량을 0으로 되돌린다. |
| KB-A21 | `lib/pages/models_page.dart` | 카탈로그 모델마다 크기와 상태를 보인다. 내려받기는 받는 중(비율과 취소), 푸는 중, 검증, 완료 순이다. 실패하면 오류를 알리고 내려받기 버튼으로 돌아간다. 설치된 모델은 실제 크기와 확인 후 삭제. 카탈로그에 없는 폴더도 지울 수 있다. 화면을 떠나면 내려받기를 취소한다. |
| KB-A22 | `lib/pages/device_settings_page.dart` | 들어온 뒤 마이크 게인, LED 밝기, 배터리를 읽는다. 밝기 0–100은 200ms 디바운스로 쓴다. 게인 0–8과 프리셋 2, 4, 6. 3초 오디오 시험, 연결 해제. 연결되지 않았으면 그 문구를 보인다. |
| KB-A23 | `lib/pages/battery_guidance_page.dart` | 제조사별 단계와 dontkillmyapp.com 주소. 주소는 열지 않고 복사한 뒤 확인 문구를 보인다. 조회 중에는 진행 표시, 실패하면 일반 안내. |
| KB-A24 | `lib/pages/permissions_rationale_page.dart` | 수집, 전송, 저장, 통제 네 절과 권한 행. 행: 블루투스(API 30 이하는 위치 권한 문구), 마이크, 알림(API 32 이하는 필요 없음), 포그라운드 서비스(고정 표시), 정확 알람, 배터리. 이 화면은 권한을 요청하지 않는다. 상태를 읽고 설정만 연다. 정확 알람 행은 알람 전용 시스템 화면을 연다. 조회 실패는 "알 수 없음"이다. 첫 실행에만 계속 버튼이 있고 뒤로 버튼이 없다. 설정 저장이 실패해도 계속은 동작한다. |
| KB-A25 | `lib/pages/sdcard_sync_page.dart` | 저장소를 지원하지 않거나 연결이 없으면 전용 문구. 기기에 남은 양(길이, 크기), 전송 진행률과 남은 시간, 취소. 받은 파일 목록과 전체 크기, 파일별 처리·삭제·재시도, 확인 후 모두 삭제, 확인 후 기기 저장소 비우기. 처리 결과 카드는 원본 파일이 지워져도 화면에 있는 동안 남고 기록 화면으로 이어진다. |
| KB-A26 | `lib/pages/settings_page.dart` | 절 순서: 기기, 전사 엔진, Deepgram(클라우드일 때), LLM, 알림, 배터리, 데이터, 언어, 개인정보, 개발자, 정보. 기기 절은 없음, 저장됨(잊기, 연결), 연결됨(기기 설정) 세 상태다. 값은 바꾸는 즉시 저장한다. |
| KB-A27 | `lib/pages/settings_page.dart` | 전사 방식 셋: 클라우드, 오프라인 모델, 실시간 로컬. 로컬 두 방식에는 영어/한국어 선택이 나오고 오프라인 모델에는 모델 선택이 더해진다. 모델 관리로 이어진다. API 키는 가림 토글이 있다. |
| KB-A28 | `lib/pages/settings_page.dart` | LLM: 키, 제공자 프리셋(OpenAI, OpenRouter, Ollama, 직접 입력), 주소, 모델 목록(현재 모델은 항상 포함), 사용자 모델 추가·삭제, 연결 시험의 성공·실패 문구, 모델별 단가 표 편집·추가·삭제·기본값 복원. |
| KB-A29 | `lib/pages/settings_page.dart` | 알림 스위치 다섯 개. 정확 알람은 권한이 없으면 대화상자로 시스템 화면을 열고, 돌아와 허용됐을 때만 켠다. 저장값이 켜짐이어도 권한이 없으면 꺼짐으로 보인다. 조회 실패는 거부로 본다. |
| KB-A30 | `lib/pages/settings_page.dart` | 배터리 절: 확인 중, 확인 실패(재시도 가능), 제외됨, 최적화 중, 해당 없음. 최적화 중이면 제외 요청을, 언제나 제조사 안내를 제공한다. |
| KB-A31 | `lib/pages/settings_page.dart` | 내보내기는 JSON을 만들어 공유 시트로 보낸다. 가져오기는 파일 선택, 내용 요약, 병합 또는 교체 선택(교체는 한 번 더 확인), 진행 창, 추가·갱신·건너뜀 결과와 상세 순이다. 읽을 수 없는 파일은 이유를 알린다. |
| KB-A32 | `lib/pages/settings_page.dart` | 통계, SD 카드(기기가 지원할 때), 언어(시스템, 영어, 한국어, 재시작 없이 적용), 개인정보 고지 다시 열기, 개발자용 BLE 캡처 토글, 버전 표시. |

### 컨트롤러

| ID | 파일 | 동작 계약 |
|----|------|-----------|
| KB-A40 | `lib/controllers/session_controller.dart` | Omi로 듣기: 연결돼 있지 않으면 오류, 시작 중이거나 듣는 중이면 무시. connectedDevice 서비스를 먼저 올리고 세션을 연다. 실패하면 서비스를 내리고 오류를 화면으로 넘긴다. |
| KB-A41 | `lib/controllers/session_controller.dart` | 폰 마이크로 듣기: 마이크 권한 확인, 재연결 유예 종료, connectedDevice와 microphone 서비스, 녹음기 준비, 세션 순서다. microphone 유형은 앱이 앞에 있을 때 사용자의 조작으로만 시작한다. 오디오는 PCM16 16kHz. 실패하면 폰 마이크 상태와 서비스를 되돌린다. |
| KB-A42 | `lib/controllers/session_controller.dart` | 전사 백엔드는 시작할 때 설정으로 고른다. 클라우드는 Deepgram 키가 없으면 시작하지 않는다. 로컬은 모델을 읽는 동안 로딩을 표시한다. SD 파일은 로컬 두 방식 모두 오프라인 모델로, 클라우드는 Deepgram 파일 전사로 처리하고 사용량을 더한다. |
| KB-A43 | `lib/controllers/session_controller.dart` | 중지하면 세션이 남은 대화를 저장하고, 그 뒤 재연결 대기 중이 아니면 서비스를 내린다. 두 번째 중지는 아무 일도 하지 않는다. |
| KB-A44 | `lib/controllers/session_controller.dart` | 재연결 유예는 5분이다. 그동안 서비스와 알림을 유지하고 알림 앞부분을 "Omi 연결 끊김"으로 바꾼다. 만료되면 서비스를 내린다. |
| KB-A45 | `lib/controllers/session_controller.dart` | 전사문이 있고 LLM 키가 있을 때만 요약 큐에 넣고 바로 한 번 비운다. 실패하면 큐가 다시 시도한다. |
| KB-A46 | `lib/controllers/session_controller.dart` | 버튼 질문의 답은 채팅에 질문과 짝으로 저장하고 항상 알린다. `notify_processing`은 "처리 중" 알림만 끈다. 버튼 명령 실패는 로그로 남기고 다음 버튼은 계속 동작한다. 햅틱은 짧게, 중간, 길게 세 단계다. |
| KB-A47 | `lib/controllers/session_controller.dart` | 오디오 시험: 듣는 중이 아니면 저장된 기기에 붙어(최대 5초) 듣기를 시작하고, 3초 동안 PCM을 모아 WAV로 재생한다. |
| KB-A50 | `lib/controllers/device_controller.dart` | 연결되면 유예와 재연결 타이머를 끝내고 백오프를 초기화하고 배터리와 SD 지원을 읽는다. 듣는 중도 폰 마이크도 아니면 자동으로 듣기를 시작한다. |
| KB-A51 | `lib/controllers/device_controller.dart` | 듣는 중에 뜻하지 않게 끊기면, 자동 재연결이 켜져 있고 저장된 기기가 있을 때 유예를 먼저 시작하고 세션을 멈춘다. 조건이 안 맞아도 세션은 멈춘다. 폰 마이크 세션은 건드리지 않는다. 앱이 앞에 없을 때만 끊김 알림을 보낸다. |
| KB-A52 | `lib/controllers/device_controller.dart` | 재연결 간격은 5, 10, 20, 40, 60초에 ±10% 지터다. 실제 시도만 단계를 올린다. 스캔하지 않고 저장된 기기에 autoConnect를 건다. 시도 중, 듣는 중, 폰 마이크 사용 중, 저장된 기기가 없을 때는 건너뛴다. |
| KB-A53 | `lib/controllers/device_controller.dart` | 사용자가 연결을 끊으면 자동 재연결을 끄고 세션, 연결, 서비스를 차례로 닫는다. 다시 연결을 누르면 켜진다. 이 상태는 저장하지 않으므로 앱을 다시 시작하면 켜져 있다. 잊기는 연결 해제와 저장 기기 삭제다. |
| KB-A54 | `lib/controllers/device_controller.dart` | 배터리 알림은 20 이하(심각)와 50 이하(낮음)에 각 한 번이다. 임계값 위로 올라가면 다시 알릴 수 있다. 설정 스위치를 따른다. 앱이 앞으로 오면 배지를 지운다. |
| KB-A55 | `lib/controllers/chat_controller.dart` | 빈 입력은 무시하고 LLM 키가 없으면 오류. 사용자 메시지를 먼저 저장하고 답이나 오류 문구를 답변으로 저장한다. 맥락은 메모리 20개와 최근 대화 5개(날짜, 제목, 요약)다. 질문과 답의 순서는 다시 읽어도 유지된다. |
| KB-A56 | `lib/controllers/library_controller.dart` | 대화, 메모리, 태스크의 조회·삭제·수정. 손으로 추가한 메모리는 앞뒤 공백을 지우고 분류가 `manual`이다. 태스크를 지우거나 완료하면 리마인더를 먼저 취소하고, 완료를 풀면 마감이 미래일 때 다시 예약한다. 가져온 뒤 모든 목록을 다시 읽는다. |
| KB-A57 | `lib/controllers/sdcard_controller.dart` | 파일 처리 상태는 대기, 전사, 요약, 완료 또는 실패다. 성공했을 때만 원본 `.bin`을 지운다. 실패하면 남기고 다시 시도할 수 있다. 취소는 오류가 아니다. 전송 진행률은 줄지 않는다. SD 지원이 새로 확인되는 순간 남은 양을 읽는다. 화면에 다시 들어오면 끝난 결과 카드를 지우고 처리 중인 것은 남긴다. |

### 플랫폼과 서비스

| ID | 파일 | 동작 계약 |
|----|------|-----------|
| KB-A60 | `lib/platform/permissions.dart`, `lib/platform/permission_gateway.dart` | 알림은 API 33 이상만 요청하고 그 아래는 허용으로 본다. BLE 스캔은 API 31 이상 SCAN과 CONNECT, 30 이하 정밀 위치. 마이크는 폰 마이크를 시작할 때. 여러 권한의 합은 영구 거부, 거부, 허용 순으로 나쁜 쪽을 따른다. 상태 조회는 요청을 띄우지 않는다. |
| KB-A61 | `lib/platform/battery_optimization.dart`, `lib/platform/battery_optimization_gateway.dart` | 제외 상태는 예, 아니요, 해당 없음. 자동 안내는 설치당 한 번이며 보이기 전에 표시 기록을 남기고 동시 호출도 한 번만 통과시킨다. 제조사 이름은 대소문자와 공백을 무시한다. samsung, xiaomi(redmi, poco, blackshark), huawei(honor), oneplus, realme, oppo, vivo, google, 그 밖 일반. 각각 단계와 dontkillmyapp.com 주소가 있다. |
| KB-A62 | `lib/platform/exact_alarm.dart`, `lib/platform/exact_alarm_gateway.dart` | 기본은 부정확 알람이다. 사용자가 켰고 권한도 있을 때만 정확 알람이다. 예약할 때마다 권한을 다시 읽고 실패하면 부정확으로 간다. 켜지 않았으면 플랫폼을 조회하지 않는다. |
| KB-A63 | `lib/platform/background_reasons.dart` | 서비스 유형 순서는 connectedDevice, microphone. 알림 제목 `LibreOmi`, 본문 `<출처> · mm:ss`(1시간 이상 h:mm:ss, 음수는 00:00). 출처는 폰 마이크, Omi 연결됨, Omi 연결 끊김 순으로 우선한다. 시간 갱신은 30초에 한 번이고 출처가 바뀌면 바로 갱신한다. |
| KB-A64 | `lib/platform/android_foreground_runner.dart` | 서비스 알림 ID 1000000, 채널 `session`. 부분 wake lock을 쓰고 Wi-Fi lock은 쓰지 않는다. 부팅·업데이트 자동 시작과 자동 재시작이 없다. 화면이 꺼져도 살아 있고 최근 앱에서 지우면 함께 끝난다. 서비스 시작이 실패해도 세션은 계속한다. |
| KB-A65 | `lib/platform/background_runner.dart`, `lib/platform/background_runner_factory.dart`, `lib/platform/noop_background_runner.dart` | 시작, 알림 갱신, 중지 세 동작의 경계다. Android가 아니면 아무 일도 하지 않는 구현을 쓴다. |
| KB-A66 | `lib/platform/fake_background_runner.dart` | 시작 이유, 갱신, 중지를 기록하고 시작 실패를 흉내 내는 대역이다. 새 앱에도 같은 대역이 필요하다. |
| KB-A67 | `lib/platform/ble_capture_file.dart` | 개발자 토글이 켜졌을 때만 앱 전용 폴더의 `ble_session_<ms>.jsonl`에 BLE 패킷을 덧붙인다. 쓰기 실패가 세션을 멈추지 않는다. |
| KB-A70 | `lib/services/notification_channels.dart` | 그룹 `libreomi_notifications` 아래 채널 넷: `session`(낮음, 소리·진동·배지 없음, 고정), `ai_responses`(최고, 배지), `task_reminders`(높음, 배지), `device`(기본, 배지 없음). 색 #9D50DD, 단색 아이콘 `ic_notification`. |
| KB-A71 | `lib/services/notification_ids.dart` | 태스크 알림 ID는 `tasks.notification_id`, 없으면 `createdAt` 밀리초의 하위 31비트다. 재시작해도 같다. |
| KB-A72 | `lib/services/notification_service.dart` | AI 답변은 긴 글 형식으로 `ai_responses`에, 그 밖의 즉시 알림은 `device`에 보낸다. 리마인더는 지난 마감이면 예약하지 않고 5초 안이면 5초 뒤로 미룬다. Doze에서도 울리고 화면을 켠다. |
| KB-A73 | `lib/services/secret_store.dart` | 비밀 저장의 읽기·쓰기·삭제 경계. Android는 Keystore로 감싼 AES-GCM, 테스트는 메모리 대역(쓰기 실패 흉내 포함). |
| KB-A74 | `lib/services/saved_device_store.dart` | 저장된 기기의 ID와 이름을 기기 관리자에 넘기는 어댑터. |
| KB-A75 | `lib/services/settings_service.dart` | 설정 키와 기본값은 아래 표를 따른다. 키는 시작할 때 메모리로 읽는다. 평문 키는 보안 저장소로 한 번 옮기고, 옮기기가 실패하면 평문을 지우지 않고 다음 실행에 다시 한다. 두 곳에 다 있으면 보안 저장소가 우선한다. 모르는 모델 값은 기본값으로 읽는다. |
| KB-A76 | `lib/services/settings_service.dart` | 비용: Deepgram 분당 0.0059달러, LLM은 모델별 100만 토큰당 입력·출력 단가. 기본 단가 10개이고 사용자가 고칠 수 있다. 단가가 없으면 비용은 "모름"이며 합계도 "모름"이다. |

### 설정 키

| 키 | 기본값 | 비고 |
|----|--------|------|
| `deepgram_api_key`, `openai_api_key` | 빈 값 | 보안 저장소 |
| `secure_keys_migrated` | false | 평문 이전 완료 표시. 새 앱에는 필요 없다. |
| `language` | `en` | 클라우드 전사 언어. 바꾸는 화면이 없다(DF-A03). |
| `app_locale` | 없음 | 없으면 시스템 언어 |
| `transcription_mode` | `cloud` | `cloud`, `whisper`, `sherpa` |
| `deepgram_model` | `nova-2` | `nova-2`, `nova-3` |
| `offline_stt_model` | Whisper tiny | 없으면 옛 키 `whisper_model_size`를 읽는다 |
| `local_stt_language` | `en` | `en`, `ko`. 실시간 모델은 여기서 정해진다 |
| `openai_model` | `gpt-4.1-mini` | |
| `llm_base_url` | `https://api.openai.com/v1` | 공백과 끝 슬래시를 지운다. 빈 값은 기본값 |
| `llm_custom_models` | 빈 목록 | JSON. 깨지면 빈 목록 |
| `llm_pricing` | 기본 단가표 | JSON. 깨지면 기본값 |
| `saved_device_id`, `saved_device_name` | 빈 값 | |
| `notify_battery_low`, `notify_battery_critical`, `notify_task_reminders`, `notify_processing` | true | |
| `exact_task_reminders` | false | |
| `battery_optimization_prompt_shown`, `permissions_rationale_shown` | false | |
| `capture_ble_session` | false | 개발자용 |
| `deepgram_minutes_used`, `openai_input_tokens`, `openai_output_tokens` | 0 | 사용량 |
| `audio_source` | `omi` | 쓰는 곳 없음. 폐기 |
| `icloud_backup_enabled` | false | 폐기 |

### 문자열

| ID | 파일 | 동작 계약 |
|----|------|-----------|
| KB-A80 | `lib/l10n/app_en.arb`, `lib/l10n/app_ko.arb` | 영어와 한국어 키가 442개로 같다. 쓰지 않는 키는 없다. 자리표시자와 복수형을 쓴다. 키 앞부분이 화면 이름이라 새 앱 문자열로 기계적으로 옮길 수 있다. |
| KB-A81 | `lib/l10n/l10n.dart`, `lib/l10n/locale_controller.dart` | 언어 코드만 비교하고 지원하지 않으면 영어. 화면 밖(알림, 컨트롤러 오류)도 화면과 같은 언어를 쓴다. 선택을 바꾸면 바로 다시 그린다. |
| KB-A82 | `lib/l10n/app_localizations.dart`, `lib/l10n/app_localizations_en.dart`, `lib/l10n/app_localizations_ko.dart` | arb에서 만든 생성물이며 Git에 없다. 옮길 것이 없다. |

### Android 셸

| ID | 파일 | 동작 계약 |
|----|------|-----------|
| KB-A90 | `android/app/build.gradle.kts` | applicationId `org.libreomi.app`, minSdk 26, targetSdk 35, compileSdk 36, Java 17, R8 꺼짐. 디버그는 arm64만. 릴리스 서명은 `LIBREOMI_KEYSTORE_*` 환경 변수나 `key.properties`, 없으면 경고와 함께 디버그 키. |
| KB-A91 | `android/app/src/main/AndroidManifest.xml` | 액티비티는 singleTop과 adjustResize. 포그라운드 서비스는 connectedDevice와 microphone 유형, 외부 공개 안 함, stopWithTask. 권한은 아래 표. |
| KB-A92 | `android/app/src/main/res/xml/backup_rules.xml`, `android/app/src/main/res/xml/data_extraction_rules.xml` | 자동 백업은 켜 두고 DB는 백업한다. 비밀과 설정 파일, 내려받은 모델은 뺀다. API 30 이하와 31 이상 규칙이 같아야 한다. 새 앱은 저장 파일 이름이 달라지므로 제외 목록을 새로 쓴다. |
| KB-A93 | `android/app/src/main/res/drawable/ic_notification.xml` | 상태 표시줄용 단색 마이크 벡터. 그대로 쓴다. |
| KB-A94 | `android/app/src/main/res/` 나머지(아이콘, 색, 스타일, 시작 화면), `android/app/src/main/kotlin/org/libreomi/app/MainActivity.kt`, `android/app/src/debug/AndroidManifest.xml`, `android/app/src/profile/AndroidManifest.xml` | 런처 아이콘과 배경색은 이어 쓴다. 액티비티와 디버그·프로파일 매니페스트는 Flutter 셸이라 옮길 동작이 없다. |

| 권한 | 범위 | 이유 |
|------|------|------|
| `INTERNET` | 모두 | 클라우드 전사, LLM, 모델 내려받기 |
| `BLUETOOTH`, `BLUETOOTH_ADMIN`, `ACCESS_FINE_LOCATION` | API 30 이하 | 옛 BLE 스캔과 연결 |
| `BLUETOOTH_SCAN`(neverForLocation), `BLUETOOTH_CONNECT` | API 31 이상 | Omi 찾기와 연결 |
| `RECORD_AUDIO` | 모두, 쓸 때 요청 | 폰 마이크 |
| `POST_NOTIFICATIONS` | API 33 이상 | 모든 알림 |
| `FOREGROUND_SERVICE`와 `_CONNECTED_DEVICE`, `_MICROPHONE` | 모두 | 화면이 꺼진 동안 세션 유지 |
| `WAKE_LOCK` | 모두 | 세션 중 CPU 유지 |
| `VIBRATE` | 모두 | 햅틱 |
| `REQUEST_IGNORE_BATTERY_OPTIMIZATIONS` | 모두 | 배터리 최적화 제외 요청 |
| `SCHEDULE_EXACT_ALARM` | 모두, 사용자가 켤 때 | 정확한 리마인더 |
| `RECEIVE_BOOT_COMPLETED` | 병합에서 제거 | 부팅 시작을 하지 않음(DF-A17 참고) |
| `USE_EXACT_ALARM` | 선언하지 않음 | Play 정책상 알람·달력 앱 전용 |
| `ACCESS_NETWORK_STATE` | 플러그인이 병합 | 연결 복귀 때 요약 큐 재시도. 새 앱은 직접 선언해야 한다 |
| 제조사 배지 권한, `BROADCAST_CLOSE_SYSTEM_DIALOGS` | 알림 플러그인이 병합 | 새 앱에는 필요 없다 |

### iOS 셸

| ID | 파일 | 동작 계약 |
|----|------|-----------|
| KB-A95 | `ios/Runner/Info.plist`, `ios/Runner/AppDelegate.swift`, `ios/Podfile`, `ios/Runner.xcodeproj/project.pbxproj` | 서명 없이 빌드되는 상태만 유지한다. 최소 iOS 15.0. 백그라운드 모드는 audio, bluetooth-central, bluetooth-peripheral. 블루투스와 마이크 사용 문구가 있다. 포그라운드 서비스, 정확 알람, 배터리 제외는 iOS에서 동작하지 않는다. |
| KB-A96 | `ios/` 나머지(`Flutter/`, 워크스페이스, 스토리보드, `RunnerTests/`) | Flutter가 만든 틀이다. RW-42의 새 셸로 바꾼다. |

## 결함과 구조 문제

| ID | 위치 | 문제와 근거 | 심각도 | 처리 방침 |
|----|------|-------------|--------|-----------|
| DF-A01 | `lib/controllers/session_controller.dart:383-396`, `lib/platform/android_foreground_runner.dart` `start()` | 재연결 유예 중에는 connectedDevice 서비스가 떠 있다. 이때 폰 마이크를 시작하면 `endAwaitingReconnect()`가 유예만 끝내고 서비스는 두며, `start()`는 이미 실행 중이라며 돌아온다. microphone 유형 없이 녹음하므로 앱이 뒤로 가면 Android가 마이크를 막아 말소리를 잃는다(소리가 막히는 단계는 실기기 미확인). 재현: 듣는 중 끊기게 하고 5분 안에 폰 마이크 시작, `dumpsys activity services`의 유형 확인. 단위 재현은 실행 중이면 시작을 무시하는 대역으로 한다. | 높음 | Flutter에서 지금 수정 |
| DF-A02 | `lib/pages/chat_page.dart:8` | `ChatPage`를 여는 곳이 `lib/`와 `test/`에 없다. 채팅과 버튼 질문 기록을 볼 수 없다. 옛 런북 §4.1의 채팅 화면 캡처도 할 수 없다. | 높음 | 재작성에 반영 |
| DF-A03 | `lib/services/settings_service.dart:136`, `lib/controllers/session_controller.dart:477,695` | 클라우드 전사 언어를 바꾸는 호출이 없어 항상 `en`이다. 한국어를 클라우드로 전사할 수 없다. 기준선은 영어 발화나 로컬 한국어로 잡을 수 있다. | 높음 | 재작성에 반영 |
| DF-A04 | `lib/services/settings_service.dart:273`, `lib/controllers/session_controller.dart:298`, `lib/pages/home_page.dart:229,273,591` | `hasApiKeys`가 로컬 전사에서도 LLM 키를 요구한다. 키가 없으면 자동 시작, 폰 마이크 카드, 시작 버튼이 막힌다. 연결 화면의 큰 버튼은 이 조건을 보지 않아 같은 동작이 버튼에 따라 다르다. 전사 가능과 요약 가능을 나눠야 한다. | 높음 | 재작성에 반영 |
| DF-A05 | `lib/controllers/chat_controller.dart:77`, `lib/controllers/session_controller.dart:583` | 키가 필요 없는 엔드포인트(Ollama 프리셋)도 키가 비면 채팅과 요약을 하지 않는다. | 중간 | 재작성에 반영 |
| DF-A06 | `lib/services/settings_service.dart:113-125` | `_setSecret`이 보안 저장소 쓰기 실패를 로그만 남긴다. 화면에는 저장된 것처럼 보이고 다음 실행에서 키가 사라진다. 설정 화면이 글자마다 저장해 기다리지 않는 쓰기가 겹친다. | 중간 | 재작성에 반영 |
| DF-A07 | `lib/services/notification_service.dart:29-33`, `lib/main.dart:22-31` | 알림 초기화가 첫 화면 전에 알림 권한을 요청한다. 고지 화면을 먼저 보이려는 `main.dart`의 순서를 우회하며 옛 런북 §1.2의 기대와 다르다. | 중간 | 재작성에 반영 |
| DF-A08 | `lib/controllers/session_controller.dart:604`, `lib/controllers/device_controller.dart:183,261` | 시작 도중(`_isStarting`) 끊기면 `isListening`이 아직 false라 중지가 불리지 않는다. 시작이 끝나면 끊긴 링크에서 "듣는 중"이 되고 재연결 시도도 이 상태를 보고 건너뛴다. 모델 로딩이 길수록 창이 넓다. | 높음 | 재작성에 반영 |
| DF-A09 | `lib/controllers/device_controller.dart:139-210` | 상태 리스너가 비동기라 이벤트가 겹친다. 배터리를 읽는 동안 끊기면 옛 connected 값으로 자동 시작을 부른다. 중지가 끝나기 전에 다시 붙으면 157행 조건 때문에 자동 시작을 건너뛴다. 이벤트를 차례로 처리해야 한다. | 높음 | 재작성에 반영 |
| DF-A10 | `lib/controllers/device_controller.dart:161` | 자동 시작의 Future를 기다리지도 잡지도 않는다. 모델 없음이나 Deepgram 실패가 화면에 나오지 않고 처리되지 않은 예외가 된다. | 중간 | 재작성에 반영 |
| DF-A11 | `lib/controllers/device_controller.dart:151,328` | 배터리를 연결 때만 읽고 배터리 스트림을 구독하지 않는다. 긴 세션에서 표시와 부족 알림이 갱신되지 않는다. | 중간 | 재작성에 반영 |
| DF-A12 | `lib/controllers/device_controller.dart:118,166-201,371` | 뜻하지 않게 끊기면 배터리와 SD 지원 값이 초기화되지 않아 옛 값이 보인다. 사용자가 끊을 때는 배터리만 지운다. | 낮음 | 재작성에 반영 |
| DF-A13 | `lib/controllers/device_controller.dart:381-392` | 처음 읽은 값이 20 이하면 심각 알림만 표시한다. 다음 읽기에서 50 이하 분기로 들어가 "부족해지고 있음" 알림이 또 나간다. | 낮음 | 재작성에 반영 |
| DF-A14 | `lib/controllers/device_controller.dart:151-160,328-332` | 직접 연결하면 배터리와 SD 확인을 리스너와 호출부가 두 번 한다. 폰 마이크 사용 중에 연결되면 리스너는 SD 확인을 하지 않는다. | 낮음 | 재작성에 반영 |
| DF-A15 | `lib/pages/home_page.dart:779,812`, `lib/controllers/device_controller.dart:161` | 배터리 최적화 안내가 버튼 경로에만 있다. 연결 뒤 자동 시작은 거치지 않아 첫 세션 전에 안내한다는 `docs/04` §3과 다르다. | 중간 | 재작성에 반영 |
| DF-A16 | `lib/pages/settings_page.dart:758-760` | `notify_task_reminders`를 설정 화면만 읽고 쓴다. 꺼도 리마인더가 예약된다. | 중간 | 재작성에 반영 |
| DF-A17 | `android/app/src/main/AndroidManifest.xml:52-55` | `RECEIVE_BOOT_COMPLETED`를 서비스 플러그인 때문에 제거했는데, 알림 플러그인도 재부팅 뒤 예약 복구 수신기에 이 권한이 필요하다. 재부팅하면 예약한 리마인더가 울리지 않을 수 있다. 앱을 열 때 복구되는지는 확인하지 않았다. | 중간 | 재작성에 반영 |
| DF-A18 | `lib/controllers/library_controller.dart:67,173-180` | 가져오기와 대화 삭제가 리마인더를 취소하거나 예약하지 않는다. 교체로 사라진 태스크의 알림이 남고 가져온 미래 태스크는 알리지 않는다. | 중간 | 재작성에 반영 |
| DF-A19 | `lib/controllers/library_controller.dart:63,83,112` | 저장소의 기본 한도(대화 50, 메모리 100, 태스크 100)를 그대로 쓴다. 넘는 항목은 DB에 있어도 목록, 검색, 통계에 없다. | 높음 | 재작성에 반영 |
| DF-A20 | `lib/pages/conversations_page.dart:358`, `lib/pages/tasks_page.dart:269` | 24시간 차이로 날짜를 정해 어제 밤 대화가 "오늘"로 보인다. 지난 마감은 차이가 음수라 오래된 것도 요일만 보인다. | 낮음 | 재작성에 반영 |
| DF-A21 | `lib/pages/conversation_detail_page.dart:10,137-145` | 상세 화면은 열 때의 사본이라 요약이 끝나도 갱신되지 않는다. 메모리 추가는 결과를 기다리지 않고 성공이라 알린다. "보기"는 뒤로만 간다. | 중간 | 재작성에 반영 |
| DF-A22 | `lib/pages/settings_page.dart:1411-1426` | 진행 창을 닫은 뒤 공유가 실패하면 `catch`가 한 번 더 닫아 화면 하나가 사라진다. 평문 내보내기 파일이 임시 폴더에 남는다. | 중간 | 재작성에 반영 |
| DF-A23 | `lib/pages/home_page.dart:351,745-764` | 스캔 결과가 스캔 중일 때만 보인다. 스캔이 끝나면 찾은 기기도 사라지고 못 찾았다는 안내도 없다. API 30 이하에서 위치가 꺼져 있을 때의 빈 결과도 구분하지 못한다. | 중간 | 재작성에 반영 |
| DF-A24 | `lib/pages/home_page.dart:652` | 자막 목록이 새 조각으로 스크롤하지 않는다. | 낮음 | 재작성에 반영 |
| DF-A25 | `lib/controllers/session_controller.dart:700-760`, `lib/pages/device_settings_page.dart:160` | 오디오 시험 실패가 화면에 나오지 않는다. 시험하려고 연 세션을 닫지 않는다. 듣는 중에 시험하면 그 3초가 전사되지 않는다. `test_audio.wav`가 남는다. | 중간 | 재작성에 반영 |
| DF-A26 | `lib/pages/sdcard_sync_page.dart:827`, `lib/controllers/sdcard_controller.dart` | 모두 삭제가 처리 중인 파일을 막지 않아 전사하던 원본까지 지운다. | 중간 | 재작성에 반영 |
| DF-A27 | `lib/pages/sdcard_sync_page.dart:54-63,550` | "동기화 및 처리" 버튼이 동기화만 하고 처리는 스낵바로 다시 묻는다. | 낮음 | 재작성에 반영 |
| DF-A28 | `android/app/src/main/res/xml/backup_rules.xml:38-43`, `lib/platform/ble_capture_file.dart:31` | 자동 백업 제외 목록에 `sdcard/` 원본 음성과 `ble_session_*.jsonl`이 없다. 고지 화면은 DB와 SD 녹음의 백업은 알리지만 개발자용 오디오 캡처는 알리지 않는다. 음성을 백업할지 새 앱에서 정해야 한다. | 중간 | 재작성에 반영 |
| DF-A29 | `lib/main.dart:21-31` | 설정과 알림 초기화가 한 `try`에 있어 설정이 실패하면 알림 채널도 만들지 않는다. | 낮음 | 재작성에 반영 |
| DF-A30 | `lib/services/notification_channels.dart`, `lib/platform/battery_optimization.dart:176` 이하, `ios/Runner/Info.plist` | 알림 채널 이름, 제조사 안내 단계, iOS 권한 문구가 영어로만 있다. 문자열 검사가 `lib/pages`만 봐서 잡지 못한다. | 중간 | 재작성에 반영 |
| DF-A31 | `lib/l10n/app_en.arb` `settings_about_versionLabel` | 화면 버전이 `2.1.0`으로 고정돼 있다. `pubspec.yaml`은 `0.1.0+1`이다. | 낮음 | 재작성에 반영 |
| DF-A32 | `lib/pages/stats_page.dart:191,276` | "초기화"와 "모든 통계 초기화"가 같은 사용량만 지운다. "모든 통계"라는 이름이 실제보다 넓다. 하나로 합친다. | 낮음 | 재작성에 반영 |
| DF-A33 | `lib/services/notification_service.dart:42,54` | 즉시 알림 ID가 밀리초를 100000으로 나눈 나머지다. 같은 값이면 앞 알림을 덮고, 태스크 ID와 범위가 겹친다. | 낮음 | 재작성에 반영 |
| DF-A34 | `lib/pages/conversations_page.dart:340`, `memories_page.dart:100`, `tasks_page.dart:153`, `chat_page.dart:32` | 밀어서 삭제와 채팅 전체 지우기에 확인도 실행 취소도 없다. 같은 항목의 버튼 삭제는 확인한다. | 중간 | 재작성에 반영 |
| DF-A35 | `lib/pages/settings_page.dart`(1,680줄), `sdcard_sync_page.dart`(1,003줄), `home_page.dart`(996줄), `lib/controllers/session_controller.dart`(823줄) | 한 파일에 여러 화면 절과 서비스 호출이 섞여 있다. 화면과 `main.dart`에 색 상수가 90줄에 걸쳐 있다. A-1에 따라 Dart에서 나누지 않고 새 앱에서 절별로 만든다. | 중간 | 재작성에 반영 |
| DF-A36 | `lib/` 전체 | `print`·`debugPrint` 사용 줄이 202줄이고 `core/log.dart`를 가져오는 파일은 3개다. 로그 수준과 분류가 없다. | 낮음 | 재작성에 반영 |
| DF-A37 | `lib/services/ble_service.dart:442-445,639` | 플랫폼 분기가 `lib/platform/` 밖에 있다. 첫 곳은 주석으로 예외를 밝혔다. 새 구조에서는 BLE 전송이 Android 앱에 있어 사라진다. | 낮음 | 재작성에 반영 |
| DF-A38 | `lib/pages/settings_page.dart:997-1009`, `lib/services/settings_service.dart:307`, `ios/Runner/Runner.entitlements` | iCloud 토글은 아무것도 동기화하지 않으면서 자동 동기화된다고 알린다. iOS 권한 설정에도 iCloud 항목이 남아 있다. | 중간 | 폐기 |
| DF-A39 | `lib/services/settings_service.dart:253-257` | `audio_source`와 `useOmiDevice`, `usePhoneMic`을 쓰는 곳이 없다. | 낮음 | 폐기 |
| DF-A40 | `android/build.gradle.kts`, `android/settings.gradle.kts`, `android/gradle.properties`, `android/gradle/wrapper/gradle-wrapper.properties` | Flutter 플러그인 때문에 넣은 우회(opus compileSdk 올리기, file_picker Kotlin, minSdk 검사 끄기)다. 새 프로젝트에는 이유가 없다. | 낮음 | 폐기 |
| DF-A41 | `ios/Runner.xcodeproj/project.pbxproj:502,509,526` 등 | 이슈 #87. 번들 ID가 업스트림 것이고 개발 팀 값이 프로젝트에 고정돼 있다. RW-42의 새 셸에서 정한다. | 중간 | 재작성에 반영 |
| DF-A42 | `android/app/src/main/res/drawable-*/ic_launcher_foreground.png` | 이슈 #52. 적응형 아이콘 글리프가 전경의 절반쯤만 차지한다. 디자인은 소유자가 정한다. | 낮음 | 재작성에 반영 |
| DF-A43 | `lib/pages/device_settings_page.dart` | 이슈 #13. 기기 설정은 실기기에서 확인되지 않았다. 코드에는 모델, 펌웨어, 하드웨어, 제조사를 읽는 기능이 있으나 화면이 보이지 않는다. RW-02에서 게인과 밝기를 확인하고 새 화면에 기기 정보를 넣는다. | 중간 | 재작성에 반영 |
| DF-A44 | `lib/controllers/session_controller.dart:362-396` | 이슈 #11. 폰 마이크의 Android 확인이 남아 있다. RW-02에서 DF-A01을 고친 뒤 확인하고 RW-22에서 다시 확인한다. | 중간 | 재작성에 반영 |

## 테스트 대응표

| 파일 | 확인하는 것 | 옮길 작업 | 새 테스트 위치 |
|------|-------------|-----------|----------------|
| `test/widget_test.dart` | 정상: 빈 설정으로 앱이 뜨고 제목이 보인다. | RW-20 | `ScreensTest` |
| `test/support/localized_app.dart` | 테스트 도우미. 언어를 정해 화면을 띄우고 화면 밖 문자열 언어도 맞춘다. | RW-20 | 폐기: Compose 테스트가 리소스를 쓴다 |
| `test/l10n/arb_parity_test.dart` | 두 언어의 키와 자리표시자 일치, 영어 설명 존재, 번역 누락. | RW-20 | 린트 `MissingTranslation`, `ExtraTranslation` |
| `test/l10n/korean_rendering_test.dart` | 정상: 한국어 렌더링. 전이: 설정 변경이 재시작 없이 적용. 경계: 지원하지 않는 언어는 영어. | RW-20 | `ScreensTest` |
| `test/l10n/no_hardcoded_strings_test.dart` | `lib/pages`의 고정 영어 문장과 낡은 예외 목록. 한 단어와 다른 폴더는 보지 않는다. | RW-20 | `ScreenLogicTest`. 화면 코드의 고정 문장을 찾는다 |
| `test/pages/controller_harness.dart` | 테스트 도우미. BLE, DB, 플러그인 없이 컨트롤러 넷을 대역으로 만든다. | RW-23 | `Fakes.kt` |
| `test/pages/first_run_routing_test.dart` | 새 설치는 고지 화면, 표시 기록 뒤에는 홈, 기록을 지우면 다시 고지. | RW-20 | `ScreensTest` |
| `test/pages/home_page_test.dart` | 전이: 연결 전 화면에서 연결 화면으로. 듣기 상태에 따른 버튼. 스캔 버튼은 확인하지 않는다. | RW-22 | `ScreensTest` |
| `test/pages/models_page_test.dart` | 정상: 미설치·설치 표시, 확인 후 삭제, 진행률. 실패: 오류 뒤 원래 행으로. 전이: 취소. | RW-24 | `ScreensTest`, `ModelStoreTest` |
| `test/pages/permissions_rationale_page_test.dart` | 요청하지 않음, 허용·거부·영구 거부·알 수 없음 표시. 경계: API 30 문구, 배터리 세 상태. 실패: 조회 예외, 설정 저장 실패에도 계속. 첫 실행과 재진입의 차이. | RW-20 | `ScreensTest`(허용됨, 배터리의 두 상태), `ScreenLogicTest`(묻는 결과 셋). 거부된 권한의 표시는 [`09`](../09-device-verification.md) §1.3 |
| `test/pages/battery_guidance_page_test.dart` | 단계와 주소 표시, 주소 복사. 경계: 모르는 제조사. 실패: 조회 실패는 일반 안내. 진행 표시. | RW-21 | `ScreenLogicTest`, `ScreensTest` |
| `test/pages/settings_page_test.dart` | Deepgram 모델, 로컬 언어와 모델 선택의 표시 조건, 배터리 상태와 요청·실패, 정확 알람의 허용·거부·조회 실패, 고지 다시 열기. | RW-20, 배터리·알람은 RW-21, RW-22 | `ScreenLogicTest`, `ScreensTest` |
| `test/pages/sdcard_sync_page_test.dart` | 미지원 화면, 파일 목록과 합계, 처리, 완료 카드가 원본 삭제 뒤에도 남음, 실패와 재시도, 취소, 삭제 확인. | RW-26 | `SdSyncTest`, `ScreensTest` |
| `test/controllers/chat_controller_test.dart` | 정상: 질문과 답 저장과 순서, 버튼 답변 기록, 지우기. 경계: 빈 입력. 실패: LLM 오류를 답변으로 저장, 키 없음. | RW-14, RW-23 | `engine/tests.rs`, `ScreensTest` |
| `test/controllers/device_controller_test.dart` | 전이: 연결 뒤 자동 시작, 끊김 때 유예가 중지보다 먼저, 직접 해제는 유예 없음, 백오프 단계. 경계: 배터리 50·20과 재무장, SD 지원 유무, 배지. | RW-21 | `PoliciesTest`, `GattQueueTest`, `RecorderTest` |
| `test/controllers/library_controller_test.dart` | 조회·추가·수정·삭제, 메모리 공백 제거, 태스크 삭제·완료 때 리마인더 취소, 완료 해제 때 재예약, 내보내기 네 묶음. | RW-12, 리마인더는 RW-22 | `store.rs`, `RemindersTest` |
| `test/controllers/sdcard_controller_test.dart` | 정상: 기록된 전송 끝까지, 처리 뒤 원본 삭제. 실패: 원본 유지, 시작 실패 뒤 재시도, 저장소 비우기 실패. 전이: 취소, 지원이 새로 생길 때만 갱신, 결과 카드 정리. | RW-26 | `SdSyncTest`, `engine/tests.rs` |
| `test/controllers/session_controller_test.dart` | 전이: 서비스가 세션보다 먼저, 실패 때 되돌림, 중지 두 번, 겹친 시작, 유예 만료. 자막 갱신, 답변의 채팅 기록, 오디오 시험 정리. 폰 마이크 경로는 없다. | RW-13, 서비스 순서는 RW-21 | `session.rs`, `engine/tests.rs`, `RecorderTest`. 5분이 지나는 것은 [`09`](../09-device-verification.md) §11.5 |
| `test/platform/background_reasons_test.dart` | 유형 순서와 빈 값, 시간 표기 경계, 알림 출처 우선순위, 30초 제한과 즉시 갱신·초기화. | RW-21 | 폐기: 시간은 시스템이 그린다(KB-A63) |
| `test/platform/background_runner_test.dart` | 아무 일도 안 하는 구현과 대역의 기록, 시작 실패 흉내. | RW-21 | 폐기(KB-A65) |
| `test/platform/battery_optimization_test.dart` | 제조사 대응과 일반 안내, 설치당 한 번과 동시 호출, 허용·거부·해당 없음. | RW-21 | `ScreenLogicTest`, `ScreensTest` |
| `test/platform/exact_alarm_test.dart` | 켰고 허용됐을 때만 정확, 꺼졌으면 조회 안 함, 매번 다시 조회, 설정에서 돌아온 상태. | RW-22 | `ScreensTest` |
| `test/platform/permissions_test.dart` | API 30·31·32·33 경계별 요청 권한, 여러 권한 합산, 조회는 요청하지 않음, 설정 열기. | RW-20, BLE는 RW-21 | `ScreenLogicTest` |
| `test/services/notification_channels_test.dart` | 채널 넷과 중요도, 세션 채널의 조용함과 고정, 그룹, 없는 소리 파일 금지, 단색 아이콘. | RW-22 | `ScreensTest` |
| `test/services/notification_ids_test.dart` | 재시작과 DB 왕복 뒤 같은 ID, 31비트 양수 경계, 1970년 이전, 저장된 열 우선과 옛 행 대체. | RW-12 | `store.rs` |
| `test/services/settings_service_test.dart` | 기본값과 왕복, 깨진 값 대체, 평문 키 이전과 부분 실패·재시도, 보안 저장소 실패, 옛 모델 키, 주소 정규화, 단가와 비용의 "모름". 평문 이전은 새 앱에 필요 없다. | RW-12, 키 저장은 RW-20 | `settings.rs`, `ScreensTest` |

# 반영 위치

커밋 `1e21f81`의 코드를 읽고 판정했다. 실기기로 확인한 것은 없다. 경로의 앞부분은 생략했다: Rust는
`crates/core/src/`나 `crates/ffi/src/`(`lib.rs`, `types.rs`, `platform.rs`, `on_device.rs`), Kotlin은
`apps/android/app/src/main/kotlin/org/libreomi/app/`이고 `../`는 `apps/android/app/src/main/`이다. 항목의
일부라도 없거나 계약과 다르면 "빠짐"으로 적었다. 테스트가 옮겨 간 곳은 두 "테스트 대응표"의 마지막 열에 있다.

## 코어 동작

| 항목 | 판정 | 근거 |
|------|------|------|
| KB-C01, KB-A71, DF-C42 | 반영됨 | `model.rs:new_id`, `model.rs:notification_id_for`, `store.rs:next_notification_id` |
| KB-C02 | 의도적으로 바꿈 | `log` 크레이트와 `platform.rs:LogBridge` ([`03`](../03-architecture.md) §7) |
| KB-C03 | 반영됨 | `model.rs:Segment` |
| KB-C04 | 반영됨 | `model.rs:duration_ms`, `model.rs:transcript_text`, `ui/Texts.kt:duration`(초까지 늘 보임) |
| KB-C05 | 반영됨 | 추출한 메모리는 `fact`다. `engine/jobs.rs:apply` |
| KB-C06 | 의도적으로 바꿈 | 고정 상수를 `UUID`로 비교해 정규화가 필요 없다. `device/BleController.kt:GATT` |
| KB-C07 | 반영됨 | `protocol.rs:Codec`, `protocol.rs:is_mtu_sufficient` |
| KB-C08–C12 | 반영됨 | `protocol.rs:parse_audio`, `protocol.rs:parse_button`, `protocol.rs:StorageCommand`, `protocol.rs:parse_storage`, `protocol.rs:decode_device_info` |
| KB-C13, DF-C43 | 의도적으로 바꿈 | 10초 스캔, 서비스 UUID나 낱말 `omi`로 고른다. `device/BleController.kt:startScan`, `device/Policies.kt:looksLikeOmi` |
| KB-C14 | 반영됨 | `device/Policies.kt:connectRetryDelay`, `device/BleController.kt:CONNECT_MS` |
| KB-C15–C17 | 반영됨 | `device/BleController.kt:serve`, `device/BleController.kt:resume`, `device/BleController.kt:hold` |
| KB-C18, KB-A52 | 의도적으로 바꿈 | 30초 넘게 이어진 연결 뒤에는 바로 기다린다. `device/Policies.kt:Backoff` |
| KB-C19 | 반영됨 | `device/BleController.kt:setStreaming`, `device/BleController.kt:vibrate`, `device/BleController.kt:setMicGain`(기기 범위 0–8) |
| KB-C20–C22 | 반영됨 | `device/SdSync.kt:SdPort`, `device/BleController.kt:serve`, `capture.rs:parse_capture`, `device/BleCapture.kt:BleCapture` |
| KB-C23–C25 | 반영됨 | `protocol.rs:GapCounter`, `engine/audio.rs:AudioPath`, `audio.rs:OpusDecoder` |
| KB-C26, DF-C32 | 반영됨 | `session/Microphone.kt:Microphone`, `session/Recorder.kt:microphoneFailed` |
| KB-C27 | 반영됨 | `audio.rs:wav_header`, `audio.rs:parse_wav` |
| KB-C28 | 의도적으로 바꿈 | 시작과 정지도 상태다. `session.rs:State` ([`03`](../03-architecture.md) §4) |
| KB-C29–C34 | 반영됨 | `session.rs:opened`, `session.rs:SILENCE_MS`, `session.rs:button`, `session.rs:ASK_TAIL_MS`, `engine/mod.rs:audio_test_start`. KB-C33의 꼬리 1.5초 뒤에도 들은 것이 없으면 누른 때부터 10초까지 더 기다리고, 질문의 조각이 오면 바로 묻는다. 전사 중인 말(중간 자막)이 남아 있으면 이미 들은 것이 있어도 기다린다(`session.rs:ASK_WAIT_MS`) |
| KB-C35, DF-C23 | 의도적으로 바꿈 | 빈 제목을 저장하고 화면이 문구를 정한다. `engine/mod.rs:merge_conversation` |
| KB-C36 | 반영됨 | 빈 제목과 요약은 있던 것을 바꾸지 않는다. `store.rs:update_insights` |
| KB-C37, KB-C38, KB-C52 | 반영됨 | `engine/jobs.rs:retry_delay`, `engine/jobs.rs:settle`, `store.rs:put_job`, `store.rs:next_due_job`, `store.rs:hurry_jobs` |
| KB-C39 | 반영됨 | `sdcard.rs:from_list` |
| KB-C40 | 의도적으로 바꿈 | 5초 무응답이면 받은 곳부터 세 번 다시 요청한다. `sdcard.rs:STALL_MS`, `sdcard.rs:MAX_STALLS` |
| KB-C41 | 의도적으로 바꿈 | 남은 시간은 이번에 받기 시작한 진행률부터 센다. 이어받을 때 앞서 받은 몫을 이번 속도로 치지 않기 위해서다. `sdcard.rs:progress`, `device/SdSync.kt:secondsLeft` |
| KB-C42 | 반영됨 | `device/SdSync.kt:cancel`, `sdcard.rs:discard` |
| KB-C43 | 의도적으로 바꿈 | 파일 이름 대신 `recordings` 행에 정보를 둔다. `recording.rs:RecordingWriter`, `store.rs:save_recording` |
| KB-C44 | 반영됨 | SD 녹음에서 말을 찾지 못하면 작업을 보류하고 파일을 남긴다. `engine/jobs.rs:transcribe` |
| KB-C45–C47 | 의도적으로 바꿈 | 새 스키마다(A-7). `store.rs:MIGRATIONS`, [`storage.md`](storage.md) |
| KB-C48, KB-C51 | 반영됨 | `store.rs:conversations`, `store.rs:memories`, `store.rs:tasks`, `store.rs:save_chat`, `ui/ChatScreen.kt:SHOWN` |
| KB-C49, DF-C37, DF-C38 | 의도적으로 바꿈 | 새것이 더 자세하면 중복이 아니다. `store.rs:similar_to_any` ([`storage.md`](storage.md) 계약 5) |
| KB-C50 | 의도적으로 바꿈 | 메모리 20개와 대화 5건을 JSON으로 준다. `insights.rs:answer` ([`processing-backends.md`](processing-backends.md) 계약 11) |
| KB-C53–C55 | 반영됨 | `backup.rs:export`, `backup.rs:import`, `backup.rs:write_row` |
| KB-C56 | 의도적으로 바꿈 | 빈 제목은 비운 채 돌려준다. `insights.rs:Insights` ([`processing-backends.md`](processing-backends.md) 계약 9) |
| KB-C57, KB-C58, KB-C60, KB-C61 | 반영됨 | `backend/http.rs:status_error`, `backend/openai.rs:OpenAi`, `insights.rs:EXTRACT_PROMPT`, `insights.rs:parse` |
| KB-C59 | 의도적으로 바꿈 | JSON 스키마를 요청하고 거부되면 한 번 빼고 보낸다. `backend/openai.rs:OpenAi` ([`processing-backends.md`](processing-backends.md) 계약 9) |
| KB-C62, KB-A28 | 의도적으로 바꿈 | 연결 시험은 `/models` 조회 대신 짧은 질문을 하나 보낸다. 키 없이도 목록을 주는 서비스가 있어 목록만으로는 키와 모델이 맞는지 모른다. 사용량에 넣는다. 직접 입력한 주소는 `/models`에서 고르고 지금 쓰는 모델은 늘 목록에 있다. `engine/jobs.rs:test_llm`, `backend/openai.rs:models`, `ui/ProcessingScreen.kt:ConnectionTest`, `ui/Processing.kt:modelChoices`, `ui/StatsScreen.kt:PriceDialog` |
| KB-C63 | 반영됨 | `backend/mod.rs:LiveTranscriber`, `backend/mod.rs:SttBackend` |
| KB-C64, KB-C65, DF-C26–C28 | 의도적으로 바꿈 | 인증 헤더, 중간 결과, 화자가 바뀔 때마다 나누기, 유닉스 시각. `backend/deepgram.rs:parse_words`, `backend/http.rs:group_words` ([`processing-backends.md`](processing-backends.md) 계약 5–6) |
| KB-C66 | 반영됨 | `backend/deepgram.rs:parse_words` |
| KB-C67 | 의도적으로 바꿈 | 폐기: 아이솔레이트가 없다 |
| KB-C68, KB-C70 | 의도적으로 바꿈 | VAD로 나눈 발화마다 스트리밍 인식기를 쓴다. 실패하면 오디오를 파일로 남긴다. `inference/SpeechStream.kt:SpeechStream` |
| KB-C69 | 반영됨 | `inference/SherpaSpeech.kt:SherpaSpeech` |
| KB-C71 | 의도적으로 바꿈 | 실시간과 같은 인식기에 흘려 넣는다. `on_device.rs:LocalStt` ([`processing-backends.md`](processing-backends.md)) |
| KB-C72 | 의도적으로 바꿈 | `inference/ModelCatalog.kt:CATALOG` ([`13`](../13-model-selection.md)) |
| KB-C73, KB-A21 | 의도적으로 바꿈 | 목록에서 빠진 모델의 폴더를 크기와 함께 보이고 확인한 뒤 지운다. 화면을 떠나도 계속 받는 것이 바꾼 동작이다. `inference/ModelStore.kt:orphans`, `ui/ModelsScreen.kt` |

## 코어 결함

| 항목 | 판정 | 근거 |
|------|------|------|
| DF-C01, DF-C30 | 반영됨 | 정지 때 전사기를 기다리고 밀림도 알린다. 전사기를 버릴 때 처리하지 못한 오디오는 녹음 파일로 남긴다. `engine/mod.rs:reclaim`, `session.rs:end`, `engine/audio.rs:reclaim` |
| DF-C02, DF-C29 | 반영됨 | `backend/live.rs:Runner`, `engine/audio.rs:keep`, `session.rs:Link` |
| DF-C03, DF-C12, DF-C13 | 반영됨 | `sdcard.rs:status`, `sdcard.rs:Transfer`, `device/SdSync.kt:SdSync` |
| DF-C04, DF-C33 | 반영됨 | `engine/mod.rs:UnsupportedCodec`, `engine/mod.rs:sd_pending` |
| DF-C05 | 반영됨 | `on_device.rs:LocalStt` |
| DF-C06 | 반영됨 | `backend/http.rs:CONNECT_TIMEOUT`, `backend/http.rs:agent` |
| DF-C07, DF-C08 | 반영됨 | `store.rs:append_live_segment`, `engine/mod.rs:recover` |
| DF-C09, DF-C10, DF-A08–A10 | 반영됨 | `session/Recorder.kt:Recorder`, `engine/mod.rs:opened`, `session/Recorder.kt:startFailed` |
| DF-C11 | 실기기에서만 확인 가능 | 관찰된 동작 그대로다. `protocol.rs:parse_storage` ([`12`](../12-native-rewrite-plan.md) RW-11, [`09`](../09-device-verification.md) 부록 B-1) |
| DF-C14 | 반영됨 | `engine/mod.rs:SD_IMPORTED` |
| DF-C15 | 반영됨 | `recording.rs:RecordingFile`, `backend/http.rs:WavBody` |
| DF-C16, DF-C17 | 반영됨 | `store.rs:release_jobs`, `engine/mod.rs:retry_jobs`, `engine/mod.rs:reprocess`, `ui/QueueScreen.kt:QueueScreen` |
| DF-C18, DF-C19 | 반영됨 | `insights.rs:parse`, `engine/jobs.rs:summarize` |
| DF-C20–C22 | 반영됨 | `insights.rs:ANSWER_PROMPT`, `insights.rs:split`, `insights.rs:EXTRACT_PROMPT` |
| DF-C24, DF-C49 | 반영됨 | `engine/providers.rs:llm`, `engine/providers.rs:stt`, `platform.rs:OnDevice` |
| DF-C25 | 반영됨 | `store.rs:delete_conversation` |
| DF-C31 | 반영됨 | `engine/audio.rs:stamp`, `recording.rs:PcmFrames` |
| DF-C34 | 반영됨 | `inference/ModelStore.kt:sha256`, `inference/ModelStore.kt:RESERVE` |
| DF-C35, DF-C47 | 의도적으로 바꿈 | 폐기: 옛 위치·설정 이전과 쓰지 않는 코드를 옮기지 않았다 |
| DF-C36 | 반영됨 | `backup.rs:write_row` |
| DF-C39, DF-C40, DF-A19 | 반영됨 | `store.rs:conversations`, `store.rs:MIGRATIONS`, `ui/HistoryScreen.kt:more` |
| DF-C41 | 반영됨 | `vault.rs:write_note`, `platform/SafVault.kt:SafVault` |
| DF-C44, DF-A11 | 반영됨 | `device/BleController.kt:BATTERY` |
| DF-C45 | 반영됨 | 길이는 코덱으로 센다. `sdcard.rs:from_list` |
| DF-C46 | 반영됨 | 프로토콜에 시각이 없어 추정한다. 대화 상세, 대기열, Markdown 노트에 추정이라고 적는다. `engine/mod.rs:register_sd`, `ui/ConversationScreen.kt:Details`, `vault.rs` |
| DF-C48, DF-A36 | 반영됨 | `platform.rs:LogBridge`, `platform/AndroidLog.kt:AndroidLog` ([`03`](../03-architecture.md) §7) |
| DF-C50 | 반영됨 | 버튼은 원본 바이트다. 연결할 때 MTU와 코덱을, 끊길 때 끊김을 한 줄씩 남긴다. 주소, 이름, 시리얼은 넣지 않는다. 실기기 캡처는 확인하지 않았다. `capture.rs:link_line`, `device/BleCapture.kt:connected` |
| DF-C51 | 반영됨 | [`03`](../03-architecture.md), `insights.rs:EXTRACT_PROMPT` |

## 앱 동작

| 항목 | 판정 | 근거 |
|------|------|------|
| KB-A01, KB-A03, DF-A29 | 반영됨 | `AppGraph.kt:start` |
| KB-A02, DF-A07 | 반영됨 | `ui/LibreOmiApp.kt:LibreOmiApp`, `ui/LibreOmiApp.kt:AskForNotifications` |
| KB-A04 | 반영됨 | `ui/Theme.kt:LibreOmiTheme` |
| KB-A05 | 반영됨 | `ui/LibreOmiApp.kt:QuestionOverlay` |
| KB-A10–A12 | 반영됨 | `ui/LibreOmiApp.kt:TabBar`, `ui/LiveScreen.kt:LiveScreen`, `ui/LiveScreen.kt:OmiCard` |
| KB-A13, KB-A60 | 반영됨 | `ui/Permissions.kt:Need`, `ui/Permissions.kt:grantOf` |
| KB-A14, KB-A30, KB-A61, DF-A15 | 반영됨 | `ui/Permissions.kt:rememberBatteryPrompt`, `ui/BatteryScreen.kt:Vendor` |
| KB-A15, KB-A17 | 의도적으로 바꿈 | 저절로 다시 읽어 당겨서 새로고침이 없다. `ui/HistoryScreen.kt:HistoryModel`, `ui/MemoriesScreen.kt:MemoriesScreen` ([`11`](../11-ui-guide.md) §8) |
| KB-A16 | 반영됨 | 조각을 메모리로 넣으며 원본 대화 ID를 저장한다. `lib.rs:save_memory`, `ui/ConversationScreen.kt:Details` |
| KB-A18 | 반영됨 | `ui/TasksScreen.kt:TasksScreen`, `ui/Texts.kt:due` |
| KB-A19, DF-A02 | 반영됨 | `ui/ChatScreen.kt:ChatScreen`, `ui/LibreOmiApp.kt:CHAT` |
| KB-A20, DF-A32 | 반영됨 | `ui/StatsScreen.kt:StatsScreen` |
| KB-A22 | 반영됨 | `ui/DeviceScreen.kt:LevelSlider`, `ui/DeviceScreen.kt:AudioTestScreen` |
| KB-A23, KB-A24 | 반영됨 | `ui/BatteryScreen.kt:BatteryScreen`, `ui/PrivacyScreen.kt:PrivacyScreen` |
| KB-A25 | 의도적으로 바꿈 | 받은 파일은 처리 대기열에서 하나씩 지운다. 모두 삭제는 두지 않았다. 남은 시간과 기기 저장소 비우기(확인받음)가 있다. 실기기에서 비우는 것은 확인하지 않았다. `ui/DeviceScreen.kt:SdCardScreen`, `ui/QueueScreen.kt:JobCard`, `device/SdSync.kt:clear`, `engine/mod.rs:delete_recording` |
| KB-A26, KB-A27 | 의도적으로 바꿈 | 처리 구성을 단계마다 고르고 글 설정은 저장을 눌러야 반영한다. `ui/SettingsScreen.kt:SettingsScreen`, `ui/ProcessingScreen.kt:ProcessingScreen` ([`11`](../11-ui-guide.md) §8) |
| KB-A29 | 의도적으로 바꿈 | 배터리 스위치 둘을 하나로 합쳤다. `ui/SettingsScreen.kt:NotificationSection` |
| KB-A31, DF-A22 | 의도적으로 바꿈 | 공유 대신 고른 곳에 바로 써서 평문 사본이 남지 않는다. `ui/Backup.kt:BackupModel` |
| KB-A32 | 반영됨 | `ui/SettingsScreen.kt:SettingsScreen`, `ui/DeviceScreen.kt:DeviceScreen` |
| KB-A40, KB-A41, KB-A43, KB-A44, DF-A01 | 반영됨 | `session/Recorder.kt:begin`, `session/Recorder.kt:end`, `session/Recorder.kt:GRACE_MS`, `session/RecordingService.kt:type` |
| KB-A42 | 반영됨 | `engine/providers.rs:stt` |
| KB-A45 | 의도적으로 바꿈 | 키가 없어도 대기열에 넣고 멈춰 둔다(DF-C17). `engine/mod.rs:merge_conversation` |
| KB-A46 | 반영됨 | `session/Recorder.kt:onEvent`, `engine/jobs.rs:answer` |
| KB-A47, DF-A25 | 의도적으로 바꿈 | 세션을 열지 않고 연결된 기기만 시험한다. 듣는 중이면 그 말이 빠진다고 알린다. `session/Recorder.kt:recordTest`, `ui/DeviceScreen.kt:AudioTestScreen` |
| KB-A50, KB-A51, KB-A53 | 반영됨. 사용자가 녹음을 끈 동안(일시 중지)에는 자동으로 시작하지 않는다(FD-2, FX-12) | `session/Recorder.kt:linkChanged`, `device/DeviceAlerts.kt:DeviceAlerts`, `device/BleController.kt:disconnect`, `device/BleController.kt:forget` |
| KB-A54 | 반영됨 | 앱이 앞으로 오면 답변과 리마인더 알림을 지우고 배지도 따라 없어진다. 녹음, 내려받기, 기기 알림은 남긴다. `platform/Notifications.kt:clearSeen`, `device/Policies.kt:BatteryAlert` |
| KB-A55 | 의도적으로 바꿈 | 실패는 답변으로 저장하지 않고 다시 시도와 함께 보인다. `ui/ChatScreen.kt:ChatModel` |
| KB-A56, DF-A16, DF-A18 | 반영됨 | `platform/Reminders.kt:follow`, `engine/mod.rs:import` |
| KB-A57, DF-A26, DF-A27 | 의도적으로 바꿈 | 파일별 처리 대신 옮기면 바로 대기열에 넣는다. `engine/mod.rs:register_sd`, `ui/QueueScreen.kt:QueueScreen` |
| KB-A62 | 반영됨 | `platform/Reminders.kt:canBeExact` |
| KB-A63 | 의도적으로 바꿈 | 쓰는 유형 하나만 선언하고 시간은 시스템이 그린다. `session/RecordingService.kt:type`, `platform/Notifications.kt:session` |
| KB-A64 | 의도적으로 바꿈 | 막히면 시작하지 않고 알린다. 최근 앱에서 지우면 저장한 뒤 끝난다. `session/RecordingService.kt:onTaskRemoved` ([`12`](../12-native-rewrite-plan.md) RW-21) |
| KB-A65 | 의도적으로 바꿈 | 폐기: 서비스는 Android 앱에만 있다 |
| KB-A66 | 반영됨 | `../debug/kotlin/org/libreomi/app/demo/Fakes.kt` |
| KB-A67 | 반영됨 | `device/BleCapture.kt:start` |
| KB-A70, DF-A33 | 의도적으로 바꿈 | 채널 넷은 같고 하나뿐이던 그룹을 뺐다. 태그로 구분한다. `platform/Notifications.kt:followLanguage` |
| KB-A72 | 의도적으로 바꿈 | 가장 이른 마감에 알람 하나를 건다. `platform/Reminders.kt:planReminders` |
| KB-A73 | 반영됨 | `platform/KeystoreSecrets.kt:KeystoreSecrets` |
| KB-A74 | 반영됨 | `settings.rs:saved_device_id` |
| KB-A75 | 의도적으로 바꿈 | 평문 이전이 필요 없다(A-7). `settings.rs:Settings` |
| KB-A76 | 의도적으로 바꿈 | `settings.rs:cost`, 새 단가는 `settings.rs:llm_price` ([`13`](../13-model-selection.md) §6) |
| KB-A80, KB-A81 | 반영됨 | 영어와 한국어 510개. `../res/values/strings.xml`, `../res/values-ko/strings.xml`, `ui/Texts.kt:withLanguage` |
| KB-A82, KB-A96 | 의도적으로 바꿈 | 폐기: Flutter 생성물이다 |
| KB-A90 | 의도적으로 바꿈 | 환경 변수나 `apps/android/key.properties`로 서명한다. 없으면 디버그 키로 바꾸지 않고 서명 없이 만들어 잘못 배포할 수 없게 한다. R8을 켰다. `apps/android/app/build.gradle.kts:missingSigning` |
| KB-A91 | 반영됨 | `../AndroidManifest.xml`, `inference/ModelDownloads.kt:foreground` |
| KB-A92, DF-A28 | 의도적으로 바꿈 | 자동 백업을 껐다. Android 12부터는 그것만으로 기기 간 이전을 막지 못해 이전에서도 모두 뺀다. `../AndroidManifest.xml:allowBackup`, `../res/xml/data_extraction_rules.xml` ([`08`](../08-dev-workflow.md) §8.3) |
| KB-A93, KB-A94 | 반영됨 | `../res/drawable/ic_notification.xml`, `../res/mipmap-anydpi-v26/ic_launcher.xml` |
| KB-A95 | 의도적으로 바꿈 | iOS 17, 코어를 여는 셸만 있다. `apps/ios/LibreOmi/LibreOmiApp.swift` ([`12`](../12-native-rewrite-plan.md) RW-42) |

## 앱 결함

| 항목 | 판정 | 근거 |
|------|------|------|
| DF-A03 | 반영됨 | `settings.rs:speech_language` |
| DF-A04, DF-A05 | 반영됨 | `ui/Processing.kt:gaps` |
| DF-A06 | 반영됨 | `ui/ProcessingScreen.kt:SecretField` |
| DF-A12, DF-A14 | 반영됨 | `device/BleController.kt:hold`, `device/SdSync.kt:detach` |
| DF-A13 | 반영됨 | `device/Policies.kt:BatteryAlert` |
| DF-A17 | 반영됨 | `platform/Reminders.kt:ReminderReceiver`, `../AndroidManifest.xml:BOOT_COMPLETED` |
| DF-A20 | 반영됨 | `ui/Texts.kt:daysBetween` |
| DF-A21 | 반영됨 | `ui/ConversationScreen.kt:ConversationScreen` |
| DF-A23, DF-A24 | 반영됨 | `ui/LiveScreen.kt:OmiCard`, `ui/LiveScreen.kt:FollowNewSegments` |
| DF-A30 | 반영됨 | `platform/Notifications.kt:followLanguage`, `../res/values-ko/strings.xml:battery_steps_samsung` |
| DF-A31 | 반영됨 | `apps/android/app/build.gradle.kts:versionName`, `ui/SettingsScreen.kt:SettingsScreen` |
| DF-A34 | 반영됨 | `ui/Common.kt:SwipeToDelete`, `ui/Common.kt:ConfirmDialog` |
| DF-A35, DF-A37 | 반영됨 | 화면별 파일과 `ui/Theme.kt:LibreOmiTheme`, `device/BleController.kt:BleController` |
| DF-A38–A40 | 의도적으로 바꿈 | 폐기: 옮기지 않았다 |
| DF-A41 | 반영됨 | `apps/ios/LibreOmi.xcodeproj/project.pbxproj:PRODUCT_BUNDLE_IDENTIFIER` |
| DF-A42 | 반영됨 | 새 벡터 아이콘. 안전 영역(지름 66dp)을 채운다. `../res/drawable/ic_launcher_foreground.xml` |
| DF-A43 | 실기기에서만 확인 가능 | 화면과 기기 정보는 있다. `ui/DeviceScreen.kt:DeviceScreen` ([`09`](../09-device-verification.md) §11) |
| DF-A44 | 실기기에서만 확인 가능 | 유형은 고쳤다. `session/RecordingService.kt:type` ([`09`](../09-device-verification.md) §11) |

## 설정 키

| 항목 | 판정 | 근거 |
|------|------|------|
| `deepgram_api_key`, `openai_api_key` | 반영됨 | `types.rs:SecretKey`, `platform/KeystoreSecrets.kt:KeystoreSecrets` |
| `secure_keys_migrated`, `audio_source`, `icloud_backup_enabled` | 의도적으로 바꿈 | 폐기 |
| `language`, `local_stt_language` | 의도적으로 바꿈 | `settings.rs:speech_language` 하나로 합쳤다 |
| `app_locale` | 반영됨 | `settings.rs:app_language` |
| `transcription_mode` | 의도적으로 바꿈 | 단계마다 고른다. `settings.rs:stt`, `settings.rs:llm` |
| `deepgram_model`, `offline_stt_model` | 반영됨 | `settings.rs:cloud_stt_model`, `settings.rs:on_device_stt_model` |
| `openai_model`, `llm_base_url` | 반영됨 | `settings.rs:cloud_llm_model`, `settings.rs:custom_llm_model`, `settings.rs:custom_llm_url` |
| `llm_custom_models` | 의도적으로 바꿈 | 모델 이름을 직접 적어 목록이 필요 없다. `ui/ProcessingScreen.kt:SettingField` |
| `llm_pricing` | 반영됨 | `settings.rs:llm_prices` |
| `saved_device_id`, `saved_device_name` | 반영됨 | `settings.rs:saved_device_id`, `settings.rs:saved_device_name` |
| `notify_battery_low`, `notify_battery_critical` | 의도적으로 바꿈 | `settings.rs:notify_battery` 하나로 합쳤다 |
| `notify_task_reminders`, `notify_processing`, `exact_task_reminders` | 반영됨 | `settings.rs:notify_task_reminders`, `settings.rs:notify_processing`, `settings.rs:exact_task_reminders` |
| `battery_optimization_prompt_shown`, `permissions_rationale_shown`, `capture_ble_session` | 반영됨 | `settings.rs:battery_prompt_shown`, `settings.rs:rationale_shown`, `settings.rs:capture_ble_session` |
| `deepgram_minutes_used`, `openai_input_tokens`, `openai_output_tokens` | 의도적으로 바꿈 | 모델별로 센다. `settings.rs:add_stt`, `settings.rs:add_llm` |

## Android 권한

| 항목 | 판정 | 근거 |
|------|------|------|
| `INTERNET`, `BLUETOOTH`, `BLUETOOTH_ADMIN`, `ACCESS_FINE_LOCATION`, `BLUETOOTH_SCAN`, `BLUETOOTH_CONNECT`, `RECORD_AUDIO`, `POST_NOTIFICATIONS`, `FOREGROUND_SERVICE`, `FOREGROUND_SERVICE_CONNECTED_DEVICE`, `FOREGROUND_SERVICE_MICROPHONE`, `WAKE_LOCK`, `VIBRATE`, `REQUEST_IGNORE_BATTERY_OPTIMIZATIONS`, `SCHEDULE_EXACT_ALARM`, `ACCESS_NETWORK_STATE` | 반영됨 | `../AndroidManifest.xml`에 직접 선언 |
| `USE_EXACT_ALARM`, `BROADCAST_CLOSE_SYSTEM_DIALOGS`, 제조사 배지 권한 | 반영됨 | 선언하지 않음 |
| `RECEIVE_BOOT_COMPLETED` | 의도적으로 바꿈 | 재부팅 뒤 리마인더를 다시 걸려고 선언했다(DF-A17). `../AndroidManifest.xml:RECEIVE_BOOT_COMPLETED` |
