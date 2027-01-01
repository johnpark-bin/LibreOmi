# 18 — macOS 데스크톱 UI/UX 가이드 (Weft TO-BE 디자인 시스템)

Weft macOS 데스크톱 앱(`apps/macos`, `Weft.app`)의 **TO-BE UI/UX 기준**이다.
Apple **macOS Tahoe(Liquid Glass)** 가이드라인, **Linear**·**Raycast**·**Craft**의 고밀도 정숙함(High-Craft Restraint),
그리고 Android **Material 3 Expressive**([`11-ui-guide.md`](11-ui-guide.md)) 및 자체 서버([`14-server-ui-guide.md`](14-server-ui-guide.md))와의
교차 플랫폼 일관성을 하나로 묶는다.

- 갱신 날짜: 2027-01-01 (Apple macOS Tahoe Liquid Glass Navigation-Only 원칙, Linear/Raycast/Craft 패턴 반영).
- 근거: [`17-macos-desktop-plan.md`](17-macos-desktop-plan.md) `DT-01`, `DD-15`–`DD-17`, `DA-1`–`DA-3`.

## 1. 핵심 디자인 철학 (4원칙)

1. **Navigation-Only Glass, Opaque Content**:
   - 투명도·빛 굴절·미세 음영은 내비게이션 계층(사이드바·헤더·플로팅 토스트·상태 배지)에만 절제해 쓴다.
   - 본문·전사문·설정 폼·목록 등 **읽고 조작하는 영역은 항상 불투명하고 대비 높은 표면**을 유지한다.
2. **No Border Soup (테두리 중첩 금지)**:
   - 카드 안의 카드, 테두리 안의 테두리 버튼을 나열하지 않는다.
   - 깊이(Hierarchy)는 **4단계 톤 차이(`canvas` → `sidebar` → `card` → `control`)**와 **단일 1px 헤어라인(`hairline`)**으로만 구분한다.
3. **One Focal Action & Restrained Color**:
   - 한 화면의 주 동작은 단 하나(`accent`, 녹음 중지 시 `recording`)만 채움 버튼으로 강조한다.
   - 나머지는 부드러운 중립 표면(`control`)이나 텍스트/아이콘 버튼으로 가라앉힌다.
4. **Plain-Language Control Pairs (Settings 원칙)**:
   - 공대생식 옵션 버튼 나열을 지양한다. 모든 설정 화면은 **macOS System Settings 마스터-디테일 구조**(좌측 그룹 목록 / 우측 인셋 그룹 폼)를 따르며, 각 행은 **왼쪽(제목 + 1줄 쉬운 동작 설명) / 오른쪽(토글 스위치·세그먼트 컨트롤·단일 버튼)** 정렬로 배치한다.

## 2. 디자인 토큰 (`apps/macos/src/theme.rs`)

### 2.1 표면·글자·상태 색 (Catppuccin Latte/Mocha · Mauve 보라 강조, 라이트/다크 자동 대응)

| 역할 | Dark (Mocha) | Light (Latte) | 쓰임 |
|------|--------------|---------------|------|
| `canvas` | `#1E1E2E` (`Base`) | `#EFF1F5` (`Base`) | 우측 작업 영역 바탕 |
| `sidebar` | `#181825` (`Mantle`) | `#E6E9EF` (`Mantle`) | 좌측 레일·설정 카테고리 목록 |
| `card` | `#252636` (Base–Surface0) | `#FFFFFF` | 불투명 인셋 그룹 카드·대화 상세 |
| `elevated` | `#313244` (`Surface0`) | `#E6E9EF` (`Mantle`) | 세그먼트 트랙·재생 바·보조 표면 |
| `thumb` (활성 세그먼트) | `#45475A` (`Surface1`) | `#FFFFFF` (`surface`) | 다크·라이트 모두 트랙 위로 명확히 떠오르는 활성 세그먼트 |
| `hairline` | `#45475A` (`Surface1`) | `#CCD0DA` (`Surface0`) | 구분선·최소 외곽선(단일 계층) |
| `text` | `#CDD6F4` (`Text`) | `#4C4F69` (`Text`) | 기본 제목·본문 |
| `text_secondary` | `#BAC2DE` (`Subtext1`) | `#5C5F77` (`Subtext1`) | 설명·보조 메타 |
| `text_tertiary` | `#A6ADC8` (`Subtext0`) | `#55586E` (Subtext0 AA 보정) | 타임스탬프·섹션 소제목 |
| `primary` / `onPrimary` | `#CBA6F7` (`Mauve`) / `#11111B` | `#7227D6` (Mauve AA) / `#FFFFFF` | 시작 버튼·유일한 주 강조·선택 상태 |
| `primaryContainer` | `#3D2C59` / `#EFE2FE` | `#E8DCF9` / `#5C1CB8` | 활성 내비게이션·선택 배지 바탕 |
| `recording` / `onRecording` | `#D20F39` (Latte Red) / `#FFFFFF` | `#D20F39` (Latte Red) / `#FFFFFF` | **녹음 중 표시·듣기 중지 버튼 전용** |
| `error` | `#F38BA8` (`Red`) | `#B80D32` (Red AA) | 실패·파괴적 삭제 전용 (`recording`과 구분) |
| `warn` | `#F9E2AF` (`Yellow`) | `#805000` (Yellow AA) | 일시 중지·주의·`PrivateOnly` 배지 |
| `ok` / `onOk` | `#A6E3A1` (`Green`) / `#11111B` | `#266B1A` (Green AA) / `#FFFFFF` | 정상·`DeviceOnly` 배지 |

> **참고**: 다크 모드(Mocha)의 밝은 `Mauve`(`#CBA6F7`)·`Green`(`#A6E3A1`) 위에는 반드시 어두운 글자(`#11111B` `Crust`)를 올려 9:1 이상의 대비를 유지한다. 하드코딩된 `0xFFFFFF` 글자는 쓰지 않는다.

### 2.2 동심 곡률(Concentric Radii) & 타이포 리듬

- **곡률**: `card` = `14px`, `row/input/button` = `8px`, `segmented thumb` = `6px`, `badge/switch/primary pill` = `999px`.
- **간격(4pt 배수)**: `4` / `8` / `12` / `16` / `20` / `24` / `32` px.
- **확대/축소(`Cmd+=`/`Cmd+-`/`Cmd+0`)**: `window.set_rem_size(px(16.0 * zoom_level))` (`0.8` ~ `1.6`, 기본 `1.0`)으로 앱 전체 타이포·행간이 **실시간 비례 확대·축소**되어야 한다.

## 3. 화면별 TO-BE 구조 및 통일 Right Pane 문법

모든 우측 패널(Right Pane)은 고정 좁은 폭으로 좌측에 쏠리지 않게 **`w_full()` 유동 레이아웃 + 일관된 페이지 헤더(20px Lucide 아이콘 + 제목 + 1줄 설명 + 우측 보조 액션)** 문법을 따른다.

- **오른쪽 끝 줄바꿈·경계 규칙(전 화면 공통 필수)**:
  - 분할 화면의 고정폭 좌측 목록에는 `.flex_shrink_0()`을 건다.
  - 가변폭 우측 패널과 모든 긴 텍스트 컬럼(전사문, 메모리, 태스크, 채팅, 캘린더 일정, 입력란 래퍼, 설정 설명)에는 **`.flex_1().min_w_0()`**을 건다.
  - 우측 액션 버튼·타임스탬프 칩·아이콘에는 **`.flex_shrink_0()`**을 걸어 어떤 길이의 문장이 와도 오른쪽 끝을 맞춰 자연스럽게 줄바꿈되고 버튼이 잘리지 않게 한다.

| 화면 | TO-BE 레이아웃 (macOS) | 교차 플랫폼 정렬 (`Android` / `Server`) |
|------|------------------------|-----------------------------------------|
| **공통 프레임** | 좌측 **2단 접이식 사이드바**: 펼침(224px: 브랜드 마크+`Weft`+우측 `panel-left-close`, Lucide 아이콘+이름+우측 단축키 `⌘1..5`/`⌘,`) ↔ 접힘(64px 아이콘 레일: 브랜드 마크/`panel-left-open`, 중앙 아이콘 목록). **계정이 없으므로 하단 사용자 아바타/프로필 영역은 두지 않는다.** 단축키 **`Ctrl+Z`**(`Cmd+Z` Undo 보존) 또는 `Opt+Cmd+S`로 토글 | Android 하단 탭/레일, Server 상단 상태바 |
| **실시간 (`Live`)** | 통일 유동 폭(`w_full()`). 입력 소스 선택 트랙은 **Mac 오디오(`마이크`/`시스템 소리`/`마이크+시스템`)와 외부 웨어러블(`Omi BLE`)을 `Spacer`/수직 구분선(`1px hairline`)으로 명확히 분리**한다. 상태별 버튼 색은 Android `LiveScreen` 기준선 엄수: 대기=`primary`/`onPrimary`+`mic`, 녹음 중=`recording`(`#D20F39`)/`onRecording`+`circle-stop`, 일시 중지=`warn`+`play`. 히어로 보조 줄에 선택된 온디바이스 STT 모델명/준비 상태를 표시하고, 미설치·런타임 부재 시 `LiveOnDeviceBanner`로 `TinyASR` 팩 받기 / `Cohere` `llama.cpp b13678` 1클릭 설치 / `Whisper` `brew install whisper-cpp` 명령 복사 / `온디바이스 모델` 탭 이동을 분기 안내한다. 녹음 중에는 시작 날짜·시각(`YYYY-MM-DD HH:mm:ss`, 로컬 타임존)과 발언별 절대/상대 시각(`HH:mm:ss (+MM:SS)`)을 표시하며, 선택 장치(`uid` 우선/`name` 폴백)·`capture_mode`·`gain_db`는 재기동 후 유지·미존재 시 기본값으로 회귀한다 | Android `LiveScreen` 상태색·아이콘·소스 구분·시작 시각 동일 |
| **처리 구성 (`Settings`)** | **전체 처리 시나리오 전용(`setting_row` 그리드)**: (1) `보안 · 전송 정책`, (2) `전사 · 요약 경로`(`STT`·`대화 자동 요약` 스위치·`LLM`·전사 언어; `STT`/`LLM == OnDevice`일 때 활성 온디바이스 모델 선택기 `TinyASR`/`Cohere 2B`/`Whisper turbo` · `Gemma 4 12B`/`26B-A4B` 표시), (3) `단계별 Fallback 순서`(추가·삭제·↑/↓ 이동 및 클라우드 포함 경고), (4) `원본 오디오 보관`. 개별 모델·서버 설정은 같은 계층의 `온디바이스 모델` / `클라우드 모델` / `자체 서버` 탭으로 분리하고 미설정 시(`processing_backend_gaps`·`chat_llm_blocker`) 해당 탭 바로가기를 둔다 | Android `ProcessingScreen` 동일 시나리오 구성 |
| **클라우드 모델 (`Settings`)** | **제공자별 독립 카드 + 엄격한 좌측 정렬**: 클라우드 전사(Gemini/Deepgram)·클라우드 요약(OpenAI/Gemini/Anthropic/Custom) 제공자별 API 키 저장 상태(`설정됨`/`미설정`)·저장·삭제, 제공자별 선택 모델 보존, 전 제공자 `/models` 엔드포인트 조회·선택(미지원 시 직접 입력 폴백), **`Custom` 선택 시에만** 엔드포인트 URL·프리셋(`OpenCode Go`, `OpenRouter`, `Ollama`)·범용 추가 HTTP 헤더(`{{session_id}}` 치환, 입력 마스킹 및 저장 후 임의 값 비노출·교체 방식) 표시, **선택 제공자 직접 `연결 테스트`(`test_cloud_llm`, `DeviceOnly` 비활성)** | Android `CloudModelsScreen` · Server `경로` 동등 |
| **로컬 ACP (`Settings`, macOS 전용)** | **로컬 코딩 하네스 직접 연동(`SettingsTab::Acp`)**: `claude-haiku`, `claude-sonnet`, `codex`, `antigravity`, `opencode`, `custom`(사용자 지정 ACP 커맨드·셸 미사용) 6종 프리셋 선택·설치/로그인 자동 진단·복사 가능한 설치 명령·비블로킹 연결 테스트(`test_acp_llm`). 외부 제공자로 전송하므로 `Standard` 정책에서만 허용(`PrivateOnly`/`DeviceOnly` Fail-Closed 차단) | macOS 데스크톱 특수성(§3.1) |
| **자체 서버 (`Settings`)** | **다중 서버 프로파일 관리**: 서버 추가 및 등록된 각 서버의 **편집 모드**(표시 이름·URL·활성/비활성 토글·Keychain 토큰 상태/교체/삭제·우선순위 ↑/↓ 이동·개별 `연결 시험`·삭제 확인) | Android `ServersScreen` 완전 동등 |
| **공용 모델 저장소** | macOS/Linux 공용 경로: `WEFT_MODELS_DIR` → `$XDG_DATA_HOME/weft/models` → **`~/.local/share/weft/models`**(`Weft.app`·`weft-server` 공유, 기존 `Weft/models`·`weft-server/models` 자동 인식). macOS 실행 모델(`TinyASR`, `Cohere Transcribe 2 2B Q8`, `Whisper large-v3-turbo Q8`, `Gemma 4 12B/26B-A4B QAT Q4`)을 관리하며, 하단 `기타 모델 안내`에 모바일 전용(`Nemotron 3.5`) 등 안내를 둔다 | Android는 OS 샌드박스로 앱 전용 `filesDir/models` 유지 |
| **기록 (`History` ↔ `Calendar`)** | 상단 `목록` \| `캘린더` 세그먼트 전환. **목록**: 좌측 300px 검색·목록(제목·빈 요약 시 전사 발췌 `preview` 최대 2줄·`weft_core::search` 기반 검색 매칭 스니펫 강조·시각·길이·Pin·다중 선택·전체 선택·일괄 삭제 확인) / 우측 전체 가변 읽기 캔버스(**제목·요약 수동 편집 `Cmd+E`·`편집` 메뉴·Enter 저장/Esc 취소·IME 조합 중 제출 방지 및 빈 제목 빠른 `제목 입력` CTA·`자동 요약 꺼짐` 배지**, **대화 내 검색 `Cmd+F`(문맥 분기)·`Alt+Cmd+F`(대화 내 직행) 하이라이트·건수 `N / M`·`Enter`/`Shift+Enter` 및 `↑`/`↓` 순환 점프·첫 매칭 스크롤**, 컴팩트 Lucide 툴바: 복사·다시 요약 확인·중간 분할·화자 병합·Pin·삭제, 마커, 전사 조각 수정·가리기·원문/교정 토글·원문 복원·교정 제안 수락/무시/직전 되돌리기·조각→메모리 추가, `▶ MM:SS` 원음 앵커 점프 재생). **캘린더**: **고정 6주 × 7열(42칸) 월간 그리드**(이전 달·다음 달 날짜 포함). `sidebar` 외곽 프레임 안에 현재 달=`surface`(무테두리 톤 분리), 인접 월=`bg`(후경)+불투명 `subtle` 숫자·`M/1` 표기·`cal_badge_muted`/`muted` 배지로 일괄 투명도 없이 WCAG AA(4.5:1)를 유지하고 클릭 시 해당 월로 이동한다. **아젠다에서 대화를 클릭해도 `목록` 뷰로 전환하지 않고 좌측 6주 월간 캘린더를 유지한 채 우측 패널을 `아젠다 ↔ 인라인 대화 상세`로 전환한다**(`render_conversation_detail` 공용 헬퍼, `Cmd+E` 인라인 유지, 다른 날짜 클릭 시 즉시 전환). `오늘`은 `선택`과 독립된 `2px today_ring` 앰버 링으로 표시하며, `이전 달`/`다음 달` 이동 시 선택 일자를 유지(말일 클램핑)한다. 격자 범위에 대해 직접 조회해 검색어/100건/±365일 제한과 자정 넘김 누락을 방지하고, 보라(녹음)·초록(일정) 배지는 접두 기호 없이 건수만 표기하며 범례는 그리드 하단에 둔다. 아젠다는 시작–종료 시각과 `MM:SS`/`H:MM:SS` 길이를 함께 적는다. 주말에 `danger` 색을 쓰지 않는다. (모바일 `Week` 전환은 좁은 화면용 의도된 차이로 둔다) | Android `HistoryScreen` + `ConversationScreen` + `HistoryCalendar` 동등 (Fold/태블릿 2패인·1패인 복귀 캐시·검색 하이라이트 포함) |
| **메모리·태스크** | 통일 유동 폭(`w_full()`). 상단 입력 컴포저(IME 가드 `Enter` 제출·빈 입력 포커스/인라인 오류·토스트, 오류 삼킴 제거) → 단일 불투명 카드 내부 헤어라인 행(메모리 인라인 수정 `update_memory`·삭제, `Tasks` 원형 체크·제목 수정·기한 `YYYY-MM-DD[ HH:MM]`/`내일 09:00`/`기한 해제`·기한 정렬 및 지남 표시·삭제) | Android `MemoriesScreen` / `TasksScreen` 동등 |
| **질문하기 (`Chat`)** | 통일 유동 폭(`w_full()`). 대화 스트림(사용자 `accent_soft` 우측 정렬, 응답 `card` 좌측 정렬, `Event::Thinking`/`Answer`/`AnswerFailed` 실시간 반영·중복 전송 방지·미설정/`Disabled`/`PrivateOnly`/`DeviceOnly` 차단 배너 및 `처리 구성`/`클라우드 모델`/`자체 서버` 바로가기·`source_conversation_id` 원본 대화 이동) + 입력 컴포저(`Enter` 제출·빈 입력 안내) | Android `ChatScreen` 동등 |
| **설정 (`Settings`)** | **macOS System Settings 마스터-디테일**: 좌측 200px 그룹 카테고리 목록(`처리 · AI` / `오디오 · 기기` / `편집 · 자동화` / `데이터 · 앱`) + 우측 `w_full()` 인셋 그룹 폼(왼쪽: 제목+1줄 설명 / 오른쪽: **토글 스위치·세그먼트 컨트롤·단일 버튼**). **중복 외곽 카드 래핑 및 하단 중복 `Weft 정보` 버튼 금지.** 내부 계획 코드(`DQ-2` 등)나 타 플랫폼 비교 문구는 사용자 UI에 노출하지 않고 평어로 적는다 | Android `SettingsScreen` 동일 4그룹·1줄 설명 유지 |
| **로컬 캘린더 선택** | `[✓]`/`[ ]` ASCII 텍스트 체크 금지. EventKit 권한 배지 + `source_name`별 `inset_group`(**계정 헤더 `N/M` + 전체 선택/해제 토글**) + 행마다 **실제 슬라이딩 `toggle_switch`** | Android `CalendarSettingsScreen` `TriStateCheckbox` 계정 그룹 동등 |
| **온디바이스 모델** | **유형별 3대 그룹핑(`전사 모델 (STT)` / `추론 · 번역 모델 (LLM)` / `공용 화자 구분 모델`) 및 특정 모델 종속 설정의 모델 카드 하위 배선 (`UM-07`)**: STT 6대 군(`TinyASR`·`SenseVoice Small`·`Cohere Transcribe 2 2B/Nano`·`Qwen3-ASR`·`Whisper small/large-v3-turbo`·`Nemotron Streaming`), LLM 3대 군(`Gemma`·`Qwen`·`Hy-MT`), 공용 화자 구분(`pyannote-segmentation-3.0` + `CAM++` 기본 / `NeMo TitaNet` 대안). 각 모델별 고유 설정(`TinyASR` 38개 언어팩·스레드·언어 고정, `Cohere` 언어/구두점/ITN, `SenseVoice` ITN, `Whisper`/`Qwen`/`Nemotron` 옵션, `LLM` 스레드/사고 모드, `pyannote` 켜기/끄기·임베딩·민감도·최대 화자 수)은 해당 모델 카드 하위 패널에 배치하며, `로컬 추론 런타임` 카드(`llama.cpp b13678`·`sherpa-onnx`·`whisper-cli`·`weft-server`)로 런타임 상태를 관리한다(SHA-256 검증, 공용 저장소 연동) | Android `ModelsScreen` · Server `모델` 동일 3유형 그룹핑 및 모델 하위 설정 구조 |
| **오디오 · 기기** | 마이크 선택·Gain·Process Tap(`시스템 소리 캡처` 용도 설명)·Omi BLE(`Omi 웨어러블 연결`·`TIME_SYNC`·`LED_DIM` 0–100%·`MIC_GAIN` 0–8(CV1 실측 범위)·`BUTTON_TRIGGER` 1회/2회 매핑 및 기본값 복원·`STORAGE_CONTROL`/`STORAGE_DATA` SD 카드 동기화, 미연결 시 비활성 안내, 원시 Rust `Debug` 오류·내부 개발 검증 문구 미노출)를 두고, UUID 등 진단 문자열은 접힌 보조 정보로 내린다 | Android `DeviceScreen` / `ButtonSettingsScreen` / `SdCardScreen` / `AudioTestScreen` 동등 |
| **오디오 보관 (`처리 구성`)** | **전 수집원 공통 정책**(`즉시 삭제` / `1일 보관` / **`7일 권장·기본`** / `30일` / `직접 삭제` + 대화 `Pin` 예외). Omi BLE 하위에 종속시키지 않는다 | Android `ProcessingScreen` 동일 5단계 |
| **앱 언어 (`일반`)** | `시스템 기본 (OS 따름, 비한국어 기본 English)` / `English` / `한국어`. 변경 시 메뉴 막대(`NSMenu`)·`TextInput` placeholder·본문·위젯 스냅샷(`app_language`)이 즉시 전환된다 | Android `SettingsScreen` 앱 언어와 100% 동등 |
| **데스크톱 동작 · 위젯 (`일반`)** | `DQ-4`(글로벌 단축키)·`DQ-8`(화상회의 마이크 감지 배너) 기본 꺼짐 토글 저장(런타임 리스너·CoreAudio 모니터는 후속 연결임을 정직하게 안내). **위젯 기본 입력 소스**(`Settings.widget_input_source`) 설정과 함께, 메뉴 막대 `NSMenu`의 `입력 소스` 서브메뉴 및 **3종 WidgetKit(`WeftStatusWidget`, `WeftQueueWidget`, `WeftQuickRecordWidget`)**으로 소스 전환·대기열 지표(`progress_pct`/`eta_seconds`, `weft://open/queue`)·빠른 녹음을 제공한다. 바탕화면 비활성/색조 렌더링(`.vibrant`/`.accented`)에서는 불투명 채움 판과 과도한 테두리 중첩을 피하고 선언적 `containerBackground` + 저투명 톤 판(`0.06–0.11`) + 주 조작부 `>=1.0pt` 윤곽선 + 실시간/긴급 요소 전용 `.widgetAccentable()`(버튼 테두리·아이콘·텍스트·타이머 일관 강조)로 가독성과 계층을 보장한다(소스 칩은 `set-source` 선택·녹음 중 잠금, 활성 녹음 `.timer`, `일시 중지` 톤다운 컨테이너, 대기 중 `00:00`·빈 진행 막대 숨김). `WeftWidget.appex`는 `pluginkit` 등록되나 Ad-hoc 빌드는 `chronod`(`isApple? false`)가 제외하므로 메뉴 막대 위젯 활성 상태와 서명 조건을 안내 | Android 3종 홈 위젯(`StatusWidget`/`QueueWidget`/`QuickRecordWidget`) 동등 |
| **권한 관리 (`데이터 · 앱`)** | `SettingsTab::Permissions`: 마이크(필수)·블루투스·로컬 캘린더·시스템 오디오(Process Tap)·알림(선택) 상태를 탭 진입 시 자동 갱신/`새로고침`으로 확인하고 직접 권한 요청 또는 시스템 설정(`x-apple.systempreferences:`) 열기 제공 | Android `PermissionsScreen` 동등(+ Fold One UI 안내) |
| **Markdown 노트** | Android `NotesScreen`과 기능 동등: 폴더 선택/끄기, 상태·실패 사유·`재시도`/`경고 건너뛰기`/`덮어쓰기`, `날짜 노트` 토글, 대화/날짜 경로 규칙 + 실시간 예시 미리보기(`path_rule`), `전체 다시 내보내기` | Android `NotesScreen` |
| **녹음 복구 안전망** | 녹음 중 PCM을 `.recovery_session.pcm`에, 대화 ID·시작 시각을 `.recovery_session.meta`에 기록해 비정상 종료 후 재시작 시 복구된 동일 대화에 원음을 자동 연결(미일치 시 복구 배너·원클릭 재전사 제공) | Android `Recorder` + Core chunked `.rec` 복구 |
| **정보 (`About`)** | 통일 헤더 + 카드: Weft 아이콘, 버전/빌드 코드/커밋/일자/환경, `전체 복사`, 오픈소스 라이선스 | Android `AboutScreen` |

### 3.1 플랫폼 간 의도된 차이 (사유 기록)

- **macOS 로컬 코딩 하네스 ACP 직접 연동 (`WF-07`)**: 로컬 CLI 프로세스(`claude`, `codex`, `agy`, `opencode`, 사용자 지정 ACP 커맨드) 실행은 데스크톱 OS 특수성이므로 macOS 전용 LLM 백엔드(`Backend::Acp`)로 제공하고 Android에는 노출하지 않는다(Android는 자체 서버 경유 ACP만 사용).
- **Android `Nemotron 3.5` / `SenseVoice` / `LiteRT-LM` vs macOS `llama-server` / `whisper-cli`**: Android는 `sherpa-onnx 2.0.4`(`Cohere Nano`, `SenseVoice`, `Nemotron`)와 `LiteRT-LM`(`Gemma 4 E2B/E4B`)을 쓰고, macOS는 코어 `TinyASR` + `llama-server`(`llama.cpp b13678`: `Cohere Transcribe 2 2B Q8`, `Gemma 4 12B/26B-A4B QAT Q4`) + `whisper-cli` 외부 서브프로세스(`Whisper large-v3-turbo Q8`, Homebrew `ggml-metal.so` 가속)를 쓴다(각 OS/RAM 특성에 맞춘 런타임 차이이며, 두 플랫폼 모두 온디바이스 STT·LLM 선택·전환·실행 UX는 동등하게 제공한다).
- **공용 화자 구분 (`pyannote-segmentation-3.0` + `CAM++`/`TitaNet`, `UM-06`)**: 자체 화자 분리가 없는 모든 온디바이스 STT 모델에 공용 화자 구분을 자동 배선한다(Android·macOS·Server 동일).
- **`WeftWidget.appex` 로컬 서명 제약(`DQ-6`·`PA-4`)**: macOS 27 `chronod`가 Apple 루트 서명/`TeamIdentifier` 없는 Ad-hoc 확장을 캐시에서 제거하므로, 무료 개인 `Apple Development` 또는 유료 팀 서명 전까지는 메뉴 막대 위젯을 기본 위젯 경로로 사용한다.

## 4. 핵심 인터랙션·안정성 규칙

1. **녹음 시작 비블로킹**: `cpal` / Process Tap 장치 초기화와 로컬 알림(`osascript`)은 반드시 백그라운드 스레드에서 실행하고 UI는 즉시 `준비 중…` 상태를 표시해 절대 행(hang) 걸리지 않게 한다.
2. **모델 미설치 시 명확한 안내**: 온디바이스 STT 선택 상태에서 모델이 없으면 녹음 버튼 위에 **1클릭 다운로드 CTA** 배너를 표시한다.
3. **`DeviceOnly` 모드 모델 다운로드**: `DeviceOnly`가 차단하는 것은 **사용자 음성·전사문·일정의 외부 전송**이다. SHA-256 검증된 공개 오픈웨이트 모델 파일 내려받기는 사용자 명시 클릭 시 허용하고, *"음성 데이터는 전송되지 않으며 공개 모델만 검증 후 내려받습니다"* 안내를 표시한다.
4. **원본 오디오 재생·타임라인 동기화**: 기본 보관 정책(`7일 보관`, `즉시 삭제`로 변경 가능) 또는 대화 고정(`Pin`)으로 원음이 보존된 녹음은 모든 수집원(마이크·시스템 소리·혼합·Omi BLE·가져온 파일)에서 전체 재생과 개별 전사문 `▶ MM:SS` 즉시 점프 재생을 제공한다. 기록 상세 툴바 바로 아래에 **항상 전용 오디오 재생 바**를 두며, 원음이 있을 때는 재생/중지·총 길이·활성 구간 표시·`원음 삭제`를, 원음이 없을 때는 사유 안내(`녹음 당시 '즉시 삭제' 정책 적용됨 또는 삭제됨`)와 `보관 설정` 바로가기를 보여 준다. 구간 시크 시각은 앞 무음·일시정지 오차까지 제거한 녹음 앵커(`stream_ms ↔ wall_ms`)를 우선 사용하되, **표시 시각은 실제 발화 오프셋을 유지하고 원음 길이를 벗어난 구간은 클램핑된 시크 값과 구분해 표시한다.**
5. **상단 헤더·토스트·줄바꿈**: 상단 헤더 좌측은 `Live` 화면이나 녹음 중일 때만 입력 소스를 보여 주고, 나머지 화면에서는 현재 화면 이름을 표시한다. 토스트 알림은 본문 높이를 밀어내지 않는 **하단 중앙 필(`bottom: 16px` 중앙 정렬, `max_w: 520px`)** 플로팅 오버레이로 배치해 `History`/`Calendar` 상단 우측 컨트롤과 `Permissions` 등 설정 행 우측 하단 버튼을 가리지 않고 **5초 자동 해제 + 클릭/`×` 닫기**를 제공하며, `accent_soft` 배경 위에는 짝 토큰 `on_accent_soft`를 사용한다. `Permissions` 탭 진입 자동 조회처럼 사용자가 직접 누르지 않은 백그라운드 갱신은 토스트를 띄우지 않는다. `Live`의 `전체 복사` 버튼은 실시간 전사 조각이 있을 때만 표시하며 현재 실시간 전사(`UXD-10` 시각 포함)를 복사한다. GPUI 텍스트 엔진은 CSS `word-break: keep-all`을 지원하지 않으므로 핵심 배너·설명은 짧고 낱말 경계가 명확하게 작성한다.
6. **Lucide 아이콘**: Android(`docs/11-ui-guide.md` §7)와 동일한 24×24 stroke-2 Lucide SVG를 내장(`AssetSource`)해 사용한다.

## 5. 시스템 메뉴·HIG·접근성

- 모든 7개 메뉴(`Weft`, `파일`, `편집`, `녹음`, `보기`, `윈도우`, `도움말`)는 루트 `FocusHandle` + 전역 `cx.on_action`으로 활성 상태를 유지한다.
- `Cmd+M`은 표준 창 최소화, 북마크는 `Shift+Cmd+M`.
- `Cmd+=`/`Cmd+-`/`Cmd+0`은 `window.set_rem_size`로 실제 배율을 변경한다.
- `Cmd+C`/`V`/`X`/`A`/`Z`/`Shift+Cmd+Z`, 한글 IME 조합(`marked_text`), `Cmd+,`/`W`/`H`/`Q`/`Ctrl+Cmd+F`/`Cmd+F`(목록·상세 문맥 분기)/`Alt+Cmd+F`(대화 내 찾기)를 공통 `TextInput` 및 창 수명주기에서 보장한다.

## 6. 화면 점검 체크리스트

- [ ] `Live`, `History`, `Memories`, `Tasks`, `Chat`, `Settings` **실스크린샷**에서 테두리 중첩·잘림·깨짐이 없는가?
- [ ] `Settings`에서 각 항목의 목적과 현재 선택 상태가 1초 안에 읽히는가?
- [ ] `Cmd+=`/`Cmd+-`/`Cmd+0`이 실제 글자 크기를 바꾸는가?
- [ ] 모델 미설치 상태에서 녹음 시작 시 UI가 멈추지 않고 명확한 안내가 뜨는가?
- [ ] `DeviceOnly` 모드에서도 TinyASR·오프라인 공개 모델 및 `llama.cpp b13678` 런타임 다운로드가 HTTP 200·SHA-256 검증으로 완료되는가?
