# 19 — 전 플랫폼 완성도 보완 및 재귀적 검수·개선 루프 계획 (PL-nn)

이 문서는 `a324e1e`(2027-01-01)까지의 전 플랫폼 구현 결과물을 종합 점검·보완하고, **독립 검수 에이전트를 활용한 최소 3회의 재귀적 검수·개선 루프(Audit-Refine Loop)**를 거쳐 소유자가 직접 플레이하며 체감 품질을 판단할 수 있는 수준으로 끌어올리기 위한 독립 실행 계획서다.

별도 실행 세션은 이전 대화 맥락 없이 이 문서와 §5에 나열된 프로젝트 기준 문서만으로 전체 보완과 3회 이상 재귀 검수·구현을 끝까지 수행할 수 있어야 한다.

- 기준 커밋: `a324e1e` (2027-01-01)
- 상위 기준 문서: [`AGENTS.md`](../AGENTS.md), [`docs/08-dev-workflow.md`](08-dev-workflow.md), [`docs/11-ui-guide.md`](11-ui-guide.md), [`docs/14-server-ui-guide.md`](14-server-ui-guide.md), [`docs/18-desktop-ui-guide.md`](18-desktop-ui-guide.md)

---

## 1. 목표와 배경

기능 구현 마일스톤([`12`](12-native-rewrite-plan.md), [`15`](15-feature-expansion-plan.md), [`16`](16-operations-ux-plan.md), [`17`](17-macos-desktop-plan.md))을 거치며 코어·Android·macOS·자체 서버·WidgetKit의 핵심 기능과 Catppuccin(Latte/Mocha · Mauve) 디자인 시스템이 갖춰졌으나, 빠르게 누적된 기능 사이에는 다음과 같은 완성도 틈이 남아 있다.

1. **전 플랫폼 교차 점검 부재**: macOS `main.rs`(7,216줄)에 미번역 한국어 리터럴 467건(고유 431건)이 남아 있어 영어 모드 전환이 반쪽 상태이고, Light(Catppuccin Latte) 실스크린샷 검수, 비정상 종료 시 원음-대화 자동 재연결, Android 원음 보관/만료 정리 동등성, 서버 Web 3해상도·Light/Dark·200% 글자 크기 및 TUI 3해상도 시각 검수가 충분히 돌아가지 않았다.
2. **구현자 시야 편향**: 구현을 수행한 동일 문맥에서 화면과 동작을 보면 어색한 여백·정렬·문구·오류 경로·상호작용 틈을 놓치기 쉽다.
3. **체감 품질 중심의 재귀 개선 필요**: 기준선 보완을 마친 뒤 실제 빌드된 결과물(앱·스크린샷·프리뷰·테스트 출력)을 **독립 검수 에이전트**에 넘겨 **"가장 어색하거나 고쳐야 할 점 Top 3"**(가치 있는 추가 항목 및 사소한 즉시 수정 포함)를 뽑아 다시 구현·검증하는 사이클을 **최소 3회** 반복해, 소유자가 직접 사용해 볼 때 거슬리는 지점을 제거한다.

---

## 2. 범위와 제외 대상

### 2.1 포함 범위

| 영역 | 대상 경로 | 점검·보완 내용 |
|------|-----------|----------------|
| **코어 · FFI** | `crates/core/`, `crates/ffi/` | 비정상 종료 시 `.recovery_session.pcm`과 복구된 대화 간 자동 원음 연결, 중복 조각 방지 경계, 캘린더 요약 맥락·오디오 보존·삭제·MCP·백업 회귀 안정성 |
| **macOS 앱** | `apps/macos/src/` | `i18n.rs` 완전 한/영 전환(467건 한국어 리터럴 제거), Catppuccin **Latte(Light) / Mocha(Dark)** 양쪽 전 화면 실스크린샷 검수, `Live`/`History`/`Calendar`/`Memories`/`Tasks`/`Chat`/`Settings` 12탭/`About` 조작·포커스·줌(`Cmd+=`/`-`/`0`)·사이드바(`Ctrl+Z`) 점검, 실녹음→정지→재시작→`History` 전체·`▶ MM:SS` 구간 재생 E2E, `DQ-4`(글로벌 단축키)·`DQ-8`(화상회의 감지 배너) 설정 배선 확인 |
| **macOS 위젯** | `apps/macos/widget/`, `build.sh` | `WeftWidget.appex`의 `chronod` 캐시/위젯 갤러리 노출 원인 점검, 상태 변경 시 타임라인 리로드 연동 검토, 로컬 개발 서명 제약 시 정확한 사용자 안내 |
| **Android 앱** | `apps/android/` | `ConversationScreen.kt` `runCatching` 경고 4건 및 `values-ko/strings.xml` `settings_battery_hint` 포맷 경고 정리, 원음 없음 안내에 `보관 설정` 바로가기 추가(macOS 동등), Android 실시간 녹음 원음 보존 및 만료 정리(`sweep`) 경로 점검, Catppuccin Latte/Mocha 화면·위젯 시각 확인 |
| **자체 서버 (TUI · Web)** | `crates/server/src/`, `crates/server/web/` | Web 관리 화면(`admin.html`, `admin.js`) `scripts/admin_preview.py` 기반 360/800/1280px × Light/Dark × 글자 200% 렌더링·키보드 포커스·대비 점검, TUI(`tui.rs`) `60×16`/`80×24`/`120×40`·`NO_COLOR`·6탭 점검, 공용 모델 디렉터리(`~/.local/share/weft/models`) 연동 실확인 |
| **문서 · 가이드** | `docs/11`, `docs/14`, `docs/18`, `docs/specs/`, `docs/manual/`, `README.md`, `SUMMARY.ko.md` | UI/UX 변경 시 공통 가이드라인 선교정, 코드·문서 불일치 해소 |

### 2.2 제외 대상 (이 계획에서 하지 않음)

- **`sherpa-onnx` 버전 변경**: `OQ-7` 확정(정식 릴리스 `> v2.0.4` 대기) 및 `AGENTS.md` §2 금지 규칙 준수.
- **유료 Apple Developer 등록·공증·`.dmg` 패키징**: `DQ-6` 확정(로컬 개발 서명 유지).
- **`v*` 태그, GitHub Release, Play 게시, 무단 `git push`**: 소유자가 별도 요청할 때만 수행(`AGENTS.md` §2).
- **Omi 펌웨어 업그레이드(`C-3`) 및 클라우드 API 키·토큰·개인 전사문 취급**: 실기기 수동 조작·비밀값 커밋 금지.
- **`DQ-1`(M4 Pro 2차 로컬 STT 실측) · `DQ-2`(한국어 화자 분리 평가셋 실측)**: 소유자 평가셋 확보 전까지 현행 기본값(`TinyASR` + 수동 `화자 이름 사전`) 유지.
- **iOS 셸(`apps/ios`) 기능 확장**: 기존 계약대로 빌드 가능 상태만 유지.

---

## 3. 제약, 확정 사항, 가정 및 미결 사항

### 3.1 절대 제약 (`AGENTS.md` 승계)

- **가이드라인 우선**: 화면·조작·용어·색상·레이아웃을 바꿀 때는 반드시 [`docs/11-ui-guide.md`](11-ui-guide.md)·[`docs/14-server-ui-guide.md`](14-server-ui-guide.md)·[`docs/18-desktop-ui-guide.md`](18-desktop-ui-guide.md)를 먼저 교정한 뒤 전 플랫폼에 동등 적용한다. 불가피한 플랫폼 차이는 가이드에 사유와 대안을 적는다.
- **코어 경계**: 업무 규칙은 `crates/core`에 두고, 코어는 UI·플랫폼 API를 호출하지 않는다([`03-architecture.md`](03-architecture.md) §1). `crates/core` `unsafe_code = "forbid"`, `apps/macos` `unsafe_code = "deny"`.
- **Android 다국어 동기화**: 문자열은 `values/strings.xml`과 `values-ko/strings.xml`에 반드시 함께 넣는다.
- **테스트 보호**: 테스트를 삭제·건너뛰기·약화해 통과시키지 않는다.
- **Git 병합 규칙**: `main` 직접 커밋·ff·squash·fixup·force push 금지. 모든 작업 브랜치는 [`docs/08-dev-workflow.md`](08-dev-workflow.md) §2.4의 4단계(`B` 기록 → rebase·검증 `T` → 조상/단일 작업 확인 → `--no-ff` + `HEAD^1`/`HEAD^2` 확인)로 하나씩 병합한다. `push`는 명시 요청 시에만 한다.
- **개인정보 보호**: 라이브 `~/Library/Application Support/Weft/weft.db`의 전사 원문은 출력·로그·커밋에 남기지 않는다(메타데이터·건수만 확인). 임시 스크린샷(`/tmp/*.png`)은 검수 후 즉시 삭제한다.

### 3.2 확정 사항 (소유자 결정 반영)

| ID | 확정 내용 | 근거 |
|----|-----------|------|
| PD-1 | 전 플랫폼 **Catppuccin Latte(라이트) / Mocha(다크) · Mauve 보라 강조** 팔레트 유지(WCAG AA 4.5:1, `ThemeTest` 검증) | `0673a33`, `docs/11`·`14`·`18` |
| PD-2 | 원본 오디오 보관 기본값 **`Keep7Days`**(5단계: 즉시 삭제/1일/7일/30일/직접 삭제 + 대화 Pin 예외), 기록 상세 전용 오디오 재생 바 + `▶ MM:SS` 구간 시크 | `0673a33`, `a324e1e`, `specs/meeting-session.md` |
| PD-3 | macOS 2단 접이식 사이드바(`Ctrl+Z`, `Cmd+Z` Undo 보존), 계정 없음(하단 사용자 UI 금지) | `dc7c028`, `6a65fe1` |
| PD-4 | 재귀 검수·개선 루프는 **최소 3회 사이클**을 수행한다. 매 사이클마다 독립 검수 에이전트가 실제 결과물을 입력받아 **가장 어색하거나 이상한 점 Top 3**를 선정해 요건화·구현한다 | 2027-01-01 소유자 지시 |
| PD-5 | 검수 결과 3개 외에 보완 가치가 명확한 항목은 **3개 초과 반영을 허용**하고, 사소한 수정(오타·컴파일 경고·1줄 정렬 등)은 **가지수에 세지 않고 바로 반영**한다 | 2027-01-01 소유자 지시 |
| PD-6 | `OQ-7`(sherpa-onnx 대기), `DQ-6`(로컬 개발 서명), `DQ-1`–`DQ-8`, `OQ-1`–`OQ-8`, `FQ-5`–`FQ-7` 기존 확정값 유지 | [`SUMMARY.ko.md`](../SUMMARY.ko.md) §3 |

### 3.3 가정 (별도 반대가 없으면 실행 세션이 따르는 기본안)

| ID | 가정 내용 | 근거 / 위험 완화 |
|----|-----------|------------------|
| PA-1 | 매 사이클 검수는 구현 문맥과 분리된 **별도 서브에이전트(`invoke_subagent`)**가 수행한다 | 자기 작업 합리화 편향을 줄이고 실제 사용자 시각에서 어색한 점을 도출 |
| PA-2 | 최종 사이클 완료 후 macOS `/Applications/Weft.app`과 연결된 Android 기기(`adb devices` 확인 시)에 최신 빌드를 설치해 소유자가 즉시 플레이할 수 있게 한다 | 원격 서버(`darkshire`/`lordaeron`) SSH 재배포는 별도 승인(PQ-1) 없이는 건드리지 않음 |
| PA-3 | `apps/macos/src/main.rs`(7,216줄) 뷰 모듈 분할은 동작 변경과 섞지 않고, 필요 시 별도 리팩터링 브랜치로 분리하거나 검수 우선순위에 따라 판단한다 | 대규모 리팩터링으로 인한 기능 회귀 방지 |
| PA-4 | `WeftWidget.appex`가 macOS 27 `chronod`의 비-Apple/로컬 서명 정책 때문에 위젯 갤러리 캐시에서 제외되는 것이 OS 제약으로 확인되면, 코드/entitlement 한계와 대안(메뉴 막대 위젯 또는 Xcode 무료 Apple Development 서명 절차)을 문서와 UI에 정직하게 명시한다 | OS 서명 정책 우회 금지(`AGENTS.md`·안전 지침) |

### 3.4 미결 사항 (소유자 확인 필요)

| ID | 질문 | 기본안(미답변 시) | 영향 작업 |
|----|------|-------------------|-----------|
| PQ-1 | 보완 루프 완료 후 `darkshire`(Linux)와 `lordaeron`(macOS)의 `weft-server` 바이너리도 재빌드·재배포할까요, 아니면 로컬 코드·테스트 검증까지만 할까요? | 로컬 코드·테스트·프리뷰 검증만 수행(원격 SSH 재배포 보류) | PL-05, PL-10 |
| PQ-2 | Android 실기기(`adb exec-out screencap`) 화면 캡처도 검수 에이전트 입력에 포함할까요, 아니면 macOS 실스크린샷 + Server Web/TUI + Android 단위/린트 위주로 검수할까요? | `adb` 기기 연결 시 대표 화면 캡처 포함, 미연결 시 빌드·테스트·린트로 대체 | PL-04, PL-07–PL-09 |
| PQ-3 | 3회 사이클을 모두 마친 뒤 `main` 로컬 병합까지만 하고 소유자 플레이 후 `push`할까요, 아니면 실행 세션 종료 시 `origin/main`에 바로 `push`할까요? | 로컬 `main` 병합까지만 수행(`push`는 소유자 별도 요청 시) | PL-10 |

---

## 4. 재귀적 검수·개선 루프 프로토콜 (Audit-Refine Loop)

Phase 0 기준선 보완(`PL-01`–`PL-06`)이 끝나면 아래 프로토콜로 **최소 3회(`Cycle 1` → `Cycle 2` → `Cycle 3`)** 반복한다. 3회차 검수 결과에서도 치명적 결함(크래시·데이터 유실·심각한 레이아웃 깨짐·대비 실패)이 남으면 `Cycle 4`를 추가한다.

```mermaid
flowchart LR
    P0["Phase 0: 기준선 보완 (PL-01..06)"] --> C1E["Cycle 1 입력본 수집"]
    C1E --> C1A["독립 검수 에이전트: Top 3(+추가/사소) 도출"]
    C1A --> C1I["가이드 선교정 -> 구현 -> 검증 -> --no-ff 병합"]
    C1I --> C2E["Cycle 2 입력본 수집"]
    C2E --> C2A["독립 검수 에이전트: Top 3(+추가/사소) 도출"]
    C2A --> C2I["가이드 선교정 -> 구현 -> 검증 -> --no-ff 병합"]
    C2I --> C3E["Cycle 3 입력본 수집"]
    C3E --> C3A["독립 검수 에이전트: Top 3(+추가/사소) 도출"]
    C3A --> C3I["가이드 선교정 -> 구현 -> 검증 -> --no-ff 병합"]
    C3I --> PLAY["PL-10: 최종 설치 및 소유자 플레이 준비"]
```

### 4.1 매 사이클 입력본(Evidence Bundle) 수집 규격

구현 세션은 검수 에이전트를 호출하기 전에 아래 실증 자료를 수집해 임시 경로(예: `/tmp/weft-audit-c<N>/`)에 모은다(검수 완료 후 삭제).

1. **macOS 실앱 스크린샷 (Dark Mocha + Light Latte)**:
   - `Live`(대기/소스 선택), `History`(목록 + 상세 원음 있음/없음), `Calendar`, `Memories`, `Tasks`, `Chat`, `Settings` 주요 탭(`처리 구성`, `일반·오디오 보관`, `온디바이스 모델`, `로컬 캘린더`, `대기열`, `Markdown 노트`, `MCP 서버`), `About`, 사이드바 접힘(`Ctrl+Z`), 120% 확대(`Cmd+=`), **English 모드 대표 화면 2종**.
   - 실제 녹음 → 정지 → 앱 재시작 → 원음 생존 및 `afplay` 시크 재생 확인 로그.
2. **Server Web · TUI 결과물**:
   - `python3 scripts/admin_preview.py` 기반 Web 관리 화면 렌더링 확인(`360px` / `800px` / `1280px` × Light/Dark × 글자 200%, `state=ready|empty|busy|broken`).
   - `cargo test -p weft-server`의 TUI 3해상도(`60×16`, `80×24`, `120×40`) 및 `web` 테스트 출력 요약.
3. **Android 결과물**:
   - `./build.sh test --target app --platform android` 결과(`ThemeTest`·`lintDebug`·컴파일 경고 0건 여부).
   - `PQ-2` 허용 및 `adb` 연결 시 주요 화면 캡처(`Live`, `History`, `Conversation` 원음 재생 바, `Settings`).
4. **코드·문서 요약**: 직전 사이클 변경 파일 목록(`git diff --stat`)과 전체 테스트 요약.

### 4.2 독립 검수 에이전트 프롬프트 계약

- 반드시 구현 담당자와 문맥이 분리된 새 서브에이전트(`invoke_subagent`, 예: Role `"Cycle N Independent QA Auditor"`)를 띄운다.
- 검수 에이전트에게 아래 기준으로 냉정하게 평가하도록 지시한다:
  1. **시각·레이아웃 완성도**: Catppuccin Latte/Mocha 일관성, 대비(4.5:1), 테두리 중첩(`No Border Soup`), 오른쪽 끝 줄바꿈·잘림, 정렬, 다국어(한/영) 혼재 여부.
  2. **사용자 조작 흐름**: 누락된 피드백·오류 안내·빈 상태·키보드 포커스·단축키·접근성.
  3. **교차 플랫폼 동등성**: macOS·Android·Server 간 용어·정책·기능 불일치.
  4. **실기능 신뢰성**: 녹음→원음 보관→재시작→구간 재생, 대기열/MCP/Vault/캘린더/위젯 동작 경계.
- **필수 반환 형식**:
  - **Top 3 가장 어색하거나 고쳐야 할 점** (각 항목: `제목`, `대상 플랫폼/파일`, `근거(스크린샷/로그)`, `왜 어색한지`, `목표 완료 조건`).
  - **추가 반영 권장 항목 (3개 초과, 선택)**: 명백히 가치가 크면 사유와 함께 추가.
  - **사소한 즉시 수정 (가지수 미산입)**: 오타·경고·1줄 여백/정렬 등 바로 고칠 목록.
  - **금지**: 제외 대상(`sherpa-onnx` 등) 제안, 근거 없는 추상 평론, 이미 해결된 이슈 재지적.

### 4.3 사이클 반영 및 기록 규칙

1. 검수 결과를 이 문서 §9.2(사이클별 검수 기록표)에 기록한다.
2. UI 변경이 포함되면 **먼저** `docs/11`·`14`·`18` 가이드를 교정한다.
3. Top 3 + 채택된 추가 항목 + 사소한 수정을 구현하고 전 플랫폼 회귀 검증(§7)을 통과시킨다.
4. 사이클당 1개(또는 논리 단위별) 브랜치로 `docs/08-dev-workflow.md` §2.4의 4단계 `--no-ff` 병합을 수행하고 §8 작업 상태와 §9.3 진행 기록을 갱신한다.
5. 임시 스크린샷(`/tmp/weft-audit-*`)을 삭제하고 다음 사이클로 넘어간다.

---

## 5. 읽을 문서와 영향받는 코드

### 5.1 실행 세션이 먼저 읽을 문서

| 순서 | 문서 | 목적 |
|------|------|------|
| 1 | [`AGENTS.md`](../AGENTS.md) | 전역 규칙, 금지 사항, 검증 명령, 가이드라인 우선 원칙 |
| 2 | [`docs/19-polish-and-audit-loop-plan.md`](19-polish-and-audit-loop-plan.md) (본 문서) | 보완 범위, 작업 목록, 3사이클 재귀 검수 프로토콜 |
| 3 | [`docs/08-dev-workflow.md`](08-dev-workflow.md) | 브랜치·커밋·4단계 `--no-ff` 병합 절차 |
| 4 | [`docs/11-ui-guide.md`](11-ui-guide.md), [`docs/14-server-ui-guide.md`](14-server-ui-guide.md), [`docs/18-desktop-ui-guide.md`](18-desktop-ui-guide.md) | Catppuccin Latte/Mocha · Mauve 토큰 및 전 플랫폼 UI 기준 |
| 5 | [`docs/17-macos-desktop-plan.md`](17-macos-desktop-plan.md) §8·§9.3, [`SUMMARY.ko.md`](../SUMMARY.ko.md) | 기존 확정 결정(`DQ-*`, `OQ-*`)과 직전 상태 확인 |
| 6 | 작업별 스펙(`docs/specs/meeting-session.md`, `processing-backends.md`, `macos-audio-ble.md`, `server.md`, `widget.md`, `mcp.md`, `build-entrypoint.md`) | 해당 모듈 수정 시 동작 계약 확인 |

### 5.2 주요 영향 코드

- **Core / FFI**: `crates/core/src/engine/mod.rs`, `crates/core/src/engine/jobs.rs`, `crates/core/src/engine/tests.rs`, `crates/core/src/session.rs`, `crates/core/src/insights.rs`, `crates/core/src/settings.rs`, `crates/ffi/src/lib.rs`
- **macOS**: `apps/macos/src/main.rs`, `apps/macos/src/i18n.rs`, `apps/macos/src/theme.rs`, `apps/macos/src/ui/components.rs`, `apps/macos/src/ui/about.rs`, `apps/macos/src/platform/retention.rs`, `apps/macos/src/platform/audio_player.rs`, `apps/macos/src/platform/widget_bridge.rs`, `apps/macos/widget/WeftWidget.swift`, `apps/macos/widget/Info.plist`, `apps/macos/widget/WeftWidget.local.entitlements`, `build.sh`
- **Android**: `apps/android/app/src/main/kotlin/org/libreomi/app/ui/ConversationScreen.kt`, `Theme.kt`, `ProcessingScreen.kt`, `SettingsScreen.kt`, `apps/android/app/src/main/kotlin/org/libreomi/app/recording/`(원음 보관·만료 정리 확인), `apps/android/app/src/main/res/values/strings.xml`, `values-ko/strings.xml`, `values*/colors.xml`
- **Server**: `crates/server/src/tui.rs`, `crates/server/src/web.rs`, `crates/server/web/admin.html`, `crates/server/web/admin.js`, `crates/server/src/models.rs`, `crates/server/src/infer.rs`

---

## 6. 수용 기준 (PAC-1–PAC-8)

| ID | 수용 기준 | 확인 방법 |
|----|-----------|-----------|
| PAC-1 | macOS 실시간 녹음(`MicOnly`/`SystemOnly`/`MicAndSystem`) 종료 후 앱을 재시작해도 `recordings/<conv_id>.wav`와 `retained_audio:<id>`가 보존되고, `History`에서 전체 재생 및 개별 `▶ MM:SS` 시크 재생이 동작한다. 비정상 종료 시에도 `.recovery_session.meta`로 원음이 복구·연결된다 | 단위 테스트 + 실앱 녹음·재시작·`afplay` 시크 검증 |
| PAC-2 | macOS 앱 표시 언어를 `English`로 전환하면 메뉴·사이드바·모든 화면 본문·설정 탭·토스트에 한국어 리터럴이 혼재하지 않는다(`i18n.rs` 한/영 패리티 테스트 통과) | `weft-macos` 단위 테스트 + English 모드 실스크린샷 |
| PAC-3 | Catppuccin **Latte(Light)**와 **Mocha(Dark)** 양쪽에서 macOS·Android·Server Web 모두 WCAG AA 대비(4.5:1)·테두리 중첩 금지·오른쪽 끝 줄바꿈·확대/축소(`Cmd+=`/`-`/`0` 또는 200%)·키보드 포커스가 깨지지 않는다 | Android `ThemeTest`, macOS Light/Dark 실스크린샷, Server `admin_preview.py` 3해상도 점검 |
| PAC-4 | Android `ConversationScreen` 원음/구간 재생 바에 `보관 설정` 바로가기가 연결되고 Kotlin/리소스 컴파일 경고가 해소되며, Android 녹음 원음 보관·만료 정리 정책이 macOS·Core와 일치한다 | `./build.sh test --target app --platform android` 0경고·통과 + APK 빌드 |
| PAC-5 | Server TUI(`60×16`/`80×24`/`120×40`, `NO_COLOR`)와 Web(`360`/`800`/`1280px`, Light/Dark, 200% 글자)이 `docs/14-server-ui-guide.md` 기준을 충족하고 공용 모델 디렉터리 참조가 정상 동작한다 | `./build.sh test --target server` + `admin_preview.py` 점검 |
| PAC-6 | `WeftWidget.appex`의 번들링·서명·상태 동기화·`chronod` 동작 원인과 한계(또는 해결책)가 실측 근거와 함께 검증·문서화된다 | `./scripts/build_test.sh` + `codesign --verify --deep --strict` + `pluginkit`/`chronod` 로그 확인 |
| PAC-7 | **독립 검수 에이전트 기반 재귀 검수·개선 사이클이 최소 3회 완료**되고, 매 사이클의 Top 3(+추가/사소) 도출·구현·검증 근거가 §9.2와 §9.3에 남는다 | 본 문서 §9.2·§9.3 기록 및 Git `--no-ff` 이력 |
| PAC-8 | 최종 산출물(`/Applications/Weft.app` 및 연결 시 Android 3대)이 설치되어 소유자가 즉시 플레이할 수 있고, `./build.sh test` 전체 및 `./scripts/build_test.sh`가 통과한다 | 전체 테스트 명령 출력 + 설치 확인 |

---

## 7. 회귀 검증 방법

매 마일스톤(Phase 0 및 Cycle 1–3) 병합 전 아래 검증을 변경 범위에 맞춰 실행한다(최종 `PL-10` 직전에는 **전체** 실행).

```bash
# 1. Rust 포맷 검사 (vendor/tinyasr 제외)
cargo fmt --check -p weft-core -p weft-ffi -p weft-macos -p weft-server

# 2. 전체 코어 · FFI · macOS · 서버 · Android 단위 테스트 및 린트
./build.sh test
./build.sh test --target app --platform macos
./scripts/build_test.sh

# 3. 실제 TinyASR 모델 통합 테스트 (로컬 모델 보유 시)
TINYASR_MODELS_DIR="$HOME/.local/share/weft/models" \
  cargo test --locked -p weft-core --test tinyasr_models -- --ignored --nocapture

# 4. macOS 릴리스 번들 + WidgetKit 서명 검증
./build.sh build --platform macos --mode release
codesign --verify --deep --strict target/macos/Weft.app

# 5. Android APK 빌드
./build.sh build --target app --platform android --mode dev

# 6. 서버 Web 프리뷰(360/800/1280px, Light/Dark, 200% 글자 확인)
python3 scripts/admin_preview.py
```

---

## 8. 구현 순서, 의존 관계 및 작업 목록 (`PL-01`–`PL-10`)

```mermaid
flowchart TD
    PL01["PL-01: 원음 E2E·크래시 메타 연결"] --> PL07["PL-07: Cycle 1 검수·개선"]
    PL02["PL-02: macOS i18n 완전 전환"] --> PL07
    PL03["PL-03: macOS DQ-4/8·Light/Dark·Widget 점검"] --> PL07
    PL04["PL-04: Android 경고·보관경로·원음재생 보완"] --> PL07
    PL05["PL-05: Server TUI/Web 시각·접근성 점검"] --> PL07
    PL06["PL-06: 문서·가이드 정합성 대조"] --> PL07
    PL07 --> PL08["PL-08: Cycle 2 검수·개선"]
    PL08 --> PL09["PL-09: Cycle 3 검수·개선"]
    PL09 --> PL10["PL-10: 최종 설치 및 플레이 체크리스트"]
```

> Phase 0의 `PL-01`–`PL-05`는 수정 파일이 겹치지 않는 범위(`crates/core`, `apps/macos`, `apps/android`, `crates/server`)에서 필요 시 worktree를 나눠 병렬 위임할 수 있으나, **병합은 반드시 메인 세션이 의존 순서대로 1건씩 `--no-ff` 수행**한다(`AGENTS.md` §2).

### Phase 0 — 기준선 전수 보완

#### PL-01 — 코어·macOS 비정상 종료 원음 연결 및 실녹음→재시작→재생 E2E 검증
- **선행**: 없음
- **상태**: `완료` (단위/회귀 검증 완료; 실앱 3모드 녹음→재시작 E2E는 `PL-03` 재빌드 후 Cycle 1 입력본 수집 시 실측)
- **범위**:
  - `apps/macos/src/main.rs` 녹음 시작 시 `.recovery_session.meta`(`conversation_id`, `started_at_ms`)를 기록하고, 비정상 종료 후 재시작 시 `recover_interrupted_recording`이 이미 `Engine::open::recover()`가 저장한 동일 `conversation_id` 대화에 `.recovery_session.pcm`을 자동 WAV 연결(`retained_audio:<id>`)하도록 보강한다.
  - `MicOnly`/`SystemOnly`/`MicAndSystem` 녹음 종료 → 앱 재시작 → `History`에서 원음 생존·전체 재생·`▶ MM:SS` 구간 시크 재생(앞 무음 포함)을 E2E 검증한다.
- **완료 조건**: PAC-1 충족, 크래시 복구 원음 연결 단위 테스트 추가 및 통과.
- **검증 근거**: `apps/macos/src/platform/retention.rs`(`RecoveryMeta`/`RecoveryOutcome`/`recover_interrupted_session` 추가 및 `remove_dir_all` 테스트 누수 수정), `apps/macos/src/main.rs`(시작·`conversation_id` 확보 시 `.recovery_session.meta` 기록, 정상 종료·시작 실패 시 `remove_recovery_files`, 복구 후 원음 자동 연결·당해 시작 sweep 보호, 복구 배너 `지금 전사하기` 시 보관 정책 준수), `crates/core/src/engine/tests.rs`(`.recovery_session.meta` 보존 검증 추가). `cargo clippy --locked -p weft-core -p weft-macos --all-targets -- -D warnings` 0경고, `weft-core` 332/332 통과(1 ignored), `weft-macos` 27/27 통과, `afplay -v 0 -t 0.3` rc=0.
- **남은 쟁점**: 실제 마이크·시스템 소리 캡처 3모드 녹음→재시작→구간 시크 재생 E2E는 `PL-02`/`PL-03` 반영 릴리스 번들 설치 직후 Cycle 1(`PL-07`)에서 실측 예정.

#### PL-02 — macOS `i18n.rs` 완전 한/영 전환 및 English 모드 시각 검증
- **선행**: 없음
- **상태**: `완료`
- **범위**:
  - `apps/macos/src/main.rs`에 하드코딩된 한국어 UI 리터럴(현재 467건/431고유)을 `apps/macos/src/i18n.rs` 키(또는 한/영 헬퍼)로 전환한다.
  - `i18n::tests::korean_and_english_strings_have_full_parity_and_no_blanks` 유지·확장.
  - 앱 언어를 `English`로 전환한 실스크린샷(`Live`, `History`, `Settings` 대표 탭)으로 한국어 잔존 0건을 확인한다.
- **완료 조건**: PAC-2 충족, `weft-macos` `clippy -D warnings` 0경고 및 테스트 통과.
- **검증 근거**: `main.rs` 463건(고유 427건) 전량 `i18n::tr`/`match lang` 전환, `tinyasr_catalog.rs` 40팩 영문 필드 추가, `menus.rs`·`menubar.rs`·`state.rs`(`EngineErrorNotice`)·`window.rs`·`TextInput::set_placeholder` 실시간 전환, 정적 회귀 방지 테스트(`no_untranslated_korean_literals_in_macos_ui_sources`) 추가. `weft-macos` `clippy -D warnings` 0경고, 28/28 통과. 격리 `HOME` 실스크린샷(`Live`, `History`, `Settings`)에서 한국어 혼재 0건 확인.
- **남은 쟁점**: 빈 DB + English OS 환경에서 `Live` 모델 미설치 배너가 기본값으로 Korean 모델을 안내하는 세부 UX는 Cycle 1(`PL-07`)에서 검수.

#### PL-03 — macOS `DQ-4`/`DQ-8` 설정 배선, Light/Dark 테마 및 `WeftWidget.appex` 심층 점검
- **선행**: 없음 (`PL-02`와 `apps/macos/src/main.rs` 수정 충돌 주의 — 순차 진행 권장)
- **상태**: `완료`
- **범위**:
  - `DQ-4`(글로벌 단축키 설정 토글, 기본 꺼짐)와 `DQ-8`(화상회의 앱 마이크 활성화 감지 배너 설정 토글, 기본 꺼짐)의 설정 저장·UI 배선 여부를 확인하고 누락 시 보완한다.
  - macOS 시스템 라이트/다크 모드 전환 시 Catppuccin **Latte(Light)**와 **Mocha(Dark)** 전 화면 실스크린샷 대비·가독성 점검(사이드바·세그먼트·토글·입력란·플레이어 바).
  - `WeftWidget.appex`의 `chronod` 캐시 동작(`isApple? false` 로그) 원인을 점검하고, `widget_state.json` 갱신 시 타임라인 리로드 연동 가능성 및 로컬 서명 제약·대안을 검증·문서화한다.
- **완료 조건**: PAC-3(macOS 부분), PAC-6 충족.
- **검증 근거**: `SettingsTab::General`에 `DQ-4`(`macos_global_shortcuts_enabled`, 기본 false)·`DQ-8`(`macos_meeting_detection_banner_enabled`, 기본 false) 토글 저장 및 정직한 동작 범위 설명, `WeftWidget` 상태 안내 행 추가. `menubar.rs`·`WeftWidget.swift`에 `app_language` 선택 필드 전달 추가(`swiftc -typecheck` 통과). `state.rs` `shared_models_dir()`에 `XDG_DATA_HOME` `is_absolute()` 검사 추가. `chronod` 로그 실측: 정상 동작 3rd-party 위젯(`com.steipete.codexbar.widget`)은 `Developer ID`/`Apple Root CA`/`TeamIdentifier` 보유, 로컬 Ad-hoc `org.weft.app.widget`은 `pluginkit` 등록되나 `purging instead because we shouldn't cache it ... isApple? false`로 제외됨(`DQ-6`·`PA-4`). `clippy -D warnings` 0경고, `weft-macos` 29/29 통과, `./build.sh build --platform macos --mode release` 및 `codesign --verify --deep --strict` 통과. `-NSRequiresAquaSystemAppearance YES`(Latte) 및 Mocha 실스크린샷 확인.
- **남은 쟁점**: 전역 단축키 리스너(Accessibility)와 CoreAudio 화상회의 마이크 점유 모니터 런타임은 후속 범위(`docs/18`·UI에 명시). 전 화면 다수 탭 실스크린샷은 Cycle 1(`PL-07`) 입력본에서 독립 검수.

#### PL-04 — Android 컴파일 경고 정리, 원음 재생 바 보완 및 원음 보관·만료 경로 점검
- **선행**: 없음
- **상태**: `완료`
- **범위**:
  - `ConversationScreen.kt`의 `runCatching` 미사용 반환값 경고 4건과 `values-ko/strings.xml`의 `settings_battery_hint` 포맷 경고를 해소한다.
  - `ConversationScreen.kt` 원음 없음 안내 카드에 `보관 설정` 바로가기(처리 구성 화면 이동)를 추가해 macOS와 동등하게 맞춘다(한/영 문자열 동시 추가).
  - Android 녹음(`PhoneMic`·Omi)의 원음 보관(`Keep7Days` 기본)과 만료 자동 정리(`sweep`, `Pin` 보호 제외)가 실제 동작하는지 코드·단위 테스트로 검증하고 누락이 있으면 보완한다.
  - `ThemeTest` 및 (연결 시 `adb screencap`으로) Catppuccin Latte/Mocha 화면 확인.
- **완료 조건**: PAC-3(Android 부분), PAC-4 충족, `./build.sh test --target app --platform android` 0경고·통과.
- **검증 근거**: `ConversationScreen.kt`(4건 `runCatching` → `releaseMediaPlayer`/`try-catch`, 원음 없음 안내 `NoticeCard` + `보관 설정`→`Routes.PROCESSING`), `NotesScreen.kt`·`DeviceOverviewTest.kt` 추가 경고 해소, `values*/strings.xml`(`settings_battery_hint` `formatted="false"` 및 `conversation_audio_retention_settings` 한/영 추가), `ProcessingScreen.kt`(`AudioRetentionSection` 최상위 분리), `AudioRetention.kt`+`AppGraph.kt`(포그라운드 유휴 시 만료 정리 및 Pin·미전사 녹음·dotfile 보호). 코어 보완(`fix/2027-01-01-core-retained-wav`): `transcribed()` 내 `retained_audio:{id}` 저장을 `delete_recording` 트랜잭션 안으로 통합하고 스필 `.rec`를 재생 가능한 `.wav`로 변환 보관(`retained_audio_path`에 `"rec"` 폴백 추가). Android 단위 테스트 `122`건 통과(`skipped=2`, `ThemeTest` 2/2, `AudioRetentionTest` 3/3), `compileDebugKotlin`/`UnitTest` 경고 0건, `lintDebug` 오류 0건(기존 비차단 경고 31건), dev APK 빌드 통과, `weft-core` 332/332 통과(1 ignored) 및 `clippy -D warnings` 0경고.
- **남은 쟁점**: (1) `crates/core`의 비스필 실시간 녹음(`Link::Ready` 정상 종료)은 아직 코어에서 원음 WAV를 별도 저장하지 않음(macOS는 `.recovery_session.pcm`으로 보관하나 Android는 미보유 — Cycle 1 검토 대상). (2) `adb` 실기기 캡처는 `PQ-2` 기본안·안전 규칙상 Cycle 1/최종 설치 시점 확인.

#### PL-05 — Server TUI/Web 시각·접근성·공용 모델 디렉터리 전수 점검
- **선행**: 없음
- **상태**: `완료`
- **범위**:
  - `scripts/admin_preview.py`로 Web 관리 화면(`admin.html`, `admin.js`)을 `360px` / `800px` / `1280px` × Catppuccin **Latte(Light) / Mocha(Dark)** × 글자 200% × `state=ready|empty|busy|broken`에서 점검하고 깨짐·대비·키보드 포커스 이슈를 수정한다.
  - TUI(`crates/server/src/tui.rs`) `60×16`/`80×24`/`120×40` 및 `NO_COLOR` 환경에서 6개 탭(상태·모델·토큰·대기열·로그·경로)의 줄 맞춤·힌트·경고 표시를 점검한다.
  - `weft-server`의 공용 모델 디렉터리(`WEFT_MODELS_DIR` → `$XDG_DATA_HOME/weft/models` → `~/.local/share/weft/models`) 탐색과 `Weft.app`과의 상호 운용성을 실확인한다.
- **완료 조건**: PAC-3(Server 부분), PAC-5 충족, `./build.sh test --target server` 통과.
- **검증 근거**: `agent-browser` 288조합 DOM 감사(360/800/1280 × Light/Dark × 100%/200% × 4상태 × 6뷰): `360px·200%` 하단 탭 줄바꿈(`flex-wrap`) 및 `main` 하단 여백(`8rem`) 수정, `button.solid` Material 하드코딩 색 → `var(--error)`/`var(--on-accent)`, `admin_preview.py` `egress` 계산 추가·`weft-server` 현행화. `tui.rs` `NO_COLOR` 셀 색 제거, `draw_routing()` 동적 줄바꿈(`wrapped_height`), `draw_models()` 상태 열 너비 조정 및 테스트 보강. `models.rs` `shared_models_dir_with` 우선순위·심볼릭 링크 단위 테스트 추가 및 라이브 `~/.local/share/weft/models` 읽기 전용 확인. `clippy -D warnings` 0경고, `weft-server` 83/83 통과.
- **남은 쟁점**: `admin.js` 프로그래밍 입력 시 `input` 이벤트 미발화 참고, `docs/14`에 레거시 모델 폴더 심볼릭 링크 책임 경계 보완(`PL-06`).

#### PL-06 — 문서·가이드라인·매뉴얼 정합성 최종 대조
- **선행**: `PL-01`–`PL-05`
- **상태**: `완료`
- **범위**:
  - `docs/11-ui-guide.md`, `docs/14-server-ui-guide.md`, `docs/18-desktop-ui-guide.md`, `docs/specs/*`, `docs/manual/*`, `README.md`(150줄 이내 유지), `SUMMARY.ko.md`가 Phase 0 결과와 어긋나는 곳을 정리한다.
- **완료 조건**: 문서·코드 불일치 0건, `README.md` 150줄 이하 유지.
- **검증 근거**: `docs/specs/widget.md`, `apps/macos/widget/README.md`, `docs/11-ui-guide.md`, `docs/14-server-ui-guide.md`, `docs/18-desktop-ui-guide.md`, `docs/08-dev-workflow.md`, `docs/manual/macos.md` 현행화 완료. `README.md` 140줄(≤150줄), 변경 문서 내부 마크다운 링크 검증 통과.
- **남은 쟁점**: 없음(Cycle 1–3 UI 변경 시 가이드 선교정 계속 적용).

### Phase 1–3 — 재귀적 검수·개선 루프 (최소 3사이클)

#### PL-07 — Cycle 1: 독립 검수 → Top 3(+추가/사소) 요건화 → 구현·검증·병합
- **선행**: `PL-06`
- **상태**: `완료`
- **절차**: §4.1 입력본 수집 → §4.2 독립 검수 에이전트 호출 → §9.2에 Top 3(+추가/사소) 기록 → 가이드 선교정 → 구현·전체 검증 → `--no-ff` 병합.
- **완료 조건**: Cycle 1 도출 항목 전건 구현·검증 완료, §9.2·§9.3 갱신, 임시 파일 삭제.
- **검증 근거**: Top 3 + 추가 5건 + 즉시 수정 9건 전건 구현·병합(`docs/2027-01-01-c1-guides`, `bab5153`, `4b50a81`, `0132c13`). `weft-core` 337/337(1 ignored, `clippy -D warnings` 0경고), `weft-macos` 30/30(WCAG AA 테스트·i18n 회귀 테스트 포함, `clippy -D warnings` 0경고), `weft-server` 23/23+`agent-browser` 6뷰×2테마×200% 가림 0건 확인. `/tmp/weft-audit-c1` 삭제 완료.
- **남은 쟁점**: `360×740 @ 200%`의 `rem` 패딩·긴 `broken` `#health` 스크롤 특성은 Cycle 2(`PL-08`)에서 실스크린샷과 함께 재검수.

#### PL-08 — Cycle 2: Cycle 1 산출물 재투입 검수 → Top 3(+추가/사소) 구현·검증·병합
- **선행**: `PL-07`
- **상태**: `완료`
- **절차**: Cycle 1 병합 산출물로 새 입력본 수집 → 새 독립 검수 에이전트 호출 → §9.2 기록 → 가이드 선교정 → 구현·전체 검증 → `--no-ff` 병합.
- **완료 조건**: Cycle 2 도출 항목 전건 구현·검증 완료, §9.2·§9.3 갱신, 임시 파일 삭제.
- **검증 근거**: Top 3 + 추가 3건 + 즉시 수정 9건 전건 구현·병합(`982ba4a`, `84da941`, `de86a86`). `weft-macos` 31/31(신규 `queue_eta_summary` 및 Mocha `thumb` AA 대비 테스트 포함, `clippy -D warnings` 0경고), `weft-server` 83/83(`clippy -D warnings` 0경고, `broken_360_dark_200` `spanW=312px`·`logs-view` `mod=0`·`#i-route` 확인). `/tmp/weft-audit-c2` 삭제 완료.
- **남은 쟁점**: Cycle 3(`PL-09`)에서 전체 수정본 재렌더 검증(설정 하단 스크롤 영역·`Markdown 노트` 선택 상태·`Calendar`·`대기열`·Server `360·200%`·`routing`·`logs-view` 재투입) 및 최종 잔여 어색함 도출.

#### PL-09 — Cycle 3: Cycle 2 산출물 재투입 검수 → Top 3(+추가/사소) 구현·검증·병합
- **선행**: `PL-08`
- **상태**: `완료`
- **절차**: Cycle 2 병합 산출물로 새 입력본 수집 → 새 독립 검수 에이전트 호출 → §9.2 기록 → 가이드 선교정 → 구현·전체 검증 → `--no-ff` 병합. (3회차 후에도 심각 결함 잔존 시 `Cycle 4` 추가 수행)
- **완료 조건**: Cycle 3 도출 항목 전건 구현·검증 완료, 치명 결함 0건, §9.2·§9.3 갱신, 임시 파일 삭제.
- **검증 근거**: 독립 검수 판정 **치명적 결함 없음 / `Cycle 4` 불필요**. Top 3(`Settings` 좌측 내비 고정 분할 스크롤, `Vault` 폴더 선택 후 단일 주 강조 이하 정리, `Audio` 블루투스 권한 평어화) + 즉시 수정 4건(`Models` 언어 고정 `inset_group` 통일, `Queue` `▲ 보류` `p.warn` 강조, `Vault` 규칙 오류 평어화, Server `admin.js` `로컬 전용` 중복 제거) 구현 완료. `clippy -D warnings` 0경고, `weft-macos` 31/31, `weft-server` 83/83, 재렌더 스크린샷 확인 및 임시 파일 삭제 완료.
- **남은 쟁점**: 없음(`PL-10` 최종 전체 검증 및 설치로 진행).

#### PL-10 — 최종 빌드·설치 및 소유자 플레이 준비
- **선행**: `PL-09`
- **상태**: `완료`
- **범위**:
  - `./build.sh test`, `./build.sh test --target app --platform macos`, `./scripts/build_test.sh` 전체 최종 실행.
  - macOS `/Applications/Weft.app` 릴리스 설치·`codesign` 검증·실행 확인.
  - `adb devices`로 연결된 Android 기기들에 최신 dev APK `adb install -r --user 0` 설치(`PQ-1` 승인 시에만 서버 재배포).
  - 소유자가 직접 플레이해 볼 핵심 시나리오 요약(녹음→재시작→원음/구간 재생, Light/Dark, 한/영 전환, MCP/대기열/캘린더/위젯, Server Web/TUI) 정리.
- **완료 조건**: PAC-7, PAC-8 충족, `git status` 클린, `main` 병합 완료(`push`는 `PQ-3` 결정 따름).
- **검증 근거**: `main` `0e96392` 기준 `cargo fmt --check`, `./build.sh test`(`weft-core` 337/337·1 ignored, `ffi`/통합 11+3+4, `weft-server` 83/83, Android `BUILD SUCCESSFUL`), `./build.sh test --target app --platform macos` 31/31, `./scripts/build_test.sh` 45/45, `tinyasr_models` 1/1(ko/en/ja/zh+auto+live+terms), macOS release `codesign --verify --deep --strict` 통과, Android dev APK(114M) 빌드 통과. `/Applications/Weft.app` 설치·서명·실행 확인(PID 26428). Android `TB322FC`(`100.64.135.37:35423`)·`rodin`(`100.64.41.26:44397`) 설치 `Success`. `/tmp/weft-*` 임시 파일 0건, 보조 worktree 0건.
- **남은 쟁점**: `SM_F966N`(`100.97.102.38:46779`)은 설치 시점 `adb` 연결 끊김으로 미설치(재연결 후 `adb install -r --user 0` 실행 필요). `PQ-1`(원격 서버 재배포) 및 `PQ-3`(`origin/main` push)는 기본안에 따라 보류.

---

## 9. 인계 방법 및 진행 기록

### 9.1 세션 인계 규칙

1. 새 실행 세션은 시작 시 이 문서 §3(확정·가정·미결)과 §8(작업 상태)을 먼저 읽는다. `PQ-1`–`PQ-3`에 대한 소유자 답변이 대화에 있으면 그 결정을 §3.2로 승격하고, 없으면 §3.3 기본안으로 진행하되 위험한 원격 작업·`push`는 하지 않는다.
2. 작업을 시작할 때 상태를 `진행`으로, 차단되면 `차단`(사유·해제 조건 명시), 마치면 `완료`와 검증 근거를 같은 브랜치에서 갱신한다.
3. 문맥이 길어지거나 마일스톤을 넘길 때마다 §9.2와 §9.3에 핵심 결정·파일 경로·다음 단계를 남겨, 문맥 압축이나 새 세션 전환 시 문서만으로 즉시 이어갈 수 있게 한다.

### 9.2 사이클별 독립 검수 기록

| 사이클 | 검수 입력본 | 선정 Top 3 (+추가 항목) | 사소한 즉시 수정 (미산입) | 반영 브랜치 / 검증 결과 |
|--------|-------------|-------------------------|---------------------------|-------------------------|
| Cycle 1 (`PL-07`) | macOS 25종(Mocha/Latte/EN 합성 DB) + Server Web 8종(`360`/`1280` Light/Dark/200%) + 코어/Android 소스 | **Top 3**: (1) Server Web `360px·200%` 고정 하단 `nav` 본문 가림(`admin.html`) (2) Core/Android 비스필 실시간 녹음(`Link::Ready` 정상 종료) 원음 WAV 미보관(`engine/mod.rs`·`audio.rs`) (3) macOS Latte `subtle` 대비 미달(`#6C6F85` 4.06~4.37:1)·`Live`/`History` 3중 테두리 중첩·이중 주 강조 버튼. **추가 반영**: (a) `History` 표시 시각 vs 클램핑 시크 시각 분리 (b) English `Live` 배너 한국어 모델 고정 해소 (c) 전역 헤더 `마이크` 고정 → 화면명/조건부 표시 (d) `Settings > 일반` 세그먼트 트랙 너비/행 정렬 통일 (e) 플로팅 토스트(120% 줌 밀림 해소) | `about.rs` 마지막 행 하단 테두리 돌출, `docs/18` `자동화 · 연결`→`편집 · 자동화`, `Live` 레벨 바 `680.`px 하드코딩→비례 폭, `accent_soft`→`on_accent_soft` 짝 토큰, `ShowShortcuts`/`ShowPrivacy` 탭 직결, `Cmd+O/F`→`⌘O/F`, `History` 빈 우측 패널 외곽 테두리 제거, `WidgetKit` 행 평어 문구, `admin_preview.py` `broken` 다음 행동 안내 | `docs/2027-01-01-c1-guides`, `bab5153`(macOS 30/30), `4b50a81`(Server 6뷰 가림 0건), `0132c13`(Core 337/337, 부수 `null` JSON 버그 수정 포함) |
| Cycle 2 (`PL-08`) | macOS 36종(전체 12탭·`Calendar`·`About`·English 8종, `c4b7f39`) + Server Web 11종(`800px`·`empty`·6뷰·`360·200%`) + TUI 14/14 요약 | **Top 3**: (1) macOS `대기열` `보류 1건`인데 `모두 완료됨` 모순 및 내부 ID(`conv-no-audi`) 잘림 노출 (2) Server Web `360px·200%` `#health`/`.banner` 가로 협착 + `#routing` `⚠ 로컬 전용 지원` 오독 배지 (3) macOS `Settings` 나머지 탭 잔여 가이드 위반(이중 `inset_group` 래핑·다중 `primary`·`치환 규칙 적용` 입력란 오인·Omi UUID 상시 노출·`설치`/`다운로드` 혼용·`DQ-2`/`Android` 내부 용어). **추가 반영**: (a) `Calendar` `파란 배지`→`보라 배지` + `on_accent_soft` + 줄바꿈 (b) `Settings` 하단 중복 `Weft 정보` 버튼 제거 (c) Server STT `local (로컬 llama-server)`→`local (로컬 전사 모델)` + `<select>` 여백 | `about.rs` `info` 아이콘, `MCP` `기기 내 완결(DeviceOnly)`, `Calendar` 권한 점 위치, `Models` 저장 위치 분리, `History` 원음 없음 만료 사유 추가, Mocha 활성 `segmented_item` thumb 리프트(`#45475A`), Server `경로` 아이콘 분리·`logs-view` 상단 클립·`합니다` 어미 통일 | `982ba4a`(가이드), `84da941`(macOS 31/31), `de86a86`(Server 83/83·`360·200%` `spanW=312px`·`logs-view` `mod=0`·`#i-route`) |
| Cycle 3 (`PL-09`) | macOS 27종(`d01ebb0`, 스크롤 하단·`Vault` 포함) + Server Web 7종(`ready`/`empty`/`broken`·`360·200%`) | **판정: 치명 결함 없음 / `Cycle 4` 불필요**. **Top 3**: (1) `Settings` 공유 스크롤로 인한 좌측 `nav_pane` 이탈(`보통`) (2) `Vault` 폴더 선택 시 `primary_button` 3개 동시 노출(`보통`) (3) `Audio` 블루투스 권한 원시 enum `AllowedAlways` 노출(`사소`) | `Models` `전사 언어 고정` `inset_group` 통일, `Queue` `▲ 보류` `p.warn` 강조, `Vault` 경로 규칙 오류 평어화, Server `admin.js` `로컬 전용` 중복 표기 정리 | `fix/2027-01-01-c3-final-polish` (`weft-macos` 31/31, `weft-server` 83/83, `clippy -D warnings` 0경고, 재렌더 확인) |

### 9.3 진행 기록

| 날짜 | 작업 | 요약 및 검증 근거 | 브랜치 |
|------|------|-------------------|--------|
| 2027-01-01 | 계획 수립 | 기준 커밋 `a324e1e` 기반 전 플랫폼 보완 및 최소 3회 재귀 검수·개선 루프 계획 작성, 관련 가이드라인 충돌(`docs/18` `#C62828`→`#D20F39`, `docs/specs/meeting-session.md`·`docs/17`·`SUMMARY.ko.md` `DQ-3` 기본값 `Keep7Days` 통일, `AGENTS.md`·`README.md` 목차 연결) 해소 | `docs/2027-01-01-polish-audit-loop-plan` |
| 2027-01-01 | PL-01 | `.recovery_session.meta` 기반 크래시 복구 원음 자동 연결·sweep 보호·실패 정리·복구 배너 보관 정책 반영 및 `vault.rs` clippy 수정. `clippy -D warnings` 0경고, `weft-core` 332/332(1 ignored), `weft-macos` 27/27, `afplay -v 0` rc=0 | `fix/2027-01-01-pl01-recovery-e2e` |
| 2027-01-01 | PL-04 | Android 경고 0건, 원음 없음 `NoticeCard`+`보관 설정` 바로가기, `AudioRetentionSection` 최상위 분리, `AudioRetention.kt` 만료 정리·Pin 보호 추가. 단위 122건 통과(`ThemeTest` 2/2, `AudioRetentionTest` 3/3), `lintDebug` 오류 0건, dev APK 통과 | `fix/2027-01-01-pl04-android` |
| 2027-01-01 | 코어 원음 보완 | `transcribed()` 내 `retained_audio:{id}` 저장 트랜잭션 통합, 스필 `.rec`→재생 가능 `.wav` 원자적 변환 보관, `retained_audio_path` `"rec"` 폴백 추가. `clippy -D warnings` 0경고, `weft-core` 332/332(1 ignored) | `fix/2027-01-01-core-retained-wav` |
| 2027-01-01 | PL-05 | 서버 Web 288조합 DOM 감사(360px·200% 탭/여백·토큰·`admin_preview.py` `egress`), TUI `NO_COLOR`·동적 줄바꿈·상태 열 너비, 공용 모델 경로 테스트 보강. `clippy -D warnings` 0경고, `weft-server` 83/83 | `fix/2027-01-01-pl05-server` |
| 2027-01-01 | PL-02 | macOS `main.rs` 463건 등 전체 한/영 i18n 전환, `TextInput::set_placeholder` 실시간 갱신, 미번역 한글 회귀 테스트 추가, English 실스크린샷 0건 확인. `clippy -D warnings` 0경고, `weft-macos` 28/28 | `feat/2027-01-01-pl02-macos-i18n` |
| 2027-01-01 | PL-03 | `DQ-4`/`DQ-8` 토글·`WeftWidget` `chronod` 제약 안내 배선, `WidgetSnapshot.app_language` 연동, `state.rs` `XDG_DATA_HOME` 절대경로 검사, Latte/Mocha 실스크린샷·릴리스 번들 서명 검증. `weft-macos` 29/29, `swiftc`·`codesign` 통과 | `feat/2027-01-01-pl03-macos-settings-widget` |
| 2027-01-01 | PL-06 | `docs/11`·`14`·`18`·`08`·`specs/widget.md`·`apps/macos/widget/README.md`·`manual/macos.md`를 Phase 0 구현·실측(`chronod`, `보관 설정`, `.rec`→`.wav`, `NO_COLOR`, `app_language`, `DQ-4/8`)과 동기화. `README.md` 140줄, 링크 검증 통과 | `docs/2027-01-01-pl06-docs-sync` |
| 2027-01-01 | PL-07 (Cycle 1) | 독립 검수 Top 3 + 추가 5건 + 즉시 수정 9건 전건 반영(Server `position: static`, Core `.live-*.wav` O(1) 스트리밍+`null` JSON 버그 수정, macOS Latte `#55586E` AA·단일 주 강조·No Border Soup·표시/시크 시각 분리·플로팅 토스트). `weft-core` 337/337, `weft-macos` 30/30, `weft-server` 23/23+6뷰 가림 0건 | `docs/2027-01-01-c1-guides`, `fix/2027-01-01-c1-{macos-polish,server,core-live-wav}` |
| 2027-01-01 | PL-08 (Cycle 2) | 독립 검수 Top 3 + 추가 3건 + 즉시 수정 9건 전건 반영(macOS 대기열 `보류` 모순/제목·중복 래핑/버튼·Omi 진단 접힘·`설치` 통일·`보라 배지`·Mocha `thumb` 리프트·`about` 아이콘, Server `360·200%` `#health`/`.banner` 폭·`#routing-egress` 배지 분리·STT 라벨·`.select-wrap`·`#i-route`·`logs-view` 정수 행 높이·`합니다` 통일). `weft-macos` 31/31, `weft-server` 83/83 | `docs/2027-01-01-c2-guides`, `fix/2027-01-01-c2-{macos-polish,server}` |
| 2027-01-01 | PL-09 (Cycle 3) | 독립 검수 치명 결함 없음(`Cycle 4` 불필요). Top 3 + 즉시 수정 4건 전건 반영(`Settings` 분할 스크롤, `Vault` 주 강조 단일화·오류 평어화, `Audio` 블루투스 권한 평어화, `Models` 언어 고정 카드, `Queue` `p.warn` 강조, Server `로컬 전용` 중복 제거). `weft-macos` 31/31, `weft-server` 83/83 | `fix/2027-01-01-c3-final-polish` |
| 2027-01-01 | PL-10 | 최종 전체 검증(`fmt`, `./build.sh test`, `macos` 31/31, `build_test` 45/45, `tinyasr_models` 1/1, release `codesign`, dev APK 114M) 통과, `/Applications/Weft.app`·Android 2대(`TB322FC`, `rodin`) 설치 완료(`SM_F966N` 연결 끊김 미설치), `PQ-1`/`PQ-3` 기본안 유지 | `docs/2027-01-01-pl10-done` |
