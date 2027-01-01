# 21 — 설정 계층·클라우드·오디오 버그·Galaxy Fold·플랫폼 동등성·위젯 소스 및 3회 재귀 검수 계획 (PF-nn)

이 문서는 `196b13d`(2027-01-01) 이후 소유자가 실사용 중 제기한 9가지 개선 요구(자동 요약 미사용 시 제목 수동 입력, Android 기록 오디오 무음/재생 불가 버그 조사·수정, 처리 구성과 모델·서버 설정 계층 분리, 자체 서버 프로파일 편집 경로, 클라우드 제공자별 API 키·Custom 조건부 노출·OpenCode Go 세션 ID 헤더·모델 조회·연결 테스트, Android Galaxy Fold·태블릿·가로/세로 폼팩터 대응, 전 플랫폼 기능 제공표 동등화, 데스크탑·Android 위젯 입력 소스 변경 녹음 시작, 최소 3회 독립 재귀 검수)를 **별도 실행 세션이 이전 대화 없이 끝까지 구현·검증할 수 있도록** 정리한 독립 실행 계획서다.

- 기준 커밋: `196b13d` (2027-01-01, GitHub 원격 `johnpark-bin/Weft`)
- 선행 계획: [`docs/20-ux-parity-models-timestamp-plan.md`](20-ux-parity-models-timestamp-plan.md) (`UX-01`–`UX-10` 완료)
- 상위 기준 문서: [`AGENTS.md`](../AGENTS.md), [`docs/08-dev-workflow.md`](08-dev-workflow.md), [`docs/11-ui-guide.md`](11-ui-guide.md), [`docs/14-server-ui-guide.md`](14-server-ui-guide.md), [`docs/18-desktop-ui-guide.md`](18-desktop-ui-guide.md), [`docs/specs/processing-backends.md`](specs/processing-backends.md), [`docs/specs/widget.md`](specs/widget.md)

---

## 1. 목표와 배경 (실측 기반 문제 정의)

실제 코드와 지침을 전수 점검해 확인한 8가지 핵심 문제와 재귀 검수 요구를 아래처럼 정의한다.

1. **자동 요약 미사용(`Backend::Disabled`) 시 제목·요약 부재 및 제목 강제 입력 경로 부족**:
   - 코어 [`store.rs`](../crates/core/src/store.rs)(`L892-L903`)와 [`engine/mod.rs`](../crates/core/src/engine/mod.rs)(`L445-L457`)의 `edit_conversation(id, title, summary)`는 이미 구현돼 있다(수정 시 `edited = 1`, `fragment` 해제, 대기 중 `summarize` 취소, Markdown 노트 재작성).
   - 그러나 **macOS [`main.rs`](../apps/macos/src/main.rs)(`L3580-L4100`)는 `edit_conversation`을 한 번도 호출하지 않아** 기록 상세에서 제목·요약을 직접 입력할 경로가 전혀 없다.
   - **Android [`ConversationScreen.kt`](../apps/android/app/src/main/kotlin/org/libreomi/app/ui/ConversationScreen.kt)(`L95`, `L918`)**에는 상단 연필 아이콘(`EditDialog`)이 있으나, 자동 요약 꺼짐 상태에서 `(제목 없음)` 헤더·요약 영역에 즉각적인 제목 입력 유도 CTA가 약하고, 목록/검색 카드에서 `summary`가 비어 있을 때 첫 전사 문장 발췌가 없어 여러 `(제목 없음)` 항목을 구분하기 어렵다.
2. **Android 기록 오디오 무음/재생 불가(파일은 있는 듯하나 전사문만 있는 버그)**:
   - 코드 정밀 추적 결과 **3가지 확정 코드 결함 + 1가지 실기기 실측 대상**이 확인됐다:
     - **(원인 A — 선행 무음 오프셋 불일치 & 앵커 부재, 확정)**: [`crates/core/src/engine/audio.rs`](../crates/core/src/engine/audio.rs)(`L196-L225`)의 `LiveCapture`는 세션 시작 즉시 무음 구간부터 `.live-<id>.wav`에 전부 기록하지만, [`merge_conversation`](../crates/core/src/engine/mod.rs)(`L1451`)은 `Conversation.created_at`을 **첫 발화 조각의 `start_at`**으로 설정한다. Android [`ConversationScreen.kt`](../apps/android/app/src/main/kotlin/org/libreomi/app/ui/ConversationScreen.kt)(`L228-L249`, `L376`)는 앵커 매핑 없이 `playFromMs(0L)`와 `(item.atMs - conversation.createdAt)`로 시크하므로, 발화 전 대기 무음이 있으면 전체 재생과 첫 구간 재생 모두 **앞부분 무음만 재생**되고 표시 길이(`conversationDurationMs`)도 실제 WAV 길이와 어긋난다(macOS만 별도 `retained_audio_anchors:<id>`를 사용한다).
     - **(원인 B — `MediaPlayer` 오디오 속성·포커스·오류 리스너 누락, 확정)**: `ConversationScreen.kt:L232-L246`은 `AudioAttributes(USAGE_MEDIA, CONTENT_TYPE_SPEECH)`, `AudioFocus`, `setOnErrorListener` 없이 메인 스레드에서 `prepare()`/`start()`를 호출한다(`DeviceScreen.kt:L376` 오디오 시험은 `USAGE_MEDIA`를 명시). BLE/음성 스트림 경합이나 디코딩 실패 시 오류가 조용히 삼켜져 무음 또는 멈춤처럼 보일 수 있다.
     - **(원인 C — `.rec` 미변환 폴백 & 지연 전사 분할(`others`) 원음 누락, 확정)**: [`engine/mod.rs`](../crates/core/src/engine/mod.rs)(`L2092`)에서 `.rec → .wav` 변환 실패 시 커스텀 컨테이너 `.rec` 경로가 그대로 `retained_audio:<id>`에 등록되며, `retained_audio_path`(`L1023`)도 `.rec`을 반환해 Android `MediaPlayer`가 재생하지 못한다. 또한 `transcribed()`(`L2099-L2112`)가 2분 침묵으로 분할 생성한 `others` 대화에는 `retained_audio`가 연결되지 않는다.
     - **(원인 D — 무음 Opus 폴백 및 실기기 캡처 진폭 진단 필요)**: `LiveCapture::write_frame`(`audio.rs:L101`)에서 `OpusDecoder::decode` 실패 시 로그 없이 `vec![0; self.last_len]`(무음)을 쓰고 있으며, `Microphone.kt`의 `AudioSource.DEFAULT`가 특정 기기(Galaxy Fold 등)에서 저음량/무음 녹음되는지 실기기 `.wav` 추출로 **먼저 실측 진단**한 뒤 수정해야 한다.
3. **처리 구성과 모델·서버 설정 계층 혼재**:
   - 현재 `처리 · AI` 그룹 아래 `온디바이스 모델`만 별도 메뉴(`SettingsTab::Models` / `Routes.MODELS`)로 분리돼 있고, **클라우드 설정**과 **자체 서버 설정**은 `처리 구성` 페이지 내부 하단에 종속돼 있다(`apps/macos/src/main.rs:L5600-6020`, `ProcessingScreen.kt:L140-156`).
   - `처리 구성`은 전체 처리 시나리오(전송 정책·STT/LLM 1순위·자동 요약·Fallback 순서·전사 언어·오디오 보관)만 맡고, 개별 백엔드 구성요소는 **`온디바이스 모델` / `클라우드 모델` / `자체 서버`**로 같은 계층의 독립 메뉴로 분리해야 직관적이다.
4. **자체 서버 프로파일 편집 경로 부재 (macOS)**:
   - Android [`ProcessingScreen.kt`](../apps/android/app/src/main/kotlin/org/libreomi/app/ui/ProcessingScreen.kt)(`L690-L795`, `ServerProfileEditor`)는 이름·URL·활성 토글·토큰 교체·우선순위 이동·연결 시험·삭제를 모두 지원하지만, **macOS [`main.rs`](../apps/macos/src/main.rs)(`L5717-L5837`)는 `연결 시험`과 `삭제`만 제공**하고 등록된 서버의 이름·주소·토큰·활성 여부·우선순위를 수정할 수 없다.
5. **클라우드 설정 UI/UX·저장 구조·Custom 조건부 노출·OpenCode Go 세션 헤더·모델 조회·연결 테스트**:
   - **키 저장 구조 vs UI 착시**: [`crates/core/src/settings.rs`](../crates/core/src/settings.rs)(`L69-L87`)의 `SecretKey`는 이미 5개 키(`gemini`, `deepgram`, `openai`, `anthropic`, `custom_llm`)를 별도 저장하지만, **macOS [`main.rs`](../apps/macos/src/main.rs)(`L5910-L5965`)**는 입력창 1개 + 5개 저장 버튼만 나열하고 제공자별 저장 상태(`설정됨`/`미설정`)·삭제·모델 선택창이 없어 키 하나만 쓰는 UI처럼 보인다.
   - **모델명 저장 구조 한계**: `Settings.cloud_llm_model`이 단일 문자열이라 OpenAI/Gemini/Anthropic 간 제공자를 전환하면 이전 제공자 모델명이 덮어써지거나 초기화된다(`ProcessingScreen.kt:L590`). 제공자별 선택 모델을 보존하는 맵(`cloud_llm_models` / `cloud_stt_models`, 기존 필드 하위 호환 미러)으로 확장해야 한다.
   - **Custom 엔드포인트 조건부 노출**: macOS(`main.rs:L5968-L6015`)와 서버 TUI/Web은 `Custom`이 아닐 때도 Custom URL/모델 입력란이 상시 노출된다. 전 플랫폼에서 **`Custom` 선택 시에만** 엔드포인트·추가 헤더 UI를 표시해야 한다.
   - **OpenCode Go 세션 ID 헤더 요구사항**: 외부 문서 확인 결과 **OpenCode Go**(`https://opencode.ai/inference/go/openai/v1`)는 모든 텍스트 추론 요청에 대화별로 안정적이고 고유한 ID를 담은 **`x-opencode-session`** 헤더를 요구한다(매 요청 랜덤 금지, 서로 다른 대화 간 단일 전역 ID 공유 금지). 현재 `OpenAi`와 `LlmRequest`에는 커스텀 HTTP 헤더와 대화별 세션 ID 주입 경로가 없다.
   - **전 제공자 `/models` 조회 및 연결 테스트**: 현재 코어는 `OpenAi::custom(...).models()`(`custom_llm_models`)만 노출하며, OpenAI 공식·Gemini·Anthropic 모델 목록 조회가 없고 macOS에는 모델 조회·클라우드 연결 테스트 UI 자체가 없다.
6. **Android Galaxy Fold·태블릿 폼팩터 및 가로/세로 레이아웃 대응 부재**:
   - [`AndroidManifest.xml`](../apps/android/app/src/main/AndroidManifest.xml)(`L45-L49`)의 `MainActivity`에 `android:configChanges`와 `android:resizeableActivity="true"`가 선언돼 있지 않아 Galaxy Fold 펼침/접힘 시 Activity가 파괴·재생성되며, 상태 유실·화면 초기화·닫힘 문제가 발생할 수 있다.
   - [`Common.kt`](../apps/android/app/src/main/kotlin/org/libreomi/app/ui/Common.kt)(`L267`)는 `width >= 600.dp` 1단계(`isWideWindow`)만 분기하고, `androidx.window:window`(`FoldingFeature` 힌지/자세)·3단계 `WindowSizeClass`(`Compact`/`Medium`/`Expanded`)·가로/세로 가이드·2패인(`History` 목록–상세, `Settings` 마스터–디테일, `Live` 적응형 2열)이 구현돼 있지 않다.
7. **플랫폼별 기능 제공표 불일치 (Parity 갭)**:
   - macOS에는 Android에 있는 `Fallback` 순서, `다시 요약`, 전사 조각 수정·원문 보기·교정 제안·조각→메모리, 다중 삭제, TinyASR 스레드, Omi 버튼·게인·LED·SD 동기화가 빠져 있다.
   - Android에는 macOS에 있는 외부 오디오 파일 가져오기(SAF), `대화 중간 분할`, `화자 병합`, 전역 `화자 이름 사전`, `로컬 캘린더` 전용 설정 및 요약 맥락 토글(`use_calendar_context_for_summary`)이 빠져 있다.
8. **데스크탑·Android 위젯 입력 소스 변경 후 녹음 시작 흐름 부재**:
   - macOS 메뉴 막대([`menubar.rs`](../apps/macos/src/platform/menubar.rs))와 WidgetKit([`WeftWidget.swift`](../apps/macos/widget/WeftWidget.swift))는 현재 고정/마지막 `capture_mode`로 `toggle-recording`만 호출하며 위젯에서 입력 소스(`마이크` / `시스템 소리` / `마이크+시스템` / `Omi BLE`)를 선택해 녹음을 시작할 수 없다.
   - Android 홈 화면 위젯([`StatusWidget.kt`](../apps/android/app/src/main/kotlin/org/libreomi/app/widget/StatusWidget.kt), [`WidgetState.kt`](../apps/android/app/src/main/kotlin/org/libreomi/app/widget/WidgetState.kt))도 `Source.OMI` 전용으로 동작해 `휴대폰 마이크`로 전환하거나 위젯에서 소스를 골라 녹음할 수 없다.

---

## 2. 범위와 제외 대상

### 2.1 포함 범위

| 영역 | 대상 경로 | 점검·구현 내용 |
|------|-----------|----------------|
| **코어 · FFI** | `crates/core/src/{settings.rs,store.rs,audio.rs,recording.rs,insights.rs}`, `crates/core/src/backend/{mod.rs,openai.rs,anthropic.rs,gemini.rs}`, `crates/core/src/engine/{mod.rs,audio.rs,providers.rs,jobs.rs,tests.rs}`, `crates/ffi/src/{lib.rs,types.rs}` | `LiveCapture` 앵커(`retained_audio_anchors:<id>`)·`.rec` 미변환 폴백 차단·`others` 원음 매핑·Opus 디코드 실패 로깅, 제공자별 모델 맵, 범용 커스텀 HTTP 헤더 + `LlmRequest.session_id`(`{{session_id}}`) 치환 + OpenCode Go 프리셋, 전 제공자 `list_cloud_llm_models`, `test_llm`·`edit_conversation` FFI/회귀 테스트 |
| **macOS 앱** | `apps/macos/src/{main.rs,prefs.rs,i18n.rs}`, `apps/macos/src/platform/{menubar.rs,widget_bridge.rs,ble.rs,audio_capture.rs}`, `apps/macos/widget/WeftWidget.swift` | `History` 제목·요약 수동 편집(빈 제목 빠른 CTA)·다시 요약·조각 편집/원문/교정 제안/메모리·다중 삭제, 설정 4그룹 내 `처리 구성` / `온디바이스 모델` / `클라우드 모델` / `자체 서버` 분리, 서버 프로파일 편집·토큰·우선순위, 클라우드 제공자별 키/모델 조회/Custom 조건부+OpenCode Go 헤더/연결 테스트, `Fallback`·TinyASR 스레드·Omi 설정 동등화, 메뉴 막대·WidgetKit 입력 소스 선택 녹음 |
| **Android 앱** | `apps/android/app/src/main/{AndroidManifest.xml,res/values*/strings.xml,res/layout/widget_*.xml}`, `apps/android/app/build.gradle.kts`, `apps/android/app/src/main/kotlin/org/libreomi/app/{MainActivity.kt,session/Recorder.kt,session/RecordingSwitch.kt,widget/*,ui/*}` | 오디오 무음/재생 버그 수정(실기기 진단·`MediaPlayer` `AudioAttributes`/포커스/에러 처리·앵커 기반 시크·실제 파일 길이 표시), `SettingsScreen` 계층 분리(`ProcessingScreen` / `CloudModelsScreen` / `ServersScreen`), 빈 제목 빠른 입력·전사 발췌, Galaxy Fold `configChanges`·`WindowManager`·3단계 `WindowSizeClass`·2패인(`History`/`Settings`)·`Live` 2열, Parity(SAF 외부 오디오 가져오기·대화 분할·화자 병합·전역 화자 사전·로컬 캘린더 설정+요약 맥락), 위젯 소스 전환(`Omi`↔`휴대폰 마이크`)·기본 소스 설정 |
| **자체 서버** | `crates/server/src/{config.rs,cloud.rs,admin.rs,tui.rs}`, `crates/server/web/{admin.html,admin.js}` | `Custom` 선택 시에만 Custom URL·추가 헤더(`{{session_id}}` / OpenCode Go 프리셋) 노출, `RealCloud::llm` 커스텀 헤더·세션 ID 전달, TUI/Web 동등성 |
| **문서 · 가이드** | `docs/11-ui-guide.md`, `docs/14-server-ui-guide.md`, `docs/18-desktop-ui-guide.md`, `docs/specs/{processing-backends,widget,storage,meeting-session,macos-audio-ble}.md`, `docs/manual/*`, `README.md`, `SUMMARY.ko.md`, `AGENTS.md` | UI/UX 변경 전 공통 가이드 선교정(본 계획 수립 PR에서 1차 교정 완료), 구현 결과와 문서·매뉴얼 최종 정합 |
| **재귀 검수** | `PF-12`–`PF-14` (최소 3사이클) | 독립 검수 에이전트 투입 → Top 3(+추가/사소) → 가이드 선교정 → 구현·검증·`--no-ff` 병합 |

### 2.2 제외 대상 (이 계획에서 하지 않음)

- **`sherpa-onnx` 버전 변경 (`OP-52` `Cohere Transcribe 2 Nano` Android AAR)**: `OQ-7` 확정 및 `AGENTS.md` §2 금지 규칙 준수.
- **유료 Apple Developer 등록·공증·`.dmg` 패키징 (`DQ-6`)**: 로컬 개발 서명 유지(Ad-hoc `chronod` 제약은 기존대로 메뉴 막대 위젯 병행 안내).
- **화자 프로필 자동 음성 임베딩 평가셋 (`DQ-2`)**: 소유자 평가셋 확보 전까지 수동 `화자 이름 사전` 유지.
- **Omi 펌웨어 업그레이드(`C-3`), 클라우드 API 키·토큰·개인 전사문 취급·커밋, 무단 `v*` 태그/Release/Play 게시/`git push`**: 소유자 별도 요청 시에만 수행.
- **iOS 셸(`apps/ios`) 기능 확장**: 코어/FFI 변경 후 빌드 가능 상태(`--platform ios`)만 유지한다.

---

## 3. 제약, 확정 사항, 가정 및 미결 사항

### 3.1 절대 제약 (`AGENTS.md` 승계)

- **가이드라인 우선**: UI/UX·레이아웃·용어 변경은 [`docs/11-ui-guide.md`](11-ui-guide.md), [`docs/14-server-ui-guide.md`](14-server-ui-guide.md), [`docs/18-desktop-ui-guide.md`](18-desktop-ui-guide.md)에 먼저 반영한 뒤 전 플랫폼에 동등 적용한다.
- **코어 경계**: 업무 규칙·헤더/세션 주입·모델 조회·오디오 앵커 규칙은 `crates/core`에 두고, 코어는 UI·플랫폼 API를 호출하지 않는다([`03-architecture.md`](03-architecture.md) §1). `crates/core` `unsafe_code = "forbid"`, `apps/macos` `unsafe_code = "deny"`.
- **보안·비밀 보호**: API 키·토큰·인증 헤더 원문은 로그·오류 메시지·JSON 백업·위젯 스냅샷·UI 저장 상태(`rememberSaveable`)에 절대 남기지 않는다. 커스텀 헤더에 예약 헤더(`Authorization`, `Host`, `Content-Length`, `Transfer-Encoding`) 덮어쓰기를 금지하고 헤더명·값(CR/LF 금지)을 검증한다.
- **다국어·i18n·대비 회귀 방지**: Android 문자열은 `values/strings.xml`과 `values-ko/strings.xml`에 동시 추가한다. macOS 문자열은 `i18n::tr`/`match lang`으로 `no_untranslated_korean_literals_in_macos_ui_sources`를 통과한다. Catppuccin Latte/Mocha · Mauve 4.5:1 AA(`ThemeTest`, `latte_and_mocha_semantic_pairs_meet_wcag_aa`)를 유지한다.
- **의존성 버전 고정 & 테스트 보호 & Git 병합 규칙**: Gradle/Cargo 의존성은 정확한 버전으로 고정한다. 테스트 삭제·건너뛰기·약화 금지. 버그는 재현 테스트 실패를 먼저 확인한 뒤 수정한다. `main` 직접 커밋·ff·squash·fixup·force push 금지. 모든 브랜치는 [`docs/08-dev-workflow.md`](08-dev-workflow.md) §2.4의 4단계(`B` → rebase·검증 `T` → 조상/단일 작업 확인 → `--no-ff` + `HEAD^1`/`HEAD^2`)로 1건씩 병합한다.
- **개인정보 보호**: 실기기/로컬 `weft.db` 전사 원문과 실제 녹음 음성은 출력·로그·커밋에 남기지 않는다. 스크린샷·진단 임시 파일(`/tmp/weft-pf-*`)은 검수 직후 삭제한다.

### 3.2 확정 사항 (소유자 요청 및 2027-01-01 답변 반영)

| ID | 확정 내용 | 근거 |
|----|-----------|------|
| PFD-1 | 자동 요약 미사용(`Backend::Disabled`) 또는 요약 전 대화에서도 모든 플랫폼에서 사용자가 제목·요약을 직접 입력·수정할 수 있어야 한다 | 2027-01-01 소유자 요청 |
| PFD-2 | Android 기록의 오디오 무음/재생 불가(전사문은 존재) 버그는 실제 원인을 조사·분석하고 재현 테스트를 세운 뒤 근본 해결한다 | 2027-01-01 소유자 요청 |
| PFD-3 | `처리 구성`은 전체 처리 시나리오·전송 정책·Fallback만 담당하고, **`온디바이스 모델` / `클라우드 모델` / `자체 서버`**는 같은 계층의 별도 메뉴 항목으로 분리한다 | 2027-01-01 소유자 요청 |
| PFD-4 | 등록된 자체 서버는 macOS·Android 모두에서 이름·주소·토큰·활성 여부·우선순위를 수정·시험·삭제할 수 있어야 한다 | 2027-01-01 소유자 요청 |
| PFD-5 | 클라우드 설정은 제공자별 API 키 저장·상태 표시·삭제, 제공자별 선택 모델 보존, **`Custom` 선택 시에만 엔드포인트 설정 노출**, Provider `/models` 엔드포인트 조회·선택, 설정값 기반 **연결 테스트**를 전 플랫폼 공통으로 제공한다 | 2027-01-01 소유자 요청 |
| PFD-6 | **PFQ-1 확정 (OpenCode Go · Custom 헤더)**: Custom LLM은 **범용 커스텀 HTTP 헤더(키-값 목록) + `{{session_id}}` 대화별 안정 ID 자동 치환 + `OpenCode Go` 원클릭 프리셋**(`https://opencode.ai/inference/go/openai/v1`, `x-opencode-session: weft-{{session_id}}`)을 코어·Android·macOS·자체 서버 공통으로 지원한다 | 2027-01-01 소유자 확정 |
| PFD-7 | **PFQ-2 확정 (플랫폼 동등성 범위)**: OS·하드웨어 제약이 아닌 기능은 모든 플랫폼이 동등하게 제공한다(**Android SAF 외부 오디오 파일 가져오기** 및 **macOS Omi 기기 설정(버튼·게인·LED·SD 동기화)** 포함) | 2027-01-01 소유자 확정 |
| PFD-8 | **PFQ-3 확정 (Android Galaxy Fold·태블릿 대응)**: 휴대폰·폴더블·태블릿 폼팩터 및 가로/세로 가이드라인을 수립하고, Fold 펼침/접힘 시 앱이 닫히지 않는 연속성(`configChanges`·상태 보존) + **`History`(목록–상세)와 `Settings`(마스터–디테일) 2패인** + **`Live` 가로/펼침 적응형 2열**을 구현한다 | 2027-01-01 소유자 확정 |
| PFD-9 | 데스크탑 위젯(메뉴 막대·WidgetKit)과 Android 홈 화면 위젯 모두에서 **입력 소스를 선택·변경해 녹음을 시작**하는 흐름(및 설정 내 기본 위젯 입력 소스)을 기능적으로 동등하게 제공한다 | 2027-01-01 소유자 요청 |
| PFD-10 | **PFQ-4 확정 (재귀 검수 & 설치·배포)**: 구현 완료 후 **최소 3회 독립 검수·개선 루프**를 수행하고, 로컬 `main` `--no-ff` 병합 + 이 머신 `/Applications/Weft.app`·연결 Android(Galaxy Fold `SM-F966N` 포함) 설치를 수행한다. `crates/server`가 변경되므로 로컬·`darkshire` 서버까지 재배포하고, `origin/main` `push`는 별도 요청 시에만 수행한다 | 2027-01-01 소유자 확정 |

### 3.3 가정 (별도 반대가 없으면 실행 세션이 따르는 기본안)

| ID | 가정 내용 | 근거 / 위험 완화 |
|----|-----------|------------------|
| PFA-1 | `Settings` 확장은 기존 키·JSON과 100% 하위 호환을 유지한다(`#[serde(default)]`, `cloud_llm_models`/`cloud_stt_models` 미러링, `custom_llm_headers: Vec<CustomHeader>` 기본 빈 목록, `widget_input_source` 기본값은 플랫폼 기존 기본 동작과 일치) | 기존 `weft.db`·JSON v1 백업 무손실 업그레이드 |
| PFA-2 | `{{session_id}}` 치환 값은 요약(`summarize`/청크 합치기/재요약)에서 `conv-<conversation_id>`, 채팅(`ask`)에서 `chat-<thread_or_day_id>`, 연결 테스트(`test_llm`)에서 `test-<uuid>`를 사용한다 | OpenCode Go의 "대화별 안정 고유 ID 유지, 매 요청 랜덤·전역 공유 금지" 요구 충족 |
| PFA-3 | Provider `/models` 엔드포인트 조회는 OpenAI(`GET /v1/models`), Gemini(`GET /v1beta/openai/models`), Anthropic(`GET /v1/models` with `x-api-key` + `anthropic-version`), Custom(`GET {url}/models` + 정적 커스텀 헤더)을 지원하고, 엔드포인트 미지원/오류 시 수동 모델명 입력 폴백을 유지한다 | 일부 OpenAI 호환 프록시가 `/models`를 비활성화해도 설정 가능 |
| PFA-4 | Android `MainActivity`의 `android:configChanges`에는 `orientation\|screenSize\|screenLayout\|smallestScreenSize\|keyboard\|keyboardHidden\|navigation`을 넣고, **`locale`/`layoutDirection`/`uiMode`는 제외**해 기존 `AppLanguage` 전환과 시스템 다크/라이트 전환이 깨지지 않게 한다 | Fold 펼침/접힘 시 Activity 재생성 방지와 언어/테마 리소스 정합 동시 보장 |
| PFA-5 | Android SAF 외부 오디오 가져오기는 `wav`/`m4a`/`mp3`/`aac`/`flac`/`ogg`/`opus`를 Android `MediaExtractor`+`MediaCodec`으로 16 kHz 모노 PCM16 WAV로 디코딩한 뒤 코어 파일 전사 파이프라인에 투입한다(외부 FFmpeg 바이너리 미추가) | APK 크기·라이선스·보안 리스크 최소화, Android API 26+ 기본 지원 |
| PFA-6 | 매 사이클 검수는 구현 문맥과 분리된 새 `research` 읽기 전용 서브에이전트가 수행한다 | 구현자 편향 최소화 |

### 3.4 미결 사항

**설계 결정 미결 사항 없음** — `PFQ-1`–`PFQ-4`는 모두 2027-01-01 소유자 답변으로 확정돼 §3.2(`PFD-6`–`PFD-8`, `PFD-10`)로 승격했다.

> **실행 중 진단 분기(체크포인트)**: `PF-01`에서 연결된 Android 실기기(`SM-F966N` 등)의 최근 녹음 WAV 파일과 `adb logcat`을 먼저 검사해 원인 A/B/C 외에 기기 고유 원인 D(예: 특정 `AudioSource` 무음 또는 Omi `OpusFs320` 디코드 실패)가 발견되면 `PF-01`의 검증 근거에 기록하고 함께 수정한다. 실기기 미연결 시에도 원인 A/B/C 수정 + 단위/계측 테스트 + 소유자 실기기 확인 절차를 완료하고 `PF-01` 남은 쟁점에 정직하게 적는다.

---

## 4. 전 플랫폼 기능 제공표 (AS-IS vs TO-BE Parity Matrix)

플랫폼 자체의 OS·하드웨어 제약이 아닌 기능은 Android·macOS가 동등하게 제공하고, 추론 서버(`crates/server`)는 추론·경로·클라우드/자체 모델 계약을 일치시킨다.

| 기능 영역 | Android (AS-IS → TO-BE) | macOS (AS-IS → TO-BE) | Server (AS-IS → TO-BE) | 담당 작업 |
|-----------|-------------------------|-----------------------|------------------------|-----------|
| 기록 제목·요약 수동 편집 (요약 꺼짐 대응) | 상단 연필만 → **빈 제목 빠른 입력 CTA + 빈 요약 전사 발췌** | 없음 → **편집 UI·단축키 + 빈 제목 빠른 CTA + 전사 발췌** | 해당 없음 | `PF-03` |
| 기록 원음 저장·구간 점프 재생 | 무음/오프셋 버그 → **코어 앵커 시크·MediaPlayer 보강·`.rec` 폴백 차단** | 앵커 기반 재생 → **코어 공통 앵커 통합·회귀 유지** | 해당 없음 | `PF-01` |
| 설정 계층 (`처리 구성` / `온디바이스` / `클라우드` / `자체 서버`) | `처리 구성`에 혼재 → **4개 동일 계층 독립 화면** | `처리 구성`에 혼재 → **4개 동일 계층 독립 탭** | `경로` 탭에 Custom 조건부·헤더 정합 | `PF-04`, `PF-05`, `PF-06` |
| 자체 서버 프로파일 편집(이름/URL/토큰/활성/우선순위/시험) | 있음 → **`자체 서버` 독립 화면으로 승격** | 추가·시험·삭제만 → **이름·URL·토큰·활성·우선순위 편집 완전 동등** | 해당 없음 | `PF-04`, `PF-05` |
| 클라우드 설정(제공자별 키·모델 보존·`/models` 조회·Custom 조건부·OpenCode Go 세션 헤더·연결 테스트) | Custom 모델 조회·연결 테스트만 → **전 제공자 `/models`·모델 보존·OpenCode Go 헤더·독립 화면** | 단일 키 입력창·Custom 상시·모델조회/테스트 없음 → **전 항목 완전 동등** | Custom 상시·헤더 없음 → **Custom 조건부·OpenCode Go 헤더·TUI/Web 정합** | `PF-02`, `PF-04`, `PF-05`, `PF-06` |
| 처리 구성 Fallback 순서 & TinyASR 스레드 | 있음 → **유지** | 없음 → **단계별 Fallback 순서·TinyASR 스레드 추가** | 있음 → **유지** | `PF-04`, `PF-08` |
| 대화 다시 요약 / 조각 수정·원문·교정 제안·조각→메모리 / 다중 삭제 | 있음 → **유지** | 없음 → **전 항목 추가** | 해당 없음 | `PF-08` |
| 대화 중간 분할 / 화자 병합 / 전역 화자 이름 사전 | 없음 → **전 항목 추가** | 있음 → **유지** | 해당 없음 | `PF-09` |
| 로컬 캘린더 설정(권한·선택·요약 맥락 토글) | 필터 다이얼로그만(요약 맥락 UI 없음) → **전용 설정 화면 + 요약 맥락 토글** | 있음 → **유지** | 해당 없음 | `PF-09` |
| 외부 오디오 파일 가져오기 | 없음(기존 가이드 차이 철회) → **SAF 파일 선택 + `MediaCodec` 디코드 가져오기** | 있음 → **유지** | 해당 없음 | `PF-09` |
| Omi 기기 설정(버튼 매핑·마이크 게인·LED·SD 카드 동기화) | 있음 → **유지** | BLE 연결·배터리만 → **버튼·게인·LED·SD 동기화 추가** | 해당 없음 | `PF-08` |
| 위젯 입력 소스 선택·변경 후 녹음 시작 | Omi 고정 → **`Omi`↔`휴대폰 마이크` 소스 전환 + 기본 소스 설정** | 마지막 모드 고정 → **메뉴 막대 서브메뉴 + WidgetKit Medium 소스 선택 + 기본 소스 설정** | 해당 없음 | `PF-10` |
| 적응형 폼팩터(폰/폴더블/태블릿 · 가로/세로 · 2패인) | `isWideWindow` 1단계·`configChanges` 없음 → **Galaxy Fold 연속성·3단계·2패인(`History`/`Settings`)·`Live` 2열** | 유동 2패인 완료 → **유지** | TUI 60×16–120×40, Web 360–1280px → **유지** | `PF-07` |

### 플랫폼 자체의 불가피한 OS·하드웨어 제약 (의도된 차이로 유지)

- **Android `Nemotron 3.5` / `LiteRT-LM`**, **Android 배터리 최적화 예외 안내**: Android OS/런타임 고유 항목.
- **시스템 오디오 캡처(Core Audio Process Tap)**: macOS 14.4+ OS 고유 기능(Android는 통화/타 앱 오디오 캡처 정책 제약으로 `휴대폰 마이크` + `Omi BLE` 유지).
- **모델 저장 경로**: macOS/Linux 공용 `~/.local/share/weft/models` vs Android Scoped Storage `filesDir/models`.
- **macOS WidgetKit `.appex` Ad-hoc 서명 제약(`DQ-6`)**: 로컬 Ad-hoc 서명 시 `chronod` 제외로 메뉴 막대 위젯을 기본 경로로 병행.

---

## 5. 읽을 문서와 영향받는 코드

### 5.1 실행 세션이 먼저 읽을 문서

| 순서 | 문서 | 목적 |
|------|------|------|
| 1 | [`AGENTS.md`](../AGENTS.md) | 전역 규칙, 금지 사항, 검증 명령, 가이드 우선 원칙 |
| 2 | [`docs/21-parity-settings-audio-fold-plan.md`](21-parity-settings-audio-fold-plan.md) (본 문서) | 9개 요구 범위, 확정 사항(`PFD-1`–`PFD-10`), Parity 표, 작업 순서·상태 |
| 3 | [`docs/08-dev-workflow.md`](08-dev-workflow.md) | 브랜치·커밋·회귀 테스트 원칙·4단계 `--no-ff` 병합·정리 절차 |
| 4 | [`docs/11-ui-guide.md`](11-ui-guide.md), [`docs/18-desktop-ui-guide.md`](18-desktop-ui-guide.md), [`docs/14-server-ui-guide.md`](14-server-ui-guide.md) | 개정된 설정 계층·클라우드/자체 서버·Fold/태블릿/가로세로·위젯 기준 |
| 5 | [`docs/specs/processing-backends.md`](specs/processing-backends.md), [`docs/specs/widget.md`](specs/widget.md), [`docs/specs/storage.md`](specs/storage.md) | 커스텀 헤더·`{{session_id}}`·`/models`·위젯 소스·오디오 보관 계약 |
| 6 | [`docs/04-android-platform-notes.md`](04-android-platform-notes.md), [`docs/05-omi-ble-protocol.md`](05-omi-ble-protocol.md), [`docs/09-device-verification.md`](09-device-verification.md) | Android 권한/빌드, Omi GATT 상수, 실기기 검증 절차 |

### 5.2 주요 영향 코드

- **Core / FFI**:
  - 오디오·앵커: `crates/core/src/engine/audio.rs` (`LiveCapture`, `AudioPath`), `crates/core/src/engine/mod.rs` (`audio`, `finalize_live`, `transcribed`, `retained_audio_path`, `edit_conversation`), `crates/core/src/recording.rs`, `crates/core/src/store.rs`
  - 설정·클라우드·헤더·모델 조회: `crates/core/src/settings.rs` (`Settings`, `CloudLlm`, `CloudStt`, `SecretKey`, `CustomHeader`), `crates/core/src/backend/mod.rs` (`LlmRequest.session_id`), `crates/core/src/backend/openai.rs` (`OpenAi::send`, `models`, 커스텀 헤더/치환), `crates/core/src/backend/anthropic.rs` (`models`), `crates/core/src/engine/providers.rs`, `crates/core/src/engine/jobs.rs`, `crates/core/src/insights.rs`, `crates/ffi/src/{lib.rs,types.rs}`
- **macOS (`apps/macos/`)**:
  - `apps/macos/src/main.rs`: `render_history` (`L3529-L4691`), `render_settings` (`L5212-L8319`), `SettingsTab`, `handle_menu_command` (`L1176-L1207`), `toggle_recording` (`L1417-L1812`)
  - `apps/macos/src/platform/menubar.rs` (`MenuCommand`, `StatusBarItem`, `parse_weft_url`), `widget_bridge.rs`, `ble.rs`, `audio_player.rs`, `prefs.rs`, `i18n.rs`
  - `apps/macos/widget/WeftWidget.swift` (`WeftWidgetConstants`, `SmallWidgetView`, `MediumWidgetView`)
- **Android (`apps/android/`)**:
  - `apps/android/app/src/main/AndroidManifest.xml`, `apps/android/app/build.gradle.kts`, `MainActivity.kt`
  - `ui/Common.kt` (`WindowAdaptiveInfo`, `isWideWindow`), `ui/LibreOmiApp.kt` (`Routes`, `Main`, `TabRail`), `ui/HistoryScreen.kt`, `ui/ConversationScreen.kt` (`MediaPlayer`, `EditDialog`, 분할/화자 병합), `ui/LiveScreen.kt`, `ui/SettingsScreen.kt`, `ui/ProcessingScreen.kt` + 신규 `ui/CloudModelsScreen.kt`, `ui/ServersScreen.kt`, `ui/SpeakersScreen.kt`, `ui/CalendarSettingsScreen.kt`
  - `session/Recorder.kt`, `session/RecordingSwitch.kt`, `session/Microphone.kt`, `platform/AudioRetention.kt`, `platform/AudioImport.kt`(신규)
  - `widget/StatusWidget.kt`, `widget/WidgetState.kt`, `res/layout/widget_*.xml`, `res/values*/strings.xml`
- **Server (`crates/server/`)**:
  - `crates/server/src/{config.rs,cloud.rs,admin.rs,tui.rs}`, `crates/server/web/{admin.html,admin.js}`

---

## 6. 수용 기준 (`PFAC-1`–`PFAC-11`)

| ID | 수용 기준 | 확인 방법 |
|----|-----------|-----------|
| PFAC-1 | Android 녹음(폰 마이크·Omi BLE·지연 전사 분할 포함)에서 선행 무음 구간이 있어도 저장된 `.wav`가 정상 재생되고, `▶ MM:SS` 점프 시 실제 해당 발화 지점이 재생되며, `.rec` 커스텀 파일이 `MediaPlayer`에 전달되지 않는다 | 실기기 진단 로그 + 코어 앵커/분할 재현 테스트 + Android `ConversationScreen` 재생·오류 처리 테스트 |
| PFAC-2 | 자동 요약이 꺼짐(`Backend::Disabled`)이거나 제목이 비어 있는 대화에서도 macOS·Android 모두에서 제목·요약을 즉시 입력·저장할 수 있고, 저장 즉시 목록·검색·Markdown 노트에 반영된다 | 코어 `edit_conversation` + FTS 테스트 + macOS/Android UI 로직 테스트 및 실스크린샷 |
| PFAC-3 | `처리 · AI` 아래 **`처리 구성` / `온디바이스 모델` / `클라우드 모델` / `자체 서버`**가 동일 계층 독립 메뉴/화면으로 분리돼 있고, `처리 구성`은 시나리오·보안 정책·Fallback만 관리한다 | macOS·Android 설정 화면 대조 및 내비게이션/단위 테스트 |
| PFAC-4 | macOS·Android 모두에서 등록된 자체 서버의 이름·주소·토큰(저장 여부 표시/교체/삭제)·활성 여부·우선순위·개별 연결 시험을 수정·저장할 수 있다 | macOS·Android 서버 프로파일 CRUD 단위 테스트 + 실스크린샷 |
| PFAC-5 | 클라우드 설정에서 제공자별 API 키 저장 상태 표시·저장·삭제가 분리되고, 제공자 전환 시 선택 모델이 보존되며, **`Custom` 선택 시에만** 엔드포인트 URL·추가 헤더가 표시된다 | 코어 `Settings` 직렬화/하위 호환 테스트 + macOS·Android·Server UI 검증 |
| PFAC-6 | Custom LLM에서 **범용 추가 HTTP 헤더 + `{{session_id}}` 대화별 안정 ID 치환 + `OpenCode Go` 프리셋**(`x-opencode-session`)이 동작하며, 요약(대화 ID)·질문(채팅 ID)·연결 테스트 요청에 올바른 헤더가 전달되고 예약 헤더·개행 주입은 거부된다 | 대역 HTTP 서버를 쓰는 `crates/core`·`crates/server` 단위/통합 테스트 |
| PFAC-7 | OpenAI·Gemini·Anthropic·Custom 모두에서 Provider `/models` 엔드포인트 조회·선택과 설정값 기반 **연결 테스트**가 macOS·Android에서 동작한다(엔드포인트 미지원 시 수동 입력 폴백) | 대역 HTTP 서버 코어 테스트 + macOS/Android UI 확인 |
| PFAC-8 | Android 앱이 Galaxy Fold 펼침/접힘 및 가로/세로 전환 시 닫히거나 상태를 잃지 않으며, `Compact`/`Medium`/`Expanded`와 `FoldingFeature`에 따라 `History`(목록–상세)·`Settings`(마스터–디테일) 2패인 및 `Live` 적응형 2열로 레이아웃이 전환된다 | Foldable/Tablet/Phone(가로·세로) 에뮬레이터·실기기(`SM-F966N`) 연속성 확인 + `ScreenLogicTest` |
| PFAC-9 | §4 기능 제공표의 OS·하드웨어 비제약 항목(macOS Fallback·다시 요약·조각 편집/교정/메모리·다중 삭제·Omi 설정 / Android SAF 오디오 가져오기·대화 분할·화자 병합·전역 화자 사전·로컬 캘린더 설정+요약 맥락)이 모두 동등하게 동작한다 | 항목별 단위 테스트 + macOS·Android 화면 비교 |
| PFAC-10 | macOS 메뉴 막대·WidgetKit(Medium) 및 Android 홈 화면 위젯에서 입력 소스를 선택·변경해 녹음을 시작할 수 있고, 설정에서 위젯 기본 입력 소스를 지정할 수 있다(전사·제목·요약 비노출 불변식 유지) | `menubar`/`widget_bridge` 단위 테스트 + `WidgetStateTest`/`StatusWidgetTest` + 실기기/macOS 확인 |
| PFAC-11 | 독립 검수 에이전트 기반 재귀 검수·개선 사이클이 **최소 3회** 완료되고 치명 결함 0건이며, §7 전체 회귀 검증·앱 설치·필요 시 서버 재배포가 통과한다 | 본 문서 §9.2·§9.3 기록 + §7 명령 출력 |

---

## 7. 회귀 검증 방법

```bash
# 1. Rust 포맷 검사
cargo fmt --check -p weft-core -p weft-ffi -p weft-macos -p weft-server

# 2. 전체 테스트 및 린트 (코어, 서버, Android 단위·린트)
./build.sh test
./build.sh test --target app --platform macos
./scripts/build_test.sh

# 3. macOS 릴리스 번들 + WidgetKit 서명 검증
./build.sh build --platform macos --mode release
codesign --verify --deep --strict target/macos/Weft.app

# 4. Android dev APK 빌드 및 iOS 빌드 호환 확인(코어/FFI 변경 시)
./build.sh build --target app --platform android --mode dev
./build.sh build --platform ios

# 5. 서버 TUI·웹 미리보기 대조
python3 scripts/admin_preview.py --check 2>/dev/null || cargo test -p weft-server
```

---

## 8. 구현 순서, 의존 관계 및 작업 목록 (`PF-01`–`PF-15`)

```mermaid
flowchart TD
    PF01["PF-01: Android 오디오 무음/재생 버그 진단·수정"] --> PF11["PF-11: 문서·가이드·매뉴얼 최종 정합"]
    PF02["PF-02: 코어·FFI·서버 설정/커스텀 헤더/OpenCode Go/모델 조회"] --> PF04["PF-04: macOS 설정 계층 분리·클라우드·자체 서버 편집"]
    PF02 --> PF05["PF-05: Android 설정 계층 분리·클라우드·자체 서버"]
    PF02 --> PF06["PF-06: Server TUI/Web Custom 조건부·헤더 정합"]
    PF03["PF-03: 전 플랫폼 무요약 제목·요약 수동 편집 UX"] --> PF11
    PF04 --> PF08["PF-08: macOS 기능 동등화 (Fallback·편집·Omi)"]
    PF05 --> PF07["PF-07: Android Galaxy Fold·태블릿·가로/세로 2패인"]
    PF07 --> PF09["PF-09: Android 기능 동등화 (SAF·분할·화자·캘린더)"]
    PF08 --> PF10["PF-10: 데스크탑·Android 위젯 입력 소스 선택·녹음 시작"]
    PF09 --> PF10
    PF06 --> PF11
    PF10 --> PF11
    PF11 --> PF12["PF-12: Cycle 1 독립 검수·개선"]
    PF12 --> PF13["PF-13: Cycle 2 독립 검수·개선"]
    PF13 --> PF14["PF-14: Cycle 3 독립 검수·개선"]
    PF14 --> PF15["PF-15: 최종 검증·앱 설치·서버 재배포"]
```

> 병렬 위임 시 권장 분리: `PF-01`·`PF-02` 완료 후 macOS 트랙(`PF-03` macOS → `PF-04` → `PF-08`), Android 트랙(`PF-03` Android → `PF-05` → `PF-07` → `PF-09`), Server 트랙(`PF-06`)을 별도 worktree로 병렬 진행할 수 있다. 병합은 반드시 메인 세션이 의존 순서대로 1건씩 [`docs/08-dev-workflow.md`](08-dev-workflow.md) §2.4 4단계 `--no-ff`로 수행한다.

### Phase 0 — 버그 해결·코어 기반·기능 구현 및 동등화

#### PF-01 — Android 기록 오디오 무음/재생 불가 버그 실측 진단 및 근본 해결
- **선행**: 없음 (데이터 신뢰성 최우선)
- **상태**: `완료`
- **범위**:
  - **1단계(진단)**: 연결 Android 기기(`adb devices`)가 있으면 최근 녹음의 `recordings/` 메타·헤더·실제 WAV 길이·선행 무음·RMS/Peak dBFS·확장자(`.wav` vs `.rec`)와 `logcat`을 비파괴 조회해 원인 A/B/C 외 기기 고유 원인 D 여부를 확정한다(전사 원문/음성 파일 커밋·출력 금지).
  - **2단계(재현 테스트 선행)**: (a) 녹음 시작 후 선행 무음 → 발화 시 `created_at`과 `.live-<id>.wav` 시작 시각 차이 재현 테스트, (b) `.rec → .wav` 변환 실패 시 `.rec`을 `retained_audio`로 오등록하는 재현 테스트, (c) `transcribed()`의 `others` 분할 시 원음 누락 재현 테스트를 먼저 작성해 실패를 확인한다.
  - **3단계(코어·FFI 수정)**:
    - `crates/core/src/engine/audio.rs`의 `LiveCapture`에 녹음 시작 시각·스트림 오프셋 앵커(`retained_audio_anchors:<id>`)를 기록하고, `OpusDecoder::decode` 실패 시 무음 카운트·경고 로그를 남긴다.
    - `crates/core/src/engine/mod.rs`: `retained_audio_path` 및 `transcribed()`에서 비재생 커스텀 `.rec`을 원음으로 등록하지 않게 막고(변환 재시도 또는 미보유 처리), `transcribed()` 분할 `others`에 대해서도 해당 구간 WAV 슬라이스 또는 앵커 매핑을 제공한다.
    - FFI에 `retained_audio_info(id)`(경로·실제 WAV 길이·앵커/시작 오프셋) 노출.
  - **4단계(Android 수정)**:
    - `ConversationScreen.kt`: `MediaPlayer`에 `AudioAttributes(USAGE_MEDIA, CONTENT_TYPE_SPEECH)`, `AudioFocus`, `setOnErrorListener`, 비동기 `prepareAsync` 또는 IO 준비를 적용해 무음 삼킴을 없앤다.
    - 오디오 바 표시 길이를 발화 길이가 아닌 **실제 WAV 길이**로 표시하고, 전체 재생 시작 시 선행 무음이 길면 첫 발화 지점 시크/표시를 지원하며, 구간 `▶ MM:SS` 시크에 코어 앵커 매핑을 적용한다.
    - `Microphone.kt` 실기기 진단에서 `AudioSource` 문제가 확인되면 함께 교정한다.
- **완료 조건**: `PFAC-1` 충족, 재현 테스트 통과, `./build.sh test` 통과.
- **검증 근거**: 연결 기기 2대(`TB322FC`, `2412DPC0AG`) 비파괴 점검 결과 `org.weft.app.next`만 설치돼 있고 `files/core/recordings/`가 비어 있으며(0건), `SM-F966N`(Galaxy Fold)는 미연결이라 실기기 `.wav` 추출 진단은 수행 불가. 재현 테스트 3건 선행 실패 확인 후 수정: (a) `live_leading_silence_records_anchors_before_first_segment_created_at`(앵커 미저장 실패 → 통과), (b) `failed_rec_conversion_must_not_be_returned_as_retained_audio`(레거시 `.rec` 경로 반환 실패 → 통과), (c) `transcribed_others_split_retains_audio_for_each_conversation`(`others` 원음 누락 실패 → 통과). 추가 단위 테스트(`audio_timeline_sync_matches_macos_json_schema_and_maps_offsets`, `wav_info_and_slice_handle_extra_chunks_and_exclude_rec`, `live_capture_counts_corrupt_opus_decode_failures_and_keeps_sync`, `AudioPlaybackTest`) 및 `cargo fmt --check`, `cargo clippy --locked --all-targets -p weft-core -p weft-ffi -- -D warnings`, `cargo test --locked -p weft-core -p weft-ffi`, `cargo build --locked -p weft-ffi --lib`, `apps/android/gradlew :app:testDebugUnitTest :app:lintDebug` 통과.
- **남은 쟁점**: `PF-15` 중 새로 연결된 Galaxy Fold(`SM_F966N`)의 `files/core/recordings/` 비파괴 진단 결과, 기존 저장본 3건이 모두 Omi SD 카드(`opus`, `src=sdcard`) 녹음이며 실제 WAV 길이(`11.06s`/`23.92s`/`33.28s`)와 `conv_dur_ms`(`6.96s`/`4.04s`/`0.96s`)가 크게 어긋나 있었다(본 `PF-01`에서 실제 WAV 길이 표시·앵커 시크·`.rec` 차단 수정 완료). 추가로 **원인 D 정황**으로 약 11.0초 주기 풀스케일(`peak=32768`, `0.0 dBFS`) 스파이크(SD 카드 파일 경계/Opus 디코더 리셋 추정)와 본문 `-55~-58 dBFS` 저음량이 관찰됐다(`SM_F966N` 내 `retained_audio_anchors` 부재는 이전 빌드 저장분이라 정상). 소유자 확인 후 Omi SD 카드 프레임 경계/게인(`MIC_GAIN`) 후속 수정을 별도 이슈로 진행하는 것을 권장하며, `AudioSource.DEFAULT` 폰 마이크 실측도 함께 확인한다.

#### PF-02 — 코어·FFI·서버 설정 확장: 제공자별 모델, 범용 커스텀 헤더(`{{session_id}}`·OpenCode Go), 전 제공자 `/models` 조회
- **선행**: 없음 (`PF-01`과 병렬 가능하나 `crates/core` 머지 순서 주의)
- **상태**: `완료`
- **범위**:
  - `crates/core/src/settings.rs`:
    - `CustomHeader { name: String, value: String }` 및 `Settings.custom_llm_headers: Vec<CustomHeader>` 추가(예약 헤더 `Authorization`/`Host`/`Content-Length`/`Transfer-Encoding`·CR/LF·빈 이름 거부 검증).
    - `Settings.cloud_llm_models: BTreeMap<String, String>` / `cloud_stt_models: BTreeMap<String, String>` 추가(기존 `cloud_llm_model`·`cloud_stt_model`과 무손실 자동 이행·미러링).
    - `Settings.widget_input_source: String` (플랫폼별 위젯 기본 입력 소스, 빈 값이면 플랫폼 기본값).
    - `OpenCode Go` 프리셋 상수 제공(`https://opencode.ai/inference/go/openai/v1`, 헤더 `x-opencode-session: weft-{{session_id}}`).
  - `crates/core/src/backend/mod.rs`: `LlmRequest`에 `pub session_id: Option<String>` 추가.
  - `crates/core/src/insights.rs`·`crates/core/src/engine/jobs.rs`·`crates/core/src/engine/mod.rs`:
    - 요약(`summarize`·청크 합치기)에 `conv-<conversation_id>`, 질문(`ask`)에 안정 채팅 세션 ID(`chat-<id>`), 연결 테스트(`test_llm`)에 `test-<id>` 주입.
  - `crates/core/src/backend/openai.rs` & `anthropic.rs` & `engine/providers.rs`:
    - `OpenAi::with_headers(...)`로 요청 시 `{{session_id}}` 치환 헤더 적용(로그·오류에 헤더 값 원문 미노출).
    - `Anthropic::models(&cancel)`(`GET /v1/models` with `x-api-key` + `anthropic-version`) 추가.
    - `Engine::list_cloud_llm_models(provider: Option<CloudLlm>)` 통합 API로 OpenAI·Gemini·Anthropic·Custom 전 제공자 `/models` 조회 지원(Custom은 정적 커스텀 헤더 포함, `{{session_id}}`는 조회 시 제외 또는 테스트 ID 처리).
  - `crates/ffi/src/{lib.rs,types.rs}`: 신규 필드·`list_cloud_llm_models`·`test_llm` 바인딩 노출(구 `custom_llm_models` 하위 호환 유지).
  - `crates/server/src/{config.rs,cloud.rs}`: `Config.custom_llm_headers` 추가 및 `RealCloud::llm`에서 헤더·`session_id` 전달.
- **완료 조건**: `PFAC-5` 코어 부분, `PFAC-6`, `PFAC-7` 코어 부분 충족, 대역 HTTP 서버 단위 테스트 통과.
- **검증 근거**: `OPENCODE_GO_BASE_URL`/`OPENCODE_GO_SESSION_HEADER`/`OPENCODE_GO_SESSION_VALUE`/`SESSION_ID_PLACEHOLDER`/`RESERVED_CUSTOM_HEADERS` 상수·`CustomHeader`·`list_cloud_llm_models`·`test_llm` 구현. `cargo fmt --check -p weft-core -p weft-ffi -p weft-server` 통과, `cargo test -p weft-core`(349+11+3 passed, 0 failed), `cargo test -p weft-ffi`(5 passed, 0 failed), `cargo test -p weft-server`(85 passed, 0 failed), `cargo check -p weft-macos` 통과, `cargo clippy -p weft-core -p weft-ffi -p weft-server --all-targets -- -D warnings` 0경고 통과.
- **남은 쟁점**: 앱→자체 서버(`OpenAi::server`) 간 `session_id` HTTP 전달은 `server-protocol.md` 범위 밖이라 보류(`weft-server` 직접 `session_id` JSON 필드 파싱은 구현됨). Android `ScreenLogicTest.kt`의 `Settings(...)` 생성자는 신규 필드 초기화만 추가했고 Kotlin Gradle 테스트는 `PF-05`에서 FFI 바인딩 재생성과 함께 검증한다.

#### PF-03 — 전 플랫폼 자동 요약 꺼짐 시 수동 제목·요약 입력 UX
- **선행**: 없음
- **상태**: `완료`
- **범위**:
  - **macOS (`apps/macos/src/main.rs`)**:
    - 기록 상세 헤더·툴바에 **`제목·요약 편집`** 버튼(`Cmd+E`)과 인라인/편집 패널을 추가해 `engine.edit_conversation(&id, &title, &summary)` 호출.
    - `conv.title.trim().is_empty()`(특히 `Backend::Disabled` 자동 요약 꺼짐 상태)일 때 `(제목 없음)` 옆에 눈에 띄는 **`제목 입력`** 빠른 CTA를 노출해 1클릭으로 입력·Enter 저장되게 한다.
    - 기록 목록 카드에서 `summary`가 비어 있으면 첫 전사 문장 발췌(최대 2줄)를 보조 텍스트로 표시해 검색·구분성을 높인다.
  - **Android (`apps/android/.../ui/{ConversationScreen,HistoryScreen}.kt`)**:
    - `ConversationScreen`: `title.isBlank()` 또는 `llm == Backend.DISABLED`일 때 제목/요약 영역에 `제목 입력` 빠른 액션(탭 시 `EditDialog` 오픈, 제목 입력란 포커스)을 추가한다.
    - `HistoryScreen`: `summary.isBlank()`일 때 첫 전사 발췌(코어 `ConversationSummary`에 선택 필드 `preview: String` 추가 또는 안전한 조회)를 2줄까지 표시한다.
  - **코어 검증**: `edit_conversation` 후 FTS 검색(`conversations(query, ...)`)이 새 제목·요약으로 즉시 매칭되는지 단위 테스트 추가 및 필요 시 보완.
- **완료 조건**: `PFAC-2` 충족, 한/영 문자열·i18n 테스트 통과.
- **검증 근거**: 코어 `ConversationSummary.preview` 선행 병합(`80ddc1d`). macOS(`611a3b9`): `render_history` 인라인 제목·요약 편집(`engine.edit_conversation`, `Cmd+E`·`편집` 메뉴·Enter 저장/Esc 취소·IME 조합 중 제출 방지), 빈 제목 `(제목 없음)` 옆 `제목 입력` 빠른 CTA(원클릭 포커스) + `자동 요약 꺼짐` 배지, 빈 요약 시 `conv.preview`(최대 2줄) 발췌 표시 및 단위 테스트(`cargo fmt --check -p weft-macos`·`cargo test -p weft-macos` 41 passed·`cargo clippy -p weft-macos --all-targets -- -D warnings` 0경고). Android(`e0d5cba`): `ConversationScreen`의 `title.isBlank()` 또는 `llm == Backend.DISABLED` 빠른 `제목 입력` CTA(`FocusRequester` 자동 포커스)·요약 미사용 안내, `HistoryScreen`·`HistoryCalendar` 요약 공란 시 `ConversationSummary.preview`(최대 2줄) 표시, 한/영 `strings.xml` 동시 갱신(`cargo build --locked -p weft-ffi --lib`·`:app:testDebugUnitTest` 133건 통과, 0 실패, 2 건너뜀).
- **남은 쟁점**: 실앱/실기기 스크린샷 시각 점검은 `PF-12`–`PF-14` 재귀 검수에서 수행한다.

#### PF-04 — macOS 설정 계층 분리 (`처리 구성` / `클라우드 모델` / `자체 서버`) 및 서버 편집·클라우드 UX
- **선행**: `PF-02`
- **상태**: `완료`
- **범위**:
  - `apps/macos/src/main.rs` `SettingsTab` 및 `처리 · AI` 그룹 재편:
    - `처리 구성` (`SettingsTab::Processing`): 외부 전송 정책, STT/LLM 1순위, 대화 자동 요약 토글, 전사 언어, 오디오 보관 정책만 배치(+ 미설정 백엔드는 `온디바이스 모델`/`클라우드 모델`/`자체 서버`로 이동하는 바로가기 버튼). 단계별 Fallback 순서 편집 및 `tinyasr_threads`는 `PF-08` 범위로 유지.
    - `온디바이스 모델` (`SettingsTab::Models`): 기존 유지(전사 언어 고정은 `처리 구성` 단일 원천으로 이동·바로가기 제공).
    - **`클라우드 모델` (`SettingsTab::CloudModels`, 신규)**:
      - 클라우드 전사(Gemini/Deepgram)·클라우드 요약(OpenAI/Gemini/Anthropic/Custom) 제공자별 카드/탭 구성.
      - 제공자별 API 키 **저장 상태 배지(`설정됨`/`미설정`) + 개별 입력·저장 + 삭제 확인** (단일 입력창 혼동 완전 제거).
      - **`Custom` 선택 시에만** 엔드포인트 URL·프리셋(`OpenCode Go`, `OpenRouter`, `Ollama`)·**커스텀 HTTP 헤더 편집기**(`이름`/`값` 추가·삭제 + `{{session_id}}` 안내) 노출.
      - 전 제공자 **`모델 불러오기`(`/models` 조회 → 목록 선택 + 수동 입력 폴백)** 및 **`연결 테스트`**(`engine.test_llm()`, 비동기 백그라운드 스레드 실행으로 UI 비블로킹).
    - **`자체 서버` (`SettingsTab::Servers`, 신규)**:
      - 등록된 모든 서버 프로파일에 **편집 모드**(표시 이름, URL, 활성/비활성 스위치, Keychain 토큰 상태 배지·교체·삭제, 우선순위 ↑/↓ 이동, 개별 연결 시험, 삭제 확인) 제공.
- **완료 조건**: `PFAC-3`·`PFAC-4`·`PFAC-5`·`PFAC-7` macOS 충족, `weft-macos` `clippy -D warnings` 0경고·테스트 통과.
- **검증 근거**: `cargo fmt --check -p weft-macos` 통과, `cargo test -p weft-macos`(40 passed, 0 failed — `no_untranslated_korean_literals_in_macos_ui_sources`·`latte_and_mocha_semantic_pairs_meet_wcag_aa` 및 신규 PF-04 단위 테스트 4건 포함), `cargo clippy -p weft-macos --all-targets -- -D warnings` 0경고 통과.
- **남은 쟁점**: `처리 구성` 내 단계별 Fallback 순서 편집과 `온디바이스 모델` 내 `tinyasr_threads` 설정은 `PF-08`에서 구현한다. `engine.test_llm()`은 `처리 구성`의 활성 LLM 경로를 호출하므로, `클라우드 모델` 탭에서 비클라우드 경로 선택 시 안내와 `처리 구성` 바로가기를 표시한다. 실앱 스크린샷 검수는 `PF-12`–`PF-14`에서 수행한다.

#### PF-05 — Android 설정 계층 분리 (`처리 구성` / `클라우드 모델` / `자체 서버`) 및 클라우드 UX
- **선행**: `PF-02`
- **상태**: `완료`
- **범위**:
  - `Routes.CLOUD_MODELS`, `Routes.SERVERS` 추가 및 `SettingsScreen.kt` `처리 · AI` 그룹을 `처리 구성` / `온디바이스 모델` / `클라우드 모델` / `자체 서버` / `대기열` / `화자 이름 사전` 순으로 macOS와 정합(`화자 이름 사전`은 `PF-09`에서 추가).
  - `ProcessingScreen.kt`: 전송 정책·프리셋·STT/LLM 1순위·Fallback·전사 언어·오디오 보관·용어/치환 진입 등 시나리오만 유지하고, 클라우드/서버 설정 블록은 각 전용 화면으로 이동(미설정 `gaps` 카드에서 해당 화면으로 직행).
  - `CloudModelsScreen.kt`(신규): 제공자별 API 키(`SecretField`), 제공자별 선택 모델 보존, 전 제공자 `ModelPicker`(`listCloudLlmModels`), `Custom` 선택 시에만 프리셋(`OpenCode Go`, `OpenRouter`, `Ollama`)·URL·**커스텀 HTTP 헤더 편집기** 노출, `ConnectionTest`.
  - `ServersScreen.kt`(신규): 기존 `ServerSection`/`ServerProfileEditor`/`AddServerDialog`를 독립 화면으로 승격·정리.
  - 한/영 `strings.xml` 동시 갱신 및 `ScreenLogicTest` 추가.
- **완료 조건**: `PFAC-3`·`PFAC-4`·`PFAC-5`·`PFAC-7` Android 충족, `./build.sh test --target app --platform android` 0경고·통과.
- **검증 근거**: `cargo build --locked -p weft-ffi --lib`(17.28s) 통과, `apps/android/gradlew -p apps/android --console=plain :app:generateBindings --rerun-tasks :app:testDebugUnitTest :app:lintDebug` 및 수정 후 `:app:testDebugUnitTest :app:lintDebug` 통과(총 132건 실행, 0 실패, 0 오류, 2 건너뜀 `NativeInferenceTest`; `ScreenLogicTest` 44건 및 `ThemeTest` 2건 포함). `lintDebug` 오류 0건(신규 Kotlin·drawable 경고 0건, 기존 규칙과 동일한 `servers_summary_count` `PluralsCandidate` 정보 경고 1건). `scripts/lucide_icon.py cloud server`로 `ic_cloud.xml`·`ic_server.xml` 추가.
- **남은 쟁점**: (1) `화자 이름 사전` 메뉴는 `PF-09` 구현 시 추가한다(죽은 메뉴 방지). (2) 코어 `test_llm()`이 현재 `settings.llm`(1순위) 백엔드를 사용하므로 `CloudModelsScreen` 연결 테스트는 `settings.llm == Backend.CLOUD`이고 전송 정책상 허용될 때만 활성화하며 그 외에는 안내와 `처리 구성 열기`를 표시한다(추후 `test_cloud_llm(provider)` 확장 검토). (3) `./build.sh test` 전체 및 에뮬레이터/실기기 스크린샷 점검은 메인 병합 및 `PF-12`–`PF-15`에서 수행한다.

#### PF-06 — 자체 서버 (`crates/server`) TUI·Web 관리 화면 Custom 조건부 노출 및 OpenCode Go 헤더 정합
- **선행**: `PF-02`
- **상태**: `완료`
- **범위**:
  - `crates/server/web/{admin.html,admin.js}` 및 `crates/server/src/{admin.rs,tui.rs}`:
    - `경로` 화면에서 LLM 1순위 또는 Fallback에 `custom`이 포함된 경우에만 Custom URL·모델·추가 헤더(`OpenCode Go` 프리셋 및 `{{session_id}}` 지원) 설정 영역을 노출한다.
    - TUI·Web 양쪽에서 `custom_llm_headers` 조회·편집을 동등 지원한다(비밀 키 경계 규칙 유지: API 키 입력/삭제는 TUI 전용, 웹은 `설정됨`/`미설정`만).
  - `crates/server/tests/`에 OpenCode Go 헤더 전달 및 조건부 설정 통합 테스트 추가.
- **완료 조건**: `PFAC-5`·`PFAC-6` 서버 충족, `cargo test -p weft-server` 통과.
- **검증 근거**: `cargo fmt --check -p weft-server` 통과, `node --check crates/server/web/admin.js` 통과, `admin_preview.snapshot("ready")` 통과, `cargo test -p weft-server`(51+2+3+8+2+23 = 89 passed, 0 failed) 통과, `cargo clippy -p weft-server --all-targets -- -D warnings` 0경고 통과.
- **남은 쟁점**: 실제 브라우저(360/800/1280px, 라이트·다크·200% 확대) 시각 렌더링 확인은 `PF-12`–`PF-14` 재귀 검수에서 `admin_preview.py`로 점검한다.

#### PF-07 — Android Galaxy Fold·태블릿·가로/세로 폼팩터 대응 및 2패인 적응형 UI
- **선행**: `PF-05`
- **상태**: `완료`
- **범위**:
  - **연속성(펼침/접힘 앱 닫힘 방지)**:
    - `AndroidManifest.xml`: `MainActivity`에 `android:resizeableActivity="true"` 및 `android:configChanges="orientation|screenSize|screenLayout|smallestScreenSize|keyboard|keyboardHidden|navigation"` 선언(`locale`/`uiMode` 제외 — `PFA-4`).
    - `MainActivity.kt` 및 주요 화면에서 구성 변경 시 녹음 세션·선택 대화·검색어·열린 다이얼로그·스크롤 위치가 유지되는지 점검·보강.
  - **창 크기·폴더블 상태 감지**:
    - `apps/android/app/build.gradle.kts`에 `androidx.window:window:<고정 안정 버전>` 추가(`docs/08` §3 규칙대로 범위 금지).
    - `Common.kt`에 `WindowAdaptiveInfo`(`WidthClass`: `Compact <600dp` / `Medium 600–839dp` / `Expanded ≥840dp`, `HeightClass`: `Compact <480dp` / `Medium 480–899dp` / `Expanded ≥900dp`, `isLandscape`, `hingeBounds`/`isBookPosture`/`isTabletopPosture`) 통합 헬퍼 구현(`LocalConfiguration`과 `LocalWindowInfo` 혼용 제거).
  - **적응형 레이아웃**:
    - **내비게이션**: `Compact` 하단 `ShortNavigationBar`, `Medium` 축소 `WideNavigationRail`, `Expanded` 확장형 `WideNavigationRail`.
    - **`History` 2패인 (`Medium` 펼친 Fold / `Expanded` 태블릿)**: 좌측 목록(또는 캘린더) + 우측 선택 대화 상세(`ConversationScreen` 임베드, 힌지 경계 시 좌/우 패인을 힌지 양측으로 정렬). `Compact`로 접으면 선택 중이던 대화가 상세 화면으로 자연스럽게 이어진다.
    - **`Settings` 마스터–디테일 2패인 (`Medium`/`Expanded`)**: 좌측 4그룹 설정 목록 + 우측 선택 하위 설정(`처리 구성`, `온디바이스 모델`, `클라우드 모델`, `자체 서버` 등) 표시(macOS `System Settings` 구조와 동등).
    - **`Live` 적응형 2열 (가로보기·펼친 Fold·태블릿)**: 좌측 녹음 상태·입력 소스·제어 패널 / 우측 실시간 전사문 스트림.
    - 세로/가로(`HeightClass.Compact` 눕힌 폰 포함) 여백·최대 폭·스크롤 회귀 점검 및 단위/계측 테스트 추가.
- **완료 조건**: `PFAC-8` 충족, Foldable/Tablet/Phone 가로·세로 확인 + `./build.sh test --target app --platform android` 통과.
- **검증 근거**: `AndroidManifest.xml` `MainActivity` `resizeableActivity="true"`·`configChanges`(로케일/방향/`uiMode` 제외), `androidx.window:window:1.5.1` 추가, `Common.kt` `WindowAdaptiveInfo`(3단계 너비/높이·`isLandscape`·`FoldingFeature` 힌지/북/테이블탑 자세·`AdaptiveTwoPane` 단일 `SnackbarHost`·레일 오프셋/RTL 힌지 분할), `LibreOmiApp` 3단계 내비게이션(`ShortNavigationBar`/축소·확장 `WideNavigationRail`) 및 접힘/펼침 선택 연속성, `History` 2패인(`ConversationScreen` 임베드·`conversation:$id` 키 분리), `Settings` 마스터–디테일 2패인, `Live` 적응형 2열(`LocalConfiguration` 제거·`HeightClass.COMPACT` 여백/제어 대응), `AdaptiveLayoutTest` 추가. `cargo build --locked -p weft-ffi --lib`, `apps/android/gradlew -p apps/android --console=plain :app:generateBindings --rerun-tasks :app:testDebugUnitTest :app:lintDebug :app:assembleDebug`(138건 통과, 0 실패, 2 건너뜀, lint 오류 0) 통과.
- **남은 쟁점**: 실기기 `SM-F966N` 펼침/접힘·힌지 실확인 및 `./build.sh test` 전체 검증은 `PF-12`–`PF-15`에서 수행.

#### PF-08 — 플랫폼 기능 동등화 (macOS 잔여 갭 해소)
- **선행**: `PF-04`
- **상태**: `완료`
- **범위**:
  - `History` 상세: `다시 요약`(`reprocess_conversation`), 개별 전사 조각 직접 수정(`edit_segment`)·원문/교정 토글·교정 제안 수락/되돌리기·조각→메모리 추가, 좌측 목록 다중 선택 및 일괄 삭제.
  - `오디오 · 기기` (`SettingsTab::Audio`): Omi 물리 버튼(1회/2회 누르기 `button_single_tap`/`button_double_tap`) 매핑 설정, Omi 마이크 게인·LED 밝기 제어, Omi SD 카드 밀린 녹음 동기화 UI 연결(`docs/05-omi-ble-protocol.md` 상수 준수).
  - `Settings` `처리 구성`/`온디바이스 모델`: `stt_fallbacks`/`llm_fallbacks` 순서 편집 및 `tinyasr_threads` 선택.
- **완료 조건**: `PFAC-9` macOS 항목 충족, `weft-macos` clippy 0경고·테스트 통과.
- **검증 근거**: `History`(`reprocess` 확인 실행, 조각 편집/가리기/원문·교정 토글/원문 복원/메모리 추가, 교정 제안 수락·무시·직전 수락 되돌리기, 좌측 목록 다중 선택·전체 선택·일괄 삭제 확인), `SettingsTab::Audio`(Omi `button_single_tap`/`button_double_tap` 매핑+기본값 복원, `ble.rs` `weft_core::protocol::*` 기반 `TIME_SYNC`·`AUDIO_CODEC`·`LED_DIM` 0–100%·`MIC_GAIN` 0–8·`BUTTON_TRIGGER`·`STORAGE_CONTROL`/`STORAGE_DATA` 읽기/쓰기/알림 및 `state.rs` `SdBridgeEvent` 연동, 미연결 비활성 안내), `SettingsTab::Processing`(`stt_fallbacks`/`llm_fallbacks` 추가·삭제·↑/↓ 이동 및 클라우드 포함 경고), `SettingsTab::Models`(`tinyasr_threads` 0·1·2·4·6·8 선택), `prefs`·`ble` 순수 로직 단위 테스트 추가. `cargo fmt --check -p weft-macos`, `cargo test -p weft-macos`(43 passed, 0 failed — `no_untranslated_korean_literals_in_macos_ui_sources`·`latte_and_mocha_semantic_pairs_meet_wcag_aa` 포함), `cargo clippy -p weft-macos --all-targets -- -D warnings` 0경고 통과.
- **남은 쟁점**: macOS Omi BLE 실기기 연결 상태에서 물리 버튼 알림, 마이크 게인(`0–8` CV1 펌웨어 범위 vs `docs/05` 원시 바이트 `0–100`), LED 밝기, 시간 동기화 및 SD 카드 동기화 동작 실확인 필요. 실앱 스크린샷 검수는 `PF-12`–`PF-14`에서 수행한다.

#### PF-09 — 플랫폼 기능 동등화 (Android 잔여 갭 해소)
- **선행**: `PF-07`
- **상태**: `완료`
- **범위**:
  - **외부 오디오 파일 가져오기 (SAF)**: `LiveScreen` 및 `HistoryScreen`에서 SAF(`ActivityResultContracts.OpenDocument`)로 `audio/*`(`wav`/`m4a`/`mp3`/`aac`/`flac`/`ogg`/`opus`) 선택 → `AudioImport.kt`에서 `MediaExtractor`+`MediaCodec`으로 16 kHz 모노 PCM16 WAV 변환 → 코어 파일 전사·보관 파이프라인 등록(기존 `docs/11` "의도된 차이" 제거 완료).
  - **대화 중간 분할 & 화자 병합**: `ConversationScreen` 더보기/화자 메뉴에 `대화 분할`(`splitConversation`)과 `화자 병합`(`mergeSpeakers` 확인 다이얼로그) 추가.
  - **전역 `화자 이름 사전` (`SpeakersScreen.kt`)**: `설정 > 처리 · AI`에 추가해 전역 화자 이름 등록·변경·삭제를 macOS와 동등 제공.
  - **`로컬 캘린더` 전용 설정 (`CalendarSettingsScreen.kt`)**: `설정 > 오디오 · 기기`에 추가해 권한 상태, 표시 캘린더 체크, **`요약 시 로컬 캘린더 일정 제목 참고`(`use_calendar_context_for_summary`)** 토글을 macOS와 동등 제공.
- **완료 조건**: `PFAC-9` Android 항목 충족, 한/영 문자열·단위 테스트·dev APK 빌드 통과.
- **검증 근거**: 코어 `Engine::import_audio_wav`(`.rec` 스트리밍 등록·`TRANSCRIBE` 큐잉, 진행 세션 무충돌·헤더 검증) 및 UniFFI 래퍼(`import_audio_wav`/`split_conversation`/`merge_conversations`/`speaker_profiles`/`save_speaker_profile`/`delete_speaker_profile`/`delete_all_speaker_profiles`/`SpeakerProfile`), `AudioImport.kt`(`MediaExtractor`+`MediaCodec` 스트리밍 16 kHz 모노 PCM16 WAV 변환·임시 파일 정리·비디오/손상/지원 불가 오류), `LiveScreen`/`HistoryScreen` SAF 진입점, `ConversationScreen` 분할 경계 선택 다이얼로그 및 화자 병합 확인 다이얼로그, `SpeakersScreen`·`CalendarSettingsScreen` 및 `Settings` 2패인 임베드 연결, `AudioImportTest`·`ScreenLogicTest` 추가. `cargo fmt --check -p weft-core -p weft-ffi`, `cargo clippy --locked --all-targets -p weft-core -p weft-ffi -- -D warnings`, `cargo test --locked -p weft-core --lib import_audio_wav`, `cargo test --locked -p weft-ffi`(5 passed), `cargo check --locked -p weft-macos`, `cargo build --locked -p weft-ffi --lib`, `:app:generateBindings --rerun-tasks :app:testDebugUnitTest :app:lintDebug :app:assembleDebug`(145건 통과, 0 실패, 2 건너뜀, lint 오류 0) 통과.
- **남은 쟁점**: 실기기 SAF 다양한 컨테이너(`m4a`/`flac`/`ogg`/`opus`), 분할/화자 병합 후 목록·상세 UI 및 로컬 캘린더 권한 실확인 필요.

#### PF-10 — 데스크탑·Android 위젯 입력 소스 선택·녹음 시작 및 동등화
- **선행**: `PF-08`, `PF-09`
- **상태**: `완료`
- **범위**:
  - **macOS 메뉴 막대 (`apps/macos/src/platform/menubar.rs`·`main.rs`)**:
    - 팝업 `NSMenu`에 **`입력 소스` 서브메뉴**(`마이크` / `시스템 소리` / `마이크+시스템` / `Omi BLE`, 현재 선택 체크 표시) 및 **`선택한 소스로 녹음 시작`** 흐름 추가.
    - `MenuCommand::SetInputSource(CaptureMode)` 및 `MenuCommand::StartRecordingWithSource(CaptureMode)` 추가.
    - `parse_weft_url`에 `weft://action/set-source/<mic|system|mic_and_system|omi_ble>` 및 `weft://action/start-recording?source=<...>` 지원.
  - **macOS WidgetKit (`apps/macos/widget/WeftWidget.swift`)**:
    - `MediumWidgetView`에 입력 소스 빠른 전환/시작 링크 칩(`마이크`, `시스템`, `혼합`, `Omi`)을 배치해 위젯에서 직접 소스를 바꿔 녹음을 시작할 수 있게 한다(`SmallWidgetView`는 현재 선택 소스 표시 + 설정/앱에서 기본 소스 변경).
  - **Android 홈 화면 위젯 (`widget/StatusWidget.kt`, `WidgetState.kt`, `session/RecordingSwitch.kt`, `session/Recorder.kt`, `res/layout/widget_*.xml`)**:
    - `Settings.widget_input_source` (`"omi"` / `"phone_mic"`, 기본 `"omi"`, 저장된 Omi 없으면 `"phone_mic"` 선택 가능) 지원.
    - `RecordingSwitch`가 지정된 소스(`Omi` 또는 `휴대폰 마이크`)로 녹음을 시작/종료하고, `SOURCE_TOGGLE` 액션으로 넓은 위젯(`WIDE_DP = 180`, 예: 4×1 이상)에서 **입력 소스 배지 탭으로 `Omi` ↔ `휴대폰 마이크` 즉시 전환**할 수 있게 한다(마이크 권한 미허용 시 앱 열어 권한 요청).
    - macOS·Android 설정(`일반` / `오디오 · 기기`)에도 **`위젯 기본 입력 소스`** 항목을 동일하게 제공.
- **완료 조건**: `PFAC-10` 충족, 전사·제목·요약 비노출 불변식 테스트 및 `WidgetStateTest`/`menubar` 단위 테스트 통과.
- **검증 근거**: macOS(`561d79e`): `menubar.rs` `NSMenu` `입력 소스` 서브메뉴(체크 표시 + 소스별 즉시 녹음 시작)·`MenuCommand::SetInputSource`/`StartRecordingWithSource`·`parse_weft_url`(대소문자·끝 슬래시·빈 쿼리·잘못된 소스·중복/추가 파라미터·제어 문자·프래그먼트 방어), `prefs.rs` 소스 정규화, `widget_bridge.rs` 금지 필드 비노출 테스트, `WeftWidget.swift`(`SmallWidgetView` 소스 상시 표시 + `MediumWidgetView` 4개 소스 칩 링크, 한/영 라벨), `main.rs` `일반` 탭 `위젯 기본 입력 소스` 영속화(`Settings.widget_input_source`)·메뉴 막대/스냅샷 동기화(`cargo fmt --check -p weft-macos`, `cargo test -p weft-macos` 45 passed, `cargo clippy -p weft-macos --all-targets -- -D warnings` 0경고, `xcrun swiftc`·`codesign --verify --deep --strict` 통과). Android(`ff52573`): `WidgetState.kt`(`parseWidgetInputSource`/`nextWidgetInputSource`/`canToggleWidgetSource`/`canStartWidgetSource`), `SessionController.switch(on, source)`·`Recorder.turnOn(source)`, `RecordingSwitch` `SOURCE_TOGGLE`·소스별 `requestCode`, `widget_status.xml` 입력 소스 배지(`widget_source_chip.xml`, `WIDE_DP = 180`·녹음/대기 중 잠금), `SettingsScreen` `오디오 · 기기` `위젯 기본 입력 소스`, `WidgetStateTest`(`:app:testDebugUnitTest :app:compileDebugAndroidTestKotlin :app:lintDebug :app:assembleDebug` 148건 통과, 0 실패, 2 건너뜀).
- **남은 쟁점**: worktree `mise.toml` 미신뢰로 `./build.sh build --platform macos --mode release` 전체 번들 검증은 `PF-15`에서 수행한다. `DQ-6` 제약으로 로컬 Ad-hoc 빌드의 알림 센터·바탕화면 위젯 갤러리 노출에는 `Apple Development`/`Developer ID` 서명 팀이 필요하므로 메뉴 막대 위젯을 기본 경로로 병행한다. Android 실기기 홈 화면 위젯(4×1·좁은 폭·글자 200%·라이트/다크·한/영) 및 백그라운드 마이크 FGS 거절 시 안내 동작 실확인은 `PF-12`–`PF-15`에서 수행한다.

#### PF-11 — 문서·가이드·스펙·매뉴얼 최종 정합성 대조
- **선행**: `PF-01`–`PF-10`
- **상태**: `완료`
- **범위**: `docs/11-ui-guide.md`, `docs/14-server-ui-guide.md`, `docs/18-desktop-ui-guide.md`, `docs/specs/{processing-backends,widget,storage,meeting-session,macos-audio-ble}.md`, `docs/manual/{build,macos,server}.md`, `README.md`(≤150줄 유지), `SUMMARY.ko.md`가 실제 구현 결과와 일치하는지 최종 점검·보정한다.
- **완료 조건**: 문서·코드 불일치 0건, 내부 링크 깨짐 0건, `README.md` 150줄 이하 유지.
- **검증 근거**: `PF-01`–`PF-10` 병합본(`590f7a0`) 코드와 전 대상 문서 대조·보정 완료(`docs/21` `PF-03`/`PF-10` 중복 정리·`PF-01` 로그 태그 `LibreOmi` 교정·`PF-02` 상수 기록, `docs/11`/`14`/`18`, 스펙 5종, 매뉴얼 3종, `SUMMARY.ko.md`). 상대 마크다운 링크 검사 스크립트, `wc -l README.md`, `trail check` 결과는 본 브랜치 §9.3 및 커밋 검증 로그 기준.
- **남은 쟁점**: 없음.

---

### Phase 1–3 — 재귀적 검수·개선 루프 (최소 3사이클)

[`docs/20-ux-parity-models-timestamp-plan.md`](20-ux-parity-models-timestamp-plan.md) §4 프로토콜을 승계한다. 매 사이클마다 구현 문맥과 분리된 새 `research` 읽기 전용 독립 검수 에이전트에 증거 묶음(`/tmp/weft-pf-audit-c<N>/`, 검수 후 삭제)을 투입해 **Top 3 가장 어색하거나 고쳐야 할 점**(+ 명백히 가치 있는 3개 초과 항목 허용, 사소한 즉시 수정 미산입)을 도출·가이드 선교정·구현·검증·`--no-ff` 병합한다. 3회차에서도 치명 결함(크래시·데이터/오디오 유실·Fold 닫힘·대비 실패·비밀 유출·영속화 회귀)이 남으면 `Cycle 4`를 추가한다.

- **매 사이클 증거 묶음**:
  1. macOS 실앱 스크린샷(합성 DB, Dark Mocha + Light Latte + English): `History`(제목·요약 수동 편집·빈 제목 CTA·다시 요약·조각 편집), `Settings > 처리 구성` / `클라우드 모델`(Custom 조건부·OpenCode Go 프리셋·헤더·모델 목록·연결 테스트) / `자체 서버`(편집 모드) / `오디오 · 기기`(Omi 설정), 메뉴 막대 입력 소스 서브메뉴.
  2. Android 에뮬레이터/실기기 캡처(Phone 세로/가로 + Foldable 펼침/접힘 + Tablet 2패인, Dark/Light, 한/영): `History` 2패인, `Settings` 2패인(`처리 구성`/`클라우드 모델`/`자체 서버`), `Live` 2열·SAF 가져오기, `ConversationScreen` 오디오 재생·제목 편집, 홈 화면 위젯 소스 전환.
  3. 서버 Web(`360`/`800`/`1280px`)·TUI(`80×24`) `경로` Custom 조건부·헤더 확인.
  4. 테스트 출력·`git diff --stat`.

#### PF-12 — Cycle 1: 독립 검수 → Top 3(+추가/사소) → 구현·검증·병합
- **선행**: `PF-11`
- **상태**: `완료`
- **완료 조건**: 증거 수집 → 독립 검수 → §9.2 기록 → 가이드 선교정 → 구현·검증 → `--no-ff` 병합, 임시 파일 삭제.
- **검증 근거**: `daeeca9` 기준 독립 검수(`research`) → 치명 1건(`custom_llm_headers` 평문 재노출)·높음 2건(Android 2패인 `기록` 제목 `...` 소실·`대화` 중복·가로 과밀, 위젯 `PHONE_MIC` 백그라운드 무음 실패)·추가 3건(`test_cloud_llm`, `AudioImport` 파일 누수, macOS Omi 오류 문구) 도출 → 가이드 선교정(`docs/11`·`14`·`18`·`05`·`docs/manual/server.md`·`widget/README.md`) → 코어/FFI(`8f9e04c`), macOS(`7df4538`), Server(`75d2b5f`), Android(`437a950`) `--no-ff` 병합 및 임시 증거 삭제 완료.
- **남은 쟁점**: 없음.

#### PF-13 — Cycle 2: Cycle 1 산출물 재투입 검수 → Top 3(+추가/사소) → 구현·검증·병합
- **선행**: `PF-12`
- **상태**: `완료`
- **완료 조건**: Cycle 1 병합본 재투입 → 독립 검수 → §9.2 기록 → 가이드 선교정 → 구현·검증 → `--no-ff` 병합, 임시 파일 삭제.
- **검증 근거**: `437a950` 기준 재검수(`research`) → **치명 결함 0건** 확인, Top 3(macOS `can_test_cloud_llm` `PrivateOnly`/미설정 가드·`처리 구성` 안내, Android 위젯 `PHONE_MIC` 히스토리/잠금화면 방어, Android 메타 `·`·잔여 `Mac`·원시 헤더명·`자체 서버` 중복 제목) 및 추가 2건(Server Web `OpenCode Go` 빈 행 정리·360px 대칭 배치, macOS 고정 라벨·`96px` 버튼 정렬) → Server(`b4b1962`), Android(`8514615`), macOS(`6083a71`) `--no-ff` 병합 및 임시 증거 삭제 완료.
- **남은 쟁점**: 없음.

#### PF-14 — Cycle 3: Cycle 2 산출물 재투입 검수 → 치명 결함 0건 확인 → 구현·검증·병합
- **선행**: `PF-13`
- **상태**: `완료`
- **완료 조건**: Cycle 2 병합본 재투입 → 치명 결함 0건 판정(잔존 시 `Cycle 4` 추가) → §9.2·§9.3 갱신 → `--no-ff` 병합, 임시 파일 삭제.
- **검증 근거**: `6083a71` 기준 재검수(`research`) → **치명 결함 0건, `Cycle 3 통과 (PF-15 진행 가능)`** 판정. 마무리 패치(`Audio · Devices` 하단 `'처리 구성'` 탭명 교정, `cloud_llm_test_ready` `Custom` 모델명 공란 차단, `Process Tap`→`시스템 소리 캡처` 문구·`admin.html` `커스텀` 표기 통일) 반영 및 누락 화면 2종(macOS `Self-Hosted Servers`, Android 폰 가로 `Settings`) 재캡처 확인 후 임시 증거 삭제.
- **남은 쟁점**: 없음.

#### PF-15 — 최종 전체 검증·앱 설치·서버 재배포 및 소유자 확인 체크리스트
- **선행**: `PF-14`
- **상태**: `완료`
- **범위**: §7 전체 검증 실행(`cargo fmt`, `./build.sh test`, macOS test/release+`codesign`, Android dev APK, iOS 빌드, `./scripts/build_test.sh`), 이 머신 `/Applications/Weft.app` 릴리스 설치·실행 확인, 연결 Android 기기(Galaxy Fold `SM-F966N` 포함) `adb install -r --user 0` 설치, `crates/server` 변경에 따른 로컬(`org.weft.server`)·`darkshire`(`weft-server.service`) 재배포(`PFD-10`), 소유자 실기기 확인 체크리스트 작성(`origin/main` `push`는 별도 요청 시에만 수행).
- **완료 조건**: `PFAC-11` 충족, `git status` 클린, 모든 브랜치 `main` `--no-ff` 병합 완료.
- **검증 근거**: `e1afbbed` 기준 전체 통과 — `cargo fmt --check`(4크레이트), `./build.sh test`, `./build.sh test --target app --platform macos`(51 passed), `./scripts/build_test.sh`(45건), macOS 릴리스 번들(`WeftWidget.appex` 포함, `codesign --verify --deep --strict`), Android dev APK, iOS 빌드(`apps/ios/build/Debug-iphoneos/Weft.app`), `weft-server` 릴리스 빌드. 설치·재배포 완료: `/Applications/Weft.app`(서명 확인·실행 PID `54300`), 로컬 `org.weft.server`(`0.1.0 (e1afbbed)` PID `54237`), `darkshire` `weft-server.service`(`active (running)` PID `695992`), Android 3대(`TB322FC`, `2412DPC0AG`, Galaxy Fold `SM_F966N`). Cycle 3 누락 화면 2종(`phone-settings-land.png`, `macos-servers-real.png`) 재캡처 확인 후 임시 디렉터리 삭제 완료.
- **남은 쟁점**: `origin/main` `push`는 소유자 별도 요청 시까지 보류. 실기기 소유자 확인: (1) `SM_F966N` Fold 펼침/접힘 연속성·힌지, (2) `SM_F966N` 새 녹음(폰 마이크/Omi BLE) 및 SD 카드 11초 주기 `32768` 스파이크·`-55~-58 dBFS` 저음량(`MIC_GAIN`·프레임 경계) 확인, (3) macOS Omi BLE 물리 버튼/`LED_DIM`/`MIC_GAIN`/SD 동기화, (4) Android 홈 위젯 `SOURCE_TOGGLE`·`PHONE_MIC` 포그라운드 시작·SAF 외부 오디오 가져오기.

---

## 9. 인계 방법 및 진행 기록

### 9.1 세션 인계 규칙

1. 실행 세션 시작 시 §3(확정·가정·제약), §4(기능 제공표), §8(작업 상태)을 먼저 읽는다. `PFD-1`–`PFD-10`은 확정 완료됐으므로 추가 확인 없이 바로 구현을 시작한다(단, `PF-01` 실기기 진단 중 파괴적 조치나 범위 변경이 필요하면 즉시 보고).
2. 작업을 시작(`진행`), 차단(`차단`), 완료(`완료`)할 때마다 같은 브랜치에서 §8의 상태·검증 근거·남은 쟁점과 §9.3 진행 기록을 갱신한다.
3. 문맥 압축 전·마일스톤마다 핵심 결정·변경 경로·다음 단계를 §9.2와 §9.3에 남겨 문서만으로 다음 세션이 즉시 이어받을 수 있게 한다.
4. 구현 중 코드·테스트에서 새 사실(특히 `PF-01` 실기기 오디오 진단 결과)을 발견하면 본 문서와 관련 스펙을 같은 브랜치에서 함께 갱신한다.

### 9.2 사이클별 독립 검수 기록

| 사이클 | 검수 입력본 | 선정 Top 3 (+추가 항목) | 사소한 즉시 수정 (미산입) | 반영 브랜치 / 검증 결과 |
|--------|-------------|-------------------------|---------------------------|-------------------------|
| Cycle 1 (`PF-12`) | `daeeca9` (태블릿·폰·macOS·Server Web 스크린샷 + 코드 교차 검수) | Top 3: (1) [치명] `custom_llm_headers` 저장 값 평문 재노출, (2) [높음] Android `Medium` 2패인 `기록` 제목 `...` 소실·`대화` 중복 헤더·`HeightClass.Compact` 가로 과밀, (3) [높음] Android 위젯 `휴대폰 마이크` 백그라운드 시작 무음 실패. 추가 3건: `test_cloud_llm(provider)` 부재 및 macOS 무가드 클릭, `AudioImport.kt` 취소 시 임시 `.wav` 누수, macOS Omi `MIC_GAIN` 범위·원시 `{err:?}`/개발 문구 | `docs/manual/server.md` 구 `libreomi-server`, `apps/macos/widget/README.md`, `docs/14` 줄71/75, `docs/05` CV1 `0–8`, `DemoActivity` `configChanges`, Android `strings.xml` `Mac`→`자체 서버`, 메타 줄바꿈, `ic_pencil`, macOS 헤더 입력 마스킹 | `8f9e04c`, `7df4538`, `75d2b5f`, `437a950` (`--no-ff` 병합·검증 통과) |
| Cycle 2 (`PF-13`) | `437a950` (Android·macOS·Server Web 재캡처 + 코드 검수) | **치명 0건**. Top 3: (1) macOS `can_test_cloud_llm` `PrivateOnly`/미설정 가드·`저장 · 보안`→`처리 구성` 안내, (2) Android 위젯 `PHONE_MIC` 히스토리/잠금화면 방어·중복 `nav.open`, (3) Android 메타 `·`·잔여 `Mac`·원시 헤더명·`자체 서버` 중복 제목. 추가: Server Web `OpenCode Go` 빈 행·360px 대칭 폭, macOS 고정 라벨·`96px` 버튼 정렬 | macOS 문구(`Process Tap`, `speech language`), `state.rs`/`audio_capture.rs` raw `{:?}`, `AudioImport.kt` `ensureActive()`, `ServersScreen` `2순위`·`warn` | `b4b1962`, `8514615`, `6083a71` (`--no-ff` 병합·검증 통과) |
| Cycle 3 (`PF-14`) | `6083a71` (Android·macOS·Server Web 재캡처 + 코드 검수) | **치명 0건, 통과 (`PF-15` 진행 가능)**. 마무리 반영: (1) 누락 화면 2종(macOS `Self-Hosted Servers`, Android 폰 가로 `Settings`) 재캡처 확인, (2) macOS `Audio · Devices` 하단 `'처리 구성'` 탭명 교정, (3) `cloud_llm_test_ready` `Custom` 모델명 공란 차단 | `docs/18` `'오디오 보관'` 탭명, `main.rs` `'speech language'`/`'Process Tap'`, `admin.html` `'커스텀'` 표기 | `fix/2027-01-01-pf14-c3-polish` (`--no-ff` 병합) |

### 9.3 진행 기록

| 날짜 | 작업 | 요약 및 검증 근거 | 브랜치 |
|------|------|-------------------|--------|
| 2027-01-01 | 계획 수립 | `196b13d` 기준 코드·가이드 실측(macOS `edit_conversation` 0건, Android `LiveCapture` 선행 무음 오프셋·`MediaPlayer` 속성/오류 누락·`.rec` 폴백·`others` 원음 누락, 설정 계층 혼재, macOS 서버 편집 부재, macOS 단일 키 입력창·Custom 상시 노출·OpenCode Go `x-opencode-session` 부재, Android `configChanges`/2패인 부재, 플랫폼 Parity 갭, 위젯 입력 소스 고정) 및 소유자 확정(`PFD-1`–`PFD-10`)을 반영해 `PF-01`–`PF-15` 계획 작성, 공통 가이드(`docs/11`·`14`·`18`)·스펙(`processing-backends`·`widget`)·지침(`AGENTS.md`·`README.md`·`SUMMARY.ko.md`·`docs/08`) 선교정 및 충돌 해소 | `docs/2027-01-01-parity-settings-audio-fold-plan` |
| 2027-01-01 | `PF-02` | `Settings` 제공자별 모델 맵(하위 호환 이행·미러링)·`CustomHeader`·검증·OpenCode Go 프리셋·`widget_input_source`, `LlmRequest.session_id`(`conv-*`/`chat-*`/`test-*`) 및 `OpenAi::with_headers`(`{{session_id}}` 치환, 원문 미노출), `Anthropic::models`·전 제공자 `list_cloud_llm_models`, FFI 래퍼(`HashMap` 변환)·`validate_custom_header`·`opencode_go_preset`, 서버 `Config.custom_llm_headers`·`RealCloud::llm` 헤더/`session_id` 전달 구현. `weft-core`(349+11+3), `weft-ffi`(5), `weft-server`(85), `weft-macos` check, `clippy -D warnings`, `fmt --check` 통과 | `feat/2027-01-01-pf02-core-cloud-headers-models` |
| 2027-01-01 | `PF-01` | Android 오디오 무음/재생 결함 원인 A/B/C 수정 및 원인 D 진단 로깅 보강: 코어 `AudioTimelineSync`(`retained_audio_anchors:<id>`, macOS JSON 포맷 호환)·`wav_duration_ms`·`slice_pcm16_wav`·`is_playable_audio_path`, `LiveCapture` 앵커 및 Opus 디코드 실패 카운트/경고 로그, `retained_audio_path`/`.rec` 오등록·반환 차단, `transcribed()` `others` 분할 WAV 슬라이스/앵커 연결, FFI `retained_audio_info`, Android `MediaPlayer`(`USAGE_MEDIA`+`CONTENT_TYPE_SPEECH`, `AudioFocus`, `setOnErrorListener`, `prepareAsync`, 실제 WAV 길이, 선행 무음 시크/안내, 앵커 매핑), `Microphone.kt` 진단/무음 경고 로그. 재현 테스트 3건 실패→통과, `weft-core`/`weft-ffi` fmt·clippy·test, Android `:app:testDebugUnitTest :app:lintDebug` 통과(`SM-F966N` 미연결로 원인 D 실측은 소유자 확인 절차로 이관) | `fix/2027-01-01-pf01-android-audio` |
| 2027-01-01 | `PF-06` | 서버 `SetLlmRouting.custom_headers: Option<Vec<CustomHeader>>`(생략 시 보존·검증 유지·`Debug` 값 마스킹)·한국어 오류 매핑, Web(`admin.html`/`admin.js`)·TUI(`tui.rs` `RoutingRow` 동적 행) `custom` 조건부 노출·`custom_llm_headers` 조회/추가/수정/삭제·`OpenCode Go` 프리셋·`{{session_id}}` 안내(비밀 키 경계 유지, `Popup::Input` 래핑 높이·60×16 라벨 보정), `tests/custom_llm_ui.rs` 및 `tui` 단위 테스트 추가. `weft-server`(89 passed), `clippy -D warnings`, `fmt --check`, `node --check`, `admin_preview` 스냅샷 통과 | `feat/2027-01-01-pf06-server-ui` |
| 2027-01-01 | `PF-04` | macOS `SettingsTab` 3분리(`처리 구성` / `클라우드 모델` / `자체 서버`, 사이드바 `처리 구성`·`온디바이스 모델`·`클라우드 모델`·`자체 서버`·`대기열`·`화자 이름 사전`), `처리 구성` 내 전송 정책·1순위·자동 요약·전사 언어·오디오 보관·미설정 백엔드 바로가기, `클라우드 모델` 제공자별 Keychain 키 상태/저장/삭제 확인·제공자별 모델 보존·`Custom` 조건부 노출(OpenCode Go/OpenRouter/Ollama 프리셋 + 검증/마스킹 헤더 편집기)·비동기 전 제공자 `/models` 조회 및 `test_llm()` 연결 테스트, `자체 서버` 추가·인라인 편집·토큰 교체/삭제·↑/↓ 이동·비동기 연결 시험·삭제 확인, Lucide 아이콘 4종 추가. `fmt --check`·`cargo test -p weft-macos`(40 passed)·`clippy -D warnings` 통과 | `feat/2027-01-01-pf04-macos-settings-cloud-servers` |
| 2027-01-01 | `PF-05` | Android 설정 계층 분리(`처리 구성`/`온디바이스 모델`/`클라우드 모델`/`자체 서버`/`대기열`), `CloudModelsScreen` 신규(제공자별 API 키·상태·모델 보존, 전 제공자 `listCloudLlmModels` 조회+수동 폴백, `Custom` 조건부 프리셋·`opencodeGoPreset`·`validateCustomHeader` HTTP 헤더 편집기·값 마스킹/비저장 상태, `ConnectionTest`), `ServersScreen` 신규 승격, `ProcessingScreen` 슬림화 및 `GapsCard`·`ProcessingScreen` 백엔드 직행 연결, `ic_cloud`/`ic_server` Lucide 아이콘·한/영 문자열·`ScreenLogicTest` 추가. `weft-ffi` 빌드, `:app:generateBindings :app:testDebugUnitTest :app:lintDebug`(132건 통과, 0 실패, 2 건너뜀, lint 오류 0) 통과 | `feat/2027-01-01-pf05-android-settings-cloud-servers` |
| 2027-01-01 | `PF-03` (macOS) | macOS `render_history` 제목·요약 인라인 편집(`Cmd+E`·`편집` 메뉴·Enter 저장/Esc 취소·IME 조합 가드), 빈 제목 `제목 입력` 빠른 CTA·`자동 요약 꺼짐` 배지, 빈 요약 시 `conv.preview`(최대 2줄) 발췌 및 단위 테스트 추가(`611a3b9`). `fmt --check`·`cargo test -p weft-macos`(41 passed)·`clippy -D warnings` 통과(Android 병합 전 `진행` 유지) | `feat/2027-01-01-pf03-08-macos` |
| 2027-01-01 | `PF-08` | macOS 기능 동등화: `History`(`reprocess` 확인·조각 원문/교정 토글·메모리 추가·교정 제안 수락/무시/직전 되돌리기·목록 다중 선택 일괄 삭제), `SettingsTab::Audio`(Omi 버튼 매핑+기본값 복원, `ble.rs` `weft_core::protocol::*` 기반 GATT 읽기/쓰기/알림·시간 동기화·마이크 게인 `0–8`·LED `0–100%`·SD 동기화 및 `state.rs` `SdBridgeEvent` 연동), `SettingsTab::Processing`(STT/LLM Fallback 순서 편집·클라우드 경고), `SettingsTab::Models`(`tinyasr_threads` 선택). `fmt --check`·`cargo test -p weft-macos`(43 passed)·`clippy -D warnings` 통과 | `feat/2027-01-01-pf03-08-macos` |
| 2027-01-01 | `PF-03` (Android) | `ConversationScreen` 제목 공란·`Backend::DISABLED` 빠른 `제목 입력` CTA(`FocusRequester` 자동 포커스)·요약 꺼짐 안내, `HistoryScreen`·`HistoryCalendar` 요약 공란 시 `ConversationSummary.preview`(최대 2줄) 표시, 한/영 `strings.xml` 및 `ScreenLogicTest` 추가. `weft-ffi` 빌드 및 `:app:testDebugUnitTest`(133건 통과, 0 실패, 2 건너뜀) 통과 | `feat/2027-01-01-pf03-07-android` |
| 2027-01-01 | `PF-07` | Android Galaxy Fold·태블릿·가로/세로 대응: `AndroidManifest.xml` 연속성(`configChanges`, `locale`/`layoutDirection`/`uiMode` 제외), `androidx.window:window:1.5.1`, `WindowAdaptiveInfo`·`FoldingFeature`·`AdaptiveTwoPane`(힌지 양측 정렬·단일 `SnackbarHost`), 3단계 내비게이션(`ShortNavigationBar`/축소·확장 `WideNavigationRail`), `History`·`Settings` 2패인·`Live` 적응형 2열·접힘/펼침 선택 연속성, `AdaptiveLayoutTest` 및 한/영 문자열 추가. `:app:generateBindings :app:testDebugUnitTest :app:lintDebug :app:assembleDebug`(138건 통과, 0 실패, 2 건너뜀, lint 오류 0) 통과 | `feat/2027-01-01-pf03-07-android` |
| 2027-01-01 | `PF-10` (macOS) | macOS 메뉴 막대 `입력 소스` 서브메뉴(체크 표시·소스별 즉시 녹음 시작)·`MenuCommand::SetInputSource`/`StartRecordingWithSource`·`parse_weft_url` 검증 강화(`set-source`/`start-recording?source=`, 기존 URL 호환), `widget_bridge` 정규화·개인정보 금지 필드 테스트, `WeftWidget.swift`(`SmallWidgetView` 소스 상시 표시, `MediumWidgetView` 4개 소스 칩 링크), `일반` 탭 `위젯 기본 입력 소스` 영속화(`Settings.widget_input_source`)·스냅샷/메뉴 막대 동기화. `fmt --check`·`cargo test -p weft-macos`(45 passed)·`clippy -D warnings`·`swiftc`·`WeftWidget.appex` `codesign --verify --deep --strict` 통과(Android 병합 전 `진행` 유지) | `feat/2027-01-01-pf10-macos-widget-source` |
| 2027-01-01 | `PF-09` | Android 기능 동등화: 코어 `import_audio_wav`·UniFFI 래퍼(분할·병합·화자 프로필·WAV 가져오기), `AudioImport.kt`(SAF `MediaExtractor`+`MediaCodec`→16 kHz 모노 PCM16 WAV)·`Live`/`History` 진입점, `ConversationScreen` 경계 선택 분할·화자 병합 확인 다이얼로그, `SpeakersScreen`·`CalendarSettingsScreen`(권한·표시 체크박스 공유·`useCalendarContextForSummary` 토글)·2패인 임베드, `AudioImportTest`·`ScreenLogicTest`·한/영 문자열 추가. `weft-core`/`weft-ffi` fmt·clippy·test, `weft-macos` check, `:app:generateBindings :app:testDebugUnitTest :app:lintDebug :app:assembleDebug`(145건 통과, 0 실패, 2 건너뜀) 통과 | `feat/2027-01-01-pf09-10-android` |
| 2027-01-01 | `PF-10` (Android) | Android 홈 화면 위젯 입력 소스 선택·전환: `WidgetState` 소스 헬퍼·`inputSource`/`micAllowed`/`canToggleSource`, `SessionController.switch(on, source)`·`Recorder.turnOn(source)`(마이크 권한 가드·기존 FGS 안전 가드 유지), `RecordingSwitch` `SOURCE_TOGGLE`·소스별 `requestCode`, `widget_status.xml` 입력 소스 배지(`widget_source_chip.xml`, 4×1 이상 탭 전환·녹음 중 잠금), `SettingsScreen` `오디오 · 기기` `위젯 기본 입력 소스`, `WidgetStateTest`(전환·권한 가드·개인정보 불변식)·한/영 문자열 추가. `:app:testDebugUnitTest :app:compileDebugAndroidTestKotlin :app:lintDebug :app:assembleDebug`(148건 통과, 0 실패, 2 건너뜀) 통과(macOS 병합 후 `완료` 전환) | `feat/2027-01-01-pf09-10-android` |
| 2027-01-01 | `PF-11` | `PF-01`–`PF-10` 구현(`590f7a0`)과 문서·가이드(`docs/11`·`14`·`18`)·스펙(`processing-backends`·`widget`·`storage`·`meeting-session`·`macos-audio-ble`)·매뉴얼(`build`·`macos`·`server`)·`SUMMARY.ko.md`·`docs/21` 정합 대조 및 교정(`PF-03`/`PF-10` `완료`·중복 정리·`e0d5cba` 반영, `PF-01` 로그 태그 `LibreOmi` 교정, `PF-02` `OPENCODE_GO_*` 상수·`PF-06` `custom_headers` 보존·`PF-08` `tinyasr_threads`/Omi GATT·`PF-09` `AudioImport`/`CalendarSettingsScreen`·`PF-10` `WIDE_DP=180`/`SOURCE_TOGGLE`/`parse_weft_url` 반영). 상대 링크 검사 0건 깨짐, `README.md` 142줄(≤150), `trail check` 확인 | `docs/2027-01-01-pf11-doc-alignment` |
| 2027-01-01 | `PF-12`–`PF-15` | 3회 독립 재귀 검수(Cycle 1 치명 1건→수정, Cycle 2 치명 0건→보완, Cycle 3 치명 0건 통과) 및 `e1afbbed` 기준 §7 전체 검증(`fmt`·`./build.sh test`·macOS test 51/release+`codesign`·Android dev APK·iOS 빌드·`build_test.sh` 45건·`weft-server` 릴리스 빌드) 통과. `/Applications/Weft.app`·로컬 `org.weft.server`·`darkshire` `weft-server.service`·Android 3대(`TB322FC`, `2412DPC0AG`, `SM_F966N`) 설치·재배포 완료. `SM_F966N` 비파괴 진단에서 SD 카드 `opus` 녹음 3건의 WAV 길이 불일치 및 11초 주기 `32768` 스파이크·`-55~-58 dBFS` 저음량 확인(후속 이슈 권고 기록) | `docs/2027-01-01-pf15-complete` |
