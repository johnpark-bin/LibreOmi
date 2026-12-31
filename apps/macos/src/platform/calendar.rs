#![allow(dead_code)]
//! macOS 로컬 캘린더(`EventKit`) 읽기 전용 모델(DT-42, DA-8).
//! 일정 데이터는 화면 표시용 메모리에서만 쓰고 SQLite·백업·LLM·외부로 절대 전송하지 않는다.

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
    /// 로컬 화자 이름 편집 드롭다운 자동완성 후보 전용(자동 확정·저장·외부 전송 금지).
    pub attendee_names: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarAuthState {
    NotDetermined,
    Authorized,
    Denied,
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

/// 권한 거부·미결정 시 빈 목록을 안전하게 반환해 Weft 대화 캘린더 뷰가 항상 동작하게 한다.
pub fn query_events_safe(
    _auth: CalendarAuthState,
    _from_ms: i64,
    _until_ms: i64,
) -> Vec<CalendarEvent> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }
}
