# 20 — 타임스탬프·장치 영속화·권장 모델·모바일 UX 정합 및 3회 재귀 검수 계획 (UX-nn)

이 문서는 `2ea5231`(2027-01-01) 이후 소유자가 직접 사용해 보며 제기한 5가지 개선 요구(녹음 시작 날짜·시각 및 상대/절대 타임스탬프, 실시간 장치·소스 선택 영속화 및 `Omi BLE` 시각 구분, macOS 고정확도 오프라인 모델 설치 제안 + Android `Gemma` 등 로컬 LLM 설치 목록 노출, macOS→Android UI/UX 편의성 이식, 최소 3회 독립 검수·개선 루프)를 **별도 실행 세션이 이전 대화 없이 끝까지 구현·검증할 수 있도록** 정리한 독립 실행 계획서다.

- 기준 커밋: `2ea5231` (2027-01-01, GitHub 원격 `johnpark-bin/Weft`)
- 선행 계획: [`docs/19-polish-and-audit-loop-plan.md`](19-polish-and-audit-loop-plan.md) (`PL-01`–`PL-10` 완료)
- 상위 기준 문서: [`AGENTS.md`](../AGENTS.md), [`docs/08-dev-workflow.md`](08-dev-workflow.md), [`docs/11-ui-guide.md`](11-ui-guide.md), [`docs/13-model-selection.md`](13-model-selection.md), [`docs/18-desktop-ui-guide.md`](18-desktop-ui-guide.md)

---

## 1. 목표와 배경 (실측 기반 문제 정의)

실제 코드를 점검해 확인한 4가지 핵심 틈과 재귀 검수 요구를 아래처럼 정의한다.

1. **macOS 녹음 시작 날짜·시각 및 발언별 시각대 부재**:
   - `apps/macos/src/main.rs`의 `render_live`(`L3001-L3038`)는 `seg.text`만 렌더링해 녹음 시작 날짜·시각(`active_recording_started_at_ms`)과 발언 시각을 알 수 없다.
   - `render_history`(`L3040-L3100`) 목록 카드는 `title`과 `duration_ms`만 표시하며, 상세 화면에서도 녹음 시작·종료 날짜/시각(`YYYY-MM-DD HH:mm:ss`)과 상대 시각(`+MM:SS`)이 함께 보이지 않는다.
   - `render_calendar`만 `civil_from_unix_ms(..., 9 * 60)`을 호출하며 **타임존이 KST(`+09:00`)로 하드코딩**돼 있다.
2. **macOS 장치·소스·UI 상태 영속화 버그 및 `Live` 입력 소스 구분 미흡**:
   - `select_input_device`(`main.rs:2019`)는 `uid`를 `"selected_mic_name"` 키에 저장하지만, `WeftView::new`(`main.rs:617-621`)는 그 값을 `d.name`과 비교해(`audio_input.rs` `uid != name` 경로에서 불일치) 재기동 시 선택이 풀릴 수 있다. 또한 `refresh_input_devices`에서 사라진 장치의 기본값 회귀 안내가 부족하다.
   - `capture_mode`(`main.rs:879`), `gain_db`(`main.rs:888`), `sidebar_open`(`main.rs:874`), `zoom_level`(`main.rs:873`), `show_omi_diagnostics`는 **전혀 영속화되지 않아** 앱 재기동마다 초기화된다.
   - `render_live`의 4모드 `segmented_track`(`main.rs:2174-2195`)은 로컬 Mac 오디오(`마이크`/`시스템 소리`/`마이크+시스템`)와 외부 웨어러블(`Omi BLE`)을 구분선/여백(`Spacer`) 없이 한 줄에 나열한다.
3. **macOS 권장 고정확도 오프라인 모델 설치 제안 부재 & Android `Gemma` 로컬 LLM 묻힘**:
   - macOS `SettingsTab::Models`(`main.rs:5779-5815`)는 `Cohere Transcribe 2 (2B, Q8 GGUF)`를 읽기 전용 배지로만 표시하며, [`docs/13-model-selection.md`](13-model-selection.md) §3에 선정된 고정확도 STT(`Cohere Transcribe 2 2B Q8`, `Whisper large-v3-turbo Q8`) 및 macOS 로컬 LLM(`Gemma 4 12B/26B-A4B QAT Q4`) 설치 제안·공용 저장소(`~/.local/share/weft/models`) 다운로드 경로가 없다.
   - Android [`ModelCatalog.kt`](../apps/android/app/src/main/kotlin/org/libreomi/app/inference/ModelCatalog.kt)(`L749-L777`)와 `ModelDownloads.models`에는 `gemma-4-e2b`(2.48 GB)·`gemma-4-e4b`(3.49 GB)가 **이미 존재하지만**, [`ModelsScreen.kt`](../apps/android/app/src/main/kotlin/org/libreomi/app/ui/ModelsScreen.kt)(`L84-L213`)에서 TinyASR 개요·검색창·언어팩 8행·보조팩 2행·`CohereNanoPendingCard`·`Nemotron` **아래 맨 끝(15행 이상 스크롤 하단)**에 묻혀 있어 사용자가 목록에서 찾기 어렵다.
4. **macOS → Android UI/UX 편의성 이식 및 가이드 정합**:
   - [`docs/11-ui-guide.md`](11-ui-guide.md) §8은 macOS와 같은 4개 설정 그룹(`처리 · AI`, `오디오 · 기기`, `편집 · 자동화`, `데이터 · 앱`)을 기준으로 삼으나, 실제 [`SettingsScreen.kt`](../apps/android/app/src/main/kotlin/org/libreomi/app/ui/SettingsScreen.kt)(`L30-L92`)는 `기기` / `처리` / `데이터` / `알림` / `일반` / `정보` / `개발자` 구조라 가이드와 어긋난다.
   - macOS의 `Live` 녹음 시작 시각/소스 구분/빠른 `전체 복사`·`파일 가져오기` 흐름, `History` 목록·상세의 날짜/시각 명확화, `Models`의 카테고리 필터 및 권장 배지 구성을 공통 가이드라인(`docs/11`·`18`) 보완 후 Android에도 적용한다.
5. **독립 검수 에이전트 기반 최소 3회 재귀 검수·개선 루프**:
   - 구현 완료 후 매 사이클마다 새 독립 검수 에이전트에 실제 결과물(스크린샷·테스트 출력·diff 요약)을 투입해 **가장 어색하거나 고쳐야 할 점 Top 3**(+ 보완 가치가 명확한 3개 초과 항목 허용, 사소한 즉시 수정은 가지수 미산입)를 도출·구현·검증하는 사이클을 **최소 3회** 수행한다.

---

## 2. 범위와 제외 대상

### 2.1 포함 범위

| 영역 | 대상 경로 | 점검·구현 내용 |
|------|-----------|----------------|
| **코어 · 타임스탬프** | `crates/core/src/model.rs`, `transcript_format.rs`(또는 `engine/`), `crates/ffi/` | 로컬 타임존 기준 시작 날짜·시각 + 상대 시각(`+MM:SS`)/절대 시각(`HH:mm:ss`) 포맷 순수 헬퍼 및 단위 테스트 (macOS·Android 일관 규칙) |
| **macOS 앱** | `apps/macos/src/main.rs`, `i18n.rs`, `state.rs`, `platform/audio_capture.rs`, `platform/audio_input.rs`, `platform/calendar.rs`, `platform/model_download.rs`, `platform/tinyasr_catalog.rs` | `Live`·`History` 시작 날짜·시각 + 상대/절대 타임스탬프(로컬 TZ), `selected_mic_uid`(+`name` 폴백)·`capture_mode`·`gain_db`·`sidebar_open`·`zoom_level`·`show_omi_diagnostics` 영속화 및 장치 이탈 회귀, `Live` 로컬 오디오↔`Omi BLE` 구분선/`Spacer`, 고정확도 오프라인 STT/LLM 설치 제안 |
| **Android 앱** | `apps/android/app/src/main/kotlin/org/libreomi/app/ui/{ModelsScreen,LiveScreen,HistoryScreen,ConversationScreen,SettingsScreen,ProcessingScreen}.kt`, `inference/ModelCatalog.kt`, `res/values*/strings.xml` | `ModelsScreen` `전체 \| 전사(STT) \| 요약(LLM)` 상단 세그먼트·`Gemma 4 E2B/E4B` 권장 카드 가시성 확보, `SettingsScreen` 4그룹 가이드 정합, `LiveScreen` 소스 구분·녹음 시작 시각·빠른 복사 접근성, `HistoryScreen`/`ConversationScreen` 시작 날짜·시각/상대 시각 정렬, 한/영 문자열 동시 갱신 |
| **문서 · 가이드** | `docs/11-ui-guide.md`, `docs/13-model-selection.md`, `docs/18-desktop-ui-guide.md`, `docs/specs/*`, `docs/manual/*`, `README.md`, `SUMMARY.ko.md` | UI/UX 변경 시 공통 가이드 선교정, 모델 설치 제안·영속화·타임스탬프 계약 현행화 |
| **재귀 검수** | `UX-07`–`UX-09` (최소 3사이클) | 독립 검수 에이전트 투입 → Top 3(+추가/사소) → 가이드 선교정 → 구현·검증·`--no-ff` 병합 |

### 2.2 제외 대상 (이 계획에서 하지 않음)

- **`sherpa-onnx` 버전 변경 (`OP-52` `Cohere Transcribe 2 Nano` Android AAR)**: `OQ-7` 확정(정식 릴리스 `> v2.0.4` 대기) 및 `AGENTS.md` §2 금지 규칙 준수.
- **유료 Apple Developer 등록·공증·`.dmg` 패키징 (`DQ-6`)**: 로컬 개발 서명 유지.
- **화자 프로필 자동 음성 임베딩 평가셋 (`DQ-2`)**: 소유자 평가셋 확보 전까지 수동 `화자 이름 사전` 유지.
- **Omi 펌웨어 업그레이드(`C-3`), 클라우드 API 키·토큰·개인 전사문 취급, 무단 `v*` 태그/Release/Play 게시/`git push`**: 소유자 별도 요청 시에만 수행.
- **iOS 셸(`apps/ios`) 기능 확장**: 빌드 가능 상태만 유지.
- **원격 서버(`darkshire` 등) SSH 재배포**: 별도 요청(`UXQ-4`) 없이는 로컬 검증·설치까지만 수행.

---

## 3. 제약, 확정 사항, 가정 및 미결 사항

### 3.1 절대 제약 (`AGENTS.md` 승계)

- **가이드라인 우선**: UI/UX·레이아웃·용어를 바꿀 때는 [`docs/11-ui-guide.md`](11-ui-guide.md)·[`docs/18-desktop-ui-guide.md`](18-desktop-ui-guide.md)(필요 시 [`14`](14-server-ui-guide.md))를 먼저 교정한 뒤 전 플랫폼에 동등 적용한다. 플랫폼 간 불가피한 차이는 가이드에 사유와 대안을 적는다.
- **코어 경계**: 업무 규칙·포맷 헬퍼는 `crates/core`에 두고, 코어는 UI·플랫폼 API를 호출하지 않는다([`03-architecture.md`](03-architecture.md) §1). `crates/core` `unsafe_code = "forbid"`, `apps/macos` `unsafe_code = "deny"`.
- **Android 다국어 & macOS i18n 회귀 방지**: Android 문자열은 `values/strings.xml`과 `values-ko/strings.xml`에 동시 추가한다. macOS UI 문자열은 `i18n::tr`/`match lang`을 사용해 `no_untranslated_korean_literals_in_macos_ui_sources` 테스트를 통과시킨다.
- **Catppuccin Latte/Mocha · Mauve & AA 4.5:1**: `ThemeTest` 및 macOS `theme::tests::latte_and_mocha_semantic_pairs_meet_wcag_aa` 유지, `No Border Soup`, 화면당 단일 주 강조(`One Focal Action`) 준수.
- **테스트 보호 & Git 병합 규칙**: 테스트 삭제·건너뛰기·약화 금지. `main` 직접 커밋·ff·squash·fixup·force push 금지. 모든 브랜치는 [`docs/08-dev-workflow.md`](08-dev-workflow.md) §2.4의 4단계(`B` → rebase·검증 `T` → 조상/단일 작업 확인 → `--no-ff` + `HEAD^1`/`HEAD^2`)로 병합한다.
- **개인정보 보호**: 라이브 `~/Library/Application Support/Weft/weft.db` 전사 원문은 출력·로그·커밋에 남기지 않고, 스크린샷 검수는 합성 테스트 DB와 임시 경로(`/tmp/weft-ux-audit-*`)를 쓰며 검수 후 즉시 삭제한다.

### 3.2 확정 사항 (기존 결정 및 소유자 요청 반영)

| ID | 확정 내용 | 근거 |
|----|-----------|------|
| UXD-1 | 전 플랫폼 **Catppuccin Latte/Mocha · Mauve** 팔레트, `Keep7Days` 오디오 보관 기본값 + `Pin` 예외, 계정 없는 UI, 공용 모델 저장소(`~/.local/share/weft/models`, Android는 `filesDir/models`) 유지 | `docs/19` PD-1–PD-3 |
| UXD-2 | macOS 실시간/기록에서 녹음 시작 날짜·시각과 상대 시각이 드러나도록 개선한다 | 2027-01-01 소유자 요청 |
| UXD-3 | macOS 장치 선택(및 유사 영속화 대상)을 재기동 후에도 유지하고, 장치 목록 변경으로 미존재 시 기본값으로 안전 회귀한다 | 2027-01-01 소유자 요청 |
| UXD-4 | macOS `Live`에서 Mac 오디오(`마이크`/`시스템 소리`/`마이크+시스템`)와 `Omi BLE` 선택 영역을 시각적으로 구분(`Spacer`/구분선)한다 | 2027-01-01 소유자 요청 |
| UXD-5 | macOS 고정확도 오프라인 모델 설치 제안 및 Android `Gemma` 등 로컬 LLM 요약 모델 설치 목록 노출을 제공한다 | 2027-01-01 소유자 요청 |
| UXD-6 | macOS 앱 구성을 검토해 모바일(Android) 편의성을 높이는 항목을 가이드라인 보완 후 적용한다 | 2027-01-01 소유자 요청 |
| UXD-7 | 구현 완료 후 **독립 검수 에이전트 기반 최소 3회 재귀 검수·개선 사이클**(Top 3 + 가치 있는 초과 항목 허용 + 사소한 수정 미산입)을 수행한다 | 2027-01-01 소유자 요청 |
| UXD-8 | GitHub 원격 저장소 정본은 **`johnpark-bin/Weft`**다 | 2027-01-01 완료(`2ea5231`) |
| UXD-9 | **UXQ-1 확정**: macOS 고정확도 오프라인 모델(`Cohere Transcribe 2 2B Q8`, `Gemma 4 12B/26B-A4B QAT Q4`)은 설치 제안 + 공용 저장소 공유 + 로컬 `llama-server` 자동 감지 안내까지 포함한다(런타임 번들링/직접 실행은 후속 작업) | 2027-01-01 소유자 확정 |
| UXD-10 | **UXQ-2 확정**: `Live`·`History` 타임스탬프는 헤더 `YYYY-MM-DD HH:mm:ss`, 전사 줄 `HH:mm:ss (+MM:SS)` 동시 표기로 고정한다(토글 없음) | 2027-01-01 소유자 확정 |
| UXD-11 | **UXQ-3 확정**: macOS 재기동 영속화 범위는 `selected_mic_uid/name`, `capture_mode`, `gain_db`, `sidebar_open`, `zoom_level`, `show_omi_diagnostics`로 하고 시작 화면은 `Live`로 고정한다 | 2027-01-01 소유자 확정 |
| UXD-12 | **UXQ-4 확정**: 완료 후 로컬 `main` 병합 + 이 머신 `/Applications/Weft.app`·연결 Android 설치까지 수행한다. **서버 코드(`crates/server`)가 변경돼 재배포가 필요하면 로컬·`darkshire` 서버까지 재배포**하고, `origin/main` `push`는 별도 요청 시에만 수행한다 | 2027-01-01 소유자 확정 |

### 3.3 가정 (별도 반대가 없으면 실행 세션이 따르는 기본안)

| ID | 가정 내용 | 근거 / 위험 완화 |
|----|-----------|------------------|
| UXA-1 | 타임스탬프 표기는 OS 로컬 타임존 오프셋을 사용하고, 헤더에 `YYYY-MM-DD HH:mm:ss`, 전사 줄에 절대 시각(`HH:mm:ss`)과 녹음 시작 기준 상대 시각(`+MM:SS`)을 함께 표시한다 | `9 * 60` KST 하드코딩 해소, 야간/해외 시차 오차 방지 |
| UXA-2 | macOS 영속화 키는 기존 `"selected_mic_name"`을 하위 호환으로 읽되 신규 `"selected_mic_uid"` + `"selected_mic_name"`을 분리 저장(UID 우선 매칭 → 이름 폴백 → 시스템 기본 장치 회귀)한다 | `audio_capture.rs`(uid==name)와 `audio_input.rs`(uid!=name) 모두 안전 |
| UXA-3 | macOS 고정확도 오프라인 모델 제안은 [`docs/13-model-selection.md`](13-model-selection.md) §3 정본(`Cohere Transcribe 2 2B Q8` 2.27GB, `Whisper large-v3-turbo Q8` 0.87GB, `Gemma 4 12B QAT Q4` 6.98GB, `Gemma 4 26B-A4B QAT Q4` 14.44GB)의 SHA-256 고정 URL이 검증된 항목만 원클릭 다운로드로 연결하고, 미검증/미다운로드 URL은 추측해 넣지 않으며 `weft-server` 공용 저장소 연동 안내를 제공한다 | 깨진/미검증 가중치 링크 및 임의 바이너리 다운로드 방지 |
| UXA-4 | Android `ModelsScreen`은 `ModelCatalog.kt`의 기존 `gemma-4-e2b`/`gemma-4-e4b`를 상단 `전체 \| 전사(STT) \| 요약(LLM)` 세그먼트 및 요약 배지로 즉시 노출한다(`TinyASR` 기본 권장 유지, `OQ-8`) | 기존 LiteRT-LM 코드·해시 검증본 재사용, 새 의존성 0 |
| UXA-5 | 매 사이클 검수는 구현 문맥과 분리된 새 `research` 읽기 전용 서브에이전트가 수행한다 | 구현자 편향 최소화 |

### 3.4 미결 사항

**현재 미결 사항 없음** — `UXQ-1`–`UXQ-4`는 모두 2027-01-01 소유자 답변으로 확정돼 §3.2(`UXD-9`–`UXD-12`)로 승격했다.

| ID | 질문 | 확정 결과 | 영향 작업 |
|----|------|-----------|-----------|
| UXQ-1 | macOS 고정확도 오프라인 모델 범위 | 확정(`UXD-9`): 설치 제안 + 공용 저장소 공유 + 로컬 `llama-server` 자동 감지 안내 | UX-03 |
| UXQ-2 | `Live`·`History` 시각 표기 방식 | 확정(`UXD-10`): 헤더 `YYYY-MM-DD HH:mm:ss`, 전사 줄 `HH:mm:ss (+MM:SS)` 동시 표기 | UX-01, UX-05 |
| UXQ-3 | macOS 재기동 영속화 범위 | 확정(`UXD-11`): `selected_mic_uid/name`·`capture_mode`·`gain_db`·`sidebar_open`·`zoom_level`·`show_omi_diagnostics`(시작 화면 `Live` 고정) | UX-02 |
| UXQ-4 | 완료 시 병합·배포 범위 | 확정(`UXD-12`): 로컬 `main` 병합 + 이 머신 앱/연결 Android 설치, 서버 코드 변경 시에만 로컬·`darkshire` 서버 재배포(`push`는 별도 요청 시) | UX-10 |

---

## 4. 재귀적 검수·개선 루프 프로토콜 (최소 3사이클)

[`docs/19-polish-and-audit-loop-plan.md`](19-polish-and-audit-loop-plan.md) §4 프로토콜을 승계한다. Phase 0(`UX-01`–`UX-06`) 완료 후 **`Cycle 1`(`UX-07`) → `Cycle 2`(`UX-08`) → `Cycle 3`(`UX-09`)**를 실행하며, 3회차에서도 치명적 결함(크래시·데이터 유실·심각한 레이아웃 깨짐·대비 실패·영속화 회귀)이 남으면 `Cycle 4`를 추가한다.

```mermaid
flowchart LR
    P0["Phase 0: UX-01..UX-06"] --> C1["UX-07: Cycle 1 독립 검수·개선"]
    C1 --> C2["UX-08: Cycle 2 독립 검수·개선"]
    C2 --> C3["UX-09: Cycle 3 독립 검수·개선"]
    C3 --> FINAL["UX-10: 최종 검증·설치·플레이"]
```

- **매 사이클 증거 묶음(`/tmp/weft-ux-audit-c<N>/`, 검수 후 삭제)**:
  1. macOS 실앱 스크린샷(합성 DB, Dark Mocha + Light Latte + English): `Live`(로컬 오디오↔`Omi BLE` 구분 + 시작 날짜·시각 + 상대/절대 타임스탬프 + 장치 유지), `History`(목록 날짜·시각 + 상세 시작/종료 시각 + `HH:mm:ss (+MM:SS)`), `Settings > 온디바이스 모델`(고정확도 STT/LLM 설치 제안), `Settings > 일반`/`처리 구성`, `About`.
  2. macOS 재기동 영속화 검증 로그(마이크·`capture_mode`·`gain_db`·`sidebar_open`·`zoom_level` 저장→재기동 유지, 미존재 장치→기본 장치 회귀).
  3. Android 단위/린트 결과(`ThemeTest`, `ModelsScreen` LLM 탭/필터 로직 테스트) 및 연결 시(비파괴 읽기 전용 확인 또는 에뮬레이터 `DemoActivity`) 주요 화면 캡처(`Live`, `Models` LLM 탭, `History`, `Settings` 4그룹).
  4. `git diff --stat` 및 테스트 요약.
- **독립 검수 에이전트 반환 형식**: (1) **Top 3 가장 어색하거나 고쳐야 할 점**(`제목`/`심각도`/`대상 플랫폼·파일`/`근거`/`목표 완료 조건`), (2) **추가 반영 권장 항목**(명백히 가치가 클 때 3개 초과 허용), (3) **사소한 즉시 수정**(가지수 미산입), (4) **미검증 항목 정직 보고**.
- **반영 규칙**: §9.2 기록 → UI 변경 시 `docs/11`·`18` 선교정 → 구현·검증 → `docs/08` §2.4 4단계 `--no-ff` 병합 → `/tmp/weft-ux-audit-*` 삭제.

---

## 5. 읽을 문서와 영향받는 코드

### 5.1 실행 세션이 먼저 읽을 문서

| 순서 | 문서 | 목적 |
|------|------|------|
| 1 | [`AGENTS.md`](../AGENTS.md) | 전역 규칙, 금지 사항, 검증 명령, 가이드 우선 원칙 |
| 2 | [`docs/20-ux-parity-models-timestamp-plan.md`](20-ux-parity-models-timestamp-plan.md) (본 문서) | 작업 범위, 확정/가정/미결, 3사이클 프로토콜 |
| 3 | [`docs/08-dev-workflow.md`](08-dev-workflow.md) | 브랜치·커밋·4단계 `--no-ff` 병합·정리 절차 |
| 4 | [`docs/11-ui-guide.md`](11-ui-guide.md), [`docs/18-desktop-ui-guide.md`](18-desktop-ui-guide.md) | Android·macOS UI/UX 기준 및 교차 플랫폼 정렬 규칙 |
| 5 | [`docs/13-model-selection.md`](13-model-selection.md) §2–§3 | Android(`Gemma 4 E2B/E4B`) 및 macOS/서버(`Cohere 2B`, `Whisper turbo`, `Gemma 4 12B/26B-A4B`) 선정 정본 |
| 6 | [`docs/specs/processing-backends.md`](specs/processing-backends.md), [`docs/specs/meeting-session.md`](specs/meeting-session.md), [`docs/specs/macos-audio-ble.md`](specs/macos-audio-ble.md) | 모델·세션·오디오 계약 확인 |

### 5.2 주요 영향 코드

- **Core / FFI**: `crates/core/src/model.rs`, `crates/core/src/settings.rs`, `crates/core/src/transcript_format.rs`(또는 타임스탬프 포맷 모듈), `crates/server/src/models.rs`(공용 GGUF URL·SHA-256 정본 확인용 참조)
- **macOS**:
  - `apps/macos/src/main.rs`: `WeftView`(`L385-L490`), `new`(`L614-L632`, `L873-L888`), `select_input_device`/`refresh_input_devices`(`L2015-L2045`), `render_live`(`L2174-L2195`, `L3001-L3038`), `render_history`(`L3040-L3100`), `render_settings` `SettingsTab::Models`(`L5779-L5815`), `render` `zoom_level`/`sidebar_open`(`L7328`, `L7948-L8070`)
  - `apps/macos/src/platform/audio_capture.rs`, `apps/macos/src/platform/audio_input.rs`, `apps/macos/src/platform/calendar.rs`(`civil_from_unix_ms` + 로컬 TZ 오프셋), `apps/macos/src/platform/model_download.rs`, `apps/macos/src/platform/tinyasr_catalog.rs`, `apps/macos/src/state.rs`, `apps/macos/src/i18n.rs`
- **Android**:
  - `apps/android/app/src/main/kotlin/org/libreomi/app/ui/ModelsScreen.kt`(`L84-L213`)
  - `apps/android/app/src/main/kotlin/org/libreomi/app/ui/SettingsScreen.kt`(`L30-L92`)
  - `apps/android/app/src/main/kotlin/org/libreomi/app/ui/LiveScreen.kt`, `HistoryScreen.kt`, `ConversationScreen.kt`, `ProcessingScreen.kt`, `Common.kt`
  - `apps/android/app/src/main/kotlin/org/libreomi/app/inference/ModelCatalog.kt`(`L749-L777`), `ModelDownloads.kt`
  - `apps/android/app/src/main/res/values/strings.xml`, `values-ko/strings.xml`

---

## 6. 수용 기준 (`UXAC-1`–`UXAC-8`)

| ID | 수용 기준 | 확인 방법 |
|----|-----------|-----------|
| UXAC-1 | macOS `Live`와 `History`(목록·상세)에서 녹음 시작 날짜·시각(`YYYY-MM-DD HH:mm:ss`, OS 로컬 타임존)과 전사 발언별 절대 시각(`HH:mm:ss`)·상대 시각(`+MM:SS`)이 정확히 표시된다 | 타임스탬프·타임존 단위 테스트 + 합성 DB 실스크린샷(자정 경계·장시간 포함) |
| UXAC-2 | macOS에서 선택한 입력 마이크(`uid` 우선 + `name` 폴백), `capture_mode`, `gain_db`, `sidebar_open`, `zoom_level`, `show_omi_diagnostics`가 앱 재기동 후에도 유지되고, 선택 장치가 목록에서 사라지면 기본 입력 장치로 회귀 + 토스트 안내한다 | 영속화/회귀 단위 테스트 + 실앱 재기동 로그/스크린샷 |
| UXAC-3 | macOS `Live`의 입력 소스 선택 영역에서 Mac 로컬 오디오(`마이크`/`시스템 소리`/`마이크+시스템`)와 `Omi BLE`가 구분선/`Spacer`로 명확히 분류된다 | Mocha/Latte/English 실스크린샷 육안 확인 |
| UXAC-4 | macOS `Settings > 온디바이스 모델`에서 권장 고정확도 오프라인 모델(STT: `Cohere Transcribe 2 2B Q8`, `Whisper large-v3-turbo Q8` 검토/연동; LLM: `Gemma 4 12B/26B-A4B QAT Q4`)이 설치 제안·크기·권장 대상·공용 저장소 상태(SHA-256 검증 가능 항목은 다운로드 CTA)와 함께 표시된다 | 단위 테스트(URL/SHA-256 정본 일치) + 실스크린샷 |
| UXAC-5 | Android `ModelsScreen` 진입 첫 화면에서 상단 `전체 \| 전사(STT) \| 요약(LLM)` 필터(또는 동등한 즉시 전환 UI)를 통해 `Gemma 4 E2B`·`Gemma 4 E4B` 로컬 LLM 설치 목록이 스크롤 15행 탐색 없이 즉시 보이고 설치·선택·삭제가 동작한다 | `ScreenLogicTest` + `./build.sh test --target app --platform android` + 화면 확인 |
| UXAC-6 | [`docs/11-ui-guide.md`](11-ui-guide.md)·[`docs/18-desktop-ui-guide.md`](18-desktop-ui-guide.md)에 macOS→Android UX 이식 기준이 먼저 반영되고, Android `SettingsScreen`(4그룹 정합), `LiveScreen`(소스 구분·녹음 시작 시각·빠른 복사), `HistoryScreen`/`ConversationScreen`(시작 날짜·시각/상대 시각)이 동등한 용어·레이아웃으로 구현된다 | 가이드 대조 + Android 린트/단위 테스트 + 화면 확인 |
| UXAC-7 | 독립 검수 에이전트 기반 재귀 검수·개선 사이클이 **최소 3회** 완료되고 치명 결함이 0건이며 §9.2·§9.3에 근거가 남는다 | 본 문서 §9.2·§9.3 기록 및 Git `--no-ff` 이력 |
| UXAC-8 | `./build.sh test`, `./build.sh test --target app --platform macos`, `./scripts/build_test.sh`, macOS 릴리스 번들 `codesign`, Android dev APK 빌드가 모두 통과한다 | §7 전체 검증 명령 출력 |

---

## 7. 회귀 검증 방법

```bash
# 1. Rust 포맷 검사
cargo fmt --check -p weft-core -p weft-ffi -p weft-macos -p weft-server

# 2. 전체 테스트 및 린트
./build.sh test
./build.sh test --target app --platform macos
./scripts/build_test.sh

# 3. macOS 릴리스 번들 + WidgetKit 서명 검증
./build.sh build --platform macos --mode release
codesign --verify --deep --strict target/macos/Weft.app

# 4. Android dev APK 빌드
./build.sh build --target app --platform android --mode dev
```

---

## 8. 구현 순서, 의존 관계 및 작업 목록 (`UX-01`–`UX-10`)

```mermaid
flowchart TD
    UX01["UX-01: macOS 시작 날짜·시각 및 상대/절대 타임스탬프"] --> UX06["UX-06: 가이드·스펙·매뉴얼 대조"]
    UX02["UX-02: macOS 장치·UI 상태 영속화 및 소스 구분"] --> UX06
    UX03["UX-03: macOS 고정확도 오프라인 모델 설치 제안"] --> UX06
    UX04["UX-04: Android ModelsScreen LLM(Gemma) 상단 노출"] --> UX06
    UX05["UX-05: macOS→Android UI/UX 편의성 이식"] --> UX06
    UX06 --> UX07["UX-07: Cycle 1 독립 검수·개선"]
    UX07 --> UX08["UX-08: Cycle 2 독립 검수·개선"]
    UX08 --> UX09["UX-09: Cycle 3 독립 검수·개선"]
    UX09 --> UX10["UX-10: 최종 검증·설치·플레이 준비"]
```

> `UX-01`–`UX-03`은 모두 `apps/macos/src/main.rs`를 수정하므로 **순차 진행**을 권장한다. `UX-04`·`UX-05`(`apps/android/`)는 `apps/macos/`와 파일이 겹치지 않으므로 필요 시 별도 worktree로 병렬 위임할 수 있다(병합은 메인 세션이 1건씩 `--no-ff`).

### Phase 0 — 기능 구현 및 교차 플랫폼 정렬

#### UX-01 — macOS 녹음 시작 날짜·시각 및 상대/절대 타임스탬프 표시
- **선행**: 없음
- **상태**: `완료`
- **범위**:
  - 로컬 타임존 오프셋 조회 헬퍼(OS `localtime_r` 또는 안전한 `chrono`/`jiff`/`libc`-free `date +%z` 방식 — `unsafe_code = "deny"` 준수)로 `civil_from_unix_ms(..., 9 * 60)` 하드코딩을 제거한다.
  - `render_live`: 녹음 시작 시각(`active_recording_started_at_ms`)을 `YYYY-MM-DD HH:mm:ss`로 카드 상단에 표시하고, 각 실시간 전사 조각(`seg.start_at`)에 `HH:mm:ss (+MM:SS)`를 표시한다(`start_at` 미존재 시 안전한 fallback).
  - `render_history`: 좌측 목록 각 항목에 날짜·시작 시각(`MM-DD HH:mm` 또는 `YYYY-MM-DD HH:mm`) + 길이를, 우측 상세 헤더에 녹음 시작–종료 시각(`YYYY-MM-DD HH:mm:ss – HH:mm:ss`)을, 전사 줄에 절대 시각(`HH:mm:ss`)과 녹음 시작 기준 상대 시각(`+MM:SS`)을 함께 표시한다(원음 범위 밖 표시 규칙 유지).
  - 공통 한/영 포맷 단위 테스트 추가.
- **완료 조건**: `UXAC-1` 충족, `weft-macos` `clippy -D warnings` 0경고·테스트 통과.
- **검증 근거**: `crates/core/src/transcript_format.rs`에 `jiff::tz::TimeZone::system()` 기반 `local_tz_offset_minutes` 및 `format_datetime`/`format_list_datetime`/`format_time_hms`/`format_duration_ms`/`format_relative_offset`/`format_recording_range`/`format_segment_timestamp` 순수 헬퍼와 타임존·자정 경계·장시간 단위 테스트 추가. `apps/macos/src/main.rs`의 하드코딩 `9 * 60` 7곳을 모두 제거하고 `Live`·`History`(목록/상세/전사 줄)에 `UXD-10` 표기 적용. `cargo test -p weft-core transcript_format` (3/3), `cargo clippy -p weft-macos --all-targets -- -D warnings` (0경고), `cargo test -p weft-macos` (31/31, i18n 회귀 포함).
- **남은 쟁점**: 실앱 스크린샷(자정 경계·장시간·라이트/다크/영문) 확인은 `UX-07` Cycle 1에서 수행.

#### UX-02 — macOS 장치·소스·게인·UI 상태 영속화 및 `Live` 입력 소스 구분(`Spacer`/구분선)
- **선행**: `UX-01` (동일 `main.rs` 순차 권장)
- **상태**: `완료`
- **범위**:
  - 영속화 버그 수정: `"selected_mic_uid"`와 `"selected_mic_name"`을 분리 저장하고, 기존 `"selected_mic_name"` 값도 하위 호환으로 읽어 **UID 일치 → 이름 일치 → 시스템 기본 입력 장치 → 첫 번째 장치** 순으로 회귀하며 회귀 시 토스트로 알린다.
  - `refresh_input_devices()`에도 동일 회귀 로직 적용(사라진 장치 참조 잔존 방지).
  - 유사 영속화 대상(`UXQ-3` 기본안): `capture_mode`, `gain_db`(clamp 검증), `sidebar_open`, `zoom_level`(0.8..=1.6 clamp), `show_omi_diagnostics`를 `weft.db` `kv`에 저장·복원한다(시작 시 `zoom_level`은 창 생성 직후 `set_rem_size` 반영).
  - `render_live`의 4모드 `segmented_track`: `마이크` / `시스템 소리` / `마이크+시스템` 묶음과 `Omi BLE` 사이에 `Spacer` + 수직 구분선(`1px` `hairline`)과 그룹 툴팁/보조 라벨로 명확히 시각 분리한다(`docs/18` 선교정 사항 준수).
  - 선택·복원·회귀 순수 함수 단위 테스트 추가.
- **완료 조건**: `UXAC-2`, `UXAC-3` 충족, 재기동 실확인 로그 포함.
- **검증 근거**: `apps/macos/src/prefs.rs`에 `KEY_SELECTED_MIC_UID`/`KEY_SELECTED_MIC_NAME`/`KEY_CAPTURE_MODE`/`KEY_GAIN_DB`/`KEY_SIDEBAR_OPEN`/`KEY_ZOOM_LEVEL`/`KEY_SHOW_OMI_DIAGNOSTICS` 상수, `resolve_input_device`(UID → 이름/구버전 UID → 기본 → 첫 장치 + 회귀 안내), `capture_mode_to_key`/`from_key`, `clamp_gain_db`, `clamp_zoom_level` 및 단위 테스트 2건 추가. `apps/macos/src/main.rs` 창 생성 직후 `set_rem_size` 복원 및 `Live` 입력 소스 트랙을 `Mac 오디오` | 구분선(`1px`) | `외부 기기` `Omi BLE`로 시각 분리. `cargo clippy -p weft-macos --all-targets -- -D warnings` (0경고), `cargo test -p weft-macos` (33/33 통과).
- **남은 쟁점**: 실앱 재기동 영속화 로그와 소스 구분 스크린샷은 `UX-07` Cycle 1에서 확인.

#### UX-03 — macOS 고정확도 오프라인 STT/LLM 모델 설치 제안 및 공용 저장소 연동
- **선행**: `UX-02`
- **상태**: `완료`
- **범위**:
  - [`docs/13-model-selection.md`](13-model-selection.md) §3 및 `crates/server/src/models.rs`의 검증된 URL·크기·SHA-256 정본을 대조해 macOS `Settings > 온디바이스 모델` 상단/전용 섹션에 **고정확도 오프라인 권장 모델 카드**를 구성한다:
    - STT: `Cohere Transcribe 2 (2B, Q8 GGUF, 2.27 GB)` (권장), `Whisper large-v3-turbo Q8 (0.87 GB)` (대안)
    - LLM: `Gemma 4 12B QAT Q4 (6.98 GB)` (24GB Mac 작업 병행 권장), `Gemma 4 26B-A4B QAT Q4 (14.44 GB)` (고정확도 권장)
  - SHA-256이 검증된 공개 URL 항목은 공용 저장소(`~/.local/share/weft/models`, `DeviceOnly` 모드 허용 정책 유지)로 원클릭 다운로드·설치·재설치·삭제를 지원하고, 이미 `weft-server`가 내려받은 모델은 즉시 `설치됨 (공용 저장소)`로 인식한다. URL/SHA-256 미확보 항목은 추측 URL을 넣지 않고 `docs/13` 기준 미연동 사유를 정직하게 적는다.
  - `UXQ-1` 기본안에 따라 `llama-server` 바이너리 번들링은 제외하되, 로컬 `weft-server` 또는 `llama-server` 설치 여부 감지 안내를 제공한다.
- **완료 조건**: `UXAC-4` 충족, URL/SHA-256/디렉터리 감지 단위 테스트 및 `i18n` 회귀 테스트 통과.
- **검증 근거**: `apps/macos/src/platform/offline_models.rs` 신설(`docs/13` §7.2 정본 URL·크기·SHA-256 5파일 일치 대조, `.part` 이어받기·취소·삭제·`DeviceOnly` 가드·로컬 `llama-server`/`weft-server` 감지), `SettingsTab::Models` 상단 고정확도 권장 카드 및 런타임 감지 행 연결, 미사용 `cohere_v2_installed` 제거 및 사용자 문구 내 내부 계획 코드(`DQ-1`/`OP-52`/`OQ-8`) 제거. `cargo clippy -p weft-macos --all-targets -- -D warnings` (0경고), `cargo test -p weft-macos` (36/36, i18n 회귀 포함).
- **남은 쟁점**: 실앱 `Settings > 온디바이스 모델` 스크린샷은 `UX-07` Cycle 1에서 확인.

#### UX-04 — Android `ModelsScreen` 로컬 LLM(`Gemma 4 E2B/E4B`) 상단 노출 및 필터 추가
- **선행**: 없음 (`UX-01`–`UX-03`과 병렬 가능)
- **상태**: `완료`
- **범위**:
  - [`ModelsScreen.kt`](../apps/android/app/src/main/kotlin/org/libreomi/app/ui/ModelsScreen.kt) 상단에 **`전체 | 전사 (STT) | 요약 (LLM)`** 세그먼트 필터(`SingleChoiceSegmentedButtonRow`)와 현재 설치/권장 요약 한 줄을 추가해 `Gemma 4 E2B`·`Gemma 4 E4B`가 스크롤 맨 아래에 묻히지 않고 탭 1회로 바로 보이게 한다.
  - `전체` 뷰에서도 **권장 요약 모델(`Gemma 4 E2B`) 바로가기 카드 또는 섹션 헤더**를 상단 가까이 배치하고, `ModelCard`에 권장 배지·메모리(GPU/CPU)·용도 설명(오프라인 요약/질문)을 명확히 표시한다.
  - `ProcessingScreen.kt:472`의 온디바이스 LLM 선택 경로에서 `gemma-4-e2b`/`e4b` 다운로드 미완료 시 `ModelsScreen` LLM 필터로 바로 이동하는 동선을 연결한다.
  - `values/strings.xml` 및 `values-ko/strings.xml` 동시 추가, `ScreenLogicTest` 필터·상태 테스트 추가.
- **완료 조건**: `UXAC-5` 충족, `./build.sh test --target app --platform android` 0경고·통과.
- **검증 근거**: `feat/2027-01-01-ux04-android-models` (`461eb7d`, `--no-ff` 병합). `ModelsScreen` 상단 `SingleChoiceSegmentedButtonRow`(`전체 | 전사 | 요약`), `FeaturedLlmCard`, `Routes.models(ModelFilter.LLM)` 연결 및 `ProcessingScreen` 미설치 바로가기/스낵바, `ModelInfo` GPU/CPU 메모리 힌트, 한/영 문자열 24줄씩 추가. `mise exec -- ./build.sh test --target app --platform android` 통과(123건, 실패 0, 경고 0, lint 오류 0).
- **남은 쟁점**: 에뮬레이터/실기기 렌더링 및 `ScreensTest` 확인은 `UX-07` 이후 수행.

#### UX-05 — macOS → Android UI/UX 편의성 이식 및 가이드 정합
- **선행**: `UX-04` (동일 `apps/android/` 순차 권장)
- **상태**: `완료`
- **범위**:
  - [`docs/11-ui-guide.md`](11-ui-guide.md) §8 개정 내용에 따라:
    1. `SettingsScreen.kt`: 현재 `기기`/`처리`/`데이터`/`알림`/`일반`/`정보`/`개발자` 구성을 macOS와 동일한 4개 그룹(`처리 · AI`, `오디오 · 기기`, `편집 · 자동화`, `데이터 · 앱` + `개발자` 접힘/하단 분리)과 1줄 평어 설명으로 정렬한다(`Omi 기기` 등 모바일 필수 항목 보존).
    2. `LiveScreen.kt`: `휴대폰 마이크`와 `Omi 웨어러블` 시작/연결 영역을 시각적으로 구분(`Spacer`/섹션 분리)하고, 녹음 중 상태 카드에 **시작 날짜·시각(`YYYY-MM-DD HH:mm:ss`) + 상대/절대 타임스탬프**를 표시하며, 빠른 `전체 복사` 액션을 제공한다(외부 오디오 파일 가져오기는 모바일 범위 적합성 검토 후 가이드에 반영/차이 명시).
    3. `HistoryScreen.kt`·`ConversationScreen.kt`: 목록·상세 헤더의 녹음 시작 날짜·시각과 전사 줄 상대/절대 시각 표기를 macOS `UX-01`과 일관되게 맞춘다.
    4. `AboutScreen.kt`: macOS와 동일하게 빌드 메타데이터 `전체 복사` 편의 확인·보완.
  - `values/strings.xml`·`values-ko/strings.xml` 동시 추가 및 `ScreenLogicTest`/`ThemeTest` 통과.
- **완료 조건**: `UXAC-6` 충족, Android `lintDebug` 오류 0건·컴파일 경고 0건·dev APK 빌드 통과.
- **검증 근거**: `feat/2027-01-01-ux05-android-ux-parity` (`076a247`, `--no-ff` 병합). `TimeFormats.kt`(OS 로컬 TZ 주입 가능 `java.time`), `SettingsScreen` 4그룹 + 접힘형 `개발자`, `LiveScreen` 소스 구분·시작 시각·`전체 복사`, `HistoryScreen`/`ConversationScreen` `UXD-10` 포맷, `AboutScreen` `전체 복사` 문구 정렬, `ScreenLogicTest` 테스트 및 `ScreensTest` 정규식 갱신. `./build.sh test --target app --platform android` 통과(125건, 실패 0, 경고 0, lint 오류 0, 기존 warning 32건), dev APK 빌드 통과(84M).
- **남은 쟁점**: Android `LiveScreen` 백그라운드 재진입 시 코어 `SessionSnapshot.started_at_ms` 미노출 한계는 `docs/11-ui-guide.md`에 기록됨. 에뮬레이터 `ScreensTest`와 화면 렌더링은 `UX-07` 이후 수행.

#### UX-06 — 문서·가이드·매뉴얼 정합성 대조
- **선행**: `UX-01`–`UX-05`
- **상태**: `완료`
- **범위**: `docs/11-ui-guide.md`, `docs/13-model-selection.md`, `docs/18-desktop-ui-guide.md`, `docs/specs/*`, `docs/manual/{macos,build}.md`, `README.md`(≤150줄 유지), `SUMMARY.ko.md`가 Phase 0 결과와 일치하는지 확인·보정한다.
- **완료 조건**: 문서·코드 불일치 0건, 내부 링크 깨짐 0건, `README.md` 150줄 이하 유지.
- **검증 근거**: `docs/11-ui-guide.md`(4그룹/개발자 접힘/LLM 필터/외부 파일 가져오기 플랫폼 차이/`LiveScreen` 시작 시각 한계), `docs/18-desktop-ui-guide.md`(모델 관리 섹션 순서·런타임 감지), `docs/manual/macos.md`(타임스탬프·영속화·고정확도 오프라인 모델 안내) 갱신. `README.md` 141줄 확인(≤150).
- **남은 쟁점**: 없음.

### Phase 1–3 — 재귀적 검수·개선 루프 (최소 3사이클)

#### UX-07 — Cycle 1: 독립 검수 → Top 3(+추가/사소) → 구현·검증·병합
- **선행**: `UX-06`
- **상태**: `완료`
- **완료 조건**: §4 증거 묶음 수집 → 새 독립 검수 에이전트 평가 → §9.2 기록 → 가이드 선교정 → Top 3(+추가/사소) 구현·검증 → `--no-ff` 병합, 임시 파일 삭제.
- **검증 근거**: macOS `fix/2027-01-01-ux07-c1-fixes`(`9258829`, `--no-ff` 병합, clippy 0경고·36/36·codesign OK), Android `fix/2027-01-01-ux07-c1-android`(`b962dcd`, `--no-ff` 병합, 126/126·경고 0·lint 오류 0·WCAG AA 대비 개선). `/tmp/weft-ux-audit-c1` 삭제 완료.
- **남은 쟁점**: 없음(Cycle 2 `UX-08`에서 시각 재확인).

#### UX-08 — Cycle 2: Cycle 1 산출물 재투입 검수 → Top 3(+추가/사소) → 구현·검증·병합
- **선행**: `UX-07`
- **상태**: `완료`
- **완료 조건**: Cycle 1 병합 산출물 재투입 → 새 독립 검수 에이전트 평가 → §9.2 기록 → 가이드 선교정 → 구현·검증 → `--no-ff` 병합, 임시 파일 삭제.
- **검증 근거**: macOS `fix/2027-01-01-ux08-c2-macos`(`38feaa3`, `--no-ff` 병합, clippy 0경고·36/36·codesign OK), Android `fix/2027-01-01-ux08-c2-android`(`4973c3c`, `--no-ff` 병합, 126/126·경고 0·lint 오류 0). `/tmp/weft-ux-audit-c2` 삭제 완료.
- **남은 쟁점**: 없음(Cycle 3 `UX-09`에서 시각 재확인 완료).

#### UX-09 — Cycle 3: Cycle 2 산출물 재투입 검수 → Top 3(+추가/사소) → 구현·검증·병합
- **선행**: `UX-08`
- **상태**: `완료`
- **완료 조건**: Cycle 2 병합 산출물 재투입 → 치명 결함 0건(잔존 시 `Cycle 4` 추가) → §9.2·§9.3 갱신 → `--no-ff` 병합, 임시 파일 삭제.
- **검증 근거**: macOS 6장(`Calendar`·`About 389ad1dc`·`NBSP`·`History`·`Models`) + Android 에뮬레이터 8장(Dark/Light, 동일 높이·Mauve 활성 세그먼트, `OP-52` 제거, `⇄` 아이콘, `01:37` 통일) 기반 독립 검수 완료 → **`치명 결함: 0건` (Cycle 4 불필요)**. 경미 Top 3 + 사소 문구 정리까지 `fix/2027-01-01-ux09-c3-polish`에 반영. `/tmp/weft-ux-audit-c3` 삭제 완료.
- **남은 쟁점**: 미캡처 항목(macOS Light Latte, 녹음 중 활성 화면, Android `Developer` 접힘 행·한국어·200% 글꼴·실기기 BLE)은 `UX-10` 체크리스트에 기록.

#### UX-10 — 최종 전체 검증·설치 및 소유자 플레이 준비
- **선행**: `UX-09`
- **상태**: `완료`
- **범위**: §7 전체 검증 실행, 이 머신 `/Applications/Weft.app` 릴리스 설치·`codesign`·실행 확인, 연결된 Android 기기 dev APK `adb install -r --user 0` 설치, `crates/server` 코드 변경이 있으면 로컬(`org.weft.server`)·`darkshire`(`weft-server.service`) 재배포(`UXD-12`), 소유자 플레이 체크리스트 정리(`push`는 별도 요청 시).
- **완료 조건**: `UXAC-7`, `UXAC-8` 충족, `git status` 클린, `main` 병합 완료.
- **검증 근거**:
  - `git diff --name-only 0141bfc..HEAD -- crates/server/` 결과 0건(`UXD-12`에 따라 로컬·`darkshire` 서버 재배포 불필요).
  - `cargo fmt --check -p weft-core -p weft-ffi -p weft-macos -p weft-server` 통과.
  - `./scripts/build_test.sh` 통과(`45건 통과`).
  - `./build.sh test` 통과(`weft-core` 338/11/3/4, `weft-server` 48/2/8/2/23, Android 단위+린트 `BUILD SUCCESSFUL`).
  - `./build.sh test --target app --platform macos` 통과(`clippy -D warnings` 0경고, 36/36).
  - `./build.sh build --platform macos --mode release` + `codesign --verify --deep --strict target/macos/Weft.app` 통과 → `/Applications/Weft.app` 설치(`0.1.0`/`1`, `codesign` OK, 실행 PID `53343`).
  - `./build.sh build --target app --platform android --mode dev` 통과(`114M`) → 연결 Android 3대(`TB322FC` `100.64.135.37:35423`, `2412DPC0AG` `100.64.41.26:44397`, `SM-F966N` `100.97.102.38:34559`) `adb install -r --user 0` 전건 `Success`(`rodin` mDNS 중복 별칭 1회로 통합 설치).
- **남은 쟁점**: `origin/main` `push`는 별도 요청 시까지 보류(`UXD-12`). 미확인 항목(macOS Light Latte 전면, 양 플랫폼 녹음 중 활성 화면, Android `Developer` 접힘 행·한국어·200% 글자 크기·실기기 `ScreensTest`, 실제 2.27–14.44 GB 다운로드·`Omi BLE`·물리 마이크 분리)은 소유자 실사용 확인 대상으로 남김.

---

## 9. 인계 방법 및 진행 기록

### 9.1 세션 인계 규칙

1. 실행 세션 시작 시 §3(확정·가정·미결)과 §8(작업 상태)을 먼저 읽는다. 소유자가 `UXQ-1`–`UXQ-4`에 답했으면 §3.2로 승격하고, 미답변이면 §3.3/§3.4 기본안으로 진행하되 무단 `push`·원격 재배포는 하지 않는다.
2. 작업을 시작·차단·완료할 때마다 같은 브랜치에서 §8의 상태·검증 근거·남은 쟁점과 §9.3 진행 기록을 갱신한다.
3. 문맥 압축 전·마일스톤마다 핵심 결정·변경 경로·다음 단계를 §9.2와 §9.3에 남겨 문서만으로 즉시 이어갈 수 있게 한다.

### 9.2 사이클별 독립 검수 기록

| 사이클 | 검수 입력본 | 선정 Top 3 (+추가 항목) | 사소한 즉시 수정 (미산입) | 반영 브랜치 / 검증 결과 |
|--------|-------------|-------------------------|---------------------------|-------------------------|
| Cycle 1 (`UX-07`) | macOS 합성 DB 8장(`Dark Mocha`, 한/영, 자정/장시간, 축소/120%) + 영속화 KV + 핵심 코드 대조 | **Top 3**: ① 토스트 영구 잔류(하단 가림) ② `Live` 미설치 배너 버튼 장문 팽창 ③ `Live` `전체 복사`가 `History` 복사 및 유휴 활성. **추가**: ① 오프라인 대용량 확인/진행률/배지/동적 런타임 감지 ② `History` 화자 선택/병합 확인/마커 시각 ③ Android `SettingsScreen` `GroupDescription` 분리 박스 ④ Android `FeaturedLlmCard` 직접 CTA | `Settings > 모델` 중복 부제 제거, `고정(Pin)`/`입력 증폭`/`마이크 + 시스템`, 짧은 회귀 토스트, `History` 300px 폭, 툴바 중첩 테두리 제거 | `fix/2027-01-01-ux07-c1-fixes`(`9258829`), `fix/2027-01-01-ux07-c1-android`(`b962dcd`) 병합 완료 |
| Cycle 2 (`UX-08`) | macOS 9장(`Dark Mocha`, 토스트 자동 해제/배badge/2GB 확인/영문 120%) + Android 에뮬레이터 `DemoActivity` 9장(`Dark`/`Light`) | **Top 3**: ① Android `ModelsScreen` 세그먼트 필터 2줄 계단식 높이 불일치 ② Android `(OP-52)` 내부 코드 및 영문 `Gemma 4` 하드코딩 ③ Android Dark Mocha 활성 세그먼트 무채색 대비 약화. **추가**: ① Android `ConversationScreen` 치환 아이콘 모호성(`ic_pencil` 중복) ② Android `FeaturedLlmCard` 2줄 적층 하단 CTA 잘림 ③ macOS `History` `마커 추가` 테두리 + 런타임 감지 경로 축약 ④ Android 목록(`01:37`)↔상세(`1m 37s`) 길이 형식 통일 | macOS NBSP(`31.9 MiB`), `원본 오디오 없음` 축약, `보관 설정` 글자 토큰 교정, `About` 라이선스 고지 보강, Android 미설치+선택 상태 문구 정리 | `fix/2027-01-01-ux08-c2-macos`(`38feaa3`), `fix/2027-01-01-ux08-c2-android`(`4973c3c`) 병합 완료 |
| Cycle 3 (`UX-09`) | macOS 6장(`Calendar`·`About 389ad1dc`·`Live`·`History`·`Models`·영문 120%) + Android 에뮬레이터 8장(`Dark`/`Light`) | **`치명 결함: 0건`**(Cycle 4 불필요). 경미 Top 3: ① macOS 배너 버튼 표면 대비(`1.02:1` → `p.thumb`) ② macOS `Calendar` 길이 `01:05:12` ↔ `History` `1:05:12` 통일 ③ Android `FeaturedLlmCard` 미설치 선택 안내 누락 보완 | `Whisper` 설명 어미 통일, `표시 중인 캘린더 0개` 문구 교정 | `fix/2027-01-01-ux09-c3-polish` 병합 |

### 9.3 진행 기록

| 날짜 | 작업 | 요약 및 검증 근거 | 브랜치 |
|------|------|-------------------|--------|
| 2027-01-01 | 계획 수립 | `2ea5231` 기준 실측(`selected_mic_name` uid/name 불일치, `capture_mode`/`gain_db`/`sidebar_open`/`zoom_level` 미영속, `Live`/`History` 시작 날짜·시각 및 KST 하드코딩, macOS 고정확도 모델 제안 부재, Android `Gemma 4 E2B/E4B` 15행 하단 매몰, `SettingsScreen` 4그룹 가이드 drift) 기반 `UX-01`–`UX-10` 계획 작성 및 가이드(`docs/11`·`18`)·목차(`AGENTS.md`·`README.md`) 연결 | `docs/2027-01-01-ux-parity-models-timestamp-plan` |
| 2027-01-01 | 결정 확정 | `UXQ-1`–`UXQ-4` 소유자 답변 반영(`UXD-9`–`UXD-12`로 승격; 서버 코드 변경 시에만 로컬·`darkshire` 재배포, `push`는 별도 요청 시) | `docs/2027-01-01-ux-confirm-decisions` |
| 2027-01-01 | UX-01 | 코어 `transcript_format` 로컬 TZ·날짜/시각/상대/범위 포맷 헬퍼 + 단위 테스트 추가, macOS `9 * 60` 하드코딩 7곳 제거 및 `Live`/`History` `UXD-10` 타임스탬프 적용(`icons/history.svg` 사용). `weft-core` `transcript_format` 3/3, `weft-macos` clippy 0경고·31/31 통과 | `feat/2027-01-01-ux01-macos-timestamps` |
| 2027-01-01 | UX-02 | `apps/macos/src/prefs.rs` 신설로 `selected_mic_uid`/`name`·`capture_mode`·`gain_db`·`sidebar_open`·`zoom_level`·`show_omi_diagnostics` 영속화/회귀 복원 구현, `Live` 트랙 `Mac 오디오` \| 구분선 \| `외부 기기` 분리. `weft-macos` clippy 0경고·33/33 통과 | `feat/2027-01-01-ux02-macos-persistence-source-split` |
| 2027-01-01 | UX-03 | `apps/macos/src/platform/offline_models.rs` 신설(Cohere 2B/Whisper turbo/Gemma 4 12B·26B-A4B 정본 URL·SHA-256, 이어받기·취소·삭제·런타임 감지), `Settings > 온디바이스 모델` 상단 배치. `weft-macos` clippy 0경고·36/36 통과 | `feat/2027-01-01-ux03-macos-high-accuracy-models` |
| 2027-01-01 | UX-04 | Android `ModelsScreen` 상단 `전체 \| 전사 \| 요약` 필터, `FeaturedLlmCard`, `ProcessingScreen` LLM 필터 직행, 한/영 문자열·단위 테스트 추가. `./build.sh test --target app --platform android` 123/123, 경고 0, lint 오류 0 | `feat/2027-01-01-ux04-android-models` (`461eb7d`) |
| 2027-01-01 | UX-05 | Android `TimeFormats.kt`, `SettingsScreen` 4그룹 + 접힘형 `개발자`, `LiveScreen` 소스 구분·시작 시각·`전체 복사`, `History`/`Conversation` `UXD-10` 타임스탬프, `About` `전체 복사` 정렬. Android 테스트 125/125, 경고 0, lint 오류 0, dev APK 84M | `feat/2027-01-01-ux05-android-ux-parity` (`076a247`) |
| 2027-01-01 | UX-06 | `docs/11`, `docs/18`, `docs/manual/macos.md`, `docs/20` Phase 0 결과 대조·갱신 (`README.md` 141줄) | `docs/2027-01-01-ux06-docs-sync` |
| 2027-01-01 | UX-07 (macOS) | Cycle 1 독립 검수 Top 3(토스트 5초 자동 해제+`×`/클릭 닫기, 배너 버튼 크기 축약, `Live` 전용 `copy_live_transcript`+조건부 노출) + 추가(오프라인 배지·2GB 확인·진행률·동적 런타임 감지, `History` 화자 선택/병합 확인/마커 시각) + 사소 5건 반영. `weft-macos` clippy 0경고·36/36·codesign OK | `fix/2027-01-01-ux07-c1-fixes` (`9258829`) |
| 2027-01-01 | UX-07 (Android) | `Common.kt` `Section` description 분리, `FeaturedLlmCard` 직접 `Install E2B`/`Use` CTA + WCAG AA 대비 개선(`4.49:1 → 7.34:1`). 126/126·경고 0·lint 오류 0 | `fix/2027-01-01-ux07-c1-android` (`b962dcd`) |
| 2027-01-01 | UX-08 | macOS `History` 테두리 정리·런타임 `~/` 2행·`NBSP`·라이선스 고지(`38feaa3`), Android `All \| Speech \| Summary` 동일 높이/Mauve 활성·`OP-52` 제거·`⇄` 아이콘·`01:37` 통일·미설치 선택 문구(`4973c3c`) 병합 완료 | `fix/2027-01-01-ux08-c2-{macos,android}` |
| 2027-01-01 | UX-09 | Cycle 3 독립 검수 **`치명 결함: 0건`**(Cycle 4 불필요, WCAG AA HEX 실측 전 항목 통과). 경미 Top 3(macOS 배너 버튼 `p.thumb`·`Calendar` `format_duration_ms`·Android `FeaturedLlmCard` 미설치 선택 안내) + 문구 2건 반영 | `fix/2027-01-01-ux09-c3-polish` (`519d092`) |
| 2027-01-01 | UX-10 | §7 전체 검증(`fmt`·`build_test.sh` 45/45·`./build.sh test`·macOS 36/36·release `codesign`·Android dev APK 114M) 통과, `crates/server` 변경 0건(재배포 불필요). `/Applications/Weft.app` 설치·실행(PID `53343`) 및 Android 3대(`TB322FC`·`2412DPC0AG`·`SM-F966N`) `adb install -r --user 0` 완료(`push` 미실행) | `docs/2027-01-01-ux10-done` |
