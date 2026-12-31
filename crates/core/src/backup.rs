//! 내보내기 JSON(형식 v1). Flutter 앱이 만든 파일과 서로 읽을 수 있다.
//! 대기 작업과 노트 기록은 이 설치의 상태일 뿐이라 넣지 않는다.

use rusqlite::{params, types::Value as Sql};
use serde_json::{Map, Value};

use crate::{
    model::{Segment, clean_topics, duration_ms, notification_id_for},
    store::{Store, StoreError, topics_json},
};

pub const FORMAT_VERSION: i64 = 1;
const TABLES: [&str; 4] = ["conversations", "memories", "tasks", "chat_messages"];
const MAX_REPORTED_ERRORS: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportMode {
    /// 파일의 행을 더한다. 같은 ID는 파일의 내용으로 바꾼다.
    Merge,
    /// 네 테이블을 비우고 파일의 내용만 남긴다.
    Replace,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub inserted: u32,
    pub updated: u32,
    pub skipped: u32,
    /// 건너뛴 이유. 처음 몇 건만 담는다.
    pub errors: Vec<String>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct BackupCounts {
    pub conversations: u32,
    pub memories: u32,
    pub tasks: u32,
    pub chat_messages: u32,
}

#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    #[error("this file is not a Weft export: {0}")]
    Format(String),
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl From<rusqlite::Error> for BackupError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Store(e.into())
    }
}

pub fn export(store: &Store, now: i64) -> Result<String, BackupError> {
    let mut document = Map::new();
    document.insert("format_version".into(), FORMAT_VERSION.into());
    document.insert("app_version".into(), env!("CARGO_PKG_VERSION").into());
    let exported_at = jiff::Timestamp::from_millisecond(now).unwrap_or_default();
    document.insert("exported_at".into(), exported_at.to_string().into());
    for (table, columns, order) in [
        (
            "conversations",
            "id, created_at, title, summary, transcript, source, stt_backend, llm_backend,
             topics, fragment, speaker_names",
            "created_at, id",
        ),
        (
            "memories",
            "id, content, category, created_at, source_conversation_id",
            "created_at, id",
        ),
        (
            "tasks",
            "id, title, description, due_date, created_at, source_conversation_id,
             is_completed, notification_id",
            "created_at, id",
        ),
        (
            "chat_messages",
            "id, conversation_id, text, is_user, created_at, seq",
            "seq",
        ),
    ] {
        let sql = format!("SELECT {columns} FROM {table} ORDER BY {order}");
        let mut statement = store.conn.prepare(&sql)?;
        let names: Vec<String> = statement.column_names().map(str::to_owned).collect();
        let rows = statement.query_map([], |r| {
            let mut row = Map::new();
            for (i, name) in names.iter().enumerate() {
                let value = match r.get::<_, Sql>(i)? {
                    Sql::Integer(n) => n.into(),
                    Sql::Text(t) if name == "topics" || name == "speaker_names" => {
                        serde_json::from_str(&t).unwrap_or_default()
                    }
                    Sql::Text(t) => Value::String(t),
                    // v1에 없던 열은 값이 있을 때만 쓴다.
                    _ if matches!(
                        &**name,
                        "source"
                            | "stt_backend"
                            | "llm_backend"
                            | "topics"
                            | "fragment"
                            | "speaker_names"
                    ) =>
                    {
                        continue;
                    }
                    _ => Value::Null,
                };
                row.insert(name.clone(), value);
            }
            Ok(Value::Object(row))
        })?;
        document.insert(table.into(), rows.collect::<Result<Vec<_>, _>>()?.into());
    }
    // 마커는 있을 때만 선택 최상위 배열로 내보낸다(기존 v1 호환).
    let mut marker_stmt = store.conn.prepare(
        "SELECT id, conversation_id, at_ms, kind, note, created_at
         FROM markers ORDER BY conversation_id, at_ms, id",
    )?;
    let markers: Vec<Value> = marker_stmt
        .query_map([], |r| {
            Ok(serde_json::json!({
                "id": r.get::<_, i64>(0)?,
                "conversation_id": r.get::<_, String>(1)?,
                "at_ms": r.get::<_, i64>(2)?,
                "kind": r.get::<_, String>(3)?,
                "note": r.get::<_, String>(4)?,
                "created_at": r.get::<_, i64>(5)?,
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    if !markers.is_empty() {
        document.insert("markers".into(), Value::Array(markers));
    }
    Ok(Value::Object(document).to_string())
}

/// 가져오기 전에 보여 줄 건수. 읽을 수 없는 문서면 여기서 걸러진다.
pub fn inspect(text: &str) -> Result<BackupCounts, BackupError> {
    let document = parse(text)?;
    let count = |table| {
        document
            .get(table)
            .and_then(Value::as_array)
            .map_or(0, Vec::len) as u32
    };
    Ok(BackupCounts {
        conversations: count("conversations"),
        memories: count("memories"),
        tasks: count("tasks"),
        chat_messages: count("chat_messages"),
    })
}

/// 전체가 한 트랜잭션이다. 행 하나가 잘못되면 그 행만 건너뛴다.
pub fn import(
    store: &mut Store,
    text: &str,
    mode: ImportMode,
) -> Result<ImportReport, BackupError> {
    let document = parse(text)?;
    let report = store.transaction(|store| {
        if mode == ImportMode::Replace {
            for table in TABLES {
                store.conn.execute(&format!("DELETE FROM {table}"), [])?;
            }
            store.conn.execute("DELETE FROM markers", [])?;
            // 지운 대화를 가리키는 대기 작업이 되살아난 ID를 건드리지 않게 한다. 아직
            // 전사하지 않은 녹음은 백업에 없고 여기에만 있으므로 계속 전사한다.
            store
                .conn
                .execute("DELETE FROM jobs WHERE kind <> 'transcribe'", [])?;
        }
        let mut report = ImportReport::default();
        // 파일의 순번은 지금 있는 채팅 뒤로 통째로 밀어 섞이지 않게 한다.
        let chat_base: i64 =
            store
                .conn
                .query_row("SELECT COALESCE(MAX(seq), 0) FROM chat_messages", [], |r| {
                    r.get(0)
                })?;
        let mut next_seq = chat_base + 1;
        for table in TABLES {
            let rows = document.get(table).and_then(Value::as_array);
            for (index, row) in rows.into_iter().flatten().enumerate() {
                let outcome = match row.as_object() {
                    None => Err("not an object".to_owned()),
                    Some(row) => {
                        let id = row.get("id").and_then(Value::as_str).unwrap_or_default();
                        let exists = store.conn.query_row(
                            &format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE id = ?1)"),
                            [id],
                            |r| r.get::<_, bool>(0),
                        )?;
                        match write_row(store, table, row, chat_base, &mut next_seq) {
                            Ok(()) => Ok(exists),
                            Err(RowError::Invalid(reason)) => Err(reason),
                            Err(RowError::Store(e)) => return Err(e),
                        }
                    }
                };
                match outcome {
                    Ok(true) => report.updated += 1,
                    Ok(false) => report.inserted += 1,
                    Err(reason) => {
                        report.skipped += 1;
                        if report.errors.len() < MAX_REPORTED_ERRORS {
                            report.errors.push(format!("{table}[{index}]: {reason}"));
                        }
                    }
                }
            }
        }
        // 선택 최상위 `markers` 배열 가져오기.
        if let Some(markers) = document.get("markers").and_then(Value::as_array) {
            for marker in markers {
                let (Some(conv_id), Some(at_ms), Some(note), Some(created_at)) = (
                    marker.get("conversation_id").and_then(Value::as_str),
                    marker.get("at_ms").and_then(Value::as_i64),
                    marker.get("note").and_then(Value::as_str),
                    marker.get("created_at").and_then(Value::as_i64),
                ) else {
                    continue;
                };
                let kind = marker
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("bookmark");
                let existing: bool = store.conn.query_row(
                    "SELECT EXISTS (SELECT 1 FROM markers
                     WHERE conversation_id = ?1 AND at_ms = ?2 AND kind = ?3 AND note = ?4)",
                    params![conv_id, at_ms, kind, note],
                    |r| r.get(0),
                )?;
                if !existing {
                    store.conn.execute(
                        "INSERT INTO markers (conversation_id, at_ms, kind, note, created_at)
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![conv_id, at_ms, kind, note, created_at],
                    )?;
                }
            }
        }
        Ok(report)
    })?;
    Ok(report)
}

fn parse(text: &str) -> Result<Map<String, Value>, BackupError> {
    let format = |message: String| BackupError::Format(message);
    let Ok(Value::Object(document)) = serde_json::from_str(text) else {
        return Err(format("not a JSON object".into()));
    };
    // 형식 번호가 생기기 전의 파일도 배열 모양은 v1과 같다.
    match document.get("format_version") {
        None | Some(Value::Null) => {}
        Some(v) if v.as_f64() == Some(FORMAT_VERSION as f64) => {}
        Some(v) => return Err(format(format!("unsupported format version {v}"))),
    }
    let mut found = false;
    for table in TABLES {
        match document.get(table) {
            None | Some(Value::Null) => {}
            Some(Value::Array(_)) => found = true,
            Some(_) => return Err(format(format!("\"{table}\" is not a list"))),
        }
    }
    if !found {
        return Err(format("no conversations, memories, tasks or chat".into()));
    }
    Ok(document)
}

enum RowError {
    Invalid(String),
    Store(StoreError),
}

impl From<rusqlite::Error> for RowError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Store(e.into())
    }
}

fn write_row(
    store: &Store,
    table: &str,
    row: &Map<String, Value>,
    chat_base: i64,
    next_seq: &mut i64,
) -> Result<(), RowError> {
    let text = |key: &str| row.get(key).and_then(Value::as_str);
    let int = |key: &str| {
        let value = row.get(key)?;
        value.as_i64().or_else(|| value.as_f64().map(|f| f as i64))
    };
    let flag = |key: &str| match row.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        _ => false,
    };
    let missing = |key: &str| RowError::Invalid(format!("missing \"{key}\""));

    let id = text("id")
        .filter(|id| !id.is_empty())
        .ok_or_else(|| missing("id"))?;
    let created_at = int("created_at").ok_or_else(|| missing("created_at"))?;
    match table {
        "conversations" => {
            let transcript = match (row.get("transcript"), row.get("segments")) {
                (Some(Value::String(t)), _) => t.clone(),
                (_, Some(segments @ Value::Array(_))) => segments.to_string(),
                _ => String::new(),
            };
            // 읽을 수 없는 전사문을 그대로 넣으면 그 대화를 열 때마다 실패한다.
            let segments: Vec<Segment> = if transcript.is_empty() {
                Vec::new()
            } else {
                serde_json::from_str(&transcript)
                    .map_err(|e| RowError::Invalid(format!("unreadable transcript: {e}")))?
            };
            let topics = row.get("topics").and_then(Value::as_array);
            let topics = clean_topics(topics.into_iter().flatten().filter_map(Value::as_str));
            let speaker_names_json: Option<String> = row
                .get("speaker_names")
                .and_then(Value::as_object)
                .filter(|m| !m.is_empty())
                .map(|m| Value::Object(m.clone()).to_string());
            store.conn.execute(
                "INSERT OR REPLACE INTO conversations (id, created_at, title, summary, transcript,
                     duration_ms, source, stt_backend, llm_backend, topics, fragment, speaker_names)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    id,
                    created_at,
                    text("title").unwrap_or_default(),
                    text("summary").unwrap_or_default(),
                    transcript,
                    duration_ms(&segments),
                    text("source"),
                    text("stt_backend"),
                    text("llm_backend"),
                    topics_json(&topics).map_err(RowError::Store)?,
                    int("fragment").filter(|n| matches!(n, 0 | 1)),
                    speaker_names_json,
                ],
            )?;
        }
        "memories" => {
            store.conn.execute(
                "INSERT OR REPLACE INTO memories
                     (id, content, category, created_at, source_conversation_id)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    id,
                    text("content").ok_or_else(|| missing("content"))?,
                    text("category").unwrap_or("fact"),
                    created_at,
                    text("source_conversation_id"),
                ],
            )?;
        }
        "tasks" => {
            store.conn.execute(
                "INSERT OR REPLACE INTO tasks (id, title, description, due_date, created_at,
                     source_conversation_id, is_completed, notification_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    id,
                    text("title").ok_or_else(|| missing("title"))?,
                    text("description"),
                    int("due_date"),
                    created_at,
                    text("source_conversation_id"),
                    flag("is_completed"),
                    int("notification_id").unwrap_or_else(|| notification_id_for(created_at)),
                ],
            )?;
        }
        _ => {
            let seq = match int("seq") {
                Some(seq) if seq > 0 => chat_base.saturating_add(seq),
                _ => *next_seq,
            };
            // 이미 있는 메시지는 원래 자리를 지킨다. 손으로 고친 파일의 겹친 순번은 뒤로 보낸다.
            let taken: bool = store.conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM chat_messages WHERE seq = ?1)",
                [seq],
                |r| r.get(0),
            )?;
            let seq = if taken { *next_seq } else { seq };
            store.conn.execute(
                "INSERT INTO chat_messages (seq, id, conversation_id, text, is_user, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (id) DO UPDATE SET conversation_id = ?3, text = ?4, is_user = ?5,
                     created_at = ?6",
                params![
                    seq,
                    id,
                    text("conversation_id"),
                    text("text").unwrap_or_default(),
                    flag("is_user"),
                    created_at,
                ],
            )?;
            *next_seq = (*next_seq).max(seq.saturating_add(1));
        }
    }
    Ok(())
}

/// 예: `weft-export-20260908-1432.json` (기기 시간대).
pub fn file_name(now: i64) -> String {
    let at = jiff::Timestamp::from_millisecond(now)
        .unwrap_or_default()
        .to_zoned_datetime(jiff::tz::TimeZone::system());
    format!("weft-export-{}.json", at.strftime("%Y%m%d-%H%M"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn document(mut rows: Value) -> String {
        rows["format_version"] = 1.into();
        rows.to_string()
    }

    fn store() -> Store {
        Store::open_in_memory().unwrap()
    }

    fn tables(text: &str) -> Value {
        let mut value: Value = serde_json::from_str(text).unwrap();
        for key in ["exported_at", "app_version"] {
            value.as_object_mut().unwrap().remove(key);
        }
        value
    }

    /// Flutter 앱(579725c)의 `exportAll`이 만든 파일을 가져왔다가 다시 내보낸다.
    #[test]
    fn flutter_export_survives_a_round_trip() {
        let original = include_str!("../tests/golden/flutter_export_v1.json");
        for mode in [ImportMode::Merge, ImportMode::Replace] {
            let mut s = store();
            let report = import(&mut s, original, mode).unwrap();
            assert_eq!((report.skipped, report.updated), (0, 0), "{report:?}");
            assert_eq!(tables(&export(&s, 0).unwrap()), tables(original));
        }
    }

    #[test]
    fn exports_the_new_columns_only_when_known() {
        let mut s = store();
        let text = document(json!({"conversations": [
            {"id": "a", "created_at": 1, "source": "omi", "stt_backend": "server"},
            {"id": "b", "created_at": 2},
        ]}));
        import(&mut s, &text, ImportMode::Merge).unwrap();
        let out = tables(&export(&s, 0).unwrap());
        assert_eq!(out["conversations"][0]["source"], "omi");
        assert_eq!(out["conversations"][0]["stt_backend"], "server");
        assert!(out["conversations"][1].get("source").is_none());
    }

    #[test]
    fn topics_are_optional_and_bad_ones_do_not_drop_the_row() {
        let mut s = store();
        let text = document(json!({"conversations": [
            {"id": "a", "created_at": 1, "topics": ["여행", 3, " "]},
            {"id": "b", "created_at": 2, "topics": "여행"},
            {"id": "c", "created_at": 3},
        ]}));
        let report = import(&mut s, &text, ImportMode::Merge).unwrap();
        assert_eq!((report.inserted, report.skipped), (3, 0));
        let out = tables(&export(&s, 0).unwrap());
        assert_eq!(out["conversations"][0]["topics"], json!(["여행"]));
        for row in [1, 2] {
            assert!(out["conversations"][row].get("topics").is_none());
        }
        let mut again = store();
        import(&mut again, &export(&s, 0).unwrap(), ImportMode::Merge).unwrap();
        assert_eq!(again.conversation("a").unwrap().unwrap().topics, ["여행"]);
    }

    #[test]
    fn fragments_and_undone_ones_survive_a_round_trip() {
        let mut s = store();
        let text = document(json!({"conversations": [
            {"id": "a", "created_at": 1, "fragment": 1},
            {"id": "b", "created_at": 2, "fragment": 0},
            {"id": "c", "created_at": 3, "fragment": "yes"},
            {"id": "d", "created_at": 4},
        ]}));
        import(&mut s, &text, ImportMode::Merge).unwrap();
        assert!(s.conversation("a").unwrap().unwrap().fragment);
        let out = tables(&export(&s, 0).unwrap());
        let row = |n: usize| out["conversations"][n].get("fragment").cloned();
        let one_and_zero = (Some(json!(1)), Some(json!(0)));
        assert_eq!((row(0), row(1)), one_and_zero);
        assert_eq!((row(2), row(3)), (None, None));
    }

    #[test]
    fn merge_adds_and_overwrites_while_replace_empties_first() {
        let mut s = store();
        let first = document(json!({"memories": [
            {"id": "a", "content": "1", "created_at": 1},
            {"id": "b", "content": "2", "created_at": 1},
        ]}));
        import(&mut s, &first, ImportMode::Merge).unwrap();
        let second = document(json!({"memories": [
            {"id": "b", "content": "새 값", "created_at": 1},
            {"id": "c", "content": "3", "created_at": 1},
        ]}));
        let report = import(&mut s, &second, ImportMode::Merge).unwrap();
        assert_eq!((report.inserted, report.updated), (1, 1));
        assert_eq!(s.memories().unwrap().len(), 3);
        assert!(s.has_similar_memory("새 값").unwrap());

        s.put_job("summarize", "a", "", 1).unwrap();
        s.put_job("transcribe", "r", "", 1).unwrap();
        import(&mut s, &second, ImportMode::Replace).unwrap();
        assert_eq!(s.memories().unwrap().len(), 2);
        let jobs = s.jobs().unwrap();
        assert_eq!((jobs.len(), jobs[0].target.as_str()), (1, "r"));
    }

    #[test]
    fn bad_rows_are_skipped_with_a_reason() {
        let mut s = store();
        let text = document(json!({
            "conversations": [
                7,
                {"created_at": 1},
                {"id": "", "created_at": 1},
                {"id": "no-time"},
                {"id": "bad", "created_at": 1, "transcript": "{"},
                {"id": "ok", "created_at": 1.0, "segments": [{"text": "hi"}]},
            ],
            "memories": [{"id": "m", "created_at": 1}],
            "tasks": [{"id": "t", "title": "할 일", "created_at": 5, "is_completed": true}],
        }));
        let report = import(&mut s, &text, ImportMode::Merge).unwrap();
        assert_eq!((report.inserted, report.skipped), (2, 6));
        assert_eq!(report.errors[0], "conversations[0]: not an object");
        assert_eq!(report.errors[5], "memories[0]: missing \"content\"");
        let kept = s.conversation("ok").unwrap().unwrap();
        assert_eq!(kept.segments[0].text, "hi");
        let task = s.task("t").unwrap().unwrap();
        assert_eq!((task.is_completed, task.notification_id), (true, 5));

        let many = document(json!({"tasks": vec![json!(1); 30]}));
        let report = import(&mut s, &many, ImportMode::Merge).unwrap();
        assert_eq!((report.skipped, report.errors.len()), (30, 10));
    }

    #[test]
    fn unreadable_documents_change_nothing() {
        let mut s = store();
        let good = document(json!({"memories": [{"id": "a", "content": "1", "created_at": 1}]}));
        import(&mut s, &good, ImportMode::Merge).unwrap();
        for text in [
            "",
            "[]",
            "{}",
            r#"{"format_version": 2, "memories": []}"#,
            r#"{"format_version": "1", "memories": []}"#,
            r#"{"memories": {}}"#,
        ] {
            let result = import(&mut s, text, ImportMode::Replace);
            assert!(matches!(result, Err(BackupError::Format(_))), "{text}");
            assert!(inspect(text).is_err(), "{text}");
        }
        assert_eq!(s.memories().unwrap().len(), 1);
        assert_eq!(inspect(&good).unwrap().memories, 1);
        // 형식 번호가 없던 시절의 파일.
        assert!(inspect(r#"{"tasks": []}"#).is_ok());
    }

    #[test]
    fn chat_order_survives_merge_replays_and_missing_seq() {
        let mut s = store();
        let message = |id: &str, seq: Option<i64>| json!({"id": id, "text": id, "is_user": 1, "created_at": 1, "seq": seq});
        let order = |s: &Store| {
            let all = s.chat(100).unwrap();
            all.into_iter().map(|m| m.id).collect::<Vec<_>>()
        };
        let file =
            document(json!({"chat_messages": [message("a", Some(3)), message("b", Some(7))]}));
        import(&mut s, &file, ImportMode::Merge).unwrap();
        s.save_chat(&crate::model::ChatMessage {
            id: "c".into(),
            conversation_id: None,
            text: "c".into(),
            is_user: false,
            created_at: 0,
        })
        .unwrap();
        // 같은 백업을 다시 가져와도 자리가 바뀌지 않는다.
        import(&mut s, &file, ImportMode::Merge).unwrap();
        assert_eq!(order(&s), ["a", "b", "c"]);
        // 다른 설치의 백업은 뒤에 붙고, 순번이 없거나 겹치면 배열 순서를 따른다.
        let other = document(json!({"chat_messages": [
            message("x", None), message("y", Some(1)), message("z", None),
        ]}));
        import(&mut s, &other, ImportMode::Merge).unwrap();
        assert_eq!(order(&s), ["a", "b", "c", "x", "y", "z"]);
    }

    #[test]
    fn file_names_sort_by_time() {
        let name = file_name(1_788_848_000_000);
        assert!(name.starts_with("weft-export-2026"), "{name}");
        assert_eq!(name.len(), "weft-export-20260908-1432.json".len());
    }

    #[test]
    fn markers_and_speaker_names_round_trip_while_voice_profiles_stay_excluded() {
        let src = Store::open_in_memory().unwrap();
        src.conn
            .execute(
                "INSERT INTO conversations (id, created_at, title, summary, transcript, duration_ms, speaker_names)
                 VALUES ('c1', 1000, '회의', '요약', '[]', 0, '{\"0\":\"나\",\"1\":\"김PM\"}')",
                [],
            )
            .unwrap();
        src.add_marker("c1", 1500, crate::model::MarkerKind::Decision, "확정", 1500)
            .unwrap();
        src.save_speaker_profile(&crate::diarization::SpeakerProfile {
            id: "secret-vp".into(),
            name: "비공개".into(),
            embedding: vec![0.42, 0.84],
            sample_count: 1,
            updated_at: 1000,
        })
        .unwrap();

        let json = export(&src, 2000).unwrap();
        assert!(json.contains("speaker_names"));
        assert!(json.contains("\"markers\""));
        assert!(!json.contains("speaker_profiles"));
        assert!(!json.contains("secret-vp"));

        let mut dst = Store::open_in_memory().unwrap();
        import(&mut dst, &json, ImportMode::Replace).unwrap();
        let conv = dst.conversation("c1").unwrap().unwrap();
        assert_eq!(conv.speaker_names.get(&1).map(String::as_str), Some("김PM"));
        let markers = dst.markers_for("c1").unwrap();
        assert_eq!(markers.len(), 1);
        assert_eq!(markers[0].note, "확정");
        assert!(dst.speaker_profiles().unwrap().is_empty());
    }
}
