# 스펙: 캘린더 뷰 및 선택적 로컬 캘린더 연동

[`../17-macos-desktop-plan.md`](../17-macos-desktop-plan.md) `DT-40`–`DT-43`의 기준 스펙이다.
일열 목록 외에 월/주/일 캘린더 뷰와 하루 일과 타임라인을 macOS(`EventKit`)·Android(`CalendarContract`)
모두에 제공하며, OAuth 연동 없이 기기에 설정된 로컬 캘린더 중 사용자가 선택한 캘린더만 읽기 전용으로
겹쳐 보여 준다.

## 범위

- `crates/core/src/{store,settings,timeline}.rs`: 날짜 범위 조회, 일별 대화 건수·총 길이 집계, `Settings.visible_calendar_ids`
- `crates/ffi`: 위 조회 및 설정 필드 노출
- `apps/macos`: `objc2-event-kit` 읽기 전용 어댑터, `기록` 내 `목록 ↔ 캘린더` 전환·주/일 타임라인
- `apps/android`: `READ_CALENDAR` 선택 권한, `CalendarContract` 읽기 전용 어댑터, `HistoryScreen` 내 `목록 ↔ 캘린더` 전환
- 제외: OAuth 기반 구글 캘린더/Microsoft 365 API 연동, 일정 편집/쓰기, 일정 자동 LLM 전송

## 동작 계약

### 1. 코어 날짜 범위·일별 집계 쿼리 (`DT-41`)

- `conversations_in_range(from_ms: i64, until_ms: i64) -> Result<Vec<ConversationSummary>>`
  - `[from_ms, until_ms)` 구간과 겹치는 대화를 반환한다.
  - 자정을 넘기는 대화가 다음 날 타임라인에서도 보이도록, 시작 시각이 `from_ms - MAX_CONVERSATION_SPAN_MS` 이상이고 `until_ms` 미만인 후보를 인덱스(`idx_conversations_created`)로 좁힌 뒤 실제 `[created_at, created_at + duration_ms]` 겹침을 필터링한다.
  - `list_queries_use_indexes` 테스트에서 `SCAN conversations` 풀스캔이 없음을 검증한다.
- `daily_conversation_stats(from_ms: i64, until_ms: i64, tz_offset_minutes: i32) -> Result<Vec<DayBucket>>`
  - `DayBucket { day: String ("YYYY-MM-DD"), count: u64, total_duration_ms: i64 }`.
  - 현지 시간대 오프셋(`tz_offset_minutes`)을 기준으로 날짜 버킷을 나누며, 대화 건수가 0인 날은 생략하거나 오름차순 정렬한다.
  - 자정 경계·음수/양수 시간대 오프셋 단위 테스트를 포함한다.

### 2. 로컬 캘린더 선택 설정 및 비영속·외부 미전송 원칙 (DA-8)

- `Settings.visible_calendar_ids: Vec<String>` (`#[serde(default)]`, 기본값 빈 배열 `[]`).
  - 저장 시 앞뒤 공백·빈 문자열·중복을 제거한다.
- **선택적 요약 맥락 제공(2027-01-01 소유자 결정)**:
  - `Settings.use_calendar_context_for_summary: bool` (기본 `false`, 옵트인).
  - 켜진 경우에만 녹음 시각과 겹치는 **선택된 로컬 캘린더의 일정 제목**을 요약 참고 맥락으로 사용할 수 있다(`DeviceOnly` 모드에서는 외부 전송 금지).
- **원본 캘린더 색상 보존**: macOS `EKCalendar.color()`(sRGB 변환) 및 Android `CalendarContract.Calendars.CALENDAR_COLOR`의 실제 색상을 캘린더 선택창·월간 그리드·아젠다에 그대로 표시한다.
- **권한**:
  - Android: `READ_CALENDAR`는 선택 권한이다. 사용자가 캘린더 뷰에서 로컬 캘린더 표시를 켤 때만 요청하고, 거부해도 Weft 대화 캘린더 뷰는 정상 동작한다(DA-9).
  - macOS: `NSCalendarsFullAccessUsageDescription`을 `Info.plist`에 선언하고, 사용자가 캘린더 필터를 열거나 표시를 켤 때만 요청한다.
- **데이터 보호(DA-8)**:
  - `LocalCalendar` / `CalendarEvent`는 **화면 표시용 메모리 캐시에서만 조회**한다.
  - SQLite에 일괄 복제하지 않고, JSON 백업 내보내기·Markdown 노트 자동 쓰기·LLM 요약·외부 API 전송에 절대 포함하지 않는다.
  - 로그에 일정 제목·참석자 이름을 남기지 않는다.
- **일정 기반 빠른 녹음 시작**:
  - 사용자가 특정 일정에서 "이 일정으로 녹음 시작"을 직접 눌렀을 때만 해당 일정 제목을 새 대화 제목 초안으로 채운다.

- **계정별 그룹핑 및 일괄 선택/해제 (`WF-09`)**:
  - Android `LocalCalendar.kt`는 `ACCOUNT_NAME`/`ACCOUNT_TYPE`을 읽어 `groupCalendarsByAccount`·`calendarGroupSelectionCount`·`toggleCalendarAccount`로 일반 → 이름 있는 로컬 → 이름 없는 로컬 순으로 정렬·그룹핑한다. `CalendarCheckboxList`는 계정 헤더에 **`TriStateCheckbox` + `N/M` 집계 + 계정 단위 전체 선택/해제**를 제공한다(중복 계정명만 타입 병기).
  - macOS `platform/calendar.rs`는 `source_name` 기준 `group_calendars_by_source`·`account_selection_counts`·`toggle_account_calendars`로 동등한 계정 헤더 `N/M` 및 전체 선택/해제 토글을 제공한다.
- **인라인 대화 상세 및 1패인 복귀 상태 보존 (`WF-09`)**:
  - macOS `Page::Calendar`는 아젠다에서 대화를 눌러도 `Page::History`로 전환하지 않고 **좌측 6주 월간 캘린더를 유지한 채 우측 패널을 `아젠다 ↔ 인라인 대화 상세`로 전환**한다(`render_conversation_detail` 공용 헬퍼, `Cmd+E` 편집 인라인 유지, 다른 날짜 클릭 시 `apply_calendar_date_click`으로 즉시 전환, `apply_calendar_month_shift`로 월 이동).
  - Android는 2패인에서 좌측 캘린더를 유지하고 우측 상세를 표시하며, 1패인에서 대화를 열었다 돌아와도 `CalendarViewSnapshot`·`CalendarConversationsCache`·`CalendarEventsCache`·`calendarListState`로 월/일·구간·스크롤을 보존한다(권한 해제 시 메모리 캐시를 즉시 폐기한다).
- **월간 격자 표시 규칙(macOS·Android 공통, 2027-01-01 확정)**:
  - 모든 월은 **고정 6주 × 7열(42칸)** 격자로 렌더링해 달을 넘길 때 높이와 모양이 바뀌지 않게 한다.
  - 빈 칸으로 두지 않고 **이전 달 말일과 다음 달 초일**을 채워 표시하며, 해당 인접 월 날짜의 **기록·로컬 일정 건수 모두** 격자 전체 범위(`[첫 셀 자정, 마지막 셀 다음 날 자정)`)로 직접 조회해 보여 준다(목록 검색어·100건 한도·±365일 고정 범위의 영향을 받지 않으며 자정 넘김 대화·종일/다일 일정 겹침을 포함한다).
  - **현재 달**과 **이전·다음 달(인접 월)** 셀은 **일괄 `alpha`/`opacity` 없이** 불투명 WCAG AA(4.5:1) 토큰으로 명확히 구분한다:
    - 현재 달: 밝은/전경 카드 표면(`calendarInMonth` / `surface`), 기본 숫자(`onSurface` / `text`), 강조 배지(`primary` / `accent`, 일정 `ok`).
    - 인접 월: 한 단계 물러난 후경 표면(`calendarOutOfMonth` / `bg`, 라이트 `#EFF1F5`/다크 `#1E1E2E`), 흐리지만 AA 이상인 불투명 숫자(`onSurfaceVariant` / `subtle`), 다음 달 1일은 `M/1` 표기, 저채도 불투명 배지(`calendarBadgeMuted` / `elevated`+`muted`).
  - `오늘(Today)`은 `선택(Selected)`과 독립된 `2dp/2px todayRing` 앰버 링(라이트 `#B46B00`/다크 `#F9E2AF`, 비텍스트 ≥3:1)으로 표시해 오늘을 선택해도 표식이 사라지지 않게 한다.
  - 주말 색상에 실패/삭제 전용 `error`/`danger` 색을 쓰지 않는다.
  - `이전 달`/`다음 달` 이동 시 현재 선택 일(day)을 유지하고, 대상 월 말일을 넘기면 말일로 클램핑한다. 인접 월 날짜를 누르면 해당 날짜가 속한 달로 전환되며 그 날짜를 선택한다.
  - 아젠다 녹음·일정 카드에는 `HH:mm–HH:mm`(자정 넘김 시 `M/d HH:mm–M/d HH:mm`, 종일 일정은 `종일`)과 `MM:SS`/`H:MM:SS` 길이를 함께 표시한다. 배지에는 `·` 같은 접두 기호 없이 건수 숫자만 표시하고, 범례에는 표시 중인 캘린더 수를 함께 적는다. Android 주간 보기는 헤더에 주 전체 날짜 범위를 표시한다.
  - Android `font_scale = 2.0` 등 고배율에서도 요일 헤더·배지 숫자에 `CappedText`(1.3× 상한)와 주간 행 동일 높이(`IntrinsicSize.Min`+`fillMaxHeight()`)를 유지한다.

### 3. 공통 데이터 모델 (플랫폼 어댑터)

- `LocalCalendar { id: String, title: String, source_name: String, color_argb: u32 }`
- `CalendarEvent { id: String, calendar_id: String, title: String, start_at: i64, end_at: i64, all_day: bool, attendee_names: Vec<String> }`
- `attendee_names`는 `DQ-5` 기본값에 따라 로컬 화면의 화자 이름 편집 드롭다운 자동완성 후보로만 쓰고 자동 확정·DB 저장·외부 전송하지 않는다(설정으로 끌 수 있음).

## 수용 기준과 검증

| 기준 | 검증 |
|------|------|
| `conversations_in_range`·`daily_conversation_stats` 자정 넘김·시간대 경계·인덱스 사용 | `crates/core/src/store.rs` 단위 테스트 (`list_queries_use_indexes` 포함) |
| `visible_calendar_ids` 기본값 빈 목록·중복 제거·하위 호환 JSON 로드 | `crates/core/src/settings.rs` 단위 테스트 |
| macOS·Android 권한 거부/미선택/일부 선택 상태에서 모두 정상 동작하고 일정이 DB/외부로 나가지 않음 | 각 플랫폼 단위/UI 테스트 및 실기기 확인 |
| 계정별 그룹핑·`N/M`·전체 선택/해제, macOS 인라인 전환·Android 1패인 복귀 상태 보존 | `platform/calendar.rs` 단위 테스트, Android `ScreenLogicTest` |

## 미결 사항

- DQ-5(참석자 이름 자동완성 후보 제안): 기본 켜짐(로컬 드롭다운 제안 전용, 설정으로 끄기 가능).
