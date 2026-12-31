//! 하루의 대화를 묶는 날짜 노트. 앱은 두 표식 사이만 다시 쓴다.
//! 스펙: docs/specs/markdown-vault.md "날짜 노트".

use std::{collections::HashMap, ops::Range, sync::Mutex};

use jiff::{civil::Date, tz::TimeZone};

use super::*;
use crate::model::topic_key;

const BEGIN: &str = "%% weft:begin %%";
const END: &str = "%% weft:end %%";
const LEGACY_BEGIN: &str = "%% libreomi:begin %%";
const LEGACY_END: &str = "%% libreomi:end %%";
/// `vault_notes`와 대기열에서 대화 ID와 나란히 쓴다. 대화 ID는 UUID라 겹치지 않는다.
const PREFIX: &str = "day:";

/// 대화가 속한 날. 자정을 넘겨도 시작한 날이다.
pub fn day_target(at: i64, tz: &TimeZone) -> String {
    format!("{PREFIX}{}", local(at, tz).date())
}

/// 작업의 대상이 날짜 노트면 그 날짜.
pub fn day_of(target: &str) -> Option<Date> {
    target.strip_prefix(PREFIX)?.parse().ok()
}

/// 그날의 날짜 노트를 다시 쓰게 한다. 폴더가 없거나 날짜 노트를 껐으면 하지 않는다.
pub fn queue_day(store: &Store, at: i64, tz: &TimeZone, now: i64) -> Result<(), StoreError> {
    let settings = Settings::load(store)?;
    if !settings.vault_folder.is_empty() && settings.daily_notes {
        store.put_job(JOB_KIND, &day_target(at, tz), "", now)?;
    }
    Ok(())
}

/// 대화가 지워지거나 다른 날로 옮겨 간 날. 이미 만든 날짜 노트만 다시 쓴다.
pub fn refresh_day(store: &Store, at: i64, tz: &TimeZone, now: i64) -> Result<(), StoreError> {
    if store.vault_note(&day_target(at, tz))?.is_some() {
        queue_day(store, at, tz, now)?;
    }
    Ok(())
}

pub(super) fn day_path(settings: &Settings, date: Date) -> Result<String, PathRuleError> {
    let at = date.at(0, 0, 0, 0);
    let rule = &settings.daily_path_rule;
    Ok(expand(PathRuleKind::Daily, rule, at, "", None)? + ".md")
}

/// 대화 노트의 `day` 속성.
pub(super) fn day_link(settings: &Settings, date: Date) -> Result<String, PathRuleError> {
    let name = date.to_string();
    let target = link_target(&day_path(settings, date)?, &name);
    Ok(if target == name {
        format!("[[{name}]]")
    } else {
        format!("[[{target}|{name}]]")
    })
}

/// 이름에 날짜가 있으면 이름만으로 찾을 수 있다. 아니면 겹치지 않게 경로를 쓴다.
fn link_target(path: &str, dated: &str) -> String {
    let path = path.strip_suffix(".md").unwrap_or(path);
    let name = path.rsplit('/').next().unwrap_or(path);
    if name.starts_with(dated) { name } else { path }.to_owned()
}

struct Entry {
    conversation: Conversation,
    /// 아직 쓰지 못한 노트는 링크하지 않는다.
    path: Option<String>,
    memories: Vec<Memory>,
    tasks: Vec<Task>,
}

/// 하루의 노트를 최신 내용으로 맞춘다. [`write_note`]와 같은 스레드에서만 부른다.
pub fn write_day(
    store: &Mutex<Store>,
    folder: &dyn VaultFolder,
    date: Date,
    tz: &TimeZone,
) -> Result<NoteOutcome, VaultError> {
    let id = format!("{PREFIX}{date}");
    // 날짜 노트를 껐어도 쓰다 만 파일은 되돌린다. 사용자의 글이 들어 있다.
    let epoch = store.lock().unwrap().get::<u64>(EPOCH_KEY)?;
    let (record, resumed) = recover(store, folder, &id, epoch, block_hash, |bytes| {
        is_untouched(bytes, date)
    })?;
    let (entries, path) = {
        let store = store.lock().unwrap();
        let settings = Settings::load(&store)?;
        if !settings.daily_notes {
            return Ok(NoteOutcome::Unchanged);
        }
        let mut entries = Vec::new();
        for id in store.conversation_ids_between(day_start(date, tz), day_end(date, tz))? {
            if let Some(conversation) = store.conversation(&id)? {
                entries.push(Entry {
                    conversation,
                    path: store.vault_note(&id)?.map(|note| note.path),
                    memories: store.memories_from(&id)?,
                    tasks: store.tasks_from(&id)?,
                });
            }
        }
        (entries, day_path(&settings, date)?)
    };
    let body = render(date, &entries, tz);
    let hash = fingerprint(body.as_bytes());

    let old = match &record {
        Some(r) => folder.read(&r.path)?,
        None => None,
    };
    let (from, old) = match (&record, old) {
        (Some(r), Some(bytes)) => (r.path.clone(), Some(bytes)),
        // 처음이거나, 사용자가 지웠거나 새 규칙의 자리로 직접 옮겼다.
        _ => (path.clone(), folder.read(&path)?),
    };
    let free = |path: &str| -> Result<bool, VaultError> {
        let owner = store.lock().unwrap().vault_path_owner(path)?;
        Ok(owner.is_none_or(|owner| owner == id))
    };

    let (to, next, changed) = match &old {
        None => {
            if record.as_ref().is_some_and(|r| !r.recreate) {
                return Ok(NoteOutcome::DeletedByUser);
            }
            if entries.is_empty() {
                return Ok(NoteOutcome::Unchanged);
            }
            if !free(&path)? {
                return Ok(NoteOutcome::ExternallyModified);
            }
            (path.clone(), new_file(date, &body), true)
        }
        Some(bytes) => {
            let Some((text, block, legacy)) = parse_any(bytes) else {
                return Ok(NoteOutcome::NoMarkers);
            };
            let current = content_hash(&text[block.clone()]);
            let ours = current == hash
                || text[block.clone()].trim().is_empty()
                || record.as_ref().is_some_and(|r| r.hash == current);
            if !ours {
                return Ok(NoteOutcome::ExternallyModified);
            }
            // 대소문자만 다르면 파일 시스템에 따라 같은 파일이다.
            let movable = from.to_lowercase() != path.to_lowercase()
                && is_untouched(bytes, date)
                && free(&path)?
                && folder.read(&path)?.is_none();
            let to = if movable { &path } else { &from };
            let next = if current == hash && !legacy {
                text.to_owned()
            } else if legacy {
                // 구 마커 파일은 사용자 글을 보존하면서 마커 줄만 새 이름으로 바꾼다.
                let (head, tail) = (&text[..block.start], &text[block.end..]);
                let head = head.replacen(LEGACY_BEGIN, BEGIN, 1);
                let tail = tail.replacen(LEGACY_END, END, 1);
                let head = head.replace("- libreomi/daily", "- weft/daily");
                format!("{head}\n{body}\n\n{tail}")
            } else {
                let (head, tail) = (&text[..block.start], &text[block.end..]);
                format!("{head}\n{body}\n\n{tail}")
            };
            (to.clone(), next, current != hash || movable || legacy)
        }
    };

    let write = VaultWrite {
        path: to.clone(),
        hash: hash.clone(),
        base: String::new(),
        body: changed.then(|| next.clone().into_bytes()),
    };
    if !commit(store, epoch, |s| s.save_vault_write(&id, &write))? {
        return Ok(NoteOutcome::Unchanged);
    }
    if changed {
        folder.write(&to, next.as_bytes())?;
    }
    if to != from {
        folder.delete(&from)?;
    }
    let kept = to.to_lowercase() != path.to_lowercase();
    let note = VaultNote {
        conversation_id: id,
        path: to,
        hash,
        recreate: false,
    };
    commit(store, epoch, |s| s.finish_vault_write(&note))?;
    Ok(match (kept, changed || resumed) {
        (true, _) => NoteOutcome::NotMoved,
        (false, true) => NoteOutcome::Written,
        (false, false) => NoteOutcome::Unchanged,
    })
}

fn day_start(date: Date, tz: &TimeZone) -> i64 {
    date.to_zoned_datetime(tz.clone())
        .map_or(i64::MAX, |at| at.timestamp().as_millisecond())
}

fn day_end(date: Date, tz: &TimeZone) -> i64 {
    date.tomorrow().map_or(i64::MAX, |next| day_start(next, tz))
}

fn new_file(date: Date, body: &str) -> String {
    format!("---\ndate: {date}\ntags:\n  - weft/daily\n---\n\n{BEGIN}\n\n{body}\n\n{END}\n")
}

/// 지정한 시작/끝 표식 두 줄 사이. 시작과 끝이 하나씩 차례로 있어야 한다.
fn parse_with<'a>(text: &'a str, begin: &str, end_mark: &str) -> Option<(&'a str, Range<usize>)> {
    let (mut start, mut end, mut at) = (None, None, 0);
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed == begin && start.is_none() && end.is_none() {
            start = Some(at + line.len());
        } else if trimmed == end_mark && start.is_some() && end.is_none() {
            end = Some(at);
        } else if trimmed == begin || trimmed == end_mark {
            return None;
        }
        at += line.len();
    }
    Some((text, start?..end?))
}

/// 새 마커(`%% weft:* %%`)를 먼저 찾고, 없으면 구 마커(`%% libreomi:* %%`)를 인식한다.
fn parse_any(bytes: &[u8]) -> Option<(&str, Range<usize>, bool)> {
    let text = std::str::from_utf8(bytes).ok()?;
    if let Some((t, r)) = parse_with(text, BEGIN, END) {
        return Some((t, r, false));
    }
    parse_with(text, LEGACY_BEGIN, LEGACY_END).map(|(t, r)| (t, r, true))
}

/// 표식 두 줄 사이. 시작과 끝이 하나씩 차례로 있어야 한다.
fn parse(bytes: &[u8]) -> Option<(&str, Range<usize>)> {
    parse_any(bytes).map(|(t, r, _)| (t, r))
}

/// 동기화 도구가 줄 끝을 바꾼 것은 고친 것이 아니다.
fn content_hash(block: &str) -> String {
    fingerprint(block.replace('\r', "").trim().as_bytes())
}

fn block_hash(bytes: &[u8]) -> Option<String> {
    let (text, block) = parse(bytes)?;
    Some(content_hash(&text[block]))
}

/// 구간 밖에 사용자가 더하거나 고친 것이 없다.
fn is_untouched(bytes: &[u8], date: Date) -> bool {
    parse(bytes).is_some_and(|(text, block)| new_file(date, text[block].trim()) == text)
}

/// 구간의 내용. 앞뒤에 빈 줄이 없고 같은 입력은 항상 같은 바이트다.
fn render(date: Date, entries: &[Entry], tz: &TimeZone) -> String {
    if entries.is_empty() {
        // 언어를 정할 대화가 없다.
        return format!("# {date}\n\n앱에 남은 대화가 없습니다. No conversations left in the app.");
    }
    let korean = entries
        .iter()
        .any(|e| language_of(&e.conversation) == NoteLanguage::Korean);
    let [
        timeline,
        shared,
        todo,
        memory,
        untitled,
        no_summary,
        sd,
        short,
        unit,
    ] = if korean {
        [
            "시간순",
            "이어진 주제",
            "할 일",
            "메모리",
            "제목 없음",
            "아직 요약이 없습니다.",
            "SD 카드",
            "짧은 대화",
            "건",
        ]
    } else {
        [
            "Timeline",
            "Shared topics",
            "Tasks",
            "Memories",
            "Untitled",
            "No summary yet.",
            "SD card",
            "Short conversations",
            "",
        ]
    };
    let weekday = date.weekday().to_monday_zero_offset() as usize;
    let weekday = if korean {
        ["월", "화", "수", "목", "금", "토", "일"][weekday]
    } else {
        ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][weekday]
    };
    let mut blocks = vec![format!("# {date} ({weekday})")];

    let clock = |ms: i64| local(ms, tz).strftime("%H:%M:%S").to_string();
    let target = |c: &Conversation, path: &str| {
        let dated = local(c.created_at, tz).strftime("%Y-%m-%d %H%M");
        link_target(path, &dated.to_string())
    };
    let link = |e: &Entry| {
        let c = &e.conversation;
        let Some(path) = &e.path else {
            let title = escape(&c.title);
            return if title.is_empty() {
                untitled.into()
            } else {
                title
            };
        };
        // 링크 안에서는 이스케이프가 듣지 않는다.
        let alias = c.title.replace(|ch| "[]|\\`".contains(ch), " ");
        let alias = one_line(&alias.replace(char::is_control, " ").replace("%%", " "));
        let alias = if alias.is_empty() { untitled } else { &alias };
        format!("[[{}|{alias}]]", target(c, path))
    };

    let mut lines = Vec::new();
    let mut fragments = Vec::new();
    // 처음 나온 순서의 (주제, 그 주제의 대화).
    let mut topics: Vec<(&str, Vec<&Entry>)> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for e in entries {
        let c = &e.conversation;
        if c.fragment {
            // 토막이 되기 전에 쓴 노트는 남아 있다.
            let at = clock(c.created_at);
            fragments.push(match &e.path {
                Some(path) => format!("[[{}|{at}]]", target(c, path)),
                None => at,
            });
            continue;
        }
        let end = c.segments.iter().filter_map(|s| s.end_at).max();
        let end = end.unwrap_or(c.created_at + duration_ms(&c.segments));
        let mut line = format!("- {}–{} {}", clock(c.created_at), clock(end), link(e));
        if c.source == Some(Source::Sdcard) {
            line += &format!(" · {sd}");
        }
        for topic in &c.topics {
            line += &format!(" #topic/{}", topic_tag(topic));
            let at = *seen.entry(topic_key(topic)).or_insert(topics.len());
            if at == topics.len() {
                topics.push((topic, Vec::new()));
            }
            topics[at].1.push(e);
        }
        let summary = escape(&c.summary);
        let summary = if summary.is_empty() {
            no_summary
        } else {
            &summary
        };
        lines.push(format!("{line}\n    - {summary}"));
    }
    let mut section = |name: &str, lines: &[String], between: &str| {
        if !lines.is_empty() {
            blocks.push(format!("## {name}\n\n{}", lines.join(between)));
        }
    };
    if !fragments.is_empty() {
        let (n, at) = (fragments.len(), fragments.join(", "));
        lines.push(format!("- {short} {n}{unit}: {at}"));
    }
    section(timeline, &lines, "\n");

    let groups: Vec<String> = topics
        .iter()
        .filter(|(_, entries)| entries.len() > 1)
        .map(|(topic, entries)| {
            let items = entries
                .iter()
                .map(|e| format!("\n- {} {}", clock(e.conversation.created_at), link(e)));
            format!("### {}\n{}", escape(topic), items.collect::<String>())
        })
        .collect();
    section(shared, &groups, "\n\n");

    let mut tasks = Vec::new();
    let mut memories = Vec::new();
    for e in entries {
        for t in &e.tasks {
            // 체크박스로 쓰면 할 일 플러그인이 대화 노트와 두 번 센다.
            tasks.push(format!(
                "- {}{} ({})",
                escape(&t.title),
                due_mark(t, tz),
                link(e)
            ));
        }
        for m in &e.memories {
            memories.push(format!("- {} ({})", escape(&m.content), link(e)));
        }
    }
    section(todo, &tasks, "\n");
    section(memory, &memories, "\n");
    blocks.join("\n\n")
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use super::{
        super::tests::{AT, Dir, conversation, export, memory, rules, save, seoul, store, task},
        *,
    };

    const HOUR: i64 = 3_600_000;
    const PATH: &str = "Daily/2026/2026-06-21.md";

    fn at(id: &str, title: &str, hours: i64, topics: &[&str]) -> Conversation {
        let mut c = conversation(id, title);
        c.created_at += hours * HOUR;
        c.segments[0].start_at = Some(c.created_at);
        c.segments[0].end_at = Some(c.created_at + 40 * 60_000);
        c.topics = topics.iter().map(|t| (*t).to_owned()).collect();
        c
    }

    fn day(s: &Mutex<Store>, dir: &Dir, date: &str) -> Result<NoteOutcome, VaultError> {
        write_day(s, dir, date.parse().unwrap(), &seoul())
    }

    fn write(s: &Mutex<Store>, dir: &Dir) -> NoteOutcome {
        day(s, dir, "2026-06-21").unwrap()
    }

    fn note(s: &Mutex<Store>, dir: &Dir, id: &str) {
        write_note(s, dir, id, &seoul(), NoteLanguage::Korean).unwrap();
    }

    fn put(dir: &Dir, text: &str) {
        dir.write(PATH, text.as_bytes()).unwrap();
    }

    #[test]
    fn a_day_reads_like_the_approved_example() {
        let mut last = at("c", "숙소: 비교", 14, &["겨울 여행"]);
        last.source = Some(Source::Sdcard);
        last.segments[0].end_at = Some(last.created_at + 90 * 60_000);
        let bare = Conversation {
            title: String::new(),
            summary: String::new(),
            ..at("b", "", 3, &[])
        };
        // 늦게 저장해도 시간순이다. 자정을 넘긴 `c`는 시작한 날에만 있다.
        let s = store(&[last, bare, at("a", "여행 이야기", 0, &["겨울 여행", "책"])]);
        for (id, n) in [("x", 24), ("y", -10)] {
            save(&s, &at(id, "다른 날", n, &["책"]));
        }
        {
            let s = s.lock().unwrap();
            s.save_memory(&memory("역 근처가 좋다")).unwrap();
            s.save_task(&Task {
                due_date: Some(AT + 24 * HOUR),
                ..task("[ ] 예약하기")
            })
            .unwrap();
        }
        let dir = Dir::new();
        for id in ["a", "b", "c"] {
            note(&s, &dir, id);
        }
        assert_eq!(write(&s, &dir), NoteOutcome::Written);
        let a = "[[2026-06-21 0900 여행 이야기|여행 이야기]]";
        let c = "[[2026-06-21 2300 숙소 비교|숙소: 비교]]";
        let expected = format!(
            "---\ndate: 2026-06-21\ntags:\n  - weft/daily\n---\n\n%% weft:begin %%\n\n\
             # 2026-06-21 (일)\n\n## 시간순\n\n\
             - 09:00:00–09:40:00 {a} #topic/겨울-여행 #topic/책\n    - 요약 한 줄\n\
             - 12:00:00–12:40:00 [[2026-06-21 1200 Untitled|제목 없음]]\n    - 아직 요약이 없습니다.\n\
             - 23:00:00–00:30:00 {c} · SD 카드 #topic/겨울-여행\n    - 요약 한 줄\n\n\
             ## 이어진 주제\n\n### 겨울 여행\n\n- 09:00:00 {a}\n- 23:00:00 {c}\n\n\
             ## 할 일\n\n- \\[ \\] 예약하기 📅 2026-06-22 ({a})\n\n\
             ## 메모리\n\n- 역 근처가 좋다 ({a})\n\n%% weft:end %%\n"
        );
        assert_eq!(dir.text(PATH), expected);
        let writes = dir.writes.load(Ordering::Relaxed);
        assert_eq!(write(&s, &dir), NoteOutcome::Unchanged);
        assert_eq!(dir.writes.load(Ordering::Relaxed), writes);
        // 기록이 없는 새 설치가 같은 자료로 만들어도 같은 바이트다.
        s.lock().unwrap().clear_vault_notes().unwrap();
        for id in ["a", "b", "c"] {
            note(&s, &dir, id);
        }
        assert_eq!(write(&s, &dir), NoteOutcome::Unchanged);
        assert_eq!(dir.text(PATH), expected);
        assert_eq!(day(&s, &dir, "2026-06-23").unwrap(), NoteOutcome::Unchanged);
    }

    #[test]
    fn fragments_fold_into_one_line_after_the_timeline() {
        let ids = ["a", "b", "c"];
        let s = store(&[
            at("a", "맞장구", 0, &["책"]),
            at("b", "독서 모임", 1, &["책"]),
            at("c", "잡음", 5, &[]),
        ]);
        let dir = Dir::new();
        note(&s, &dir, "a");
        let mark = |id: &str, is: bool| s.lock().unwrap().set_fragment(id, is).unwrap();
        for id in ["a", "c"] {
            mark(id, true);
        }
        for id in ids {
            note(&s, &dir, id);
        }
        write(&s, &dir);
        let text = dir.text(PATH);
        // 토막이 되기 전에 쓴 노트는 남아 링크로 이어진다.
        assert!(
            text.contains(
                "## 시간순\n\n- 10:00:00–10:40:00 [[2026-06-21 1000 독서 모임|독서 모임]] #topic/책\n    \
                 - 요약 한 줄\n- 짧은 대화 2건: [[2026-06-21 0900 맞장구|09:00:00]], 14:00:00\n\n%%"
            ),
            "{text}"
        );
        let has_note = |id: &str| s.lock().unwrap().vault_note(id).unwrap().is_some();
        assert_eq!(ids.map(has_note), [true, true, false]);

        // 모두 토막인 날.
        mark("b", true);
        write(&s, &dir);
        assert!(dir.text(PATH).contains("## 시간순\n\n- 짧은 대화 3건: "));

        mark("c", false);
        note(&s, &dir, "c");
        write(&s, &dir);
        let text = dir.text(PATH);
        assert!(
            text.contains("14:00:00–14:40:00 [[2026-06-21 1400 잡음|잡음]]"),
            "{text}"
        );
        assert!(text.contains("짧은 대화 2건"));
    }

    #[test]
    fn hostile_text_cannot_leave_its_line() {
        let marker = "%% weft:end %%";
        let mut c = at("a", &format!("a]] | `b` {marker} \\"), 0, &["x]] #y"]);
        c.summary = format!("첫 줄\n{marker}\n## 가짜\n- [ ] 일");
        let s = store(&[c]);
        s.lock().unwrap().save_task(&task(marker)).unwrap();
        let dir = Dir::new();
        // 노트가 아직 없으면 링크 대신 제목이다.
        write(&s, &dir);
        assert!(!dir.text(PATH).contains("[["));
        note(&s, &dir, "a");
        assert_eq!(write(&s, &dir), NoteOutcome::Written);
        let text = dir.text(PATH);
        assert!(text.contains("|a b weft:end]] #topic/x-y\n"), "{text}");
        let summary = "    - 첫 줄 %\\% weft:end %\\% \\#\\# 가짜 - \\[ \\] 일\n";
        assert!(text.contains(summary), "{text}");
        assert_eq!(text.lines().filter(|l| l.trim() == marker).count(), 1);
        s.lock().unwrap().set_task_completed(marker, true).unwrap();
        assert_eq!(write(&s, &dir), NoteOutcome::Unchanged);
    }

    #[test]
    fn only_the_marked_block_is_rewritten() {
        let s = store(&[at("a", "회의", 0, &[])]);
        let dir = Dir::new();
        write(&s, &dir);
        let mine = dir
            .text(PATH)
            .replace("date: 2026-06-21", "date: 2026-06-21\nmood: 좋음")
            .replace("%% weft:begin", "앞에 쓴 글\n\n%% weft:begin")
            + "\n뒤에 쓴 글";
        // 편집기가 줄 끝을 바꿔도 고친 것이 아니다.
        put(&dir, &mine.replace('\n', "\r\n"));
        assert_eq!(write(&s, &dir), NoteOutcome::Unchanged);
        put(&dir, &mine);
        // 늦게 도착한 녹음.
        save(&s, &at("late", "늦은 녹음", 2, &[]));
        assert_eq!(write(&s, &dir), NoteOutcome::Written);
        let text = dir.text(PATH);
        assert!(text.contains("mood: 좋음") && text.contains("앞에 쓴 글\n\n%% weft:begin"));
        assert!(text.contains("늦은 녹음") && text.ends_with("%% weft:end %%\n\n뒤에 쓴 글"));

        // 구간 안을 고쳤으면 덮어쓰지 않는다. 비우면 다시 채운다.
        let edited = text.replace("늦은 녹음", "내가 고친 말");
        put(&dir, &edited);
        save(&s, &at("b", "셋째", 3, &[]));
        assert_eq!(write(&s, &dir), NoteOutcome::ExternallyModified);
        assert_eq!(dir.text(PATH), edited);
        put(&dir, "위\n%% weft:begin %%\n%% weft:end %%\n아래");
        assert_eq!(write(&s, &dir), NoteOutcome::Written);
        let text = dir.text(PATH);
        assert!(text.starts_with("위\n%%") && text.ends_with("%%\n아래") && text.contains("셋째"));
    }

    #[test]
    fn migrates_legacy_daily_markers_preserving_user_text() {
        let s = store(&[at("a", "회의", 0, &[])]);
        let dir = Dir::new();
        let legacy = "---\ndate: 2026-06-21\ntags:\n  - libreomi/daily\n---\n\n앞글\n\n%% libreomi:begin %%\n%% libreomi:end %%\n\n뒷글\n";
        put(&dir, legacy);
        assert_eq!(write(&s, &dir), NoteOutcome::Written);
        let text = dir.text(PATH);
        assert!(text.contains("- weft/daily"), "{text}");
        assert!(text.contains("앞글") && text.contains("뒷글"), "{text}");
        assert!(
            text.contains("%% weft:begin %%") && text.contains("%% weft:end %%"),
            "{text}"
        );
        assert!(
            !text.contains("libreomi:begin") && !text.contains("libreomi:end"),
            "{text}"
        );
    }

    #[test]
    fn broken_markers_and_foreign_files_are_left_alone() {
        let s = store(&[at("a", "회의", 0, &[])]);
        let dir = Dir::new();
        for text in ["내 일기", ""] {
            put(&dir, text);
            assert_eq!(write(&s, &dir), NoteOutcome::NoMarkers);
            assert_eq!(dir.text(PATH), text);
        }
        dir.delete(PATH).unwrap();
        write(&s, &dir);
        let good = dir.text(PATH);
        for text in [
            good.replace(BEGIN, ""),
            good.replace(END, ""),
            good.replace(BEGIN, "x")
                .replace(END, BEGIN)
                .replace('x', END),
            format!("{good}{BEGIN}\n"),
            format!("{good}{good}"),
        ] {
            put(&dir, &text);
            save(&s, &at("b", "새 대화", 1, &[]));
            assert_eq!(write(&s, &dir), NoteOutcome::NoMarkers);
            assert_eq!(dir.text(PATH), text);
        }
        dir.write(PATH, &[0xff, 0xfe]).unwrap();
        assert_eq!(write(&s, &dir), NoteOutcome::NoMarkers);
    }

    #[test]
    fn deleted_notes_and_conversations_follow_the_contract() {
        let s = store(&[at("a", "회의", 0, &[]), at("b", "통화", 1, &[])]);
        let dir = Dir::new();
        write(&s, &dir);
        s.lock().unwrap().delete_conversation("b").unwrap();
        assert_eq!(write(&s, &dir), NoteOutcome::Written);
        assert!(!dir.text(PATH).contains("통화"));
        s.lock().unwrap().delete_conversation("a").unwrap();
        assert_eq!(write(&s, &dir), NoteOutcome::Written);
        assert!(dir.text(PATH).contains("앱에 남은 대화가 없습니다."));

        save(&s, &at("a", "회의", 0, &[]));
        dir.delete(PATH).unwrap();
        assert_eq!(write(&s, &dir), NoteOutcome::DeletedByUser);
        export(&s, false);
        let jobs = s.lock().unwrap().jobs().unwrap();
        assert!(jobs.iter().any(|j| j.target == "day:2026-06-21"));
        assert_eq!(write(&s, &dir), NoteOutcome::Written);
        dir.delete(PATH).unwrap();
        assert_eq!(write(&s, &dir), NoteOutcome::DeletedByUser);
    }

    #[test]
    fn a_new_rule_moves_the_day_unless_it_holds_my_words() {
        let s = store(&[at("a", "회의", 0, &[]), at("x", "다음 날", 24, &[])]);
        let dir = Dir::new();
        write(&s, &dir);
        day(&s, &dir, "2026-06-22").unwrap();
        let mine = dir.text(PATH) + "내 글\n";
        put(&dir, &mine);
        // 옮기다 멈춘 뒤 규칙이 또 바뀐다.
        rules(&s, "", "B/{year}{month}{day}");
        dir.fail_delete.store(true, Ordering::Relaxed);
        assert!(day(&s, &dir, "2026-06-22").is_err());
        dir.fail_delete.store(false, Ordering::Relaxed);
        rules(&s, "", "C/{year}{month}{day}");
        assert_eq!(day(&s, &dir, "2026-06-22").unwrap(), NoteOutcome::Written);
        assert_eq!(dir.files(), ["C/20260622.md", PATH]);
        assert_eq!(day(&s, &dir, "2026-06-22").unwrap(), NoteOutcome::Unchanged);

        // 사용자의 글이 있으면 제자리에서 고치기만 한다.
        save(&s, &at("b", "통화", 1, &[]));
        assert_eq!(write(&s, &dir), NoteOutcome::NotMoved);
        let text = dir.text(PATH);
        assert!(text.contains("통화") && text.ends_with("내 글\n"));
        // 직접 옮기면 이어받는다.
        dir.write("C/20260621.md", text.as_bytes()).unwrap();
        dir.delete(PATH).unwrap();
        save(&s, &at("b", "바뀐 통화", 1, &[]));
        assert_eq!(write(&s, &dir), NoteOutcome::Written);
        assert_eq!(dir.files(), ["C/20260621.md", "C/20260622.md"]);
        assert!(dir.text("C/20260621.md").ends_with("내 글\n"));

        // 이름에 날짜가 없으면 경로로 링크한다.
        note(&s, &dir, "a");
        let text = dir.text("Conversations/2026/06/2026-06-21 0900 회의.md");
        assert!(
            text.contains("day: \"[[C/20260621|2026-06-21]]\""),
            "{text}"
        );
        rules(&s, "N/{title}", "C/{year}{month}{day}");
        note(&s, &dir, "a");
        write(&s, &dir);
        assert!(dir.text("C/20260621.md").contains("[[N/회의|회의]]"));
    }

    #[test]
    fn a_crash_before_recording_is_not_an_outside_edit() {
        let s = store(&[at("a", "회의", 0, &[])]);
        let dir = Dir::new();
        write(&s, &dir);
        let id = "day:2026-06-21";
        let before = s.lock().unwrap().vault_note(id).unwrap().unwrap();
        save(&s, &at("b", "통화", 1, &[]));
        write(&s, &dir);
        s.lock().unwrap().save_vault_note(&before).unwrap();
        save(&s, &at("c", "셋째", 2, &[]));
        assert_eq!(write(&s, &dir), NoteOutcome::Written);
        assert!(dir.text(PATH).contains("셋째"));
    }

    #[test]
    fn turned_off_means_untouched() {
        let s = store(&[at("a", "회의", 0, &[])]);
        let dir = Dir::new();
        Settings {
            daily_notes: false,
            ..Settings::default()
        }
        .save(&s.lock().unwrap())
        .unwrap();
        assert_eq!(write(&s, &dir), NoteOutcome::Unchanged);
        note(&s, &dir, "a");
        assert_eq!(dir.files().len(), 1);
        assert!(!dir.text(&dir.files()[0]).contains("day:"));
    }

    /// 쓰다 죽어 파일이 잘려도 구간 밖에 적은 글을 잃지 않는다.
    #[test]
    fn my_words_survive_a_write_cut_off_anywhere() {
        let s = store(&[at("a", "회의", 0, &[])]);
        let dir = Dir::new();
        write(&s, &dir);
        put(
            &dir,
            &("앞에 쓴 글\n".to_owned() + &dir.text(PATH) + "뒤에 쓴 글\n더 쓴 글"),
        );
        // 끝 표식 뒤에서 끊기면 구간은 온전하고 사용자의 글만 없다.
        for (n, back) in [usize::MAX, 400, 150, 30, 1].into_iter().enumerate() {
            let n = n as i64 * 2;
            save(&s, &at(&format!("n{n}"), &format!("대화 {n}"), 1, &[]));
            let len = dir.text(PATH).len();
            // 새 본문은 옛것보다 길다. 끝에서 `back`바이트를 남기고 끊는다.
            let full = {
                let copy = Dir::new();
                copy.write(PATH, dir.text(PATH).as_bytes()).unwrap();
                let last = s.lock().unwrap().vault_write("day:2026-06-21").unwrap();
                let record = s.lock().unwrap().vault_note("day:2026-06-21").unwrap();
                write(&s, &copy);
                let s = s.lock().unwrap();
                s.save_vault_write("day:2026-06-21", &last.unwrap())
                    .unwrap();
                s.save_vault_note(&record.unwrap()).unwrap();
                copy.text(PATH).len()
            };
            assert!(full > len);
            dir.cut.store(full.saturating_sub(back), Ordering::Relaxed);
            assert!(day(&s, &dir, "2026-06-21").is_err());
            assert!(
                !dir.read(PATH)
                    .unwrap()
                    .unwrap()
                    .ends_with("더 쓴 글".as_bytes())
            );
            save(
                &s,
                &at(&format!("m{n}"), &format!("대화 {}", n + 1), 1, &[]),
            );
            assert_eq!(write(&s, &dir), NoteOutcome::Written);
            let text = dir.text(PATH);
            assert!(text.starts_with("앞에 쓴 글\n---") && text.ends_with("뒤에 쓴 글\n더 쓴 글"));
            assert!(
                text.contains(&format!("대화 {n}")) && text.contains(&format!("대화 {}", n + 1))
            );
            assert_eq!(write(&s, &dir), NoteOutcome::Unchanged);
        }
    }

    #[test]
    fn a_cut_off_day_is_restored_even_after_turning_daily_notes_off() {
        let s = store(&[at("a", "회의", 0, &[])]);
        let dir = Dir::new();
        write(&s, &dir);
        put(&dir, &(dir.text(PATH) + "내 글"));
        save(&s, &at("b", "통화", 1, &[]));
        dir.cut.store(0, Ordering::Relaxed);
        assert!(day(&s, &dir, "2026-06-21").is_err());
        assert_eq!(dir.text(PATH), "");
        {
            let s = s.lock().unwrap();
            let off = Settings {
                daily_notes: false,
                ..Settings::load(&s).unwrap()
            };
            off.save(&s).unwrap();
        }
        write(&s, &dir);
        assert!(dir.text(PATH).contains("통화") && dir.text(PATH).ends_with("내 글"));
    }

    #[test]
    fn seconds_are_kept_for_zero_duration_midnight_and_shared_topics() {
        let mut timed = at("a", "아침 회의", 0, &["일정"]);
        timed.created_at += 5 * 60_000 + 17_000;
        timed.segments[0].start_at = Some(timed.created_at);
        timed.segments[0].end_at = Some(timed.created_at + 7 * 60_000 + 26_000);

        let mut zero = at("b", "빈 대화", 1, &[]);
        zero.created_at += 20 * 60_000 + 30_000;
        zero.segments.clear();

        let mut frag = at("c", "짧은 인사", 2, &[]);
        frag.created_at += 2 * 60_000 + 9_000;

        let mut relative = at("d", "상대 시각", 3, &[]);
        relative.created_at += 4 * 60_000 + 5_000;
        relative.segments[0].start_at = None;
        relative.segments[0].end_at = None;
        relative.segments[0].start = 0.0;
        relative.segments[0].end = 15.6;

        let mut midnight = at("e", "야간 통화", 14, &["일정"]);
        midnight.created_at += 55 * 60_000 + 10_000;
        midnight.segments[0].start_at = Some(midnight.created_at);
        midnight.segments[0].end_at = Some(midnight.created_at + 16 * 60_000 + 55_000);

        let s = store(&[timed, zero, frag, relative, midnight]);
        s.lock().unwrap().set_fragment("c", true).unwrap();
        let dir = Dir::new();
        for id in ["a", "b", "d", "e"] {
            note(&s, &dir, id);
        }
        assert_eq!(write(&s, &dir), NoteOutcome::Written);
        let text = dir.text(PATH);
        let a = "[[2026-06-21 0905 아침 회의|아침 회의]]";
        let e = "[[2026-06-21 2355 야간 통화|야간 통화]]";
        assert!(
            text.contains(&format!("- 09:05:17–09:12:43 {a} #topic/일정\n")),
            "{text}"
        );
        assert!(
            text.contains("- 10:20:30–10:20:30 [[2026-06-21 1020 빈 대화|빈 대화]]\n"),
            "{text}"
        );
        assert!(
            text.contains("- 12:04:05–12:04:20 [[2026-06-21 1204 상대 시각|상대 시각]]\n"),
            "{text}"
        );
        assert!(
            text.contains(&format!("- 23:55:10–00:12:05 {e} #topic/일정\n")),
            "{text}"
        );
        assert!(text.contains("- 짧은 대화 1건: 11:02:09\n"), "{text}");
        assert!(
            text.contains(&format!("### 일정\n\n- 09:05:17 {a}\n- 23:55:10 {e}\n")),
            "{text}"
        );
        assert_eq!(write(&s, &dir), NoteOutcome::Unchanged);
        // 대화 노트 파일 이름({time}=HHmm)과 frontmatter는 바뀌지 않는다.
        let note_text = dir.text("Conversations/2026/06/2026-06-21 0905 아침 회의.md");
        assert!(
            note_text.contains("created: 2026-06-21T09:05:17\n"),
            "{note_text}"
        );
        assert!(
            note_text.contains("duration: \"00:07:26\"\n"),
            "{note_text}"
        );
    }
}
