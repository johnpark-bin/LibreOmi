# 스펙: 다화자 자동 분리, 화자 이름·병합 및 선택적 음성 프로필

[`../17-macos-desktop-plan.md`](../17-macos-desktop-plan.md) `DT-50`–`DT-52`의 기준 스펙이다.
1차로 macOS에서 채널 분리 우선 + 로컬 신경망 자동 화자 분리를 제공하고, 대화별 화자 이름 변경·병합을
macOS·Android 공통으로 지원한다. 2차 선택 작업으로 특정 인물 음성 프로필(임베딩 벡터) 학습·자동 확정을
분리한다.

## 범위

- `crates/core/src/{model,store,backup,vault,mcp}.rs`: `Conversation.speaker_names`, `rename_speaker`,
  `merge_speakers`, 세그먼트–화자 구간 겹침 정렬(`assign_speakers_by_overlap`)
- `crates/ffi`: 화자 이름 변경·병합 API 노출
- `apps/macos`: `DT-50` 선정 로컬 화자 분리 모델 내려받기(SHA-256)·추론 워커 및 UI
- `apps/android`: 클라우드/서버/백업의 `speaker_id`·`speaker_names` 표시 및 수동 이름 변경·병합 + `UM-04`–`UM-05` 공용 온디바이스 화자 구분(`SherpaDiarizer`·`DiarizationCoordinator`·`화자 다시 구분`)
- 2차(`DT-52`): 로컬 `speaker_profiles` 저장·코사인 유사도 매칭·즉시 삭제

## 후보 모델 비교 (2026-12-31 확인, `DT-50`)

자세한 표는 [`../13-model-selection.md`](../13-model-selection.md) macOS 화자 분리 절을 따른다.

| 후보 | 버전(crates.io) | 라이선스 | 특징 | 판정 |
|------|-----------------|----------|------|------|
| `speakrs` | `0.8.1` (`rust-version: 1.96`) | `Apache-2.0` | Rust 네이티브 화자 분리, pyannote 급, CPU/CoreML/CUDA 지원 | **1순위 실측·채택 후보** (macOS CoreML 가속) |
| `sherpa-onnx` (Rust) | `2.0.4` | `Apache-2.0` | pyannote-segmentation + WeSpeaker/3D-Speaker ONNX | 대안 후보 (Android AAR 금지와 분리된 Rust 크레이트) |

- **실측 상태**: 2027-01-01 실제 `sherpa-onnx-offline-speaker-diarization` + `pyannote-segmentation-3.0` + `CAM++`로 macOS 실녹음 사본 검증 완료(`1df2b473` 3화자, `5d5b96de` 3화자, `d2d39d10` 1화자, RTF `0.047–0.074`).
- **macOS `MicAndSystem` 현재 구현**: 실시간 녹음에서는 `DualChannelMixer`로 마이크+시스템을 단일 모노 PCM으로 합쳐 전사(`is_user=false`)하고, 종료 시 모든 캡처 모드(`MicOnly`, `SystemOnly`, `MicAndSystem`, `OmiBle`)에서 전체 PCM을 `retained_audio_anchors` 기반으로 백그라운드 재화자구분(`Engine::apply_speaker_turns`)한다. 향후 실제 채널 분리 캡처로 전환해 `is_user=true` 조각을 기록하더라도 `apply_turns_preserving_user`가 `is_user=true` 조각(`speaker_id=0`)을 보존한다.

## 동작 계약

### 1. 공용 화자 라벨 모델 (`DT-51`)

- `Conversation.speaker_names: HashMap<i64, String>` (JSON 열 또는 선택 메타, 기본 빈 맵).
- **이름 조회 규칙(`display_speaker_name`)**: `speaker_names.get(&speaker_id)`가 비어 있지 않으면 그대로 반환하고, 없으면 기본 표기(`Speaker {id+1}` / `화자 {id+1}`)를 사용한다.
- **`rename_speaker(conversation_id, speaker_id, name)`**:
  - `name`을 trim해 비어 있으면 맵에서 제거(기본 표기로 복원)하고, 아니면 저장한다(최대 60자, 제어문자 제거).
  - Markdown 노트가 있으면 `note` 작업을 재큐잉한다.
- **`merge_speakers(conversation_id, from_id, into_id)`**:
  - `from_id == into_id`이면 아무것도 하지 않는다.
  - 해당 대화의 모든 전사 조각 중 `speaker_id == from_id`인 조각을 `into_id`로 바꾼다.
  - `speaker_names`에서 `from_id` 키를 제거한다(`into_id`에 이름이 없고 `from_id`에만 있었으면 `into_id`로 옮길 수 있는 옵션 대신 기존 `into_id` 이름 우선, 없을 때만 승계).
  - Markdown 노트가 있으면 `note` 작업을 재큐잉한다.
- **반영 위치**: `transcript_text`, `format_transcript_for_copy`, `vault.rs`, `mcp/tools.rs`, Android/macOS 대화 상세 UI가 모두 같은 `speaker_names` 규칙을 사용한다.
- **JSON 백업 v1**: `speaker_names`가 비어 있지 않을 때만 선택 필드로 내보내고, 없을 때도 정상 가져온다.

### 2. 세그먼트–화자 구간 겹침 정렬 (`assign_speakers_by_overlap`)

- 입력: 전사 조각 `[start_ms, end_ms]` 목록과 화자 구간 `{ start_ms, end_ms, speaker_id }` 목록.
- 각 전사 조각에 대해 시간 겹침 길이(`min(seg.end, turn.end) - max(seg.start, turn.start)`)가 가장 큰 `speaker_id`를 배정한다.
- 여러 화자 구간이 같은 조각에 누적될 수 있으므로 동일 `speaker_id`의 겹침 길이를 **합산**해 최댓값을 선택한다.
- 동률이면 먼저 시작하는 `speaker_id`를 고르고, 겹침이 전혀 없으면 기존 `speaker_id`(단일 화자 기본 `0`)를 유지한다.
- `MicAndSystem` 채널 분리 규칙(DA-13, **향후 실제 듀얼 채널 분리 캡처 활성화 시 적용** — 현재 macOS 구현은 모노 믹스 캡처 + 사후 재화자구분):
  - 마이크 채널 발화는 `speaker_id = 0`, `is_user = true`("나")로 고정한다.
  - 시스템 오디오 채널 발화는 신경망 분리 결과에 `+1` 오프셋(`speaker_id = 1, 2, ...`, `is_user = false`)을 적용해 본인 채널과 절대 충돌하지 않게 한다.

### 3. 2차 로컬 음성 프로필 학습·자동 확정 (`DT-52`, DA-15)

- 테이블: `speaker_profiles(id INTEGER PRIMARY KEY, name TEXT NOT NULL, embedding_blob BLOB NOT NULL, sample_count INTEGER NOT NULL, updated_at INTEGER NOT NULL)`.
- 원본 오디오는 보관하지 않고 **임베딩 벡터(f32 LE)만** 로컬 SQLite에 저장한다.
- JSON 백업 내보내기·MCP·클라우드·자체 서버 전송에서 **항상 제외**한다.
- 매칭 규칙:
  - 코사인 유사도 최고 후보가 문턱값(기본 `0.72`, 실측 후 조정) 이상이고 2위 후보와의 마진이 `0.05` 이상일 때만 자동 확정한다.
  - 그 미만이면 자동 확정하지 않고 `화자 N`으로 둔다(UI 제안 배지 허용).
- 개별 삭제 및 전체 즉시 삭제를 제공한다.

## 수용 기준과 검증

| 기준 | 검증 |
|------|------|
| `rename_speaker`, `merge_speakers`, `speaker_names` 백업 v1 왕복·노트·복사·MCP 반영 | `crates/core` 단위 테스트 |
| `assign_speakers_by_overlap` 다중 구간 합산·동률·무겹침·`MicAndSystem` 오프셋 검증 | `crates/core` 단위 테스트 |
| `speaker_profiles` 코사인 유사도·마진 판정·백업 미포함·즉시 삭제 검증 | `crates/core` 단위 테스트 (`DT-52`) |

## 공용 온디바이스 화자 구분 (`UM-01`–`UM-09`, `UMD-1`)

2027-01-01 소유자 확정(`UMD-1`, [`../24-unified-ondevice-models-diarization-plan.md`](../24-unified-ondevice-models-diarization-plan.md))에 따라 **Android·macOS·자체 서버 3개 표면 모두**에서 자체 화자 분리가 없는 온디바이스 STT 6대 군에 공용 신경망 화자 구분을 자동 배선했다(`WhisperX`·`SpeechBrain` 제외).

| 구성 요소 | 채택 모델 / 런타임 | 비고 |
|-----------|-------------------|------|
| 화자 분할 (Segmentation) | `pyannote-segmentation-3.0` (`model.int8.onnx`, MIT) | 정본 해시 [`../13-model-selection.md`](../13-model-selection.md) §13.4 |
| 임베딩 (기본) | `3D-Speaker CAM++` (`zh_en_16k-common_advanced`, Apache-2.0, ~28 MB) | 경량·다국어 기본 |
| 임베딩 (고정밀 대안) | `NVIDIA NeMo TitaNet Large` (CC-BY-4.0, ~101 MB) | 고정밀 선택 |
| Android 실행 | `sherpa-onnx 2.0.4` 내장 `OfflineSpeakerDiarization` (`SherpaDiarizer.kt`) | 60초 유휴 해제 `KeyedIdlePool`, `SttSinkHandle.segment_with_speaker` 영속화, 종료 시 보관 WAV 전체 재화자구분(`apply_speaker_turns`·앵커 분할), 배치/`TinyASR`/SD 카드(`PostDiarizer`), 대화 상세 `화자 다시 구분` 버튼 |
| macOS · Server 실행 | `sherpa-onnx v2.0.4` CLI(`sherpa-onnx-offline-speaker-diarization`) | `unsafe_code` 미사용 외부 서브프로세스, `ChildGuard`·임시 WAV 정리 |

- **정책·공용 API (`crates/core/src/diarization.rs`, `crates/ffi`)**:
  - `SpeakerTurn`(`SpeakerSegment` 별칭, serde 지원), `assign_speakers_by_overlap`(절대 시각), `assign_speakers_by_relative_overlap`(오디오 파일 상대 초 `start`/`end` 기반), `compact_speaker_turns`/`compact_segment_speakers`(비연속 ID를 시간순 `0, 1, 2, …`로 압축), `map_turns_to_wall_ms`(타임라인 앵커 기반 일시중지 공백 분할 및 압축), `apply_turns_preserving_user`, `remap_speaker_names_by_segments`(재구분 시 수동 이름 스왑·고아 방지), `stt_model_has_native_diarization`, `should_run_on_device_diarization`.
  - `Engine::apply_speaker_turns`, `Engine::set_post_diarizer`(코어 내장 `TinyASR` 파일 전사/가져오기 및 Android FFI `LocalStt::transcribe` SD 카드/스풀 배치 전사 자동 배선, 상대 ms 계약).
  - macOS·Android 기록 상세의 `화자 다시 구분` 버튼은 저장된 16kHz 모노 PCM16 `.wav` 원음에 노출되며(비-WAV 보관 원음에서는 숨김), 설정이 꺼져 있어도 수동 1회 실행을 허용하고 오류 원인(미설치/미지원 오디오/무음/실행 중/실행 실패)을 구분 안내한다.
  - FFI는 `map_speakers_by_overlap`, `map_speakers_by_relative_overlap`, `compact_speaker_turns`, `compact_segment_speakers`, `map_turns_to_wall_ms`, `should_run_on_device_diarization`, `normalize_diarization_embedding`, `Core::apply_speaker_turns`, `Core::set_post_diarizer`, `PostDiarizer`, `SttSinkHandle.segment_with_speaker`를 노출한다.
- **미설치·보안 동작**: 모델 파일이나 CLI 런타임이 미설치이면 오류 없이 화자 구분만 건너뛴다. `DeviceOnly` 모드에서 추론 중 외부 네트워크 요청은 **0회**다.

## 미결 사항

- DQ-2: 한국어 다화자 회의 비커밋 평가셋을 확보해 `pyannote`+`CAM++` vs `TitaNet`(및 `speakrs` 참고) DER/`×RT`/RAM 실측 비교 필요.
