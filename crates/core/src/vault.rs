//! Markdown 노트 렌더링과 쓰기 규칙. 스펙: docs/specs/markdown-vault.md.

mod daily;

use std::sync::Mutex;

use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};
use serde_json::json;

use crate::{
    model::{Conversation, Memory, Source, Task, duration_ms, one_line, topic_tag},
    path_rule::{PathRuleError, PathRuleKind, expand},
    platform::{PlatformError, VaultFolder},
    settings::Settings,
    store::{Store, StoreError, VaultNote, VaultWrite},
};
use daily::day_link;
pub use daily::{day_of, day_target, queue_day, refresh_day, write_day};

/// 대기열에서 노트 쓰기를 가리키는 종류. 대상은 대화 ID이거나 [`day_target`]이다.
pub const JOB_KIND: &str = "note";

/// 폴더를 바꾼 횟수. 쓰던 도중에 폴더가 바뀌었는지 알아낸다.
const EPOCH_KEY: &str = "vault_epoch";

/// 노트의 절 제목에 쓰는 언어.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteLanguage {
    Korean,
    English,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteOutcome {
    /// 새로 썼거나 고쳤거나 옮겼다.
    Written,
    Unchanged,
    /// 밖에서 고쳤거나 앱이 썼는지 알 수 없는 내용이다. 건드리지 않았다.
    ExternallyModified,
    /// 날짜 노트의 자리에 있는 파일에 표식이 없거나 짝이 맞지 않는다. 건드리지 않았다.
    NoMarkers,
    /// 사용자가 노트를 지웠다. 다시 만들지 않았다.
    DeletedByUser,
    /// 날짜 노트에 사용자의 글이 있거나 새 자리가 차 있어 옛 자리에 두고 고쳤다.
    NotMoved,
}

#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Platform(#[from] PlatformError),
    #[error(transparent)]
    PathRule(#[from] PathRuleError),
}

/// 대화 하나의 노트를 최신 내용으로 맞춘다. 폴더를 읽고 쓰는 동안에는 저장소를 잠그지 않는다.
/// 한 번에 한 스레드에서만 부른다.
pub fn write_note(
    store: &Mutex<Store>,
    folder: &dyn VaultFolder,
    conversation_id: &str,
    tz: &TimeZone,
    language: NoteLanguage,
) -> Result<NoteOutcome, VaultError> {
    write_note_inner(store, folder, conversation_id, tz, language, false)
}

/// 사용자가 명시적으로 "앱 내용으로 덮어쓰기"를 선택했을 때만 외부 수정 보호를 건너뛴다.
pub fn write_note_force(
    store: &Mutex<Store>,
    folder: &dyn VaultFolder,
    conversation_id: &str,
    tz: &TimeZone,
    language: NoteLanguage,
) -> Result<NoteOutcome, VaultError> {
    write_note_inner(store, folder, conversation_id, tz, language, true)
}

fn same_ignoring_legacy_brand(existing: &[u8], expected: &[u8]) -> bool {
    if existing == expected {
        return true;
    }
    let Ok(existing_text) = std::str::from_utf8(existing) else {
        return false;
    };
    let Ok(expected_text) = std::str::from_utf8(expected) else {
        return false;
    };
    let normalize = |s: &str| {
        s.replace("\n  - libreomi\n", "\n  - weft\n")
            .replace("\n  - libreomi/daily\n", "\n  - weft/daily\n")
            .replace("%% libreomi:begin %%", "%% weft:begin %%")
            .replace("%% libreomi:end %%", "%% weft:end %%")
    };
    let norm_existing = normalize(existing_text);
    let norm_expected = normalize(expected_text);
    if norm_existing == norm_expected {
        return true;
    }
    // 구 LibreOmi 버전이 작성한 끝줄 태그(`- libreomi`)도 허용한다.
    norm_existing.trim_end().ends_with("\n  - libreomi")
        && format!(
            "{}\n  - weft",
            norm_existing.trim_end().trim_end_matches("\n  - libreomi")
        ) == norm_expected.trim_end()
}

fn write_note_inner(
    store: &Mutex<Store>,
    folder: &dyn VaultFolder,
    conversation_id: &str,
    tz: &TimeZone,
    language: NoteLanguage,
    force: bool,
) -> Result<NoteOutcome, VaultError> {
    // 대화가 지워졌어도 쓰다 만 파일은 되돌린다.
    let epoch = store.lock().unwrap().get::<u64>(EPOCH_KEY)?;
    let hash = |bytes: &[u8]| Some(fingerprint(bytes));
    let (record, resumed) = recover(store, folder, conversation_id, epoch, hash, |_| true)?;
    let (note, base, last) = {
        let store = store.lock().unwrap();
        let Some(conversation) = store.conversation(conversation_id)? else {
            // 기다리는 사이 지워진 대화다. 노트는 그대로 둔다.
            return Ok(NoteOutcome::Unchanged);
        };
        if conversation.fragment && record.is_none() {
            return Ok(NoteOutcome::Unchanged);
        }
        let settings = Settings::load(&store)?;
        let memories = store.memories_from(conversation_id)?;
        let tasks = store.tasks_from(conversation_id)?;
        let day = if settings.daily_notes {
            let date = local(conversation.created_at, tz).date();
            Some(day_link(&settings, date)?)
        } else {
            None
        };
        let note = render(
            &conversation,
            &memories,
            &tasks,
            tz,
            language,
            day.as_deref(),
        );
        (
            note.into_bytes(),
            base_path(&settings.note_path_rule, &conversation, tz)?,
            store.vault_write(conversation_id)?,
        )
    };

    let old = match &record {
        Some(r) => folder.read(&r.path)?,
        None => None,
    };
    if let (Some(r), Some(bytes)) = (&record, &old)
        && !force
        && fingerprint(bytes) != r.hash
        && !same_ignoring_legacy_brand(bytes, &note)
    {
        return Ok(NoteOutcome::ExternallyModified);
    }
    let recreate = record.as_ref().is_some_and(|r| r.recreate);
    let (path, current) = match &record {
        Some(r) if stays(r, last.as_ref(), &base) && (old.is_some() || recreate) => {
            (r.path.clone(), old.clone())
        }
        _ => {
            let found = find_path(store, folder, conversation_id, &base)?;
            match &record {
                // 대소문자만 바뀐 제목은 파일 시스템에 따라 같은 파일이다. 옮기면 방금 쓴 것을 지운다.
                Some(r) if old.is_some() && found.1 == old => (r.path.clone(), found.1),
                _ => found,
            }
        }
    };
    let known = record.as_ref().is_some_and(|r| r.path == path);
    match &current {
        None if record.is_some() && old.is_none() && !recreate => {
            return Ok(NoteOutcome::DeletedByUser);
        }
        Some(bytes) if !force && !known && !same_ignoring_legacy_brand(bytes, &note) => {
            return Ok(NoteOutcome::ExternallyModified);
        }
        _ => {}
    }

    // 기존 LibreOmi 태그만 다른 동일 내용은 파일을 다시 쓰지 않고 그대로 채택한다.
    if let Some(bytes) = &current
        && !force
        && *bytes != note
        && same_ignoring_legacy_brand(bytes, &note)
    {
        let adopted = VaultNote {
            conversation_id: conversation_id.into(),
            path,
            hash: fingerprint(bytes),
            recreate,
        };
        commit(store, epoch, |s| s.finish_vault_write(&adopted))?;
        return Ok(NoteOutcome::Unchanged);
    }

    let changed = current.as_ref() != Some(&note);
    let write = VaultWrite {
        path: path.clone(),
        hash: fingerprint(&note),
        base,
        body: changed.then(|| note.clone()),
    };
    if !commit(store, epoch, |s| {
        s.save_vault_write(conversation_id, &write)
    })? {
        // 폴더가 바뀌면서 새 작업이 등록됐다.
        return Ok(NoteOutcome::Unchanged);
    }
    let mut outcome = if resumed {
        NoteOutcome::Written
    } else {
        NoteOutcome::Unchanged
    };
    if changed {
        folder.write(&path, &note)?;
        outcome = NoteOutcome::Written;
    }
    // 기록보다 먼저 지운다. 여기서 멈춰도 다음 실행이 새 파일을 id로 알아본다.
    if let Some(r) = &record
        && old.is_some()
        && !known
    {
        folder.delete(&r.path)?;
        outcome = NoteOutcome::Written;
    }

    let note = VaultNote {
        conversation_id: conversation_id.into(),
        path,
        hash: write.hash,
        recreate: false,
    };
    commit(store, epoch, |s| s.finish_vault_write(&note))?;
    Ok(outcome)
}

/// 그사이 폴더가 바뀌었으면 옛 폴더의 기록을 남기지 않는다. 새 폴더에서 지운 노트로 보인다.
fn commit(
    store: &Mutex<Store>,
    epoch: Option<u64>,
    save: impl FnOnce(&Store) -> Result<(), StoreError>,
) -> Result<bool, VaultError> {
    let store = store.lock().unwrap();
    let same = store.get::<u64>(EPOCH_KEY)? == epoch;
    if same {
        save(&store)?;
    }
    Ok(same)
}

/// 지난번에 쓰다가 또는 기록하기 전에 멈췄으면 마저 한다. 이것이 없으면 잘린 파일과 함께 사용자의
/// 글을 잃고, 그 뒤에 내용이나 규칙이 또 바뀌었을 때 자기가 쓴 파일을 남의 것으로 본다.
/// `untouched`는 파일을 지워도 사용자의 글을 잃지 않는지 본다. 기록과 함께 파일을 바꿨는지를 준다.
fn recover(
    store: &Mutex<Store>,
    folder: &dyn VaultFolder,
    id: &str,
    epoch: Option<u64>,
    hash: impl Fn(&[u8]) -> Option<String>,
    untouched: impl Fn(&[u8]) -> bool,
) -> Result<(Option<VaultNote>, bool), VaultError> {
    let (record, last) = {
        let store = store.lock().unwrap();
        (store.vault_note(id)?, store.vault_write(id)?)
    };
    let unfinished = |w: &VaultWrite| {
        let recorded = |r: &VaultNote| r.path == w.path && r.hash == w.hash;
        w.body.is_some() || !record.as_ref().is_some_and(recorded)
    };
    let Some(last) = last.filter(unfinished) else {
        return Ok((record, false));
    };
    let Some(mut written) = folder.read(&last.path)? else {
        return Ok((record, false));
    };
    let mut changed = false;
    // 저장소는 파일을 비운 뒤 앞에서부터 쓴다. 쓰려던 것의 앞부분뿐이면 잘린 것이고 더해진 글은 없다.
    // 해시보다 먼저 본다. 날짜 노트는 구간이 온전해도 그 뒤가 잘렸을 수 있다.
    if let Some(body) = last.body
        && written.len() < body.len()
        && body.starts_with(&written)
    {
        folder.write(&last.path, &body)?;
        written = body;
        changed = true;
    }
    if hash(&written).as_ref() != Some(&last.hash) {
        return Ok((record, false));
    }
    if let Some(r) = &record
        && r.path != last.path
        && let Some(old) = folder.read(&r.path)?
    {
        if hash(&old).as_ref() != Some(&r.hash) || !untouched(&old) {
            // 그사이 옛 파일을 밖에서 고쳤다. 그쪽을 남긴다.
            if untouched(&written) {
                folder.delete(&last.path)?;
            }
            return Ok((record, changed));
        }
        folder.delete(&r.path)?;
        changed = true;
    }
    let note = VaultNote {
        conversation_id: id.into(),
        path: last.path,
        hash: last.hash,
        recreate: record.is_some_and(|r| r.recreate),
    };
    commit(store, epoch, |s| s.finish_vault_write(&note))?;
    Ok((Some(note), changed))
}

/// 모든 대화의 노트 쓰기를 등록한다. 사용자가 지운 노트도 다시 만든다.
/// `folder_changed`면 옛 폴더의 기록을 잊는다. 같은 폴더면 외부 수정을 알아보도록 남긴다.
pub fn prepare_export(store: &mut Store, folder_changed: bool, now: i64) -> Result<(), StoreError> {
    store.transaction(|store| {
        if folder_changed {
            store.clear_vault_notes()?;
            let epoch: u64 = store.get(EPOCH_KEY)?.unwrap_or(0);
            store.put(EPOCH_KEY, &(epoch + 1))?;
        } else {
            store.recreate_vault_notes()?;
        }
        queue_all(store, now)
    })
}

/// 경로 규칙을 바꾸거나 날짜 노트를 켰다. 지운 노트는 만들지 않는다. 트랜잭션 안에서 부른다.
pub fn queue_all(store: &Store, now: i64) -> Result<(), StoreError> {
    for id in store.conversation_ids()? {
        store.put_job(JOB_KIND, &id, "", now)?;
    }
    // 대화가 남지 않은 날의 노트도 옮긴다.
    for id in store.vault_day_ids()? {
        store.put_job(JOB_KIND, &id, "", now)?;
    }
    Ok(())
}

/// 비어 있거나 이 대화의 노트가 이미 있는 첫 경로와 그 내용.
// ponytail: `VaultFolder`에 목록이 없어 지금 제목의 경로만 본다. 제목이 달랐던 옛 노트까지
// 이어받아야 하면 목록 함수를 더하고 frontmatter를 훑는다.
fn find_path(
    store: &Mutex<Store>,
    folder: &dyn VaultFolder,
    conversation_id: &str,
    base: &str,
) -> Result<(String, Option<Vec<u8>>), VaultError> {
    for n in 1u32.. {
        let path = match n {
            1 => format!("{base}.md"),
            _ => format!("{base} {n}.md"),
        };
        match folder.read(&path)? {
            Some(bytes) if note_id(&bytes).as_deref() == Some(conversation_id) => {
                return Ok((path, Some(bytes)));
            }
            Some(_) => {}
            None => {
                // 다른 대화의 노트를 사용자가 지운 자리다. 전체 다시 내보내기가 되살릴 수 있다.
                let owner = store.lock().unwrap().vault_path_owner(&path)?;
                if owner.is_none_or(|o| o == conversation_id) {
                    return Ok((path, None));
                }
            }
        }
    }
    unreachable!("빈 번호가 없을 만큼 노트가 많을 수 없다")
}

/// 규칙과 제목이 그대로면 번호가 붙은 자리에 둔다. 기록이 없는 예전 노트는 경로로 짐작한다.
fn stays(record: &VaultNote, last: Option<&VaultWrite>, base: &str) -> bool {
    match last {
        Some(w) if w.path == record.path => w.base == base,
        _ => follows(&record.path, base),
    }
}

/// 충돌 번호가 붙은 경로도 같은 제목의 것이다.
fn follows(path: &str, base: &str) -> bool {
    path.strip_prefix(base)
        .and_then(|rest| rest.strip_suffix(".md"))
        .is_some_and(|n| {
            n.is_empty()
                || n.strip_prefix(' ')
                    .is_some_and(|n| n.parse::<u32>().is_ok())
        })
}

fn note_id(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    if lines.next()? != "---" {
        return None;
    }
    let value = lines
        .take_while(|line| *line != "---")
        .find_map(|line| line.strip_prefix("id:"))?
        .trim();
    // 편집기가 속성을 다시 쓰면서 따옴표를 떼거나 바꾼 것도 읽는다.
    Some(serde_json::from_str(value).unwrap_or_else(|_| value.trim_matches('\'').to_owned()))
}

/// 바뀌었는지만 본다. DB에 남으므로 버전마다 달라질 수 있는 표준 해시를 쓰지 않는다 (FNV-1a).
fn fingerprint(bytes: &[u8]) -> String {
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}-{}", bytes.len())
}

fn local(ms: i64, tz: &TimeZone) -> ZonedDateTime {
    Timestamp::from_millisecond(ms)
        .unwrap_or_default()
        .to_zoned_datetime(tz.clone())
}

/// 확장자와 충돌 번호를 뺀 경로.
fn base_path(rule: &str, c: &Conversation, tz: &TimeZone) -> Result<String, PathRuleError> {
    let at = local(c.created_at, tz).datetime();
    expand(PathRuleKind::Conversation, rule, at, &c.title, c.source)
}

/// 앱 언어가 아니라 대화의 언어를 따른다. 언어 설정을 바꿔도 노트가 모두 바뀌지 않는다.
pub fn language_of(c: &Conversation) -> NoteLanguage {
    let mut chars = c.segments.iter().flat_map(|s| s.text.chars());
    if chars.any(|c| ('가'..='힣').contains(&c)) {
        NoteLanguage::Korean
    } else {
        NoteLanguage::English
    }
}

fn due_mark(task: &Task, tz: &TimeZone) -> String {
    task.due_date.map_or(String::new(), |due| {
        local(due, tz).strftime(" 📅 %Y-%m-%d").to_string()
    })
}

/// 같은 입력은 항상 같은 바이트다.
pub fn render(
    c: &Conversation,
    memories: &[Memory],
    tasks: &[Task],
    tz: &TimeZone,
    language: NoteLanguage,
    day: Option<&str>,
) -> String {
    let [summary, todo, memory, transcript, speaker] = match language {
        NoteLanguage::Korean => ["요약", "할 일", "메모리", "전사문", "화자"],
        NoteLanguage::English => ["Summary", "Tasks", "Memories", "Transcript", "Speaker"],
    };
    let estimated = match language {
        NoteLanguage::Korean => "SD 카드에서 옮긴 녹음이라 날짜와 시각은 추정한 값입니다.",
        NoteLanguage::English => "Copied from the SD card, so the date and times are estimates.",
    };
    let seconds = duration_ms(&c.segments) / 1_000;
    let mut front = vec![
        // JSON 문자열은 그대로 YAML 문자열이다.
        format!("id: {}", json!(c.id)),
        // Obsidian의 날짜 속성은 시간대 표기를 받지 않는다.
        local(c.created_at, tz)
            .strftime("created: %Y-%m-%dT%H:%M:%S")
            .to_string(),
        // 따옴표가 없으면 YAML 1.1이 60진수로 읽는다.
        format!(
            "duration: \"{:02}:{:02}:{:02}\"",
            seconds / 3_600,
            seconds / 60 % 60,
            seconds % 60
        ),
    ];
    if let Some(source) = c.source {
        front.push(format!("source: {}", source.as_str()));
    }
    let backends: Vec<_> = [("stt", c.stt_backend), ("llm", c.llm_backend)]
        .into_iter()
        .filter_map(|(stage, backend)| Some(format!("\n  - {stage}/{}", backend?.as_str())))
        .collect();
    if !backends.is_empty() {
        front.push(format!("backend:{}", backends.concat()));
    }
    if !c.topics.is_empty() {
        let items = c.topics.iter().map(|t| format!("\n  - {}", json!(t)));
        front.push(format!("topics:{}", items.collect::<String>()));
    }
    if let Some(day) = day {
        front.push(format!("day: {}", json!(day)));
    }
    let tags = c
        .topics
        .iter()
        .map(|t| format!("\n  - topic/{}", topic_tag(t)));
    front.push(format!("tags:\n  - weft{}", tags.collect::<String>()));
    let mut blocks = vec![format!("---\n{}\n---", front.join("\n"))];

    let title = escape(&c.title);
    if !title.is_empty() {
        blocks.push(format!("# {title}"));
    }
    if c.source == Some(Source::Sdcard) {
        // 저장소 프로토콜에 녹음 시각이 없다. 옮긴 시각에서 길이를 뺀 값이다.
        blocks.push(format!("> {estimated}"));
    }
    let mut section = |name: &str, lines: Vec<String>| {
        if !lines.is_empty() {
            blocks.push(format!("## {name}\n\n{}", lines.join("\n")));
        }
    };
    section(summary, c.summary.trim().lines().map(escape).collect());
    section(
        todo,
        tasks
            .iter()
            .map(|t| {
                let mark = if t.is_completed { 'x' } else { ' ' };
                let mut line = format!("- [{mark}] {}{}", escape(&t.title), due_mark(t, tz));
                let description = escape(t.description.as_deref().unwrap_or_default());
                if !description.is_empty() {
                    line += &format!("\n    - {description}");
                }
                line
            })
            .collect(),
    );
    section(
        memory,
        memories
            .iter()
            .map(|m| format!("- {}", escape(&m.content)))
            .collect(),
    );
    section(
        transcript,
        c.segments
            .iter()
            .filter(|s| !s.text.trim().is_empty())
            .map(|s| {
                let at = s
                    .start_at
                    .unwrap_or(c.created_at + (s.start * 1_000.0) as i64);
                let label = if let Some(name) = c.speaker_names.get(&s.speaker_id)
                    && !name.trim().is_empty()
                {
                    escape(name)
                } else {
                    format!("{speaker} {}", s.speaker_id + 1)
                };
                format!(
                    "- {} **{label}:** {}",
                    local(at, tz).strftime("%H:%M:%S"),
                    escape(&s.text)
                )
            })
            .collect(),
    );
    blocks.join("\n\n") + "\n"
}

/// 한 줄짜리 일반 글자로 보이게 한다. 태그, 링크, 주석처럼 Obsidian이 더한 문법도 막는다.
fn escape(text: &str) -> String {
    let line = one_line(&text.replace(char::is_control, " "));
    let mut out = String::with_capacity(line.len());
    // 줄 맨 앞에서만 뜻이 있는 목록, 인용, 밑줄 제목.
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let ordered = digits > 0 && line[digits..].starts_with(['.', ')']);
    let mut previous = None;
    for (at, ch) in line.char_indices() {
        let special = "\\`*[]<#$".contains(ch)
            // 낱말 안의 밑줄은 강조가 아니다. 막으면 주소가 깨진다.
            || ch == '_' && !(previous.is_some_and(char::is_alphanumeric)
                && line[at + 1..].starts_with(char::is_alphanumeric))
            // `3~4시`나 `50%`는 그대로 두고 겹친 것만 막는다.
            || "~=%".contains(ch) && previous == Some(ch)
            || at == 0 && "-+>=".contains(ch)
            || ordered && at == digits;
        if special {
            out.push('\\');
        }
        out.push(ch);
        previous = Some(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use std::{fs, io::ErrorKind, path::Path, sync::atomic::*};

    use super::*;
    use crate::{
        model::{Backend, Segment},
        platform::PlatformResult,
    };

    pub(super) const AT: i64 = 1_782_000_000_000; // 2026-06-21 09:00 KST

    fn base_path(c: &Conversation, tz: &TimeZone) -> String {
        super::base_path("", c, tz).unwrap()
    }

    fn render(
        c: &Conversation,
        memories: &[Memory],
        tasks: &[Task],
        tz: &TimeZone,
        language: NoteLanguage,
    ) -> String {
        super::render(c, memories, tasks, tz, language, None)
    }

    pub(super) struct Dir {
        root: tempfile::TempDir,
        pub(super) writes: AtomicU32,
        fail_write: AtomicBool,
        pub(super) fail_delete: AtomicBool,
        /// 다음 쓰기가 이만큼만 남기고 끊긴다. 앱이 죽은 것과 같은 상태다.
        pub(super) cut: AtomicUsize,
    }

    impl Dir {
        pub(super) fn new() -> Self {
            Self {
                root: tempfile::tempdir().unwrap(),
                writes: AtomicU32::new(0),
                fail_write: AtomicBool::new(false),
                fail_delete: AtomicBool::new(false),
                cut: AtomicUsize::new(usize::MAX),
            }
        }

        pub(super) fn files(&self) -> Vec<String> {
            fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
                for entry in fs::read_dir(dir).unwrap() {
                    let path = entry.unwrap().path();
                    if path.is_dir() {
                        walk(&path, root, out);
                    } else {
                        let name = path.strip_prefix(root).unwrap();
                        out.push(name.to_str().unwrap().to_owned());
                    }
                }
            }
            let mut out = vec![];
            walk(self.root.path(), self.root.path(), &mut out);
            out.sort();
            out
        }

        pub(super) fn text(&self, path: &str) -> String {
            String::from_utf8(self.read(path).unwrap().unwrap()).unwrap()
        }
    }

    fn failed(e: std::io::Error) -> PlatformError {
        PlatformError::Failed(e.to_string())
    }

    impl VaultFolder for Dir {
        fn read(&self, path: &str) -> PlatformResult<Option<Vec<u8>>> {
            match fs::read(self.root.path().join(path)) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
                Err(e) => Err(failed(e)),
            }
        }
        fn write(&self, path: &str, bytes: &[u8]) -> PlatformResult<()> {
            if self.fail_write.load(Ordering::Relaxed) {
                return Err(PlatformError::AccessLost("test".into()));
            }
            self.writes.fetch_add(1, Ordering::Relaxed);
            let path = self.root.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).map_err(failed)?;
            let cut = self.cut.swap(usize::MAX, Ordering::Relaxed);
            fs::write(path, &bytes[..cut.min(bytes.len())]).map_err(failed)?;
            if cut < bytes.len() {
                return Err(PlatformError::Failed("killed".into()));
            }
            Ok(())
        }
        fn delete(&self, path: &str) -> PlatformResult<()> {
            if self.fail_delete.load(Ordering::Relaxed) {
                return Err(PlatformError::Failed("test".into()));
            }
            fs::remove_file(self.root.path().join(path)).map_err(failed)
        }
    }

    pub(super) fn seoul() -> TimeZone {
        TimeZone::fixed(jiff::tz::offset(9))
    }

    pub(super) fn conversation(id: &str, title: &str) -> Conversation {
        Conversation {
            id: id.into(),
            created_at: AT,
            title: title.into(),
            summary: "요약 한 줄".into(),
            segments: vec![Segment {
                text: "안녕하세요".into(),
                speaker_id: 1,
                start: 0.0,
                end: 65.0,
                is_user: false,
                start_at: Some(AT),
                end_at: Some(AT + 65_000),
                raw_text: None,
                user_edited: false,
            }],
            source: Some(Source::Omi),
            stt_backend: Some(Backend::OnDevice),
            llm_backend: Some(Backend::Cloud),
            topics: vec![],
            fragment: false,
            speaker_names: Default::default(),
        }
    }

    pub(super) fn store(conversations: &[Conversation]) -> Mutex<Store> {
        let store = Store::open_in_memory().unwrap();
        for c in conversations {
            store.save_conversation(c).unwrap();
        }
        Mutex::new(store)
    }

    pub(super) fn save(store: &Mutex<Store>, c: &Conversation) {
        store.lock().unwrap().save_conversation(c).unwrap();
    }

    pub(super) fn export(store: &Mutex<Store>, folder_changed: bool) {
        prepare_export(&mut store.lock().unwrap(), folder_changed, 5).unwrap();
    }

    fn try_write(
        s: &Mutex<Store>,
        dir: &dyn VaultFolder,
        id: &str,
    ) -> Result<NoteOutcome, VaultError> {
        write_note(s, dir, id, &seoul(), NoteLanguage::Korean)
    }

    fn write(s: &Mutex<Store>, dir: &Dir, id: &str) -> NoteOutcome {
        try_write(s, dir, id).unwrap()
    }

    fn path(name: &str) -> String {
        format!("Conversations/2026/06/2026-06-21 0900 {name}.md")
    }

    pub(super) fn task(title: &str) -> Task {
        Task {
            id: title.into(),
            title: title.into(),
            description: None,
            due_date: None,
            created_at: AT,
            source_conversation_id: Some("a".into()),
            is_completed: false,
            notification_id: 1,
        }
    }

    pub(super) fn memory(content: &str) -> Memory {
        Memory {
            id: content.into(),
            content: content.into(),
            category: "fact".into(),
            created_at: AT,
            source_conversation_id: Some("a".into()),
        }
    }

    #[test]
    fn renders_every_section_in_both_languages() {
        let c = conversation("a", "주간 회의");
        let tasks = [
            Task {
                // UTC로는 전날이다. 기한은 기기 시간대의 날짜여야 한다.
                due_date: Some(AT + 86_400_000 - 3_600_000),
                description: Some("표 포함".into()),
                ..task("보고서")
            },
            Task {
                is_completed: true,
                ..task("예약")
            },
        ];
        let memories = [memory("차를 좋아함")];
        let note = render(&c, &memories, &tasks, &seoul(), NoteLanguage::Korean);
        assert_eq!(
            note,
            "---\nid: \"a\"\ncreated: 2026-06-21T09:00:00\nduration: \"00:01:05\"\nsource: omi\n\
             backend:\n  - stt/on_device\n  - llm/cloud\ntags:\n  - weft\n---\n\n\
             # 주간 회의\n\n## 요약\n\n요약 한 줄\n\n\
             ## 할 일\n\n- [ ] 보고서 📅 2026-06-22\n    - 표 포함\n- [x] 예약\n\n\
             ## 메모리\n\n- 차를 좋아함\n\n\
             ## 전사문\n\n- 09:00:00 **화자 2:** 안녕하세요\n"
        );
        let english = render(&c, &memories, &tasks, &seoul(), NoteLanguage::English);
        for heading in ["## Summary", "## Tasks", "## Memories", "## Transcript"] {
            assert!(english.contains(heading), "{heading}");
        }
        assert!(english.contains("**Speaker 2:**"));
    }

    #[test]
    fn topics_become_properties_and_tags() {
        let c = Conversation {
            topics: vec!["부엌 공사".into(), "yes: \"no\"".into()],
            ..conversation("a", "x")
        };
        let note = render(&c, &[], &[], &seoul(), NoteLanguage::Korean);
        assert!(
            note.contains(
                "topics:\n  - \"부엌 공사\"\n  - \"yes: \\\"no\\\"\"\n\
                 tags:\n  - weft\n  - topic/부엌-공사\n  - topic/yes-no\n---"
            ),
            "{note}"
        );
    }

    #[test]
    fn sd_recordings_say_their_time_is_estimated() {
        let c = Conversation {
            source: Some(Source::Sdcard),
            ..conversation("a", "x")
        };
        let korean = render(&c, &[], &[], &seoul(), NoteLanguage::Korean);
        assert!(
            korean.contains("# x\n\n> SD 카드에서 옮긴 녹음이라"),
            "{korean}"
        );
        let english = render(&c, &[], &[], &seoul(), NoteLanguage::English);
        assert!(english.contains("\n> Copied from the SD card"), "{english}");
    }

    #[test]
    fn empty_sections_and_unknown_origin_are_left_out() {
        let c = Conversation {
            title: " ".into(),
            summary: "\n".into(),
            segments: vec![],
            source: None,
            stt_backend: None,
            llm_backend: None,
            ..conversation("a", "")
        };
        assert_eq!(
            render(&c, &[], &[], &seoul(), NoteLanguage::Korean),
            "---\nid: \"a\"\ncreated: 2026-06-21T09:00:00\nduration: \"00:00:00\"\n\
             tags:\n  - weft\n---\n"
        );
        assert_eq!(format!("{}.md", base_path(&c, &seoul())), path("Untitled"));
    }

    #[test]
    fn markdown_in_content_stays_plain_text() {
        for (raw, safe) in [
            ("# 제목\n---", "\\# 제목 ---"),
            ("- 항목", "\\- 항목"),
            ("> 인용", "\\> 인용"),
            ("12. 항목", "12\\. 항목"),
            ("1) 항목", "1\\) 항목"),
            ("=", "\\="),
            ("[[링크]] #태그", "\\[\\[링크\\]\\] \\#태그"),
            ("<b>*a*_b_`c`$d$\\", "\\<b>\\*a\\*\\_b\\_\\`c\\`\\$d\\$\\\\"),
            ("%%주석%% ~~a~~ ==b==", "%\\%주석%\\% ~\\~a~\\~ =\\=b=\\="),
            ("3~4시, 50% 3.5 a-b", "3~4시, 50% 3.5 a-b"),
            ("https://a.b/c_d _e_", "https://a.b/c_d \\_e\\_"),
        ] {
            assert_eq!(escape(raw), safe);
        }
        let c = Conversation {
            summary: "첫 줄\n---\n\n## 가짜 절".into(),
            ..conversation("a", "x")
        };
        let note = render(&c, &[], &[], &seoul(), NoteLanguage::Korean);
        assert!(note.contains("첫 줄\n\\---\n\n\\#\\# 가짜 절\n"), "{note}");
    }

    #[test]
    fn paths_are_safe_and_bounded() {
        let base = |title: &str| {
            let base = base_path(&conversation("a", title), &seoul());
            base.strip_prefix("Conversations/2026/06/2026-06-21 0900 ")
                .unwrap()
                .to_owned()
        };
        assert_eq!(
            base("a\\b/c:d*e?f\"g<h>i|j#k^l[m]n\u{7}o"),
            "a b c d e f g h i j k l m n o"
        );
        assert_eq!(base(" ../..  비밀. "), "비밀");
        assert_eq!(base("???"), "Untitled");
        assert_eq!(base(&"가".repeat(50)), "가".repeat(40));
        // 잘린 끝에 남은 점과 공백도 뗀다.
        assert_eq!(base(&format!("{}. b", "a".repeat(118))), "a".repeat(118));
        let utc = base_path(&conversation("a", "x"), &TimeZone::UTC);
        assert_eq!(utc, "Conversations/2026/06/2026-06-21 0000 x");
    }

    #[test]
    fn writing_twice_changes_nothing() {
        let (s, dir) = (store(&[conversation("a", "회의")]), Dir::new());
        assert_eq!(write(&s, &dir, "a"), NoteOutcome::Written);
        assert_eq!(write(&s, &dir, "a"), NoteOutcome::Unchanged);
        assert_eq!(write(&s, &dir, "gone"), NoteOutcome::Unchanged);
        assert_eq!(dir.writes.load(Ordering::Relaxed), 1);
        assert_eq!(dir.files(), [path("회의")]);
    }

    #[test]
    fn same_minute_and_foreign_files_get_numbers() {
        let s = store(&[conversation("a", "회의"), conversation("b", "회의")]);
        let dir = Dir::new();
        dir.write(&path("회의"), b"mine").unwrap();
        write(&s, &dir, "a");
        write(&s, &dir, "b");
        assert_eq!(dir.files(), [path("회의 2"), path("회의 3"), path("회의")]);
        assert_eq!(dir.text(&path("회의")), "mine");
        // 번호가 붙은 노트는 내용이 바뀌어도 제자리에 있다.
        let mut b = conversation("b", "회의");
        b.summary = "새 요약".into();
        save(&s, &b);
        fs::remove_file(dir.root.path().join(path("회의"))).unwrap();
        assert_eq!(write(&s, &dir, "b"), NoteOutcome::Written);
        assert_eq!(dir.files(), [path("회의 2"), path("회의 3")]);
        assert!(dir.text(&path("회의 3")).contains("새 요약"));
    }

    #[test]
    fn title_change_moves_the_note() {
        let (s, dir) = (store(&[conversation("a", "")]), Dir::new());
        write(&s, &dir, "a");
        assert_eq!(dir.files(), [path("Untitled")]);
        save(&s, &conversation("a", "회의"));
        // 옛 파일을 못 지워도 다시 하면 하나만 남는다.
        dir.fail_delete.store(true, Ordering::Relaxed);
        assert!(try_write(&s, &dir, "a").is_err());
        assert_eq!(dir.files().len(), 2);
        dir.fail_delete.store(false, Ordering::Relaxed);
        assert_eq!(write(&s, &dir, "a"), NoteOutcome::Written);
        assert_eq!(dir.files(), [path("회의")]);
        assert_eq!(write(&s, &dir, "a"), NoteOutcome::Unchanged);

        // 옮긴 뒤 기록하기 전에 죽은 경우. 사용자가 지운 것으로 보면 안 된다.
        let moved = path("새 회의");
        save(&s, &conversation("a", "새 회의"));
        let before = s.lock().unwrap().vault_note("a").unwrap().unwrap();
        write(&s, &dir, "a");
        s.lock().unwrap().save_vault_note(&before).unwrap();
        assert_eq!(write(&s, &dir, "a"), NoteOutcome::Unchanged);
        assert_eq!(dir.files(), [moved]);
    }

    /// Android의 공유 저장소처럼 대소문자를 구별하지 않는 폴더.
    struct CaseInsensitive(Dir);

    impl VaultFolder for CaseInsensitive {
        fn read(&self, path: &str) -> PlatformResult<Option<Vec<u8>>> {
            self.0.read(&path.to_lowercase())
        }
        fn write(&self, path: &str, bytes: &[u8]) -> PlatformResult<()> {
            self.0.write(&path.to_lowercase(), bytes)
        }
        fn delete(&self, path: &str) -> PlatformResult<()> {
            self.0.delete(&path.to_lowercase())
        }
    }

    #[test]
    fn case_only_title_change_keeps_the_file() {
        let s = store(&[conversation("a", "Meeting")]);
        let dir = CaseInsensitive(Dir::new());
        try_write(&s, &dir, "a").unwrap();
        save(&s, &conversation("a", "meeting"));
        assert_eq!(try_write(&s, &dir, "a").unwrap(), NoteOutcome::Written);
        assert_eq!(try_write(&s, &dir, "a").unwrap(), NoteOutcome::Unchanged);
        assert_eq!(dir.0.files().len(), 1);
        assert!(dir.0.text(&dir.0.files()[0]).contains("# meeting"));
    }

    #[test]
    fn external_edits_are_never_overwritten() {
        let (s, dir) = (store(&[conversation("a", "회의")]), Dir::new());
        write(&s, &dir, "a");
        let edited = dir.text(&path("회의")) + "\n내 메모\n";
        dir.write(&path("회의"), edited.as_bytes()).unwrap();
        for title in ["회의", "새 제목"] {
            save(&s, &conversation("a", title));
            assert_eq!(write(&s, &dir, "a"), NoteOutcome::ExternallyModified);
        }
        for folder_changed in [false, true] {
            save(&s, &conversation("a", "회의"));
            export(&s, folder_changed);
            assert_eq!(write(&s, &dir, "a"), NoteOutcome::ExternallyModified);
        }
        assert_eq!(dir.files(), [path("회의")]);
        assert_eq!(dir.text(&path("회의")), edited);
    }

    #[test]
    fn deleted_notes_come_back_only_on_full_export() {
        let s = store(&[conversation("a", "회의"), conversation("b", "회의")]);
        let dir = Dir::new();
        write(&s, &dir, "a");
        dir.delete(&path("회의")).unwrap();
        for title in ["회의", "새 제목"] {
            save(&s, &conversation("a", title));
            assert_eq!(write(&s, &dir, "a"), NoteOutcome::DeletedByUser);
        }
        // 지운 노트의 자리를 다른 대화가 가져가지 않는다.
        assert_eq!(write(&s, &dir, "b"), NoteOutcome::Written);
        assert_eq!(dir.files(), [path("회의 2")]);

        save(&s, &conversation("a", "회의"));
        export(&s, false);
        let jobs = s.lock().unwrap().jobs().unwrap();
        assert_eq!(jobs.len(), 2);
        assert!(jobs.iter().all(|j| j.kind == JOB_KIND));
        assert_eq!(write(&s, &dir, "a"), NoteOutcome::Written);
        assert_eq!(write(&s, &dir, "b"), NoteOutcome::Unchanged);
        assert_eq!(dir.files(), [path("회의 2"), path("회의")]);
        // 되살리는 것은 한 번뿐이다.
        dir.delete(&path("회의")).unwrap();
        assert_eq!(write(&s, &dir, "a"), NoteOutcome::DeletedByUser);
    }

    #[test]
    fn failed_write_recovers_on_retry() {
        let (s, dir) = (store(&[conversation("a", "회의")]), Dir::new());
        dir.fail_write.store(true, Ordering::Relaxed);
        assert!(matches!(
            try_write(&s, &dir, "a"),
            Err(VaultError::Platform(PlatformError::AccessLost(_)))
        ));
        assert_eq!(s.lock().unwrap().vault_note("a").unwrap(), None);
        dir.fail_write.store(false, Ordering::Relaxed);
        assert_eq!(write(&s, &dir, "a"), NoteOutcome::Written);
    }

    #[test]
    fn new_folder_gets_every_note_and_adopts_existing_ones() {
        let s = store(&[conversation("a", "회의"), conversation("b", "회의")]);
        let (old, new) = (Dir::new(), Dir::new());
        write(&s, &old, "a");
        write(&s, &old, "b");
        // 새 폴더에는 이미 b의 노트가 있다. 편집기가 따옴표를 떼고 줄 끝을 바꿨다.
        let edited = old
            .text(&path("회의 2"))
            .replace("id: \"b\"", "id: b")
            .replace('\n', "\r\n");
        new.write(&path("회의"), edited.as_bytes()).unwrap();
        export(&s, true);
        assert_eq!(write(&s, &new, "b"), NoteOutcome::ExternallyModified);
        assert_eq!(write(&s, &new, "a"), NoteOutcome::Written);
        assert_eq!(new.files(), [path("회의 2"), path("회의")]);
        assert_eq!(old.files().len(), 2);
        // 예전 폴더로 돌아가면 그대로 이어받고 이후 변경도 쓴다.
        export(&s, true);
        assert_eq!(write(&s, &old, "a"), NoteOutcome::Unchanged);
        assert_eq!(write(&s, &old, "b"), NoteOutcome::Unchanged);
        save(&s, &conversation("b", "바뀐 제목"));
        assert_eq!(write(&s, &old, "b"), NoteOutcome::Written);
        assert_eq!(old.files(), [path("바뀐 제목"), path("회의")]);
    }

    /// 쓰는 도중에 사용자가 폴더를 바꾼다. 잠금을 쥔 채 폴더를 부르면 여기서 멈춘다.
    struct SwitchDuringWrite<'a>(Dir, &'a Mutex<Store>);

    impl VaultFolder for SwitchDuringWrite<'_> {
        fn read(&self, path: &str) -> PlatformResult<Option<Vec<u8>>> {
            self.0.read(path)
        }
        fn write(&self, path: &str, bytes: &[u8]) -> PlatformResult<()> {
            export(self.1, true);
            self.0.write(path, bytes)
        }
        fn delete(&self, path: &str) -> PlatformResult<()> {
            self.0.delete(path)
        }
    }

    #[test]
    fn folder_change_during_a_write_leaves_no_stale_record() {
        let s = store(&[conversation("a", "회의")]);
        try_write(&s, &SwitchDuringWrite(Dir::new(), &s), "a").unwrap();
        assert_eq!(s.lock().unwrap().vault_note("a").unwrap(), None);
        assert_eq!(write(&s, &Dir::new(), "a"), NoteOutcome::Written);
    }

    pub(super) fn rules(store: &Mutex<Store>, note: &str, daily: &str) {
        let store = store.lock().unwrap();
        let settings = Settings {
            note_path_rule: note.into(),
            daily_path_rule: daily.into(),
            ..Settings::load(&store).unwrap()
        };
        settings.save(&store).unwrap();
    }

    #[test]
    fn a_new_rule_moves_only_what_the_app_wrote() {
        let ids = ["a", "b", "c", "d"];
        let s = store(&ids.map(|id| conversation(id, id)));
        let dir = Dir::new();
        for id in ids {
            write(&s, &dir, id);
        }
        let edited = dir.text(&path("b")) + "내 메모\n";
        dir.write(&path("b"), edited.as_bytes()).unwrap();
        dir.delete(&path("c")).unwrap();
        dir.write("Notes/d.md", b"mine").unwrap();
        rules(&s, "Notes/{title}", "");
        let expected = [
            NoteOutcome::Written,
            NoteOutcome::ExternallyModified,
            NoteOutcome::DeletedByUser,
            NoteOutcome::Written,
        ];
        assert_eq!(ids.map(|id| write(&s, &dir, id)), expected);
        let files = [
            path("b"),
            "Notes/a.md".into(),
            "Notes/d 2.md".into(),
            "Notes/d.md".into(),
        ];
        assert_eq!(dir.files(), files);
        assert_eq!(dir.text(&path("b")), edited);
        assert_eq!(dir.text("Notes/d.md"), "mine");
        assert_eq!(write(&s, &dir, "a"), NoteOutcome::Unchanged);
    }

    /// 옮기다 멈춘 사이에 규칙과 내용이 또 바뀌어도 사본이 남지 않는다.
    #[test]
    fn a_move_interrupted_between_two_rules_leaves_one_file() {
        let (s, dir) = (store(&[conversation("a", "회의")]), Dir::new());
        write(&s, &dir, "a");
        rules(&s, "B/{title}", "");
        dir.fail_delete.store(true, Ordering::Relaxed);
        assert!(try_write(&s, &dir, "a").is_err());
        assert_eq!(dir.files(), ["B/회의.md".to_owned(), path("회의")]);
        dir.fail_delete.store(false, Ordering::Relaxed);
        rules(&s, "C/{title}", "");
        save(&s, &conversation("a", "새 회의"));
        assert_eq!(write(&s, &dir, "a"), NoteOutcome::Written);
        assert_eq!(dir.files(), ["C/새 회의.md"]);

        // 같은 규칙으로 다시 해도 마저 옮긴다. 내용이 같아 해시만으로는 구별되지 않는 경우다.
        rules(&s, "D/{title}", "");
        dir.fail_delete.store(true, Ordering::Relaxed);
        assert!(try_write(&s, &dir, "a").is_err());
        dir.fail_delete.store(false, Ordering::Relaxed);
        assert_eq!(write(&s, &dir, "a"), NoteOutcome::Written);
        assert_eq!(dir.files(), ["D/새 회의.md"]);
    }

    #[test]
    fn an_edit_during_an_interrupted_move_wins() {
        let (s, dir) = (store(&[conversation("a", "회의")]), Dir::new());
        write(&s, &dir, "a");
        rules(&s, "B/{title}", "");
        dir.fail_delete.store(true, Ordering::Relaxed);
        assert!(try_write(&s, &dir, "a").is_err());
        dir.fail_delete.store(false, Ordering::Relaxed);
        dir.write(&path("회의"), b"edited").unwrap();
        assert_eq!(write(&s, &dir, "a"), NoteOutcome::ExternallyModified);
        assert_eq!(dir.files(), [path("회의")]);
    }

    /// 새 규칙의 경로가 옛 경로에서 끝의 숫자만 뺀 모양이어도 충돌 번호로 보지 않는다.
    #[test]
    fn digits_from_the_old_rule_are_not_a_collision_number() {
        let (s, dir) = (store(&[conversation("a", "회의")]), Dir::new());
        rules(&s, "N/{title} {year}", "");
        write(&s, &dir, "a");
        rules(&s, "N/{title}", "");
        assert_eq!(write(&s, &dir, "a"), NoteOutcome::Written);
        assert_eq!(dir.files(), ["N/회의.md"]);
    }

    /// 예전 판이 남긴 기록(`vault_writes` 없음)으로 새 판이 이어 쓴다.
    #[test]
    fn notes_from_the_previous_version_stay_where_they_are() {
        let c = conversation("a", "회의");
        let (s, dir) = (store(std::slice::from_ref(&c)), Dir::new());
        let old = render(&c, &[], &[], &seoul(), NoteLanguage::Korean);
        let numbered = path("회의 2");
        dir.write(&numbered, old.as_bytes()).unwrap();
        s.lock()
            .unwrap()
            .save_vault_note(&VaultNote {
                conversation_id: "a".into(),
                path: numbered.clone(),
                hash: fingerprint(old.as_bytes()),
                recreate: false,
            })
            .unwrap();
        assert_eq!(write(&s, &dir, "a"), NoteOutcome::Written);
        assert_eq!(dir.files(), [numbered.as_str()]);
        assert!(dir.text(&numbered).contains("\nday: \"[[2026-06-21]]\"\n"));
        s.lock()
            .unwrap()
            .put("settings", &json!({"daily_notes": false}))
            .unwrap();
        write(&s, &dir, "a");
        assert_eq!(dir.text(&numbered), old);
    }

    /// 쓰다 죽어 잘린 노트를 사용자의 수정으로 보지 않는다.
    #[test]
    fn a_note_cut_off_mid_write_is_restored() {
        for cut in [0, 1, 40, 200] {
            let (s, dir) = (store(&[conversation("a", "회의")]), Dir::new());
            // 처음 쓰다 끊겼다.
            dir.cut.store(cut, Ordering::Relaxed);
            assert!(try_write(&s, &dir, "a").is_err());
            assert_eq!(write(&s, &dir, "a"), NoteOutcome::Written);
            assert_eq!(dir.files(), [path("회의")]);
            // 덮어쓰다 끊긴 뒤 내용이 또 바뀐다.
            for summary in ["둘째 요약", "셋째 요약"] {
                let mut c = conversation("a", "회의");
                c.summary = summary.into();
                save(&s, &c);
                if summary == "둘째 요약" {
                    dir.cut.store(cut, Ordering::Relaxed);
                    assert!(try_write(&s, &dir, "a").is_err());
                }
            }
            assert_eq!(write(&s, &dir, "a"), NoteOutcome::Written);
            assert!(dir.text(&path("회의")).contains("셋째 요약"));
            // 새 자리에 쓰다 끊긴 뒤 규칙이 또 바뀐다.
            rules(&s, "B/{title}", "");
            dir.cut.store(cut, Ordering::Relaxed);
            assert!(try_write(&s, &dir, "a").is_err());
            rules(&s, "C/{title}", "");
            assert_eq!(write(&s, &dir, "a"), NoteOutcome::Written);
            assert_eq!(dir.files(), ["C/회의.md"]);
            assert_eq!(write(&s, &dir, "a"), NoteOutcome::Unchanged);
        }
    }

    #[test]
    fn a_cut_off_note_the_user_then_edited_is_a_conflict() {
        let (s, dir) = (store(&[conversation("a", "회의")]), Dir::new());
        dir.cut.store(40, Ordering::Relaxed);
        assert!(try_write(&s, &dir, "a").is_err());
        let edited = dir.text(&path("회의")) + "내 메모";
        dir.write(&path("회의"), edited.as_bytes()).unwrap();
        write(&s, &dir, "a");
        assert_eq!(dir.text(&path("회의")), edited);

        // 끝까지 쓴 노트를 비운 것은 사용자가 한 일이다.
        let (s, dir) = (store(&[conversation("a", "회의")]), Dir::new());
        write(&s, &dir, "a");
        dir.write(&path("회의"), b"").unwrap();
        assert_eq!(write(&s, &dir, "a"), NoteOutcome::ExternallyModified);
        assert_eq!(dir.text(&path("회의")), "");
    }

    #[test]
    fn a_cut_off_note_is_restored_even_if_its_conversation_is_gone() {
        let (s, dir) = (store(&[conversation("a", "회의")]), Dir::new());
        dir.cut.store(40, Ordering::Relaxed);
        assert!(try_write(&s, &dir, "a").is_err());
        s.lock().unwrap().delete_conversation("a").unwrap();
        write(&s, &dir, "a");
        assert!(dir.text(&path("회의")).ends_with("안녕하세요\n"));
    }

    #[test]
    fn legacy_libreomi_tag_note_is_adopted_without_warning_or_rewrite() {
        let c = conversation("leg", "Legacy");
        let (s, dir) = (store(std::slice::from_ref(&c)), Dir::new());
        let note_path = path("Legacy");
        // 실제 설정(daily_notes 포함)으로 생성된 노트를 구 LibreOmi 태그로 바꾼 뒤 DB 기록을 비워
        // org.libreomi.app.next → org.weft.app.next 이관 상황을 재현한다.
        assert_eq!(write(&s, &dir, "leg"), NoteOutcome::Written);
        let rendered = dir.text(&note_path);
        assert!(rendered.contains("\n  - weft\n"));
        let legacy = rendered.replace("\n  - weft\n", "\n  - libreomi\n");
        dir.write(&note_path, legacy.as_bytes()).unwrap();
        s.lock().unwrap().clear_vault_notes().unwrap();

        // 빈 vault_notes 상태에서 첫 동기화: 경고 없이 그대로 채택하고 파일을 다시 쓰지 않는다.
        assert_eq!(write(&s, &dir, "leg"), NoteOutcome::Unchanged);
        assert_eq!(dir.text(&note_path), legacy);
        assert!(s.lock().unwrap().vault_note("leg").unwrap().is_some());

        // 사용자가 실제로 내용을 고친 파일은 여전히 보호된다.
        let edited = format!("{legacy}\n사용자 메모\n");
        dir.write(&note_path, edited.as_bytes()).unwrap();
        assert_eq!(write(&s, &dir, "leg"), NoteOutcome::ExternallyModified);
        assert_eq!(dir.text(&note_path), edited);

        // 명시적 강제 덮어쓰기는 새 내용으로 갱신된다.
        assert_eq!(
            write_note_force(&s, &dir, "leg", &seoul(), NoteLanguage::Korean).unwrap(),
            NoteOutcome::Written
        );
        assert_eq!(dir.text(&note_path), rendered);
    }
}
