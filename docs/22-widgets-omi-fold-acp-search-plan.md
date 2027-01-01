# 22 — 다중 위젯·Omi 버튼 소스 분리·Fold 연속성/Live 재설계·macOS ACP/메모리·권한/캘린더/검색 및 3회 재귀 검수 계획 (WF-nn)

이 문서는 `94b1cbe`(2027-01-01, `PF-01`–`PF-15` 완료) 이후 소유자가 실사용 중 제기한 11가지 개선 요구(Android·macOS 3종 위젯 확장 및 대기열 상태 복구, Android Omi 버튼 녹음 시작/중단 입력 소스 분리 및 백그라운드 제약 최선 대응, Galaxy Fold 펼침→접힘 레이아웃 재정리 및 OS 제약 안내, Android Omi 버튼 설정 페이지 UI 문법 통일, Galaxy Fold·태블릿 `LiveScreen` 단일 시선 캔버스 재설계, macOS 메모리·태스크·질문 실동작 점검 및 피드백/동등성 보완, macOS 로컬 코딩 하네스 ACP 직접 연동, `build.sh` `--platform macos` `install` 배선, 플랫폼 공통 통합 권한 관리 페이지, 로컬 캘린더 계정별 그룹핑 및 캘린더 뷰 인라인 대화 보기, 기록 검색 대화 내부 하이라이트·이전/다음 점프 탐색)와 최소 3회 독립 검수·개선 루프를 **별도 실행 세션이 이전 대화 없이 끝까지 구현·검증할 수 있도록** 정리한 독립 실행 계획서다.

- 기준 커밋: `94b1cbe` (2027-01-01, GitHub 원격 `johnpark-bin/Weft`)
- 선행 계획: [`docs/21-parity-settings-audio-fold-plan.md`](21-parity-settings-audio-fold-plan.md) (`PF-01`–`PF-15` 완료)
- 상위 기준 문서: [`AGENTS.md`](../AGENTS.md), [`docs/08-dev-workflow.md`](08-dev-workflow.md), [`docs/11-ui-guide.md`](11-ui-guide.md), [`docs/18-desktop-ui-guide.md`](18-desktop-ui-guide.md), [`docs/specs/widget.md`](specs/widget.md), [`docs/specs/button-actions.md`](specs/button-actions.md), [`docs/specs/processing-backends.md`](specs/processing-backends.md), [`docs/specs/build-entrypoint.md`](specs/build-entrypoint.md)

---

## 1. 목표와 배경 (실측 기반 문제 정의)

실제 코드(`94b1cbe`)와 지침을 전수 점검해 확인한 11가지 핵심 원인·개선 대상을 아래처럼 정의한다.

### Android
1. **위젯 대기열 상태 상실 & 다중 위젯 확장 (Android + macOS 동등)**:
   - [`StatusWidget.kt`](../apps/android/app/src/main/kotlin/org/libreomi/app/widget/StatusWidget.kt)(`L49-L51`, `L165-L171`)는 `jobs().count { it.held }`만 수집해 **진행(`active`)·대기(`queued`) 건수를 읽지 않으며**, 기본 4×1 높이(`60dp`, `lines == 1`)에서 `widget_source_badge` 추가 후 `held == 0`이면 `widget_device` 한 줄만 남아 대기열 상태가 사라진다.
   - Android(`AppWidgetProvider` 3종)와 macOS(`WidgetBundle` 3종) 모두 **① 녹음·상태 위젯(소스 전환 + 대기열 요약 1줄 복구)**, **② 처리 대기열 전용 위젯(진행·대기·보류·진행률·ETA + 대기열 직행)**, **③ 빠른 녹음 컴팩트 위젯(원탭 녹음 시작/중지)** 3종으로 확장한다(`WFD-1`).
2. **Omi 버튼 1회 클릭 녹음 시작/중단 버그 & 입력 소스 분리 & 백그라운드 FGS 제약**:
   - **원인 확정**: [`Recorder.kt`](../apps/android/app/src/main/kotlin/org/libreomi/app/session/Recorder.kt)(`L220-L231`)의 `toggleRecording()`이 `turnOn()`을 인자 없이 호출하고, `turnOn(source: Source? = null)`(`L150-L156`)이 `parseWidgetInputSource(settings.widgetInputSource)`를 읽어 버린다. 그 결과 위젯 기본 소스가 `phone_mic`이면 **Omi 물리 버튼을 눌러도 휴대폰 마이크 녹음을 시도**한다.
   - **백그라운드 경고·실패의 OS 제약 원인**: Android 14/15(API 34+)에서 `FOREGROUND_SERVICE_MICROPHONE`은 **백그라운드 시작이 OS 차원에서 원천 금지**돼 `RecordingService.start(Source.PHONE_MIC)`가 `ServiceBlocked`로 막힌다. 반면 Omi 물리 버튼은 기본적으로 **`Source.OMI`(`FOREGROUND_SERVICE_CONNECTED_DEVICE`)**를 써야 하며, 사용자가 의도적으로 `휴대폰 마이크`를 선택할 수 있더라도 **위젯 기본 입력 소스와 완전히 독립된 설정(`button_toggle_source`)**으로 분리하고, 백그라운드 `휴대폰 마이크` 제약 및 최선의 복구 동선(고우선순위 알림 1탭 포그라운드 시작·진동 피드백·사전 안내)을 정립해야 한다.
3. **Galaxy Fold 펼침 → 접힘 레이아웃 미정리 & 잠금 해제 시 백그라운드 전환**:
   - **OS 제약(Samsung One UI)**: Galaxy Fold 계열은 기본 설정상 화면을 접으면 잠금 상태로 들어가며 잠금 해제 시 앱이 백그라운드로 내려간다(삼성 설정 → `디스플레이` → `커버 화면에서 앱 계속 사용`에서 Weft를 허용해야 포그라운드가 유지된다).
   - **앱 코드 결함(개선 가능)**: [`Common.kt`](../apps/android/app/src/main/kotlin/org/libreomi/app/ui/Common.kt)(`L453`)의 `rememberWindowAdaptiveInfo()`가 `WindowInfoTracker`를 `collectAsStateWithLifecycle`(STOPPED 시 중단)으로만 관찰하고, `MainActivity`에 `onConfigurationChanged` 강제 재동기화나 `WindowMetricsCalculator.computeCurrentWindowMetrics(activity)` + `ON_RESUME` 재계산이 없다. 또한 [`LibreOmiApp.kt`](../apps/android/app/src/main/kotlin/org/libreomi/app/ui/LibreOmiApp.kt)(`L268`)의 `wasTwoPane`가 `remember`(비-saveable)이고 `AdaptiveTwoPane`의 `paneStartInWindowDp` 캐시가 폭 변화 시 초기화되지 않아 접힘→잠금→복귀 후 이전 펼친 2패인/폭 상태가 잔류할 수 있다.
4. **Omi 버튼 설정 페이지(`ButtonSettingsScreen`) 레이아웃 문법 불일치**:
   - [`DeviceScreen.kt`](../apps/android/app/src/main/kotlin/org/libreomi/app/ui/DeviceScreen.kt)(`L208-L249`)의 `ButtonSettingsScreen`만 `Section` 밖에 떠 있는 상단 `Hint`, `ChoiceLine`과 중복되는 4줄 정적 설명 `Section(button_actions_info)`, `Section` 밖 단독 `SideButton(button_reset)`을 써서 다른 설정 화면(`ProcessingScreen`, `CalendarSettingsScreen`, `CloudModelsScreen` 등)과 UI 문법이 어긋난다.
5. **Galaxy Fold `LiveScreen` 다열 배선 UX 결함 재설계**:
   - [`Common.kt`](../apps/android/app/src/main/kotlin/org/libreomi/app/ui/Common.kt)(`L329`)의 `useLiveTwoColumn`이 `widthClass != COMPACT`(≥600dp)에서 즉시 켜져, 정사각형에 가까운 **Galaxy Fold 펼침 화면(~673–720dp)**을 [`LiveScreen.kt`](../apps/android/app/src/main/kotlin/org/libreomi/app/ui/LiveScreen.kt)(`L122-L160`)가 좌측 `44%`(~290dp) / 우측 `56%`(~370dp)로 억지 분할한다. 좁은 좌측 열에 상태·배지·경고·제어 버튼이 구겨지고, 대기 중 우측 열에는 시작 카드만 동떨어져 시선 흐름이 단절된다.
   - UI/UX 전문가 관점의 **단일 시선 캔버스(Single Focus Canvas)** 원칙으로 가이드라인([`docs/11-ui-guide.md`](11-ui-guide.md) §6)을 먼저 재정립하고 구현한다.

### macOS
6. **메모리·태스크·질문(`Chat`) 실동작 점검 및 피드백·동등성 보완**:
   - Android(`MemoriesScreen.kt:L42`, `TasksScreen.kt`, `ChatScreen.kt`)에도 우측 하단 FAB `+` / 입력창으로 수동 추가·편집·기한 설정이 존재한다.
   - 그러나 macOS [`main.rs`](../apps/macos/src/main.rs)(`L13199-L13215`, `L13314-L13335`, `L13475-L13483`)는 ① 입력란이 비어 있을 때 `추가`/`질문` 버튼을 눌러도 피드백·포커스 유도가 전혀 없고, ② `save_memory`/`save_task`/`engine.ask`의 에러를 `let _ =`으로 삼키며, ③ `Enter` 제출·질문 응답 중 로딩 표시·`Event::Answer`/`AnswerFailed` 실시간 갱신·LLM 미설정/정책 차단 안내·메모리 수정·태스크 기한/수정이 빠져 있어 버튼이 먹통인 것처럼 보인다.
7. **macOS 로컬 코딩 하네스 ACP 직접 연동 (추론·요약·질문 모델)**:
   - [`crates/server/src/acp.rs`](../crates/server/src/acp.rs)에 이미 Agent Client Protocol v1 어댑터(`claude`, `codex`, `agy` — 도구·파일·터미널·허락 차단 샌드박스)가 구현돼 있으나 자체 서버에만 묶여 있다.
   - 공용 ACP 클라이언트를 코어(`crates/core/src/backend/acp.rs`, Unix/데스크톱 feature)로 승격해 **`crates/server`와 `apps/macos`가 중복 없이 공유**하고, 기존 3종 + **`OpenCode` (`opencode acp`)** + **사용자 지정 ACP 커맨드**까지 macOS에서 직접 추론/요약/질문 모델로 쓸 수 있게 배선한다(`WFD-7`, 플랫폼 특수성으로 가이드 명시, `Standard` 정책 전용·`PrivateOnly`/`DeviceOnly` Fail-Closed 차단).
8. **`build.sh` `--platform macos` `install` 배선**:
   - [`build.sh`](../build.sh)(`L25`, `L111`, `L392-L419`)의 `install`이 Android 전용이라 macOS 설치를 수동 복사해야 한다. `./build.sh install --platform macos [--mode dev|release]`를 추가해 빌드→서명 검증→`/Applications/Weft.app` 원자적 설치→재검증까지 단일 명령으로 통일한다.

### 플랫폼 공통
9. **권한 통합 관리 페이지 (Permissions Hub)**:
   - 앱 전체 기능에 필요한 권한(Android: 알림·블루투스·위치(API≤30)·마이크·캘린더·배터리 최적화·정확한 알람 + Fold 커버 화면 계속 사용 안내 / macOS: 마이크·블루투스·로컬 캘린더·시스템 오디오 Process Tap·알림)을 한 화면에서 상태(`허용됨`/`미허용`/`선택`)·용도·직접 요청/시스템 설정 열기로 관리한다.
10. **로컬 캘린더 계정별 그룹핑 & 캘린더 뷰 인라인 대화 보기**:
    - Android [`HistoryCalendar.kt`](../apps/android/app/src/main/kotlin/org/libreomi/app/ui/HistoryCalendar.kt)(`L642` `CalendarCheckboxList`)는 평면 리스트라 여러 계정이 뒤섞인다 → `LocalCalendar.kt`에 `ACCOUNT_NAME`/`ACCOUNT_TYPE` 기반 **계정별 그룹 헤더 + 계정 단위 선택/해제**를 macOS `source_name` 그룹핑과 동등하게 적용한다.
    - macOS [`main.rs`](../apps/macos/src/main.rs)(`L7133-L7134`)는 캘린더 아젠다에서 대화를 클릭하면 `this.page = Page::History;`로 강제 전환돼 캘린더 맥락을 잃는다 → **좌측 6주 월간 캘린더를 유지한 채 우측 패널을 `아젠다 ↔ 인라인 대화 상세`로 전환**(`WFD-10`)하고, Android도 2패인 우측 상세 유지 및 1패인 복귀 시 캘린더 월/일·스크롤 100% 보존을 보장한다.
11. **기록 검색 — 대화 내부 매칭 지점 하이라이트 & 이전/다음 점프 탐색**:
    - 현재 검색(`HistoryScreen.kt`, macOS `render_history`)은 대화 목록만 필터링할 뿐 대화 내부에서 매칭 지점을 표시하거나 스크롤하지 않는다.
    - 코어 순수 매칭 헬퍼 + 목록 검색 시 스니펫 강조 + 대화 진입 시 검색어 자동 연동 하이라이트·첫 매칭 자동 스크롤 + 대화 상세 단독 검색(`Cmd+F` / 돋보기 아이콘, `3 / 12` 건수 + `이전`/`다음` 점프)을 양 플랫폼에 구현한다.

---

## 2. 범위와 제외 대상

### 2.1 포함 범위

| 영역 | 대상 경로 | 점검·구현 내용 |
|------|-----------|----------------|
| **코어 · FFI** | `crates/core/src/{settings.rs,search.rs(신규)}`, `crates/core/src/backend/{mod.rs,acp.rs(신규)}`, `crates/core/src/engine/{providers.rs,mod.rs,jobs.rs,tests.rs}`, `crates/ffi/src/{lib.rs,types.rs}`, `crates/server/src/acp.rs` | `Settings.button_toggle_source` 분리, 코어 대화 내 키워드 매칭·스니펫 헬퍼(`search.rs`), 공용 ACP 클라이언트(`Claude Code`·`Codex`·`Antigravity`·`OpenCode`·사용자 지정 ACP 커맨드, `Standard` 전용 Fail-Closed 가드, 서버와 공유), FFI 바인딩 |
| **Android 앱** | `apps/android/app/src/main/{AndroidManifest.xml,res/layout/widget_*.xml,res/xml/*widget*.xml,res/values*/strings.xml}`, `MainActivity.kt`, `session/{Recorder,RecordingService,RecordingSwitch}.kt`, `platform/{LocalCalendar,Notifications}.kt`, `widget/*`, `ui/{Common,LibreOmiApp,LiveScreen,DeviceScreen,HistoryScreen,HistoryCalendar,ConversationScreen,CalendarSettingsScreen,SettingsScreen,PermissionsScreen(신규)}.kt` | 3종 위젯(`StatusWidget` 대기열 요약 복구 + `QueueWidget` + `QuickRecordWidget`), `Recorder` Omi 버튼 소스 분리 및 백그라운드 FGS 최선 대응, Fold 펼침→접힘 `WindowMetricsCalculator`·`onConfigurationChanged`·`ON_RESUME` 재동기화 및 One UI 안내, `ButtonSettingsScreen` 문법 통일, `LiveScreen` 단일 시선 캔버스 재설계, `PermissionsScreen` 신설, 캘린더 계정별 그룹핑·복귀 상태 보존, 대화 내 검색 하이라이트·점프 |
| **macOS 앱** | `apps/macos/src/{main.rs,i18n.rs,prefs.rs}`, `apps/macos/src/platform/{menubar.rs,widget_bridge.rs,calendar.rs,permissions.rs(신규)}`, `apps/macos/widget/WeftWidget.swift` | 3종 `WidgetBundle`(`녹음·상태`, `처리 대기열`, `빠른 녹음`), 메모리·태스크·질문 빈 입력/에러/로딩/Enter/실시간 답변·편집·기한 보완, 로컬 ACP 에이전트 설정·진단·연결 테스트·요약/질문 실행, 통합 권한 관리 탭, 캘린더 좌측 고정+우측 `아젠다↔인라인 대화 상세`, 대화 내 검색(`Cmd+F`) 하이라이트·점프 |
| **빌드 · 스크립트** | `build.sh`, `scripts/build_test.sh`, `docs/specs/build-entrypoint.md`, `docs/manual/{build,macos}.md` | `./build.sh install --platform macos [--mode dev\|release]` (`/Applications/Weft.app` 설치 + `codesign` 검증) 및 계약 테스트 |
| **문서 · 가이드** | `docs/11-ui-guide.md`, `docs/18-desktop-ui-guide.md`, `docs/04-android-platform-notes.md`, `docs/specs/{widget,button-actions,processing-backends,build-entrypoint}.md`, `AGENTS.md`, `README.md`, `SUMMARY.ko.md` | UI/UX 가이드 선교정(본 계획 수립 PR에서 1차 교정 완료), 구현 결과와 문서·매뉴얼 최종 정합 |
| **재귀 검수** | `WF-12`–`WF-14` (최소 3사이클) | 독립 검수 에이전트 투입 → Top 3(+추가/사소) → 가이드 선교정 → 구현·검증·`--no-ff` 병합 |

### 2.2 제외 대상 (이 계획에서 하지 않음)

- **`sherpa-onnx` 버전 변경 (`OP-52`)**: `OQ-7` 확정 및 `AGENTS.md` §2 금지 규칙 준수.
- **Android 로컬 ACP 코딩 하네스 실행**: 로컬 CLI 프로세스(`claude`/`codex`/`agy`/`opencode`) 실행은 macOS 데스크톱 특수성(`WFD-7`)으로 한정하고 Android는 제외(자체 서버 경유 ACP는 기존 유지).
- **유료 Apple Developer 등록·공증·`.dmg` 패키징 (`DQ-6`)**: 로컬 개발 서명 유지(Ad-hoc `chronod` 제약 시 메뉴 막대 위젯 병행 안내 유지).
- **Android OS 보안 정책 우회**: Android 14/15 백그라운드 `FOREGROUND_SERVICE_MICROPHONE` 금지 및 Samsung One UI 접힘 잠금 정책은 OS 제약으로 우회·편법(Accessibility 악용 등)을 쓰지 않고 정석 API·명확한 알림/안내로 대응한다.
- **iOS 셸(`apps/ios`) 기능 확장**: 코어/FFI 변경 후 빌드 가능 상태(`--platform ios`)만 유지.
- **무단 `v*` 태그, GitHub Release, Play 게시, `git push`**: 소유자 별도 요청 시에만 수행.

---

## 3. 제약, 확정 사항, 가정 및 미결 사항

### 3.1 절대 제약 (`AGENTS.md` 승계)

- **가이드라인 우선**: UI/UX 변경은 [`docs/11-ui-guide.md`](11-ui-guide.md), [`docs/18-desktop-ui-guide.md`](18-desktop-ui-guide.md)에 먼저 반영한 뒤 구현한다.
- **코어 경계 & 보안**: `crates/core`는 UI/플랫폼 API 비의존(`unsafe_code = "forbid"`), `apps/macos` `unsafe_code = "deny"`. ACP 어댑터는 도구·파일·터미널을 끄고 허락 요청을 모두 거절하며 전사문은 사용자 메시지에만 넣는다. API 키·토큰·전사 원문은 위젯·로그·오류·커밋에 절대 노출하지 않는다.
- **다국어·i18n·대비·테스트·Git 규칙**: Android `values/strings.xml`과 `values-ko/strings.xml` 동시 추가, macOS `no_untranslated_korean_literals_in_macos_ui_sources` 통과, Catppuccin AA 4.5:1 유지, 테스트 삭제/약화 금지, 버그는 재현 테스트 실패 확인 후 수정, [`docs/08-dev-workflow.md`](08-dev-workflow.md) §2.4 4단계 `--no-ff` 병합 준수.

### 3.2 확정 사항 (소유자 요청 및 2027-01-01 답변 반영)

| ID | 확정 내용 | 근거 |
|----|-----------|------|
| WFD-1 | **WFQ-1 확정 (다중 위젯)**: Android와 macOS 모두 **3종 위젯**(① 녹음·상태 위젯: 소스 전환+대기열 요약 1줄 복구, ② 처리 대기열 전용 위젯: 진행·대기·보류·진행률·ETA, ③ 빠른 녹음 컴팩트 위젯)으로 확장한다 | 2027-01-01 소유자 확정 |
| WFD-2 | Android Omi 버튼의 녹음 시작/중단 입력 소스는 위젯 기본 입력 소스(`widget_input_source`)와 분리해 독립 설정(`button_toggle_source`, 기본 `Omi`, `휴대폰 마이크` 선택 가능)으로 관리한다 | 2027-01-01 소유자 요청 |
| WFD-3 | Omi 버튼 백그라운드 녹음 시작 시 Android OS 제약(백그라운드 마이크 FGS 금지 등)을 정직하게 반영해 최선의 동작(Omi 기본 실행, 불가 시 1탭 포그라운드 복구 알림·햅틱·사전 안내)을 제공한다 | 2027-01-01 소유자 요청 |
| WFD-4 | Galaxy Fold 펼침→접힘 시 앱 코드 측 레이아웃·상태 재동기화 결함을 수정하고, 접힘 시 잠금·백그라운드 이동은 삼성 One UI OS 설정(`커버 화면에서 앱 계속 사용`) 안내로 명확히 구분한다 | 2027-01-01 소유자 요청 |
| WFD-5 | Android Omi 버튼 설정 페이지(`ButtonSettingsScreen`)를 다른 설정 화면과 동일한 UI/UX 문법(`Section`/`ChoiceLine`/`Actions`)으로 통일한다 | 2027-01-01 소유자 요청 |
| WFD-6 | Galaxy Fold·태블릿 `LiveScreen`을 **단일 시선 캔버스(Single Focus Canvas)** 기준으로 가이드라인부터 재설계해 어색한 다열 구겨짐을 해소한다 | 2027-01-01 소유자 요청 |
| WFD-7 | **WFQ-2 확정 (macOS 로컬 ACP 직접 연동)**: macOS 앱에서 자체 서버 없이 로컬 코딩 하네스를 ACP로 직접 호출해 추론/요약/질문 모델로 쓸 수 있게 배선하며, **기존 3종(`Claude Code`, `Codex`, `Antigravity`) + `OpenCode` ACP + 사용자 지정 ACP 커맨드**까지 지원한다(macOS 플랫폼 특수성) | 2027-01-01 소유자 확정 |
| WFD-8 | macOS 메모리·태스크·질문(`Chat`)의 실동작을 종단 점검하고 빈 입력/오류/로딩/Enter/실시간 응답/편집·기한 등 UX와 Android 동등성을 보완한다 | 2027-01-01 소유자 요청 |
| WFD-9 | `build.sh`에 `./build.sh install --platform macos [--mode dev\|release]` 배선과 계약 테스트(`scripts/build_test.sh`)를 추가한다 | 2027-01-01 소유자 요청 |
| WFD-10 | **WFQ-3 확정 (로컬 캘린더)**: 양 플랫폼에서 캘린더를 **계정별 그룹핑**해 선택 표시하고, macOS 캘린더 뷰에서 대화 선택 시 **좌측 6주 월간 캘린더를 유지한 채 우측 패널을 `아젠다 ↔ 인라인 대화 상세`로 전환**한다(Android는 2패인 유지 + 1패인 복귀 시 캘린더 상태 100% 보존) | 2027-01-01 소유자 확정 |
| WFD-11 | 양 플랫폼에 앱 전체 필요 권한의 상태 확인 및 직접 인가 요청이 가능한 **통합 권한 관리 페이지**를 추가한다 | 2027-01-01 소유자 요청 |
| WFD-12 | 기록 검색 시 대화 목록 필터링뿐 아니라 **대화 내부 매칭 지점 하이라이트, 매칭 건수(`N/M`), 이전/다음 점프 및 첫 매칭 자동 스크롤**을 양 플랫폼에 제공한다 | 2027-01-01 소유자 요청 |
| WFD-13 | 구현 완료 후 독립 검수 에이전트 기반 **최소 3회 재귀 검수·개선 사이클**(Top 3 + 가치 있는 초과 항목 허용 + 사소한 수정 미산입)을 수행하고, 로컬 `main` `--no-ff` 병합 + 이 머신 `/Applications/Weft.app`·연결 Android(Galaxy Fold 포함) 설치, `crates/server` 변경 시 로컬·`darkshire` 서버 재배포까지 마친다(`push`는 별도 요청 시) | 2027-01-01 소유자 요청 |

### 3.3 가정 (별도 반대가 없으면 실행 세션이 따르는 기본안)

| ID | 가정 내용 | 근거 / 위험 완화 |
|----|-----------|------------------|
| WFA-1 | `Settings.button_toggle_source` 기본값은 `"omi"`로 두어 기존 Omi 버튼 사용자가 예상대로 Omi 녹음을 시작/중단하게 한다(`#[serde(default)]` 하위 호환) | Omi 물리 버튼의 자연스러운 기본 동작 복원 |
| WFA-2 | Android 14/15에서 Omi 연결 중 백그라운드 `FOREGROUND_SERVICE_CONNECTED_DEVICE` 시작 가능 여부는 실기기(`SM-F966N` + Omi)에서 확인하되, OS가 차단하는 환경에서도 앱 크래시 0건 및 1탭 포그라운드 복구 알림으로 안전 폴백한다 | OS/제조사별 FGS 정책 편차 대응 |
| WFA-3 | ACP는 외부 AI 제공자 서버로 전사문을 보내므로 `EgressPolicy::Standard`에서만 허용하고 `PrivateOnly`·`DeviceOnly`에서는 코어 경계에서 `BlockedByPolicy`로 Fail-Closed 차단한다 | 보안 정책 불변식 유지 |
| WFA-4 | 사용자 지정 ACP 커맨드(`acp_custom_command`, `acp_custom_args`)는 셸(`sh -c`)을 절대 거치지 않고 `Command::new(program).args(args)`로 직접 실행하며, 허용된 바이너리 경로·인자 검증 및 도구/허락 전건 거절 프로토콜을 동일 적용한다 | 커맨드 인젝션·임의 도구 실행 방지 |
| WFA-5 | `./build.sh install --platform macos`는 기본 설치 경로를 `/Applications/Weft.app`으로 하고, 기존 `Weft.app`이 실행 중이면 안전 종료 후 임시 경로 스테이징 → 원자적 교체 → `codesign --verify --deep --strict`로 검증한다 | 불완전 복사·서명 깨짐 방지 |
| WFA-6 | 대화 내 검색은 대소문자 무시 부분 문자열 매칭을 기본으로 하고, 다중 공백 구분 토큰이 있으면 각 토큰을 모두 하이라이트하며 첫 매칭 조각(또는 요약)으로 자동 스크롤한다 | 한글·영문 혼용 긴 회의록 탐색 정확도 확보 |
| WFA-7 | 매 사이클 검수는 구현 문맥과 분리된 새 `research` 읽기 전용 서브에이전트가 수행한다 | 구현자 편향 최소화 |

### 3.4 미결 사항

**현재 설계 미결 사항 없음** — `WFQ-1`–`WFQ-3` 모두 2027-01-01 소유자 답변으로 확정돼 §3.2(`WFD-1`, `WFD-7`, `WFD-10`)로 승격했다.

---

## 4. 읽을 문서와 영향받는 코드

### 4.1 실행 세션이 먼저 읽을 문서

| 순서 | 문서 | 목적 |
|------|------|------|
| 1 | [`AGENTS.md`](../AGENTS.md) | 전역 규칙, 금지 사항, 검증 명령, 가이드 우선 원칙 |
| 2 | [`docs/22-widgets-omi-fold-acp-search-plan.md`](22-widgets-omi-fold-acp-search-plan.md) (본 문서) | 11개 요구 범위, 확정(`WFD-1`–`WFD-13`)·가정, 작업 순서·상태 |
| 3 | [`docs/08-dev-workflow.md`](08-dev-workflow.md) | 브랜치·커밋·회귀 테스트 원칙·4단계 `--no-ff` 병합·정리 절차 |
| 4 | [`docs/11-ui-guide.md`](11-ui-guide.md), [`docs/18-desktop-ui-guide.md`](18-desktop-ui-guide.md) | 개정된 `LiveScreen` 단일 시선 캔버스, 위젯 3종, 권한 페이지, 캘린더 인라인 상세, 대화 내 검색, ACP 특수성 기준 |
| 5 | [`docs/specs/widget.md`](specs/widget.md), [`docs/specs/button-actions.md`](specs/button-actions.md), [`docs/specs/processing-backends.md`](specs/processing-backends.md), [`docs/specs/build-entrypoint.md`](specs/build-entrypoint.md) | 위젯 3종, Omi 버튼 소스 분리, ACP 공유/정책, `build.sh install --platform macos` 계약 |
| 6 | [`docs/04-android-platform-notes.md`](04-android-platform-notes.md), [`docs/09-device-verification.md`](09-device-verification.md) | Android FGS·권한·Fold 안내, 실기기 검증 절차 |

### 4.2 주요 영향 코드

- **Core / FFI / Server 공용**:
  - `crates/core/src/settings.rs`: `button_toggle_source`, `acp_agent_id`, `acp_custom_command`, `acp_custom_args` (및 `Backend::Acp` 또는 데스크톱 LLM 경로)
  - `crates/core/src/backend/acp.rs` (신규, `crates/server/src/acp.rs` 공용화): `Claude Code`, `Codex`, `Antigravity`, `OpenCode`, `Custom` ACP 클라이언트 + `LlmBackend` 구현
  - `crates/core/src/search.rs` (신규): 대화 내 키워드 매칭 범위·매칭 건수·목록 스니펫 순수 헬퍼 + 단위 테스트
  - `crates/core/src/engine/providers.rs`, `crates/ffi/src/{lib.rs,types.rs}`
- **Android (`apps/android/`)**:
  - 위젯 3종: `widget/{StatusWidget,QueueWidget(신규),QuickRecordWidget(신규),WidgetState}.kt`, `res/layout/widget_*.xml`, `res/xml/*widget*.xml`, `AndroidManifest.xml`
  - Omi 버튼·백그라운드: `session/{Recorder,RecordingService,RecordingSwitch}.kt`, `platform/Notifications.kt`, `ui/DeviceScreen.kt`(`ButtonSettingsScreen`)
  - Fold 연속성 & `LiveScreen`: `MainActivity.kt`, `ui/{Common,LibreOmiApp,LiveScreen}.kt`
  - 권한·캘린더·검색: `ui/{PermissionsScreen(신규),SettingsScreen,CalendarSettingsScreen,HistoryCalendar,HistoryScreen,ConversationScreen}.kt`, `platform/LocalCalendar.kt`, `res/values*/strings.xml`
- **macOS (`apps/macos/`) & 빌드**:
  - `apps/macos/src/main.rs`: `Page::Memories`/`Tasks`/`Chat` (`L13160-L13550`), `Page::Calendar` (`L7110-L7330`), `render_history` 대화 내 검색(`Cmd+F`), `SettingsTab::Permissions`(신규)·`SettingsTab::Acp`(또는 `처리 · AI` ACP 설정)
  - `apps/macos/widget/WeftWidget.swift` (`WidgetBundle` 3종), `apps/macos/src/platform/{menubar,widget_bridge,permissions(신규)}.rs`
  - `build.sh`, `scripts/build_test.sh`

---

## 5. 수용 기준 (`WFAC-1`–`WFAC-12`)

| ID | 수용 기준 | 확인 방법 |
|----|-----------|-----------|
| WFAC-1 | Android와 macOS 모두 3종 위젯(① 녹음·상태+소스 전환+대기열 요약 1줄, ② 처리 대기열 진행·대기·보류·진행률·ETA, ③ 빠른 녹음 컴팩트)을 제공하며 전사·제목·요약 비노출 불변식을 지킨다 | `WidgetStateTest`/`StatusWidgetTest`(3종 통합), `widget_bridge` 테스트, `WeftWidget.swift` 빌드·서명 |
| WFAC-2 | Omi 물리 버튼 녹음 토글은 `button_toggle_source`(기본 `Omi`, `휴대폰 마이크` 선택 가능)를 따르며 `widget_input_source`와 독립 동작하고, 백그라운드 OS 제약 시 크래시 없이 사전 안내 + 1탭 포그라운드 복구 알림으로 동작한다 | `RecorderTest` 재현 테스트(위젯=`phone_mic`일 때 Omi 버튼→`Source.OMI` 시작) + 백그라운드 `ServiceBlocked` 알림 테스트 |
| WFAC-3 | Galaxy Fold 펼침→접힘(잠금 해제·복귀 및 커버 화면 계속 사용)에서 `MainActivity`·`WindowAdaptiveInfo`가 즉시 `Compact` 1패인으로 재정리되고 선택/편집 상태를 유지하며, One UI OS 설정 안내가 제공된다 | `AdaptiveLayoutTest` + Foldable 에뮬레이터/실기기(`SM-F966N`) 펼침↔접힘 검증 |
| WFAC-4 | Android `ButtonSettingsScreen`이 다른 설정 화면과 동일한 `Section`/`ChoiceLine`/`Actions` UI 문법으로 통일되고 `button_toggle_source` 설정을 포함한다 | `ScreenLogicTest` + Android 화면 비교 |
| WFAC-5 | `LiveScreen`이 개정된 단일 시선 캔버스 가이드라인대로 대기 중 중앙 단일 캔버스, Fold 펼침 녹음 중 상단 컴팩트 제어 바 + 하단 전체 폭 전사문, 대형 태블릿(≥840dp)·눕힌 가로에서만 2열로 동작한다 | `AdaptiveLayoutTest` + Phone/Fold/Tablet 캡처 비교 |
| WFAC-6 | macOS 메모리·태스크·질문(`Chat`)에서 빈 입력/오류/진행 중 피드백, `Enter` 제출, `Event::Answer`/`AnswerFailed` 실시간 반영, 메모리 수정, 태스크 기한·수정이 모두 정상 동작한다 | `weft-macos` 단위/통합 테스트 + 실앱 조작 확인 |
| WFAC-7 | macOS에서 로컬 ACP 에이전트(`Claude Code`, `Codex`, `Antigravity`, `OpenCode`, 사용자 지정 커맨드)를 직접 선택·진단·연결 테스트하고 요약·질문에 사용할 수 있으며, `PrivateOnly`/`DeviceOnly`에서는 Fail-Closed 차단되고 `crates/server`와 공용 모듈을 중복 없이 공유한다 | 대역 ACP 어댑터 프로세스 기반 `crates/core`·`crates/server`·`apps/macos` 통합 테스트 |
| WFAC-8 | `./build.sh install --platform macos [--mode dev\|release]`가 빌드·서명 검증·`/Applications/Weft.app` 설치·재검증을 수행하고 `./scripts/build_test.sh` 계약 테스트가 통과한다 | `./scripts/build_test.sh` + 실 macOS 설치 확인 |
| WFAC-9 | Android·macOS 모두 통합 `권한 관리` 페이지에서 모든 필수/선택 권한의 상태·용도를 확인하고 직접 인가 요청(또는 시스템 설정 열기)을 할 수 있다 | 양 플랫폼 권한 상태 로직 테스트 + 화면 확인 |
| WFAC-10 | Android·macOS 로컬 캘린더 설정에서 계정별 그룹핑 및 선택 표시가 동작하고, macOS 캘린더 뷰에서 대화 클릭 시 좌측 월간 캘린더를 유지한 채 우측 패널이 `아젠다 ↔ 인라인 대화 상세`로 전환된다(Android 캘린더 상태 100% 보존) | 캘린더 그룹핑 단위 테스트 + 양 플랫폼 화면 흐름 확인 |
| WFAC-11 | 기록 검색 시 목록 스니펫 강조, 대화 진입 시 검색어 자동 연동 하이라이트·첫 매칭 스크롤, 대화 상세 단독 검색(`Cmd+F`/돋보기)·매칭 건수(`N/M`)·이전/다음 점프가 양 플랫폼에서 동작한다 | `crates/core` `search` 단위 테스트 + Android/macOS UI 테스트 및 스크린샷 |
| WFAC-12 | 독립 검수 에이전트 기반 재귀 검수·개선 사이클이 **최소 3회** 완료되고 치명 결함 0건이며, §6 전체 회귀 검증·앱 설치·필요 시 서버 재배포가 통과한다 | 본 문서 §8.2·§8.3 기록 + §6 명령 출력 |

---

## 6. 회귀 검증 방법

```bash
# 1. Rust 포맷 검사
cargo fmt --check -p weft-core -p weft-ffi -p weft-macos -p weft-server

# 2. 전체 테스트 및 린트 (코어, 서버, Android 단위·린트, macOS, build.sh 계약)
./build.sh test
./build.sh test --target app --platform macos
./scripts/build_test.sh

# 3. macOS 릴리스 번들·설치 + WidgetKit 서명 검증
./build.sh install --platform macos --mode release
codesign --verify --deep --strict /Applications/Weft.app

# 4. Android dev APK 빌드 및 iOS 빌드 호환 확인(코어/FFI 변경 시)
./build.sh build --target app --platform android --mode dev
./build.sh build --platform ios
```

---

## 7. 구현 순서, 의존 관계 및 작업 목록 (`WF-01`–`WF-15`)

```mermaid
flowchart TD
    WF01["WF-01: 코어·FFI 기반 (button_toggle_source·검색 매칭·공용 ACP)"] --> WF02["WF-02: Android Omi 버튼 소스 분리·백그라운드 대응·설정 문법 통일"]
    WF01 --> WF07["WF-07: macOS 로컬 ACP 직접 연동"]
    WF01 --> WF10["WF-10: 전 플랫폼 기록 내 검색 하이라이트·점프"]
    WF03["WF-03: Android·macOS 3종 위젯 확장 및 대기열 요약 복구"] --> WF11["WF-11: 문서·가이드·매뉴얼 최종 정합"]
    WF04["WF-04: Android Fold 펼침→접힘 연속성 & LiveScreen 단일 시선 재설계"] --> WF11
    WF05["WF-05: build.sh --platform macos install 배선"] --> WF11
    WF06["WF-06: macOS 메모리·태스크·질문 실동작 점검 및 UX/동등성 보완"] --> WF11
    WF08["WF-08: 플랫폼 공통 통합 권한 관리 페이지"] --> WF11
    WF09["WF-09: 플랫폼 공통 캘린더 계정 그룹핑 & 캘린더 인라인 대화 보기"] --> WF11
    WF02 --> WF11
    WF07 --> WF11
    WF10 --> WF11
    WF11 --> WF12["WF-12: Cycle 1 독립 검수·개선"]
    WF12 --> WF13["WF-13: Cycle 2 독립 검수·개선"]
    WF13 --> WF14["WF-14: Cycle 3 독립 검수·개선"]
    WF14 --> WF15["WF-15: 최종 검증·설치·서버 재배포"]
```

> 병렬 위임 권장: `WF-01` 완료 후 Android 트랙(`WF-02` → `WF-03` Android → `WF-04` → `WF-08`/`WF-09`/`WF-10` Android), macOS 트랙(`WF-05`, `WF-06` → `WF-07` → `WF-03` macOS → `WF-08`/`WF-09`/`WF-10` macOS)을 파일 경계에 따라 worktree로 병렬 진행할 수 있다. 병합은 반드시 메인 세션이 의존 순서대로 1건씩 [`docs/08-dev-workflow.md`](08-dev-workflow.md) §2.4 4단계 `--no-ff`로 수행한다.

### Phase 0 — 코어·Android·macOS·공통 기능 구현

#### WF-01 — 코어·FFI·서버 기반: `button_toggle_source`, 대화 내 검색 매칭 헬퍼, 공용 ACP 모듈
- **선행**: 없음
- **상태**: `완료`
- **범위**:
  - `crates/core/src/settings.rs`: `button_toggle_source: String`(기본 `"omi"`), `acp_agent_id: String`, `acp_custom_command: String`, `acp_custom_args: Vec<String>`, `Backend::Acp`(LLM 전용, `stt`/`llm_fallbacks` 정책 규칙 검증) 추가(`#[serde(default)]` 하위 호환).
  - `crates/core/src/search.rs`(신규): 대소문자 무시·유니코드/한글 안전 다중 토큰 매칭 범위(바이트·UTF-16 오프셋), 대화 내 매칭 건수, 목록 스니펫 생성 순수 함수 및 단위 테스트.
  - `crates/core/src/backend/acp.rs`(신규, `acp` feature): `crates/server/src/acp.rs`의 ACP v1 클라이언트를 공용 모듈로 승격해 `Claude Code`·`Codex`·`Antigravity`·**`OpenCode` (`opencode acp`)**·**사용자 지정 커맨드**(셸 우회 없이 `Command::new`, 도구·파일·터미널·허락 전건 거절)를 지원하고 `LlmBackend`를 구현. `crates/server/src/acp.rs`는 공용 모듈을 재사용하도록 리팩터링. `EgressPolicy::PrivateOnly`/`DeviceOnly`에서 `BlockedByPolicy` Fail-Closed 차단 테스트.
  - `crates/ffi/src/{lib.rs,types.rs}`: 신규 `Settings` 필드 노출(`Backend::Acp` Android 노출 여부는 플랫폼 UI에서 필터링).
- **완료 조건**: `WFAC-2`·`WFAC-7`·`WFAC-11` 코어·서버 부분 충족, `./build.sh test --target core` 및 `--target server` 통과.
- **검증 근거**: `cargo fmt --check -p weft-core -p weft-ffi -p weft-server -p weft-macos` 통과; `cargo clippy --locked --all-targets -p weft-core -p weft-ffi -p weft-server -- -D warnings` 통과; `cargo test --locked -p weft-core -p weft-ffi -p weft-server` 통과(`weft-core` 392 passed / 2 ignored, `weft-ffi` 5 passed, `weft-server` 89 passed); 단독 `cargo check --locked -p weft-core`, `-p weft-ffi`, `-p weft-macos` 및 `cargo test --locked -p weft-macos`(51 passed) 통과.
- **남은 쟁점**: 없음(Android Kotlin 최소 호환 수정 및 UniFFI 바인딩 재생성은 `WF-02`–`WF-10`에서 완료).

#### WF-02 — Android Omi 버튼 녹음 소스 분리, 백그라운드 FGS 최선 대응 및 버튼 설정 화면 문법 통일
- **선행**: `WF-01`
- **상태**: `완료`
- **범위**:
  - **재현 테스트 선행**: `widgetInputSource == "phone_mic"`이고 `buttonToggleSource == "omi"`일 때 Omi 버튼 `ToggleRecordingRequested`가 `Source.OMI`를 시작하는 테스트를 먼저 작성해 기존 실패를 확인한다.
  - `Recorder.kt`: `toggleRecording()`이 `widgetInputSource` 대신 `buttonToggleSource`(기본 `Source.OMI`)를 사용하도록 수정. `Source.PHONE_MIC`을 백그라운드에서 시작할 수 없는 Android 14/15 OS 제약 시 크래시 없이 고우선순위 `tapToRecord(PHONE_MIC)` 알림(1탭 포그라운드 자동 시작) + 햅틱 구분으로 안전 대응. Omi 연결 중 백그라운드 `connectedDevice` FGS 동작도 함께 검증·보강.
  - `DeviceScreen.kt` (`ButtonSettingsScreen`): 상단 단독 `Hint`·중복 4행 설명 섹션·외부 `SideButton`을 제거하고 다른 설정 화면과 동일한 `CardScreen` + `Section`(제스처 매핑: `ChoiceLine`에 동작별 1줄 설명 포함, 길게 누르기 안내) + `Section`(녹음 시작/중단 입력 소스: `Omi` / `휴대폰 마이크` + 백그라운드 OS 제약 안내, 위젯 소스와 독립임을 명시) + `Section` 내 `Actions`(기본값 복원) 문법으로 통일.
  - 한/영 `strings.xml` 동시 갱신 및 단위 테스트 추가.
- **완료 조건**: `WFAC-2`, `WFAC-4` 충족, `./build.sh test --target app --platform android` 통과.
- **검증 근거**: 재현 테스트 `RecorderTest#toggleRecordingUsesButtonToggleSourceIndependentlyOfWidgetSource` 선실패(`expected:<OMI> but was:<PHONE_MIC>`) 확인 후 수정. `cargo build --locked -p weft-ffi --lib` 통과, `libreomi-ui(AVD)-15`에서 `RecorderTest` 12/12(차단 `PHONE_MIC` `IMPORTANCE_HIGH` 알림·`Haptic.MEDIUM` 미발생 포함) 및 `ScreensTest#buttonSettingsCanBeChangedWithoutADeviceAndRestored` 통과, `:app:generateBindings --rerun-tasks :app:testDebugUnitTest`(163건, 실패 0·오류 0·기존 스킵 2)·`:app:lintDebug`·`:app:assembleDebug` 통과.
- **남은 쟁점**: 실기기(`SM-F966N` + Omi) 백그라운드 버튼 토글·`connectedDevice` FGS 및 햅틱 체감 확인은 `WF-12`–`WF-15`에서 병행. 기존 `ScreensTest#buttonSettingsCanBeOpenedFromDeviceScreen`는 `WF-04` `LiveScreen` `LazyColumn` 스크롤 미적용으로 `Device settings` 미노출(본 범위 외, 추후 스크롤 보강 필요).

#### WF-03 — Android·macOS 3종 위젯 확장 및 대기열 상태 복구
- **선행**: 없음 (`WF-02`와 파일 겹침 최소화)
- **상태**: `완료`
- **범위**:
  - **Android (`apps/android/.../widget/`, `res/layout/`, `res/xml/`, `AndroidManifest.xml`)**:
    1. **`StatusWidget` (녹음·상태 위젯, 기존 개선)**: `StatusWidgets`가 `jobs()`에서 `active`/`queued`/`held` 전체 대기열 상태를 수집해 표시(소스 배지 유지 + 대기열 요약 1줄 `진행 N · 대기 M · 보류 K`가 4×1에서도 밀려 사라지지 않도록 우선순위/레이아웃 정비, 탭 시 대기열 이동).
    2. **`QueueWidget` (처리 대기열 전용 위젯, 신규)**: 진행률·ETA·진행/대기/보류 건수·보류 안내 + 탭 시 `Routes.QUEUE` 직행(`MainActivity` route 허용 목록에 `Routes.QUEUE` 추가).
    3. **`QuickRecordWidget` (빠른 녹음 컴팩트 위젯, 신규)**: 1×1/2×1 크기 원탭 녹음 시작/중지 + 현재 소스 표시.
  - **macOS (`apps/macos/widget/WeftWidget.swift`, `widget_bridge.rs`, `menubar.rs`)**:
    - `WeftWidgetBundle`에 3종 위젯 등록: ① `WeftStatusWidget`(녹음·상태·소스 선택·대기열 요약), ② `WeftQueueWidget`(처리 대기열 진행·대기·보류·진행률·ETA·`weft://open/queue`), ③ `WeftQuickRecordWidget`(컴팩트 `.systemSmall` 원탭 녹음 시작/중지).
    - `WidgetSnapshot`에 `queue_eta_seconds`/`queue_progress_pct` 등 비민감 진행 지표만 추가(전사·제목·요약 비노출 불변식 유지 및 단위 테스트).
- **완료 조건**: `WFAC-1` 충족, `WidgetStateTest`·`StatusWidgetTest`·`widget_bridge` 테스트 및 `WeftWidget.appex` 빌드·서명 통과.
- **검증 근거**: Android(`af9a904`): `cargo build --locked -p weft-ffi --lib` 통과(21.98s), `:app:testDebugUnitTest`(162건, 실패 0·오류 0·기존 스킵 2; `WidgetStateTest` 15/15·`ThemeTest` 2/2·`ScreenLogicTest` 49/49)·`:app:compileDebugAndroidTestKotlin`·`:app:lintDebug`·`:app:assembleDebug` 통과(1m 42s; `StatusWidgetTest`가 3종 위젯 모두 포함). macOS(`ede6318`): `menubar.rs` `QueueCounts::progress_pct`/`eta_seconds`·`from_progress`·`normalized` 및 `Cow<'static, str>` 역직렬화 호환, `main.rs` `widget_snapshot()` `queue_progress()` 연동 및 `refresh_data()` 갱신, `WeftWidgetBundle` 3종 위젯·`README.md`·`docs/specs/widget.md` 갱신; `cargo fmt --check -p weft-macos` 통과, `cargo test -p weft-macos` 61/61 통과, `cargo clippy -p weft-macos --all-targets -- -D warnings` 0경고, `WeftWidget.appex`(`arm64-apple-macosx14.4`) 빌드·서명·`codesign --verify --deep --strict` 통과.
- **남은 쟁점**: 에뮬레이터/실기기 `StatusWidgetTest` 실행은 `WF-12`–`WF-15`에서 병행. macOS WidgetKit `.appex` 알림 센터 노출은 로컬 Ad-hoc `chronod` 제약(`DQ-6`) 유지.

#### WF-04 — Android Galaxy Fold 펼침→접힘 연속성 수정 & `LiveScreen` 단일 시선 캔버스 재설계
- **선행**: 없음
- **상태**: `완료`
- **범위**:
  - **Fold 펼침→접힘 재동기화**:
    - `MainActivity.kt`: `onConfigurationChanged`에서 창 크기/방향 변경 틱을 발행.
    - `Common.kt`: `rememberWindowAdaptiveInfo()`가 `LocalWindowInfo` + `LocalConfiguration` + `WindowMetricsCalculator.getOrCreate().computeCurrentWindowMetrics(activity)` + `ON_RESUME` 틱을 결합해 접힘→잠금→복귀 및 커버 화면 계속 사용 시 즉시 `Compact`로 재정리되게 수정.
    - `LibreOmiApp.kt`: `wasTwoPane`를 `rememberSaveable`로 변경하고, `AdaptiveTwoPane`의 `paneStartInWindowDp` 캐시를 `info.widthDp` 변경 시 리셋.
    - 삼성 One UI `커버 화면에서 앱 계속 사용` OS 설정 안내는 `docs/04-android-platform-notes.md`와 `PermissionsScreen` Fold 안내 카드에 추가.
  - **`LiveScreen` 단일 시선 캔버스 재설계 ([`docs/11-ui-guide.md`](11-ui-guide.md) §6 준수)**:
    - `useLiveTwoColumn` 기준 개정: **대기(`session == null`) 중에는 전 폼팩터에서 중앙 집중 단일 캔버스(최대 폭 `680.dp`)**로 표시(상단 상태·입력 소스 선택·단일 주 시작 버튼 + 하단 기기/준비 카드).
    - **녹음 중(`session != null`)**: `Compact` 및 `Medium` 세로(**Galaxy Fold 펼침 정사각형 ~700dp 포함**)에서는 상단 컴팩트 고정 제어 바(상태·시작 시각·`전체 복사`·`저장`/`중지`) + 하단 전체 폭 실시간 전사문 스트림으로 가독성을 극대화한다.
    - **`Expanded`(≥840dp 대형 태블릿) 또는 `HeightClass.COMPACT`(눕힌 가로)**에서 녹음 중일 때만 좌측 고정 제어 레일(`300–320dp`) + 우측 전체 가변 실시간 전사문 캔버스(`1f`) 2열을 사용한다.
    - `AdaptiveLayoutTest`를 개정된 기준에 맞춰 갱신(근거 명시)하고 접힘→펼침·펼침→접힘 상태 전이 테스트 추가.
- **완료 조건**: `WFAC-3`, `WFAC-5` 충족, `./build.sh test --target app --platform android` 통과.
- **검증 근거**: `cargo build --locked -p weft-ffi --lib` 통과(17.18s), `ANDROID_HOME=/Users/daphne/Library/Android/sdk apps/android/gradlew -p apps/android --console=plain :app:testDebugUnitTest :app:lintDebug :app:assembleDebug` 통과(1m 27s; 단위 테스트 158개 중 실패 0·오류 0·기존 스킵 2, `AdaptiveLayoutTest` 9/9·`ThemeTest` 2/2·`ScreenLogicTest` 49/49 통과). `docs/04-android-platform-notes.md`에 삼성 One UI 안내 기록 완료.
- **남은 쟁점**: 실기기 `SM_F966N` 펼침↔접힘(잠금 해제·커버 화면 계속 사용 포함) 및 Phone/Fold/Tablet 스크린샷 비교는 `WF-12`–`WF-15`에서 수행(`PermissionsScreen` One UI 안내 연결은 `WF-08`에서 완료).

#### WF-05 — `build.sh` `--platform macos` `install` 배선 및 계약 테스트
- **선행**: 없음
- **상태**: `완료`
- **범위**:
  - `build.sh`: `install --platform macos [--mode dev|release]` 지원 추가(macOS 호스트 확인 → `ditto`·`codesign`·설치 폴더 확인 → `build_macos` 실행 → 같은 파일시스템 임시 폴더(`mktemp -d`)에 `ditto` 스테이징 → 실행 중인 기존 `Weft.app` 안전 종료(`osascript` 종료 요청 → 대기 → 필요 시 `pkill -x weft-macos` 또는 타 경로 프로세스 존재 시 대상 PID만 `kill` 폴백) → 원자적 백업·교체(실패 시 자동 롤백) → `codesign --verify --deep --strict` 재검증, `--device` 옵션은 macOS `run`·`install`에서 종료 코드 2로 거부, `install --platform ios` 거부, `WEFT_MACOS_INSTALL_DIR` 테스트 오버라이드 지원).
  - `scripts/build_test.sh`: `--platform macos install` 정상 분기(dev/release·호출 순서·`pkill` 폴백·bundle id), 옵션 거부, 비-macOS 호스트 거부, 설치 폴더 누락 거부, `ditto` 실패 보존, 서명 재검증 실패 롤백·신규 취소 계약 테스트 추가(실제 `/Applications/Weft.app` 미접촉).
  - `docs/specs/build-entrypoint.md`, `docs/manual/{build,macos}.md` 최신화.
- **완료 조건**: `WFAC-8` 충족, `./scripts/build_test.sh` 전체 통과 및 실 macOS 설치 확인.
- **검증 근거**: `bash -n build.sh`, `bash -n scripts/build_test.sh`, `/bin/bash -n build.sh` 통과, `./scripts/build_test.sh` **56건 통과** (`build/2027-01-01-wf05-macos-install`).
- **남은 쟁점**: 실행 중인 실제 `/Applications/Weft.app`(병렬 작업 중 보호) 실설치는 `main` 병합 후 `WF-15`에서 수행.

#### WF-06 — macOS 메모리 · 태스크 · 질문(`Chat`) 실동작 점검 및 UX/동등성 보완
- **선행**: 없음
- **상태**: `완료`
- **범위**:
  - `apps/macos/src/main.rs` (`Page::Memories`, `Page::Tasks`, `Page::Chat`):
    - 빈 입력 상태에서 `추가`/`질문` 클릭 시 입력란 포커스 + 안내 토스트 표시(무반응 먹통 인상 제거).
    - `Enter` 키로 즉시 추가/질문 제출 지원.
    - `save_memory`/`save_task`/`engine.ask` 오류를 삼키지 않고 명확한 오류 토스트로 표시.
    - `Page::Chat`: 질문 전송 직후 `"답변 생성 중…"` 로딩 상태 표시, `Event::Answer`/`Event::AnswerFailed` 실시간 반영, LLM 미설정·`Disabled`·`DeviceOnly` 정책 차단 시 원인 안내 및 `처리 구성`/`클라우드 모델` 바로가기 제공.
    - Android 동등성: **메모리 내용 수정**, **태스크 제목 수정 및 기한(`due_date`) 설정/해제**, **대화 출처 링크 이동**.
  - 종단 단위 테스트(메모리 추가·수정·삭제, 태스크 추가·완료·기한·삭제, 질문 전송·오류 처리) 추가.
- **완료 조건**: `WFAC-6` 충족, `weft-macos` clippy 0경고·테스트 통과.
- **검증 근거**: `cargo fmt --check -p weft-macos` 통과, `cargo test -p weft-macos` 60 passed/0 failed(`no_untranslated_korean_literals_in_macos_ui_sources`, `latte_and_mocha_semantic_pairs_meet_wcag_aa`, `state::tests::route_engine_event_bridges_chat_thinking_answer_and_failure`, `tests::empty_input_guard_trims_and_localizes_messages`, `tests::task_due_date_parser_validates_format_leap_year_time_and_roundtrips`, `tests::sort_tasks_and_overdue_match_android_order`, `tests::chat_llm_blocker_detects_disabled_policy_and_missing_config`, `tests::chat_bridge_event_state_and_error_classification_hide_secrets`, `tests::data_action_error_messages_are_localized_without_hangul_in_english`, `tests::memories_and_tasks_store_round_trip_preserves_metadata`, `tests::engine_ask_with_disabled_llm_routes_answer_failed_to_chat_notice` 포함), `cargo clippy -p weft-macos --all-targets -- -D warnings` 0경고 통과.
- **남은 쟁점**: ① 코어 `jobs::answer`가 `Backend::Disabled` 시 `NotConfigured("address")`를 반환하므로 사전 배너에서 `Disabled`를 직접 안내하고 런타임 실패는 `처리 구성`/`클라우드 모델` 바로가기로 보완함(`Backend::Acp` 분기 연결은 `37b4c63`/`WF-07`에서 완료). ② 실앱 렌더링·한글 IME 수동 확인은 `WF-12`–`WF-15`에서 수행.

#### WF-07 — macOS 로컬 코딩 하네스 ACP 직접 연동
- **선행**: `WF-01`
- **상태**: `완료`
- **범위**:
  - `apps/macos/src/main.rs`:
    - `설정 > 처리 구성`의 `요약 생성 (LLM)`에 macOS 전용 **`로컬 ACP`**(`Backend::Acp`) 선택지 추가(`PrivateOnly`/`DeviceOnly`에서는 정책 잠금 안내 및 차단).
    - `설정 > 처리 · AI`에 **`로컬 ACP 에이전트`**(`SettingsTab::Acp` 또는 `클라우드 · ACP` 분리 탭) 추가:
      - 프리셋 선택: `Claude Code (Haiku / Sonnet)`, `Codex`, `Antigravity`, `OpenCode (ACP)`, `사용자 지정 ACP 커맨드`(실행 파일 경로 + 인자 배열, 셸 미사용).
      - CLI/어댑터 설치 및 로그인 상태 실시간 자동 진단(`missing()` 안내 + 복사 가능한 설치 명령) 및 **비블로킹 연결 테스트**.
      - 외부 전송 고지(*"로컬 ACP 에이전트가 요약·질문 텍스트를 해당 업체로 전송합니다"*) 명시.
  - `apps/macos/src/i18n.rs` 한/영 문자열 및 단위 테스트 통과.
- **완료 조건**: `WFAC-7` 충족, `weft-macos` clippy 0경고·테스트 통과.
- **검증 근거**: 커밋 `22f2a72` (`SettingsTab::Acp`, `Backend::Acp` 정책 잠금·Fallback 일관성, 6종 프리셋, 셸 미사용 인자 파서·`validate_custom_command`, 비블로킹 `test_acp_llm`, `chat_llm_blocker` 실진단 연동). `cargo fmt --check -p weft-macos` 통과, `cargo test -p weft-macos` 63/63 통과(`no_untranslated_korean_literals_in_macos_ui_sources`, `latte_and_mocha_semantic_pairs_meet_wcag_aa` 포함), `cargo clippy -p weft-macos --all-targets -- -D warnings` 0경고.
- **남은 쟁점**: 실제 로그인된 로컬 CLI(`claude`/`codex`/`agy`/`opencode`) 실호출은 소유자 실사용 확인 대상으로 안내.

#### WF-08 — 플랫폼 공통 통합 권한 관리 페이지 (Permissions Hub)
- **선행**: `WF-04` (Android Fold 안내 연결)
- **상태**: `완료`
- **범위**:
  - **Android (`PermissionsScreen.kt` 신설, `Routes.PERMISSIONS`, `SettingsScreen` `데이터 · 앱`에 등록)**:
    - 알림, 블루투스(API≤30 위치 포함), 마이크, 로컬 캘린더(선택), 배터리 최적화 제외(권장), 정확한 알람(선택) + Fold 기기 감지 시 삼성 One UI `커버 화면에서 앱 계속 사용` 안내.
    - 각 행: 필수/선택 배지 + 실시간 허용 상태(`ON_RESUME` 자동 갱신) + 용도 1줄 설명 + `권한 요청`(직접 시스템 다이얼로그 호출) 또는 `시스템 설정 열기` 버튼.
  - **macOS (`apps/macos/src/platform/permissions.rs` 신설, `SettingsTab::Permissions`)**:
    - 마이크, 블루투스, 로컬 캘린더, 시스템 오디오 캡처(Process Tap 지원/상태), 알림.
    - 각 행: 상태 배지 + 용도 설명 + `권한 요청` / `시스템 설정 열기`(`x-apple.systempreferences:com.apple.preference.security?Privacy_*`) 버튼.
  - 기능 진입 시 권한 미허용이면 즉시 요청하는 기존 흐름은 유지.
- **완료 조건**: `WFAC-9` 충족, 양 플랫폼 단위/린트·i18n 테스트 통과.
- **검증 근거**: macOS(`423d961`): `apps/macos/src/platform/permissions.rs`, `SettingsTab::Permissions` `데이터 · 앱` 등록, 탭 진입 자동 갱신·`새로고침`·`권한 요청`·`시스템 설정 열기`, `i18n.rs` 검사 대상 추가. Android(`43f88c2`): `PermissionsScreen.kt` 신설, `Routes.PERMISSIONS`·`SettingsScreen` `데이터 · 앱` 및 2패인 임베드, `isFoldableDevice` One UI `설정 → 디스플레이 → 커버 화면에서 앱 계속 사용` 안내 카드 및 `ACTION_DISPLAY_SETTINGS` 바로가기, 한/영 문자열, `ScreenLogicTest` API 30/35 행 판별·폴더블 감지 테스트 추가; `:app:generateBindings --rerun-tasks :app:testDebugUnitTest`(163건, 실패 0·오류 0·기존 스킵 2; `ScreenLogicTest` 50/50)·`:app:lintDebug`·`:app:assembleDebug` 통과.
- **남은 쟁점**: 실번들 `Weft.app` 알림 센터 권한 요청·시스템 설정 딥링크 및 실기기 `SM-F966N` `PermissionsScreen` Fold 안내 카드·디스플레이 설정 이동 확인은 `WF-12`–`WF-15`에서 병행.

#### WF-09 — 플랫폼 공통 로컬 캘린더 계정별 그룹핑 & 캘린더 뷰 인라인 대화 보기
- **선행**: 없음
- **상태**: `완료`
- **범위**:
  - **계정별 그룹핑**:
    - Android `LocalCalendar.kt`: `CalendarContract.Calendars.ACCOUNT_TYPE`까지 조회해 계정(`sourceName` / 로컬 기기)별 정렬·그룹화 순수 함수 `groupCalendarsByAccount` 추가.
    - Android `HistoryCalendar.kt`(`CalendarCheckboxList`, `CalendarFilterDialog`) 및 `CalendarSettingsScreen.kt`: **계정별 섹션 헤더 + 계정 단위 전체 선택/해제** 토글 제공(macOS `source_name` 그룹핑과 동등 + macOS에도 계정별 전체 선택/해제 보강).
  - **캘린더 뷰 인라인 대화 보기**:
    - **macOS (`apps/macos/src/main.rs` `Page::Calendar`)**: 아젠다에서 대화 클릭 시 `this.page = Page::History` 전환을 제거하고, **좌측 6주 월간 캘린더를 유지한 채 우측 패널을 `아젠다 ↔ 인라인 대화 상세`로 전환**한다(`← 날짜 일정으로` 버튼, 다른 날짜 클릭 시 즉시 해당 날짜 아젠다로 전환, 대화 상세의 제목·요약·편집·오디오 재생·전사문·마커를 공용 렌더 헬퍼로 재사용).
    - **Android (`HistoryScreen.kt`, `HistoryCalendar.kt`)**: 2패인에서는 좌측 캘린더 유지 + 우측 `ConversationScreen` 즉시 표시, 1패인에서는 캘린더에서 대화를 열고 뒤로 가기 시 `viewMode == CALENDAR`·선택 월/일·스크롤 위치를 100% 보존한다.
- **완료 조건**: `WFAC-10` 충족, 계정 그룹핑·캘린더 상태 전환 단위 테스트 통과.
- **검증 근거**: macOS(`5f1ae36`): `platform/calendar.rs` `group_calendars_by_source`·`account_selection_counts`·`toggle_account_calendars`·`apply_calendar_date_click`·`apply_calendar_month_shift`, `SettingsTab::Calendar` 계정 헤더 `N/M` + 전체 선택/해제 토글, `Page::Calendar` 좌측 6주 월간 유지 + 우측 `아젠다 ↔ 인라인 대화 상세` 및 `render_conversation_detail` 공용 헬퍼 추출, `Cmd+E` 인라인 유지; `cargo test -p weft-macos` 68/68·`clippy -D warnings` 통과. Android(`e928e69`): `LocalCalendar.kt` `ACCOUNT_TYPE` 조회·`groupCalendarsByAccount`·`calendarGroupSelectionCount`·`toggleCalendarAccount`, `HistoryCalendar.kt` `CalendarCheckboxList` `TriStateCheckbox` 계정 헤더+`N/M`+일괄 토글 및 `CalendarViewSnapshot`·`CalendarConversationsCache`·`CalendarEventsCache`, `CalendarSettingsScreen.kt` 일괄 저장, `HistoryScreen.kt` `calendarListState`·메모리 캐시 보존.
- **남은 쟁점**: 없음(실기기·실앱 캡처 점검은 `WF-12`–`WF-15`에서 수행).

#### WF-10 — 플랫폼 공통 기록 검색: 대화 내부 매칭 지점 하이라이트 & 이전/다음 점프
- **선행**: `WF-01`, `WF-09`
- **상태**: `완료`
- **범위**:
  - **Android (`HistoryScreen.kt`, `ConversationScreen.kt`)**:
    - 목록 검색 중일 때 각 카드에 매칭된 전사 조각 스니펫(키워드 강조) 표시.
    - 검색어가 있는 상태에서 대화를 열면 `Routes.conversation(id, query)`(또는 2패인 공유 쿼리)로 검색어를 전달해 대화 상세의 검색 바를 열고 **제목·요약·전사 조각·마커 내 매칭 텍스트를 하이라이트**하며 **첫 매칭 항목으로 자동 스크롤**.
    - 대화 상세 상단 돋보기 아이콘으로 대화 내 검색 바를 직접 열고 `N / M` 건수 + `이전(↑)` / `다음(↓)` 버튼으로 매칭 조각 간 즉시 점프.
  - **macOS (`apps/macos/src/main.rs`)**:
    - `History` 좌측 목록 검색 시 카드에 매칭 스니펫 표시, 대화 선택 시 우측 상세에 검색어 자동 전달·하이라이트·첫 매칭 스크롤.
    - 대화 상세 및 캘린더 인라인 상세에서 `Cmd+F`(문맥 분기)·`Alt+Cmd+F`(또는 검색 아이콘)로 대화 내 검색 바 토글 + `N / M` 건수 + `Enter`/`Shift+Enter` 및 `↑`/`↓` 버튼으로 매칭 지점 점프.
- **완료 조건**: `WFAC-11` 충족, 양 플랫폼 검색·하이라이트·점프 테스트 통과.
- **검증 근거**: macOS(`38e5619`): `search_nav.rs`에서 `weft_core::search` 재사용, `theme.rs` Catppuccin Latte/Mocha 검색 하이라이트 토큰 AA 4.5:1 검증, `menus.rs`/`i18n.rs` `Find`/`FindInConversation`, `History` 목록 스니펫 강조 및 다중 토큰 검색, 상세·캘린더 인라인 고정 검색 바 + `N / M` + `이전(↑)`/`다음(↓)` + `Enter`/`Shift+Enter`/`Escape`/IME 가드 + `ScrollHandle` 자동 스크롤; `cargo fmt --check -p weft-macos`·`cargo test -p weft-macos` 73/73·`cargo clippy -p weft-macos --all-targets -- -D warnings` 0경고 통과. Android(`ddc4abf`): `SearchHighlight.kt` 코어 FFI `searchMatchRanges`/`searchCount`/`conversationSearchSnippet` 재사용·UTF-16 클램프·`AnnotatedString` 강조·라우트 퍼센트 인코딩/디코딩, `Theme.kt` `searchHighlight`/`searchActiveHighlight` 및 `ThemeTest` AA 4.5:1 검증, `HistoryScreen.kt` 목록 제목·스니펫 강조 및 2패인 디바운스 쿼리 공유, `LibreOmiApp.kt` `Routes.conversation(id, query)`, `ConversationScreen.kt` 상단 `ic_search` 검색 바·`N / M` 건수·`0 / 0` 안내·`이전(↑)`/`다음(↓)` 순환 점프·첫 매칭 자동 스크롤·제목/요약/마커/전사 강조, `LiveScreen.kt` `SegmentRow` `highlightedText`, Lucide `ic_chevron_up`/`ic_chevron_down`, 한/영 문자열·단위 테스트.
- **남은 쟁점**: 없음(실기기·실앱 캡처 점검은 `WF-12`–`WF-15`에서 수행).

#### WF-11 — 문서·가이드·스펙·매뉴얼 최종 정합성 대조
- **선행**: `WF-01`–`WF-10`
- **상태**: `완료`
- **범위**: `docs/11-ui-guide.md`, `docs/18-desktop-ui-guide.md`, `docs/04-android-platform-notes.md`, `docs/specs/{widget,button-actions,processing-backends,build-entrypoint,calendar-view}.md`, `docs/manual/{build,macos,server}.md`, `README.md`(≤150줄 유지), `SUMMARY.ko.md`가 Phase 0 결과와 일치하는지 최종 점검·보정한다.
- **완료 조건**: 문서·코드 불일치 0건, 깨진 상대 링크 0건, `README.md` 150줄 이하 유지.
- **검증 근거**: `WF-01`–`WF-10` 구현 대조 및 문서 보정 완료(`docs/22` 중복 상태·검증 줄 4곳 정리·`WF-09` macOS 커밋 `5f1ae36` 교정·`QueueWidgetTest`→`StatusWidgetTest` 3종 통합 교정, `docs/11`·`docs/18`·`docs/04`·스펙 4종·매뉴얼 2종·`README.md`·`SUMMARY.ko.md` 정합화; `docs/specs/build-entrypoint.md`·`docs/manual/build.md`는 `WF-05` 반영 상태 유지 확인). 상대 링크 검사 `checked_links=163 broken=0`, `wf_field_anomalies=0`, `wc -l README.md` = `143`(≤150) 통과.
- **남은 쟁점**: 없음(자체 서버 TUI·웹은 공용 `weft_core::backend::acp` 재사용 중이며 선택 UI는 기존 4종 노출로 문서에 명시).

---

### Phase 1–3 — 재귀적 검수·개선 루프 (최소 3사이클)

[`docs/21-parity-settings-audio-fold-plan.md`](21-parity-settings-audio-fold-plan.md) 프로토콜을 승계한다. 매 사이클마다 구현 문맥과 분리된 새 `research` 읽기 전용 독립 검수 에이전트에 증거 묶음(`/tmp/weft-wf-audit-c<N>/`, 검수 후 삭제)을 투입해 **Top 3 가장 어색하거나 고쳐야 할 점**(+ 명백히 가치 있는 3개 초과 항목 허용, 사소한 즉시 수정 미산입)을 도출·가이드 선교정·구현·검증·`--no-ff` 병합한다. 3회차에서도 치명 결함(크래시·데이터 유실·Fold 레이아웃 깨짐·대비 실패·비밀/전사 유출·보안 정책 우회)이 남으면 `Cycle 4`를 추가한다.

- **매 사이클 증거 묶음**:
  1. Android 캡처(Phone 세로/가로 + Galaxy Fold 펼침·접힘 + Tablet, Dark/Light, 한/영): 3종 위젯, `ButtonSettingsScreen`, `LiveScreen`(대기/녹음 중 단일 시선 캔버스), `PermissionsScreen`, 계정 그룹핑된 캘린더 설정, 캘린더→대화 복귀, 대화 내 검색 하이라이트·점프.
  2. macOS 실앱 캡처(Dark Mocha + Light Latte + English): `Page::Memories`/`Tasks`/`Chat`(추가·편집·로딩/오류 피드백), `Settings > 로컬 ACP`, `Settings > 권한 관리`, `Page::Calendar` 좌측 월간+우측 인라인 대화 상세, `Cmd+F` 대화 내 검색 하이라이트·점프, 3종 위젯 빌드·서명 결과.
  3. 테스트 출력·`git diff --stat`.

#### WF-12 — Cycle 1: 독립 검수 → Top 3(+추가/사소) → 구현·검증·병합
- **선행**: `WF-11`
- **상태**: `완료`
- **완료 조건**: 증거 수집 → 독립 검수 → §8.2 기록 → 가이드 선교정 → 구현·검증 → `--no-ff` 병합, 임시 파일 삭제.
- **검증 근거**: `8060948` 기준 독립 검수(`research`) → 치명 0건, 높음 2건(macOS 토스트 `Permissions` 버튼 가림, Android `LiveScreen` 대기 `Device settings` 밀림/`ScreensTest` 실패)·중간 4건(`ChoiceLine` 위계, `SourceChip` 낱말 개행, `acp.rs` `tool_call_update`/상한 & macOS 인자 마스킹, `build.sh` TOCTOU `pkill`/`codesign` & `MediumStatusWidgetView` 중복) 반영 → `fb75341`, `d9c925a`, `7563174` `--no-ff` 병합(`ScreensTest#buttonSettingsCanBeOpenedFromDeviceScreen` 2.0x 통과).
- **남은 쟁점**: 없음.

#### WF-13 — Cycle 2: Cycle 1 산출물 재투입 검수 → Top 3(+추가/사소) → 구현·검증·병합
- **선행**: `WF-12`
- **상태**: `완료`
- **완료 조건**: Cycle 1 병합본 재투입 → 독립 검수 → §8.2 기록 → 가이드 선교정 → 구현·검증 → `--no-ff` 병합, 임시 파일 삭제.
- **검증 근거**: `7563174` 기준 재검수(`research`) → 치명 0건, 높음 2건(macOS 토스트 `History` `List | Calendar` 가림·`Permissions` 자동 토스트, Android `ConversationScreen` 검색 `imePadding` 누락)·중간 1건(`acp.rs` `messageId` 회전 상한 우회·`stdout` 줄 크기 제한)·추가 2건(`HistoryCalendar` 색 스와치 범례, `SourceChip` `maxLines=2`·`ScreensTest#recordingWithADeviceShowsSegmentsAndStops` 스크롤) 반영 → `31545ff`, `47ea196`, `42ff352` `--no-ff` 병합(ACP 13/13, `ScreensTest` 2/2 통과).
- **남은 쟁점**: 없음.

#### WF-14 — Cycle 3: Cycle 2 산출물 재투입 검수 → 치명 결함 0건 확인 → 구현·검증·병합
- **선행**: `WF-13`
- **상태**: `완료`
- **완료 조건**: Cycle 2 병합본 재투입 → 치명 결함 0건 판정(잔존 시 `Cycle 4` 추가) → §8.2·§8.3 갱신 → `--no-ff` 병합, 임시 파일 삭제.
- **검증 근거**: `42ff352` 기준 재검수(`research`) → **치명 결함 0건, `Cycle 3 통과 (WF-15 진행 가능)`**. 권장 마무리 패치(macOS `Refresh` 요약 토스트 덮어쓰기 방지·`settings-detail-scroll` `pb(64px)`) 반영 및 `LiveScreen` 200% 캡처 확인 후 임시 증거 삭제.
- **남은 쟁점**: 없음.

#### WF-15 — 최종 전체 검증·앱 설치·서버 재배포 및 소유자 플레이 준비
- **선행**: `WF-14`
- **상태**: `완료`
- **범위**: §6 전체 검증 실행, `./build.sh install --platform macos --mode release`로 `/Applications/Weft.app` 설치·실행 확인, 연결 Android 기기(`SM-F966N` 등) `adb install -r --user 0` 설치, `crates/server` 변경(ACP 공용화)에 따른 로컬(`org.weft.server`)·`darkshire`(`weft-server.service`) 재배포(`WFD-13`), 소유자 플레이 체크리스트 작성(`origin/main` `push`는 별도 요청 시에만).
- **완료 조건**: `WFAC-12` 충족, `git status` 클린, 모든 브랜치 `main` `--no-ff` 병합 완료.
- **검증 근거**: `2df0a51` 기준 §6 전체 통과 — `cargo fmt --check`(4크레이트), `./build.sh test`, `./build.sh test --target app --platform macos`(74 passed), `./scripts/build_test.sh`(56건), `./build.sh install --platform macos --mode release`(`/Applications/Weft.app` 원자적 교체·`codesign --verify --deep --strict` 통과·실행 PID `76870`), Android dev APK, iOS 빌드(`apps/ios/build/Debug-iphoneos/Weft.app`). 서버 재배포 완료: 로컬 `org.weft.server`(`0.1.0 (2df0a516)`, PID `78114`), `darkshire` `weft-server.service`(`active (running)`, PID `748284`). Android 연결 기기 `2412DPC0AG`(`rodin_global`) `app-debug.apk` 설치(`Success`). `LiveScreen` 200% 캡처 확인 후 에뮬레이터 종료 및 임시 파일 삭제 완료.
- **남은 쟁점**: Galaxy Fold(`SM_F966N`)는 중간에 Tailscale 오프라인 전환(`adb install` 정지 후 타임아웃)돼 실기기 설치 미완료(재연결 후 `adb install -r --user 0 apps/android/app/build/outputs/apk/debug/app-debug.apk` 필요). `origin/main` `push`는 소유자 별도 요청 시까지 보류. 실기기 확인 체크리스트: (1) `SM_F966N` Fold 펼침↔접힘 연속성·`커버 화면에서 앱 계속 사용` ON/OFF, (2) Omi 버튼 백그라운드 녹음 토글(`button_toggle_source=omi`/`phone_mic`, `recording_alerts` 알림 1탭·햅틱), (3) Android/macOS 3종 위젯 배치 및 대기열 요약·ETA, (4) macOS 로그인된 로컬 ACP CLI(`claude`/`codex`/`agy`/`opencode`/`custom`) 실호출, (5) `Permissions` 시스템 설정 딥링크·알림 권한 요청, (6) 캘린더 다중 계정 그룹핑·인라인 상세 및 긴 회의록 검색 점프.

---

## 8. 인계 방법 및 진행 기록

### 8.1 세션 인계 규칙

1. 실행 세션 시작 시 §3(확정·가정·제약), §4(읽을 문서·영향 코드), §7(작업 상태)을 먼저 읽는다. `WFD-1`–`WFD-13`은 모두 확정됐으므로 추가 확인 없이 바로 구현을 시작한다.
2. 작업을 시작(`진행`), 차단(`차단`), 완료(`완료`)할 때마다 같은 브랜치에서 §7의 상태·검증 근거·남은 쟁점과 §8.3 진행 기록을 갱신한다.
3. 문맥 압축 전·마일스톤마다 핵심 결정·변경 경로·다음 단계를 §8.2와 §8.3에 남겨 문서만으로 다음 세션이 즉시 이어받을 수 있게 한다.
4. 구현 중 Android 14/15 실기기 백그라운드 FGS나 Fold OS 동작에서 새 사실이 확인되면 본 문서와 [`docs/04-android-platform-notes.md`](04-android-platform-notes.md)·관련 스펙을 같은 브랜치에서 함께 갱신한다.

### 8.2 사이클별 독립 검수 기록

| 사이클 | 검수 입력본 | 선정 Top 3 (+추가 항목) | 사소한 즉시 수정 (미산입) | 반영 브랜치 / 검증 결과 |
|--------|-------------|-------------------------|---------------------------|-------------------------|
| Cycle 1 (`WF-12`) | `8060948` (Android 에뮬레이터·macOS 합성 HOME 스크린샷 + 코드 교차 검수) | **치명 0건**. Top 3: (1) [높음] macOS 토스트가 `Permissions` 하단 우측 `"Open System Settings"` 가림, (2) [높음] Android `LiveScreen` 대기 `OmiCard`/`Device settings`가 뷰포트 밖으로 밀림(`ScreensTest` 실패), (3) [중간] Android `ChoiceLine` 현재 값·설명 뭉침. 추가 3건: `SourceChip` 낱말 중간 개행, `acp.rs` `tool_call_update`/응답 상한 & macOS 인자 과다 마스킹, `build.sh` TOCTOU `pkill`/`codesign` & `MediumStatusWidgetView` 중복 | `SearchHighlight.kt` 미사용 `decodeRouteQueryArg`, `PermissionsScreen` `NOTIFICATIONS` 아이콘 `ic_bell` | `fb75341`, `d9c925a`, `7563174` (`ScreensTest#buttonSettingsCanBeOpenedFromDeviceScreen` 2.0x 통과, `--no-ff` 병합) |
| Cycle 2 (`WF-13`) | `7563174` (Android 에뮬레이터 `100%`/`200%`·검색·캘린더·버튼·권한, macOS `Permissions`/`ACP`/`History` 재캡처 + 코드 검수) | **치명 0건**. Top 3: (1) [높음] macOS 토스트가 `History` `List \| Calendar` 가림 & `Permissions` 탭 진입 자동 토스트, (2) [높음] Android `ConversationScreen` 검색 `imePadding` 누락, (3) [중간] `acp.rs` `messageId` 회전 상한 우회·`stdout` 줄 크기 무제한. 추가 2건: `HistoryCalendar` 색 스와치 범례, `SourceChip` `maxLines=2` & `ScreensTest#recordingWithADeviceShowsSegmentsAndStops` 스크롤 | `build.sh` `macos_other_pids` 제거, `scripts/build_test.sh` `$bin/kill` 제거, `prefs.rs` 비밀 플래그/임계값, `ConversationScreen` `↑`/`↓` 활성 상태 | `31545ff`, `47ea196`, `42ff352` (`--no-ff` 병합·`ScreensTest` 2/2 통과) |
| Cycle 3 (`WF-14`) | `42ff352` (Android 캘린더 범례·검색 IME·권한 FlowRow, macOS 무음 권한·하단 중앙 토스트·빈 목록 재캡처 + 코드 검수) | **치명 0건, 통과 (`WF-15` 진행 가능)**. 마무리: macOS `Refresh` 요약 토스트 덮어쓰기 방지, `settings-detail-scroll` `.pb(px(64.))` | `LiveScreen` 200% 캡처 확인(오캡처 보완) | `fix/2027-01-01-wf14-c3-polish` (`--no-ff` 병합) |

### 8.3 진행 기록

| 날짜 | 작업 | 요약 및 검증 근거 | 브랜치 |
|------|------|-------------------|--------|
| 2027-01-01 | 계획 수립 | `94b1cbe` 기준 코드 실측(`StatusWidget` 대기열 상태 상실, `Recorder.toggleRecording`→`widgetInputSource` 혼동 및 백그라운드 `PHONE_MIC` FGS 차단, Fold 펼침→접힘 `WindowAdaptiveInfo` 재동기화 부재·One UI 잠금 제약, `ButtonSettingsScreen` 레이아웃 문법 불일치, `LiveScreen` Fold 억지 2열, macOS `Memories`/`Tasks`/`Chat` 무피드백·에러 삼킴, `crates/server/src/acp.rs` macOS 미공유, `build.sh` macOS `install` 부재, 권한 통합 페이지·캘린더 계정 그룹핑·macOS 캘린더→목록 강제 전환·대화 내 검색 부재) 및 소유자 확정(`WFD-1`–`WFD-13`)을 반영해 `WF-01`–`WF-15` 계획 작성 및 가이드·스펙·목차 선교정 | `docs/2027-01-01-widgets-omi-fold-acp-search-plan` |
| 2027-01-01 | `WF-05` | `build.sh` `install --platform macos [--mode dev\|release]` 배선(`ditto` 스테이징→`osascript`/`pkill` 안전 종료→원자적 교체·롤백→`codesign --verify --deep --strict`), macOS `--device` 및 `install --platform ios` 거부, `WEFT_MACOS_INSTALL_DIR` 오버라이드, `scripts/build_test.sh` 계약 테스트 56건 통과, 스펙·매뉴얼 갱신(실제 `/Applications/Weft.app` 설치는 `WF-15`에서 수행) | `build/2027-01-01-wf05-macos-install` |
| 2027-01-01 | `WF-04` 완료 | `MainActivity.onConfigurationChanged` 틱 발행 + `rememberWindowAdaptiveInfo()`(`LocalWindowInfo`·`LocalConfiguration`·`WindowMetricsCalculator`·구성 변경/`ON_RESUME` 틱·힌지 경계 정제) + `wasTwoPane` `rememberSaveable` + `AdaptiveTwoPane` `paneStartInWindowDp` 캐시 리셋 + `useLiveTwoColumn(isListening)` 3단계 단일 시선 캔버스(`LiveScreen` 대기 `680dp` 단일 카드 / 녹음 중 Compact·Medium 상단 고정 제어 바 / Expanded·Compact Height 2열) + `docs/04` One UI 안내 + `AdaptiveLayoutTest` 갱신·전이 테스트 추가. `weft-ffi` 빌드 및 Android `:app:testDebugUnitTest`(158건 통과, 실패 0, 기존 스킵 2)·`:app:lintDebug`·`:app:assembleDebug` 통과 | `feat/2027-01-01-wf04-android-fold-live` |
| 2027-01-01 | `WF-06` 완료 | macOS `Page::Memories`/`Tasks`/`Chat` 빈 입력 포커스·인라인 오류·토스트, IME 조합 가드 `Enter` 제출, `let _ =` 오류 삼킴 제거, `state.rs` `Event::Thinking`/`Answer`/`AnswerFailed` 브리지 및 로딩/중복 전송 방지/LLM 미설정·정책 차단(`Disabled`/`DeviceOnly`/`PrivateOnly`) 배너·바로가기(`처리 구성`/`클라우드 모델`/`자체 서버`), 메모리 인라인 수정(`update_memory`), 태스크 제목·기한(`YYYY-MM-DD[ HH:MM]`, `내일 09:00`, `기한 해제`) 편집·정렬·기한 지남 표시, `source_conversation_id` 원본 대화 이동 보강 (`cargo fmt --check`, `cargo test` 60/60, `cargo clippy --all-targets -- -D warnings` 통과) | `feat/2027-01-01-wf06-macos-memories-tasks-chat` |
| 2027-01-01 | `WF-01` | 코어·FFI·서버 기반 완료: `Backend::Acp`(LLM 전용)·`button_toggle_source` 정규화(`"omi"`/`"phone_mic"`)·`acp_*` 설정 확장, `crates/core/src/search.rs` 유니코드·UTF-16 안전 매칭·스니펫 헬퍼, `crates/core/src/backend/acp.rs`(`acp` feature, `OpenCode`/`Custom` 셸 미사용·`PrivateOnly`/`DeviceOnly` Fail-Closed) 승격 및 `crates/server/src/acp.rs` 재사용 리팩터링, FFI 노출 및 최소 플랫폼 호환 반영(`weft-core` 392/2 ignored, `weft-ffi` 5, `weft-server` 89, `weft-macos` 51 통과) | `feat/2027-01-01-wf01-core-button-search-acp` |
| 2027-01-01 | `WF-03` macOS 완료 (`진행`) | macOS `WidgetSnapshot`/`QueueCounts`에 비민감 선택 필드 `progress_pct`(0–100 클램프)·`eta_seconds`(양수 초)·`from_progress`/`normalized` 추가 및 `Cow<'static, str>` 하위 호환 역직렬화, `main.rs` `widget_snapshot()`에 `queue_progress()` 연동·`refresh_data()` 원자적 갱신(최소 변경), `WeftWidgetBundle` 3종(`WeftStatusWidget` 대기열 요약 1줄+Medium 4칩 유지, `WeftQueueWidget` `.systemSmall`/`.systemMedium` 진행률 막대·ETA·보류 안내·`weft://open/queue`, `WeftQuickRecordWidget` `.systemSmall` 원탭 녹음+소스+정책 배지), `README.md`·`docs/specs/widget.md` 갱신 (`cargo fmt --check`, `cargo test` 61/61, `clippy -D warnings` 0경고, `WeftWidget.appex` 빌드·서명·검증 통과; Android 병합 후 `완료` 전환) | `feat/2027-01-01-wf03-macos-widgets` |
| 2027-01-01 | `WF-03` Android 완료 | `WidgetQueueState`/`widgetQueueState`로 코어 `queueProgress()` 비민감 지표(`active`/`queued`/`held`/`progressPct`/`etaSeconds`) 수집 + `StatusWidget` 4×1 우선순위 정비(소스 배지 유지 + 대기열 요약 1줄 최우선, 탭 시 `Routes.QUEUE`) + `MainActivity.resolveExternalRoute`에 `Routes.QUEUE` 허용 + `QueueWidget`(진행률 바·ETA·건수·보류 안내) 및 `QuickRecordWidget`(1×1/2×1 컴팩트, `PHONE_MIC` 포그라운드 시작 규칙 공유) 신설 + `AndroidManifest.xml` 등록·`ReminderReceiver` 부팅 갱신·한/영 문자열·단위/계측 테스트 갱신(macOS `WeftWidgetBundle` 3종 대기) | `feat/2027-01-01-wf03-android-widgets` |
| 2027-01-01 | `WF-07` 완료 | `SettingsTab::Acp` 신설 및 `처리 구성` `요약 생성(LLM)`·Fallback에 macOS 전용 `Backend::Acp` 추가(`PrivateOnly`/`DeviceOnly` 정책 잠금 안내·차단), 6종 프리셋(`Claude Code Haiku/Sonnet`, `Codex`, `Antigravity`, `OpenCode (ACP)`, `사용자 지정 ACP 커맨드`), 셸 미사용 `parse_acp_args`/`format_acp_args`·`validate_custom_command` 검증, `weft_core::backend::acp` 자동 진단+복사 가능 설치 명령, 비블로킹 `test_acp_llm`(비밀·인자 비노출), `chat_llm_blocker`/`processing_backend_gaps` 실진단 연동(`cargo fmt --check`, `cargo test` 63/63, `clippy -D warnings` 0경고) | `feat/2027-01-01-wf07-08-macos` |
| 2027-01-01 | `WF-08` macOS 완료 (`진행`) | `apps/macos/src/platform/permissions.rs` 신설(`AVAudioApplication` 마이크, `ble.rs`/`calendar.rs`/`system_audio.rs` 기존 헬퍼 재사용, `UNUserNotificationCenter` 번들 가드 비동기 조회·요청, 고정 `x-apple.systempreferences:` 딥링크), `SettingsTab::Permissions` `데이터 · 앱` 등록·탭 진입 자동 갱신·`새로고침`·`권한 요청`·`시스템 설정 열기`, `i18n.rs` 검사 대상 추가(Android 병합 후 `완료` 전환) | `feat/2027-01-01-wf07-08-macos` |
| 2027-01-01 | `WF-02` 완료 | 재현 테스트(`RecorderTest#toggleRecordingUsesButtonToggleSourceIndependentlyOfWidgetSource`) 선실패(`expected:<OMI> but was:<PHONE_MIC>`) 확인 후 `Recorder.toggleRecording()`을 `buttonToggleSource`로 분리, `RecordingService.start` `SecurityException` 방어, `Notifications.tapToRecord(PHONE_MIC)` `IMPORTANCE_HIGH` 전용 채널(`recording_alerts`) + 1탭 자동 시작, 실패 시 `Haptic.MEDIUM`·기기 햅틱 미발생 및 휴대폰 2회 진동 구분, `ButtonSettingsScreen` `CardScreen`+3 `Section`(`ChoiceLine` 1줄 설명·입력 소스 독립/Android 14/15 OS 제약 경고·`Actions` 기본값 복원), `hasDefaultButtonActions`/`resetButtonActions`에 `buttonToggleSource` 포함 (`RecorderTest` 12/12, 버튼 `ScreensTest`, `testDebugUnitTest` 163건·`lintDebug`·`assembleDebug` 통과) | `feat/2027-01-01-wf02-08-android` |
| 2027-01-01 | `WF-08` Android 완료 (`진행`) | `PermissionsScreen.kt` 신설(`Routes.PERMISSIONS`, `SettingsScreen` `데이터 · 앱` 및 2패인 임베드), 알림·블루투스(API≤30 위치 안내)·마이크·캘린더·배터리 최적화·정확한 알람 상태(`ON_RESUME` 자동 갱신)·필수/권장/선택 배지·직접 요청/시스템 설정 열기 + `isFoldableDevice()` 삼성 One UI `설정 → 디스플레이 → 커버 화면에서 앱 계속 사용` 안내 카드 및 디스플레이 설정 바로가기, 한/영 문자열, `docs/04` 정합, `ScreenLogicTest` API 30/35·폴더블 감지 테스트 통과(`testDebugUnitTest` 163건·`lintDebug`·`assembleDebug` 통과; macOS 병합 대기) | `feat/2027-01-01-wf02-08-android` |
| 2027-01-01 | `WF-09` macOS 완료 (`진행`) | `platform/calendar.rs` 계정 그룹핑·`N/M` 집계·전체 선택/해제(`group_calendars_by_source`/`account_selection_counts`/`toggle_account_calendars`) 및 인라인 상태 전이(`apply_calendar_date_click`/`apply_calendar_month_shift`) 추가, `SettingsTab::Calendar` 계정 헤더 토글, `Page::Calendar` 좌측 6주 유지 + 우측 `아젠다 ↔ 인라인 대화 상세` 및 `render_conversation_detail` 공용 헬퍼 추출·`Cmd+E` 인라인 유지(커밋 `5f1ae36`, Android 병합 후 `완료` 전환) | `feat/2027-01-01-wf09-10-macos` |
| 2027-01-01 | `WF-10` macOS 완료 (`진행`) | `search_nav.rs` 신설(`weft_core::search` 재사용, 인덱스·순환 점프·`N / M`·UTF-8 접두사 하이라이트 분할·`Cmd+F` 분기), `theme.rs` Catppuccin Latte/Mocha 검색 강조 토큰 AA 4.5:1 검증, `menus.rs`/`i18n.rs` `Find`/`FindInConversation`, `History` 목록 스니펫 강조 및 다중 토큰 검색, 상세·캘린더 인라인 고정 검색 바 + `Enter`/`Shift+Enter`/`Escape`/IME 가드 + `ScrollHandle` 자동 스크롤(Android 병합 후 `완료` 전환) | `feat/2027-01-01-wf09-10-macos` |
| 2027-01-01 | `WF-09` Android 완료 (`진행`) | `LocalCalendar.kt` `ACCOUNT_TYPE` 조회 및 `groupCalendarsByAccount`·`calendarGroupSelectionCount`·`toggleCalendarAccount`(일반→이름 있는 로컬→이름 없는 로컬 순 정렬), `HistoryCalendar.kt` `CalendarCheckboxList` `TriStateCheckbox` 계정 헤더+`N/M`+전체 선택/해제 토글(중복 계정명만 타입 병기), `CalendarSettingsScreen.kt` 원자적 그룹 저장, `HistoryScreen.kt`·`HistoryCalendar.kt` 1패인 복귀 시 보기·월/일·구간·스크롤 보존(`calendarListState` + `HistoryModel` 메모리 캐시, 권한 해제 시 즉시 폐기) 및 2패인 좌측 유지, 한/영 문자열·단위 테스트 추가(macOS 병합 대기) | `feat/2027-01-01-wf09-10-android` |
| 2027-01-01 | `WF-10` Android 완료 (`진행`) | `SearchHighlight.kt`로 코어 FFI `searchMatchRanges`/`searchCount`/`conversationSearchSnippet` 재사용(UTF-16 클램프·병합·`AnnotatedString` 강조·JVM 안전 라우트 인코딩/디코딩), `Theme.kt` Catppuccin AA 4.5:1 `searchHighlight`/`searchActiveHighlight` 토큰 및 `ThemeTest` 추가, `HistoryScreen.kt` 검색 시 목록 제목·스니펫 강조 및 2패인 쿼리 공유, `LibreOmiApp.kt` `Routes.conversation(id, query)` 및 Fold 전환 쿼리 보존, `ConversationScreen.kt` 상단 `ic_search` 검색 바·`N / M` 건수·`0 / 0` 안내·`이전(↑)`/`다음(↓)` 순환 점프·첫 매칭 자동 스크롤(제목·요약·마커·전사 원문 토글 정합), `LiveScreen.kt` `SegmentRow` 강조 지원, Lucide `ic_chevron_up`/`ic_chevron_down`·한/영 문자열·단위 테스트 추가(macOS 병합 대기) | `feat/2027-01-01-wf09-10-android` |
| 2027-01-01 | `WF-11` 완료 | `WF-01`–`WF-10` 구현 기준 문서·가이드·스펙·매뉴얼 최종 정합(`docs/22` 중복 줄 제거·커밋 SHA/테스트명 교정·`WF-01`–`WF-11` 완료, `docs/11`·`docs/18`·`docs/04`·`docs/specs/{widget,button-actions,processing-backends,calendar-view}.md`·`docs/manual/{macos,server}.md`·`README.md`·`SUMMARY.ko.md` 보정). 상대 링크 `checked_links=163 broken=0`, `wf_field_anomalies=0`, `README.md` 143줄(≤150) 확인 | `docs/2027-01-01-wf11-doc-alignment` |
| 2027-01-01 | `WF-12`–`WF-15` 완료 | 3회 독립 재귀 검수(Cycle 1–3 모두 치명 0건, 최종 통과) 및 `2df0a51` 기준 §6 전체 검증(`fmt`·`./build.sh test`·macOS test 74·`build_test.sh` 56건·`./build.sh install --platform macos --mode release`·Android dev APK·iOS 빌드) 통과. `/Applications/Weft.app`(PID `76870`)·로컬 `org.weft.server`(PID `78114`)·`darkshire` `weft-server.service`(PID `748284`)·Android `2412DPC0AG` 설치·재배포 완료(`SM_F966N`은 오프라인으로 미설치, 재연결 시 설치 명령 안내) | `docs/2027-01-01-wf15-complete` |
