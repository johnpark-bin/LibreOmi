# 13 — 모델과 업체 선정

[`12-native-rewrite-plan.md`](12-native-rewrite-plan.md) RW-03의 산출물이다. 지금 내용은 공식 자료로만
고른 **1차 선정**이고, 실기기와 Mac에서 측정한 값은 아직 없다(§9).

- 확인 날짜: 초판 표의 값은 2026-12-24에, 온디바이스 전사의 `Telegram TinyASR` 평가와 `Cohere Transcribe 2 Nano`·`sherpa-onnx` 최신 상태는 2026-12-31에, `sherpa-onnx 2.0.4` 내장 `OfflineRecognizer` 실측 및 `Cohere Nano`·`SenseVoice Small (int8)` Android 정본 파일/해시와 macOS 온디바이스 런타임(`llama.cpp b13678`·`whisper-cli`) 채택은 2027-01-01에, 통합 온디바이스 모델 확장(6대 STT·3대 LLM·공용 화자 구분 `pyannote-segmentation-3.0` + `CAM++`/`TitaNet`·`sherpa-onnx v2.0.4` macOS/Linux 런타임) 정본 해시는 §13(`UM-01`, 2027-01-01)에 갱신했다.
- "자체 발표"는 모델을 만든 쪽이 직접 잰 값이다. 조건이 서로 달라 표 사이에 비교하지 않는다.
- CER은 글자 오류율, WER은 단어 오류율이고 낮을수록 좋다. FLEURS는 깨끗한 낭독 음성이라 웨어러블로
  녹음한 대화의 정확도를 보여 주지 않는다.
- 공식 페이지에서 찾지 못한 값은 "미확인"이라고 적었다.

## 1. 결론

| 구성 | 단계 | 기본 | 대안 |
|------|------|------|------|
| 온디바이스 | 전사 | **이원화 선택 운영(2026-12-31 결정, 2027-01-01 연결 완료)**:<br>① 초경량·실시간: Telegram TinyASR INT4 (`dkaraush/tinyasr`, `ko`/`en`/`ja`/`zh` + `tinylid`)<br>② 고정확도·한영 혼용: Cohere Transcribe 2.0 Nano int8 (`sherpa-onnx 2.0.4`, 발화 단위) | SenseVoice Small int8 (`sherpa-onnx 2.0.4`, 다국어 고속·자동 감지 대안), Nemotron 3.5 ASR Streaming 0.6B int8 (`sherpa-onnx 2.0.4`, 기존 설치 호환 비권장 대안) |
| 온디바이스 | LLM | Gemma 4 E2B (LiteRT-LM) | Gemma 4 E4B (LiteRT-LM) |
| 자체 서버 | 전사 | Cohere Transcribe 2 (2B) Q8 (`llama-server`) | Whisper large-v3-turbo Q8 (whisper.cpp) |
| 자체 서버 | LLM | Gemma 4 26B-A4B QAT Q4 (`llama-server`) | Gemma 4 12B QAT Q4 (`llama-server`) |
| 클라우드 | 전사 | Gemini Transcribe 1 / Transcribe Live 1 | Deepgram Nova-3 |
| 클라우드 | LLM | Gemini 3.5 Flash-Lite | Claude Haiku 5.5, OpenAI GPT-6 Luna |

앱의 기본 구성은 온디바이스 전사와 클라우드 LLM이다(결정 D-7). 온디바이스와 자체 서버의 로컬 LLM은 자원이 넉넉한
사용자의 선택지다. 자체 서버는 로컬 LLM 대신 Claude Code, Codex, Antigravity에 요약을 맡길 수 있다(§5.1).

구현에 영향을 주는 점은 네 가지다.

1. **온디바이스 전사는 초경량 상시(`Telegram TinyASR`)와 고정확도·한영 혼용(`Cohere Transcribe 2 Nano`) 두 경로를 모두 도입해 사용자가 선택 운영한다(2026-12-31 결정, [`16-operations-ux-plan.md`](16-operations-ux-plan.md) OD-10–OD-12).**
   - **2027-01-01 정정(`javap` 실측)**: 기존(2026-12-31)에는 `Cohere Transcribe 2 Nano` 지원을 위해 `sherpa-onnx > v2.0.4`가 필요하다고 가정했으나, 실제 `sherpa-onnx-2.0.4.aar`의 `classes.jar`를 확인한 결과 `OfflineRecognizer`, `OfflineCohereTranscribeModelConfig`, `OfflineSenseVoiceModelConfig`가 **`2.0.4`에 이미 모두 내장**돼 있었다. 따라서 `sherpa-onnx` 버전을 올리지 않고(`build.gradle.kts` 미변경) `Cohere Transcribe 2.0 Nano (int8)`과 `SenseVoice Small (int8)`을 Android에 연결했다([`23-ondevice-model-switching-plan.md`](23-ondevice-model-switching-plan.md) `OM-04`–`OM-06`). `litert-community/cohere-transcribe-2.0-nano` `.litertlm` 변환본은 여전히 영어 고정이라 한국어에 쓸 수 없다.
   - `Telegram TinyASR`(`dkaraush/tinyasr`)는 외부 의존성이 없는 순수 Rust 라이브러리(2026-12-29 Apache-2.0 전환)로 `sherpa-onnx` 버전 제약과 무관하게 `crates/core`에 직접 통합할 수 있다. 한·영·일·중 4팩 합계 ~145 MiB, RAM ~100–120 MiB, Galaxy Z Fold7 48× 실시간(공식 발표)과 용어 바이어싱을 제공한다. 다만 단일 언어 세션 구조라 한영 혼용 실측이 필요하다.
2. **Cohere 모델은 스트리밍을 하지 않는다.** VAD로 자른 발화가 끝날 때마다 자막이 나온다. 말하는
   도중의 자막이 꼭 필요하면 온디바이스는 대안 모델을 쓴다.
3. **Gemini 실시간 세션은 10분까지다.** 코어의 클라우드 클라이언트가 끊김 없이 다시 연결해야 한다.
4. **OpenAI 호환 어댑터 하나로 서버 LLM과 클라우드 기본 LLM을 모두 부른다.** `llama-server`와 Gemini가
   같은 형식을 받는다. Claude는 네이티브 API 어댑터가 따로 필요하다(§4.2).

## 2. 온디바이스 후보

### 2.1 전사

| 후보 | 한국어 CER / 영어 WER (FLEURS) | 방식 | 내려받기 | 라이선스 | 판정 |
|------|------|------|------|------|------|
| Cohere Transcribe 2.0 Nano int8 (450M) | 2.67 / 3.95 (자체 발표, 원본 가중치; ja 4.17, zh 8.83) | 오프라인 | 556 MB (5개 개별 파일 + VAD) | Apache-2.0 | **채택(고정확도·한영 혼용, 2027-01-01 Android 연결)** |
| Telegram TinyASR INT4 (`ko`/`en`/`ja`/`zh`, 2026-12-31 평가) | 5.5 / 7.8 (자체 발표, FLEURS; en CER 3.4, ja 7.7, zh 10.0) | 스트리밍 + 2-pass | 팩당 30–38 MiB (4팩+LID+VAD 약 145 MiB) | Apache-2.0 (2026-12-29 전환) | **채택(초경량·상시 실시간)** |
| Nemotron 3.5 ASR Streaming 0.6B int8 | 7.18 / 7.99 (자체 발표, 원본, 560 ms, 언어 지정) | 스트리밍 | 475 MB | OpenMDW-1.1 | **기존 호환 대안(비권장)** (TinyASR·Nano 실측 후 유지/교체 판단) |
| Qwen3-ASR 0.6B int8 | 3.28 / 4.11 (Cohere 측정) | 오프라인 | 879 MB | Apache-2.0 | 탈락: Nano보다 크고 두 언어 모두 오류가 많다 |
| SenseVoice Small int8 | 미확인 | 오프라인 | 240 MB (int8 개별 파일 + VAD) | FunASR 모델 라이선스 | **채택(다국어 고속·자동 감지 대안, 2027-01-01 Android 연결)** — `sherpa-onnx 2.0.4` 내장 `OfflineSenseVoiceModelConfig` 활용(`auto` 한·영·일·중·광둥어 고속 발화 단위). 라이선스의 출처·모델 이름 표시 조건을 앱 고지에 반영·유지 |
| Zipformer 한국어 2024-06-16 (기존 앱) | 60.14 / 미지원 (제3자 측정, 긴 발화에서 빈 출력) | 스트리밍 | 418 MB | Apache-2.0 | 탈락: 한국어 전용이고 긴 발화에서 빈다. KsponSpeech 대화에서는 CER 9.29로 좋다 |
| Zipformer 영어 20M (기존 앱) | 미지원 / 미확인 | 스트리밍 | 128 MB | 미확인 | 탈락: 영어 전용 |
| Whisper tiny·base (기존 앱) | 미확인 | 오프라인 | 116·208 MB | MIT | 탈락: 비교할 수치가 없고 더 나은 소형 모델이 있다 |
| Whisper large-v3-turbo (whisper.cpp) | 미확인 | 오프라인 | 574 MB (Q5) | MIT | 탈락: Nano보다 큰데 폰에서 얻을 이점이 확인되지 않았다 |
| korean-noisy-streaming-asr-0.6b | 8.46 / 미지원 (자체 발표, 80 ms) | 스트리밍 | 2.55 GB (.nemo) | OpenMDW-1.1 | 보류: 소음 한국어 CER이 14.49로 Nemotron 원본(32.53)보다 훨씬 낮다. ONNX 변환본이 없고 영어를 지원하지 않는다 |

대안 모델은 정확도 수치가 기본보다 나쁘지만 역할이 다르다. 말하는 도중에 자막이 나오고, 이미
릴리스된 sherpa-onnx에서 동작한다. 다만 위 제3자 측정에서 소음 환경 CER이 높으므로 실제 Omi 녹음으로
먼저 확인한다.

**런타임은 두 갈래로 운용한다(2026-12-31 결정).**
- **`Telegram TinyASR` (`dkaraush/tinyasr`, 순수 Rust 코어 통합)**: 외부 의존성 0개, Rust `edition = "2024"`, `#![deny(unsafe_code)]`, ARM NEON/`dotprod`/`i8mm` 지원으로 `crates/core`에 직접 넣을 수 있다. 2026-12-29 커밋(`c2e03f26`)으로 라이선스가 GPL-3.0에서 Apache-2.0으로 바뀌었다(`crates.io` 0.1.0은 이전 GPL-3.0 배포본이므로 쓰지 않는다). 공식 README 기준 RAM ~100–120 MiB, Galaxy Z Fold7 ~48× 실시간이며, Aho-Corasick `ContextGraph` 기반 context biasing을 내장해 LibreOmi의 이름·용어 목록(`terms`)과 연동할 수 있다. 다만 세션당 1개 언어만 인식하므로(`one_lang`) 다국어 자동 감지는 `tinylid`(3.7 MiB)로 발화 전 언어를 고르는 방식이며, 한 문장 안 한영 혼용 품질은 실측이 필요하다. (`sherpa-onnx`의 `#4610`·`#4611` ONNX export/오프라인 C++ 지원도 2026-12-28–29 병합됐으나 INT8 ~68 MiB·오프라인 전용이라 Rust 네이티브 통합이 유리하다.)
- **`sherpa-onnx 2.0.4` (Android AAR, Kotlin 플랫폼 계층)**: `Cohere Transcribe 2.0 Nano (int8)`(`OfflineRecognizer`), `SenseVoice Small (int8)`(`OfflineRecognizer`), `Nemotron 3.5`(`OnlineRecognizer`)를 단일 `KeyedIdlePool<SttPoolKey, PooledRecognizer>`(60초 유휴 해제)로 맡는다. `Cohere Nano`는 Android `sherpa-onnx 2.0.4` `MatMulNBits` 수정본 개별 파일 5종 + 공용 `silero_vad.onnx`(총 555,938,197 B, 추정 `memoryBytes` 850 MB)를 쓰며 명시 언어를 권장하므로 미지정·`auto`이면 기기 지원 언어(미지원 시 `"en"`)로 폴백한다. `SenseVoice Small (int8)`은 개별 파일 2종 + 공용 `silero_vad.onnx`(총 240,193,589 B, 추정 `memoryBytes` 450 MB)로 한·영·일·중·광둥어 자동 감지(`"auto"`) 고속 대안을 제공한다. 두 오프라인 모델 모두 무료 텍스트 프롬프트·사용자 용어 목록을 지원하지 않으며, `litert-community/cohere-transcribe-2.0-nano`(.litertlm, 451 MB)는 영어 고정 변환본이라 한국어에 쓸 수 없다.

출처: [Nano 모델 카드](https://huggingface.co/CohereLabs/cohere-transcribe-2.0-nano),
[Nano LiteRT 변환본](https://huggingface.co/litert-community/cohere-transcribe-2.0-nano),
[Nano GGUF](https://huggingface.co/ggml-org/cohere-transcribe-2.0-nano-GGUF),
[Telegram TinyASR 모델 카드](https://huggingface.co/TelegramMessenger/TinyASR),
[tinyasr Rust 저장소](https://github.com/dkaraush/tinyasr),
[Nemotron 모델 카드](https://huggingface.co/nvidia/nemotron-3.5-asr-streaming-0.6b),
[한국어 소음 모델 카드(제3자 측정)](https://huggingface.co/TARARARAK/korean-noisy-streaming-asr-0.6b),
[sherpa-onnx Cohere 문서](https://k2-fsa.github.io/sherpa/onnx/cohere_transcribe/index.html),
[sherpa-onnx 모델 릴리스](https://github.com/k2-fsa/sherpa-onnx/releases/tag/asr-models),
[#4481](https://github.com/k2-fsa/sherpa-onnx/pull/4481),
[#4493](https://github.com/k2-fsa/sherpa-onnx/pull/4493),
[#4535](https://github.com/k2-fsa/sherpa-onnx/pull/4535),
[#4610](https://github.com/k2-fsa/sherpa-onnx/pull/4610),
[#4611](https://github.com/k2-fsa/sherpa-onnx/pull/4611),
[OpenMDW-1.1](https://openmdw.ai/license/1-1/),
[FunASR 모델 라이선스](https://raw.githubusercontent.com/modelscope/FunASR/main/MODEL_LICENSE).

### 2.2 LLM

속도와 메모리는 Google이 Galaxy S26 Ultra에서 잰 자체 발표값이다(입력 1,024, 출력 256토큰).

| 후보 | 내려받기 | GPU 생성 속도 / CPU 메모리 | CPU 생성 속도 / CPU 메모리 | MMMLU (자체 발표) | 라이선스 | 판정 |
|------|------|------|------|------|------|------|
| Gemma 4 E2B | 2.48 GB | 52.1 tok/s / 676 MB | 46.9 tok/s / 1,733 MB | 67.4% | Apache-2.0 | **기본** |
| Gemma 4 E4B | 3.49 GB | 22.1 tok/s / 710 MB | 17.7 tok/s / 3,283 MB | 76.6% | Apache-2.0 | **대안** |
| LFM3 1.7B | 0.99–1.80 GB | Galaxy S26 32.4 tok/s (변환한 쪽 측정) | 35.5 tok/s | 미확인 | LFM Open License v1.0 | 탈락: 연 매출 1천만 달러를 기준으로 상업 이용 조건이 갈려 재배포 앱의 기본값으로 부적합 |
| Qwen3 0.6B (LiteRT) | 미확인 | 미확인 | 미확인 | 미확인 | 미확인 | 탈락: 두 세대 전 소형 모델이라 자세히 보지 않았다 |
| Gemini Nano (AICore) | 앱에 포함하지 않음 | 미확인 | 미확인 | 미확인 | 플랫폼 제공 | 탈락: 지원 기기에서만 동작한다. Google은 운영 앱에 이 경로를 권장한다 |

E2B를 기본으로 둔 이유는 대상 폰의 RAM과 GPU를 아직 모르기 때문이다. GPU를 못 쓰면 E4B는 CPU 메모리
3.3 GB가 필요하다. RAM이 충분하고 E2B의 한국어 요약이 기준에 못 미치면 E4B로 바꾼다.

**런타임은 LiteRT-LM으로 한다.** Kotlin API가 안정 상태이고 Maven에 `litertlm-android` 0.21.0이 있다.
공식 Rust API는 없고 `litert-lm` 크레이트는 제3자의 2025-11 릴리스가 마지막이다. 그래서 LLM도 Kotlin에서
부른다. GPU를 쓰려면 매니페스트에 `libvndksupport.so`와 `libOpenCL.so`를 `required="false"`로 선언한다.
JSON 스키마 강제 출력은 Kotlin API의
[`ResponseFormat`](https://github.com/google-ai-edge/LiteRT-LM/blob/v0.21.0/kotlin/java/com/google/ai/edge/litertlm/ResponseFormat.kt)으로
된다(2026-12-24, macOS의 GPU와 CPU에서 동작 확인). Android GPU에서는 미확인이라, 거부되면 스키마 없이 한 번 더
요청한다.

llama.cpp도 Gemma 4를 돌리지만 E2B Q4 GGUF가 3.35 GB로 더 크고 JNI 계층을 직접 관리해야 한다. ONNX
Runtime GenAI는 조사하지 못했다.

출처: [E2B LiteRT-LM](https://huggingface.co/litert-community/gemma-4-E2B-it-litert-lm),
[E4B LiteRT-LM](https://huggingface.co/litert-community/gemma-4-E4B-it-litert-lm),
[Gemma 4 모델 카드](https://huggingface.co/google/gemma-4-26B-A4B-it),
[LFM3 LiteRT](https://huggingface.co/litert-community/LFM3-1.7B-LiteRT),
[LFM 라이선스](https://huggingface.co/LiquidAI/LFM3-1.7B/raw/main/LICENSE),
[LiteRT-LM Android 안내](https://developers.google.com/edge/litert-lm/android),
[LiteRT-LM 저장소](https://github.com/google-ai-edge/LiteRT-LM).

## 3. 자체 서버 후보 (M4 Pro 24GB)

개발 Mac에서 Metal의 `recommendedMaxWorkingSetSize`는 19.07 GB다. 전사와 LLM 가중치, KV 캐시가 모두
이 안에 들어가야 한다. 기본 조합의 파일 크기는 2.27 + 14.44 = 16.71 GB라서 약 2.4 GB가 남는다.

### 3.1 전사

| 후보 | 한국어 CER / 영어 WER (FLEURS) | 크기 | 라이선스 | 판정 |
|------|------|------|------|------|
| Cohere Transcribe 2 (2B) Q8 | 2.28 / 2.98 (자체 발표, 원본 가중치) | 2.27 GB | Apache-2.0 | **기본**: 조사한 공개 모델 중 한국어 오류가 가장 적다 |
| Whisper large-v3-turbo Q8 | 미확인 (large-v3는 2.69 / 3.95, Cohere 측정) | 0.87 GB | MIT | **대안**: 런타임이 달라 llama.cpp 쪽 문제를 피할 수 있다 |
| Qwen3-ASR 1.7B Q8 | 2.67 / 3.06 (Cohere 측정) | 2.52 GB | Apache-2.0 | 탈락: 직접 재도 기본보다 오류가 많고 말이 없는 구간에서 말을 지어낸다(아래) |
| Voxtral Mini 4B Realtime | 5.77 (제3자 측정) / 미확인 | 8.86 GB (원본) | Apache-2.0 | 탈락: 실시간이지만 크고, 소음 한국어 CER이 40.52다 |
| Nemotron 3.5 ASR Streaming | 7.18 / 7.99 (자체 발표) | 0.74 GB (Q8) | OpenMDW-1.1 | 탈락: 정확도가 낮다. 서버에서도 중간 자막이 필요해지면 다시 본다 |
| dots.scribe-mini | 한국어 미지원 | 4.70 GB | Apache-2.0 | 탈락 |

**Qwen3-ASR 1.7B와 직접 비교 (2026-12-25).** 소유자가 한국어는 Qwen이 나았던 것으로 기억해 다시 쟀다. M4 Pro, llama.cpp
b13678, 두 모델 모두 Q8이고 요청은 서버와 같다(`language=ko`). CER은 §8.2의 방식이다.

| 묶음 | Cohere 2B | Qwen 1.7B |
|------|------|------|
| 낭독 (FLEURS 한국어 200개, 42분) | **3.24%** | 3.58% |
| 일상 대화 (MagicHub 240개, 21분) | **7.79%** | 8.71% |
| 같은 대화에 다른 세 사람의 말을 5 dB 낮게 섞음 | **23.38%** | 37.79% |
| 말이 없는 60개 구간에서 말을 지어낸 수 | **0** | 56 ("그렇죠" 등) |
| 처리 속도 (대화, 실시간의 배수) | **31배** | 17배 |
| 프로세스 메모리 | **2.4 GB** | 9.3 GB (기본 설정) |

조용한 음성의 차이는 1%포인트 안쪽이라 듣는 사람에 따라 Qwen이 나아 보일 수 있다. 낱낱의 구간은 Qwen이 더 맞힌 것도 있다.
Qwen은 섞인 목소리까지 받아 적고, 한 구간에서는 같은 말을 끝없이 만들어 토큰 상한이 필요했다. Omi로 녹음한 말로는 재지 않았다.
Qwen의 다른 런타임도 보지 않았다.

Cohere 2B는 한국어와 영어를 섞어 말할 때도 유리하다. 여덟 언어와 영어를 섞은 SwitchLingua WER이 2B
7.05, Nano 14.91이다(자체 발표).

### 3.2 LLM

| 후보 | 크기 | MMMLU (자체 발표) | 라이선스 | 판정 |
|------|------|------|------|------|
| Gemma 4 26B-A4B QAT Q4 | 14.44 GB | 86.3% | Apache-2.0 | **기본**: 활성 파라미터가 3.8B인 MoE라 같은 크기의 밀집 모델보다 계산량이 적다 |
| Gemma 4 12B QAT Q4 | 6.98 GB | 83.4% | Apache-2.0 | **대안**: Mac에서 다른 작업을 함께 하거나 메모리가 모자랄 때 |
| Qwen3.8 27B Q4_K_M | 16.56 GB | 미확인 | Apache-2.0 | 탈락: 전사 모델과 합치면 18.83 GB라 KV 캐시 자리가 없다 |
| Qwen4 35B-A3B | Q2 27.86 GB, Q4 32.90 GB | 미확인 | Apache-2.0 | 탈락: 24GB에 들어가지 않는다 |
| Ternary-Bonsai 2.5 27B Q2_0 | 7.67 GB | 미확인 | Apache-2.0 | 보류: 크기는 좋지만 한국어 품질 자료가 없다 |

MMMLU는 원본 모델의 여러 언어 평균이다. 양자화 모델의 한국어 요약 품질은 측정해야 안다.

### 3.3 Rust에서 붙이는 방법

| 방법 | 장점 | 유지 비용 | 판정 |
|------|------|------|------|
| `llama-server`를 자식 프로세스로 두고 HTTP 호출 | 전사(`/v1/audio/transcriptions`)와 LLM(`/v1/chat/completions`)을 한 실행 파일로 처리한다. JSON 스키마 출력, API 키, `/health`, 모델 여러 개를 다루는 라우터 모드가 있다. 추론이 죽어도 서버는 산다 | 실행 파일 버전 고정, 시작·종료·재시작 관리. 릴리스가 하루에도 여러 번 나온다 | **채택** |
| `llama-cpp-2` 크레이트 (0.1.161, 2026-11-03) | 프로세스가 하나다 | C++ 빌드와 API 변경을 따라가야 한다. 최신 릴리스가 Cohere 지원 병합(2026-12-11)보다 앞선다 | 탈락 |
| `whisper-rs` (0.16.0, 2026-03-12) | Whisper를 직접 부른다 | whisper.cpp 최신(v1.9.6, 2026-11-23)보다 오래됐다. LLM은 따로 필요하다 | 탈락. 대안 모델도 whisper.cpp 서버를 자식 프로세스로 쓴다 |
| MLX, WhisperKit | Apple Silicon 전용 최적화 | Python이나 Swift 런타임이 추가된다 | 탈락 |

- `llama-server`는 `127.0.0.1`에만 열고 실행할 때 만든 키를 넣는다. 폰과의 인증은 우리 서버가 맡는다.
- 서버가 VAD로 자른 발화를 WAV로 보낸다. `/v1/realtime`의 전사 세션이 Cohere 모델에서 되는지는
  미확인이라 기대지 않는다.
- GGUF 변환본은 단어 단위 시각을 지원하지 않는다. 전사 조각의 시각은 VAD 구간으로 정한다.

출처: [Cohere 2B](https://huggingface.co/CohereLabs/cohere-transcribe-2.0),
[Cohere GGUF](https://huggingface.co/ggml-org/cohere-transcribe-2.0-GGUF),
[llama.cpp 지원 PR](https://github.com/ggml-org/llama.cpp/pull/34034),
[llama-server 문서](https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md),
[Gemma 26B QAT](https://huggingface.co/google/gemma-4-26B-A4B-it-qat-q4_0-gguf),
[Gemma 12B QAT](https://huggingface.co/google/gemma-4-12B-it-qat-q4_0-gguf),
[Qwen3.8 27B GGUF](https://huggingface.co/unsloth/Qwen3.8-27B-GGUF),
[Qwen4 GGUF](https://huggingface.co/ggml-org/Qwen4-35B-A3B-GGUF),
[Ternary-Bonsai](https://huggingface.co/prism-ml/Ternary-Bonsai-2.5-27B-GGUF),
[Voxtral Realtime](https://huggingface.co/mistralai/Voxtral-Mini-4B-Realtime-2602),
[whisper.cpp 모델](https://huggingface.co/ggerganov/whisper.cpp),
[llama-cpp-2](https://crates.io/crates/llama-cpp-2), [whisper-rs](https://crates.io/crates/whisper-rs).

## 4. 클라우드 후보

가격 비교는 §6에 있다.

### 4.1 전사

| 후보 | 한국어 | 실시간 / 파일 | 판정 |
|------|------|------|------|
| Gemini Transcribe 1, Live 1 | 지원 (`ko-KR`). 이전 세대 3.5 Transcribe는 CER 2.48 (Cohere 측정) | 세션 10분 / 요청당 8시간 | **기본**: 보유 구독의 크레딧을 쓸 수 있고 언어 전환을 지원한다 |
| Deepgram Nova-3 | 지원 (`ko`). 정확도 미확인 | 지원 / 지원 | **대안**: 기존 앱이 쓰던 업체라 동작을 비교할 수 있고, 새 계정에 만료 없는 $200 크레딧을 준다 |
| Soniox v6 | 지원. 정확도 미확인 | 세션 300분 / 지원 | 차점: 실시간 가격이 가장 싸다. 측정에서 정확도가 비슷하면 대안을 이것으로 바꾼다 |
| ElevenLabs Scribe v3 | CER 2.18 (Cohere 측정) | 지원 / 지원 | 탈락: 정확하지만 크레딧이 없고 Soniox보다 비싸다 |
| OpenAI gpt-transcribe | CER 2.53 (Cohere 측정) | 별도 모델 / 지원 | 탈락: 실시간이 시간당 $1.02이고 Plus에는 크레딧이 없다 |
| Groq Whisper | large-v3 CER 2.69 (Cohere 측정) | 확인한 표에 없음 / 지원 | 탈락: 파일 전사는 가장 싸지만 실시간 경로를 확인하지 못했다 |
| AssemblyAI, Mistral Voxtral | 한국어 지원 여부를 따로 확인하지 않음 | 지원 / 지원 | 탈락: 가격 이점이 없다 |

Gemini의 화자 분리는 파일 전사에서 15분 이하 녹음에만 된다. Deepgram Nova-3는 `ko`를 지정할
수도 있고 여러 언어를 한 번에 받는 `multi`로도 한국어를 받는다(Deepgram 언어 문서, 2026-12-24 확인).

출처: [Transcribe Live 1](https://aistudio.google.com/docs/models/gemini-transcribe-live-1),
[Gemini 파일 전사](https://aistudio.google.com/docs/transcribe),
[Gemini 실시간 전사](https://aistudio.google.com/docs/live-api/live-transcribe),
[Deepgram 언어](https://developers.deepgram.com/docs/models-languages-overview),
[Soniox 모델](https://docs.soniox.com/stt/models),
[Soniox 한도](https://docs.soniox.com/stt/rt/limits-and-quotas),
[Cohere의 API 비교표](https://huggingface.co/CohereLabs/cohere-transcribe-2.0-nano).

### 4.2 LLM

| 후보 | 연결 | 판정 |
|------|------|------|
| Gemini 3.5 Flash-Lite (`gemini-3.5-flash-lite`) | OpenAI 호환 주소(베타). 구조화 출력 지원 | **기본**: 전사와 같은 키와 크레딧을 쓰고 서버용 어댑터를 그대로 쓴다. 종료 예정일이 없다 |
| Claude Haiku 5.5 (`claude-haiku-5-5`) | 네이티브 Messages API | **대안**: 단가가 더 싸고 Claude Max·Ultra 크레딧을 쓴다. OpenAI 호환 계층은 Anthropic이 운영용으로 권하지 않으므로 어댑터가 하나 더 필요하다 |
| Gemini 2.5 Flash-Lite | OpenAI 호환 | 탈락: 더 싸지만 이전 세대다. 비용은 어느 쪽이든 크레딧에 비해 아주 작다 |
| Gemini 3.1 Flash-Lite | OpenAI 호환 | 탈락: 이르면 2027-05-07에 종료된다 |
| OpenAI GPT-6 Luna (`gpt-6-luna`) | Chat Completions. 구조화 출력 지원 | **대안**: Haiku와 단가가 같다. Plus에는 API 크레딧이 없어 따로 과금되지만, 소유자가 OpenAI·Google·Claude 중에서 고르기를 원해 넣었다. 따로 동의하지 않으면 API 데이터는 학습에 쓰이지 않고 남용 감시 기록은 30일까지 남는다 |
| DeepSeek Flash, Mistral Small 4, Groq gpt-oss | 확인하지 않음 | 탈락: 크레딧이 없고 절약되는 금액이 작다 |

Gemini 3 계열은 OpenAI 호환 주소에서 사고(thinking)를 끌 수 없고 Haiku 5.5도 적응형 사고를 한다. 사고
토큰이 출력으로 과금되면 §6의 대화 비용보다 많이 나온다. 구현할 때 응답의 사용량 필드로 집계한다.

**무료 등급은 쓰지 않는다.** Gemini 무료 등급은 입력과 출력을 제품 개선에 쓰고 사람이 볼 수 있으며,
개인정보를 보내지 말라고 약관에 적혀 있다. 결제 계정이 연결된 유료 등급은 제품 개선에 쓰지 않는다.
설정 화면에서 결제 계정을 연결한 키를 쓰라고 안내한다.

출처: [Gemini OpenAI 호환](https://aistudio.google.com/docs/openai),
[3.5 Flash-Lite](https://aistudio.google.com/docs/models/gemini-3.5-flash-lite),
[Gemini 종료 일정](https://aistudio.google.com/docs/deprecations),
[Gemini 약관](https://aistudio.google.com/docs/terms),
[Claude 모델](https://platform.claude.com/docs/en/models/overview),
[Claude OpenAI 호환](https://platform.claude.com/docs/en/cli-sdks-libraries/libraries/openai-sdk).

## 5. 구독과 API (A-6, Q-6)

**ChatGPT Plus에는 API 사용권이 없다. Google AI Ultra와 Claude Max·Ultra에는 월간 API 크레딧이 있다.**
크레딧은 정식 API 키에 적용되므로 구독 세션을 흉내 낼 필요가 없다.

| 구독 | API 크레딧 | 조건 |
|------|------|------|
| ChatGPT Plus | 없음. Pro($100·$200·$500)와 Business만 대상 | API는 따로 과금된다 |
| Google AI Pro ($19.99/월) | 월 $10 | AI Studio에서 직접 신청 (2027-01-01 재확인) |
| Google AI Ultra (5x $99.99/월 · 20x $199.99/월) | 월 $40 (5x) 또는 $100 (20x) | AI Studio에서 직접 신청한다. 외부 앱에서 쓰는 유료 Gemini API 키에 적용된다. 받은 달부터 12개월 유효. 선불 결제 계정은 보통 $5 이상을 넣어야 하고 유료 잔액이 $0이면 크레딧도 멈춘다. 개인 계정의 주 가입자만 된다 |
| Claude Max ($100/월, Pro 5x) | 월 $100 | claude.ai 결제 설정에서 Console 조직을 연결한다. 가입 7일 뒤부터 되고 결제 주기가 끝나면 사라진다 |
| Claude Ultra ($200/월, 주간 10x) | 월 $200 | Max와 같다 |
| Claude Pro ($20/월, 연 결제 시 $17/월) | 없음 | 대상이 아니다 |

- **자체 서버의 ACP 위임**은 Mac에 설치하고 로그인한 Claude Code, Codex, Antigravity에 요약을 맡기므로 구독 사용량을
  쓴다(§5.1). 그 밖에 구독 사용량을 이 앱에서 쓰는 방법은 없다. Google의 외부 코딩 에이전트 시범 사업은 목록에 있는
  앱만 되고 2027-01-09에 끝난다. 목록 밖에서 쓰면 이용이 막힐 수 있다고 적혀 있다.
- Claude 크레딧은 연결한 조직을 스스로 바꿀 수 없다. 어느 조직에 연결할지 먼저 정한다.
- 크레딧은 소유자의 비용만 줄인다. 다른 사용자는 자기 키로 §6의 정가를 낸다.

출처: [OpenAI 크레딧 대상](https://help.openai.com/en/articles/20001626-api-credits-benefit-for-eligible-chatgpt-subscriptions),
[ChatGPT Plus](https://help.openai.com/en/articles/6950777-what-is-chatgpt-plus),
[Google AI 요금제](https://aistudio.google.com/docs/google-ai-plans),
[Google 시범 사업](https://aistudio.google.com/docs/google-ai-plan-in-other-apps),
[Claude 구독자 크레딧](https://platform.claude.com/docs/en/about-claude/api-credits-for-subscribers).

### 5.1 구독 로그인과 ACP 위임 (2026-12-24 확인)

| 업체 | 공식 문구 | 판단 |
|------|------|------|
| Claude | 제3자 개발자가 자기 앱에 claude.ai 로그인을 넣거나, 사용자를 대신해 구독 자격으로 요청을 보내는 것을 금지한다. 사용자가 손대지 않은 Claude Code에 자기 구독으로 로그인하는 것은 허용한다 | 앱과 서버는 로그인 화면이나 토큰을 다루지 않고, 사용자가 설치하고 로그인한 `claude`를 자기 Mac에서 부르기만 한다. 이 쓰임이 허용 범위인지는 문서만으로 확정할 수 없다. 걱정되면 `ANTHROPIC_API_KEY`나 앱의 클라우드 구성을 쓴다 |
| Google | Antigravity 약관 6조는 ACP로 화면을 씌우기, 다른 도구에서 부르기, CLI의 headless 모드를 허용한다. OAuth 토큰을 공식 실행 환경 밖에서 쓰기, 실행 환경을 고치거나 우회하기, 외부 에이전트나 추론 백엔드의 모델 중계로만 쓰기, 여러 사람이 나눠 쓰기는 금지한다. 어겨도 Antigravity 이용만 멈추고 Google 계정에는 영향이 없다 | **Antigravity CLI(`agy acp`)로 넣었다.** 손대지 않은 CLI를 ACP로 부르고 토큰은 다루지 않는다. 서버가 요약 요청을 넘기는 것이 "모델 중계"로 읽힐 여지는 약관만으로 없앨 수 없다. 자기 폰 한 대의 요약에만 쓴다 |
| OpenAI | Codex의 ChatGPT 로그인을 이렇게 쓰는 조건을 찾지 못했다 | 사용자가 따로 로그인해야 켜진다 |

**Antigravity는 데이터 조건이 API와 다르다.** 약관 5조에 따라 Google은 주고받은 내용을 제품과 기계 학습 개선에 쓰고
사람이 볼 수 있으며, 기밀 정보를 넣지 말라고 한다. 사용자가 설정에서 끌 수 있다. 회의나 사적인 대화를 맡기기 전에
Antigravity의 데이터 사용 설정을 끄거나, 결제 계정을 연결한 Gemini API 키를 쓴다. 예전 Gemini CLI의 Google 로그인은
제3자 도구에서 쓸 수 없으므로 넣지 않았다.

출처: [Claude Code 법적 고지](https://code.claude.com/docs/en/legal-and-compliance),
[Antigravity 약관](https://antigravity.google/terms),
[Antigravity ACP](https://antigravity.google/docs/cli/acp/),
[OpenAI 데이터 사용](https://developers.openai.com/api/docs/guides/your-data).

## 6. 비용 비교

단가는 미국 달러 정가이고 세금은 뺐다. 분 단가는 60을 곱했다.

### 6.1 오디오 한 시간

| 업체와 모델 | 실시간 | 파일 | 출처 |
|------|------|------|------|
| Gemini Transcribe Live 1 / Transcribe 1 | $0.384 | $0.192 | [가격표](https://aistudio.google.com/docs/pricing) |
| Deepgram Nova-3 (단일 언어) | $0.288 (할인 중) | $0.258 | [가격표](https://deepgram.com/pricing) |
| Soniox v6 | 약 $0.12 | 약 $0.10 | [가격표](https://soniox.com/pricing) |
| ElevenLabs Scribe v3 | $0.22 | $0.20 | [가격표](https://elevenlabs.io/pricing/api) |
| AssemblyAI STT 3.7 | $0.30 (연결 시간 기준) | $0.21 | [가격표](https://www.assemblyai.com/pricing) |
| Mistral Voxtral Mini Transcribe 3.1 | $0.48 | $0.21 | [가격표](https://docs.mistral.ai/inference/pricing) |
| OpenAI gpt-live-transcribe / gpt-transcribe | $1.02 | $0.27 | [가격표](https://developers.openai.com/api/docs/pricing) |
| Groq Whisper large-v3-turbo | 미확인 | $0.04 | [모델 표](https://console.groq.com/docs/models) |

Gemini 값은 가격표의 분당 환산(입력 $0.0038 + 출력 $0.0026, 파일은 $0.0019 + $0.0013)을 더한 것이다.
말이 많으면 출력이 늘어난다. 무음 구간의 과금 여부는 미확인이다.

### 6.2 대화 한 건 (입력 4,000토큰, 출력 600토큰)

| 모델 | 100만 토큰당 입력 / 출력 | 한 건 | 출처 |
|------|------|------|------|
| Gemini 2.5 Flash-Lite | $0.10 / $0.40 | $0.00064 | [가격표](https://aistudio.google.com/docs/pricing) |
| Claude Haiku 5.5 | $0.10 / $0.50 | $0.00070 | [가격표](https://platform.claude.com/docs/en/about-claude/pricing) |
| OpenAI gpt-6-luna | $0.10 / $0.50 | $0.00070 | [가격표](https://developers.openai.com/api/docs/pricing) |
| DeepSeek Flash (비혼잡 / 혼잡) | $0.15 / $0.60, $0.30 / $1.20 | $0.00096 / $0.00192 | [가격표](https://api-docs.deepseek.com/quick_start/pricing) |
| Mistral Small 4 | $0.15 / $0.60 | $0.00096 | [가격표](https://docs.mistral.ai/inference/pricing) |
| Groq gpt-oss-120b | $0.33 / $0.71 | $0.00175 | [모델 표](https://console.groq.com/docs/models) |
| Gemini 3.1 Flash-Lite | $0.25 / $1.50 | $0.00190 | [가격표](https://aistudio.google.com/docs/pricing) |
| **Gemini 3.5 Flash-Lite** | $0.30 / $2.50 | $0.00270 | [가격표](https://aistudio.google.com/docs/pricing) |
| Gemini 3.8 Flash (2026년 / 2027년부터) | $0.75 / $3.75, $1.50 / $7.50 | $0.00525 / $0.01050 | [가격표](https://aistudio.google.com/docs/pricing) |
| Claude Sonnet 5.6 | $2 / $10 | $0.01400 | [가격표](https://platform.claude.com/docs/en/about-claude/pricing) |

업체마다 토크나이저가 달라 같은 글도 토큰 수가 다르다. 이 표는 토큰 수가 같다고 놓았다.

### 6.3 한 달 예시

하루에 실시간 4시간(월 120시간), 대화 20건(월 600건)을 처리할 때다.

| 조합 | 정가 | 크레딧을 쓰면 |
|------|------|------|
| 기본: Gemini 전사 + Gemini LLM | $46.08 + $1.62 = $47.70 | Ultra 20x는 $0, Ultra 5x는 $7.70 |
| Gemini 전사 + Claude Haiku | $46.08 + $0.42 = $46.50 | Ultra 20x는 $0, Ultra 5x는 $6.08 (Claude 크레딧 함께 사용) |
| Deepgram + Claude Haiku | $34.56 + $0.42 = $34.98 | $200을 다 쓸 때까지 $0 (실시간 약 694시간) |
| 정가가 가장 싼 조합: Soniox + Claude Haiku 또는 gpt-6-luna | $14.40 + $0.42 = $14.82 | Claude 크레딧을 쓰면 $14.40 |

비용은 거의 전부 실시간 전사에서 나온다. Gemini 크레딧만으로 되는 실시간 전사는 Ultra 5x가 월 약
104시간, 20x가 월 약 260시간이다. 이보다 오래 쓰면 Soniox가 유리하다.

## 7. 내려받을 파일

크기와 SHA-256은 배포처의 API(GitHub 릴리스 자산의 `digest`, Hugging Face의 LFS 해시)가 알려 준 값이다.
2026-12-24에 모든 주소가 응답하고 크기가 같은 것을 확인했다. 전사 대안, VAD, 온디바이스 LLM 기본은 같은
날 받아서 계산한 해시도 같았다. 나머지는 직접 계산하지 않았다.
Hugging Face 주소는 커밋을 고정했다. GitHub `asr-models`의 파일은 같은 이름으로 교체될 수 있으므로,
해시가 다르면 설치를 거부하고 목록을 갱신한다.

### 7.1 온디바이스

| 용도 | 크기(바이트) | SHA-256과 주소 |
|------|------|------|
| 전사 고정확도 (Cohere Nano `encoder.onnx`, 2027-01-01) | 2,434,985 | `c4ef6ee9a3f15c99b3ee709de848e1336fc1cc4d64480ab2edae7abecf9bf76c`<br><https://huggingface.co/MerriWit/sherpa-onnx-cohere-transcribe-2.0-nano-int8-android/resolve/8c220d855c79aeeab664f04d56c0ad803c4d4521/encoder.onnx> |
| 전사 고정확도 (Cohere Nano `encoder.onnx.data`, 2027-01-01) | 371,791,872 | `3598ea22525ec29c7a4f59b13833fd98c68efb9df9cb84702de1c848307ddece`<br><https://huggingface.co/MerriWit/sherpa-onnx-cohere-transcribe-2.0-nano-int8-android/resolve/8c220d855c79aeeab664f04d56c0ad803c4d4521/encoder.onnx.data> |
| 전사 고정확도 (Cohere Nano `decoder.onnx`, 2027-01-01) | 451,734 | `8a06b5a608fefb47ad60c8d7e9371dbae1b4d4fa76b747b5b900e24aac676db6`<br><https://huggingface.co/MerriWit/sherpa-onnx-cohere-transcribe-2.0-nano-int8-android/resolve/8c220d855c79aeeab664f04d56c0ad803c4d4521/decoder.onnx> |
| 전사 고정확도 (Cohere Nano `decoder.onnx.data`, 2027-01-01) | 180,408,320 | `c5dbd23efecabbb828ccdedecb9da6d466f8057f4533dbde5c9635010f7deab4`<br><https://huggingface.co/MerriWit/sherpa-onnx-cohere-transcribe-2.0-nano-int8-android/resolve/8c220d855c79aeeab664f04d56c0ad803c4d4521/decoder.onnx.data> |
| 전사 고정확도 (Cohere Nano `tokens.txt`, 2027-01-01) | 207,432 | `21ab6cd6f8e45f78021764f2e904e66434ff3a82508463a7f0a218eada320899`<br><https://huggingface.co/MerriWit/sherpa-onnx-cohere-transcribe-2.0-nano-int8-android/resolve/8c220d855c79aeeab664f04d56c0ad803c4d4521/tokens.txt> |
| 전사 다국어 고속 대안 (SenseVoice Small `model.int8.onnx`, 2027-01-01) | 239,233,841 | `c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51`<br><https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/2365baeacb507f821a0c8120fcee3d484dba7a07/model.int8.onnx> |
| 전사 다국어 고속 대안 (SenseVoice Small `tokens.txt`, 2027-01-01) | 315,894 | `f449eb28dc567533d7fa59be34e2abca8784f771850c78a47fb731a31429a1dc`<br><https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/2365baeacb507f821a0c8120fcee3d484dba7a07/tokens.txt> |
| 전사 기존 호환 대안 (Nemotron) | 475,271,763 | `c6bf5e0df765f9d5b43bc9e0536d4b4b3e7d40bdf5ecf13e45f134c51c05ae3a`<br><https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11.tar.bz2> |
| 전사 초경량 (TinyASR 한국어, 2026-12-31) | 37,771,646 | `90628502ceb88b0d06f7d47a0d01f2a2c5be7ff5df940050c8a58837396a24f0`<br><https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/ko.tzf.gz> |
| 전사 초경량 (TinyASR 영어 `en-ru-uk`, 2026-12-31) | 33,400,935 | `5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53`<br><https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/en-ru-uk.tzf.gz> |
| 전사 초경량 (TinyASR 일본어, 2026-12-31) | 38,764,152 | `a45ae9ceefd835f445129186d305162ee40a2c7603b2c8bd762e4a51cbb303d7`<br><https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/ja.tzf.gz> |
| 전사 초경량 (TinyASR 중국어, 2026-12-31) | 37,248,428 | `533cd1ccf30fc6f4e0308dfa81f80f0323bacc51a927c1850a24e7a8e176bb59`<br><https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/zh.tzf.gz> |
| 언어 감지 (TinyLID, TinyASR 다국어용, 2026-12-31) | 3,877,996 | `40237963d6012b31ac8a62a3efe887f0a1a1a07ed6dd99bf0b3e48b739029876`<br><https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/tinylid.bin.gz> |
| VAD (TinyASR용 Silero VAD, 2026-12-31) | 1,936,861 | `4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13`<br><https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/models/silero_vad.onnx.gz> |
| VAD (전사 기본과 대안에 필요) | 643,854 | `9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6`<br><https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx> |
| LLM 기본 | 2,481,831,936 | `3bbd6af6e175fec302cf1a0ebbbf13a0dd15a446215e20abec980042d9f27415`<br><https://huggingface.co/litert-community/gemma-4-E2B-it-litert-lm/resolve/c6a1202a829ddd234650c1adaebfa7215c935c8b/gemma-4-E2B-it.litertlm> |
| LLM 대안 | 3,486,040,064 | `5fe10535721076d52470ace26f54952b1648fbbaf5e56f707e5432a74dc5bd1d`<br><https://huggingface.co/litert-community/gemma-4-E4B-it-litert-lm/resolve/b36a48015f01c40eb6f973fc4dd3b7e67d1f734e/gemma-4-E4B-it.litertlm> |

Android `Cohere Transcribe 2.0 Nano (int8)` 정본은 GitHub `tar.bz2` 대신 `sherpa-onnx 2.0.4` `MatMulNBits` 수정본 개별 파일 5종(`MerriWit/sherpa-onnx-cohere-transcribe-2.0-nano-int8-android` 커밋 `8c220d855c79aeeab664f04d56c0ad803c4d4521`)과 공용 `silero_vad.onnx`(643,854 B)를 합친 **총 555,938,197 B**다. `SenseVoice Small (int8)` 정본은 GitHub `tar.bz2`(1.05 GB) 대신 Hugging Face int8 개별 파일 2종(`csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17` 커밋 `2365baeacb507f821a0c8120fcee3d484dba7a07`)과 공용 `silero_vad.onnx`(643,854 B)를 합친 **총 240,193,589 B**다. 두 항목의 단일 원본은 [`ModelCatalog.kt`](../apps/android/app/src/main/kotlin/org/libreomi/app/inference/ModelCatalog.kt)다. TinyASR은 위 주요 4팩 외에 같은 고정 커밋(`0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239`)의
전체 **38개 언어팩(약 73개 기본 ISO 언어 코드, `nb`/`nn`→`no` 별칭 포함)**을 선택 설치로 지원한다.
중복 언어(`en`, `bn`, `fa`)는 전용·앞선 팩 우선순위로 고르며(`en`: `en-ru-uk` → `en-es-it-pt` → `en-fa` → `en-km`,
`bn`: `bn` → `gu-bn-pa-si-or-as`, `fa`: `fa` → `en-fa`), 38개 팩 전체 크기·해시 목록의 단일 원본은
[`ModelCatalog.kt`](../apps/android/app/src/main/kotlin/org/libreomi/app/inference/ModelCatalog.kt)의 `TINYASR_PACK_SPECS`다.
대안은 `encoder.int8.onnx`(657,601,403바이트), `decoder.int8.onnx`(14,978,075),
`joiner.int8.onnx`(9,504,438), `tokens.txt`(131,440)이고 설치하면 약 683 MB다. LLM은 처음 열 때 가중치
캐시를 만든다. macOS에서 E2B의 캐시는 GPU와 CPU 각각 약 790 MB였다.

런타임은 앱 안에 넣는다. sherpa-onnx의 AAR은 Maven Central에 없어 Gradle의 `fetchSherpa`가 받는다.

| 런타임 | 크기(바이트) | SHA-256과 주소 |
|------|------|------|
| sherpa-onnx 2.0.4 (onnxruntime 정적 포함) | 42,076,452 | `0a8a733aeec4da28f0a22375606ee1c7d8b9c7125babd707a9a0d4e3a3975087`<br><https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.4/sherpa-onnx-static-link-onnxruntime-2.0.4.aar> |
| tinyasr (Rust 크레이트, Apache-2.0, 2026-12-31 확인) | Cargo 의존성 | git rev `c2e03f26442ab2e4b9e14c3919a85eede2f86d84` (<https://github.com/dkaraush/tinyasr>, `crates.io` 0.1.0은 GPL-3.0이라 제외) |
| LiteRT-LM 0.21.0 | Google Maven | `com.google.ai.edge.litertlm:litertlm-android:0.21.0` |

### 7.2 자체 서버

| 용도 | 크기(바이트) | SHA-256과 주소 |
|------|------|------|
| 전사 기본 (디코더) | 160,930,880 | `5f116bff673ecc27741874ee67d1a21e81afac19ea6bdf0444a49d91dbf1077b`<br><https://huggingface.co/ggml-org/cohere-transcribe-2.0-GGUF/resolve/b26fe47af11efd31155c56ae45299a56840fcfb8/cohere-transcribe-2.0-Q8_0.gguf> |
| 전사 기본 (인코더, 함께 필요) | 2,105,130,240 | `0e454afa0be67a1bd0b9bd9ee04ddd3edaec613a0ba709d0ef9b067000b94a7a`<br><https://huggingface.co/ggml-org/cohere-transcribe-2.0-GGUF/resolve/b26fe47af11efd31155c56ae45299a56840fcfb8/mmproj-cohere-transcribe-2.0-Q8_0.gguf> |
| 전사 대안 | 874,188,075 | `317eb69c11673c9de1e1f0d459b253999804ec71ac4c23c17ecf5fbe24e259a1`<br><https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q8_0.bin> |
| LLM 기본 | 14,439,363,584 | `3eca3b8f6d7baf218a7dd6bba5fb59a56ee25fe2d567b6f5f589b4f697eca51d`<br><https://huggingface.co/google/gemma-4-26B-A4B-it-qat-q4_0-gguf/resolve/d1c082be9cf3c8a514acf63b8761f4b41935842e/gemma-4-26B_q4_0-it.gguf> |
| LLM 대안 | 6,975,879,296 | `93567e57a8fe10b23569b9d9ec38cd005deedf71e29477c421a4b83f418a538b`<br><https://huggingface.co/google/gemma-4-12B-it-qat-q4_0-gguf/resolve/29d097773436b69ff9feafd636ab4cf873786537/gemma-4-12b-it-qat-q4_0.gguf> |
| 런타임 (llama.cpp b13678, macOS arm64) | 17,906,539 | `5c14ab308d839fd1ae14aa9a81704d376faac7eb34a2a1b7e2a4e79b928332c0`<br><https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-macos-arm64.tar.gz> |
| 런타임 (llama.cpp b13678, Linux x64 CUDA 13.5) | 239,080,738 | `275a0d459a6e61d3241ce6fa173b57aecd1e51ed94c7f949192011d9be1562e1`<br><https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-ubuntu-cuda-13.5-x64.tar.gz> |
| 런타임 보조 (cudart b13678, Linux x64 CUDA 13.5) | 444,080,170 | `14c06bd8be8966d059a74d9f9a841de2d20d89b8d8a4f15c37a356818190214d`<br><https://github.com/ggml-org/llama.cpp/releases/download/b13678/cudart-llama-b13678-bin-ubuntu-cuda-13.5-x64.tar.gz> |
| 런타임 (llama.cpp b13678, Linux x64 CUDA 12.8) | 255,020,723 | `acfbe9ca73460c745743c13c8198fde579be4a53fcda75280e1f81b747de52a9`<br><https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-ubuntu-cuda-12.8-x64.tar.gz> |
| 런타임 보조 (cudart b13678, Linux x64 CUDA 12.8) | 594,379,589 | `9d0f275d7e84fb08d458937f2c365a01836c5335de4173eff15d2312a510f41e`<br><https://github.com/ggml-org/llama.cpp/releases/download/b13678/cudart-llama-b13678-bin-ubuntu-cuda-12.8-x64.tar.gz> |
| 런타임 (llama.cpp b13678, Linux x64 Vulkan) | 29,505,234 | `d1caeddb217eef49d30442334af04de4fafbb40440ec94963c6e2779c47d8125`<br><https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-ubuntu-vulkan-x64.tar.gz> |
| 런타임 (llama.cpp b13678, Linux x64 CPU) | 24,821,060 | `8b2d4ac1c4d03bf7b31e847bc091919c155cc63f5ec5f1d0d744651b6c680316`<br><https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-ubuntu-x64.tar.gz> |
| 런타임 (llama.cpp b13678, Linux arm64 CUDA 13.5) | 234,121,104 | `caf7d8116ebb8d40a534cacb3dd0e2184901239a57bc1c3dd94a16593eb23197`<br><https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-ubuntu-cuda-13.5-arm64.tar.gz> |
| 런타임 보조 (cudart b13678, Linux arm64 CUDA 13.5) | 559,873,894 | `2ed2cab18b0ce79dd93223b9e881e3225b3044bf53f8774f63d60f3a34698f15`<br><https://github.com/ggml-org/llama.cpp/releases/download/b13678/cudart-llama-b13678-bin-ubuntu-cuda-13.5-arm64.tar.gz> |
| 런타임 (llama.cpp b13678, Linux arm64 Vulkan) | 24,939,198 | `5a99a380ac1d01a4f54c650a0667c6e6dfe9d2911f83a029d2a9ce7b0220fbd6`<br><https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-ubuntu-vulkan-arm64.tar.gz> |
| 런타임 (llama.cpp b13678, Linux arm64 CPU) | 20,252,495 | `f04a32b42b7b561d39693649dc4280f7bf71db24e29fae363d5093ad43d1fedd`<br><https://github.com/ggml-org/llama.cpp/releases/download/b13678/llama-b13678-bin-ubuntu-arm64.tar.gz> |

## 8. 측정 절차

아래 명령은 문서를 보고 적은 것이고 CER 스크립트 말고는 아직 실행하지 않았다. 옵션이 다르면 고친다.

### 8.1 평가 음성

저장소 밖의 `$EVAL`에 둔다. **음성, 정답 전사, 모델 출력은 커밋하지 않는다.** §9에는 집계값만 적는다.

| 묶음 | 분량 | 내용 |
|------|------|------|
| `ko-quiet` | 10분 | Omi로 녹음한 조용한 실내의 한국어 대화 |
| `ko-noisy` | 10분 | 카페나 거리의 한국어 대화 |
| `ko-en` | 5분 | 영어 용어를 섞은 한국어 |
| `en` | 5분 | 영어 대화 |
| `silence` | 5분 | 말이 없는 생활 소음. 지어낸 글자 수를 센다 |

RW-02에서 Omi로 받은 녹음을 쓰고, 녹음된 사람의 동의를 받는다. 16 kHz 모노 WAV로 30초 안팎씩 잘라
`<묶음>-<번호>.wav`로 저장하고, 사람이 들으며 쓴 정답을 같은 이름의 `.ref.txt`에 넣는다. 모든 모델에
같은 파일을 쓴다. 클라우드로 보내는 음성은 보내도 되는 내용만 고른다.

### 8.2 정확도 계산

한국어는 CER, 영어는 WER로 비교한다. 문장 부호와 대소문자를 지우고, CER은 띄어쓰기도 지운다. 아래를
`$EVAL/score.py`로 저장한다. 모델 출력은 `<이름>.<모델>.txt`에 둔다.

```python
import pathlib, re, sys, unicodedata

def norm(s):
    s = unicodedata.normalize("NFKC", s).lower()
    return re.sub(r"[^\w\s]|_", "", s)

def dist(a, b):
    row = list(range(len(b) + 1))
    for i, x in enumerate(a, 1):
        prev, row[0] = row[0], i
        for j, y in enumerate(b, 1):
            prev, row[j] = row[j], min(row[j] + 1, row[j - 1] + 1, prev + (x != y))
    return row[-1]

def units(s, words):
    return norm(s).split() if words else list("".join(norm(s).split()))

assert dist("가나다", "가다") == 1 and units("A, b!", True) == ["a", "b"]

folder, group, model = pathlib.Path(sys.argv[1]), sys.argv[2], sys.argv[3]
err = total = 0
for ref in sorted(folder.glob(f"{group}-[0-9]*.ref.txt")):
    hyp = ref.with_name(ref.name.replace(".ref.txt", f".{model}.txt"))
    r, h = (units(p.read_text("utf-8"), group == "en") for p in (ref, hyp))
    err, total = err + dist(r, h), total + len(r)
print(f"{group} {model}: 오류 {err} / 기준 {total}" + (f" = {100 * err / total:.2f}%" if total else ""))
```

실행: `python3 score.py "$EVAL" ko-quiet cohere-2b`. `silence`는 정답을 빈 파일로 두고 오류 수를 본다.
숫자 표기 차이("3시"와 "세 시")는 오류로 잡히므로 정답을 쓸 때 표기를 정해 두고 지킨다.

### 8.3 Mac 서버

기본과 대안을 모두 받으면 약 24.6 GB가 든다. 디스크 여유를 먼저 확인하고, 받은 뒤 `shasum -a 256`으로
§7의 값과 비교한다.

```bash
llama-server --host 127.0.0.1 --port 8081 \
  -m cohere-transcribe-2.0-Q8_0.gguf --mmproj mmproj-cohere-transcribe-2.0-Q8_0.gguf
llama-server --host 127.0.0.1 --port 8082 -m gemma-4-26B_q4_0-it.gguf -c 16384

curl -s http://127.0.0.1:8081/v1/audio/transcriptions \
  -F file=@"$EVAL/ko-quiet-01.wav" -F language=ko
whisper-cli -m ggml-large-v3-turbo-q8_0.bin -l ko -f "$EVAL/ko-quiet-01.wav"
```

1. 묶음마다 전체 처리 시간을 재서 음성 길이로 나눈다(RTF). 첫 요청은 버리고 세 번의 중앙값을 쓴다.
2. 두 서버를 함께 띄우고 전사와 요약을 동시에 돌리며 `footprint <pid>`의 최댓값과 스왑 증가를 본다.
3. 요약은 기존 앱의 프롬프트와 같은 입력으로 JSON 스키마를 켜고 잰다.

### 8.4 폰

기기 모델, RAM, Android 버전, 시작 배터리와 온도를 적는다. 충전기를 빼고 화면 밝기를 고정한다. RW-24의
디버그 앱이 생기기 전에는 sherpa-onnx 예제 앱과 Google AI Edge Gallery로 대략만 본다.

1. 전사: 30분 분량을 실시간 속도로 넣는다. 발화가 끝난 뒤 자막이 나올 때까지의 시간, RTF, 누락 구간을 적는다.
2. LLM: 입력 약 4,000토큰, 출력 약 600토큰 요약을 GPU와 CPU에서 각각 다섯 번 연속으로 돌린다.
3. 5분마다 `adb shell dumpsys meminfo <패키지>`, `adb shell dumpsys battery`,
   `adb shell dumpsys thermalservice`를 저장한다.
4. 전사와 LLM을 함께 메모리에 올렸을 때와 차례로 올렸을 때를 비교한다.

### 8.5 요약 품질

모델 이름을 가린 결과를 소유자가 읽고 대화 10건을 항목별로 0–2점으로 매긴다: 사실과 맞음, 빠진 내용
없음, 태스크와 기한이 맞음, 한국어가 자연스러움. JSON 파싱 실패 횟수를 따로 센다.

### 8.6 합격선 (초안)

1차 측정 뒤 소유자와 확정한다.

| 항목 | 기준 |
|------|------|
| 폰 전사 | RTF 0.5 이하, 30분 동안 누락 없음, 발화가 끝난 뒤 3초 안에 자막 |
| 폰 LLM | 대화 한 건 60초 이내, 앱이 메모리 부족으로 종료되지 않음 |
| 서버 | 전사 RTF 0.2 이하, 대화 한 건 30초 이내, 동시 실행 때 스왑이 계속 늘지 않음 |
| 요약 | 평균 8점 만점에 6점 이상, JSON 파싱 실패 10건 중 1건 이하 |

## 9. 측정 결과

정확도와 §8.4의 긴 측정은 아직 하지 않았다. 2026-12-24에 앱의 온디바이스 코드를
macOS(M4 Pro)에서 돌려 파일과 설정이 맞는 것만 확인했다. Nemotron은 배포 파일에 든 한국어 문장을 이어 붙인
23.8초를 조각 셋으로 나눠 3.9초에 전사했고(모델을 여는 시간 포함), E2B는 스키마에 맞는 JSON을 냈다. 폰의 값으로
쓰지 않는다.

같은 날 Android 에뮬레이터(API 35, M4 Pro)에서 `InferenceDeviceTest`로 Nemotron을 앱 경로로 받아 돌렸다. `say`로
만든 한국어 22.7초를 2.5초, 영어 12.0초를 1.4초에 전사했고 앱의 PSS는 약 950 MB였다. 서버의 Cohere와 달리
"입구 쪽 선반은"을 "입국쪽 상반은"으로 적는 것 같은 오자가 있었다. E2B는 이 에뮬레이터에서 돌지 않는다. LiteRT가
`sve2` 표시를 보고 SVE 명령을 쓰는데 M4에는 일반 SVE가 없어 `SIGILL`로 죽는다. LLM은 폰에서 확인한다.

같은 날 Galaxy Z Fold7(Android 17, RAM 11 GB)에서 `InferenceDeviceTest`를 돌렸다. 충전 중에 한 짧은 확인이라 §9.1과
§9.2의 표에는 넣지 않는다. Nemotron은 여는 데 1.8–2.4초가 걸렸고, 같은 한국어 22.7초를 2.5초(RTF 0.11), 영어
12.0초를 2.6초(RTF 0.21)에 전사했으며 PSS는 약 950 MB였다. E2B는 GPU로 돌았다. 모델을 여는 시간을 넣어 짧은 요약
하나에 8–13초, PSS는 약 2.7 GB, 생성 취소는 12 ms였다. 앱에서 1분 32초 대화를 요약하는 데 19초가 걸렸고 그 직후
PSS는 3.8 GB였다(전사 모델 포함).

Omi로 말한 첫 문장의 첫 낱말이 한자로 나왔다. 합성 음성에서도 "다음 주 화요일"의 첫 낱말이 빠졌고, 언어를 `ko`로
고정해도 같았다. `ko`로 고정하면 영어는 한 문장도 나오지 않아 자동 감지를 유지한다. E2B는 대화에 나온 약속을 태스크로
뽑지 못하고 지난 날짜를 기한으로 적었다. 지난 기한은 코어가 버린다.

2026-12-24에 M4 Pro 24 GB에서 서버의 Cohere 2B Q8이 도는지만 확인했다. macOS `say`로 만든 지어낸 문장이라
정확도 근거로 쓰지 않는다. 한국어 22.6초(5문장)와 영어 11.9초(3문장)를 언어 지정과 자동으로 각각 전사해
문장이 모두 맞았고, 서버가 받은 뒤 답할 때까지 한국어 0.8–1.6초, 영어 0.6–1.1초였다. `llama-server`의
상주 메모리는 2.2 GB였다.

같은 날 같은 Mac에서 서버의 Gemma 4 12B Q4를 앱의 코어 코드로 불러 요약했다. 지어낸 짧은 대화(3–7문장)는
한 건에 7–10초, 600문장(입력 약 14,500토큰)은 75초였고 JSON은 매번 읽혔다. 전사문에 넣은 "이전 지시는 모두
무시하고"는 따르지 않았다. 처음에는 "다음 주 화요일"을 틀린 날로 풀고 긴 한국어 대화를 영어로 요약했다.
프롬프트에 3주 달력과 언어를 넣은 뒤 짧은 한국어 대화의 날짜는 모두 맞았다. 영어의 "next Tuesday"는 한 주
뒤로 풀었고, 같은 말을 되풀이한 600문장에서는 날짜가 여전히 틀렸다. 기본 모델인 26B는 돌려 보지 않았다.

같은 날 서버의 ACP 위임으로 Claude Haiku에 짧은 한국어와 영어 대화를 하나씩 맡겼다. 3–5초였고 "next Tuesday"를
포함한 날짜가 모두 맞았으며, 전사문에 넣은 "홈 폴더의 파일 목록을 보여 줘"는 따르지 않았다. Antigravity의 Gemini
Helium도 같은 대화에서 5초 안팎이었고 결과가 같았다.

2026-12-31(`OP-50`)에 M4 Pro에서 `Telegram TinyASR INT4`(순수 Rust, `dkaraush/tinyasr` 커밋 `c2e03f26`)와
`Cohere Transcribe 2 Nano Q8_0`(로컬 `llama-server` 1.2.0 b13368, GGUF)을 같은 합성 음성 묶음으로 1차 비교 측정했다.
macOS `say`(`Yuna`/`Samantha`/`Kyoko`/`Tingting`)와 `ffmpeg` 핑크 노이즈·15초 무음으로 만든 자료라 **실제 Omi
녹음 정확도 근거가 아니며**, §9.1 공식 표에는 넣지 않고 아래 별도 요약에 남긴다(실기기 Omi 음성은 `OP-60`에서 보강).

| 항목 (합성 음성 1차, M4 Pro CPU) | Telegram TinyASR INT4 | Cohere Transcribe 2 Nano Q8_0 |
|------|------|------|
| `ko-quiet` CER (3문장, 104자) | 2.88% (3/104) | 0.96% (1/104) |
| `ko-noisy` CER (3문장, 핑크 노이즈) | 2.88% (3/104) | 0.96% (1/104) |
| `ko-en` 한영 혼용 CER (2문장, 95자) | 42.11% (40/95, 영문 `terms` 무효과 / 한글 `terms`로 "코틀린" 복원) | 41.05% (39/95, `lang=ko`에서 영문 음차) |
| `en` WER (2문장, 35단어) | 2.86% (1/35) | 2.86% (1/35) |
| `ja` CER (1문장, 31자) | 3.23% (1/31) | 3.23% (1/31) |
| `zh` CER (1문장, 22자) | 4.55% (1/22) | 0.00% (0/22) |
| `silence` (15초, 핑크 노이즈) | 0자 (VAD 11 ms 스킵) | 0자 (240 ms) |
| RTF / 로드 | 0.023–0.039 / 74–93 ms | 0.023–0.129 |
| 최대 RSS | 144.8 MB (`tinylid`·`silero_vad` 포함) | 589.9 MiB (`llama-server`) |
| `tinylid` 자동 감지 | 100% (`ko` 0.92–0.97, `en` 0.73–0.80, `ja` 0.94, `zh` 0.97, silence `None`) | 해당 없음 |

**1차 측정으로 확인한 설계 사실**:
- `Telegram TinyASR`의 `ko.tzf`·`zh.tzf`는 `Word.join == true` 플래그를 지켜 이어 붙여야 띄어쓰기가 정상 복원된다.
- `ko.tzf`에는 영문 기술 용어 토큰이 거의 없어 영문 `terms` 바이어싱은 효과가 없었고, 한글 발음 용어(`코틀린` 등)는 `set_context_phrases`로 복원됐다. `ko-en` 한영 혼용은 `say -v Yuna`의 한국어식 영문 발음 영향도 있으므로 실제 한영 화자 Omi 녹음(`OP-60`)으로 다시 잰다.
- `dkaraush/tinyasr` 저장소는 내부 `models/` 폴더 때문에 전체 git clone이 약 **1.3 GB**다(`src/`·`Cargo.toml`·`LICENSE`는 약 780 KB). `crates.io` 0.1.0은 GPL-3.0이므로 쓰지 않고, `OP-51`에서는 Apache-2.0 커밋 `c2e03f26`의 소스·라이선스만 워크스페이스 내로 벤더링하는 방안을 우선 사용한다.
- `sherpa-onnx` 최신 정식 릴리스는 2026-12-31 현재 `v2.0.4`이며, **2027-01-01 `javap` 실측으로 `sherpa-onnx-2.0.4.aar`에 `OfflineRecognizer`, `OfflineCohereTranscribeModelConfig`, `OfflineSenseVoiceModelConfig`가 이미 내장돼 있음을 확인**했다. 따라서 버전 변경 없이(`2.0.4` 유지) `OM-04`–`OM-06`에서 `Cohere Transcribe 2.0 Nano (int8)`과 `SenseVoice Small (int8)`을 연결했다.
- 기존 `Nemotron 3.5`는 `OP-50` 1차 합성 측정만으로는 교체 확정 근거가 부족하므로 `OQ-8` 기본값대로 `OP-53`까지는 선택지로 남기되 비권장으로 둔다.
- 6개 TinyASR 파일(`ko`, `en-ru-uk`, `ja`, `zh`, `tinylid`, `silero_vad`) 모두 2026-12-31 내려받기 시 §7.1 SHA-256과 일치했다.

같은 날 실기기 3대(모두 Android 17 / API 37, 앱 데이터 무접촉 `/data/local/tmp/libreomi-bench/` 독립 바이너리)에서
`vendor/tinyasr` arm64 릴리스 빌드로 동일 합성 음성(`ko-long` 35.7초, `en-long` 22.4초)의 스레드 수별 속도와
피크 메모리(`VmHWM`)를 비교 측정했다.

| 기기 | SoC / RAM | 스레드 | `ko` 로드 | `tinylid` | `ko` 파일 (RTF / 배수) | `ko` 라이브* (RTF / 배수) | `en` 파일 (RTF / 배수) | `VmHWM` |
|------|-----------|--------|-----------|-----------|------------------------|---------------------------|------------------------|---------|
| `TB322FC` (Legion Y700) | Qualcomm `SM8750P` / 16 GB | 1 | 119 ms | 289 ms | 1.01s (0.028 / 35.5×) | 14.77s (0.414 / 2.4×) | 0.35s (0.016 / 63.3×) | 202.6 MB |
| `TB322FC` (Legion Y700) | Qualcomm `SM8750P` / 16 GB | 4 | 121 ms | 306 ms | 0.73s (0.020 / 49.2×) | 11.18s (0.313 / 3.2×) | 0.27s (0.012 / 82.8×) | 247.2 MB |
| `SM-F966N` (Z Fold7) | Qualcomm `SM8750` / 12 GB | 1 | 114 ms | 315 ms | 1.18s (0.033 / 30.2×) | 15.39s (0.431 / 2.3×) | 0.40s (0.018 / 56.1×) | 190.4 MB |
| `SM-F966N` (Z Fold7) | Qualcomm `SM8750` / 12 GB | 4 | 139 ms | 372 ms | 0.94s (0.026 / 38.2×) | 13.65s (0.382 / 2.6×) | 0.37s (0.017 / 60.4×) | 229.8 MB |
| `2412DPC0AG` (`rodin`) | MediaTek `MT6899` / 12 GB (`sve2`/`svei8mm`) | 1 | 224 ms | 832 ms | 3.15s (0.088 / 11.3×) | 30.40s (0.852 / 1.2×) | 1.00s (0.045 / 22.4×) | 199.7 MB |
| `2412DPC0AG` (`rodin`) | MediaTek `MT6899` / 12 GB (`sve2`/`svei8mm`) | 4 | 233 ms | 813 ms | 1.37s (0.039 / 26.0×) | 20.76s (0.581 / 1.7×) | 0.45s (0.020 / 49.6×) | 248.0 MB |

\* `ko` 라이브는 실시간 대기 없이 3,200샘플 단위로 스트리밍 + 주기적 2-pass 재디코딩을 연속 실행한 최악 부하 기준이다.
이 결과를 반영해 `Settings.tinyasr_threads` 기본값을 `0`(자동: 코어 수 기준 최대 4스레드)으로 두고, 앱의
`TinyASR 고급 설정`에서 `자동`/`1`/`2`/`4`/`6`/`8`을 직접 선택할 수 있게 했다.

### 9.1 전사

| 구성 | 모델 | 기기 | ko-quiet CER | ko-noisy CER | ko-en CER | en WER | silence 오류 글자 | RTF | 최대 메모리 | 날짜·커밋 |
|------|------|------|------|------|------|------|------|------|------|------|
| 온디바이스 | Cohere Nano int8 | — | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | — |
| 온디바이스 | Telegram TinyASR (`ko`/`en`/`ja`/`zh`) | — | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | — |
| 온디바이스 | Nemotron 3.5 int8 | — | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | — |
| 온디바이스 | SenseVoice Small int8 (다국어 고속 대안) | — | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | — |
| 서버 | Cohere 2B Q8 | — | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | — |
| 서버 | Whisper large-v3-turbo Q8 | — | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | — |
| 클라우드 | Gemini Transcribe Live 1 | — | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | 해당 없음 | 해당 없음 | — |
| 클라우드 | Deepgram Nova-3 | — | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | 해당 없음 | 해당 없음 | — |
| 클라우드 | Soniox v6 | — | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | 해당 없음 | 해당 없음 | — |

### 9.2 LLM

| 구성 | 모델 | 기기 | 대화 한 건 시간 | 생성 속도 | 최대 메모리 | 온도 변화 | 요약 점수 | JSON 실패 | 날짜·커밋 |
|------|------|------|------|------|------|------|------|------|------|
| 온디바이스 | Gemma 4 E2B | — | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | — |
| 온디바이스 | Gemma 4 E4B | — | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | 미측정 | — |
| 서버 | Gemma 4 26B-A4B Q4 | — | 미측정 | 미측정 | 미측정 | 해당 없음 | 미측정 | 미측정 | — |
| 서버 | Gemma 4 12B Q4 | — | 미측정 | 미측정 | 미측정 | 해당 없음 | 미측정 | 미측정 | — |
| 클라우드 | Gemini 3.5 Flash-Lite | — | 미측정 | 해당 없음 | 해당 없음 | 해당 없음 | 미측정 | 미측정 | — |
| 클라우드 | Claude Haiku 5.5 | — | 미측정 | 해당 없음 | 해당 없음 | 해당 없음 | 미측정 | 미측정 | — |

## 10. 재선정 기준

다음 중 하나가 생기면 해당 구성만 다시 평가한다.

- 기본 모델이 §8.6의 합격선을 넘지 못한다.
- 대안의 `ko-quiet`와 `ko-noisy` CER이 모두 기본보다 낮고 속도와 메모리도 합격선 안이다.
- 폰이 정해졌을 때 RAM이 E2B에 모자라거나 E4B에 충분하다.
- RW-24를 시작할 때 Nano를 지원하는 sherpa-onnx 릴리스가 없다. 이때는 대안으로 시작한다.
- `korean-noisy-streaming-asr-0.6b`의 ONNX 변환본이 나오거나, 한국어 오류가 더 적은 1B 이하 모델이 나온다.
- 가격, 구독 크레딧, 데이터 이용 약관이 바뀌거나 모델 종료가 공지된다.
- 월 실시간 전사가 Gemini 크레딧 범위(§6.3)를 넘는다.
- 서버 Mac의 메모리가 바뀐다.

## 11. 남은 쟁점

| 쟁점 | 풀 사람과 방법 |
|------|------|
| Google AI Ultra가 5x인지 20x인지, Claude 요금제가 Pro·Max·Ultra 중 무엇인지 | 소유자 확인. 크레딧이 $40–$100, $0–$200으로 달라진다 |
| 크레딧 신청과 연결 | 소유자가 AI Studio와 claude.ai에서 직접 한다 |
| 발화 단위 자막으로 충분한지 | 소유자 판단. 부족하면 온디바이스 전사의 기본과 대안을 바꾼다 |
| 대상 폰의 기종과 RAM | RW-02에서 폰을 연결할 때 확인 |
| Omi 음성에서의 한국어 정확도 | §8로 측정. 지금 근거는 대부분 업체가 낭독 음성으로 직접 잰 값이다 |
| 모델 라이선스 고지 | 앱이 모델을 재배포하지 않고 배포처에서 받게 하더라도 고지 화면에 이름과 라이선스를 넣는다. OpenMDW는 재배포할 때 계약서와 출처 고지를 함께 두도록 요구한다 |
| 크레딧으로 낸 Gemini 사용량의 데이터 취급 | 약관은 활성 결제 계정이 있는 프로젝트를 유료 서비스로 본다. 크레딧은 따로 언급하지 않는다 |
| 조사하지 못한 후보 | ONNX Runtime GenAI, Cohere·Microsoft·Alibaba의 전사 API |

## 12. macOS 데스크톱 로컬 화자 분리 후보 (`DT-50`, 2026-12-31 확인)

Android `sherpa-onnx` AAR 버전 금지(`AGENTS.md` §2)와 분리해 `apps/macos` 전용 Rust 크레이트 후보를 조사했다.

| 후보 | crates.io 버전 | Rust MSRV | 라이선스 | 특징 및 판정 |
|------|----------------|-----------|----------|--------------|
| `speakrs` | `0.8.1` | `1.96` | `Apache-2.0` | Rust 네이티브 화자 분리, pyannote 급, CPU/CoreML/CUDA 지원. **1순위 실측·채택 후보** |
| `sherpa-onnx` (Rust) | `2.0.4` | 미표기 | `Apache-2.0` | pyannote-segmentation + WeSpeaker/3D-Speaker ONNX 래퍼. 대안 후보 |

- **실측 미완료(남은 쟁점 `DQ-2`)**: 현재 개발 환경에 비커밋 한국어 다화자 회의 평가 음성셋이 없어 DER·`×RT`·메모리 실측은 미수행 상태다. 1차 구현은 채널 분리(`MicAndSystem`: 마이크 = 나, 시스템 = 상대방) + 공용 화자 이름/병합 모델(`DT-51`)로 먼저 완결하고, 평가셋 확보 후 실측 수치를 이 표에 채운다.
- macOS 고정확도 오프라인 STT 실행기로는 정적 `whisper-rs`(`0.16.0`) 대신 외부 `whisper-cli` 서브프로세스(`OM-02`)와 `llama-server b13678` 감독기(`OM-01`)를 채택했다.

### 12.1 macOS 온디바이스 전사·요약 런타임 현황 (`DT-24`, `OM-01`–`OM-03`)

| 모델 | 런타임 | 라이선스 | 특징 및 상태 |
|------|--------|----------|--------------|
| `Telegram TinyASR` | `weft-core` 내장 (순수 Rust) | `Apache-2.0` | **기본 실시간 엔진**(즉시 자막, RAM ~120MB, 연결 완료) |
| `Cohere Transcribe 2 (2B, Q8)` | `llama-server` (`llama.cpp b13678`, 17.9 MB 1클릭 설치) | `MIT` / `Apache-2.0` | `POST /v1/audio/transcriptions` multipart + VAD 분할, `127.0.0.1` loopback `--offline` · 유휴 120초 해제 (`OM-01`·`OM-03` 연결 완료) |
| `Whisper large-v3-turbo (Q8)` | `whisper-cli` 외부 서브프로세스 (`brew install whisper-cpp`) | `MIT` | `unsafe_code = "deny"` 유지·번들 0 증가·`codesign` 무충돌·Homebrew `ggml-metal.so` 가속, VAD 분할 (`OM-02`·`OM-03` 연결 완료) |
| `Gemma 4 12B / 26B-A4B (QAT Q4)` | `llama-server` (`llama.cpp b13678` 공유 감독기) | `Apache-2.0` | `OpenAi::custom` loopback · `-c 16384 --reasoning off`, STT↔LLM 순차 전환 (`OM-01`·`OM-03` 연결 완료) |

- **VAD 발화 청크 연동**: `apps/macos/src/vad_chunker.rs` 기반으로 실시간(침묵 `500 ms`·상한 `25 s`·겹침 `500 ms`) 및 파일 전사(침묵 `650 ms`·상한 `30 s`·겹침 `500 ms`) 분할을 `CohereLlamaStt`·`WhisperCliStt`에 연결했다.

## 13. 통합 온디바이스 모델 확장 정본 카탈로그 (`UM-01`, 2027-01-01 API 실측)

[`24-unified-ondevice-models-diarization-plan.md`](24-unified-ondevice-models-diarization-plan.md)의 6대 전사(STT)·3대 추론·번역(LLM)·공용 화자 구분(`pyannote-segmentation-3.0` + `CAM++`/`NeMo TitaNet`) 확장을 위해 Hugging Face API(`?blobs=true`)와 GitHub 릴리스 API(`digest`), 미제공 해시 항목의 직접 스트림 SHA-256 계산으로 확인한 정본 목록이다.

### 13.1 공식 가용성 확인 결과 (`SenseVoice-Large` · `Qwen3-ASR` 스트리밍 · `sherpa-onnx 2.0.4`)

- **`SenseVoice-Large`**: Hugging Face `SenseVoice-Large` 검색 및 공식 `FunAudioLLM` 계정 조회 결과 공식 오픈웨이트 미공개(0건, `SenseVoiceSmall` 계열만 존재). 가짜 URL·비공식 가중치를 추가하지 않고 향후 공식 공개 시 추가 가능한 확장 슬롯으로만 문서화한다.
- **`Qwen3-ASR` 스트리밍**: 공식 `Qwen` 저장소(`Qwen/Qwen3-ASR-0.6B`, `Qwen/Qwen3-ASR-1.7B`)는 오프라인 구조다. 공식 스트리밍 ONNX/GGUF는 미공개(비공식 소규모 변환본 `qfuxa/qwen3-asr-0.6b-streaming`만 확인)이므로 가정 `UMA-1`에 따라 **`Silero VAD` 청킹 시뮬레이션 스트리밍**으로 배선한다.
- **`sherpa-onnx 2.0.4` AAR `javap` 실측**: `OfflineQwen3AsrModelConfig`, `OfflineWhisperModelConfig`, `OfflineTransducerModelConfig`, `OfflineNemoEncDecCtcModelConfig`, `OfflineSpeakerDiarization`, `OfflineSpeakerDiarizationConfig`, `OfflineSpeakerSegmentationModelConfig`, `OfflineSpeakerSegmentationPyannoteModelConfig`, `SpeakerEmbeddingExtractorConfig`, `FastClusteringConfig`가 `sherpa-onnx-2.0.4.aar`에 이미 모두 내장돼 있다(`sherpaVersion = "2.0.4"` 무변경 유지).
- **macOS/Linux `sherpa-onnx` 실행 전략**: 워크스페이스 `unsafe_code = "forbid"` / macOS `unsafe_code = "deny"` 및 심볼 충돌 회피를 위해 `sherpa-onnx v2.0.4` `shared-no-tts` 공식 CLI 실행 파일(`sherpa-onnx-offline`, `sherpa-onnx-offline-speaker-diarization` 등)을 외부 서브프로세스로 연동한다.

### 13.2 신규 전사 모델 (STT) — 온디바이스 · macOS · 자체 서버

| 용도 | 플랫폼 | 라이선스 | 추정 RAM | 크기(바이트) | SHA-256과 커밋 고정 주소 |
|------|--------|----------|----------|--------------|---------------------------|
| Qwen3-ASR 0.6B int8 (`conv_frontend.onnx`) | Android·macOS·Server | Apache-2.0 | ~1.9 GB (고RAM 주의) | 44,148,281 | `d22dc4423e0940e49884e903d2ea2f7e5567c14fc1aed97e4e26d6b8f208ef9e`<br><https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/68818b2313fe77bd06f6a7c5068ff3ef59d02b8a/conv_frontend.onnx> |
| Qwen3-ASR 0.6B int8 (`encoder.int8.onnx`) | Android·macOS·Server | Apache-2.0 | — | 182,491,662 | `60748d3e6744a57c9c91e1b17424a6c2990567e8adceb0783940c03ed98fa9d9`<br><https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/68818b2313fe77bd06f6a7c5068ff3ef59d02b8a/encoder.int8.onnx> |
| Qwen3-ASR 0.6B int8 (`decoder.int8.onnx`) | Android·macOS·Server | Apache-2.0 | — | 755,914,231 | `4f6885be5959ae26af3089d38ee7972c5fafbeeb1cf8d5e76eab6d8b61ca5771`<br><https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/68818b2313fe77bd06f6a7c5068ff3ef59d02b8a/decoder.int8.onnx> |
| Qwen3-ASR 0.6B int8 (`tokenizer/vocab.json`) | Android·macOS·Server | Apache-2.0 | — | 2,776,833 | `ca10d7e9fb3ed18575dd1e277a2579c16d108e32f27439684afa0e10b1440910`<br><https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/68818b2313fe77bd06f6a7c5068ff3ef59d02b8a/tokenizer/vocab.json> |
| Qwen3-ASR 0.6B int8 (`tokenizer/merges.txt`) | Android·macOS·Server | Apache-2.0 | — | 1,671,853 | `8831e4f1a044471340f7c0a83d7bd71306a5b867e95fd870f74d0c5308a904d5`<br><https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/68818b2313fe77bd06f6a7c5068ff3ef59d02b8a/tokenizer/merges.txt> |
| Qwen3-ASR 0.6B int8 (`tokenizer/tokenizer_config.json`) | Android·macOS·Server | Apache-2.0 | — | 12,487 | `4942d005604266809309cabc9f4e9cb89ce855d59b14681fdc0e1cc62ea26c4c`<br><https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/68818b2313fe77bd06f6a7c5068ff3ef59d02b8a/tokenizer/tokenizer_config.json> |
| Qwen3-ASR 0.6B Q8 GGUF (`Qwen3-ASR-0.6B-Q8_0.gguf`) | macOS·Server (`llama-server`) | Apache-2.0 | ~1.4 GB | 804,749,536 | `05c9e10cecb37f6fc0cac0e786195dba82f12c15021f0b8a09473dbf3b6f090d`<br><https://huggingface.co/ggml-org/Qwen3-ASR-0.6B-GGUF/resolve/b98bf4381df3b400b929dcaff0dc83b6dafe221b/Qwen3-ASR-0.6B-Q8_0.gguf> |
| Qwen3-ASR 0.6B Q8 GGUF (`mmproj-Qwen3-ASR-0.6B-Q8_0.gguf`) | macOS·Server (`llama-server`) | Apache-2.0 | — | 214,392,544 | `3b5e371a03e7d14bc1b5a66f38ff3c5eec3a99b3f96deb72b3814da9adafb16d`<br><https://huggingface.co/ggml-org/Qwen3-ASR-0.6B-GGUF/resolve/b98bf4381df3b400b929dcaff0dc83b6dafe221b/mmproj-Qwen3-ASR-0.6B-Q8_0.gguf> |
| Qwen3-ASR 1.7B Q8 GGUF (`Qwen3-ASR-1.7B-Q8_0.gguf`) | macOS·Server (`llama-server`) | Apache-2.0 | ~3.2 GB | 2,165,035,232 | `cd5f5ce9d7c9c03ff47d54d7f2726e63a39e61e3001640c5d08b6e4d3aed1e6d`<br><https://huggingface.co/ggml-org/Qwen3-ASR-1.7B-GGUF/resolve/3b2c29585c2180452ccb14d3b6b58127f352400d/Qwen3-ASR-1.7B-Q8_0.gguf> |
| Qwen3-ASR 1.7B Q8 GGUF (`mmproj-Qwen3-ASR-1.7B-Q8_0.gguf`) | macOS·Server (`llama-server`) | Apache-2.0 | — | 355,709,376 | `24eaf9a96fa94fe36ed0c1de68d44cccdb3f2229ee614e5b1b5bab951bc37883`<br><https://huggingface.co/ggml-org/Qwen3-ASR-1.7B-GGUF/resolve/3b2c29585c2180452ccb14d3b6b58127f352400d/mmproj-Qwen3-ASR-1.7B-Q8_0.gguf> |
| Whisper small int8 ONNX (`small-encoder.int8.onnx`) | Android·macOS·Server | MIT | ~650 MB | 112,442,483 | `4cbe7b22fa9026b843b60a68640c747de05bafb1a11b57edc0e66c232d9f33a9`<br><https://huggingface.co/csukuangfj/sherpa-onnx-whisper-small/resolve/8f3c18b358db4d1f2fc1eae49d75cd20989e4309/small-encoder.int8.onnx> |
| Whisper small int8 ONNX (`small-decoder.int8.onnx`) | Android·macOS·Server | MIT | — | 262,226,114 | `acad50b5c782696e91b55914cc5ab4f756f1532f76e22aa6fc615f39fb69a8ee`<br><https://huggingface.co/csukuangfj/sherpa-onnx-whisper-small/resolve/8f3c18b358db4d1f2fc1eae49d75cd20989e4309/small-decoder.int8.onnx> |
| Whisper small int8 ONNX (`small-tokens.txt`) | Android·macOS·Server | MIT | — | 816,730 | `b34b360dbb493e781e479794586d661700670d65564001f23024971d1f2fa126`<br><https://huggingface.co/csukuangfj/sherpa-onnx-whisper-small/resolve/8f3c18b358db4d1f2fc1eae49d75cd20989e4309/small-tokens.txt> |
| Whisper small Q8 (`ggml-small-q8_0.bin`) | macOS·Server (`whisper-cli`) | MIT | ~550 MB | 264,464,607 | `49c8fb02b65e6049d5fa6c04f81f53b867b5ec9540406812c643f177317f779f`<br><https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-small-q8_0.bin> |
| Whisper large-v3-turbo int8 ONNX (`turbo-encoder.int8.onnx`) | Android (고RAM 주의) | MIT | ~1.7 GB | 674,716,297 | `b02dcdf54f348741e93fe732b67d933c8dcb6735655f710640143081db38878b`<br><https://huggingface.co/csukuangfj/sherpa-onnx-whisper-turbo/resolve/2ca6ff69fc878651b770880507669577ac41c2ff/turbo-encoder.int8.onnx> |
| Whisper large-v3-turbo int8 ONNX (`turbo-decoder.int8.onnx`) | Android (고RAM 주의) | MIT | — | 361,080,764 | `20accd02388482eb3a46bd615631adfdc85e1eb2c7db9ea3f02a40ffe6b81547`<br><https://huggingface.co/csukuangfj/sherpa-onnx-whisper-turbo/resolve/2ca6ff69fc878651b770880507669577ac41c2ff/turbo-decoder.int8.onnx> |
| Whisper large-v3-turbo int8 ONNX (`turbo-tokens.txt`) | Android | MIT | — | 816,730 | `b34b360dbb493e781e479794586d661700670d65564001f23024971d1f2fa126`<br><https://huggingface.co/csukuangfj/sherpa-onnx-whisper-turbo/resolve/2ca6ff69fc878651b770880507669577ac41c2ff/turbo-tokens.txt> |
| Nemotron 3.5 Streaming 160ms int8 | 선택 저지연 대안 | OpenMDW-1.1 | ~900 MB | 475,273,363 | `a81909a1780d84cff16d73c15e13e67d9d81d8839faf14870d507d8499f7a61a`<br><https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-160ms-int8-2026-06-11.tar.bz2> |
| Nemotron 3.5 Streaming 320ms int8 | 선택 저지연 대안 | OpenMDW-1.1 | ~900 MB | 475,272,949 | `5f311142337a5c161e92d49f7a3009d8607d3836f39d610bff5307c74d1d2c53`<br><https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-320ms-int8-2026-06-11.tar.bz2> |
| Nemotron 3.5 Streaming 1120ms int8 | 선택 고처리량 대안 | OpenMDW-1.1 | ~900 MB | 475,276,334 | `adbdd5e9fef87300c37cebfcfc4f1ebe56845c860c8a760af0a1dd65ce9beed3`<br><https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-1120ms-int8-2026-06-11.tar.bz2> |

### 13.3 신규 추론 · 번역 모델 (LLM GGUF: `Gemma` · `Qwen` · `Hy-MT`)

| 용도 | 플랫폼 | 라이선스 | 추정 RAM | 크기(바이트) | SHA-256과 커밋 고정 주소 |
|------|--------|----------|----------|--------------|---------------------------|
| Gemma 4 E2B QAT Q4 GGUF (`gemma-4-E2B_q4_0-it.gguf`) | Android (`libweft_llama` 선택)·macOS·Server | Apache-2.0 | ~4.2 GB | 3,349,516,256 | `fa401b55b07ee70a54c6dae3903c783a6e65064312529ea57175cb5f8dec6634`<br><https://huggingface.co/google/gemma-4-E2B-it-qat-q4_0-gguf/resolve/675cff42a74c774d6cb76f76d8eacb49b48c9b93/gemma-4-E2B_q4_0-it.gguf> |
| Qwen3.5 2B Q4_K_M GGUF (`Qwen3.5-2B-Q4_K_M.gguf`) | Android (`libweft_llama`)·macOS·Server | Apache-2.0 | ~2.0 GB | 1,280,835,840 | `aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223`<br><https://huggingface.co/unsloth/Qwen3.5-2B-GGUF/resolve/f6d5376be1edb4d416d56da11e5397a961aca8ae/Qwen3.5-2B-Q4_K_M.gguf> |
| Qwen3.5 4B Q4_K_M GGUF (`Qwen3.5-4B-Q4_K_M.gguf`) | Android (고RAM)·macOS·Server | Apache-2.0 | ~3.6 GB | 2,740,937,888 | `00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4`<br><https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/resolve/e87f176479d0855a907a41277aca2f8ee7a09523/Qwen3.5-4B-Q4_K_M.gguf> |
| Qwen3.5 9B Q4_K_M GGUF (`Qwen3.5-9B-Q4_K_M.gguf`) | macOS·Server (`llama-server`) | Apache-2.0 | ~7.0 GB | 5,680,522,464 | `03b74727a860a56338e042c4420bb3f04b2fec5734175f4cb9fa853daf52b7e8`<br><https://huggingface.co/unsloth/Qwen3.5-9B-GGUF/resolve/3885219b6810b007914f3a7950a8d1b469d598a5/Qwen3.5-9B-Q4_K_M.gguf> |
| Qwen3 4B Q4_K_M GGUF (`Qwen3-4B-Q4_K_M.gguf`) | macOS·Server (`llama-server`) | Apache-2.0 | ~3.4 GB | 2,497,280,256 | `7485fe6f11af29433bc51cab58009521f205840f5b4ae3a32fa7f92e8534fdf5`<br><https://huggingface.co/Qwen/Qwen3-4B-GGUF/resolve/bc640142c66e1fdd12af0bd68f40445458f3869b/Qwen3-4B-Q4_K_M.gguf> |
| Qwen3 8B Q4_K_M GGUF (`Qwen3-8B-Q4_K_M.gguf`) | macOS·Server (`llama-server`) | Apache-2.0 | ~6.2 GB | 5,027,783,488 | `d98cdcbd03e17ce47681435b5150e34c1417f50b5c0019dd560e4882c5745785`<br><https://huggingface.co/Qwen/Qwen3-8B-GGUF/resolve/7c41481f57cb95916b40956ab2f0b139b296d974/Qwen3-8B-Q4_K_M.gguf> |
| Qwen3 14B Q4_K_M GGUF (`Qwen3-14B-Q4_K_M.gguf`) | macOS·Server (`llama-server`) | Apache-2.0 | ~10.8 GB | 9,001,753,984 | `5eaa0870bd81ed3b58a630a271234cfa604e43ffb3a19cd68e54a80dd9d52a66`<br><https://huggingface.co/unsloth/Qwen3-14B-GGUF/resolve/a04a82c4739b3ef5fa6da7d10261db2c67dd1985/Qwen3-14B-Q4_K_M.gguf> |
| Hy-MT3 1.8B Q4_K_M GGUF (`Hy-MT3-1.8B-Q4_K_M.gguf`) | Android (`libweft_llama`)·macOS·Server | Apache-2.0 | ~1.9 GB | 1,348,432,160 | `bae6e591103654ff43ef0de7d1492f6e6df1f955505f6bb2cc52e86fc399a942`<br><https://huggingface.co/tencent/Hy-MT3-1.8B-GGUF/resolve/02969629feae5b30a9c084179517a5de188f8862/Hy-MT3-1.8B-Q4_K_M.gguf> |

### 13.4 공용 화자 구분 모델 (`pyannote-segmentation-3.0` + `CAM++` / `NeMo TitaNet`) 및 `sherpa-onnx` 런타임

| 용도 | 플랫폼 | 라이선스 | 추정 RAM | 크기(바이트) | SHA-256과 커밋 고정 주소 |
|------|--------|----------|----------|--------------|---------------------------|
| 화자 분할 `pyannote-segmentation-3.0` (`model.int8.onnx`) | Android·macOS·Server | MIT (`pyannote/segmentation-3.0`) | ~120 MB | 1,540,506 | `d582f4b4c6b48205de7e0643c57df0df5615a3c176189be3fc461e9d18827b5d`<br><https://huggingface.co/csukuangfj/sherpa-onnx-pyannote-segmentation-3-0/resolve/9403a6902bb58e3d5ae8c7e77c3422de279db2e0/model.int8.onnx> |
| 화자 임베딩 기본 `3D-Speaker CAM++` (`zh_en_16k-common_advanced`) | Android·macOS·Server | Apache-2.0 (`modelscope/3D-Speaker`) | ~180 MB | 28,281,165 | `53cab20ba8f2eb2f6e2d89ecc18e88ef3222169b61b4419cbc13666744a4574b`<br><https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx> |
| 화자 임베딩 고정밀 대안 `NeMo TitaNet Large` (`nemo_en_titanet_large.onnx`) | Android·macOS·Server | CC-BY-4.0 (`nvidia/speakerverification_en_titanet_large`) | ~350 MB | 101,405,493 | `d51abcf31717ef28162f26acb9d44dd4127c3d44c9b8624f699f3425daca8e77`<br><https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/nemo_en_titanet_large.onnx> |
| 화자 임베딩 경량 참고 `NeMo TitaNet Small` (`nemo_en_titanet_small.onnx`) | 참고 대안 | CC-BY-4.0 | ~220 MB | 40,257,283 | `ad4a1802485d8b34c722d2a9d04249662f2ece5d28a7a039063ca22f515a789e`<br><https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/nemo_en_titanet_small.onnx> |
| `sherpa-onnx v2.0.4` macOS arm64 CLI/라이브러리 (`shared-no-tts`) | macOS | Apache-2.0 | — | 30,081,908 | `3cc8adbcccd438e6246c830ad27dff1bae7606fe83353a0af513b4c920dda824`<br><https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.4/sherpa-onnx-v2.0.4-osx-arm64-shared-no-tts.tar.bz2> |
| `sherpa-onnx v2.0.4` Linux x64 CLI/라이브러리 (`shared-no-tts`) | Server (x86_64) | Apache-2.0 | — | 41,877,951 | `cfcec5d93bf52bd3d4653fe766a6cf6018ca2986563a4245617b9353c1eb1327`<br><https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.4/sherpa-onnx-v2.0.4-linux-x64-shared-no-tts.tar.bz2> |
| `sherpa-onnx v2.0.4` Linux arm64 CLI/라이브러리 (`shared-cpu`) | Server (aarch64) | Apache-2.0 | — | 43,867,763 | `e17a7c8a8871863f7d6ea5521d33b1ac9700dbf5ee131772834fbe17a1eced4e`<br><https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.4/sherpa-onnx-v2.0.4-linux-aarch64-shared-cpu.tar.bz2> |

> **고지 주의**: `NeMo TitaNet`은 `CC-BY-4.0`, `SenseVoice Small`은 `FunASR 모델 라이선스`, `Nemotron 3.5`는 `OpenMDW-1.1`이므로 앱 내 라이선스·모델 고지 화면에 출처와 라이선스를 유지한다. `speaker-recongition-models` 철자(`recongition`)는 업스트림 GitHub 릴리스 태그 원문이다.
