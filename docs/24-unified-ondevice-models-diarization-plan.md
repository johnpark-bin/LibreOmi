# 24 — 통합 온디바이스 모델 확장(6대 전사·3대 추론·공용 화자 구분) 및 유형별/모델 하위 설정 UI 개편 계획 (UM-nn)

이 문서는 `8cc6d22`(2027-01-01, `OM-01`–`OM-12` 완료) 이후 소유자가 Weft·Oris·Tolk 3개 프로젝트의 온디바이스 AI 기반을 통일 확장하기 위해 요청한 목표—**(1) 6대 온디바이스 전사 모델 군(`SenseVoice` · `TinyASR` · `Cohere Transcribe 2 / Nano` · `Qwen3-ASR` · `Whisper small / large` · `Nemotron ASR / Streaming`), (2) 3대 온디바이스 추론·번역 모델 군(`Gemma` · `Qwen` · `Hy-MT`), (3) 자체 화자 분리가 없는 모든 전사 모델용 공용 화자 구분 모델(`pyannote-segmentation-3.0` + 임베딩 `3D-Speaker CAM++` 기본 / `NVIDIA NeMo TitaNet` 고정밀 대안), (4) 유형별 그룹핑 + 특정 모델 종속 설정의 모델 카드 하위 귀속 UI/UX, (5) 최소 3회 독립 검수·개선 루프**—중 **Weft(Android · macOS · 자체 서버)** 범위를 별도 실행 세션이 이전 대화 없이 끝까지 구현·검증할 수 있도록 정리한 독립 실행 계획서다.

- 기준 커밋: `8cc6d22` (2027-01-01, GitHub 원격 `johnpark-bin/Weft`)
- 선행 계획: [`docs/23-ondevice-model-switching-plan.md`](23-ondevice-model-switching-plan.md) (`OM-01`–`OM-12` 완료)
- 상위 기준 문서: [`AGENTS.md`](../AGENTS.md), [`docs/08-dev-workflow.md`](08-dev-workflow.md), [`docs/11-ui-guide.md`](11-ui-guide.md), [`docs/13-model-selection.md`](13-model-selection.md), [`docs/14-server-ui-guide.md`](14-server-ui-guide.md), [`docs/18-desktop-ui-guide.md`](18-desktop-ui-guide.md), [`docs/specs/processing-backends.md`](specs/processing-backends.md), [`docs/specs/diarization.md`](specs/diarization.md)

---

## 1. 목표와 배경 (실측 기반 플랫폼별 커버리지 매트릭스)

Weft는 **모바일(Android) + macOS 회의록 데스크톱 + 자체 서버(`weft-server`)** 3개 표면을 모두 지원하므로, 각 표면의 메모리·런타임 특성에 맞춰 아래 온디바이스 모델 커버리지를 완성한다(클라우드 설정은 본 계획 범위 밖).

### 1.1 온디바이스 모델 군별 커버리지 및 실측 가용성

| 유형 | 모델 군 | Android (`Weft`) | macOS (`Weft.app`) | 자체 서버 (`weft-server`) | 비고 · 실측 근거 |
|------|---------|------------------|--------------------|---------------------------|------------------|
| **전사 (STT)** | **SenseVoice** | `SenseVoice Small (int8)` (`sherpa-onnx 2.0.4`, 완료) | `SenseVoice Small (int8)` (`sherpa-onnx` 로컬 런타임 신규) | `SenseVoice Small (int8)` (`sherpa-onnx` 신규) | **`SenseVoice-Large`는 Alibaba 공식 오픈웨이트 미공개** — 가짜 URL 금지, 공개 시 추가 가능한 확장 슬롯만 문서화 |
| **전사 (STT)** | **TinyASR** | `Telegram TinyASR` 38언어팩 (`crates/core`, 완료) | `Telegram TinyASR` 38언어팩 (`crates/core`, 완료) | `Telegram TinyASR` (`crates/core` 공용, 신규) | 순수 Rust, 초경량·실시간 권장 |
| **전사 (STT)** | **Cohere Transcribe 2 / Nano** | `Cohere Transcribe 2.0 Nano (int8)` (`sherpa-onnx 2.0.4`, 완료) | `Cohere Transcribe 2 (2B Q8 GGUF)` (`llama-server`, 완료) + `Nano` 경량 선택 | `Cohere Transcribe 2 (2B Q8 GGUF)` (`llama-server`, 완료) | Nano는 명시 언어 필요(모델 하위 설정) |
| **전사 (STT)** | **Qwen3-ASR / Streaming** | `Qwen3-ASR 0.6B (int8)` (`sherpa-onnx 2.0.4` `OfflineQwen3AsrModelConfig` + VAD 시뮬레이션 스트리밍, 고RAM 경고) | `Qwen3-ASR 0.6B` / `1.7B` (VAD 청킹 스트리밍, `sherpa-onnx`/`llama-server`) | `Qwen3-ASR 1.7B` / `0.6B` | 실행 세션 1단계에서 공식 스트리밍 ONNX/GGUF 공개 여부 확인·채택 |
| **전사 (STT)** | **Whisper small / large** | `Whisper small (int8 ONNX)` + `Whisper large-v3-turbo (int8 ONNX)` (`sherpa-onnx 2.0.4` `OfflineWhisperModelConfig`) | `Whisper small` + `Whisper large-v3-turbo (Q8)` (`whisper-cli`/`whisper-rs`, turbo 완료) | `Whisper large-v3-turbo` / `small` | `sherpa-onnx 2.0.4`에 `OfflineWhisperModelConfig` 이미 내장 |
| **전사 (STT)** | **Nemotron ASR / Streaming** | `Nemotron 3.5 Streaming (560ms)` (`OnlineTransducer`, 완료) + 오프라인 NeMo/Nemotron 확인분 | `Nemotron 3.5 Streaming` (`sherpa-onnx` 런타임) | `Nemotron 3.5 Streaming` (`sherpa-onnx` 런타임) | `sherpa-onnx 2.0.4` `OnlineTransducer` / `OfflineTransducer` / `OfflineNemoEncDecCtc` 내장 |
| **추론 · 번역 (LLM)** | **Gemma** | `Gemma 4 E2B` / `E4B` (`LiteRT-LM`, 완료) | `Gemma 4 12B` / `26B-A4B (QAT Q4 GGUF)` (`llama-server`, 완료) | `Gemma 4 12B` / `26B-A4B (QAT Q4 GGUF)` (`llama-server`, 완료) | — |
| **추론 · 번역 (LLM)** | **Qwen** | `Qwen3 / Qwen3.5` 모바일 경량 Q4 GGUF (**심볼 격리 `libweft_llama` 신규**, `UMD-2`) | `Qwen3 / Qwen3.5` (4B/8B/14B Q4 GGUF, `llama-server`) | `Qwen3 / Qwen3.5` (Q4 GGUF, `llama-server`) | 사고 모드 끄기(`/no_think`, `--reasoning off`) 모델 하위 설정 |
| **추론 · 번역 (LLM)** | **Hy-MT** | `Hy-MT3-1.8B (Q4_K_M GGUF)` (**`libweft_llama` 신규**, 번역·다국어 요약 보조) | `Hy-MT3-1.8B` (GGUF, `llama-server`) | `Hy-MT3-1.8B` (GGUF, `llama-server`) | 초경량 번역 특화 |
| **공용 화자 구분 (Diarization)** | **`pyannote-segmentation-3.0` + 임베딩 2종** | `pyannote-segmentation-3.0` + **`3D-Speaker CAM++`**(기본, 34MB) / **`NeMo TitaNet`**(고정밀 대안) (`sherpa-onnx 2.0.4` `OfflineSpeakerDiarization`) | 동일 `pyannote-segmentation-3.0` + `CAM++` / `TitaNet` (`sherpa-onnx` 런타임) | 동일 `pyannote-segmentation-3.0` + `CAM++` / `TitaNet` | **화자 구분 없는 모든 온디바이스 STT에 자동 배선** (`UMD-1`). `WhisperX`(무거운 Python)·`SpeechBrain`(중첩 발화 약세) 제외 |

### 1.2 온디바이스 모델 설정 UI/UX 재정립

- **유형별 3대 그룹핑 (전 플랫폼 통일)**:
  1. **`전사 모델 (STT)`** — 모델 군별 카드(`TinyASR`, `SenseVoice`, `Cohere Transcribe`, `Qwen3-ASR`, `Whisper`, `Nemotron`)
  2. **`추론 · 번역 모델 (LLM)`** — 모델 군별 카드(`Gemma`, `Qwen`, `Hy-MT`)
  3. **`공용 화자 구분 모델 (Diarization)`** — `pyannote-segmentation-3.0` + 임베딩(`CAM++` / `NeMo TitaNet`)
- **특정 모델 종속 설정의 하위 귀속 원칙**:
  - 기존 전역/상단에 흩어져 있던 `TinyASR` 언어팩·스레드·언어 고정이나 모델별 언어·ITN·청크·GPU/CPU·화자 임계값 설정을 **해당 모델 카드의 하위 설정 영역(선택/확장 시 노출)**으로 이동·정리한다.

---

## 2. 범위와 제외 대상

### 2.1 포함 범위

- **코어 · 스키마**: `crates/core/src/settings.rs`에 모델 종속 설정 구조(`model_options` 맵 또는 타입화된 모델별 옵션: `tinyasr`, `cohere`, `sense_voice`, `whisper`, `qwen_asr`, `nemotron`, `llm`, `diarization`) 및 `on_device_diarization_enabled` / `diarization_embedding_model` / `diarization_threshold` / `diarization_max_speakers` 추가(`#[serde(default)]` 하위 호환). `crates/core/src/diarization.rs`에 `SpeakerSegment` ↔ `Segment` 시간 겹침(overlap) 기반 화자 ID 자동 매핑 순수 알고리즘 및 단위 테스트 추가.
- **Android**:
  - **`sherpa-onnx 2.0.4` 유지(`apps/android/app/build.gradle.kts` `sherpaVersion` 미변경!)** 상태에서 `Qwen3-ASR 0.6B`, `Whisper small / large-v3-turbo`, `Nemotron` 오프라인/스트리밍 및 **공용 화자 구분(`OfflineSpeakerDiarization`: `pyannote-segmentation-3.0` + `CAM++` / `NeMo TitaNet`)** 배선.
  - **심볼 격리 `libweft_llama` (`crates/weft-llama` cdylib, `Oris` `liboris_llama` 검증 패턴 적용)** 추가해 Android에서 **`Qwen` · `Hy-MT` (및 GGUF `Gemma`)** 실행, 기존 `LiteRT-LM`(`Gemma 4 E2B/E4B`)과 공존!
  - `ModelsScreen.kt`를 3대 유형 그룹핑(`전체 | 전사 | 추론 | 화자 구분`) + 각 모델 카드 하위 종속 설정 아코디언으로 개편.
- **macOS (`apps/macos/`)**:
  - `sherpa-onnx` 로컬 런타임(또는 FFI/사이드카) + 기존 `llama-server`·`Whisper`·`TinyASR`로 6대 STT 군, 3대 LLM 군(`Gemma`·`Qwen`·`Hy-MT`), 공용 화자 구분(`pyannote-segmentation-3.0` + `CAM++`/`TitaNet`) 전량 배선.
  - `SettingsTab::Models`를 3대 유형 그룹핑 + 모델 카드 하위 종속 설정 패널로 개편(`TinyASR` 언어팩·스레드를 `TinyASR` 카드 하위로 이동).
- **자체 서버 (`crates/server/`)**:
  - `models.rs`·`infer.rs`·TUI/Web `모델` 화면에 6대 STT 군(TinyASR·SenseVoice·Cohere 2B·Qwen3-ASR·Whisper·Nemotron), 3대 LLM 군(Gemma·Qwen·Hy-MT), 공용 화자 구분(`pyannote` + `CAM++`/`TitaNet`) 확장 및 유형별 그룹핑·모델 하위 설정 반영.
- **재귀 검수 (`UM-11`–`UM-13`)**: 최소 3회 독립 검수·개선 사이클 + 최종 검증·설치·서버 재배포(`UM-14`).

### 2.2 제외 대상

- **클라우드 STT/LLM 제공자·API 변경**: 온디바이스 전용 계획.
- **`sherpa-onnx` Android 버전 변경**: `2.0.4` 유지(`AGENTS.md` §2 엄수).
- **`SenseVoice-Large` 비공식/임의 가중치 추가**: 공식 오픈웨이트 미공개 확인. 공개 전까지 확장 슬롯만 문서화.
- **`WhisperX`(Python 의존성) · `SpeechBrain`(중첩 발화 약세)**: 공용 화자 구분 후보에서 제외.
- **iOS 기능 확장, 유료 Apple Developer 서명, 무단 `v*` 태그·Release·Play 게시·`git push`**.

---

## 3. 제약, 확정 사항, 가정 및 미결 사항

### 3.1 절대 제약 (`AGENTS.md` 승계)

- `sherpa-onnx` Android 버전(`2.0.4`) 미변경, 모든 모델·런타임 파일은 커밋 고정 URL + 소문자 SHA-256 검증 + `.part` 이어받기·원자적 설치.
- 온디바이스 모델·화자 구분 실행 중 외부 네트워크 요청 **0회**(`DeviceOnly` Fail-Closed 유지, 공개 모델 내려받기만 사용자 명시 클릭 허용).
- `crates/weft-llama` 동적 라이브러리는 `weft_llama_*` C ABI 심볼만 export해 `ggml_`/`llama_` 심볼 충돌을 원천 차단한다(`nm -gU` 검증 필수).
- Android 한/영 `strings.xml` 동시 추가, macOS i18n 회귀 테스트, Catppuccin AA 4.5:1 유지, 테스트 보호, [`docs/08-dev-workflow.md`](08-dev-workflow.md) §2.4 4단계 `--no-ff` 병합.

### 3.2 확정 사항 (2027-01-01 소유자 요청·답변 반영)

| ID | 확정 내용 | 근거 |
|----|-----------|------|
| UMD-1 | 공용 화자 구분은 **`pyannote-segmentation-3.0` + 임베딩 2종(`3D-Speaker CAM++` 경량 기본 / `NVIDIA NeMo TitaNet` 고정밀 대안)**을 Weft 전 표면(Android·macOS·Server)에 배선해 자체 화자 분리가 없는 모든 온디바이스 STT 모델에 자동 연결한다 | 2027-01-01 소유자 확정 |
| UMD-2 | Weft Android에도 **심볼 격리 `llama.cpp` GGUF(`libweft_llama`)**를 추가해 `Gemma`(LiteRT-LM/GGUF)·`Qwen`·`Hy-MT` 3대 추론 모델 군을 모두 지원한다(macOS·Server는 `llama-server`로 3계열 지원) | 2027-01-01 소유자 확정 |
| UMD-3 | Weft 전 표면(Android·macOS·Server)에서 6대 전사 모델 군(`SenseVoice Small`·`TinyASR`·`Cohere Transcribe 2/Nano`·`Qwen3-ASR`·`Whisper small/large`·`Nemotron ASR/Streaming`)을 플랫폼 RAM·특성에 맞게 커버한다(`SenseVoice-Large`는 공식 가중치 미공개로 제외·슬롯 문서화) | 2027-01-01 소유자 요청·확정 |
| UMD-4 | 온디바이스 모델 설정 UI는 **유형별 그룹핑(`전사` / `추론·번역` / `공용 화자 구분`)**과 **특정 모델 종속 설정의 해당 모델 카드 하위 배선**을 전 플랫폼(Android·macOS·Server)에 동일 적용한다 | 2027-01-01 소유자 요청 |
| UMD-5 | 구현 완료 후 독립 검수 에이전트 기반 **최소 3회 재귀 검수·개선 사이클**을 수행하고, 로컬 `main` `--no-ff` 병합 + 이 머신 `/Applications/Weft.app`·연결 Android 설치 + 로컬·`darkshire` 서버 재배포까지 완료한다(`push`는 별도 요청 시) | 2027-01-01 소유자 요청 |

### 3.3 가정

| ID | 가정 내용 | 근거 / 위험 완화 |
|----|-----------|------------------|
| UMA-1 | `UM-01` 조사에서 `Qwen3-ASR` 공식 스트리밍 ONNX/GGUF와 `Nemotron` 오프라인 ONNX의 최신 공개 체크포인트·라이선스·SHA-256을 확정한다. 네이티브 스트리밍 가중치가 없으면 `Silero VAD` 청킹 시뮬레이션 스트리밍으로 배선하고 근거를 [`docs/13-model-selection.md`](13-model-selection.md)에 기록한다 | 추측 URL·미검증 가중치 방지 |
| UMA-2 | `pyannote-segmentation-3.0` + `CAM++`/`TitaNet`은 발화 종료 또는 녹음 완료 시(파일 전사·실시간 세그먼트 확정 후) 오디오 버퍼에서 화자 구간을 추출해 `crates/core/src/diarization.rs`로 `Segment.speaker_id`에 병합한다(기존 수동 `화자 이름 사전`·`화자 병합`과 100% 호환) | 실시간 지연 최소화 + 화자 정확도 확보 |
| UMA-3 | 모바일 메모리 보호: `Qwen3-ASR 0.6B`(추정 RAM ~1.9 GB)나 대형 GGUF 등 고메모리 모델 선택 시 UI에 권장 RAM·동시 사용 주의 배너를 표시하고, 유휴 60초 자동 언로드 + `OutOfMemory` 시 안전한 `Retryable` 폴백을 보장한다 | 모바일 OOM 종료 방지 |
| UMA-4 | `crates/weft-llama`는 Android `arm64-v8a`로 크로스컴파일하며, `TinyASR`·`sherpa-onnx`·`LiteRT-LM`과 정적 심볼 충돌이 없도록 `RTLD_LOCAL` 지연 `dlopen` + C ABI 2–3개 심볼만 노출한다 | `Oris` `liboris_llama` 실증 패턴 재사용 |

### 3.4 미결 사항

**현재 설계 미결 사항 없음** — `UMD-1`–`UMD-5` 모두 2027-01-01 소유자 답변으로 확정됐다. (`UM-01`에서 신규 모델 체크포인트 SHA-256과 라이선스 원문만 실측 확정해 `docs/13-model-selection.md`에 기록한다.)

---

## 4. 읽을 문서와 영향받는 코드

| 순서 | 문서 | 목적 |
|------|------|------|
| 1 | [`AGENTS.md`](../AGENTS.md), [`docs/08-dev-workflow.md`](08-dev-workflow.md) | 전역 규칙, `sherpa-onnx` 고정, 4단계 `--no-ff` 병합 |
| 2 | [`docs/24-unified-ondevice-models-diarization-plan.md`](24-unified-ondevice-models-diarization-plan.md) (본 문서) | 6대 STT·3대 LLM·공용 화자 구분 범위, 확정·가정, 작업 상태 |
| 3 | [`docs/11-ui-guide.md`](11-ui-guide.md), [`docs/18-desktop-ui-guide.md`](18-desktop-ui-guide.md), [`docs/14-server-ui-guide.md`](14-server-ui-guide.md) | 유형별 그룹핑·모델 종속 하위 설정 UI 기준 |
| 4 | [`docs/specs/processing-backends.md`](specs/processing-backends.md), [`docs/specs/diarization.md`](specs/diarization.md), [`docs/13-model-selection.md`](13-model-selection.md) | 백엔드·화자 구분·SHA-256 카탈로그 정본 |

**주요 영향 코드**:
- **Core / Llama / FFI**: `crates/core/src/{settings.rs,diarization.rs}`, `crates/core/src/engine/providers.rs`, `crates/weft-llama/`(신규 cdylib), `crates/ffi/src/{lib.rs,types.rs}`
- **Android**: `apps/android/app/src/main/kotlin/org/libreomi/app/inference/{ModelCatalog,LocalInference,OfflineSherpaSpeech,SherpaDiarizer(신규),LlamaLlm(신규)}.kt`, `ui/{ModelsScreen,ProcessingScreen}.kt`, `res/values*/strings.xml`
- **macOS**: `apps/macos/src/platform/{offline_models,local_runtime,whisper_stt,sherpa_runtime(신규),diarizer(신규)}.rs`, `apps/macos/src/{state,main,i18n}.rs`
- **Server**: `crates/server/src/{models,infer,config,admin,tui}.rs`, `crates/server/web/{admin.html,admin.js}`

---

## 5. 수용 기준 (`UMAC-1`–`UMAC-10`)

| ID | 수용 기준 | 확인 방법 |
|----|-----------|-----------|
| UMAC-1 | 신규 모델(Qwen3-ASR, Whisper ONNX, Nemotron, Qwen/Hy-MT GGUF, `pyannote-segmentation-3.0`, `CAM++`, `NeMo TitaNet`)의 공식 출처·라이선스·커밋 고정 URL·SHA-256이 [`docs/13-model-selection.md`](13-model-selection.md)에 기록됐다 | 문서·해시 무결성 단위 테스트 |
| UMAC-2 | `crates/core/src/diarization.rs`가 화자 구간(`SpeakerSegment`)과 전사 조각(`Segment`)을 시간 겹침으로 매핑해 `speaker_id`를 부여하고 수동 화자 이름/병합과 호환된다 | 코어 단위 테스트 |
| UMAC-3 | Android에서 `sherpa-onnx 2.0.4` 미변경 상태로 6대 STT 군(`TinyASR`·`SenseVoice Small`·`Cohere Nano`·`Qwen3-ASR 0.6B`·`Whisper small/turbo`·`Nemotron`)이 모두 카탈로그 등록·선택·실행 배선됐다 | `git diff apps/android/app/build.gradle.kts` (`sherpaVersion` 무변경) + `ModelStoreTest`·`SpeechStreamTest` |
| UMAC-4 | `crates/weft-llama` cdylib가 `weft_llama_*` 심볼만 노출(`ggml_`/`llama_` 유출 0)하고 Android에서 `Gemma`·`Qwen`·`Hy-MT` 3대 LLM 군을 모두 실행·취소·유휴 해제한다 | `nm -gU` 심볼 검증 + Android/호스트 단위 테스트 |
| UMAC-5 | macOS `Weft.app`에서 6대 STT 군, 3대 LLM 군(`Gemma`·`Qwen`·`Hy-MT`), 공용 화자 구분(`pyannote` + `CAM++`/`TitaNet`)이 선택·실행 배선됐다 | `weft-macos` 단위/통합 테스트 + 실앱 확인 |
| UMAC-6 | 자체 서버(`crates/server`)에서 6대 STT 군(TinyASR 포함), 3대 LLM 군, 공용 화자 구분이 TUI/Web에서 선택·실행 배선됐다 | `cargo test -p weft-server` + `admin_preview` 확인 |
| UMAC-7 | 화자 분리가 없는 모든 온디바이스 STT 모델에서 공용 화자 구분(`pyannote-segmentation-3.0` + `CAM++` 기본 / `NeMo TitaNet` 대안)이 자동 배선돼 다화자 `speaker_id`를 생성한다 | Android·macOS·Server 화자 구분 통합 테스트 |
| UMAC-8 | Android·macOS·Server 모두 온디바이스 모델 설정 화면이 3대 유형 그룹핑(`전사`/`추론·번역`/`공용 화자 구분`)과 모델 종속 설정의 모델 카드 하위 배선 구조를 따른다 | 전 플랫폼 화면 캡처 대조 + 단위/린트 테스트 |
| UMAC-9 | `DeviceOnly` 모드에서 모든 온디바이스 STT·LLM·화자 구분 실행 시 외부 네트워크 연결이 0회다 | 코어·플랫폼 정책 테스트 |
| UMAC-10 | 독립 검수 에이전트 기반 재귀 검수·개선 사이클이 **최소 3회**(`UM-11`–`UM-13`) 완료되고 치명 결함 0건이며 전체 회귀 검증·앱 설치·서버 재배포가 통과한다 | §8.2·§8.3 기록 + §6 명령 출력 |

---

## 6. 회귀 검증 방법

```bash
cargo fmt --check -p weft-core -p weft-ffi -p weft-macos -p weft-server
./build.sh test
./build.sh test --target app --platform macos
./scripts/build_test.sh
./build.sh install --platform macos --mode release
codesign --verify --deep --strict /Applications/Weft.app
./build.sh build --target app --platform android --mode dev
./build.sh build --platform ios
```

---

## 7. 구현 순서, 의존 관계 및 작업 목록 (`UM-01`–`UM-14`)

```mermaid
flowchart TD
    UM01["UM-01: 신규 모델 SHA-256·라이선스 조사 및 docs/13 정본 등록"] --> UM02["UM-02: 코어 모델별 설정 스키마·화자 매핑·FFI"]
    UM02 --> UM03["UM-03: Android 심볼 격리 weft-llama(GGUF: Qwen·Hy-MT·Gemma)"]
    UM02 --> UM04["UM-04: Android 6대 STT 군 + 공용 화자 구분(pyannote)"]
    UM03 --> UM05["UM-05: Android 유형별 그룹핑·모델 하위 설정 UI 개편"]
    UM04 --> UM05
    UM02 --> UM06["UM-06: macOS 6대 STT·3대 LLM·공용 화자 구분 런타임 배선"]
    UM06 --> UM07["UM-07: macOS 유형별 그룹핑·모델 하위 설정 UI 개편"]
    UM02 --> UM08["UM-08: 자체 서버 6대 STT·3대 LLM·공용 화자 구분·TUI/Web 개편"]
    UM05 --> UM09["UM-09: 전 표면 온디바이스 통합 검증"]
    UM07 --> UM09
    UM08 --> UM09
    UM09 --> UM10["UM-10: 문서·가이드·스펙·매뉴얼 최종 정합"]
    UM10 --> UM11["UM-11: Cycle 1 독립 검수·개선"]
    UM11 --> UM12["UM-12: Cycle 2 독립 검수·개선"]
    UM12 --> UM13["UM-13: Cycle 3 독립 검수·개선"]
    UM13 --> UM14["UM-14: 최종 검증·설치·서버 재배포"]
```

### Phase 0 — 조사·코어·전 표면 배선 및 UI 개편

#### UM-01 — 신규 온디바이스 모델·화자 구분 체크포인트 조사 및 `docs/13-model-selection.md` 정본 등록
- **선행**: 없음
- **상태**: `완료`
- **범위**: `Qwen3-ASR 0.6B/1.7B`(및 공식 스트리밍 ONNX/GGUF 가용성), `Whisper small/large-v3-turbo ONNX`, `Nemotron` 오프라인/스트리밍 ONNX, `Qwen3/3.5`·`Hy-MT3-1.8B` GGUF, `pyannote-segmentation-3.0` ONNX, `3D-Speaker CAM++` ONNX, `NVIDIA NeMo TitaNet` ONNX의 공식 URL·크기·SHA-256·라이선스·추정 RAM을 검증해 [`docs/13-model-selection.md`](13-model-selection.md)에 등록한다(`SenseVoice-Large` 공식 미공개 여부 재확인).
- **완료 조건**: `UMAC-1` 충족.
- **검증 근거**: Hugging Face API(`?blobs=true`), GitHub Releases API(`digest`), 미제공 항목 스트림 SHA-256 계산으로 전 항목 검증 완료([`docs/13-model-selection.md`](13-model-selection.md) §13). `sherpa-onnx-2.0.4.aar` `javap` 실측으로 `OfflineQwen3AsrModelConfig`, `OfflineWhisperModelConfig`, `OfflineSpeakerDiarization` 등 내장 확인. `SenseVoice-Large` 공식 미공개(0건), `Qwen3-ASR` 공식 스트리밍 미공개(`Silero VAD` 청킹 시뮬레이션 확정).
- **남은 쟁점**: 없음.

#### UM-02 — 코어 모델 종속 설정 스키마, 공용 화자 매핑(`diarization.rs`) 및 FFI 확장
- **선행**: `UM-01`
- **상태**: `완료`
- **범위**: `Settings`에 모델 종속 옵션(`model_options` 또는 모델별 구조체: 언어·ITN·구두점·스레드·청크·사고 모드 끄기·GPU/CPU) 및 공용 화자 구분 설정(`diarization_enabled`, `diarization_embedding_model`, `diarization_threshold`, `diarization_max_speakers`) 추가(`#[serde(default)]` 하위 호환). `crates/core/src/diarization.rs`에 `SpeakerSegment` ↔ `Segment` 시간 겹침 기반 `speaker_id` 할당 순수 함수 및 단위 테스트 추가. `crates/ffi` 노출.
- **완료 조건**: `UMAC-2` 충족, `./build.sh test --target core` 통과.
- **검증 근거**: `crates/core/src/{settings,diarization}.rs`, `crates/ffi/src/{types,lib}.rs`, `ScreenLogicTest.kt` 반영. `docs/13` §13 해시 35건 전수 64자 소문자 hex 검증 통과(`mmproj-Qwen3-ASR-0.6B-Q8_0.gguf` 말미 `d` 누락 보정). `./build.sh test --target core` 통과(`weft-core` 373 passed / 11 mcp / 3 replay, `weft-ffi` 5 passed, `rustfmt`·`clippy -D warnings` 통과).
- **남은 쟁점**: 없음.

#### UM-03 — Android 심볼 격리 `crates/weft-llama` (GGUF: `Qwen` · `Hy-MT` · `Gemma`) 배선
- **선행**: `UM-02`
- **상태**: `완료`
- **범위**: `crates/weft-llama` cdylib 신설(`weft_llama_*` C ABI만 export, `ggml_`/`llama_` 비노출 `nm -gU` 검증, 취소 콜백·컨텍스트 상한·`/no_think` 제어 토큰 격리), Android `LlamaLlm.kt`에서 `RTLD_LOCAL` 로드·60초 유휴 해제·`LiteRT-LM`(`Gemma 4 E2B/E4B`)과 공존 배선.
- **완료 조건**: `UMAC-4` 충족, Android arm64 빌드·단위 테스트 통과.
- **검증 근거**: `crates/weft-llama` 신설(`llama-cpp-2 = "0.1.161"`, Android `android-shared-stdcxx`), `exports.map`/`exports_macos.txt` 심볼 격리, `weft_llama_jni.c`(`RTLD_NOW | RTLD_LOCAL` 지연 로드 + UTF-8 `byte[]` 경계), `LlamaLlm.kt`(`LLAMA_MODEL_SPECS` 4종, 60초 유휴 해제, 취소·`Retryable` 매핑, 무네트워크). `cargo fmt --check`/`clippy -D warnings`/`cargo test -p weft-llama`(8 passed), 호스트 Release `nm -gU`(오직 `_weft_llama_{complete,free_string,unload}`), `./build.sh build --target core` 및 `llvm-nm -D --defined-only`(오직 `weft_llama_{complete,free_string,unload}`, `ggml_`/`llama_` 유출 0건, `libc++_shared.so` 포함), `./scripts/build_test.sh`(57건 통과), `LlamaLlmTest`(7건) + `:app:lintDebug` 통과.
- **남은 쟁점**: `UM-05`에서 `LLAMA_CATALOG`·`LlamaLlm`을 `ModelCatalog.kt`/`LocalInference.kt`/`ModelsScreen.kt`에 연결하고 실기기(Android arm64) GGUF 추론·취소·`LiteRT-LM` 공존을 확인해야 함.

#### UM-04 — Android 6대 STT 군 완성 및 공용 화자 구분(`pyannote-segmentation-3.0` + `CAM++` / `TitaNet`) 배선
- **선행**: `UM-02` (`UM-03`과 병렬 가능)
- **상태**: `완료`
- **범위**: **`sherpa-onnx 2.0.4` 유지** 상태에서 `ModelCatalog.kt`·`OfflineSherpaSpeech.kt`·`LocalInference.kt`에 `Qwen3-ASR 0.6B`(VAD 시뮬레이션 스트리밍), `Whisper small / large-v3-turbo`(ONNX), `Nemotron` 오프라인/스트리밍 추가. `SherpaDiarizer.kt`(신규)에서 `OfflineSpeakerDiarization` + `OfflineSpeakerSegmentationPyannoteModelConfig` + `CAM++`/`TitaNet` 임베딩을 구현해 자체 화자 분리가 없는 모든 온디바이스 STT 결과에 자동 배선.
- **완료 조건**: `UMAC-3`, `UMAC-7` Android 충족.
- **검증 근거**: `git diff apps/android/app/build.gradle.kts` 빈 출력(`sherpaVersion = "2.0.4"` 유지). `ModelCatalog.kt`에 `Qwen3-ASR 0.6B`(고RAM `1.9GB`, `tokenizer/` 하위 경로 원자적 설치), `Whisper small/large-v3-turbo`(`turbo` 고RAM `1.7GB`), `Nemotron 160/320/1120ms`(기존 `560ms` ID 하위 호환, tar 실측 `encoder.int8.onnx` 바이트 반영), `DIARIZATION_CATALOG`(`pyannote-segmentation-3.0`·`CAM++`·`TitaNet Large`, `CATALOG`와 분리 및 `DOWNLOAD_CATALOG` 통합) 등록 완료. `OfflineSherpaSpeech.kt`·`SherpaSpeech.kt`·`LocalInference.kt`·`SpeechStream.kt`·`IdlePool.kt`·`SherpaDiarizer.kt` 배선 및 OOM 시 풀 즉시 해제+`Retryable` 변환 완료. `mise exec -- ./build.sh test --target app --platform android` 통과(184 tests: 182 passed, 2 skipped, 0 failed, `lintDebug` 통과, 컴파일 경고 0건).
- **남은 쟁점**: (1) `SttSinkHandle.segment(text, start_at, end_at)`(`crates/ffi/src/on_device.rs`)가 현재 `speaker_id: 0`을 고정해 생성하므로, `LocalInference`/`DiarizingSpeechEngine`에서 계산한 `speakerId`를 코어 SQLite `Segment.speaker_id`로 끝까지 전달하려면 병렬 브랜치 통합 단계(`UM-09`)에서 `SttSinkHandle::segment_with_speaker` 등 FFI 확장이 필요하다(Android `UM-04` 범위 및 `SttSinkHandleInterface` 호환 유지를 위해 `crates/ffi` 미수정). (2) 실기기 Android에서 `Qwen3-ASR 0.6B`·`Whisper`·`pyannote` 실제 추론·메모리 실측은 `UM-09` 이후 확인. (3) `ModelsScreen.kt` 3대 유형 그룹핑(`화자 구분` 탭 및 `diarizationModels` 연결)·모델 하위 설정 아코디언은 `UM-05`에서 수행.

#### UM-05 — Android `ModelsScreen` · `ProcessingScreen` 유형별 그룹핑 및 모델 하위 설정 UI 개편
- **선행**: `UM-03`, `UM-04`
- **상태**: `완료`
- **범위**: `ModelsScreen.kt`를 3대 유형 그룹(`전체 | 전사 | 추론 | 화자 구분`)으로 재편하고, 각 모델 카드 하위에 해당 모델 종속 설정(TinyASR 언어팩·스레드·언어 고정, Cohere 언어·구두점/ITN, SenseVoice 언어·ITN, Whisper 언어·스레드, Qwen3-ASR 언어·청킹/메모리 주의, Nemotron 청크, LLM 스레드·사고 모드·GPU/CPU, pyannote 켜기/끄기·임베딩 `CAM++`/`TitaNet`·민감도·최대 화자 수)을 아코디언으로 배치. 한/영 `strings.xml` 동시 갱신 및 `ScreenLogicTest` 추가.
- **완료 조건**: `UMAC-8` Android 충족, `./build.sh test --target app --platform android` 통과.
- **검증 근거**: `ModelCatalog.kt`에 `LLAMA_CATALOG`(GGUF 4종) 재사용 연결 및 `ModelInfo.highMemoryWarning` 전파, `LlamaLlm.kt`에 JVM 17 테스트 가능한 공존 라우터(`hasLocalLlm`·`localLlmMaxInputChars`·`routeLocalLlmComplete`·`llamaOptionsFromSettings`) 분리 및 `LocalInference.kt`/`LiteRtLlm.kt` 공존 라우팅(`LlamaLlm`↔`LiteRT-LM` 상호 해제, `threads`/`disableThinking`/`useGpu`/`contextSize` 반영) 완료. `crates/ffi/src/on_device.rs`에 `SttSinkHandle::segment_with_speaker` 추가(`segment`는 `0` 위임) 및 `SpeechStream.kt`·`DiarizingSpeechEngine`·`LocalInference.kt` 배선으로 `speakerId` SQLite 전달 경로 해소. `ModelsScreen.kt` 4필터(`전체 | 전사 | 추론 | 화자 구분`)·3대 유형 그룹·`Nemotron` 1카드 통합·`TinyASR` 38언어팩/고정언어/스레드 카드 하위 아코디언 이동·전 모델 하위 설정·공용 화자 구분 설정/카드 및 `ProcessingScreen.kt` 화자 구분 바로가기 정비 완료(`Theme.kt`/`Space`/`InnerCorner` 토큰 준수, 하드코딩 색/dp/sp 0건, 한/영 `strings.xml` 동시 추가). `git diff apps/android/app/build.gradle.kts` 빈 출력, `./build.sh test --target core`(`weft-core` 373 passed / 11 mcp / 3 replay, `weft-ffi` 6 passed), `./build.sh test --target app --platform android`(193 tests: 191 passed, 2 skipped, 0 failed, `lintDebug` 통과), `:app:compileDebugAndroidTestKotlin` 통과.
- **남은 쟁점**: 실기기 Android(`SM-F966N` 등)에서의 `ModelsScreen` 렌더링·200% 글자·다크 모드 캡처, `ScreensTest` 실기기 실행, `libweft_llama` GGUF 추론·`pyannote` 화자 ID 영속화 실측은 `UM-09`·검수 사이클에서 확인.

#### UM-06 — macOS 6대 STT 군, 3대 LLM 군 및 공용 화자 구분 런타임 배선
- **선행**: `UM-02` (Android 트랙과 병렬 가능)
- **상태**: `완료`
- **범위**: `apps/macos/src/platform/`에 `sherpa-onnx` 로컬 런타임(`SenseVoice Small`, `Cohere Nano`, `Qwen3-ASR 0.6B`, `Whisper small`, `Nemotron Streaming`, 공용 화자 구분 `pyannote-segmentation-3.0` + `CAM++`/`TitaNet`) 및 `llama-server` 카탈로그 확장(`Qwen3/3.5`, `Hy-MT3`, `Qwen3-ASR 1.7B` GGUF) 배선. `MacOnDevice` 통합 및 `DeviceOnly` 외부 연결 0회 테스트.
- **완료 조건**: `UMAC-5`, `UMAC-7`·`UMAC-9` macOS 충족.
- **검증 근거**: `offline_models.rs`(22종 모델 + `sherpa-onnx v2.0.4` macOS arm64 아카이브 SHA-256 검증·안전 압축 해제), `sherpa_runtime.rs`(셸 미경유 `Command::new`·`ChildGuard`·임시 WAV 삭제·자식 전용 `DYLD_LIBRARY_PATH`), `diarizer.rs`(`pyannote-segmentation-3.0` + `CAM++`/`TitaNet` → `SpeakerTurn` 겹침 매핑·미설치 스킵), `local_runtime.rs`(`LlamaModel` 2 STT+8 LLM, `--reasoning off`·`-c`·`-t`·`-ngl 0`), `whisper_stt.rs`(`Whisper small` 추가·옵션 전달), `state.rs`(`MacOnDevice` + `DiarizingStt` + `OnDeviceRuntimeConfig`). `./build.sh test --target app --platform macos` 통과(114 passed, 0 failed, `unsafe_code = "deny"` 유지).
- **남은 쟁점**: 실모델 다운로드 및 실제 `sherpa-onnx v2.0.4` CLI 출력 포맷 실기기 대조는 `UM-09` 통합 검증에서 확인.

#### UM-07 — macOS `SettingsTab::Models` 유형별 그룹핑 및 모델 하위 설정 UI 개편
- **선행**: `UM-06`
- **상태**: `완료`
- **범위**: macOS `SettingsTab::Models`를 `전사 모델 (STT)` / `추론 · 번역 모델 (LLM)` / `공용 화자 구분 모델 (Diarization)` 3대 유형 그룹으로 재편하고, 기존 상단에 흩어져 있던 `TinyASR` 언어팩·스레드·언어 고정을 `TinyASR` 카드 하위로 이동하며 전 모델 종속 설정을 각 모델 카드 하위 패널로 통일. i18n 회귀 테스트 통과.
- **완료 조건**: `UMAC-8` macOS 충족, `./build.sh test --target app --platform macos` 통과.
- **검증 근거**: `apps/macos/src/{main,prefs}.rs` 개편 — `ModelFilter`(`전체 | 전사 | 추론 | 화자 구분`), 3대 유형 그룹, `TinyASR` 스레드·언어 고정·보조 모델·38개 언어팩 검색/목록의 카드 하위 귀속, 전 모델군 하위 설정 패널(`SenseVoice`·`Cohere`·`Qwen3-ASR` 고메모리 안내/hotwords/청크·`Whisper`·`Nemotron` 지연 전환·`LLM` 사고 모드/GPU/컨텍스트/스레드·`pyannote` 켜기/끄기/임베딩/임계값/최대 화자 수/스레드), `sherpa-onnx v2.0.4` 1클릭 런타임 설치 배선. `./build.sh test --target app --platform macos` 통과(i18n 미번역 한글 0건 포함).
- **남은 쟁점**: `Weft.app` 실앱 실행 스크린샷 대조는 `UM-09`/검수 사이클에서 확인.

#### UM-08 — 자체 서버(`crates/server`) 6대 STT·3대 LLM·공용 화자 구분 및 TUI/Web 유형별 UI 개편
- **선행**: `UM-02` (Android/macOS 트랙과 병렬 가능)
- **상태**: `완료`
- **범위**: `crates/server/src/{models,infer,config,admin,tui}.rs` 및 `web/{admin.html,admin.js}`에 `TinyASR`(코어 공용)·`SenseVoice Small`·`Cohere 2B`·`Qwen3-ASR`·`Whisper`·`Nemotron`, `Gemma`·`Qwen`·`Hy-MT`, 공용 화자 구분(`pyannote` + `CAM++`/`TitaNet`)을 배선하고, TUI·Web `모델` 화면을 3대 유형 그룹핑 + 모델 종속 하위 설정 구조로 정비한다.
- **완료 조건**: `UMAC-6`, `UMAC-7`·`UMAC-8` 서버 충족, `cargo test -p weft-server` 통과.
- **검증 근거**: `crates/server/src/{models,config,infer,queue,admin,tui}.rs`, `web/{admin.html,admin.js}`, `tests/ondevice_models_ui.rs` 반영. `unsafe_code = "forbid"` 유지(`TinyASR` 순수 Rust 직접 호출 + `sherpa-onnx v2.0.4`/`whisper-cli` 외부 서브프로세스). `docs/13` §7.1·§7.2·§13 URL·SHA-256 64자 정본 일치 테스트, 구 JSON 하위 호환·정규화, `parse_diarization_output`+`queue` 자동 매핑, `POST /admin/api` 모델/화자 설정 저장 및 `SetSecret` `403` 경계, TUI 60×16/80×24/120×40·`NO_COLOR`, Web `admin.js` `node --check` 및 3그룹/필터/설정 VM 검증 완료. `./build.sh test --target server` 통과(총 101 passed: lib 58, main 2, `custom_llm_ui` 4, `fallback` 8, `multi_server_e2e` 2, `ondevice_models_ui` 4, `protocol` 23).
- **남은 쟁점**: 실제 `sherpa-onnx v2.0.4` CLI 바이너리·모델 내려받기 및 `darkshire` 실기기 재배포는 `UM-09`·`UM-14`에서 확인한다.

#### UM-09 — 전 표면 온디바이스 통합 검증
- **선행**: `UM-05`, `UM-07`, `UM-08`
- **상태**: `완료`
- **범위**: Android·macOS·Server 전 표면의 모델 전환, 화자 구분 자동 배선, `DeviceOnly` 외부 연결 0회, 메모리 해제 및 회귀 통합 검증.
- **완료 조건**: `UMAC-1`–`UMAC-9` 통합 확인, 사이클 1 증거 묶음 준비.
- **검증 근거**: `main` 병합본(`b93e929`)에서 `sherpaVersion` 무변경, `cargo fmt --check`(5개 크레이트), `./scripts/build_test.sh`(57건), `weft-llama`(8건), `./build.sh test`(코어·서버·Android 191 passed/`lintDebug`), `./build.sh test --target app --platform macos`(114 passed), `node --check crates/server/web/admin.js`, Android dev APK(`libc++_shared.so`·`libsherpa-onnx-jni.so`·`libweft.so`·`libweft_llama.so`·`libweft_llama_jni.so` 패키징 확인), iOS 셸(`Debug-iphoneos/Weft.app`), macOS dev(`target/macos/Weft.app`) 전체 통과.
- **남은 쟁점**: 실기기 추론/메모리 실측은 `UM-14` 이후 소유자 플레이 항목으로 유지.

#### UM-10 — 문서·가이드·스펙·매뉴얼 최종 정합성 대조
- **선행**: `UM-09`
- **상태**: `완료`
- **범위**: `docs/11`, `13`, `14`, `18`, `specs/{processing-backends,diarization,server}.md`, `manual/{macos,server}.md`, `README.md`(≤150줄), `SUMMARY.ko.md` 최종 정합.
- **완료 조건**: 불일치·깨진 링크 0건, `README.md` ≤ 150줄.
- **검증 근거**: `docs/14`, `docs/specs/{processing-backends,diarization,server}.md`, `docs/manual/{macos,server}.md`, `README.md`(145줄), `SUMMARY.ko.md`, `scripts/admin_preview.py`(`ModelGroup` PascalCase·`RuntimeKind` snake_case 일치) 갱신 및 전 문서 상대 링크 검증 깨진 링크 0건 확인.
- **남은 쟁점**: 없음.

### Phase 1–3 — 재귀적 검수·개선 루프 (최소 3사이클)

매 사이클마다 구현 문맥 없는 새 `research` 읽기 전용 독립 검수 에이전트에 Android·macOS·Server 캡처와 테스트 출력·diff를 투입해 **Top 3 가장 어색하거나 고쳐야 할 점**(+ 가치 있는 초과 항목 허용, 사소한 즉시 수정 미산입)을 도출·가이드 선교정·재구현·검증·`--no-ff` 병합한다. 3회차 치명 결함 잔존 시 `Cycle 4` 추가.

#### UM-11 — Cycle 1: 독립 검수 → Top 3(+추가/사소) → 구현·검증·병합
- **선행**: `UM-10` | **상태**: `완료` | **완료 조건**: 증거 수집→독립 검수→§8.2 기록→가이드 선교정→구현·검증→`--no-ff` 병합, 임시 파일 삭제. | **검증 근거**: 독립 검수(치명 0, 높음 3, 추가 3, 사소 3) 수령, `docs/11`·`docs/14` 선교정 후 수정 구현·검증 통과(`weft-server`, `weft-macos` 114, Android 192 passed / 2 skipped / `lintDebug`, dev APK, macOS dev 앱) 및 `main` `--no-ff` 병합. | **남은 쟁점**: Cycle 2에서 macOS `SettingsTab::Models`·Android 실카탈로그 아코디언 캡처 확보 필수.

#### UM-12 — Cycle 2: Cycle 1 산출물 재투입 검수 → Top 3(+추가/사소) → 구현·검증·병합
- **선행**: `UM-11` | **상태**: `완료` | **완료 조건**: Cycle 1 병합본 재투입→독립 검수→§8.2 기록→구현·검증→`--no-ff` 병합, 임시 파일 삭제. | **검증 근거**: 독립 검수(치명 1, 높음 1, 중간 1, 추가 3, 사소 2) 수령, 전 항목 수정·검증 통과(Server/macOS 114/Android/`lintDebug`/dev APK/macOS dev) 및 `main` `--no-ff` 병합. | **남은 쟁점**: Cycle 3에서 macOS `온디바이스 모델` 크래시 0건·`처리 구성` 캡처·Android LLM/고RAM 캡처 재검수 필수.

#### UM-13 — Cycle 3: Cycle 2 산출물 재투입 검수 → 치명 결함 0건 확인 → 구현·검증·병합
- **선행**: `UM-12` | **상태**: `완료` | **완료 조건**: Cycle 2 병합본 재투입→치명 결함 0건 판정(잔존 시 Cycle 4)→§8.2·§8.3 갱신→`--no-ff` 병합, 임시 파일 삭제. | **검증 근거**: 최종 독립 검수 **`치명 결함 0건 (UM-14 진행 가능)`** 수령. Server Web 라이트 모드 펼침 시각 확인, 잔존 3건 수정·검증 통과(Server/macOS 114/Android/`lintDebug`) 및 `main` `--no-ff` 병합. | **남은 쟁점**: 없음.

#### UM-14 — 최종 전체 검증·앱 설치·서버 재배포 및 소유자 플레이 준비
- **선행**: `UM-13` | **상태**: `완료` | **범위**: §6 전체 검증, `./build.sh install --platform macos --mode release`, 연결 Android(`SM-F966N` 등) `adb install -r --user 0`, 로컬·`darkshire` 서버 재배포(`UMD-5`), 소유자 플레이 체크리스트 작성(`push`는 별도 요청 시). | **완료 조건**: `UMAC-10` 충족, `git status` 클린, `main` 병합 완료. | **검증 근거**: `main`(`b324746`)에서 `sherpaVersion` 무변경, `fmt`, `build_test.sh`(57건), `weft-llama`(8건), `./build.sh test`, macOS(114건), Android dev APK, iOS 셸 전체 통과. `/Applications/Weft.app` 릴리스 설치·`codesign --verify --deep --strict` 통과. Android 실기기 `TB322FC`·`2412DPC0AG` 설치 `Success` 및 에뮬레이터 `Inference`/`Speakers` 시각 확인 완료(`emulator-5554` 종료). 로컬 `org.weft.server`(PID `74427`, `8.7M`)·원격 `darkshire` `weft-server.service`(`active`, `11M`) 릴리스 재배포 완료. | **남은 쟁점**: `SM_F966N`은 배포 시점에 ADB 미연결 상태라 연결 시 동일 `adb install -r --user 0` 필요. `origin/main` `push`는 별도 요청 시까지 보류. 실기기 추론/메모리/다화자 DER 실측은 소유자 플레이 항목으로 유지.

---

## 8. 인계 방법 및 진행 기록

### 8.1 세션 인계 규칙
1. 실행 세션 시작 시 §3(확정·가정·제약), §4(읽을 문서), §7(작업 상태)을 먼저 읽는다(`UMD-1`–`UMD-5` 확정 완료).
2. 작업 상태(`대기`/`진행`/`차단`/`완료`), 검증 근거, 남은 쟁점과 §8.3 진행 기록을 같은 브랜치에서 갱신한다.
3. 문맥 압축 전·마일스톤마다 핵심 결정과 다음 단계를 §8.2·§8.3에 남긴다.

### 8.2 사이클별 독립 검수 기록
| 사이클 | 검수 입력본 | 선정 Top 3 (+추가 항목) | 사소한 즉시 수정 (미산입) | 반영 브랜치 / 검증 결과 |
|--------|-------------|-------------------------|---------------------------|-------------------------|
| Cycle 1 (`UM-11`) | `7b1f7ec` + 캡처 6종 | ① Android `DiarizingSpeechEngine` 발화 단위 리셋 → 유계 세션 컨텍스트(45초 이하 전체 / 초과 시 25초 앵커+현재 발화) 전환 ② Server `infer.rs` `--clustering.threshold`→`--clustering.cluster-threshold`, ITN `1`/`0`, `--reasoning off` Qwen 한정 및 미배선 옵션(TUI/Web) 제거 ③ Android `Diarizat...`→`Speakers`·미설치 사전 선택 보조 액션화, `admin_preview.py` ID 정본 동기화, `admin.js` 중복 `[Family]` 접두사 제거·필터 즉시 재렌더 (+ `LlamaLlm` 비-OOM/취소 unload, `diarizer.rs` `-->`, `sherpa_runtime.rs` 죽은 분기 제거, `DemoActivity` `--ez full_models`) | `diarizer.rs` `-->`, `sherpa_runtime.rs` `WhisperSmallOnnx` 제거 | `fix/2027-01-01-um11-c1-fixes` (병합·검증 통과: Server, macOS 114, Android 194/`lintDebug`) |
| Cycle 2 (`UM-12`) | `863ed96` + 캡처 10종 + 크래시 리포트 | ① [치명] macOS `TextInput::render` 내 `window.handle_input` → `canvas` Paint 단계+실제 bounds 등록(`SIGABRT` 해소) ② [높음] macOS `setting_row_stacked` 신설로 `활성 온디바이스 전사/요약 모델` 1글자 세로 붕괴 해소 ③ [중간] Server Web `diarization` 옵션 `pyannote` 1곳 단일화·필터 전환 시 `dirtyOptionCards.clear()` (+ TUI `model_options_summary_for` 정합, Android `DemoModels` 실 LLM/고RAM 연결·`DiarizationSettingsSection` 힌트 그룹핑) | Server `.check-row label` 44px 터치 영역, Android `TinyASR` 중복 `Recommended` 문구 제거 | `fix/2027-01-01-um12-c2-fixes` (병합·검증 통과: Server, macOS 114, Android/`lintDebug`/dev APK/macOS dev) |
| Cycle 3 (`UM-13`) | `fc30f4a` + 캡처 12종 | **치명 결함 0건 (`UM-14` 진행 가능)** 판정. 잔존 3건 마무리 반영: ① Server `models.rs`·`admin_preview.py` 형제 임베딩 `option_key: None` 단일화 및 `tui.rs` diarization 요약 `스레드` 포함 ② Android `ModelsScreen` `disableThinking` Qwen 계열 한정 노출(`if (supportsNoThink)`) ③ macOS `SettingsTab::Models` 설명문 6대 STT·3대 LLM·공용 화자 구분 반영 | Server Web 라이트 모드 펼침 재촬영 시각 확인 완료 | `fix/2027-01-01-um13-c3-polish` (병합·검증 통과: Server, macOS 114, Android/`lintDebug`) |

### 8.3 진행 기록
| 날짜 | 작업 | 요약 및 검증 근거 | 브랜치 |
|------|------|-------------------|--------|
| 2027-01-01 | 계획 수립 | `8cc6d22` 기준 코드·`sherpa-onnx-2.0.4.aar` 실측 및 소유자 확정(`UMD-1`–`UMD-5`)을 반영해 6대 STT·3대 LLM·공용 화자 구분(`pyannote-segmentation-3.0` + `CAM++`/`TitaNet`)·유형별 그룹핑/모델 하위 설정 UI 개편 계획(`UM-01`–`UM-14`) 작성 및 가이드·스펙·목차 연결 | `docs/2027-01-01-ondevice-model-suite-diarization` |
| 2027-01-01 | `UM-01` 완료 | HF/GitHub API 실측 및 스트림 SHA-256으로 `Qwen3-ASR`, `Whisper ONNX/GGUF`, `Nemotron`, `Gemma 4 E2B GGUF`, `Qwen3/3.5`, `Hy-MT3-1.8B`, `pyannote-segmentation-3.0`, `CAM++`, `NeMo TitaNet`, `sherpa-onnx v2.0.4` macOS/Linux 런타임 해시·라이선스를 `docs/13-model-selection.md` §13에 정본 등록 (`SenseVoice-Large`·`Qwen3-ASR` 공식 스트리밍 미공개 확정) | `docs/2027-01-01-um01-model-catalog` |
| 2027-01-01 | `UM-02` 완료 | `OnDeviceModelOptions`(7개 모델군)·`diarization_*` 필드(`diarization_enabled` 기본 true, `campplus`/`titanet`, 임계값 0.5, 최대 화자 0=자동) 및 `tinyasr_threads` 양방향 동기화, `SpeakerTurn`/`SpeakerSegment` serde·상대 겹침 매핑·자동 실행 정책, FFI 노출 완료. `docs/13` §13 `mmproj-Qwen3-ASR-0.6B-Q8_0.gguf` 해시 64자 보정. `./build.sh test --target core` 통과 | `feat/2027-01-01-um02-core-settings-diarization` |
| 2027-01-01 | `UM-08` 완료 | 자체 서버 6대 STT(`TinyASR` 코어 직접·`SenseVoice`·`Cohere 2B`·`Qwen3-ASR`·`Whisper`·`Nemotron`)·3대 LLM(`Gemma`·`Qwen`·`Hy-MT`)·공용 화자 구분(`pyannote`+`CAM++`/`TitaNet`)·`sherpa-onnx v2.0.4` 런타임 정본 해시 카탈로그, `config` 하위 호환·정규화, `infer`/`queue` 화자 구분 자동 배선, TUI/Web 3그룹+필터+종속 하위 설정 UI 완료. `node --check` 및 `./build.sh test --target server`(101 passed) 통과 | `feat/2027-01-01-um08-server` |
| 2027-01-01 | `UM-04` 완료 | `sherpa-onnx 2.0.4` 유지 상태로 `ModelCatalog.kt` 확장(`Qwen3-ASR 0.6B`·`Whisper small/turbo`·`Nemotron 160/320/1120ms`·`DIARIZATION_CATALOG`), `ModelStore.kt` `installPath` 원자적 하위 경로 설치, `OfflineSherpaSpeech.kt`/`SherpaSpeech.kt`/`LocalInference.kt`/`SpeechStream.kt` 6대 STT 단일 `KeyedIdlePool`·OOM `Retryable`+풀 해제 및 `SherpaDiarizer.kt`(코어 FFI 겹침 매핑·미설치 스킵·`DeviceOnly` 네트워크 0회) 신설 완료. `mise exec -- ./build.sh test --target app --platform android` 통과(182 passed, 2 skipped, `lintDebug` 통과) | `feat/2027-01-01-um04-android-stt-diar` |
| 2027-01-01 | `UM-03` 완료 | 심볼 격리 `crates/weft-llama` cdylib(`weft_llama_{complete,unload,free_string}` 3종만 노출, `ggml_`/`llama_` 유출 0건), C JNI 브리지(`weft_llama_jni.c`, `RTLD_NOW \| RTLD_LOCAL`, UTF-8 `byte[]`)·`libc++_shared.so` 배치 및 `build.sh` 자동 심볼 검증, `LlamaLlm.kt`(§13.3 4종, 60초 유휴 해제, 취소·`Retryable` 매핑) 구현·테스트 완료. `weft-llama` 8건, 호스트/Android 심볼 검증, `build_test.sh` 57건, `LlamaLlmTest`·`lintDebug` 통과 | `feat/2027-01-01-um03-weft-llama` |
| 2027-01-01 | `UM-06`·`UM-07` 완료 | macOS `offline_models.rs` 22종 모델·`sherpa-onnx v2.0.4` CLI 런타임 정본 추가, `sherpa_runtime.rs`·`diarizer.rs` 신설(`unsafe_code = "deny"` 유지), `local_runtime.rs`·`whisper_stt.rs`·`state.rs` 전 모델·옵션·자동 화자 구분 배선, `SettingsTab::Models` 3대 유형 그룹핑·필터·`TinyASR` 하위 이동·전 모델 하위 패널 개편. `./build.sh test --target app --platform macos` 통과(114 passed, 0 failed) | `feat/2027-01-01-um06-07-macos` |
| 2027-01-01 | `UM-05` 완료 | Android `LLAMA_CATALOG` 통합 연결 및 `LlamaLlm`/`LiteRT-LM` 공존 라우팅(상호 해제·옵션 반영), `SttSinkHandle::segment_with_speaker` FFI 확장 및 `DiarizingSpeechEngine`→`SpeechStream` 화자 ID 배선, `ModelsScreen` 4필터(`전체\|전사\|추론\|화자 구분`)·3대 유형 그룹·`TinyASR` 및 전 모델 하위 설정 아코디언·`ProcessingScreen` 화자 구분 바로가기 개편 완료. `./build.sh test --target core`(`weft-ffi` 6 passed)·`./build.sh test --target app --platform android`(191 passed, 2 skipped, `lintDebug` 통과)·`:app:compileDebugAndroidTestKotlin` 통과 | `feat/2027-01-01-um05-android-models-ui` |
| 2027-01-01 | `UM-09`·`UM-10` 완료 | `main`(`b93e929`) 전 표면 회귀·빌드(`fmt`, `build_test`, `weft-llama`, `./build.sh test`, macOS 114, Android APK `jniLibs` 5종, iOS 셸, macOS dev) 통과. `docs/14`, 스펙·매뉴얼·`README.md`(145줄)·`SUMMARY.ko.md`·`scripts/admin_preview.py` 정합 및 깨진 링크 0건 확인 | `docs/2027-01-01-um09-um10-sync` |
| 2027-01-01 | `UM-11` 완료 | Cycle 1 독립 검수(치명 0) Top 3+추가+사소 수정: Android 세션 컨텍스트 화자 구분·`Speakers` 라벨·사전 선택 보조 액션·`LlamaLlm` 전 오류/취소 unload·`DemoActivity` `full_models`, Server `--clustering.cluster-threshold`·ITN `1`/`0`·Qwen 한정 `--reasoning off`·미배선 옵션 제거·`admin_preview.py` 정본 ID·중복 `[Family]` 접두사 제거·필터 즉시 재렌더, macOS `-->` 파싱·죽은 분기 제거. Server/macOS/Android 전체 테스트·빌드 통과 | `fix/2027-01-01-um11-c1-fixes` |
| 2027-01-01 | `UM-12` 완료 | Cycle 2 독립 검수 치명 1(macOS `TextInput::render` `handle_input` `SIGABRT`→`canvas` Paint 단계 이동)·높음 1(`setting_row_stacked`로 `활성 온디바이스 전사/요약 모델` 1글자 세로 붕괴 해소)·중간 1(Server `diarization` 옵션 `pyannote` 1곳 단일화·필터 클릭 시 `dirtyOptionCards.clear()`)+추가 3+사소 2 수정. 전 플랫폼 테스트·빌드 통과 | `fix/2027-01-01-um12-c2-fixes` |
| 2027-01-01 | `UM-13` 완료 | Cycle 3 최종 독립 검수 **`치명 결함 0건`** 판정. 잔존 3건(Server 형제 임베딩 `option_key: None`·TUI 요약 스레드, Android `disableThinking` Qwen 한정, macOS `Models` 설명문 갱신) 수정 및 라이트 모드 재촬영·전 플랫폼 검증 통과 | `fix/2027-01-01-um13-c3-polish` |
| 2027-01-01 | `UM-14` 완료 | §6 전체 검증(`b324746`) 통과, `/Applications/Weft.app` 릴리스 설치·서명 검증, Android `TB322FC`·`2412DPC0AG` 설치(`SM_F966N` 미연결) 및 `Inference`/`Speakers` 시각 확인, 로컬 `org.weft.server`(PID `74427`)·`darkshire` `weft-server.service`(`active`) 릴리스 재배포 완료. `push`는 요청 시까지 보류 | `docs/2027-01-01-um14-complete` |
| 2027-01-01 | 후속 보강 | Fold7(`SM_F966N`, `17:56:00`) 설치 완료. macOS 실시간 녹음 종료 시 전체 PCM 비동기 재화자구분(`Engine::apply_speaker_turns`, `diarize_live_session_file`) + 코어 `compact_speaker_turns`/`compact_segment_speakers`(`speaker_02`·`speaker_01` → `화자 1`·`화자 2`) 연결. `build.sh install --platform macos` 기본 설치 경로를 `~/Applications`로 변경 및 재설치 | `feat/2027-01-01-macos-live-diar-home-apps` |
| 2027-01-01 | macOS 화자구분 Cycle 1 | `MicAndSystem` 가드 제거·`TinyASR` `PostDiarizingStt` 배선·`화자 다시 구분` 버튼·토스트(`ffccf1b`) 후 독립 검수 Top 3+추가+사소 수정: ① `diarizing_conv_id` 종료 `Drop` 가드·`pending` 복사본 분리·상한+최단거리 대화 매칭 ② `remap_speaker_names_by_segments`로 재구분 시 수동 `speaker_names` 스왑/고아 방지 ③ `LiveDiarizeOutcome` 오류 구분·16kHz 모노 PCM16 WAV 검증·`PostDiarizer` 상대 ms 계약 통일·`map_turns_to_wall_ms` 일시중지 분할·`docs/specs/diarization.md`/`docs/manual/macos.md` 정합 | `fix/2027-01-01-diar-c1-fixes` |
| 2027-01-01 | macOS 화자구분 Cycle 2 | Cycle 2 독립 검수 치명 1(`DiarizingStt::transcribe` `?` 전파→오류 시 `log::warn!` 후 전사 보존)·높음 2(`apply_speaker_turns` `saved` 알림 누락 수정, `run_id` 기반 `diarizing_run`·`DiarizationRunGuard`·`EmptyAudio` 오보고 해소)+추가(`remap_speaker_names_by_segments` 양방향 동률 폐기·발화 길이 가중치, `LiveDiarizeOutcome::Disabled`, 혼합 시각 안전 매핑, WAV 전용 버튼·자신/타 대화 구분 토스트) 반영 및 단위 테스트 보강 | `fix/2027-01-01-diar-c2-fixes` |
| 2027-01-01 | macOS 화자구분 Cycle 3→4 완료 | Cycle 3에서 포착된 잔존 3건 해소: ① `jobs::transcribe` 내 `providers::apply_post_diarizer` 연결(`TinyASR` 실제 큐 배선 완성·`cancel.check()?`) + `import_audio_via_dialog` 백그라운드 화자 구분 ② `SherpaDiarizer::diarize_wav_path` 병렬 `stdout` 리더 스레드(64KB 데드락 차단·WAV 제로카피) + >80KB 회귀 테스트 ③ `apply_speaker_turns`/`apply_turns_preserving_user` 기존 ID 오프셋 충돌 방지 + `engine/tests.rs` 회귀 테스트(+ `active_cid.is_empty()` 토스트·`saturating_sub/add`·`HashMap` 스펙 정합) | `fix/2027-01-01-diar-c3-fixes` |
| 2027-01-01 | macOS 화자구분 Cycle 4→5 완료 | Cycle 4 독립 검수(치명·높음 0건, 중간 2·낮음 1) 해소 후 Cycle 5 **`치명 결함 0건 (배포 가능)`** 판정(`6cfdb0f`). `~/Applications/Weft.app`, 로컬/`darkshire` 서버, Android 3대 재배포 완료 | `fix/2027-01-01-diar-c4-fixes` |
| 2027-01-01 | Android 화자구분 Cycle 1 | Fold7 실기기 `weft.db` 메타데이터·WAV 실측(`15494399` `[1,1]` 미압축, `ae5f31c5` 2화자 누락, `736349a5` `[1..17]`→`[0..16]`) 완료. 공용 `map_turns_to_wall_ms`·`apply_relative_turns_preserving_user`, FFI `PostDiarizer`/`apply_speaker_turns`/`compact_*`, Android `DiarizationCoordinator`·`readWav16kMonoPcm16`·`Recorder` 종료 재구분·`화자 다시 구분` UI 추가. Fold7 ARM64 실측 3건 통과(RTF `0.049–0.096`, PSS `256–370 MB`). Cycle 1 지적(`processLock` 통합·`diarize_live` 분리·`RECONNECTING` 재구분·`isManual` macOS 통일·`ui.act.run` 스낵바 유지·`ic_refresh_cw`·`.diarize-ffi-*` 정리·WAV 상한) 반영 | `feat/2027-01-01-android-diarization-parity` |
| 2027-01-01 | Android 화자구분 Cycle 2 | Cycle 2 독립 검수(치명·높음 0건, 중간 2·낮음 1) 해소: ① `Recorder`의 `SILENCE_MS`/`saveNow()` 중간 분할 감지·`!receiving` 생략 ② `PostDiarizer::is_ready` 사전 판정으로 비활성/미설치 시 `.rec`→임시 WAV 복사 차단 ③ `SherpaDiarizer.diarize()` `try/finally` 대칭·`not enough memory` 사유 분리·`ConversationScreen` 시각 사전검사/`UnsupportedAudio` 사유별 안내/TalkBack 라벨·`DiarizationCoordinator` 단위 테스트 추가·스펙 15행 구 문구 정합 | `feat/2027-01-01-android-diarization-parity` |
