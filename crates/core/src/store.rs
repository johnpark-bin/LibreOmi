//! SQLite 저장소. 스키마와 쿼리는 모두 여기에 있다. 스펙: docs/specs/storage.md.

use std::path::Path;

use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, params};
use serde::{Serialize, de::DeserializeOwned};

use crate::model::*;

/// 앱 전용 폴더 안의 이름.
pub const FILE_NAME: &str = "weft.db";
/// 리브랜딩 이전 DB 파일 이름. `weft.db`가 없으면 자동 이행한다.
pub const LEGACY_FILE_NAME: &str = "libreomi.db";

/// 순서대로 적용한다. 이미 배포한 항목은 고치지 않고 뒤에 덧붙인다.
const MIGRATIONS: &[&str] = &[
    "
CREATE TABLE conversations (
    id TEXT PRIMARY KEY NOT NULL,
    created_at INTEGER NOT NULL,
    title TEXT NOT NULL,
    summary TEXT NOT NULL,
    transcript TEXT NOT NULL,
    duration_ms INTEGER NOT NULL,
    source TEXT,
    stt_backend TEXT,
    llm_backend TEXT
);
CREATE INDEX conversations_by_time ON conversations (created_at DESC, id DESC);
CREATE TABLE memories (
    id TEXT PRIMARY KEY NOT NULL,
    content TEXT NOT NULL,
    category TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    source_conversation_id TEXT
);
CREATE INDEX memories_by_time ON memories (created_at DESC, id DESC);
CREATE INDEX memories_by_conversation ON memories (source_conversation_id);
CREATE TABLE tasks (
    id TEXT PRIMARY KEY NOT NULL,
    title TEXT NOT NULL,
    description TEXT,
    due_date INTEGER,
    created_at INTEGER NOT NULL,
    source_conversation_id TEXT,
    is_completed INTEGER NOT NULL,
    notification_id INTEGER NOT NULL
);
CREATE INDEX tasks_by_order ON tasks (is_completed, due_date, created_at DESC);
CREATE INDEX tasks_by_conversation ON tasks (source_conversation_id);
CREATE TABLE chat_messages (
    seq INTEGER PRIMARY KEY NOT NULL,
    id TEXT NOT NULL UNIQUE,
    conversation_id TEXT,
    text TEXT NOT NULL,
    is_user INTEGER NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE TABLE live_segments (
    seq INTEGER PRIMARY KEY NOT NULL,
    conversation_id TEXT NOT NULL,
    segment TEXT NOT NULL
);
CREATE INDEX live_segments_by_conversation ON live_segments (conversation_id, seq);
CREATE TABLE recordings (
    id TEXT PRIMARY KEY NOT NULL,
    conversation_id TEXT NOT NULL,
    path TEXT NOT NULL UNIQUE,
    codec TEXT NOT NULL,
    source TEXT NOT NULL,
    started_at INTEGER NOT NULL
);
CREATE TABLE jobs (
    id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL,
    target TEXT NOT NULL,
    payload TEXT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    next_attempt_at INTEGER NOT NULL,
    held INTEGER NOT NULL DEFAULT 0,
    last_error TEXT,
    created_at INTEGER NOT NULL,
    UNIQUE (kind, target)
);
CREATE INDEX jobs_due ON jobs (kind, held, next_attempt_at, created_at);
CREATE TABLE vault_notes (
    conversation_id TEXT PRIMARY KEY NOT NULL,
    path TEXT NOT NULL UNIQUE,
    hash TEXT NOT NULL,
    recreate INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE kv (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL);
",
    "
ALTER TABLE conversations ADD COLUMN edited INTEGER NOT NULL DEFAULT 0;
",
    // `topics`는 JSON 문자열 배열이고 없으면 NULL이다. `vault_writes`는 노트마다 마지막으로 시작한
    // 쓰기다. 쓰고 나서 `vault_notes`에 남기기 전에 멈춘 것을 여기서 알아본다. `body`는 쓰는 동안만 있다.
    "
ALTER TABLE conversations ADD COLUMN topics TEXT;
CREATE TABLE vault_writes (
    target TEXT PRIMARY KEY NOT NULL,
    path TEXT NOT NULL,
    hash TEXT NOT NULL,
    base TEXT NOT NULL,
    body BLOB
);
",
    // 1이면 토막, 0이면 사용자가 토막이 아니라고 했다. NULL이면 판정이 없거나 토막이 아니다.
    "
ALTER TABLE conversations ADD COLUMN fragment INTEGER;
",
    // DT-31/DT-51: 대화별 화자 표시명 JSON 맵과 실시간 북마크·한 줄 메모 테이블.
    "
ALTER TABLE conversations ADD COLUMN speaker_names TEXT;
CREATE TABLE markers (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    conversation_id TEXT NOT NULL,
    at_ms INTEGER NOT NULL,
    kind TEXT NOT NULL,
    note TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX markers_by_conversation ON markers (conversation_id, at_ms, id);
",
    // DT-52: 2차 로컬 화자 음성 프로필(임베딩 벡터만 보관, JSON 백업·외부 전송 제외).
    "
CREATE TABLE speaker_profiles (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    embedding_blob BLOB NOT NULL,
    sample_count INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
",
];

const CONVERSATIONS_IN_RANGE: &str = "
SELECT id, created_at, title, summary, duration_ms, source, fragment IS 1,
    CASE WHEN trim(summary) = '' THEN substr(coalesce((
        SELECT trim(value ->> 'text')
        FROM json_each(iif(transcript = '', '[]', transcript))
        WHERE trim(coalesce(value ->> 'text', '')) != ''
        LIMIT 1
    ), ''), 1, 200) ELSE '' END
FROM conversations
WHERE created_at >= ?1 AND created_at < ?2
ORDER BY created_at DESC, id DESC";

const MARKERS_FOR: &str = "
SELECT id, conversation_id, at_ms, kind, note, created_at
FROM markers
WHERE conversation_id = ?1
ORDER BY at_ms ASC, id ASC";

/// 자정을 넘기는 대화 탐색 시 앞쪽 여유 범위(24시간).
const MAX_CONVERSATION_SPAN_MS: i64 = 24 * 60 * 60_000;

/// 원문 JSON에서 먼저 찾아 대부분의 행을 거르고, 걸린 행만 풀어 `text`에 있는지 확인한다. 키 이름과 같은
/// 검색어(`text` 등)는 걸러지지 않아 느리지만 결과는 같다.
// ponytail: 기간 안의 대화를 모두 훑는다. 측정값과 색인을 넣을 기준은 docs/specs/mcp.md에 있다.
const FIND_CONVERSATIONS: &str = "
SELECT id, created_at, title, summary, duration_ms, source, fragment IS 1,
    CASE WHEN trim(summary) = '' THEN substr(coalesce((
        SELECT trim(value ->> 'text')
        FROM json_each(iif(transcript = '', '[]', transcript))
        WHERE trim(coalesce(value ->> 'text', '')) != ''
        LIMIT 1
    ), ''), 1, 200) ELSE '' END,
    topics
FROM conversations
WHERE created_at >= ?1 AND (created_at, id) < (?2, ?3)
    AND (?6 IS NULL OR EXISTS (SELECT 1 FROM json_each(topics) AS topic
                               WHERE replace(replace(lower(topic.value), ' ', ''), '-', '') = ?6))
    AND NOT EXISTS (
        SELECT 1 FROM json_each(?4) AS term
        WHERE NOT (instr(lower(title), term.value) OR instr(lower(summary), term.value)
            OR (instr(lower(transcript), trim(json_quote(term.value), '\"'))
                AND EXISTS (SELECT 1 FROM json_each(iif(transcript = '', '[]', transcript)) AS s
                            WHERE instr(lower(s.value ->> 'text'), term.value)))))
ORDER BY created_at DESC, id DESC LIMIT ?5";

const FIND_MEMORIES: &str = "
SELECT id, content, category, created_at, source_conversation_id FROM memories
WHERE (created_at, id) < (?1, ?2)
    AND NOT EXISTS (SELECT 1 FROM json_each(?3) AS term
                    WHERE NOT instr(lower(content), term.value))
ORDER BY created_at DESC, id DESC LIMIT ?4";

const FIND_TASKS: &str = "
SELECT id, title, description, due_date, created_at, source_conversation_id, is_completed,
    notification_id FROM tasks
WHERE (?1 IS NULL OR is_completed = ?1) AND (?2 IS NULL OR due_date >= ?2)
    AND (?3 IS NULL OR due_date < ?3)
ORDER BY is_completed, due_date, created_at DESC, rowid LIMIT ?4 OFFSET ?5";

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("stored JSON is invalid: {0}")]
    Json(#[from] serde_json::Error),
    /// 더 새로운 앱이 만든 데이터다. 열면 망가뜨릴 수 있다.
    #[error("database schema {0} is newer than this app supports")]
    TooNew(u32),
    /// 읽기 전용으로는 옮길 수 없다. 엔진이 먼저 열어 옮긴다.
    #[error("database schema {0} has not been migrated yet")]
    NotMigrated(u32),
}

impl StoreError {
    pub(crate) fn is_interrupted(&self) -> bool {
        matches!(self, Self::Sqlite(e)
            if e.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted))
    }
}

pub type Result<T> = std::result::Result<T, StoreError>;

/// 재시도하는 작업. `(kind, target)`마다 하나만 있다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub id: String,
    pub kind: String,
    pub target: String,
    pub payload: String,
    pub attempts: u32,
    pub next_attempt_at: i64,
    /// 자동 재시도를 멈추고 사용자를 기다린다.
    pub held: bool,
    pub last_error: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultNote {
    pub conversation_id: String,
    pub path: String,
    pub hash: String,
    /// 사용자가 지웠어도 다음에 쓸 때 다시 만든다.
    pub recreate: bool,
}

/// 노트마다 마지막으로 시작한 쓰기. `base`는 그때의 규칙과 제목이 정한 경로다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultWrite {
    pub path: String,
    pub hash: String,
    pub base: String,
    /// 파일에 쓰려던 전체. 다 쓰고 기록하면 지운다. 남아 있으면 쓰다가 멈췄다.
    pub body: Option<Vec<u8>>,
}

/// 아직 전사하지 않은 오디오 파일. 전사가 끝나면 `conversation_id`의 대화에 합친다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recording {
    pub id: String,
    pub conversation_id: String,
    pub path: String,
    pub codec: String,
    pub source: Source,
    pub started_at: i64,
}

pub struct Store {
    pub(crate) conn: Connection,
}

/// 대상이 `weft.db`이고 아직 없으며 같은 폴더에 구 `libreomi.db`가 있으면
/// 사이드카(`-wal`, `-shm`)와 함께 안전하게 이름을 옮긴다. 실패 시 이미 옮긴 파일을 되돌린다.
fn migrate_legacy_db_file(target: &Path) -> Result<()> {
    if target.exists() || target.file_name().and_then(|n| n.to_str()) != Some(FILE_NAME) {
        return Ok(());
    }
    let Some(dir) = target.parent() else {
        return Ok(());
    };
    let legacy = dir.join(LEGACY_FILE_NAME);
    if !legacy.exists() {
        return Ok(());
    }
    let pairs = [
        (legacy.clone(), target.to_path_buf()),
        (
            dir.join(format!("{LEGACY_FILE_NAME}-wal")),
            dir.join(format!("{FILE_NAME}-wal")),
        ),
        (
            dir.join(format!("{LEGACY_FILE_NAME}-shm")),
            dir.join(format!("{FILE_NAME}-shm")),
        ),
    ];
    let mut moved = Vec::new();
    for (src, dst) in pairs {
        if src.exists() && !dst.exists() {
            if let Err(err) = std::fs::rename(&src, &dst) {
                for (orig, cur) in moved.into_iter().rev() {
                    let _ = std::fs::rename(cur, orig);
                }
                return Err(StoreError::from(rusqlite::Error::ToSqlConversionFailure(
                    Box::new(err),
                )));
            }
            moved.push((src, dst));
        }
    }
    Ok(())
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        migrate_legacy_db_file(path)?;
        Self::init(Connection::open(path)?)
    }

    /// 엔진이 이미 연 파일을 읽기만 하는 두 번째 연결. 느린 검색이 녹음의 쓰기를 막지 않는다.
    pub fn open_read_only(path: &Path) -> Result<Self> {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(path, flags)?;
        let version: u32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version as usize > MIGRATIONS.len() {
            return Err(StoreError::TooNew(version));
        }
        if (version as usize) < MIGRATIONS.len() {
            return Err(StoreError::NotMigrated(version));
        }
        Ok(Self { conn })
    }

    /// 쿼리를 하는 동안 자주 `stop`을 불러, 참이면 [`StoreError::is_interrupted`]인 오류로 그만둔다.
    pub(crate) fn interrupt_when(
        &mut self,
        stop: impl FnMut() -> bool + Send + 'static,
    ) -> Result<()> {
        // 명령 1,000개는 1밀리초 안팎이다.
        Ok(self.conn.progress_handler(1_000, Some(stop))?)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        let version: u32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version as usize > MIGRATIONS.len() {
            return Err(StoreError::TooNew(version));
        }
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version as usize) {
            let tx = conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", i as u32 + 1)?;
            tx.commit()?;
        }
        Ok(Self { conn })
    }

    /// 여러 쓰기를 한 트랜잭션으로 묶는다. `f`가 실패하면 모두 되돌린다.
    pub fn transaction<T>(&mut self, f: impl FnOnce(&Self) -> Result<T>) -> Result<T> {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let result = f(self).and_then(|value| {
            self.conn.execute_batch("COMMIT")?;
            Ok(value)
        });
        if result.is_err() {
            // 원래 오류를 돌려주는 것이 먼저다.
            let _ = self.conn.execute_batch("ROLLBACK");
        }
        result
    }

    // --- 대화 -----------------------------------------------------------------

    pub fn save_conversation(&self, c: &Conversation) -> Result<()> {
        self.conn
            .prepare_cached(
                "INSERT INTO conversations (id, created_at, title, summary, transcript,
                     duration_ms, source, stt_backend, llm_backend, topics, speaker_names)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT (id) DO UPDATE SET created_at = ?2, title = ?3, summary = ?4,
                     transcript = ?5, duration_ms = ?6, source = ?7, stt_backend = ?8,
                     llm_backend = ?9, topics = ?10, speaker_names = ?11",
            )?
            .execute(params![
                c.id,
                c.created_at,
                c.title,
                c.summary,
                serde_json::to_string(&c.segments)?,
                duration_ms(&c.segments),
                c.source.map(Source::as_str),
                c.stt_backend.map(Backend::as_str),
                c.llm_backend.map(Backend::as_str),
                topics_json(&c.topics)?,
                speaker_names_json(&c.speaker_names)?,
            ])?;
        Ok(())
    }

    // --- 북마크·메모 마커 (DT-31) ---------------------------------------------

    pub fn add_marker(
        &self,
        conversation_id: &str,
        at_ms: i64,
        kind: MarkerKind,
        note: &str,
        created_at: i64,
    ) -> Result<Marker> {
        let note = note.trim().to_owned();
        self.conn
            .prepare_cached(
                "INSERT INTO markers (conversation_id, at_ms, kind, note, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?
            .execute(params![
                conversation_id,
                at_ms,
                kind.as_str(),
                note,
                created_at
            ])?;
        Ok(Marker {
            id: self.conn.last_insert_rowid(),
            conversation_id: conversation_id.to_owned(),
            at_ms,
            kind,
            note,
            created_at,
        })
    }

    pub fn markers_for(&self, conversation_id: &str) -> Result<Vec<Marker>> {
        self.rows(MARKERS_FOR, [conversation_id], |r| {
            let kind_str: String = r.get(3)?;
            Ok(Marker {
                id: r.get(0)?,
                conversation_id: r.get(1)?,
                at_ms: r.get(2)?,
                kind: MarkerKind::parse(&kind_str),
                note: r.get(4)?,
                created_at: r.get(5)?,
            })
        })
    }

    pub fn update_marker(&self, id: i64, kind: MarkerKind, note: &str) -> Result<bool> {
        let changed = self
            .conn
            .prepare_cached("UPDATE markers SET kind = ?2, note = ?3 WHERE id = ?1")?
            .execute(params![id, kind.as_str(), note.trim()])?;
        Ok(changed > 0)
    }

    pub fn delete_marker(&self, id: i64) -> Result<bool> {
        let changed = self
            .conn
            .prepare_cached("DELETE FROM markers WHERE id = ?1")?
            .execute([id])?;
        Ok(changed > 0)
    }

    // --- 전사 편집·원문 복원 (DT-31) 및 화자 이름·병합 (DT-51) -----------------

    /// 전사 조각 텍스트를 직접 편집하거나 마스킹한다. 최초 원문(`raw_text`)은 덮어쓰지 않고 보존한다.
    pub fn edit_segment_text(
        &self,
        conversation_id: &str,
        index: usize,
        new_text: &str,
    ) -> Result<bool> {
        let Some(mut conv) = self.conversation(conversation_id)? else {
            return Ok(false);
        };
        let Some(seg) = conv.segments.get_mut(index) else {
            return Ok(false);
        };
        if seg.raw_text.is_none() {
            seg.raw_text = Some(seg.text.clone());
        }
        seg.text = new_text.to_owned();
        seg.user_edited = true;
        self.save_conversation(&conv)?;
        Ok(true)
    }

    /// `raw_text`가 있는 전사 조각을 최초 원문으로 되돌린다.
    pub fn restore_segment_raw_text(&self, conversation_id: &str, index: usize) -> Result<bool> {
        let Some(mut conv) = self.conversation(conversation_id)? else {
            return Ok(false);
        };
        let Some(seg) = conv.segments.get_mut(index) else {
            return Ok(false);
        };
        let Some(raw) = seg.raw_text.take() else {
            return Ok(false);
        };
        seg.text = raw;
        seg.user_edited = false;
        self.save_conversation(&conv)?;
        Ok(true)
    }

    /// 대화 내 화자 표시명을 변경한다. 비어 있으면 기본 표기로 되돌린다.
    pub fn rename_speaker(
        &self,
        conversation_id: &str,
        speaker_id: i64,
        raw_name: &str,
    ) -> Result<bool> {
        let Some(mut conv) = self.conversation(conversation_id)? else {
            return Ok(false);
        };
        let name = crate::diarization::normalize_speaker_name(raw_name);
        if name.is_empty() {
            conv.speaker_names.remove(&speaker_id);
        } else {
            conv.speaker_names.insert(speaker_id, name);
        }
        self.save_conversation(&conv)?;
        Ok(true)
    }

    /// 같은 대화 안에서 `from_id` 화자를 `into_id` 화자로 병합한다.
    pub fn merge_speakers(
        &self,
        conversation_id: &str,
        from_id: i64,
        into_id: i64,
    ) -> Result<usize> {
        if from_id == into_id {
            return Ok(0);
        }
        let Some(mut conv) = self.conversation(conversation_id)? else {
            return Ok(0);
        };
        let mut changed = 0usize;
        for seg in &mut conv.segments {
            if seg.speaker_id == from_id {
                seg.speaker_id = into_id;
                changed += 1;
            }
        }
        if let Some(old_name) = conv.speaker_names.remove(&from_id) {
            conv.speaker_names.entry(into_id).or_insert(old_name);
        }
        self.save_conversation(&conv)?;
        Ok(changed)
    }

    // --- 대화 분할·병합 (DT-34) -----------------------------------------------

    /// `at_ms` 기준으로 한 대화를 두 대화로 나눈다(한 트랜잭션). 새 대화 ID를 돌려준다.
    pub fn split_conversation(&self, id: &str, at_ms: i64, second_id: &str) -> Result<bool> {
        let Some(orig) = self.conversation(id)? else {
            return Ok(false);
        };
        let (mut first_segs, mut second_segs) = (Vec::new(), Vec::new());
        for seg in &orig.segments {
            let seg_at = seg
                .start_at
                .unwrap_or_else(|| orig.created_at + (seg.start * 1_000.0).round() as i64);
            if seg_at < at_ms {
                first_segs.push(seg.clone());
            } else {
                second_segs.push(seg.clone());
            }
        }
        if first_segs.is_empty() || second_segs.is_empty() {
            return Ok(false);
        }
        let second_created = second_segs
            .first()
            .and_then(|s| s.start_at)
            .unwrap_or(at_ms);
        let first = Conversation {
            segments: first_segs,
            ..orig.clone()
        };
        let second = Conversation {
            id: second_id.to_owned(),
            created_at: second_created,
            segments: second_segs,
            ..orig
        };
        self.save_conversation(&first)?;
        self.save_conversation(&second)?;
        self.conn.execute(
            "UPDATE markers SET conversation_id = ?2 WHERE conversation_id = ?1 AND at_ms >= ?3",
            params![id, second_id, at_ms],
        )?;
        Ok(true)
    }

    /// 두 대화를 첫 번째 대화 ID로 합친다(전사 조각·마커·화자 이름 병합).
    pub fn merge_conversations(&self, first_id: &str, second_id: &str) -> Result<bool> {
        if first_id == second_id {
            return Ok(false);
        }
        let (Some(mut first), Some(second)) =
            (self.conversation(first_id)?, self.conversation(second_id)?)
        else {
            return Ok(false);
        };
        first.created_at = first.created_at.min(second.created_at);
        first.segments.extend(second.segments);
        first
            .segments
            .sort_by_key(|s| s.start_at.unwrap_or(i64::MAX));
        for (k, v) in second.speaker_names {
            first.speaker_names.entry(k).or_insert(v);
        }
        self.save_conversation(&first)?;
        self.conn.execute(
            "UPDATE markers SET conversation_id = ?1 WHERE conversation_id = ?2",
            params![first_id, second_id],
        )?;
        self.delete_conversation(second_id)?;
        Ok(true)
    }

    // --- 2차 로컬 화자 음성 프로필 (DT-52, DA-15) ------------------------------

    pub fn save_speaker_profile(&self, profile: &crate::diarization::SpeakerProfile) -> Result<()> {
        let blob = crate::diarization::encode_embedding(&profile.embedding);
        self.conn
            .prepare_cached(
                "INSERT INTO speaker_profiles (id, name, embedding_blob, sample_count, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (id) DO UPDATE SET name = ?2, embedding_blob = ?3,
                     sample_count = ?4, updated_at = ?5",
            )?
            .execute(params![
                profile.id,
                profile.name.trim(),
                blob,
                profile.sample_count,
                profile.updated_at,
            ])?;
        Ok(())
    }

    pub fn speaker_profiles(&self) -> Result<Vec<crate::diarization::SpeakerProfile>> {
        self.rows(
            "SELECT id, name, embedding_blob, sample_count, updated_at
             FROM speaker_profiles ORDER BY name ASC, id ASC",
            [],
            |r| {
                let blob: Vec<u8> = r.get(2)?;
                Ok(crate::diarization::SpeakerProfile {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    embedding: crate::diarization::decode_embedding(&blob),
                    sample_count: r.get(3)?,
                    updated_at: r.get(4)?,
                })
            },
        )
    }

    pub fn delete_speaker_profile(&self, id: &str) -> Result<bool> {
        let changed = self
            .conn
            .prepare_cached("DELETE FROM speaker_profiles WHERE id = ?1")?
            .execute([id])?;
        Ok(changed > 0)
    }

    pub fn delete_all_speaker_profiles(&self) -> Result<usize> {
        Ok(self.conn.execute("DELETE FROM speaker_profiles", [])?)
    }

    // --- 캘린더 날짜 범위·일별 통계 조회 (DT-41) -------------------------------

    /// `[from_ms, until_ms)` 구간과 겹치는 대화를 인덱스(`conversations_by_time`)로 조회한다.
    pub fn conversations_in_range(
        &self,
        from_ms: i64,
        until_ms: i64,
    ) -> Result<Vec<ConversationSummary>> {
        if until_ms <= from_ms {
            return Ok(Vec::new());
        }
        let lower = from_ms.saturating_sub(MAX_CONVERSATION_SPAN_MS);
        let mut candidates = self.rows(
            CONVERSATIONS_IN_RANGE,
            params![lower, until_ms],
            summary_row,
        )?;
        candidates.retain(|c| {
            let end = c.created_at.saturating_add(c.duration_ms.max(0));
            if end == c.created_at {
                c.created_at >= from_ms && c.created_at < until_ms
            } else {
                c.created_at < until_ms && end > from_ms
            }
        });
        candidates.sort_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(candidates)
    }

    /// 현지 시간대 오프셋(`tz_offset_minutes`) 기준 일별 대화 건수·총 길이 집계.
    pub fn daily_conversation_stats(
        &self,
        from_ms: i64,
        until_ms: i64,
        tz_offset_minutes: i32,
    ) -> Result<Vec<DayBucket>> {
        let items = self.conversations_in_range(from_ms, until_ms)?;
        let offset = jiff::tz::Offset::from_seconds(tz_offset_minutes.saturating_mul(60))
            .unwrap_or(jiff::tz::Offset::UTC)
            .to_time_zone();
        let mut buckets: std::collections::BTreeMap<String, (u64, i64)> =
            std::collections::BTreeMap::new();
        for c in items {
            let dt = jiff::Timestamp::from_millisecond(c.created_at)
                .unwrap_or_default()
                .to_zoned_datetime(offset.clone());
            let day = dt.strftime("%Y-%m-%d").to_string();
            let entry = buckets.entry(day).or_insert((0, 0));
            entry.0 += 1;
            entry.1 = entry.1.saturating_add(c.duration_ms.max(0));
        }
        Ok(buckets
            .into_iter()
            .map(|(day, (count, total_duration_ms))| DayBucket {
                day,
                count,
                total_duration_ms,
            })
            .collect())
    }

    /// 새것부터. `query`가 비어 있지 않으면 제목, 요약, 전사문에서 찾는다.
    pub fn conversations(
        &self,
        query: &str,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<ConversationSummary>> {
        // ponytail: 검색은 전체를 훑는다. 수만 건에서 느려지면 FTS5로 바꾼다.
        self.rows(
            "SELECT id, created_at, title, summary, duration_ms, source, fragment IS 1,
                 CASE WHEN trim(summary) = '' THEN substr(coalesce((
                     SELECT trim(value ->> 'text')
                     FROM json_each(iif(transcript = '', '[]', transcript))
                     WHERE trim(coalesce(value ->> 'text', '')) != ''
                     LIMIT 1
                 ), ''), 1, 200) ELSE '' END
             FROM conversations
             WHERE ?1 = '' OR instr(lower(title), ?1) OR instr(lower(summary), ?1)
                 OR EXISTS (SELECT 1 FROM json_each(iif(transcript = '', '[]', transcript))
                            WHERE instr(lower(value ->> 'text'), ?1))
             ORDER BY created_at DESC, id DESC LIMIT ?2 OFFSET ?3",
            params![query.trim().to_ascii_lowercase(), limit, offset],
            summary_row,
        )
    }

    /// 새것부터, `from` 이후이고 `before`보다 앞선 대화. 앞 쪽의 마지막 `(시각, ID)`를 `before`로 주면
    /// 그사이 새 대화가 생겨도 빠지거나 겹치지 않는다. `terms`는 모두 들어 있어야 한다.
    /// `topic`은 띄어쓰기, 줄표, ASCII 대소문자를 가리지 않는다. 주제와 함께 돌려준다.
    pub fn find_conversations(
        &self,
        terms: &[String],
        from: i64,
        before: (i64, &str),
        limit: u32,
        topic: Option<&str>,
    ) -> Result<Vec<(ConversationSummary, Vec<String>)>> {
        let topic = topic.map(|t| t.to_ascii_lowercase().replace([' ', '-'], ""));
        let terms = lowercase_json(terms)?;
        let found: Vec<(ConversationSummary, Option<String>)> = self.rows(
            FIND_CONVERSATIONS,
            params![from, before.0, before.1, terms, limit, topic],
            |r| Ok((summary_row(r)?, r.get(8)?)),
        )?;
        found
            .into_iter()
            .map(|(c, topics)| {
                let topics = topics.map(|t| serde_json::from_str(&t)).transpose()?;
                Ok((c, topics.unwrap_or_default()))
            })
            .collect()
    }

    pub fn conversation(&self, id: &str) -> Result<Option<Conversation>> {
        let found = self
            .conn
            .prepare_cached(
                "SELECT id, created_at, title, summary, transcript, source, stt_backend,
                     llm_backend, topics, fragment IS 1, speaker_names
                 FROM conversations WHERE id = ?1",
            )?
            .query_row([id], |r| {
                let transcript: String = r.get(4)?;
                let topics: Option<String> = r.get(8)?;
                let speaker_names: Option<String> = r.get(10)?;
                Ok((
                    transcript,
                    topics,
                    speaker_names,
                    Conversation {
                        id: r.get(0)?,
                        created_at: r.get(1)?,
                        title: r.get(2)?,
                        summary: r.get(3)?,
                        segments: Vec::new(),
                        source: text_enum(r, 5, Source::parse)?,
                        stt_backend: text_enum(r, 6, Backend::parse)?,
                        llm_backend: text_enum(r, 7, Backend::parse)?,
                        topics: Vec::new(),
                        fragment: r.get(9)?,
                        speaker_names: std::collections::HashMap::new(),
                    },
                ))
            })
            .optional()?;
        let Some((transcript, topics, speaker_names, mut conversation)) = found else {
            return Ok(None);
        };
        if let Some(json) = speaker_names
            && !json.is_empty()
        {
            conversation.speaker_names = serde_json::from_str(&json)?;
        }
        if !transcript.is_empty() {
            conversation.segments = serde_json::from_str(&transcript)?;
        }
        if let Some(topics) = topics {
            conversation.topics = serde_json::from_str(&topics)?;
        }
        Ok(Some(conversation))
    }

    /// 전사 조각은 건드리지 않는다. 요약하는 동안 조각이 더 합쳐졌을 수 있다.
    /// 사용자가 고친 제목과 요약은 두고, 빈 결과로 있던 것을 지우지 않는다.
    pub fn update_insights(
        &self,
        id: &str,
        title: &str,
        summary: &str,
        llm_backend: Backend,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE conversations SET title = iif(edited OR ?2 = '', title, ?2),
                 summary = iif(edited OR ?3 = '', summary, ?3), llm_backend = ?4 WHERE id = ?1",
            params![id, title, summary, llm_backend.as_str()],
        )?;
        Ok(())
    }

    /// 빈 결과로 있던 주제를 지우지 않는다.
    pub fn set_topics(&self, id: &str, topics: &[String]) -> Result<()> {
        self.conn.execute(
            "UPDATE conversations SET topics = ifnull(?2, topics) WHERE id = ?1",
            params![id, topics_json(topics)?],
        )?;
        Ok(())
    }

    /// 모델의 판정. 사용자가 되돌렸거나 제목과 요약을 고친 대화는 토막으로 만들지 않는다.
    pub fn judge_fragment(&self, id: &str, fragment: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE conversations SET fragment = iif(?2 AND NOT edited, 1, NULL)
             WHERE id = ?1 AND fragment IS NOT 0",
            params![id, fragment],
        )?;
        Ok(())
    }

    /// 사용자의 결정.
    pub fn set_fragment(&self, id: &str, fragment: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE conversations SET fragment = ?2 WHERE id = ?1",
            params![id, fragment],
        )?;
        Ok(())
    }

    /// 노트를 쓴 적이 없고 곧 요약이 끝나 토막인지 정해질 대화다. 멈춘 요약은 기다리지 않는다.
    pub fn awaits_judgement(&self, id: &str) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM conversations c JOIN jobs j ON j.target = c.id
                 WHERE c.id = ?1 AND c.fragment IS NULL AND NOT c.edited
                     AND j.kind = 'summarize' AND NOT j.held)
                 AND NOT EXISTS (SELECT 1 FROM vault_notes WHERE conversation_id = ?1)
                 AND NOT EXISTS (SELECT 1 FROM vault_writes WHERE target = ?1)",
            [id],
            |r| r.get(0),
        )?)
    }

    /// 최근 대화 200건이 쓴 주제를 자주 쓴 것부터.
    pub fn used_topics(&self, limit: u32) -> Result<Vec<String>> {
        self.rows(
            "SELECT value FROM (SELECT topics, created_at FROM conversations
                 WHERE topics IS NOT NULL ORDER BY created_at DESC, id DESC LIMIT 200),
                 json_each(topics)
             GROUP BY value ORDER BY COUNT(*) DESC, MAX(created_at) DESC, value LIMIT ?1",
            [limit],
            |r| r.get(0),
        )
    }

    /// 사용자가 고친 제목과 요약. 기다리던 요약이 나중에 덮어쓰지 않게 함께 지운다. 고칠 만큼 뜻이 있는
    /// 대화이므로 토막 표시도 푼다.
    pub fn edit_conversation(&self, id: &str, title: &str, summary: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE conversations SET title = ?2, summary = ?3, edited = 1,
                 fragment = nullif(fragment, 1) WHERE id = ?1",
            params![id, title, summary],
        )?;
        self.conn.execute(
            "DELETE FROM jobs WHERE kind = 'summarize' AND target = ?1",
            [id],
        )?;
        Ok(())
    }

    /// 고친 제목과 요약도 다음 요약으로 바꿔도 된다.
    pub fn allow_new_summary(&self, id: &str) -> Result<()> {
        self.conn
            .execute("UPDATE conversations SET edited = 0 WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn conversation_ids(&self) -> Result<Vec<String>> {
        self.rows(
            "SELECT id FROM conversations ORDER BY created_at, id",
            [],
            |r| r.get(0),
        )
    }

    /// `from` 이상 `until` 미만에 시작한 대화를 시간순으로.
    pub fn conversation_ids_between(&self, from: i64, until: i64) -> Result<Vec<String>> {
        self.rows(
            "SELECT id FROM conversations WHERE created_at >= ?1 AND created_at < ?2
             ORDER BY created_at, id",
            [from, until],
            |r| r.get(0),
        )
    }

    /// 대화와 그 대기 작업을 지운다. 거기서 나온 메모리와 태스크는 사용자 데이터라 남긴다.
    pub fn delete_conversation(&self, id: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM jobs WHERE target = ?1", [id])?;
        self.conn
            .execute("DELETE FROM live_segments WHERE conversation_id = ?1", [id])?;
        self.conn.execute(
            "DELETE FROM kv WHERE key = ?1",
            [crate::replacements::suggestions_key(id)],
        )?;
        self.conn
            .execute("DELETE FROM conversations WHERE id = ?1", [id])?;
        Ok(())
    }

    // --- 진행 중인 대화와 미전사 녹음 ------------------------------------------

    /// 조각이 올 때마다 남긴다. 프로세스가 죽어도 다음 실행이 대화를 마무리한다.
    pub fn append_live_segment(&self, conversation_id: &str, segment: &Segment) -> Result<()> {
        self.conn
            .prepare_cached("INSERT INTO live_segments (conversation_id, segment) VALUES (?1, ?2)")?
            .execute([conversation_id, &serde_json::to_string(segment)?])?;
        Ok(())
    }

    pub fn live_segments(&self, conversation_id: &str) -> Result<Vec<Segment>> {
        let rows: Vec<String> = self.rows(
            "SELECT segment FROM live_segments WHERE conversation_id = ?1 ORDER BY seq",
            [conversation_id],
            |r| r.get(0),
        )?;
        Ok(rows
            .iter()
            .map(|t| serde_json::from_str(t))
            .collect::<std::result::Result<_, _>>()?)
    }

    pub fn clear_live_segments(&self, conversation_id: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM live_segments WHERE conversation_id = ?1",
            [conversation_id],
        )?;
        Ok(())
    }

    /// 마무리하지 못한 대화들.
    pub fn live_conversation_ids(&self) -> Result<Vec<String>> {
        self.rows(
            "SELECT conversation_id FROM live_segments GROUP BY conversation_id ORDER BY MIN(seq)",
            [],
            |r| r.get(0),
        )
    }

    pub fn save_recording(&self, r: &Recording) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO recordings
                 (id, conversation_id, path, codec, source, started_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                r.id,
                r.conversation_id,
                r.path,
                r.codec,
                r.source.as_str(),
                r.started_at
            ],
        )?;
        Ok(())
    }

    pub fn recordings(&self) -> Result<Vec<Recording>> {
        self.rows(
            "SELECT id, conversation_id, path, codec, source, started_at FROM recordings
             ORDER BY started_at, id",
            [],
            |r| {
                Ok(Recording {
                    id: r.get(0)?,
                    conversation_id: r.get(1)?,
                    path: r.get(2)?,
                    codec: r.get(3)?,
                    source: text_enum(r, 4, Source::parse)?.unwrap_or(Source::Omi),
                    started_at: r.get(5)?,
                })
            },
        )
    }

    /// 녹음 기록과 그 대기 작업을 지운다. 파일은 호출한 쪽이 지운다.
    pub fn delete_recording(&self, id: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM jobs WHERE target = ?1", [id])?;
        self.conn
            .execute("DELETE FROM recordings WHERE id = ?1", [id])?;
        Ok(())
    }

    // --- 메모리 ---------------------------------------------------------------

    pub fn save_memory(&self, m: &Memory) -> Result<()> {
        self.conn
            .prepare_cached(
                "INSERT OR REPLACE INTO memories
                     (id, content, category, created_at, source_conversation_id)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?
            .execute(params![
                m.id,
                m.content,
                m.category,
                m.created_at,
                m.source_conversation_id
            ])?;
        Ok(())
    }

    pub fn memories(&self) -> Result<Vec<Memory>> {
        self.rows(
            "SELECT id, content, category, created_at, source_conversation_id FROM memories
             ORDER BY created_at DESC, id DESC",
            [],
            memory_row,
        )
    }

    /// 새것부터, `before`보다 앞선 것. `terms`는 모두 들어 있어야 한다.
    pub fn find_memories(
        &self,
        terms: &[String],
        before: (i64, &str),
        limit: u32,
    ) -> Result<Vec<Memory>> {
        self.rows(
            FIND_MEMORIES,
            params![before.0, before.1, lowercase_json(terms)?, limit],
            memory_row,
        )
    }

    pub fn memories_from(&self, conversation_id: &str) -> Result<Vec<Memory>> {
        self.rows(
            "SELECT id, content, category, created_at, source_conversation_id FROM memories
             WHERE source_conversation_id = ?1 ORDER BY created_at, rowid",
            [conversation_id],
            memory_row,
        )
    }

    pub fn update_memory(&self, id: &str, content: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE memories SET content = ?2 WHERE id = ?1",
            [id, content],
        )?;
        Ok(())
    }

    pub fn delete_memory(&self, id: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM memories WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn has_similar_memory(&self, content: &str) -> Result<bool> {
        let existing: Vec<String> = self.rows("SELECT content FROM memories", [], |r| r.get(0))?;
        Ok(similar_to_any(content, &existing))
    }

    // --- 태스크 ---------------------------------------------------------------

    pub fn save_task(&self, t: &Task) -> Result<()> {
        self.conn
            .prepare_cached(
                "INSERT OR REPLACE INTO tasks (id, title, description, due_date, created_at,
                     source_conversation_id, is_completed, notification_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?
            .execute(params![
                t.id,
                t.title,
                t.description,
                t.due_date,
                t.created_at,
                t.source_conversation_id,
                t.is_completed,
                t.notification_id
            ])?;
        Ok(())
    }

    /// 미완료, 기한이 빠른 것, 새것 순서. 기한이 없는 것은 있는 것보다 앞에 온다.
    pub fn tasks(&self) -> Result<Vec<Task>> {
        self.rows(
            "SELECT id, title, description, due_date, created_at, source_conversation_id,
                 is_completed, notification_id FROM tasks
             ORDER BY is_completed, due_date, created_at DESC",
            [],
            task_row,
        )
    }

    /// [`Store::tasks`]와 같은 순서. 기한으로 좁히면 기한이 없는 태스크는 빠진다.
    // ponytail: 순서에 빈 기한이 섞여 있어 건너뛰기로 쪽을 나눈다. 쪽을 넘기는 사이 태스크가 바뀌면
    // 하나가 빠지거나 겹칠 수 있다. 문제가 되면 `(기한, 시각, rowid)`를 커서로 쓴다.
    pub fn find_tasks(
        &self,
        completed: Option<bool>,
        due_from: Option<i64>,
        due_until: Option<i64>,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<Task>> {
        self.rows(
            FIND_TASKS,
            params![completed, due_from, due_until, limit, offset],
            task_row,
        )
    }

    pub fn tasks_from(&self, conversation_id: &str) -> Result<Vec<Task>> {
        self.rows(
            "SELECT id, title, description, due_date, created_at, source_conversation_id,
                 is_completed, notification_id FROM tasks
             WHERE source_conversation_id = ?1 ORDER BY created_at, rowid",
            [conversation_id],
            task_row,
        )
    }

    pub fn task(&self, id: &str) -> Result<Option<Task>> {
        Ok(self
            .rows(
                "SELECT id, title, description, due_date, created_at, source_conversation_id,
                     is_completed, notification_id FROM tasks WHERE id = ?1",
                [id],
                task_row,
            )?
            .pop())
    }

    pub fn set_task_completed(&self, id: &str, completed: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE tasks SET is_completed = ?2 WHERE id = ?1",
            params![id, completed],
        )?;
        Ok(())
    }

    /// 겹치지 않는 알림 번호. 가져온 태스크가 쓰는 번호는 건너뛴다.
    pub fn next_notification_id(&self) -> Result<i64> {
        let mut id: i64 = self.get("notification_id")?.unwrap_or(0);
        loop {
            id = id % i64::from(i32::MAX) + 1;
            if !self
                .conn
                .prepare_cached("SELECT 1 FROM tasks WHERE notification_id = ?1")?
                .exists([id])?
            {
                self.put("notification_id", &id)?;
                return Ok(id);
            }
        }
    }

    pub fn delete_task(&self, id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM tasks WHERE id = ?1", [id])?;
        Ok(())
    }

    /// 끝낸 태스크와 같은 제목은 다시 만들 수 있다.
    pub fn has_similar_open_task(&self, title: &str) -> Result<bool> {
        let existing: Vec<String> =
            self.rows("SELECT title FROM tasks WHERE is_completed = 0", [], |r| {
                r.get(0)
            })?;
        Ok(similar_to_any(title, &existing))
    }

    // --- 채팅 -----------------------------------------------------------------

    /// 이미 있는 ID를 다시 저장하면 내용만 바꾸고 순서는 지킨다.
    pub fn save_chat(&self, m: &ChatMessage) -> Result<()> {
        self.conn
            .prepare_cached(
                "INSERT INTO chat_messages (id, conversation_id, text, is_user, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (id) DO UPDATE SET conversation_id = ?2, text = ?3, is_user = ?4,
                     created_at = ?5",
            )?
            .execute(params![
                m.id,
                m.conversation_id,
                m.text,
                m.is_user,
                m.created_at
            ])?;
        Ok(())
    }

    /// 가장 최근 `limit`건을 저장한 순서대로.
    pub fn chat(&self, limit: u32) -> Result<Vec<ChatMessage>> {
        self.rows(
            "SELECT id, conversation_id, text, is_user, created_at FROM
                 (SELECT * FROM chat_messages ORDER BY seq DESC LIMIT ?1) ORDER BY seq",
            [limit],
            |r| {
                Ok(ChatMessage {
                    id: r.get(0)?,
                    conversation_id: r.get(1)?,
                    text: r.get(2)?,
                    is_user: r.get(3)?,
                    created_at: r.get(4)?,
                })
            },
        )
    }

    pub fn delete_chat(&self, id: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM chat_messages WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn clear_chat(&self) -> Result<()> {
        self.conn.execute("DELETE FROM chat_messages", [])?;
        Ok(())
    }

    // --- 작업 대기열 ----------------------------------------------------------

    /// 같은 대상의 작업이 있으면 새 내용으로 처음부터 다시 시작한다.
    pub fn put_job(&self, kind: &str, target: &str, payload: &str, now: i64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO jobs (id, kind, target, payload, next_attempt_at, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)
             ON CONFLICT (kind, target) DO UPDATE SET id = ?1, payload = ?4, attempts = 0,
                 next_attempt_at = ?5, held = 0, last_error = NULL",
            params![new_id(), kind, target, payload, now],
        )?;
        Ok(())
    }

    pub fn jobs(&self) -> Result<Vec<Job>> {
        self.rows(
            "SELECT id, kind, target, payload, attempts, next_attempt_at, held, last_error,
                 created_at FROM jobs ORDER BY created_at, rowid",
            [],
            job_row,
        )
    }

    pub fn next_due_job(&self, kind: &str, now: i64) -> Result<Option<Job>> {
        Ok(self
            .rows(
                "SELECT id, kind, target, payload, attempts, next_attempt_at, held, last_error,
                     created_at FROM jobs
                 WHERE held = 0 AND next_attempt_at <= ?1 AND kind = ?2
                 ORDER BY next_attempt_at, created_at, rowid LIMIT 1",
                params![now, kind],
                job_row,
            )?
            .pop())
    }

    /// 자동으로 다시 할 작업 중 가장 이른 시각.
    pub fn next_job_at(&self, kind: &str) -> Result<Option<i64>> {
        Ok(self.conn.query_row(
            "SELECT MIN(next_attempt_at) FROM jobs WHERE held = 0 AND kind = ?1",
            [kind],
            |r| r.get(0),
        )?)
    }

    /// 작업을 시작하기 전에 실패한 것으로 적어 둔다. 추론이 앱을 통째로 죽여도 다음 실행이 곧바로
    /// 같은 작업을 되풀이하지 않는다.
    pub fn start_job(&self, id: &str, attempts: u32, retry_at: i64, held: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE jobs SET attempts = ?2, next_attempt_at = ?3, held = ?4 WHERE id = ?1",
            params![id, attempts, retry_at, held],
        )?;
        Ok(())
    }

    pub fn retry_job(
        &self,
        id: &str,
        attempts: u32,
        next_attempt_at: i64,
        held: bool,
        error: &str,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE jobs SET attempts = ?2, next_attempt_at = ?3, held = ?4, last_error = ?5
             WHERE id = ?1",
            params![id, attempts, next_attempt_at, held, error],
        )?;
        Ok(())
    }

    /// 네트워크가 돌아왔다. 기다리던 작업만 당기고 멈춘 작업과 시도 횟수는 그대로 둔다.
    pub fn hurry_jobs(&self, now: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE jobs SET next_attempt_at = ?1 WHERE held = 0 AND next_attempt_at > ?1",
            [now],
        )?;
        Ok(())
    }

    /// 멈춘 작업까지 모두 지금 다시 하게 한다.
    pub fn release_jobs(&self, now: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE jobs SET attempts = 0, held = 0, next_attempt_at = ?1",
            [now],
        )?;
        Ok(())
    }

    /// 실행하는 동안 같은 대상이 다시 등록됐으면 ID가 달라져 남는다.
    /// 작업을 하는 동안 취소되거나 새 작업으로 바뀌었으면 거짓이다.
    pub fn has_job(&self, id: &str) -> Result<bool> {
        let sql = "SELECT EXISTS (SELECT 1 FROM jobs WHERE id = ?1)";
        Ok(self.conn.query_row(sql, [id], |r| r.get(0))?)
    }

    pub fn finish_job(&self, id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM jobs WHERE id = ?1", [id])?;
        Ok(())
    }

    // --- Markdown 노트 기록 ---------------------------------------------------

    pub fn vault_note(&self, conversation_id: &str) -> Result<Option<VaultNote>> {
        Ok(self
            .rows(
                "SELECT conversation_id, path, hash, recreate FROM vault_notes
                 WHERE conversation_id = ?1",
                [conversation_id],
                |r| {
                    Ok(VaultNote {
                        conversation_id: r.get(0)?,
                        path: r.get(1)?,
                        hash: r.get(2)?,
                        recreate: r.get(3)?,
                    })
                },
            )?
            .pop())
    }

    pub fn save_vault_note(&self, note: &VaultNote) -> Result<()> {
        self.conn.execute(
            "INSERT INTO vault_notes (conversation_id, path, hash, recreate) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (conversation_id) DO UPDATE SET path = ?2, hash = ?3, recreate = ?4",
            params![note.conversation_id, note.path, note.hash, note.recreate],
        )?;
        Ok(())
    }

    pub fn vault_path_owner(&self, path: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT conversation_id FROM vault_notes WHERE path = ?1",
                [path],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// 폴더를 바꾸면 이전 폴더의 기록은 의미가 없다.
    pub fn clear_vault_notes(&self) -> Result<()> {
        self.conn
            .execute_batch("DELETE FROM vault_notes; DELETE FROM vault_writes;")?;
        Ok(())
    }

    pub fn vault_write(&self, target: &str) -> Result<Option<VaultWrite>> {
        Ok(self
            .rows(
                "SELECT path, hash, base, body FROM vault_writes WHERE target = ?1",
                [target],
                |r| {
                    Ok(VaultWrite {
                        path: r.get(0)?,
                        hash: r.get(1)?,
                        base: r.get(2)?,
                        body: r.get(3)?,
                    })
                },
            )?
            .pop())
    }

    pub fn save_vault_write(&self, target: &str, w: &VaultWrite) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO vault_writes (target, path, hash, base, body)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![target, w.path, w.hash, w.base, w.body],
        )?;
        Ok(())
    }

    /// 파일을 다 썼다.
    pub fn finish_vault_write(&self, note: &VaultNote) -> Result<()> {
        self.save_vault_note(note)?;
        self.conn.execute(
            "UPDATE vault_writes SET body = NULL WHERE target = ?1",
            [&note.conversation_id],
        )?;
        Ok(())
    }

    /// 쓰다가 멈춘 노트들.
    pub fn unfinished_vault_writes(&self) -> Result<Vec<String>> {
        self.rows(
            "SELECT target FROM vault_writes WHERE body IS NOT NULL ORDER BY target",
            [],
            |r| r.get(0),
        )
    }

    /// 날짜 노트의 기록은 대화 ID 자리에 `day:YYYY-MM-DD`를 쓴다.
    pub fn vault_day_ids(&self) -> Result<Vec<String>> {
        self.rows(
            "SELECT conversation_id FROM vault_notes WHERE conversation_id LIKE 'day:%'
             ORDER BY conversation_id",
            [],
            |r| r.get(0),
        )
    }

    pub fn recreate_vault_notes(&self) -> Result<()> {
        self.conn
            .execute("UPDATE vault_notes SET recreate = 1", [])?;
        Ok(())
    }

    // --- 단일 값 --------------------------------------------------------------

    pub fn get<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        let text: Option<String> = self
            .conn
            .query_row("SELECT value FROM kv WHERE key = ?1", [key], |r| r.get(0))
            .optional()?;
        Ok(text.map(|t| serde_json::from_str(&t)).transpose()?)
    }

    pub fn put<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO kv (key, value) VALUES (?1, ?2)",
            [key, &serde_json::to_string(value)?],
        )?;
        Ok(())
    }

    pub fn delete(&self, key: &str) -> Result<()> {
        self.conn.execute("DELETE FROM kv WHERE key = ?1", [key])?;
        Ok(())
    }

    fn rows<T>(
        &self,
        sql: &str,
        params: impl rusqlite::Params,
        read: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Vec<T>> {
        let mut statement = self.conn.prepare_cached(sql)?;
        let rows = statement.query_map(params, read)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

pub(crate) fn topics_json(topics: &[String]) -> Result<Option<String>> {
    if topics.is_empty() {
        return Ok(None);
    }
    Ok(Some(serde_json::to_string(topics)?))
}

pub(crate) fn speaker_names_json(
    names: &std::collections::HashMap<i64, String>,
) -> Result<Option<String>> {
    if names.is_empty() {
        return Ok(None);
    }
    Ok(Some(serde_json::to_string(names)?))
}

/// SQL의 `json_each`에 넘길 검색어. SQLite의 `lower`는 ASCII만 바꾸므로 검색어도 그만큼만 바꾼다.
/// 더 바꾸면 `École`이 저장된 그대로의 `École`과 어긋난다.
fn lowercase_json(terms: &[String]) -> Result<String> {
    let lower: Vec<String> = terms.iter().map(|t| t.to_ascii_lowercase()).collect();
    Ok(serde_json::to_string(&lower)?)
}

fn summary_row(r: &Row<'_>) -> rusqlite::Result<ConversationSummary> {
    Ok(ConversationSummary {
        id: r.get(0)?,
        created_at: r.get(1)?,
        title: r.get(2)?,
        summary: r.get(3)?,
        duration_ms: r.get(4)?,
        source: text_enum(r, 5, Source::parse)?,
        fragment: r.get(6)?,
        preview: r.get(7)?,
    })
}

/// 모르는 값은 버리지 않고 `None`으로 읽는다. 화면에 "알 수 없음"으로 보이면 충분하다.
fn text_enum<T>(
    r: &Row<'_>,
    index: usize,
    parse: fn(&str) -> Option<T>,
) -> rusqlite::Result<Option<T>> {
    Ok(r.get::<_, Option<String>>(index)?
        .as_deref()
        .and_then(parse))
}

fn memory_row(r: &Row<'_>) -> rusqlite::Result<Memory> {
    Ok(Memory {
        id: r.get(0)?,
        content: r.get(1)?,
        category: r.get(2)?,
        created_at: r.get(3)?,
        source_conversation_id: r.get(4)?,
    })
}

fn task_row(r: &Row<'_>) -> rusqlite::Result<Task> {
    Ok(Task {
        id: r.get(0)?,
        title: r.get(1)?,
        description: r.get(2)?,
        due_date: r.get(3)?,
        created_at: r.get(4)?,
        source_conversation_id: r.get(5)?,
        is_completed: r.get(6)?,
        notification_id: r.get(7)?,
    })
}

fn job_row(r: &Row<'_>) -> rusqlite::Result<Job> {
    Ok(Job {
        id: r.get(0)?,
        kind: r.get(1)?,
        target: r.get(2)?,
        payload: r.get(3)?,
        attempts: r.get(4)?,
        next_attempt_at: r.get(5)?,
        held: r.get(6)?,
        last_error: r.get(7)?,
        created_at: r.get(8)?,
    })
}

/// 이미 있는 것과 같거나 그 일부면 새로 더할 내용이 없다. 있는 것보다 자세하면 새것이다.
/// 빈 문자열은 항상 걸러진다.
fn similar_to_any(candidate: &str, existing: &[String]) -> bool {
    let normalize = |s: &str| s.trim().to_lowercase();
    let candidate = normalize(candidate);
    candidate.is_empty() || existing.iter().any(|e| normalize(e).contains(&candidate))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        Store::open_in_memory().unwrap()
    }

    fn conversation(id: &str, created_at: i64) -> Conversation {
        Conversation {
            id: id.into(),
            created_at,
            title: format!("제목 {id}"),
            summary: "요약".into(),
            segments: vec![Segment {
                text: "안녕하세요".into(),
                speaker_id: 1,
                start: 0.5,
                end: 2.0,
                is_user: true,
                start_at: Some(created_at),
                end_at: Some(created_at + 1_500),
                raw_text: None,
                user_edited: false,
            }],
            source: Some(Source::Omi),
            stt_backend: Some(Backend::Cloud),
            llm_backend: None,
            topics: vec![],
            fragment: false,
            speaker_names: Default::default(),
        }
    }

    fn memory(id: &str, content: &str, created_at: i64) -> Memory {
        Memory {
            id: id.into(),
            content: content.into(),
            category: "fact".into(),
            created_at,
            source_conversation_id: Some("c1".into()),
        }
    }

    fn task(id: &str, due_date: Option<i64>, created_at: i64) -> Task {
        Task {
            id: id.into(),
            title: format!("task {id}"),
            description: None,
            due_date,
            created_at,
            source_conversation_id: None,
            is_completed: false,
            notification_id: notification_id_for(created_at),
        }
    }

    fn chat(id: &str, created_at: i64) -> ChatMessage {
        ChatMessage {
            id: id.into(),
            conversation_id: None,
            text: id.into(),
            is_user: true,
            created_at,
        }
    }

    #[test]
    fn reopening_keeps_data_and_a_newer_schema_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.db");
        let first = Store::open(&path).unwrap();
        first.save_conversation(&conversation("c1", 1)).unwrap();
        drop(first);
        let again = Store::open(&path).unwrap();
        assert!(again.conversation("c1").unwrap().is_some());
        again
            .conn
            .pragma_update(None, "user_version", MIGRATIONS.len() as u32 + 1)
            .unwrap();
        drop(again);
        assert!(matches!(Store::open(&path), Err(StoreError::TooNew(_))));
    }

    /// 스키마 2의 파일을 연다. 있던 대화와 노트 기록은 그대로다.
    #[test]
    fn a_version_two_file_is_upgraded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.db");
        let old = Connection::open(&path).unwrap();
        for sql in &MIGRATIONS[..2] {
            old.execute_batch(sql).unwrap();
        }
        old.execute_batch(
            "INSERT INTO conversations (id, created_at, title, summary, transcript, duration_ms)
                 VALUES ('c1', 1, '제목', '요약', '[]', 0);
             INSERT INTO vault_notes (conversation_id, path, hash) VALUES ('c1', 'a.md', '1');
             PRAGMA user_version = 2;",
        )
        .unwrap();
        drop(old);
        let s = Store::open(&path).unwrap();
        let c = s.conversation("c1").unwrap().unwrap();
        assert_eq!((c.title.as_str(), c.topics.len()), ("제목", 0));
        assert_eq!(s.vault_note("c1").unwrap().unwrap().path, "a.md");
        s.set_topics("c1", &["여행".into()]).unwrap();
        assert_eq!(s.conversation("c1").unwrap().unwrap().topics, ["여행"]);
    }

    /// 스키마 3의 파일을 연다. 있던 대화는 판정이 없는 대화가 된다.
    #[test]
    fn a_version_three_file_is_upgraded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.db");
        let old = Connection::open(&path).unwrap();
        for sql in &MIGRATIONS[..3] {
            old.execute_batch(sql).unwrap();
        }
        old.execute_batch(
            "INSERT INTO conversations
                 (id, created_at, title, summary, transcript, duration_ms, topics)
                 VALUES ('c1', 1, '제목', '요약', '[]', 0, '[\"여행\"]');
             PRAGMA user_version = 3;",
        )
        .unwrap();
        drop(old);
        let s = Store::open(&path).unwrap();
        let c = s.conversation("c1").unwrap().unwrap();
        assert_eq!((c.title.as_str(), c.fragment), ("제목", false));
        assert_eq!(c.topics, ["여행"]);
        s.judge_fragment("c1", true).unwrap();
        assert!(s.conversation("c1").unwrap().unwrap().fragment);
    }

    #[test]
    fn a_users_decision_beats_the_model() {
        let s = store();
        s.save_conversation(&conversation("c1", 1)).unwrap();
        let is = || {
            let listed = s.conversations("", 1, 0).unwrap()[0].fragment;
            assert_eq!(s.conversation("c1").unwrap().unwrap().fragment, listed);
            listed
        };
        s.judge_fragment("c1", true).unwrap();
        assert!(is());
        // 조각이 더해져도 표시는 판정이 바꾼다.
        s.save_conversation(&conversation("c1", 1)).unwrap();
        assert!(is());
        s.judge_fragment("c1", false).unwrap();
        assert!(!is());

        s.judge_fragment("c1", true).unwrap();
        s.edit_conversation("c1", "제목", "요약").unwrap();
        s.judge_fragment("c1", true).unwrap();
        assert!(!is());
        s.allow_new_summary("c1").unwrap();
        s.judge_fragment("c1", true).unwrap();
        assert!(is());

        s.set_fragment("c1", false).unwrap();
        s.judge_fragment("c1", true).unwrap();
        assert!(!is());
        s.set_fragment("c1", true).unwrap();
        assert!(is());
    }

    #[test]
    fn topics_survive_empty_results_and_are_listed_by_use() {
        let s = store();
        for (id, at, topics) in [
            ("c1", 1, vec!["여행", "일정"]),
            ("c2", 2, vec!["책"]),
            ("c3", 3, vec!["일정"]),
            ("c4", 4, vec![]),
        ] {
            s.save_conversation(&Conversation {
                topics: topics.into_iter().map(Into::into).collect(),
                ..conversation(id, at)
            })
            .unwrap();
        }
        s.set_topics("c1", &[]).unwrap();
        assert_eq!(s.used_topics(10).unwrap(), ["일정", "책", "여행"]);
        assert_eq!(s.used_topics(1).unwrap(), ["일정"]);
    }

    #[test]
    fn an_empty_result_does_not_erase_a_title() {
        let s = store();
        s.save_conversation(&conversation("c1", 1)).unwrap();
        s.update_insights("c1", "새 제목", "새 요약", Backend::Cloud)
            .unwrap();
        s.update_insights("c1", "", "", Backend::Cloud).unwrap();
        let c = s.conversation("c1").unwrap().unwrap();
        assert_eq!(
            (c.title.as_str(), c.summary.as_str()),
            ("새 제목", "새 요약")
        );
    }

    #[test]
    fn a_failed_transaction_leaves_nothing() {
        let mut s = store();
        let result: Result<()> = s.transaction(|s| {
            s.save_conversation(&conversation("c1", 1))?;
            Err(StoreError::TooNew(0))
        });
        assert!(result.is_err());
        assert!(s.conversation("c1").unwrap().is_none());
        s.transaction(|s| s.save_conversation(&conversation("c1", 1)))
            .unwrap();
        assert!(s.conversation("c1").unwrap().is_some());
    }

    #[test]
    fn conversations_round_trip_replace_and_page() {
        let s = store();
        for i in 1..=3 {
            s.save_conversation(&conversation(&format!("c{i}"), i))
                .unwrap();
        }
        assert_eq!(
            s.conversation("c2").unwrap().unwrap(),
            conversation("c2", 2)
        );
        assert!(s.conversation("없음").unwrap().is_none());

        let ids = |limit, offset| {
            let page = s.conversations("", limit, offset).unwrap();
            page.into_iter().map(|c| c.id).collect::<Vec<_>>()
        };
        assert_eq!(ids(2, 0), ["c3", "c2"]);
        assert_eq!(ids(2, 2), ["c1"]);
        assert_eq!(s.conversations("", 1, 0).unwrap()[0].duration_ms, 1_500);

        let mut changed = conversation("c2", 2);
        changed.title = "새 제목".into();
        changed.llm_backend = Some(Backend::Server);
        s.save_conversation(&changed).unwrap();
        assert_eq!(s.conversation("c2").unwrap().unwrap(), changed);
        assert_eq!(s.conversation_ids().unwrap(), ["c1", "c2", "c3"]);
    }

    #[test]
    fn search_covers_title_summary_and_transcript() {
        let s = store();
        let mut c = conversation("c1", 1);
        c.title = "Weekly Sync".into();
        s.save_conversation(&c).unwrap();
        s.save_conversation(&Conversation {
            segments: vec![],
            ..conversation("c2", 2)
        })
        .unwrap();
        for (query, hits) in [
            (" weekly ", 1),
            ("요약", 2),
            ("안녕", 1),
            // JSON의 키 이름은 내용이 아니다.
            ("speaker_id", 0),
            ("%", 0),
        ] {
            assert_eq!(
                s.conversations(query, 10, 0).unwrap().len(),
                hits,
                "{query}"
            );
        }
    }

    #[test]
    fn live_segments_and_recordings_survive_until_cleared() {
        let s = store();
        let segment = conversation("c1", 1).segments.remove(0);
        for id in ["c1", "c2", "c1"] {
            s.append_live_segment(id, &segment).unwrap();
        }
        assert_eq!(s.live_conversation_ids().unwrap(), ["c1", "c2"]);
        assert_eq!(s.live_segments("c1").unwrap(), [segment.clone(), segment]);
        s.clear_live_segments("c1").unwrap();
        s.delete_conversation("c2").unwrap();
        assert!(s.live_conversation_ids().unwrap().is_empty());

        let recording = Recording {
            id: "r1".into(),
            conversation_id: "c1".into(),
            path: "r1.rec".into(),
            codec: "opus".into(),
            source: Source::Sdcard,
            started_at: 5,
        };
        s.save_recording(&recording).unwrap();
        s.put_job("transcribe", "r1", "", 1).unwrap();
        assert_eq!(s.recordings().unwrap(), [recording]);
        s.delete_recording("r1").unwrap();
        assert!(s.recordings().unwrap().is_empty() && s.jobs().unwrap().is_empty());
    }

    #[test]
    fn deleting_a_conversation_drops_its_jobs_but_keeps_what_came_from_it() {
        let s = store();
        s.save_conversation(&conversation("c1", 1)).unwrap();
        s.save_memory(&memory("m1", "차를 마신다", 1)).unwrap();
        s.put_job("summarize", "c1", "", 1).unwrap();
        s.put_job("summarize", "c2", "", 1).unwrap();
        s.delete_conversation("c1").unwrap();
        assert!(s.conversation("c1").unwrap().is_none());
        assert_eq!(s.memories_from("c1").unwrap().len(), 1);
        let left: Vec<_> = s.jobs().unwrap().into_iter().map(|j| j.target).collect();
        assert_eq!(left, ["c2"]);
    }

    #[test]
    fn memories() {
        let s = store();
        s.save_memory(&memory("m1", "User likes Green Tea", 1))
            .unwrap();
        s.save_memory(&memory("m2", "User lives in Seoul", 2))
            .unwrap();
        assert_eq!(s.memories().unwrap()[0].id, "m2");
        for (candidate, similar) in [
            (" user LIKES green tea ", true),
            ("green tea", true),
            ("User likes green tea and mochi", false),
            ("  ", true),
            ("User has a cat", false),
        ] {
            assert_eq!(
                s.has_similar_memory(candidate).unwrap(),
                similar,
                "{candidate}"
            );
        }
        s.update_memory("m1", "User likes coffee").unwrap();
        assert!(!s.has_similar_memory("green tea").unwrap());
        s.delete_memory("m1").unwrap();
        assert_eq!(s.memories().unwrap().len(), 1);
    }

    #[test]
    fn tasks_are_ordered_and_only_open_ones_block_duplicates() {
        let s = store();
        for t in [
            task("late", Some(200), 1),
            task("soon", Some(100), 1),
            task("undated-old", None, 1),
            task("undated-new", None, 2),
            task("done", Some(1), 1),
        ] {
            s.save_task(&t).unwrap();
        }
        s.set_task_completed("done", true).unwrap();
        let ids: Vec<_> = s.tasks().unwrap().into_iter().map(|t| t.id).collect();
        assert_eq!(ids, ["undated-new", "undated-old", "soon", "late", "done"]);
        assert!(s.has_similar_open_task("TASK SOON").unwrap());
        assert!(!s.has_similar_open_task("task done").unwrap());
        assert!(s.task("done").unwrap().unwrap().is_completed);
        s.delete_task("done").unwrap();
        assert!(s.task("done").unwrap().is_none());
    }

    #[test]
    fn notification_ids_stay_non_negative() {
        assert_eq!(notification_id_for(-1), 0x7fff_ffff);
        assert_eq!(
            notification_id_for(1_700_000_000_000),
            1_700_000_000_000 % (1 << 31)
        );
    }

    #[test]
    fn chat_keeps_insertion_order() {
        let s = store();
        // 같은 밀리초이거나 시계가 뒤로 가도 저장한 순서가 이긴다.
        for (id, at) in [("a", 5), ("b", 5), ("c", 1)] {
            s.save_chat(&chat(id, at)).unwrap();
        }
        let mut edited = chat("a", 9);
        edited.text = "고침".into();
        s.save_chat(&edited).unwrap();
        let texts = |limit| {
            let all = s.chat(limit).unwrap();
            all.into_iter().map(|m| m.text).collect::<Vec<_>>()
        };
        assert_eq!(texts(10), ["고침", "b", "c"]);
        assert_eq!(texts(2), ["b", "c"]);
        s.delete_chat("b").unwrap();
        assert_eq!(texts(10), ["고침", "c"]);
        s.clear_chat().unwrap();
        assert!(texts(10).is_empty());
    }

    #[test]
    fn jobs_are_unique_per_target_and_held_ones_wait() {
        let s = store();
        s.put_job("summarize", "c1", "old", 10).unwrap();
        s.put_job("summarize", "c2", "", 5).unwrap();
        s.put_job("transcribe", "c1", "", 20).unwrap();
        assert!(s.next_due_job("summarize", 4).unwrap().is_none());
        assert_eq!(s.next_job_at("summarize").unwrap(), Some(5));
        let due = s.next_due_job("summarize", 10).unwrap().unwrap();
        assert_eq!(due.target, "c2");
        s.retry_job(&due.id, 3, 99, true, "boom").unwrap();
        let held = &s.jobs().unwrap()[0];
        assert_eq!((held.attempts, held.held), (3, true));
        assert_eq!(held.last_error.as_deref(), Some("boom"));

        // 실행 중에 새 내용이 들어오면 끝난 옛 작업이 새 작업을 지우지 않는다.
        let running = s.next_due_job("summarize", 10).unwrap().unwrap();
        assert_eq!(running.payload, "old");
        s.put_job("summarize", "c1", "new", 11).unwrap();
        s.finish_job(&running.id).unwrap();
        let next = s.next_due_job("summarize", 11).unwrap().unwrap();
        assert_eq!((next.payload.as_str(), next.attempts), ("new", 0));

        s.release_jobs(12).unwrap();
        assert!(s.jobs().unwrap().iter().all(|j| !j.held && j.attempts == 0));
        assert_eq!(s.next_job_at("summarize").unwrap(), Some(12));
    }

    #[test]
    fn vault_notes_and_values() {
        let s = store();
        let note = VaultNote {
            conversation_id: "c1".into(),
            path: "a.md".into(),
            hash: "1".into(),
            recreate: false,
        };
        s.save_vault_note(&note).unwrap();
        let moved = VaultNote {
            path: "b.md".into(),
            ..note
        };
        s.save_vault_note(&moved).unwrap();
        assert_eq!(s.vault_note("c1").unwrap(), Some(moved));
        assert_eq!(s.vault_path_owner("a.md").unwrap(), None);
        assert_eq!(s.vault_path_owner("b.md").unwrap().as_deref(), Some("c1"));
        s.clear_vault_notes().unwrap();
        assert_eq!(s.vault_note("c1").unwrap(), None);

        assert_eq!(s.get::<u32>("n").unwrap(), None);
        s.put("n", &1).unwrap();
        s.put("n", &2).unwrap();
        assert_eq!(s.get::<u32>("n").unwrap(), Some(2));
    }

    /// docs/10 §3: 목록과 대기열 쿼리가 전체 정렬 없이 인덱스를 탄다.
    #[test]
    fn list_queries_use_indexes() {
        let s = store();
        // 인자를 묶지 않은 채 계획만 읽는다.
        let plan = |sql: &str| -> Vec<String> {
            let mut statement = s
                .conn
                .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
                .unwrap();
            statement
                .raw_query()
                .mapped(|r| r.get(3))
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        for sql in [
            "SELECT id FROM conversations ORDER BY created_at DESC, id DESC LIMIT 50 OFFSET 50",
            "SELECT id FROM memories ORDER BY created_at DESC, id DESC LIMIT 100",
            "SELECT id FROM tasks ORDER BY is_completed, due_date, created_at DESC LIMIT 100",
            "SELECT id FROM chat_messages ORDER BY seq DESC LIMIT 500",
            "SELECT id FROM jobs WHERE held = 0 AND next_attempt_at <= 5 AND kind = 'note'
                 ORDER BY next_attempt_at, created_at, rowid LIMIT 1",
            FIND_CONVERSATIONS,
            FIND_MEMORIES,
            FIND_TASKS,
            CONVERSATIONS_IN_RANGE,
            MARKERS_FOR,
        ] {
            let plan = plan(sql);
            assert!(
                !plan.iter().any(|step| step.contains("TEMP B-TREE")),
                "{sql}: {plan:?}"
            );
        }
        // 기간과 쪽의 시작을 인덱스에서 바로 찾는다. 훑으면 뒤쪽일수록 느려진다.
        let plan = plan(FIND_CONVERSATIONS);
        assert!(
            plan[0].contains("SEARCH conversations USING INDEX conversations_by_time"),
            "{plan:?}"
        );
    }

    #[test]
    fn find_conversations_needs_every_term_and_pages_by_position() {
        let s = store();
        for (id, at, title, text) in [
            ("a", 1, "병원 예약", "내일 \"세 시\"에 가요"),
            ("b", 2, "", "병원 이야기만 했다"),
            ("c", 2, "Lunch", "예약은 Hospital 옆 식당"),
        ] {
            let mut c = conversation(id, at);
            (c.title, c.summary) = (title.into(), String::new());
            c.segments.truncate(1);
            c.segments[0].text = text.into();
            s.save_conversation(&c).unwrap();
        }
        let find = |query: &str, from, before| -> Vec<String> {
            let terms: Vec<String> = query.split_whitespace().map(Into::into).collect();
            let found = s
                .find_conversations(&terms, from, before, 10, None)
                .unwrap();
            found.into_iter().map(|(c, _)| c.id).collect()
        };
        let end = (i64::MAX, "");
        assert_eq!(find("", 0, end), ["c", "b", "a"]);
        assert_eq!(find("병원", 0, end), ["b", "a"]);
        assert_eq!(find("병원 예약", 0, end), ["a"]);
        assert_eq!(find("hospital LUNCH", 0, end), ["c"]);
        // 저장된 JSON에서는 따옴표 앞에 역슬래시가 붙는다.
        assert_eq!(find("\"세 시\"에", 0, end), ["a"]);
        // JSON의 키와 값은 찾지 않는다.
        assert!(find("speaker_id", 0, end).is_empty());
        assert_eq!(find("", 0, (2, "c")), ["b", "a"]);
        assert_eq!(find("", 2, end), ["c", "b"]);
        assert_eq!(find("", 0, (2, "")), ["a"]);
    }

    /// SQLite의 `lower`가 바꾸지 않는 대문자도 적힌 그대로 넣으면 찾는다.
    #[test]
    fn search_finds_capitals_outside_ascii() {
        let s = store();
        let mut c = conversation("a", 1);
        c.title = "École".into();
        c.segments[0].text = "Москва LUNCH".into();
        s.save_conversation(&c).unwrap();
        for query in ["École", "Москва", "éCOLE", "lunch"] {
            let found = usize::from(query != "éCOLE");
            assert_eq!(
                s.conversations(query, 9, 0).unwrap().len(),
                found,
                "{query}"
            );
            let terms = [query.to_owned()];
            let rows = s
                .find_conversations(&terms, 0, (i64::MAX, ""), 9, None)
                .unwrap();
            assert_eq!(rows.len(), found, "{query}");
        }
        s.save_memory(&memory("m", "Ärzte", 1)).unwrap();
        let rows = s
            .find_memories(&["Ärzte".into()], (i64::MAX, ""), 9)
            .unwrap();
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn a_read_only_store_needs_the_current_schema() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.db");
        std::fs::write(&path, b"").unwrap();
        assert!(matches!(
            Store::open_read_only(&path),
            Err(StoreError::NotMigrated(0))
        ));
        drop(Store::open(&path).unwrap());
        let s = Store::open_read_only(&path).unwrap();
        assert!(s.save_conversation(&conversation("a", 1)).is_err());
        let newer = MIGRATIONS.len() as u32 + 1;
        Connection::open(&path)
            .unwrap()
            .pragma_update(None, "user_version", newer)
            .unwrap();
        assert!(matches!(
            Store::open_read_only(&path),
            Err(StoreError::TooNew(_))
        ));
    }

    /// 하루 종일 녹음한 1년치에서 검색을 잰다: 대화 1만 건, 대화마다 조각 100개.
    /// `cargo test --release -p weft-core --lib search_speed -- --ignored --nocapture`
    #[test]
    #[ignore = "측정용이다. 통과와 실패를 가리지 않는다"]
    fn search_speed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.db");
        let mut s = Store::open(&path).unwrap();
        s.transaction(|s| {
            for i in 0..10_000 {
                let mut c = conversation(&format!("{i:05}"), i * 3_000_000);
                let segment = c.segments[0].clone();
                c.segments = (0..100)
                    .map(|n| Segment {
                        text: format!("그래서 {n}번째 회의에서 이야기한 일정은 다음 주로 미루고 자료는 {i}일까지 보내 주세요"),
                        start_at: Some(i * 3_000_000 + n),
                        end_at: Some(i * 3_000_000 + n + 1),
                        ..segment.clone()
                    })
                    .collect();
                s.save_conversation(&c)?;
            }
            Ok(())
        })
        .unwrap();
        drop(s);
        println!(
            "db={}MB",
            std::fs::metadata(&path).unwrap().len() / 1_000_000
        );
        let s = Store::open_read_only(&path).unwrap();
        for (name, query, from) in [
            ("없는 말", "냉장고", 0),
            ("없는 말 둘", "냉장고 세탁기", 0),
            ("한 대화에만", "7777일까지", 0),
            ("흔한 말", "회의", 0),
            ("키와 같은 없는 말", "speaker_id", 0),
            ("최근 30일의 없는 말", "냉장고", 9_178 * 3_000_000),
        ] {
            let terms: Vec<String> = query.split_whitespace().map(Into::into).collect();
            let at = std::time::Instant::now();
            let found = s
                .find_conversations(&terms, from, (i64::MAX, ""), 20, None)
                .unwrap();
            println!("{name}: {}ms, {}건", at.elapsed().as_millis(), found.len());
        }
        let at = std::time::Instant::now();
        s.conversations("냉장고", 20, 0).unwrap();
        println!("앱의 기존 검색: {}ms", at.elapsed().as_millis());
    }

    /// 리브랜딩 이전 `libreomi.db`가 있으면 `weft.db`로 원자적 이행하고 기존 데이터를 보존한다.
    #[test]
    fn migrates_legacy_db_file_without_data_loss() {
        let dir = std::env::temp_dir().join(format!("weft-migrate-{}", new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let legacy = dir.join(LEGACY_FILE_NAME);
        let next = dir.join(FILE_NAME);
        {
            let old = Store::open(&legacy).unwrap();
            let conv = Conversation {
                title: "이전 기록".into(),
                ..conversation("legacy-1", 1_700_000_000_000)
            };
            old.save_conversation(&conv).unwrap();
        }
        assert!(legacy.exists() && !next.exists());
        let migrated = Store::open(&next).unwrap();
        assert!(next.exists() && !legacy.exists());
        assert_eq!(
            migrated.conversation("legacy-1").unwrap().unwrap().title,
            "이전 기록"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `weft.db`가 이미 있으면 구 `libreomi.db`로 덮어쓰지 않는다.
    #[test]
    fn keeps_existing_weft_db_when_legacy_also_exists() {
        let dir = std::env::temp_dir().join(format!("weft-keep-{}", new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let legacy = dir.join(LEGACY_FILE_NAME);
        let next = dir.join(FILE_NAME);
        {
            let cur = Store::open(&next).unwrap();
            let conv = Conversation {
                title: "새 DB".into(),
                ..conversation("new", 1_700_000_001_000)
            };
            cur.save_conversation(&conv).unwrap();
        }
        {
            let old = Store::open(&legacy).unwrap();
            let conv = Conversation {
                title: "구 DB".into(),
                ..conversation("old", 1_700_000_000_000)
            };
            old.save_conversation(&conv).unwrap();
        }
        let reopened = Store::open(&next).unwrap();
        assert!(reopened.conversation("new").unwrap().is_some());
        assert!(reopened.conversation("old").unwrap().is_none());
        assert!(legacy.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn markers_segment_edit_speakers_and_calendar_range_work() {
        let s = store();
        let base = 1_782_000_000_000i64; // 2026-06-21 00:00:00 UTC 근방
        let mut c = conversation("m1", base);
        c.segments = vec![
            Segment {
                text: "초안 문장".into(),
                speaker_id: 0,
                start: 0.0,
                end: 10.0,
                is_user: true,
                start_at: Some(base),
                end_at: Some(base + 10_000),
                raw_text: None,
                user_edited: false,
            },
            Segment {
                text: "상대 발화".into(),
                speaker_id: 2,
                start: 10.0,
                end: 20.0,
                is_user: false,
                start_at: Some(base + 10_000),
                end_at: Some(base + 20_000),
                raw_text: None,
                user_edited: false,
            },
        ];
        s.save_conversation(&c).unwrap();

        // 마커 CRUD
        let mk = s
            .add_marker("m1", base + 5_000, MarkerKind::Decision, "핵심 결정", base)
            .unwrap();
        assert_eq!(s.markers_for("m1").unwrap().len(), 1);
        assert!(
            s.update_marker(mk.id, MarkerKind::Action, "수정 메모")
                .unwrap()
        );
        let list = s.markers_for("m1").unwrap();
        assert_eq!(list[0].kind, MarkerKind::Action);
        assert_eq!(list[0].note, "수정 메모");
        assert!(s.delete_marker(mk.id).unwrap());
        assert!(s.markers_for("m1").unwrap().is_empty());

        // 전사 편집/마스킹: 최초 raw_text 보존 및 복원
        assert!(s.edit_segment_text("m1", 0, "1차 수정").unwrap());
        assert!(s.edit_segment_text("m1", 0, "[REDACTED]").unwrap());
        let edited = s.conversation("m1").unwrap().unwrap();
        assert_eq!(edited.segments[0].text, "[REDACTED]");
        assert_eq!(edited.segments[0].raw_text.as_deref(), Some("초안 문장"));
        assert!(edited.segments[0].user_edited);
        assert!(s.restore_segment_raw_text("m1", 0).unwrap());
        let restored = s.conversation("m1").unwrap().unwrap();
        assert_eq!(restored.segments[0].text, "초안 문장");
        assert_eq!(restored.segments[0].raw_text, None);
        assert!(!restored.segments[0].user_edited);

        // 화자 이름 변경 및 병합
        assert!(s.rename_speaker("m1", 0, "  나 ").unwrap());
        assert!(s.rename_speaker("m1", 2, "김PM").unwrap());
        assert_eq!(s.merge_speakers("m1", 2, 1).unwrap(), 1);
        let merged = s.conversation("m1").unwrap().unwrap();
        assert_eq!(merged.segments[1].speaker_id, 1);
        assert_eq!(merged.speaker_names.get(&0).map(String::as_str), Some("나"));
        assert_eq!(
            merged.speaker_names.get(&1).map(String::as_str),
            Some("김PM")
        );
        assert!(!merged.speaker_names.contains_key(&2));

        // 날짜 범위·일별 집계 (자정 넘김 포함)
        let mut overnight = conversation("ov", base - 3_600_000);
        overnight.segments[0].start_at = Some(base - 3_600_000);
        overnight.segments[0].end_at = Some(base + 3_600_000);
        s.save_conversation(&overnight).unwrap();
        let found = s.conversations_in_range(base, base + 86_400_000).unwrap();
        assert_eq!(found.len(), 2);
        let stats = s
            .daily_conversation_stats(base, base + 86_400_000, 0)
            .unwrap();
        assert_eq!(stats.iter().map(|b| b.count).sum::<u64>(), 2);
    }

    #[test]
    fn a_version_four_file_is_upgraded() {
        let dir = std::env::temp_dir().join(format!("weft-v4-{}", new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE_NAME);
        {
            let conn = Connection::open(&path).unwrap();
            for sql in &MIGRATIONS[..4] {
                conn.execute_batch(sql).unwrap();
            }
            conn.pragma_update(None, "user_version", 4).unwrap();
            conn.execute(
                "INSERT INTO conversations (id, created_at, title, summary, transcript, duration_ms)
                 VALUES ('c4', 1000, 'v4 제목', '요약', '[]', 0)",
                [],
            )
            .unwrap();
        }
        let s = Store::open(&path).unwrap();
        let c = s.conversation("c4").unwrap().unwrap();
        assert_eq!(c.title, "v4 제목");
        assert!(c.speaker_names.is_empty());
        assert!(s.markers_for("c4").unwrap().is_empty());
        assert!(s.speaker_profiles().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn split_merge_conversations_and_speaker_profiles_work() {
        let s = store();
        let base = 1_782_000_000_000i64;
        let mut c = conversation("s1", base);
        c.segments = vec![
            Segment {
                text: "전반".into(),
                speaker_id: 0,
                start: 0.0,
                end: 10.0,
                is_user: true,
                start_at: Some(base),
                end_at: Some(base + 10_000),
                raw_text: None,
                user_edited: false,
            },
            Segment {
                text: "후반".into(),
                speaker_id: 1,
                start: 20.0,
                end: 30.0,
                is_user: false,
                start_at: Some(base + 20_000),
                end_at: Some(base + 30_000),
                raw_text: None,
                user_edited: false,
            },
        ];
        s.save_conversation(&c).unwrap();
        s.add_marker("s1", base + 25_000, MarkerKind::Bookmark, "후반 메모", base)
            .unwrap();

        assert!(s.split_conversation("s1", base + 15_000, "s2").unwrap());
        assert_eq!(s.conversation("s1").unwrap().unwrap().segments.len(), 1);
        assert_eq!(s.conversation("s2").unwrap().unwrap().segments.len(), 1);
        assert!(s.markers_for("s1").unwrap().is_empty());
        assert_eq!(s.markers_for("s2").unwrap().len(), 1);

        assert!(s.merge_conversations("s1", "s2").unwrap());
        assert_eq!(s.conversation("s1").unwrap().unwrap().segments.len(), 2);
        assert!(s.conversation("s2").unwrap().is_none());
        assert_eq!(s.markers_for("s1").unwrap().len(), 1);

        let prof = crate::diarization::SpeakerProfile {
            id: "sp1".into(),
            name: "김PM".into(),
            embedding: vec![0.1, 0.9, 0.2],
            sample_count: 3,
            updated_at: base,
        };
        s.save_speaker_profile(&prof).unwrap();
        assert_eq!(s.speaker_profiles().unwrap().len(), 1);
        assert!(s.delete_speaker_profile("sp1").unwrap());
        assert!(s.speaker_profiles().unwrap().is_empty());
    }

    #[test]
    fn conversation_summary_preview_and_edit_search() {
        let s = Store::open_in_memory().unwrap();
        let mut empty = conversation("p1", 1_000);
        empty.title = String::new();
        empty.summary = "   ".into();
        let base_seg = empty.segments[0].clone();
        empty.segments = vec![
            Segment {
                text: "   ".into(),
                ..base_seg.clone()
            },
            Segment {
                text: "  첫 유효 전사 문장입니다  ".into(),
                ..base_seg.clone()
            },
            Segment {
                text: "두 번째 문장".into(),
                ..base_seg
            },
        ];
        s.save_conversation(&empty).unwrap();

        let listed = s.conversations("", 10, 0).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].preview, "첫 유효 전사 문장입니다");

        let ranged = s.conversations_in_range(0, 10_000).unwrap();
        assert_eq!(ranged[0].preview, "첫 유효 전사 문장입니다");

        let found = s
            .find_conversations(&[], 0, (i64::MAX, ""), 10, None)
            .unwrap();
        assert_eq!(found[0].0.preview, "첫 유효 전사 문장입니다");

        // 제목·요약을 직접 입력하면 즉시 검색되고 preview는 비워진다.
        s.edit_conversation("p1", "직접 입력 제목", "직접 입력 요약")
            .unwrap();
        let by_title = s.conversations("직접 입력 제목", 10, 0).unwrap();
        assert_eq!(by_title.len(), 1);
        assert_eq!(by_title[0].preview, "");
        let by_summary = s.conversations("직접 입력 요약", 10, 0).unwrap();
        assert_eq!(by_summary.len(), 1);
    }
}
