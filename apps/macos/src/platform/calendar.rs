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
}
