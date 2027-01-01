#![allow(dead_code)]
//! macOS 로컬 캘린더(`EventKit`) 읽기 전용 실제 연동(DT-42, DA-8).
//! 일정 데이터는 화면 표시용 메모리에서만 쓰고 SQLite·백업·LLM·외부로 절대 전송하지 않는다.

use objc2_event_kit::{EKAuthorizationStatus, EKEntityType, EKEventStore};
use objc2_foundation::{NSArray, NSDate, NSString};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalCalendar {
    pub id: String,
    pub title: String,
    pub source_name: String,
    pub color_rgb: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarEvent {
    pub id: String,
    pub calendar_id: String,
    pub title: String,
    pub start_at: i64,
    pub end_at: i64,
    pub all_day: bool,
    pub attendee_names: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarAuthState {
    NotDetermined,
    Authorized,
    Denied,
}

/// `EKEventStore.authorizationStatusForEntityType(.event)` 실제 조회.
pub fn query_calendar_auth_state() -> CalendarAuthState {
    // SAFETY: EKEventStore::authorizationStatusForEntityType는 스레드 안전한 순수 클래스 메서드다.
    #[allow(unsafe_code)]
    let status = unsafe { EKEventStore::authorizationStatusForEntityType(EKEntityType::Event) };
    if status == EKAuthorizationStatus::FullAccess {
        CalendarAuthState::Authorized
    } else if status == EKAuthorizationStatus::NotDetermined {
        CalendarAuthState::NotDetermined
    } else {
        CalendarAuthState::Denied
    }
}

/// macOS `EventKit` 전체 읽기 권한 요청 프롬프트를 띄운다(사용자가 캘린더 연동을 켤 때만 호출).
pub fn request_calendar_access() {
    // SAFETY: `requestFullAccessToEventsWithCompletion`에 유효한 RcBlock 포인터를 전달한다.
    #[allow(unsafe_code)]
    unsafe {
        let store = EKEventStore::new();
        let block = block2::RcBlock::new(
            |_granted: objc2::runtime::Bool, _err: *mut objc2_foundation::NSError| {
                // 결과는 사용자가 새로고침 시 authorizationStatus로 재조회한다.
            },
        );
        store.requestFullAccessToEventsWithCompletion(block2::RcBlock::as_ptr(&block));
    }
}

/// macOS `EKCalendar.color()`(`NSColor`)를 sRGB `0xRRGGBB` 정수로 변환한다.
fn ns_color_to_rgb(color: &objc2_app_kit::NSColor) -> u32 {
    let space = objc2_app_kit::NSColorSpace::sRGBColorSpace();
    let Some(srgb) = color.colorUsingColorSpace(&space) else {
        return 0x5B8DEF;
    };
    let r = (srgb.redComponent().clamp(0.0, 1.0) * 255.0).round() as u32;
    let g = (srgb.greenComponent().clamp(0.0, 1.0) * 255.0).round() as u32;
    let b = (srgb.blueComponent().clamp(0.0, 1.0) * 255.0).round() as u32;
    (r << 16) | (g << 8) | b
}

/// 권한 허용 상태일 때만 로컬 캘린더 목록을 메모리로 읽어 온다.
pub fn list_local_calendars() -> Vec<LocalCalendar> {
    if query_calendar_auth_state() != CalendarAuthState::Authorized {
        return Vec::new();
    }
    // SAFETY: 권한 허용 확인 후 읽기 전용 EKEventStore를 생성해 캘린더 메타데이터만 읽는다.
    #[allow(unsafe_code)]
    unsafe {
        let store = EKEventStore::new();
        let calendars = store.calendarsForEntityType(EKEntityType::Event);
        let mut out = Vec::with_capacity(calendars.count());
        for i in 0..calendars.count() {
            let cal = calendars.objectAtIndex(i);
            let id = cal.calendarIdentifier().to_string();
            let title = cal.title().to_string();
            let source_name = cal
                .source()
                .map(|s| s.title().to_string())
                .unwrap_or_default();
            let color_rgb = ns_color_to_rgb(&cal.color());
            out.push(LocalCalendar {
                id,
                title,
                source_name,
                color_rgb,
            });
        }
        out.sort_by(|a, b| {
            a.source_name
                .cmp(&b.source_name)
                .then_with(|| a.title.cmp(&b.title))
        });
        out
    }
}

/// 권한 허용 및 선택된 캘린더 ID가 있을 때만 기간(`[from_ms, until_ms)`) 일정을 메모리로 조회한다.
pub fn query_events_safe(
    auth: CalendarAuthState,
    from_ms: i64,
    until_ms: i64,
) -> Vec<CalendarEvent> {
    if auth != CalendarAuthState::Authorized || until_ms <= from_ms {
        return Vec::new();
    }
    // SAFETY: 권한 허용 확인 후 읽기 전용 predicate 쿼리로 메모리 내 일정만 읽는다(DB/네트워크 저장 없음).
    #[allow(unsafe_code)]
    unsafe {
        let store = EKEventStore::new();
        let start = NSDate::dateWithTimeIntervalSince1970(from_ms as f64 / 1_000.0);
        let end = NSDate::dateWithTimeIntervalSince1970(until_ms as f64 / 1_000.0);
        let calendars = store.calendarsForEntityType(EKEntityType::Event);
        if calendars.count() == 0 {
            return Vec::new();
        }
        let predicate = store.predicateForEventsWithStartDate_endDate_calendars(
            &start,
            &end,
            Some(&NSArray::from_retained_slice(
                &(0..calendars.count())
                    .map(|i| calendars.objectAtIndex(i))
                    .collect::<Vec<_>>(),
            )),
        );
        let events = store.eventsMatchingPredicate(&predicate);
        let mut out = Vec::with_capacity(events.count());
        for i in 0..events.count() {
            let ev = events.objectAtIndex(i);
            let id = ev
                .eventIdentifier()
                .map(|s: objc2::rc::Retained<NSString>| s.to_string())
                .unwrap_or_else(|| format!("ev-{i}"));
            let calendar_id = ev
                .calendar()
                .map(|c| c.calendarIdentifier().to_string())
                .unwrap_or_default();
            let title = ev.title().to_string();
            let start_at = (ev.startDate().timeIntervalSince1970() * 1_000.0).round() as i64;
            let end_at = (ev.endDate().timeIntervalSince1970() * 1_000.0).round() as i64;
            let all_day = ev.isAllDay();
            out.push(CalendarEvent {
                id,
                calendar_id,
                title,
                start_at,
                end_at,
                all_day,
                attendee_names: Vec::new(),
            });
        }
        out.sort_by_key(|e| (e.start_at, e.end_at));
        out
    }
}

/// 선택된 캘린더 ID와 기간(`[from_ms, until_ms)`)으로 메모리 내 일정 목록만 필터링한다.
pub fn filter_events(
    events: &[CalendarEvent],
    visible_calendar_ids: &[String],
    from_ms: i64,
    until_ms: i64,
) -> Vec<CalendarEvent> {
    if visible_calendar_ids.is_empty() || until_ms <= from_ms {
        return Vec::new();
    }
    let mut out: Vec<CalendarEvent> = events
        .iter()
        .filter(|e| {
            visible_calendar_ids.contains(&e.calendar_id)
                && e.start_at < until_ms
                && e.end_at.max(e.start_at + 1) > from_ms
        })
        .cloned()
        .collect();
    out.sort_by_key(|e| (e.start_at, e.end_at));
    out
}

/// 로컬 캘린더를 계정(`source_name`)별로 정렬·그룹핑한다. 계정명이 비어 있으면 `fallback_label`을 사용한다.
pub fn group_calendars_by_source<'a>(
    calendars: &'a [LocalCalendar],
    fallback_label: &str,
) -> Vec<(String, Vec<&'a LocalCalendar>)> {
    let mut grouped: std::collections::BTreeMap<String, Vec<&'a LocalCalendar>> =
        std::collections::BTreeMap::new();
    for cal in calendars {
        let key = if cal.source_name.trim().is_empty() {
            fallback_label.to_owned()
        } else {
            cal.source_name.clone()
        };
        grouped.entry(key).or_default().push(cal);
    }
    grouped.into_iter().collect()
}

/// 계정 그룹 내 `(선택된 개수, 전체 개수)`를 계산한다.
pub fn account_selection_counts(
    account_cals: &[&LocalCalendar],
    visible_ids: &[String],
) -> (usize, usize) {
    let selected = account_cals
        .iter()
        .filter(|cal| visible_ids.iter().any(|id| id == &cal.id))
        .count();
    (selected, account_cals.len())
}

/// 계정 그룹 단위 전체 선택/전체 해제 결과 목록을 돌려준다.
/// 그룹의 모든 캘린더가 이미 선택돼 있으면 모두 해제하고, 하나라도 꺼져 있으면 모두 선택한다.
pub fn toggle_account_calendars(
    visible_ids: &[String],
    account_cals: &[&LocalCalendar],
) -> Vec<String> {
    if account_cals.is_empty() {
        return visible_ids.to_vec();
    }
    let (selected, total) = account_selection_counts(account_cals, visible_ids);
    let mut out = visible_ids.to_vec();
    if selected == total {
        out.retain(|id| !account_cals.iter().any(|cal| &cal.id == id));
    } else {
        for cal in account_cals {
            if !out.iter().any(|id| id == &cal.id) {
                out.push(cal.id.clone());
            }
        }
    }
    out
}

/// 캘린더 뷰 날짜 클릭 상태 전이: 인라인 대화 상세를 닫고 아젠다로 복귀하며 월 변경 여부를 반환한다.
pub fn apply_calendar_date_click(
    cal_year: &mut i32,
    cal_month: &mut u32,
    cal_selected_day: &mut u32,
    cal_selected_conversation_id: &mut Option<String>,
    target_year: i32,
    target_month: u32,
    target_day: u32,
) -> bool {
    let month_changed = *cal_year != target_year || *cal_month != target_month;
    *cal_year = target_year;
    *cal_month = target_month;
    *cal_selected_day = target_day;
    *cal_selected_conversation_id = None;
    month_changed
}

/// 캘린더 뷰 월 이동 상태 전이: 말일 클램핑을 적용하고 인라인 대화 상세를 닫아 아젠다로 복귀한다.
pub fn apply_calendar_month_shift(
    cal_year: &mut i32,
    cal_month: &mut u32,
    cal_selected_day: &mut u32,
    cal_selected_conversation_id: &mut Option<String>,
    delta: i32,
) {
    let total = *cal_year * 12 + (*cal_month as i32 - 1) + delta;
    let next_year = total.div_euclid(12);
    let next_month = (total.rem_euclid(12) + 1) as u32;
    *cal_year = next_year;
    *cal_month = next_month;
    *cal_selected_day = (*cal_selected_day).min(days_in_month(next_year, next_month));
    *cal_selected_conversation_id = None;
}

/// 윤년 판정.
pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

/// 지정한 연·월의 일수.
pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// Civil date -> days since 1970-01-01 (Howard Hinnant algorithm).
pub fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = i64::from(y) - i64::from(m <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = i64::from(m);
    let d = i64::from(d);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Unix ms + tz_offset_min -> `(year, month, day)`.
pub fn civil_from_unix_ms(ms: i64, tz_offset_min: i32) -> (i32, u32, u32) {
    let z = (ms.div_euclid(1_000) + i64::from(tz_offset_min) * 60).div_euclid(86_400) + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    ((y + i64::from(m <= 2)) as i32, m as u32, d as u32)
}

/// 월간 6주×7열(42칸) 달력 셀(이전·다음 달 인접 날짜 포함).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CalendarGridCell {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub in_month: bool,
}

fn prev_year_month(year: i32, month: u32) -> (i32, u32) {
    if month <= 1 {
        (year - 1, 12)
    } else {
        (year, month - 1)
    }
}

fn next_year_month(year: i32, month: u32) -> (i32, u32) {
    if month >= 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    }
}

/// 인접 월 1일은 `M/1` 형식으로 표시해 월 전환 지점을 한눈에 드러낸다.
pub fn format_cell_day_label(cell: CalendarGridCell) -> String {
    if !cell.in_month && cell.day == 1 {
        format!("{}/1", cell.month)
    } else {
        cell.day.to_string()
    }
}

/// 모든 월을 일요일 시작 고정 6주 × 7열(42칸)로 채워 이전 달 말일·다음 달 초일을 포함한다.
pub fn month_grid_42_cells(year: i32, month: u32) -> Vec<CalendarGridCell> {
    let first_days = days_from_civil(year, month, 1);
    // 1970-01-01은 목요일(4). 일요일=0으로 맞춘다.
    let leading = (first_days + 4).rem_euclid(7) as usize;
    let (py, pm) = prev_year_month(year, month);
    let prev_total = days_in_month(py, pm);
    let total = days_in_month(year, month);
    let (ny, nm) = next_year_month(year, month);

    let mut cells = Vec::with_capacity(42);
    for offset in (0..leading).rev() {
        cells.push(CalendarGridCell {
            year: py,
            month: pm,
            day: prev_total - offset as u32,
            in_month: false,
        });
    }
    for day in 1..=total {
        cells.push(CalendarGridCell {
            year,
            month,
            day,
            in_month: true,
        });
    }
    let mut next_day = 1u32;
    while cells.len() < 42 {
        cells.push(CalendarGridCell {
            year: ny,
            month: nm,
            day: next_day,
            in_month: false,
        });
        next_day += 1;
    }
    cells
}

/// 지정한 현지 날짜 `[00:00:00, 다음 날 00:00:00)`의 유닉스 밀리초 범위.
pub fn cell_day_range_ms(year: i32, month: u32, day: u32, tz_offset_min: i32) -> (i64, i64) {
    let start_days = days_from_civil(year, month, day);
    let offset_ms = i64::from(tz_offset_min) * 60_000;
    let start = start_days * 86_400_000 - offset_ms;
    (start, start + 86_400_000)
}

/// 대화 구간(`[created_at, created_at + duration_ms]`)이 `[day_start_ms, day_end_ms)`와 겹치는지 판정한다.
pub fn conv_overlaps_day(
    created_at: i64,
    duration_ms: i64,
    day_start_ms: i64,
    day_end_ms: i64,
) -> bool {
    let end = created_at.saturating_add(duration_ms.max(0));
    if end == created_at {
        created_at >= day_start_ms && created_at < day_end_ms
    } else {
        created_at < day_end_ms && end > day_start_ms
    }
}

/// 로컬 일정(종일 EventKit 현지 자정·23:59:59 및 배타 자정, 시간 지정 다일 포함)이 현지 날짜와 겹치는지 판정한다.
pub fn event_overlaps_day(
    ev: &CalendarEvent,
    year: i32,
    month: u32,
    day: u32,
    tz_offset_min: i32,
) -> bool {
    if ev.all_day {
        let target_days = days_from_civil(year, month, day);
        let (sy, sm, sd) = civil_from_unix_ms(ev.start_at, tz_offset_min);
        let start_days = days_from_civil(sy, sm, sd);
        let safe_end = ev.end_at.max(ev.start_at);
        let (ey, em, ed) = civil_from_unix_ms(safe_end, tz_offset_min);
        let raw_end_days = days_from_civil(ey, em, ed);
        let offset_ms = i64::from(tz_offset_min) * 60_000;
        let is_exclusive_midnight =
            raw_end_days > start_days && (safe_end + offset_ms).rem_euclid(86_400_000) == 0;
        let end_days = if is_exclusive_midnight {
            raw_end_days
        } else {
            raw_end_days + 1
        };
        return target_days >= start_days && target_days < end_days;
    }
    let (day_start, day_end) = cell_day_range_ms(year, month, day, tz_offset_min);
    let eff_end = if ev.end_at > ev.start_at {
        ev.end_at
    } else {
        ev.start_at + 1
    };
    ev.start_at < day_end && eff_end > day_start
}

/// 해당 월의 1일 요일(0=일..6=토)과 일자를 7열 달력 셀 벡터(앞뒤 빈 칸 `None`)로 돌려준다.
pub fn month_grid_cells(year: i32, month: u32) -> Vec<Option<u32>> {
    let first_days = days_from_civil(year, month, 1);
    // 1970-01-01은 목요일(4). 일요일=0으로 맞춘다.
    let start_wd = (first_days + 4).rem_euclid(7) as usize;
    let total = days_in_month(year, month);
    let mut cells = vec![None; start_wd];
    for day in 1..=total {
        cells.push(Some(day));
    }
    while !cells.len().is_multiple_of(7) {
        cells.push(None);
    }
    cells
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_accurate_monthly_grid_cells() {
        assert_eq!(civil_from_unix_ms(0, 0), (1970, 1, 1));
        let cells = month_grid_cells(2027, 1);
        // 2027-01-01은 금요일(5)
        assert_eq!(cells.len() % 7, 0);
        assert_eq!(cells[5], Some(1));
        assert!(cells.contains(&Some(31)));
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2027, 2), 28);

        // 고정 6주(42칸) 격자: 2027년 1월(금 시작) → 앞 2026-12-27..31, 뒤 2027-02-01..06
        let full = month_grid_42_cells(2027, 1);
        assert_eq!(full.len(), 42);
        assert_eq!(
            full[0],
            CalendarGridCell {
                year: 2026,
                month: 12,
                day: 27,
                in_month: false,
            }
        );
        assert_eq!(
            full[4],
            CalendarGridCell {
                year: 2026,
                month: 12,
                day: 31,
                in_month: false,
            }
        );
        assert_eq!(
            full[5],
            CalendarGridCell {
                year: 2027,
                month: 1,
                day: 1,
                in_month: true,
            }
        );
        assert_eq!(
            full[36],
            CalendarGridCell {
                year: 2027,
                month: 2,
                day: 1,
                in_month: false,
            }
        );
        assert_eq!(format_cell_day_label(full[36]), "2/1");
        assert_eq!(format_cell_day_label(full[4]), "31");
        assert_eq!(format_cell_day_label(full[5]), "1");
        assert_eq!(
            full[41],
            CalendarGridCell {
                year: 2027,
                month: 2,
                day: 6,
                in_month: false,
            }
        );

        // 일요일 시작 28일 달(2026년 2월)도 42칸 유지
        let feb = month_grid_42_cells(2026, 2);
        assert_eq!(feb.len(), 42);
        assert!(feb[0].in_month && feb[0].day == 1);
        assert!(feb[27].in_month && feb[27].day == 28);
        assert!(!feb[28].in_month && feb[28].month == 3 && feb[28].day == 1);
        assert!(!feb[41].in_month && feb[41].month == 3 && feb[41].day == 14);

        // 자정 넘김 대화 및 종일/다일 일정 겹침 판정
        let (d31_start, d31_end) = cell_day_range_ms(2026, 12, 31, 9 * 60);
        let (d01_start, d01_end) = cell_day_range_ms(2027, 1, 1, 9 * 60);
        assert_eq!(d31_end, d01_start);
        assert!(conv_overlaps_day(
            d31_end - 300_000,
            600_000,
            d31_start,
            d31_end
        ));
        assert!(conv_overlaps_day(
            d31_end - 300_000,
            600_000,
            d01_start,
            d01_end
        ));

        let utc_dec31 = days_from_civil(2026, 12, 31) * 86_400_000;
        let utc_jan01 = days_from_civil(2027, 1, 1) * 86_400_000;
        let all_day_utc = CalendarEvent {
            id: "ad-utc".into(),
            calendar_id: "work".into(),
            title: "연말 휴무".into(),
            start_at: utc_dec31,
            end_at: utc_jan01,
            all_day: true,
            attendee_names: vec![],
        };
        assert!(event_overlaps_day(&all_day_utc, 2026, 12, 31, 0));
        assert!(!event_overlaps_day(&all_day_utc, 2027, 1, 1, 0));

        // macOS EventKit KST(UTC+9) 1일 종일 일정: 2027-01-01 00:00+09 ~ 23:59:59+09
        let (kst_jan1_start, kst_jan1_end) = cell_day_range_ms(2027, 1, 1, 9 * 60);
        let all_day_kst_1d = CalendarEvent {
            id: "ad-kst-1d".into(),
            calendar_id: "work".into(),
            title: "신정".into(),
            start_at: kst_jan1_start,
            end_at: kst_jan1_end - 1_000,
            all_day: true,
            attendee_names: vec![],
        };
        assert!(!event_overlaps_day(&all_day_kst_1d, 2026, 12, 31, 9 * 60));
        assert!(event_overlaps_day(&all_day_kst_1d, 2027, 1, 1, 9 * 60));
        assert!(!event_overlaps_day(&all_day_kst_1d, 2027, 1, 2, 9 * 60));

        // macOS EventKit KST 2일 종일 일정: 2027-01-01 00:00+09 ~ 2027-01-02 23:59:59+09
        let (_, kst_jan2_end) = cell_day_range_ms(2027, 1, 2, 9 * 60);
        let all_day_kst_2d = CalendarEvent {
            id: "ad-kst-2d".into(),
            calendar_id: "work".into(),
            title: "연휴".into(),
            start_at: kst_jan1_start,
            end_at: kst_jan2_end - 1_000,
            all_day: true,
            attendee_names: vec![],
        };
        assert!(!event_overlaps_day(&all_day_kst_2d, 2026, 12, 31, 9 * 60));
        assert!(event_overlaps_day(&all_day_kst_2d, 2027, 1, 1, 9 * 60));
        assert!(event_overlaps_day(&all_day_kst_2d, 2027, 1, 2, 9 * 60));
        assert!(!event_overlaps_day(&all_day_kst_2d, 2027, 1, 3, 9 * 60));

        // 배타 현지 자정 종료(2027-01-01 00:00+09 ~ 2027-01-02 00:00+09)
        let all_day_kst_excl = CalendarEvent {
            id: "ad-kst-excl".into(),
            calendar_id: "work".into(),
            title: "신정 배타".into(),
            start_at: kst_jan1_start,
            end_at: kst_jan1_end,
            all_day: true,
            attendee_names: vec![],
        };
        assert!(event_overlaps_day(&all_day_kst_excl, 2027, 1, 1, 9 * 60));
        assert!(!event_overlaps_day(&all_day_kst_excl, 2027, 1, 2, 9 * 60));
    }

    #[test]
    fn filters_only_selected_calendars_within_range() {
        let events = vec![
            CalendarEvent {
                id: "e1".into(),
                calendar_id: "work".into(),
                title: "주간 회의".into(),
                start_at: 1_000,
                end_at: 2_000,
                all_day: false,
                attendee_names: vec!["김PM".into()],
            },
            CalendarEvent {
                id: "e2".into(),
                calendar_id: "private".into(),
                title: "개인 일정".into(),
                start_at: 1_000,
                end_at: 2_000,
                all_day: false,
                attendee_names: vec![],
            },
        ];
        assert!(filter_events(&events, &[], 0, 5_000).is_empty());
        let visible = vec!["work".into()];
        let filtered = filter_events(&events, &visible, 0, 5_000);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].id, "e1");
        assert!(query_events_safe(CalendarAuthState::Denied, 0, 5_000).is_empty());
    }

    #[test]
    fn groups_and_toggles_calendars_by_account_source() {
        let calendars = vec![
            LocalCalendar {
                id: "w1".into(),
                title: "Work A".into(),
                source_name: "iCloud".into(),
                color_rgb: 0x112233,
            },
            LocalCalendar {
                id: "w2".into(),
                title: "Work B".into(),
                source_name: "iCloud".into(),
                color_rgb: 0x223344,
            },
            LocalCalendar {
                id: "g1".into(),
                title: "Personal".into(),
                source_name: "Google".into(),
                color_rgb: 0x334455,
            },
            LocalCalendar {
                id: "l1".into(),
                title: "Local Only".into(),
                source_name: "   ".into(),
                color_rgb: 0x445566,
            },
        ];

        let groups = group_calendars_by_source(&calendars, "Other");
        let names: Vec<&str> = groups.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, vec!["Google", "Other", "iCloud"]);

        let icloud_cals = &groups[2].1;
        assert_eq!(account_selection_counts(icloud_cals, &[]), (0, 2));

        // 일부만 선택된 상태에서 토글하면 해당 계정 전체가 선택되고 타 계정 선택은 유지된다.
        let initial = vec!["g1".to_owned(), "w1".to_owned()];
        assert_eq!(account_selection_counts(icloud_cals, &initial), (1, 2));
        let all_on = toggle_account_calendars(&initial, icloud_cals);
        assert_eq!(all_on, vec!["g1", "w1", "w2"]);
        assert_eq!(account_selection_counts(icloud_cals, &all_on), (2, 2));

        // 모두 선택된 상태에서 다시 토글하면 해당 계정만 해제되고 타 계정 선택은 유지된다.
        let icloud_off = toggle_account_calendars(&all_on, icloud_cals);
        assert_eq!(icloud_off, vec!["g1"]);
        assert_eq!(account_selection_counts(icloud_cals, &icloud_off), (0, 2));

        // 빈 계정 그룹은 기존 목록을 변경하지 않는다.
        assert_eq!(toggle_account_calendars(&icloud_off, &[]), vec!["g1"]);
    }

    #[test]
    fn calendar_inline_selection_resets_on_date_change_and_month_shift() {
        let mut year = 2027;
        let mut month = 1;
        let mut day = 31;
        let mut inline_conv: Option<String> = Some("conv-1".into());

        // 같은 월의 다른 날짜를 클릭하면 월 재조회는 없이 아젠다로 복귀한다.
        let changed = apply_calendar_date_click(
            &mut year,
            &mut month,
            &mut day,
            &mut inline_conv,
            2027,
            1,
            15,
        );
        assert!(!changed);
        assert_eq!((year, month, day), (2027, 1, 15));
        assert_eq!(inline_conv, None);

        // 다른 월의 날짜(예: 격자 인접 월 셀)를 클릭하면 month_changed=true와 함께 아젠다로 복귀한다.
        inline_conv = Some("conv-2".into());
        let changed = apply_calendar_date_click(
            &mut year,
            &mut month,
            &mut day,
            &mut inline_conv,
            2027,
            2,
            1,
        );
        assert!(changed);
        assert_eq!((year, month, day), (2027, 2, 1));
        assert_eq!(inline_conv, None);

        // 같은 날짜를 다시 클릭해도 인라인 상세가 열려 있었다면 아젠다로 복귀한다.
        inline_conv = Some("conv-3".into());
        let changed = apply_calendar_date_click(
            &mut year,
            &mut month,
            &mut day,
            &mut inline_conv,
            2027,
            2,
            1,
        );
        assert!(!changed);
        assert_eq!(inline_conv, None);

        // 말일(1/31)에서 다음 달로 이동하면 2/28로 클램핑되고 인라인 상세가 닫힌다.
        year = 2027;
        month = 1;
        day = 31;
        inline_conv = Some("conv-4".into());
        apply_calendar_month_shift(&mut year, &mut month, &mut day, &mut inline_conv, 1);
        assert_eq!((year, month, day), (2027, 2, 28));
        assert_eq!(inline_conv, None);
    }
}
