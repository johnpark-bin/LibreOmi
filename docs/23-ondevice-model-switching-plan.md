# 23 — macOS·Android 온디바이스 전사/요약 모델 교체·실행 배선 및 3회 재귀 검수 계획 (OM-nn)

이 문서는 `c7fabd7`(2027-01-01, `WF-01`–`WF-15` 완료) 기준으로 확인된 **온디바이스 모델 교체·실행 배선 공백**—(1) macOS에서 `on_device_stt_model` 및 `on_device_llm_model` 선택 UI와 실제 로컬 추론 런타임(`llama-server` 감독기 + `Whisper` Metal/CLI) 실행 배선 부재, (2) Android에서 기존 `sherpa-onnx-2.0.4.aar`에 이미 내장된 `OfflineRecognizer`(`OfflineCohereTranscribeModelConfig`·`OfflineSenseVoiceModelConfig`)를 연결해 `TinyASR` ↔ `Cohere Transcribe 2.0 Nano` ↔ `SenseVoice Small` (+ `Nemotron 3.5` 호환)을 전환·실행하는 배선—과 최소 3회 독립 검수·개선 루프를 **별도 실행 세션이 이전 대화 없이 끝까지 구현·검증할 수 있도록** 정리한 독립 실행 계획서다.

- 기준 커밋: `c7fabd7` (2027-01-01, GitHub 원격 `johnpark-bin/Weft`)
- 선행 계획: [`docs/22-widgets-omi-fold-acp-search-plan.md`](22-widgets-omi-fold-acp-search-plan.md) (`WF-01`–`WF-15` 완료), [`docs/16-operations-ux-plan.md`](16-operations-ux-plan.md) (`OP-51`–`OP-53`)
- 상위 기준 문서: [`AGENTS.md`](../AGENTS.md), [`docs/08-dev-workflow.md`](08-dev-workflow.md), [`docs/11-ui-guide.md`](11-ui-guide.md), [`docs/13-model-selection.md`](13-model-selection.md), [`docs/18-desktop-ui-guide.md`](18-desktop-ui-guide.md), [`docs/specs/processing-backends.md`](specs/processing-backends.md)

---

## 1. 목표와 배경 (실측 기반 문제 정의)

실제 코드(`c7fabd7`)와 바이너리(`sherpa-onnx-2.0.4.aar`)를 직접 점검해 확인한 2대 플랫폼의 정확한 현황과 공백은 다음과 같다.

1. **macOS — 온디바이스 STT/LLM 모델 교체 UI 및 로컬 추론 런타임 실행 배선 부재**:
   - 코어([`crates/core/src/engine/providers.rs`](../crates/core/src/engine/providers.rs)`L306-L337`)는 이미 `Settings.on_device_stt_model == "tinyasr"`이면 코어 내장 `Telegram TinyASR`, 그 외 ID면 플랫폼 `OnDevice::stt(&model_id)`로, `on_device_llm_model`은 `OnDevice::llm(&model_id)`로 분기한다.
   - 그러나 [`apps/macos/src/state.rs`](../apps/macos/src/state.rs)(`L191-L199`, `L224-L226`)의 `MacOnDevice`는 `Err(BackendError::NotConfigured)`만 반환하는 스텁이고, `on_device_stt_model`이 비어 있을 때 `"tinyasr"`로만 자동 지정한다.
   - [`apps/macos/src/main.rs`](../apps/macos/src/main.rs)에는 `on_device_stt_model`·`on_device_llm_model`을 고르는 선택 UI가 없고, `has_any_on_device_stt_model()`도 `transcribe::tinyasr_installed(&root)`만 검사한다.
   - [`apps/macos/src/platform/offline_models.rs`](../apps/macos/src/platform/offline_models.rs)(`L82-L155`)의 **`Cohere Transcribe 2 (2B, Q8 GGUF)`**, **`Whisper large-v3-turbo (Q8)`**, **`Gemma 4 12B / 26B-A4B (QAT Q4 GGUF)`**는 공용 저장소(`~/.local/share/weft/models`) 다운로드·삭제 및 런타임 감지만 구현돼 있고, 실제 추론 실행 백엔드로 연결돼 있지 않다.
   - 한편 [`crates/server/src/models.rs`](../crates/server/src/models.rs)(`L47-L56`)와 [`crates/server/src/infer.rs`](../crates/server/src/infer.rs)에는 macOS arm64용 **`llama.cpp b13678` (`17.9 MB`, SHA-256 검증)** 내려받기·자식 프로세스 워치독(`llama-server`)으로 `Cohere Transcribe 2 (2B Q8)` 전사와 `Gemma 4` 요약을 실행하는 검증된 패턴이 이미 존재한다.
2. **Android — 기존 `sherpa-onnx 2.0.4` 내장 `OfflineRecognizer` 미연결 (`Cohere Nano` · `SenseVoice`)**:
   - 기존 [`docs/16-operations-ux-plan.md`](16-operations-ux-plan.md) `OQ-7`은 `Cohere Transcribe 2 Nano` 지원을 위해 `sherpa-onnx > v2.0.4` 정식 릴리스가 필요하다고 가정해 대기 카드(`CohereNanoPendingCard`)만 노출했다.
   - 그러나 실제 [`apps/android/app/build/sherpa/sherpa-onnx-2.0.4.aar`](../apps/android/app/build.gradle.kts)의 `classes.jar`를 `javap`로 직접 검증한 결과 **`OfflineCohereTranscribeModelConfig(encoder, decoder, language, usePunct, useItn)`**, **`OfflineSenseVoiceModelConfig(model, language, useInverseTextNormalization, qnnConfig)`**, **`OfflineRecognizer`** 클래스가 **`2.0.4`에 이미 모두 포함돼 있음**을 확인했다(`Tolk` 프로젝트에서도 동일 `sherpa-onnx 2.0.4`로 `Cohere Transcribe 2.0 Nano`·`SenseVoice Small` 동작이 실측됨).
   - 즉 **`sherpa-onnx` 버전을 올리지 않고(`AGENTS.md` §2 금지 규칙을 100% 준수하며!)** [`LocalInference.kt`](../apps/android/app/src/main/kotlin/org/libreomi/app/inference/LocalInference.kt)·[`SherpaSpeech.kt`](../apps/android/app/src/main/kotlin/org/libreomi/app/inference/SherpaSpeech.kt)·[`ModelCatalog.kt`](../apps/android/app/src/main/kotlin/org/libreomi/app/inference/ModelCatalog.kt)에 `OfflineRecognizer` + `Silero VAD` 발화 단위 전사 경로를 추가하면 **`TinyASR`(초경량·실시간 권장) ↔ `Cohere Transcribe 2.0 Nano (int8)`(고정확도·한영 혼용) ↔ `SenseVoice Small (int8)`(다국어 고속 대안)** (+ 기존 `Nemotron 3.5` 호환 유지) 전환·실행이 즉시 가능하다!

---

## 2. 범위와 제외 대상

### 2.1 포함 범위

| 영역 | 대상 경로 | 점검·구현 내용 |
|------|-----------|----------------|
| **코어 · 공용** | `crates/core/src/engine/providers.rs`, `crates/core/src/settings.rs` | macOS `OnDevice::stt`/`llm` 및 `has_llm` 경로 정합, `DeviceOnly` 모드에서 온디바이스 모델 실행(네트워크 연결 0회) 및 공개 모델 SHA-256 다운로드 허용 유지 |
| **macOS 런타임 · UI** | `apps/macos/src/state.rs`, `apps/macos/src/platform/{offline_models.rs,local_runtime.rs(신규),whisper_stt.rs(신규)}`, `apps/macos/src/main.rs`, `apps/macos/src/i18n.rs`, `apps/macos/Cargo.toml` | `MacOnDevice` 실제 구현: (1) `llama-server`(`llama.cpp b13678` 공용/자동 다운로드·유휴 자동 해제·stdin 워치독) 기반 **`Cohere Transcribe 2 2B Q8`**(실시간 VAD 발화 분할 + 파일 전사) 및 **`Gemma 4 12B` / `26B-A4B QAT Q4`**(요약·질문 LLM), (2) **`Whisper large-v3-turbo Q8`**(`whisper-rs` Metal 또는 `whisper-cli` 실행), (3) `Settings > 처리 구성`·`온디바이스 모델`에 활성 온디바이스 STT·LLM 모델 선택 UI·설치/런타임 상태·`has_any_on_device_stt_model()` 다중 모델 인식 |
| **Android 추론 · UI** | `apps/android/app/src/main/kotlin/org/libreomi/app/inference/{ModelCatalog,LocalInference,SherpaSpeech,OfflineSherpaSpeech(신규),SpeechStream}.kt`, `ui/{ModelsScreen,ProcessingScreen,Processing}.kt`, `res/values*/strings.xml` | **`sherpa-onnx 2.0.4` 유지(`build.gradle.kts` 미변경)** 상태에서 `OfflineRecognizer` + `Silero VAD` 발화 단위 전사 구현, `ModelCatalog`에 **`Cohere Transcribe 2.0 Nano (int8)`**·**`SenseVoice Small (int8)`** 정본 URL·SHA-256·메모리 기준 등록, 대기 안내 카드(`CohereNanoPendingCard`)를 실제 설치·선택 카드로 교체, `ModelsScreen`·`ProcessingScreen`에서 `TinyASR` ↔ `Cohere Nano` ↔ `SenseVoice` ↔ `Nemotron 3.5` 선택·전환·삭제 |
| **문서 · 가이드** | `docs/11-ui-guide.md`, `docs/13-model-selection.md`, `docs/16-operations-ux-plan.md`, `docs/18-desktop-ui-guide.md`, `docs/specs/processing-backends.md`, `docs/manual/macos.md`, `AGENTS.md`, `README.md`, `SUMMARY.ko.md` | UI/UX 가이드 선교정, `OQ-7`/`OP-52` `sherpa-onnx 2.0.4` 실측 정정, 신규 모델 SHA-256·사용법·플랫폼 차이 문서 현행화 |
| **재귀 검수** | `OM-09`–`OM-11` (최소 3사이클) | 독립 검수 에이전트 투입 → Top 3(+추가/사소) → 가이드 선교정 → 구현·검증·`--no-ff` 병합 |

### 2.2 제외 대상 (이 계획에서 하지 않음)

- **`sherpa-onnx` 버전 변경 (`apps/android/app/build.gradle.kts`)**: `2.0.4`에 이미 필요한 클래스가 내장돼 있으므로 변경하지 않는다(`AGENTS.md` §2 엄수).
- **Android `Qwen3-ASR 0.6B`**: Fold7 실측에서 RAM 1.98 GB·지연 3.7초·무음 오인식 이슈가 확인돼(`Tolk` 벤치마크) 1차 카탈로그에서 제외한다.
- **macOS 앱 번들 내 대용량 모델 가중치 기본 동봉**: 설치 후 공용 저장소(`~/.local/share/weft/models`) 내려받기 원칙을 유지한다.
- **iOS 셸(`apps/ios`) 기능 확장**: 코어 변경 시 빌드 가능 상태(`--platform ios`)만 유지.
- **유료 Apple Developer 서명/공증·`.dmg`, 무단 `v*` 태그·Release·Play 게시·`git push`**: 소유자 별도 요청 시에만 수행.

---

## 3. 제약, 확정 사항, 가정 및 미결 사항

### 3.1 절대 제약 (`AGENTS.md` 승계)

- **`sherpa-onnx` 버전 고정**: `apps/android/app/build.gradle.kts`의 `sherpaVersion = "2.0.4"`와 AAR SHA-256은 건드리지 않는다.
- **가이드라인 우선 & 코어 경계**: UI 변경 전 [`docs/11-ui-guide.md`](11-ui-guide.md)·[`docs/18-desktop-ui-guide.md`](18-desktop-ui-guide.md)를 먼저 교정한다. `crates/core` `unsafe_code = "forbid"`, `apps/macos` `unsafe_code = "deny"`.
- **보안 · 전송 정책 · 오프라인 불변식**: 온디바이스 모델 실행 중 외부 네트워크 연결은 **0회**여야 한다(`DeviceOnly`에서도 정상 실행, `llama-server`는 `127.0.0.1` loopback + `--offline` + 랜덤 로컬 토큰만 바인딩). 모델·런타임 파일 내려받기는 커밋 고정 URL + 소문자 SHA-256 검증 + `.part` 이어받기·원자적 교체를 강제한다.
- **다국어 · i18n · 대비 · 테스트 · Git 규칙**: Android `values/strings.xml`·`values-ko/strings.xml` 동시 추가, macOS `no_untranslated_korean_literals_in_macos_ui_sources` 통과, Catppuccin AA 4.5:1 유지, 테스트 삭제/약화 금지, [`docs/08-dev-workflow.md`](08-dev-workflow.md) §2.4 4단계 `--no-ff` 병합 준수.

### 3.2 확정 사항 (소유자 요청 및 2027-01-01 답변 반영)

| ID | 확정 내용 | 근거 |
|----|-----------|------|
| OMD-1 | macOS와 Android 모두 온디바이스 전사 모델 교체·실행 배선을 구현한다 | 2027-01-01 소유자 요청 |
| OMD-2 | **OMQ-1 확정 (macOS STT + LLM 함께 배선)**: macOS `MacOnDevice`에서 STT(**`TinyASR` · `Cohere Transcribe 2 2B Q8` · `Whisper large-v3-turbo Q8`**)와 LLM(**`Gemma 4 12B QAT Q4` · `Gemma 4 26B-A4B QAT Q4`**) 모두 선택·실행 배선한다(`llama-server` 감독기 + `Whisper` Metal/CLI) | 2027-01-01 소유자 확정 |
| OMD-3 | **OMQ-2 확정 (Android `sherpa-onnx 2.0.4` 유지 + 3종 핵심 STT + 호환)**: 기존 `sherpa-onnx 2.0.4`를 유지한 채 **`TinyASR`(초경량·실시간 권장) ↔ `Cohere Transcribe 2.0 Nano (int8)`(고정확도·한영 혼용) ↔ `SenseVoice Small (int8)`(다국어 고속 대안)** (+ 기존 설치 호환용 `Nemotron 3.5`) 선택·전환·실행을 배선한다 | 2027-01-01 소유자 확정 |
| OMD-4 | 구현 완료 후 독립 검수 에이전트 기반 **최소 3회 재귀 검수·개선 사이클**(핵심 3가지 + 가치 있는 초과 항목 허용 + 사소한 수정 건수 미산입)을 수행하고, 로컬 `main` `--no-ff` 병합 + 이 머신 `/Applications/Weft.app`·연결 Android(Galaxy Fold `SM-F966N` 등) 설치까지 완료한다(`crates/server` 변경 시 서버 재배포, `push`는 별도 요청 시) | 2027-01-01 소유자 요청 |

### 3.3 가정 (별도 반대가 없으면 실행 세션이 따르는 기본안)

| ID | 가정 내용 | 근거 / 위험 완화 |
|----|-----------|------------------|
| OMA-1 | macOS `llama-server` 런타임은 `crates/server/src/models.rs`의 검증된 `llama.cpp b13678` macOS arm64 바이너리(17.9 MB, SHA-256 고정)를 공용 런타임 경로(`~/Library/Application Support/weft-server/runtime/llama.cpp-b13678` 또는 `Weft/runtime/llama.cpp-b13678`)에서 탐지·1클릭 내려받기해 사용하며, `127.0.0.1` 임의 포트 + `--offline` + `-np 1 --cache-ram 0 --no-ui` + stdin 워치독(앱 비정상 종료 시 자식 자동 종료) + 유휴 2분 자동 해제로 메모리를 보호한다 | `crates/server/src/infer.rs` 검증 패턴 재사용, ggml 정적 심볼 충돌 0, 24GB Mac 메모리 안전 |
| OMA-2 | macOS `Whisper large-v3-turbo Q8`은 `whisper-cli` 외부 서브프로세스 방식으로 연결한다(`OM-02` 확정: `apps/macos` `unsafe_code = "deny"` 유지, 정적 `ggml` 심볼 충돌·번들 크기 증가·`codesign` 충돌 0, Homebrew `whisper.cpp` `ggml-metal.so` 자동 가속 활용) | 안전하고 빠른 Metal 가속과 릴리스 서명 호환 동시 확보 |
| OMA-3 | macOS `Cohere Transcribe 2 2B Q8`·`Whisper large-v3-turbo Q8`의 실시간 녹음(`open_live`)은 `vad_chunker.rs`(RMS 에너지 기반 공용 스트리밍 VAD)로 발화 경계(침묵 0.5초, 최대 25초, 겹침 500ms 중복 제거)를 잘라 발화 단위로 오프라인 디코딩해 `SttEvent::Segment`를 방출하고, 파일 전사(`transcribe`)는 30초 단위 VAD 분할 디코딩을 수행한다 | 오프라인 고정확도 STT 모델을 실시간·파일 가져오기·지연 전사 모두에서 일관되게 사용 |
| OMA-4 | Android `Cohere Transcribe 2.0 Nano (int8)`은 `OfflineCohereTranscribeModelConfig`가 명시 언어를 요구하는 특성이 있으므로(`language=auto` 미지원 또는 짧은 발화 오류 증가), `Settings.speech_language`가 비어 있으면 기기 언어(`ko`/`en` 등 지원 언어)로 안전 폴백하거나 UI에서 언어 지정을 안내한다(`tokens.txt`·`encoder.onnx`·`encoder.onnx.data`·`decoder.onnx`·`decoder.onnx.data` + `silero_vad.onnx`, SHA-256 고정 검증) | `Tolk` Fold7 실측에서 확인된 Cohere Nano 언어 제약 선반영 |
| OMA-5 | Android `SenseVoice Small (int8)`은 `OfflineSenseVoiceModelConfig(model, language = speech_language.ifEmpty { "auto" }, useInverseTextNormalization = true)` + `Silero VAD`로 자동 언어 감지(한·영·일·중·광둥어) 및 고속 발화 단위 전사를 실행한다 | 한국어·영어·일본어·중국어 다국어 자동 감지 대안 제공 |
| OMA-6 | 매 사이클 검수는 구현 문맥과 분리된 새 `research` 읽기 전용 서브에이전트가 수행한다 | 구현자 편향 최소화 |

### 3.4 미결 사항

**현재 설계 미결 사항 없음** — `OMQ-1`·`OMQ-2` 모두 2027-01-01 소유자 답변으로 확정돼 §3.2(`OMD-2`·`OMD-3`)로 승격했다.

---

## 4. 읽을 문서와 영향받는 코드

### 4.1 실행 세션이 먼저 읽을 문서

| 순서 | 문서 | 목적 |
|------|------|------|
| 1 | [`AGENTS.md`](../AGENTS.md) | 전역 규칙, `sherpa-onnx` 버전 금지, 검증 명령, 가이드 우선 원칙 |
| 2 | [`docs/23-ondevice-model-switching-plan.md`](23-ondevice-model-switching-plan.md) (본 문서) | macOS·Android 온디바이스 모델 교체·실행 범위, 확정(`OMD-1`–`OMD-4`), 작업 상태 |
| 3 | [`docs/08-dev-workflow.md`](08-dev-workflow.md) | 브랜치·커밋·회귀 테스트 원칙·4단계 `--no-ff` 병합·정리 절차 |
| 4 | [`docs/11-ui-guide.md`](11-ui-guide.md), [`docs/18-desktop-ui-guide.md`](18-desktop-ui-guide.md) | Android·macOS 온디바이스 모델·처리 구성 UI 기준 |
| 5 | [`docs/specs/processing-backends.md`](specs/processing-backends.md), [`docs/13-model-selection.md`](13-model-selection.md) | 온디바이스 이원화 계약, 모델 URL·크기·SHA-256 정본 |
| 6 | [`crates/server/src/infer.rs`](../crates/server/src/infer.rs), [`crates/server/src/models.rs`](../crates/server/src/models.rs) | `llama-server` b13678 다운로드·워치독·Cohere STT/Gemma LLM 호출 참조 구현 |

### 4.2 주요 영향 코드

- **macOS (`apps/macos/`)**:
  - `apps/macos/src/platform/offline_models.rs`: `llama.cpp b13678` 런타임 스펙·다운로드·검증 추가, 모델 ID/경로 헬퍼
  - `apps/macos/src/platform/local_runtime.rs` (신규): `llama-server` 자식 프로세스 감독기(포트 할당, `--offline`, 랜덤 로컬 토큰 `LLAMA_API_KEY`, stdin 워치독, 유휴 120초 자동 언로드, Cohere STT `POST /v1/audio/transcriptions` multipart + Gemma LLM `/v1/chat/completions`, 취소 처리)
  - `apps/macos/src/platform/whisper_stt.rs` (신규): `Whisper large-v3-turbo Q8` `whisper-cli` 외부 서브프로세스 실행기 + `Silero VAD` 발화 분할 어댑터(`SttBackend` 구현)
  - `apps/macos/src/state.rs`: `MacOnDevice` 실제 구현(`stt(model)` → `Cohere`/`Whisper`, `llm(model)` → `Gemma 4 12B`/`26B-A4B`, `has_llm(model)`)
  - `apps/macos/src/main.rs`, `apps/macos/src/prefs.rs`: `has_any_on_device_stt_model()` 다중 모델 검사, `SettingsTab::Models`·`Processing`에서 활성 온디바이스 STT·LLM 선택·설치·런타임 설치·상태 표시, `Live` 미설치 배너·모델명 표시(`i18n::tr` 한/영 동시 제공)
- **Android (`apps/android/`)**:
  - `apps/android/app/src/main/kotlin/org/libreomi/app/inference/ModelCatalog.kt`: `cohere-transcribe-2.0-nano-int8`·`sense-voice-small-int8` 카탈로그 추가(커밋 고정 URL·SHA-256·파일 목록·`memoryBytes`·`kind = STT`·`sttEngine = OFFLINE_COHERE / OFFLINE_SENSE_VOICE`)
  - `apps/android/app/src/main/kotlin/org/libreomi/app/inference/OfflineSherpaSpeech.kt` (신규) & `IdlePool.kt` & `SherpaSpeech.kt` & `LocalInference.kt`: `KeyedIdlePool<SttPoolKey, PooledRecognizer>`(60초 유휴 해제) 기반 `OfflineRecognizer` + `Silero VAD` 발화 단위 `SpeechEngine` 구현, 모델별 `fragileFilesFor` 검증·언어 전달·메모리 검사
  - `apps/android/app/src/main/kotlin/org/libreomi/app/ui/{ModelsScreen,ProcessingScreen,Processing}.kt`, `res/values*/strings.xml`: `CohereNanoPendingCard` 제거 → 실제 `ModelCard`(설치·선택·삭제) 통합, `ProcessingScreen` 온디바이스 STT 선택지에 `TinyASR`·`Cohere Transcribe 2.0 Nano`·`SenseVoice Small`·`Nemotron 3.5(구버전 호환)` 노출, Cohere Nano 언어 안내

---

## 5. 수용 기준 (`OMAC-1`–`OMAC-9`)

| ID | 수용 기준 | 확인 방법 |
|----|-----------|-----------|
| OMAC-1 | macOS `Settings > 온디바이스 모델`과 `처리 구성`에서 활성 온디바이스 STT(`TinyASR` / `Cohere Transcribe 2 2B Q8` / `Whisper large-v3-turbo Q8`)와 활성 온디바이스 LLM(`Gemma 4 12B QAT Q4` / `Gemma 4 26B-A4B QAT Q4`)을 선택·저장하고 재기동 후에도 유지된다 | `weft-macos` 단위 테스트 + 실앱 스크린샷 |
| OMAC-2 | macOS `has_any_on_device_stt_model()`이 선택된 온디바이스 STT 모델(TinyASR뿐 아니라 Cohere·Whisper 포함)의 실제 설치·런타임 준비 상태를 정확히 판정해 미설치 배너·녹음 가드를 올바르게 동작시킨다 | 단위 테스트 + 실앱 확인 |
| OMAC-3 | macOS `MacOnDevice`가 `llama-server`(loopback `--offline` + stdin 워치독 + 유휴 자동 해제)로 `Cohere Transcribe 2 2B Q8` STT(실시간 VAD 발화 분할 + 파일 전사)와 `Gemma 4` LLM(요약·질문)을 실행하고, `Whisper large-v3-turbo Q8` STT를 실행한다(대역 HTTP/프로세스 테스트 + 실런타임 검증) | 대역 서버·프로세스 통합 테스트 + `DeviceOnly` 외부 연결 0회 테스트 |
| OMAC-4 | Android `apps/android/app/build.gradle.kts`의 `sherpaVersion = "2.0.4"`를 **변경하지 않고** `OfflineCohereTranscribeModelConfig`·`OfflineSenseVoiceModelConfig`·`OfflineRecognizer` 경로가 컴파일·단위 테스트를 통과한다 | `git diff apps/android/app/build.gradle.kts` 0줄 + Android 단위/린트/APK 빌드 통과 |
| OMAC-5 | Android `ModelCatalog.kt`에 `Cohere Transcribe 2.0 Nano (int8)`과 `SenseVoice Small (int8)`이 SHA-256 고정 URL·용량·추정 메모리·권장 배지와 함께 등록되고, 기존 대기 안내 카드(`CohereNanoPendingCard`)가 실제 다운로드·선택·삭제 UI로 대체된다 | `ModelStoreTest`·`ScreenLogicTest` + Android 화면 확인 |
| OMAC-6 | Android `ProcessingScreen`·`ModelsScreen`에서 `TinyASR` ↔ `Cohere Transcribe 2.0 Nano` ↔ `SenseVoice Small` ↔ `Nemotron 3.5`를 자유롭게 전환할 수 있고, Cohere Nano의 명시 언어 필요 안내와 미설치 모델 선택 시 다운로드 동선이 정상 동작한다 | `ScreenLogicTest` + 에뮬레이터/실기기 확인 |
| OMAC-7 | `DeviceOnly` 모드에서 macOS·Android 모두 온디바이스 STT·LLM 실행 시 외부 네트워크 연결이 0회이며, 공개 모델·런타임 SHA-256 내려받기만 사용자 명시 클릭으로 허용된다 | 코어·macOS·Android 정책 단위 테스트 |
| OMAC-8 | 독립 검수 에이전트 기반 재귀 검수·개선 사이클이 **최소 3회**(`OM-09`–`OM-11`) 완료되고 치명 결함 0건이며 §8.2·§8.3에 근거가 남는다 | 본 문서 §8.2·§8.3 기록 및 `--no-ff` 이력 |
| OMAC-9 | §6 전체 회귀 검증(`cargo fmt`, `./build.sh test`, macOS test/install+`codesign`, Android dev APK, `./scripts/build_test.sh`)이 통과하고, 로컬 `main` 병합 + 이 머신 `/Applications/Weft.app`·연결 Android 설치가 완료된다(`push`는 별도 요청 시) | §6 검증 명령 출력 및 설치 결과 |

---

## 6. 회귀 검증 방법

```bash
# 1. Rust 포맷 검사
cargo fmt --check -p weft-core -p weft-ffi -p weft-macos -p weft-server

# 2. 전체 테스트 및 린트
./build.sh test
./build.sh test --target app --platform macos
./scripts/build_test.sh

# 3. macOS 릴리스 빌드·설치 및 서명 검증
./build.sh install --platform macos --mode release
codesign --verify --deep --strict /Applications/Weft.app

# 4. Android dev APK 빌드 (sherpa-onnx 2.0.4 유지 확인)
git diff -- apps/android/app/build.gradle.kts
./build.sh build --target app --platform android --mode dev

# 5. iOS 빌드 호환 확인(코어/FFI 변경 시)
./build.sh build --platform ios
```

---

## 7. 구현 순서, 의존 관계 및 작업 목록 (`OM-01`–`OM-12`)

```mermaid
flowchart TD
    OM01["OM-01: macOS llama-server 감독기 및 런타임 설치 (Cohere STT + Gemma LLM)"] --> OM03["OM-03: macOS MacOnDevice 통합 및 STT/LLM 모델 선택 UI"]
    OM02["OM-02: macOS Whisper large-v3-turbo Q8 실행기 + VAD 어댑터"] --> OM03
    OM04["OM-04: Android ModelCatalog 확장 (Cohere Nano · SenseVoice SHA-256)"] --> OM05["OM-05: Android OfflineRecognizer + Silero VAD 추론 배선"]
    OM05 --> OM06["OM-06: Android ModelsScreen · ProcessingScreen 다중 STT 전환 UI"]
    OM03 --> OM07["OM-07: macOS·Android 온디바이스 모델 전환 통합 검증"]
    OM06 --> OM07
    OM07 --> OM08["OM-08: 문서·가이드·스펙·매뉴얼 최종 정합"]
    OM08 --> OM09["OM-09: Cycle 1 독립 검수·개선"]
    OM09 --> OM10["OM-10: Cycle 2 독립 검수·개선"]
    OM10 --> OM11["OM-11: Cycle 3 독립 검수·개선"]
    OM11 --> OM12["OM-12: 최종 검증·설치 및 소유자 플레이 준비"]
```

> 병렬 위임 권장: macOS 트랙(`OM-01`·`OM-02` → `OM-03`)과 Android 트랙(`OM-04` → `OM-05` → `OM-06`)은 파일이 완전히 분리돼 있으므로 별도 worktree로 병렬 진행할 수 있다. 병합은 반드시 메인 세션이 의존 순서대로 1건씩 [`docs/08-dev-workflow.md`](08-dev-workflow.md) §2.4 4단계 `--no-ff`로 수행한다.

### Phase 0 — macOS·Android 온디바이스 모델 교체·실행 배선

#### OM-01 — macOS `llama-server` 감독기 및 런타임 설치 (`Cohere Transcribe 2 2B` STT + `Gemma 4` LLM)
- **선행**: 없음
- **상태**: `완료`
- **범위**:
  - `apps/macos/src/platform/offline_models.rs`: `llama.cpp b13678` macOS arm64 런타임(17.9 MB, `crates/server/src/models.rs` 동일 URL·SHA-256) 자동 감지(`WEFT_LLAMA_SERVER` → `Weft/runtime/llama.cpp-b13678` → `weft-server/runtime/llama.cpp-b13678` → `PATH`/Homebrew), 모델 ID 상수·`offline_model_paths`, 1클릭 다운로드(`.part` 이어받기)·SHA-256 검증·안전 압축 해제(경로 순회/절대경로/하드링크/외부·비-`.dylib` 심볼릭 링크 차단, `@rpath`용 동일 디렉터리 `.dylib` 별칭만 허용) 추가.
  - `apps/macos/src/platform/local_runtime.rs`(신규, `platform/mod.rs` 1줄 등록):
    - `LlamaSupervisor` 단일 감독기: `127.0.0.1:0` 임의 포트 바인딩 + loopback 전용 검증 + `--offline -np 1 --cache-ram 0 --no-ui`, `LLAMA_API_KEY` 환경변수 전용 랜덤 토큰(로그·오류 미노출), stdin 파이프 워치독 + `Drop` 종료(고아 프로세스 0), 유휴 120초 자동 해제, STT↔LLM 순차 전환(한 번에 대형 모델 1개만 유지).
    - `CohereLlamaStt` (`SttBackend`): `vad_chunker` 기반 스트리밍 VAD 분할(실시간 침묵 0.5초·상한 25초, 파일 침묵 0.65초·상한 30초) + 16 kHz 모노 PCM16 WAV 인코딩 + `crates/server/src/infer.rs` 동일 `POST /v1/audio/transcriptions` multipart 호출(`language` + `file`).
    - `GemmaLlamaLlm` (`LlmBackend`): `OpenAi::custom("http://127.0.0.1:<port>/v1", &token, model)` 재사용(`-c 16384 --reasoning off`), 취소 토큰 반영.
  - 대역 로컬 HTTP·가짜 `llama-server` 단위/통합 테스트 추가(기동·`/health` 대기·API 키 401 거부·STT/LLM 호출·순차 전환 시 이전 PID 종료·취소·유휴 해제·`Drop` 시 래퍼/자식 모두 종료·런타임 `.part` 이어받기/SHA-256/악성 심볼릭 링크 차단·loopback 전용/비-loopback 차단).
- **완료 조건**: `OMAC-3`(llama-server 부분)·`OMAC-7` macOS 충족, `weft-macos` clippy 0경고·테스트 통과.
- **검증 근거**: `cargo fmt --check -p weft-macos` 통과, `cargo clippy --locked --all-targets -p weft-macos -- -D warnings` 0경고 통과, `cargo test --locked -p weft-macos` 80 passed / 0 failed.
- **남은 쟁점**: `state.rs` `MacOnDevice` 및 모델 선택 UI 연결은 `OM-03`에서 수행. `llama-b13678`의 Cohere 전사 엔드포인트는 `crates/server/src/infer.rs`와 실제 바이너리(`strings`) 확인 결과 `/v1/audio/transcriptions` multipart를 사용함. `llama-b13678` 번들의 `@rpath/lib*.1.dylib -> lib*.X.dylib` 로딩을 위해 동일 디렉터리 내 `.dylib` 상대 심볼릭 링크만 제한 허용하고 절대경로·`..`·하위 디렉터리·비-`.dylib` 심볼릭 링크·하드링크는 모두 차단함.

#### OM-02 — macOS `Whisper large-v3-turbo Q8` 실행기 + VAD 발화 분할 어댑터
- **선행**: 없음 (`OM-01`과 병렬 가능)
- **상태**: `완료`
- **범위**:
  - `apps/macos/src/platform/whisper_stt.rs`(신규): `ggml-large-v3-turbo-q8_0.bin`을 `whisper-cli` 외부 서브프로세스로 실행하는 `SttBackend` 구현(`whisper-rs` 정적 링크 대신 외부 바이너리 채택: `apps/macos` `unsafe_code = "deny"` 유지, 빌드 시간·번들 크기 0 증가, `codesign` 무충돌, 정적 `ggml` 심볼 충돌 0, Homebrew `whisper.cpp 1.9.6` + `ggml 1.3.0` `libexec/libggml-metal.so` Metal 자동 가속 활용).
  - 탐색 경로(`WEFT_WHISPER_CLI` → `~/Library/Application Support/Weft/runtime/whisper-cli` → `PATH`·`/opt/homebrew/bin`·`/usr/local/bin`), `whisper_cli_path`·`whisper_model_path`·`whisper_ready` 헬퍼, 미설치 시 `brew install whisper-cpp` 안내 및 `NotConfigured("whisper runtime")`/`NotConfigured("whisper model")` 반환.
  - 실시간은 `vad_chunker` 기반 `LiveVadBuffer`(침묵 0.5초, 최대 25초, pre-roll/overlap 0.5초, 단일 `push` 분할 시 잔여 `pending` 보존)로 발화 단위 임시 16 kHz 모노 PCM16 WAV(0600) 생성 → 셸 미경유 `Command::new` 실행(`-m -f -l -oj -of -np -nf -sns -t`) → JSON 파싱·환각 필터(`[BLANK_AUDIO]`, `(silence)` 등) → `SttEvent::Segment` 방출; 파일 전사는 30초 상한 스트리밍 VAD 분할 + 타임스탬프 매핑(`start_at`/`end_at`, 상대 초) + 취소/`Drop` 시 `ChildGuard` 즉시 종료 및 `TempRunFiles` 임시 WAV/JSON 즉시 삭제.
- **완료 조건**: `OMAC-3`(Whisper 부분) 충족, `weft-macos` clippy 0경고·릴리스 번들 `codesign` 통과.
- **검증 근거**: `cargo fmt --check -p weft-macos` 통과, `cargo clippy --locked --all-targets -p weft-macos -- -D warnings` 통과(0경고), `cargo test --locked -p weft-macos` `85 passed; 0 failed`(가짜 `whisper-cli` 실시간 VAD 분할·JSON 파싱·언어 `""`→`auto`/`ko-KR`→`ko` 전달·취소/`Drop` 자식 종료 및 임시 WAV/JSON 삭제·누락 `NotConfigured`·환각 필터·단일 `push` 잔여 샘플 보존·실 `/opt/homebrew/bin/whisper-cli` 탐지 포함).
- **남은 쟁점**: 실제 `ggml-large-v3-turbo-q8_0.bin` 가중치 기반 실오디오 전사·Metal 속도 확인 및 `Weft.app` 릴리스 번들 `codesign` 검증은 `OM-03`·`OM-07`·`OM-12`에서 수행(`state.rs` 통합 전).

#### OM-03 — macOS `MacOnDevice` 통합 및 온디바이스 STT/LLM 모델 선택 UI
- **선행**: `OM-01`, `OM-02`
- **상태**: `완료`
- **범위**:
  - `apps/macos/src/state.rs`: `MacOnDevice::stt(model)`이 `cohere-transcribe-2.0-q8`·`whisper-large-v3-turbo-q8`을, `MacOnDevice::llm(model)`과 고유 메서드 `has_llm(model)`이 `gemma-4-12b-qat-q4`·`gemma-4-26b-a4b-qat-q4`를 실제 실행기로 연결(`weft_core::platform::OnDevice` 트레잇은 미변경, 미지원·빈 ID·모델/런타임 누락 시 명확한 `NotConfigured` 반환). `ensure_default_on_device_stt_model`로 빈 값일 때만 `tinyasr` 기본 지정하고 사용자 선택(Cohere/Whisper/Gemma) 보존. 순수 준비 판정 헬퍼(`on_device_stt_readiness_with`/`on_device_stt_readiness`/`on_device_llm_readiness_with`/`on_device_llm_readiness`) 추가.
  - `apps/macos/src/prefs.rs`: `ON_DEVICE_STT_MODELS`·`ON_DEVICE_LLM_MODELS` 상수, 선택 판정·한/영 모델 라벨(전체/축약) 헬퍼 추가.
  - `apps/macos/src/main.rs`:
    - `has_any_on_device_stt_model()`을 선택된 `on_device_stt_model` 기준(`on_device_stt_readiness().is_ready()`)으로 확장.
    - `SettingsTab::Models` 상단 `활성 온디바이스 모델` 카드(STT 3종: `TinyASR` / `Cohere Transcribe 2 2B Q8` / `Whisper large-v3-turbo Q8`, LLM 2종: `Gemma 4 12B QAT Q4` / `Gemma 4 26B-A4B QAT Q4`), 각 모델 카드의 `사용 중` 배지/`선택` 버튼, `로컬 추론 런타임` 카드(`llama.cpp b13678` 탐지 경로 + 1클릭 다운로드/진행률/취소(`DeviceOnly` 명시 클릭 허용), `whisper-cli` 탐지 + `brew install whisper-cpp` 안내/`명령 복사`/`새로고침`, `weft-server` 감지 상태) 추가.
    - `SettingsTab::Processing`에서 `STT`/`LLM == Backend::OnDevice`일 때 활성 온디바이스 모델 선택기 표시, `processing_backend_gaps`·`chat_llm_blocker`·`classify_chat_backend_error` 연동(Gemma 4 + `llama-server` 준비 시 질문하기 차단 해제, 미준비 시 `ChatShortcut::Models` 바로가기).
    - `Live` 화면 히어로 보조 줄에 선택 모델명/상태 표시 및 `LiveOnDeviceBanner` 정밀 분기(TinyASR 팩 받기 / Cohere 런타임 1클릭 설치 / Whisper 명령 복사 / 모델 탭 이동).
    - `cx.on_app_quit` 및 `Drop for WeftView`에서 `shared_llama_supervisor().shutdown()` 호출해 고아 `llama-server` 0 보장.
  - `apps/macos/src/i18n.rs` 기준 한/영 동시 제공 및 `no_untranslated_korean_literals_in_macos_ui_sources` 통과.
- **완료 조건**: `OMAC-1`, `OMAC-2`, `OMAC-3` 충족, `weft-macos` clippy 0경고·테스트 통과.
- **검증 근거**: `cargo fmt --check -p weft-macos` 통과, `cargo clippy --locked --all-targets -p weft-macos -- -D warnings` 0경고 통과, `cargo test --locked -p weft-macos` `98 passed; 0 failed`(`MacOnDevice` STT/LLM 분기·`has_llm`, 준비 상태 전 조합, `Engine` 재기동 선택 보존, `processing_backend_gaps`/`chat_llm_blocker`/`classify_chat_backend_error`, `LiveOnDeviceBanner`, `no_untranslated_korean_literals_in_macos_ui_sources` 포함).
- **남은 쟁점**: 실제 GGUF/Whisper 가중치 다운로드 기반 통합 전사·요약 및 `Weft.app` 릴리스 빌드·실앱 스크린샷 점검(Catppuccin Latte/Mocha)은 `OM-07`·`OM-09`–`OM-12`에서 수행. `weft_core::platform::OnDevice`에는 `has_llm` 메서드가 없어 `apps/macos` `MacOnDevice` 고유 메서드로 제공함.

#### OM-04 — Android `ModelCatalog.kt` 확장 (`Cohere Transcribe 2.0 Nano` · `SenseVoice Small` SHA-256 정본)
- **선행**: 없음 (macOS 트랙과 병렬 가능)
- **상태**: `완료`
- **범위**:
  - `apps/android/app/src/main/kotlin/org/libreomi/app/inference/ModelCatalog.kt`:
    - `CatalogModel`에 추론 엔진 구분(`SttEngine`: `ONLINE_NEMOTRON` | `OFFLINE_COHERE` | `OFFLINE_SENSE_VOICE`) 추가.
    - **`cohere-transcribe-2.0-nano-int8`** 등록: `MerriWit/sherpa-onnx-cohere-transcribe-2.0-nano-int8-android` 커밋 고정 URL·바이트 크기·소문자 SHA-256(`encoder.onnx`, `encoder.onnx.data`, `decoder.onnx`, `decoder.onnx.data`, `tokens.txt` + 공용 `silero_vad.onnx`), 추정 메모리 및 권장 특성 메타데이터.
    - **`sense-voice-small-int8`** 등록: `csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17` 커밋 고정 URL·바이트 크기·소문자 SHA-256(`model.int8.onnx`, `tokens.txt` + 공용 `silero_vad.onnx`), 다국어 자동 감지(한·영·일·중·광둥어) 메타데이터.
    - `ModelStoreTest`에 신규 카탈로그 SHA-256 형식·파일명·압축 검증 단위 테스트 추가.
- **완료 조건**: `OMAC-4`, `OMAC-5`(카탈로그 부분) 충족, `build.gradle.kts` 미변경 확인.
- **검증 근거**:
  - `cohere-transcribe-2.0-nano-int8`: Hugging Face `MerriWit/sherpa-onnx-cohere-transcribe-2.0-nano-int8-android` 커밋 `8c220d855c79aeeab664f04d56c0ad803c4d4521` (2026-12-28) — LFS 4개 파일(`encoder.onnx` 2,434,985 B / `encoder.onnx.data` 371,791,872 B / `decoder.onnx` 451,734 B / `decoder.onnx.data` 180,408,320 B) API `lfs.sha256` 및 저장소 `SHA256SUMS` 교차 일치, `tokens.txt` 207,432 B 직접 다운로드 SHA-256(`21ab6cd6…`) 일치 + 공용 `VAD` 643,854 B, 총 555,938,197 B (`requiresExplicitLanguage = true`, `memoryBytes = 850_000_000`).
  - `sense-voice-small-int8`: Hugging Face `csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17` 커밋 `2365baeacb507f821a0c8120fcee3d484dba7a07` (2024-07-18) — GitHub `tar.bz2`(1.05 GB, `digest: None`) 대신 int8 개별 파일 직접 수신 채택(`model.int8.onnx` 239,233,841 B API `lfs.sha256`, `tokens.txt` 315,894 B 직접 다운로드 SHA-256 `f449eb28…`) + 공용 `VAD` 643,854 B, 총 240,193,589 B (`requiresExplicitLanguage = false`, `memoryBytes = 450_000_000`).
  - `HEAD`/`Range: bytes=0-15` 실측(HTTP 200/206, `Content-Length` 일치, `Content-Encoding: None`).
  - `git diff -- apps/android/app/build.gradle.kts` 0줄 확인, `:app:testDebugUnitTest --tests "org.libreomi.app.inference.ModelStoreTest"` 및 `ScreenLogicTest` 통과(커밋 시 재확인).
- **남은 쟁점**: `docs/13-model-selection.md` §7.1의 기존 `Cohere Nano` GitHub `tar.bz2` 항목과 신규 `SenseVoice` 항목 정합은 `OM-08`에서 갱신한다. `memoryBytes`는 실기기 미측정 추정치로 `OM-07`/`OM-12`에서 점검한다.

#### OM-05 — Android `OfflineRecognizer` + `Silero VAD` 발화 단위 전사 배선 (`sherpa-onnx 2.0.4`)
- **선행**: `OM-04`
- **상태**: `완료`
- **범위**:
  - `apps/android/app/src/main/kotlin/org/libreomi/app/inference/OfflineSherpaSpeech.kt`(신규):
    - `sherpa-onnx 2.0.4`의 `OfflineRecognizer` + `OfflineCohereTranscribeModelConfig(encoder, decoder, language, usePunct = true, useItn = true)` 및 `OfflineSenseVoiceModelConfig(model, language, useInverseTextNormalization = true)` 구현.
    - `Silero VAD`로 발화 경계(침묵 0.5초, 최소 0.25초, 최대 25–30초)를 나누고 발화 종료 시 오프라인 디코딩해 `SpeechStream`에 `Segment` 방출(진행 중 오디오 버퍼 상한 보호 및 종료 시 즉시 해제).
    - `Cohere Transcribe 2.0 Nano`는 `speech_language`가 비어 있을 때 기기 기본 지원 언어(`ko`/`en` 등)로 안전 폴백(2스레드 구성으로 발열·LLM 경합 최소화).
  - `LocalInference.kt`: `OnlineRecognizer` 풀과 `OfflineRecognizer` 풀(`IdlePool`, 60초 유휴 해제)을 모두 관리하고 `chosen.sttEngine`에 따라 `SherpaSpeech` vs `OfflineSherpaSpeech`로 분기. 모델별 fragile 파일 검증을 하드코딩 `Nemotron` `tokens.txt` 해시에서 모델별 파일 해시 기반으로 일반화!
  - `SpeechStreamTest`·단위 테스트 추가.
- **완료 조건**: `OMAC-4` 충족, `./build.sh test --target app --platform android` 통과.
- **검증 근거**:
  - `javap`로 `sherpa-onnx-2.0.4.aar`의 `classes.jar` 내 `OfflineRecognizer`, `OfflineRecognizerConfig`, `OfflineModelConfig`, `OfflineCohereTranscribeModelConfig`, `OfflineSenseVoiceModelConfig`, `OfflineStream`, `OfflineRecognizerResult`, `Vad`, `VadModelConfig`, `SileroVadModelConfig` 시그니처와 기본 생성자 직접 확인.
  - `OfflineSherpaSpeech.kt`(신규): `resolveCohereLanguage`(14개 지원 언어 → 기기 언어 → `"en"`), `resolveSenseVoiceLanguage`(빈 값/미지원 → `"auto"`), `offlineRecognizerConfig`(`numThreads = 2`, Cohere `usePunct`/`useItn`, SenseVoice `useInverseTextNormalization`), `UtteranceBuffer`(32초 상한, `drain`/`clear` 즉시 해제), `OfflineSpeechCore`, `OfflineSherpaSpeech`(`Silero VAD` 침묵 0.5s·최소 0.25s·최대 25s, `OfflineStream.release()` 보장).
  - `IdlePool.kt`: `KeyedIdlePool<K, T>` 추출 및 기존 `IdlePool<T>` 호환 래퍼 유지. `LocalInference.kt`: 단일 `KeyedIdlePool<SttPoolKey, PooledRecognizer>`(60초 유휴 해제)로 온라인·오프라인 인식기를 전환 시 동시 상주 없이 관리하고 `SttEngine`별로 `SherpaSpeech` / `OfflineSherpaSpeech` 분기(`DeviceOnly` 외부 연결 0회).
  - `SherpaSpeech.kt`: `fragileFilesFor(model)` / `fragileFilesIntact(dir, model)` 일반화(`Nemotron` 기존 `silero_vad.onnx`·`tokens.txt` 검증 계약 유지, 직접 수신 파일 5 MB 이하 SHA-256 검증).
  - `git diff -- apps/android/app/build.gradle.kts` 0줄, `cargo build --locked -p weft-ffi --lib` 통과, `:app:testDebugUnitTest --tests "org.libreomi.app.inference.SpeechStreamTest" --tests "org.libreomi.app.inference.ModelStoreTest"` 통과.
- **남은 쟁점**: 실기기(`SM-F966N`) 실제 모델 파일 다운로드·전사 확인은 `OM-07`·`OM-12`에서 수행.

#### OM-06 — Android `ModelsScreen` · `ProcessingScreen` 다중 온디바이스 STT 전환 UI
- **선행**: `OM-05`
- **상태**: `완료`
- **범위**:
  - `ModelsScreen.kt`: 기존 대기 안내 카드(`CohereNanoPendingCard`)를 제거하고, `TinyASR`(초경량·실시간 권장) 아래에 **`Cohere Transcribe 2.0 Nano (고정확도·한영 혼용)`** · **`SenseVoice Small (다국어 고속)`** · `Nemotron 3.5 (기존 호환)`을 실제 설치·진행률·취소·선택·삭제 가능한 `ModelCard`로 표시.
  - `ProcessingScreen.kt`: `OnDeviceSection`의 온디바이스 STT 선택기(`ChoiceLine`)에 `TinyASR`·`Cohere Transcribe 2.0 Nano`·`SenseVoice Small`·`Nemotron 3.5` 모두 노출하고, 미설치 모델 선택 시 `ModelsScreen(ModelFilter.STT)` 바로가기 스낵바/행 제공, `Cohere Nano` 선택 시 명시적 전사 언어 권장 안내 표시.
  - `values/strings.xml`·`values-ko/strings.xml` 동시 갱신 및 `ScreenLogicTest` 테스트 추가.
- **완료 조건**: `OMAC-5`, `OMAC-6` 충족, Android lint 오류 0·컴파일 경고 0·dev APK 빌드 통과.
- **검증 근거**:
  - `ModelsScreen.kt`: `CohereNanoPendingCard` 완전 제거, `filterPlatformModels(..., ModelFilter.STT)` 표시 순서를 `Cohere Transcribe 2.0 Nano` → `SenseVoice Small` → `Nemotron 3.5(기존 호환)`으로 정렬하고 각 카드를 실제 다운로드/진행률/취소/선택/삭제 `ModelCard`로 렌더링(Cohere 명시 언어 권장 1줄 안내 `OMA-4`, SenseVoice 자동 감지 고속 대안 안내 `OMA-5`, 선택 시 미설치 경고 `models_selected_for_stt_missing`).
  - `ProcessingScreen.kt` · `Processing.kt`: `OnDeviceSection` `ChoiceLine`에 `TinyASR`·`Cohere Transcribe 2.0 Nano`·`SenseVoice Small`·`Nemotron 3.5` 및 `optionDescriptions` 배지 노출, 미설치 선택 시 스낵바+`ModelsScreen(ModelFilter.STT)` 바로가기 행 제공, Cohere 자동 감지 선택 시 기기 폴백 언어 코드 안내 노출, `effectiveOnDeviceSttId`·`onDeviceSttGap`·`ModelManager.isReady` 신규 2개 ID 정밀 판정 갱신.
  - `values/strings.xml` · `values-ko/strings.xml`: `models_cohere_nano_pending`·`models_cohere_nano_name` 제거 및 신규 한/영 문자열 동시 추가.
  - `Fakes.kt` · `ScreensTest.kt` · `ScreenLogicTest.kt`: 기존 `CohereNanoPendingCard` 대기 문구 단언을 실제 `ModelCard`/전환 UI 단언으로 갱신하고, `:app:testDebugUnitTest :app:compileDebugAndroidTestKotlin :app:lintDebug :app:assembleDebug` 통과(아래 최종 실행 근거 반영).
- **남은 쟁점**: 에뮬레이터/실기기(`SM-F966N`) 실제 렌더링 캡처 및 `connectedDebugAndroidTest`는 `OM-07`·`OM-12`에서 수행.

#### OM-07 — macOS · Android 온디바이스 모델 전환 통합 검증
- **선행**: `OM-03`, `OM-06`
- **상태**: `완료`
- **범위**: macOS·Android 양쪽에서 모델 전환(`TinyASR` ↔ `Cohere` ↔ `Whisper`/`SenseVoice`, macOS `Gemma 4` LLM), `DeviceOnly` 외부 연결 0회, 미설치→다운로드→선택→삭제 상태 전이 통합 검증 및 회귀 확인.
- **완료 조건**: `OMAC-1`–`OMAC-7` 통합 확인, 사이클 1 증거 묶음 준비.
- **검증 근거**: `337b033` 기준 통합 통과 — `git diff c7fabd7..HEAD -- apps/android/app/build.gradle.kts` 0줄, `cargo fmt --check`, `./build.sh test`(코어·FFI·서버·Android 단위·린트 통과), `./build.sh test --target app --platform macos`(98 passed), macOS 릴리스 번들·`WeftWidget.appex` `codesign --verify --deep --strict`, Android dev APK 빌드 통과. 로컬 `~/.local/share/weft/models/` 내 `cohere-transcribe-2.0-Q8_0.gguf`·`mmproj`·`tinyasr-*` 6종 확인.
- **남은 쟁점**: 실제 가중치 추론·실기기 측정은 `OM-12` 및 소유자 확인 체크리스트로 관리.

#### OM-08 — 문서·가이드·스펙·매뉴얼 최종 정합성 대조
- **선행**: `OM-07`
- **상태**: `완료`
- **범위**: `docs/11-ui-guide.md`, `docs/13-model-selection.md`, `docs/16-operations-ux-plan.md`, `docs/18-desktop-ui-guide.md`, `docs/specs/processing-backends.md`, `docs/manual/macos.md`, `README.md`(≤150줄 유지), `SUMMARY.ko.md`가 Phase 0 결과와 일치하는지 최종 점검·보정한다.
- **완료 조건**: 문서·코드 불일치 0건, 깨진 상대 링크 0건, `README.md` 150줄 이하 유지.
- **검증 근거**: 9개 문서(`docs/23`, `docs/11`, `docs/13`, `docs/16`, `docs/18`, `docs/specs/processing-backends.md`, `docs/manual/macos.md`, `README.md`, `SUMMARY.ko.md`)를 `OM-01`–`OM-06` 구현 코드와 대조·갱신. `ModelCatalog.kt` 정본 자동 교차 검사 통과(`COHERE_NANO` 5파일+VAD = `555,938,197 B`, `SENSE_VOICE` 2파일+VAD = `240,193,589 B` URL·크기·SHA-256 100% 일치), 상대 마크다운 링크 262건 중 깨짐 0건, `wc -l README.md` 144줄(≤150), `git diff -- apps/android/app/build.gradle.kts` 0줄 확인.
- **남은 쟁점**: 코드 측 잔여 문구 점검 후보(`OM-09` Cycle 1 검수 전달): `apps/macos/src/main.rs:12596-12629`의 `기타 모델 안내` 카드(`Cohere Nano` `"준비 중"` 및 하단 `llama-server` `"연동 안내만 제공"` 문구)가 `OM-01`·`OM-03` 이후 구버전 문구로 남아 있으며, Android `AboutScreen`의 `SenseVoice` FunASR 모델 라이선스 출처 표기 여부도 함께 점검할 것. (`OM-07`은 통합 검증 후 메인 세션이 `완료` 전환.)

---

### Phase 1–3 — 재귀적 검수·개선 루프 (최소 3사이클)

매 사이클마다 구현 문맥과 분리된 새 `research` 읽기 전용 독립 검수 에이전트에 증거 묶음(`/tmp/weft-om-audit-c<N>/`, 검수 후 삭제)을 투입해 **Top 3 가장 어색하거나 고쳐야 할 점**(+ 보완 가치가 명확한 3개 초과 항목 허용, 사소한 즉시 수정 미산입)을 도출·가이드 선교정·구현·검증·`--no-ff` 병합한다. 3회차에서도 치명 결함(크래시·고아 `llama-server` 프로세스·`DeviceOnly` 누수·`sherpa-onnx` 버전 변경·대비 실패·데이터 유실)이 남으면 `Cycle 4`를 추가한다.

- **매 사이클 증거 묶음**:
  1. macOS 실앱 캡처(Dark Mocha + Light Latte + English): `Settings > 온디바이스 모델`(STT 3종 + LLM 2종 + `llama.cpp` 런타임 상태·선택 배지), `Settings > 처리 구성`(온디바이스 STT/LLM 모델 선택), `Live`(선택 모델 배너·전환 상태).
  2. Android 캡처(Phone/Fold, Dark/Light, 한/영): `ModelsScreen`(STT 필터: `TinyASR` + `Cohere Nano` + `SenseVoice` + `Nemotron`), `ProcessingScreen`(온디바이스 STT 선택기 + 미설치 바로가기 + Cohere 언어 안내).
  3. 테스트 출력·`git diff --stat`·`git diff -- apps/android/app/build.gradle.kts`(0줄 확인).

#### OM-09 — Cycle 1: 독립 검수 → Top 3(+추가/사소) → 구현·검증·병합
- **선행**: `OM-08`
- **상태**: `완료`
- **완료 조건**: 증거 수집 → 독립 검수 → §8.2 기록 → 가이드 선교정 → 구현·검증 → `--no-ff` 병합, 임시 파일 삭제.
- **검증 근거**: `337b033` 기준 독립 검수(`research`) → 치명 1건(`GemmaLlamaLlm::complete` `.proxy(None)` 누락)·높음 2건(macOS `In Use` 미설치 오표시/중복 `TinyASR` 행/`On-Device LLM` 해제 부재, `LlamaSupervisor` 프로세스 그룹 종료/`BusyLease` 보호)·추가(`CohereLlamaStt` 겹침 중복 제거·`file.size`/`nlink()` 검증·RTL bidi·Android `hasTinyAsr=false` 선택 UI·경고 모델명·`SpeechStream.start()` 예외 `close()`·`SenseVoice` 고지) 수정 → `a7020b1`, `66bf992`, `fe30660` `--no-ff` 병합(macOS 105 passed, Android 175 passed, `build.gradle.kts` 0줄 diff).
- **남은 쟁점**: 없음.

#### OM-10 — Cycle 2: Cycle 1 산출물 재투입 검수 → Top 3(+추가/사소) → 구현·검증·병합
- **선행**: `OM-09`
- **상태**: `완료`
- **완료 조건**: Cycle 1 병합본 재투입 → 독립 검수 → §8.2 기록 → 가이드 선교정 → 구현·검증 → `--no-ff` 병합, 임시 파일 삭제.
- **검증 근거**: `fe30660` 실모델·실카탈로그 기준 재검수(`research`) → 치명 0건, Top 3(Android `Cohere Nano`/`SenseVoice` 3화면 매몰 해소·빈 `onDeviceSttModel` → `TinyASR` 기본 해석, macOS `None → Not Selected`·`RuntimeMissing` 분리·`Installed` 칩 통일·`Cohere` 줄바꿈·섹션 헤더) + 추가(`Cohere Nano` 라이선스 고지, `ko→en→ja→zh` 정렬, 이중 괄호 제거, 손자 프로세스 `SIGKILL` 안전망) 수정 → `b76713b`, `e882199` `--no-ff` 병합(macOS 106 passed, Android 175 passed, `build.gradle.kts` 0줄 diff).
- **남은 쟁점**: 없음.

#### OM-11 — Cycle 3: Cycle 2 산출물 재투입 검수 → 치명 결함 0건 확인 → 구현·검증·병합
- **선행**: `OM-10`
- **상태**: `완료`
- **완료 조건**: Cycle 2 병합본 재투입 → 치명 결함 0건 판정(잔존 시 `Cycle 4` 추가) → §8.2·§8.3 갱신 → `--no-ff` 병합, 임시 파일 삭제.
- **검증 근거**: `e882199` 실모델·실카탈로그 기준 재검수(`research`) → **치명 결함 0건, `Cycle 3 통과 (OM-12 진행 가능)`** (`build.gradle.kts` 0줄 diff 재확인). 권장 [보통] 패치(`ModelsScreen.kt` `TinyAsrOverviewCard` 미설치 시 `models_selected_for_stt_missing` + `warn` 색상 분리) 반영.
- **남은 쟁점**: 없음.

#### OM-12 — 최종 전체 검증·설치 및 소유자 플레이 준비
- **선행**: `OM-11`
- **상태**: `완료`
- **범위**: §6 전체 검증 실행, `./build.sh install --platform macos --mode release`로 `/Applications/Weft.app` 설치·`codesign`·실행 확인, 연결 Android 기기(`SM-F966N` 등) `adb install -r --user 0` 설치, `crates/server` 변경 시 로컬·`darkshire` 서버 재배포(`OMD-4`), 소유자 플레이 체크리스트 정리(`origin/main` `push`는 별도 요청 시에만).
- **완료 조건**: `OMAC-8`, `OMAC-9` 충족, `git status` 클린, 모든 브랜치 `main` `--no-ff` 병합 완료.
- **검증 근거**: `e131466` 기준 §6 전체 통과 — `git diff c7fabd7..HEAD -- apps/android/app/build.gradle.kts` 0줄(`sherpa-onnx 2.0.4` 유지), `cargo fmt --check`(4크레이트), `./build.sh test`(코어·FFI·서버·Android 단위·린트 통과), `./build.sh test --target app --platform macos`(106 passed), `./scripts/build_test.sh`(56건), `./build.sh install --platform macos --mode release`(`/Applications/Weft.app` 원자적 교체·`codesign --verify --deep --strict`·실행 PID `45913`), Android dev APK, iOS 빌드(`apps/ios/build/Debug-iphoneos/Weft.app`). Android 3대(`TB322FC`, `2412DPC0AG`, `SM_F966N`) `-r --user 0` 설치(`Success`, 데이터 보존). `crates/server` 직접 변경 없음(공용 `OpenAi::without_proxy()` 기본 `false`, `./build.sh test --target server` 통과) → 서버 재배포 불필요. 에뮬레이터 종료 및 임시 `/tmp/weft-om-*` 삭제 완료.
- **남은 쟁점**: `origin/main` `push`는 소유자 별도 요청 시까지 보류. 소유자 실기기 확인 체크리스트: (1) macOS `Cohere Transcribe 2 2B Q8`·`Whisper large-v3-turbo Q8`·`Gemma 4 12B/26B-A4B` 실모델 녹음/요약/질문·`DeviceOnly` 동작, (2) Android `SM_F966N` `Cohere Transcribe 2.0 Nano`·`SenseVoice Small` 실제 다운로드·전사·메모리(`memoryBytes` 실측)·명시 언어 폴백, (3) `Settings > 온디바이스 모델` `Local Inference Runtimes` 카드 및 `ProcessingScreen` `OnDeviceSection` 최종 육안 점검, (4) 후속 낮음 항목(macOS `Installed` 칩 위치·언어팩 정렬 `ko→en→ja→zh`, `TinyAsrPacksToggleCard` 전용 리소스).

---

## 8. 인계 방법 및 진행 기록

### 8.1 세션 인계 규칙

1. 실행 세션 시작 시 §3(확정·가정·제약), §4(읽을 문서·영향 코드), §7(작업 상태)을 먼저 읽는다. `OMD-1`–`OMD-4`는 확정 완료됐으므로 추가 확인 없이 바로 구현을 시작한다.
2. 작업을 시작(`진행`), 차단(`차단`), 완료(`완료`)할 때마다 같은 브랜치에서 §7의 상태·검증 근거·남은 쟁점과 §8.3 진행 기록을 갱신한다.
3. 문맥 압축 전·마일스톤마다 핵심 결정·변경 경로·다음 단계를 §8.2와 §8.3에 남겨 문서만으로 다음 세션이 즉시 이어받을 수 있게 한다.

### 8.2 사이클별 독립 검수 기록

| 사이클 | 검수 입력본 | 선정 Top 3 (+추가 항목) | 사소한 즉시 수정 (미산입) | 반영 브랜치 / 검증 결과 |
|--------|-------------|-------------------------|---------------------------|-------------------------|
| Cycle 1 (`OM-09`) | `337b033` (macOS 합성 HOME + Android 에뮬레이터 + 코드 검수) | **치명 1건**: (1) [치명] `GemmaLlamaLlm::complete` `.proxy(None)` 누락(`DeviceOnly` 프록시 우회 가능성). (2) [높음] macOS `In Use` 미설치 오표시·중복 `TinyASR` 행·`On-Device LLM` 해제 부재·라벨/`short_path` 불일치·구버전 `"준비 중"` 문구. (3) [높음] `LlamaSupervisor` 3s 초과 시 구/신 동시 상주 & 취소 후 `BusyLease` 조기 해제. 추가: `CohereLlamaStt` 겹침 중복 제거·공용 VAD/문서 정합, Android `hasTinyAsr=false` 선택 UI 소실·경고 모델명·`SpeechStream.start()` 예외 시 `close()`, Cycle 2 실상태 캡처 하네스 정정 | RTL bidi isolate, `offline_models.rs` 크기 재검증·`nlink() > 1` 차단, `Live` 영문 자동 감지 배너 간결화 | `a7020b1`, `66bf992`, `fe30660` (`--no-ff` 병합, macOS 105 / Android 175 passed) |
| Cycle 2 (`OM-10`) | `fe30660` (macOS `WEFT_MODELS_DIR` 실모델 + Android `MainActivity` 실카탈로그) | **치명 0건**. Top 3: (1) [높음] Android `Cohere Nano`/`SenseVoice`/`Nemotron` 3화면 매몰, (2) [높음] Android 빈 `onDeviceSttModel` → 구버전 `Nemotron` 기본 해석, (3) [중간] macOS `None · Model Required`·`Cohere 2.27 GB` 줄바꿈·`Installed` 칩 불일치·섹션 헤더. 추가: `Cohere Nano` 라이선스 고지, `ko→en→ja→zh` 정렬, 이중 괄호 제거, `FlowRow` 가로 버튼 | 손자 프로세스 `SIGKILL` 안전망, `TinyASR` 내장 준비 문구, `Cohere` `llama_present == false` 안내 | `b76713b`, `e882199` (`--no-ff` 병합, macOS 106 / Android 175 passed) |
| Cycle 3 (`OM-11`) | `e882199` (macOS 실모델 + Android `MainActivity` 실카탈로그 재캡처) | **치명 0건, 통과 (`OM-12` 진행 가능)**. 마무리 반영: `TinyAsrOverviewCard` 미설치 선택 시 `models_selected_for_stt_missing` + `warn` 색상 분리 | macOS `Installed` 칩 위치·언어팩 정렬·리소스 분리 등 낮음 항목은 후속 개선 메모 유지 | `fix/2027-01-01-om11-c3-polish` (`--no-ff` 병합) |

### 8.3 진행 기록

| 날짜 | 작업 | 요약 및 검증 근거 | 브랜치 |
|------|------|-------------------|--------|
| 2027-01-01 | 계획 수립 | `c7fabd7` 코드 및 `sherpa-onnx-2.0.4.aar` `javap` 실측(`OfflineCohereTranscribeModelConfig`·`OfflineSenseVoiceModelConfig` 이미 내장 확인, macOS `MacOnDevice` 스텁·모델 선택 UI 부재 확인) 및 소유자 확정(`OMD-1`–`OMD-4`)을 반영해 `OM-01`–`OM-12` 계획 작성, 가이드(`docs/11`·`18`)·스펙(`processing-backends`)·`docs/16` `OQ-7` 충돌 해소 및 목차(`AGENTS.md`·`README.md`·`SUMMARY.ko.md`·`docs/08`) 연결 | `docs/2027-01-01-ondevice-model-switching-plan` |
| 2027-01-01 | `OM-04` 완료 | `ModelCatalog.kt`에 `SttEngine`·`requiresExplicitLanguage`·`COHERE_NANO_MODEL_ID`(`MerriWit` 커밋 `8c220d85…`, 6파일 555,938,197 B)·`SENSE_VOICE_MODEL_ID`(`csukuangfj` 커밋 `2365baea…`, 3파일 240,193,589 B) 추가, `ModelStoreTest`·`ScreenLogicTest` 검증 및 `build.gradle.kts` 0줄 diff 확인 | `feat/2027-01-01-om04-android-catalog` |
| 2027-01-01 | `OM-01` | macOS `llama.cpp b13678` 런타임 감지·`.part` 이어받기·SHA-256 검증·안전 압축 해제(`offline_models.rs`), `LlamaSupervisor` 단일 감독기(loopback `--offline`, `LLAMA_API_KEY` env, stdin 워치독·`Drop` 정리, 유휴 120초 해제, STT↔LLM 순차 전환)·`CohereLlamaStt`(`POST /v1/audio/transcriptions` multipart + 스트리밍 VAD)·`GemmaLlamaLlm`(`OpenAi::custom`) 구현 및 가짜 서버 테스트 완료(`cargo fmt --check`, `clippy -D warnings`, `cargo test --locked -p weft-macos` 80 passed) | `feat/2027-01-01-om01-macos-llama-runtime` |
| 2027-01-01 | `OM-02` | `whisper-cli` 외부 서브프로세스 방식 확정(`unsafe_code = "deny"`, 번들 0 증가, `codesign` 무충돌, Homebrew `ggml-metal.so` 가속) 및 `apps/macos/src/platform/whisper_stt.rs`(`WhisperCliStt` `SttBackend`, VAD 분할·JSON 파싱·언어 정규화·환각 필터·임시 WAV/자식 RAII 정리) 구현, `weft-macos` fmt·clippy 0경고·테스트 `85 passed; 0 failed` | `feat/2027-01-01-om02-macos-whisper-stt` |
| 2027-01-01 | `OM-05` 완료 | `sherpa-onnx 2.0.4` 유지 상태에서 `OfflineSherpaSpeech.kt`(Cohere/SenseVoice `OfflineRecognizer` + `Silero VAD` + `UtteranceBuffer` 상한 + 언어 폴백), `KeyedIdlePool` 통합 풀, `fragileFilesFor` 모델별 검증 일반화 및 `SpeechStreamTest` 검증 완료 | `feat/2027-01-01-om05-06-android` |
| 2027-01-01 | `OM-06` 완료 | `CohereNanoPendingCard` 제거 후 `ModelsScreen`·`ProcessingScreen`에 `TinyASR`·`Cohere Nano`·`SenseVoice`·`Nemotron` 다중 STT 전환 UI, 미설치 바로가기, Cohere 명시 언어/폴백 안내, `Processing.kt` 정밀 ID 판정, 한/영 문자열 및 `ScreenLogicTest`·`ScreensTest` 갱신 완료 | `feat/2027-01-01-om05-06-android` |
| 2027-01-01 | `OM-03` | macOS `MacOnDevice` 실연결(`CohereLlamaStt`/`WhisperCliStt`/`GemmaLlamaLlm`·`has_llm`·재기동 선택 보존·종료 시 `shutdown()`), 준비 상태 헬퍼·`has_any_on_device_stt_model()` 확장, `Models`/`Processing`/`Live` 선택·배지·`llama.cpp` 1클릭 설치·`whisper-cli` 복사 UI, `processing_backend_gaps`/`chat_llm_blocker` 연동(`weft-macos` fmt·clippy 0경고·`98 passed; 0 failed`) | `feat/2027-01-01-om03-macos-wiring-ui` |
| 2027-01-01 | `OM-08` 완료 | 9개 문서(`docs/11`·`13`·`16`·`18`·`23`·`specs/processing-backends.md`·`manual/macos.md`·`README.md`·`SUMMARY.ko.md`)를 `OM-01`–`OM-06` 실구현(`llama.cpp b13678` `/v1/audio/transcriptions` multipart·`.dylib` 동일 디렉터리 상대 심볼릭 링크 제한 허용, `whisper-cli` 외부 서브프로세스, `MerriWit` `8c220d85`·`csukuangfj` `2365baeacb` int8 개별 파일, `KeyedIdlePool`)과 정합 갱신. `ModelCatalog.kt` URL·크기·SHA-256 100% 일치, 상대 링크 262건 깨짐 0건, `README.md` 144줄 확인(`OM-07` 미변경) | `docs/2027-01-01-om08-doc-alignment` |
| 2027-01-01 | `OM-07`·`OM-09`–`OM-12` 완료 | `OM-07` 통합 검증, 3회 독립 재귀 검수(Cycle 1 치명 1건 `.proxy(None)` 등 수정, Cycle 2–3 치명 0건 통과) 및 `e131466` 기준 §6 전체 검증(`build.gradle.kts` 0줄 diff, `fmt`, `./build.sh test`, macOS 106 passed, `build_test.sh` 56건, `./build.sh install --platform macos --mode release` PID `45913`, Android dev APK, iOS 빌드) 통과. Android 3대(`TB322FC`, `2412DPC0AG`, `SM_F966N`) 설치(`Success`) 완료 | `docs/2027-01-01-om12-complete` |
