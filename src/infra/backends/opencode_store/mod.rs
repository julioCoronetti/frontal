mod messages;

use std::path::{Path, PathBuf};

use rusqlite::{params, Connection};
use serde::Deserialize;
use serde_json::Value;

use crate::config::BackendKind;
use crate::core::history::{SessionRecord, StoredMessage, TitleSource};
use crate::infra::sqlite;
use crate::protocol::TokenUsage;

pub use messages::{load_opencode_messages, load_opencode_messages_at};

#[derive(Deserialize, Default)]
struct AssistantPayload {
    #[serde(default)]
    tokens: Option<MessageTokens>,
    #[serde(default)]
    model: Option<MessageModel>,
    #[serde(default)]
    time: Option<MessageTime>,
    #[serde(default)]
    content: Option<Vec<Value>>,
}

impl AssistantPayload {
    fn turn_duration_millis(&self) -> Option<u64> {
        let time = self.time.as_ref()?;
        time.completed
            .or(time.streamed)
            .zip(time.created)
            .map(|(end, start)| end.saturating_sub(start))
            .filter(|millis| *millis > 0)
    }
}

#[derive(Deserialize, Default)]
struct MessageTokens {
    #[serde(default)]
    input: Option<u64>,
    #[serde(default)]
    output: Option<u64>,
    #[serde(default)]
    reasoning: Option<u64>,
    #[serde(default)]
    cache: Option<CacheTokens>,
}

#[derive(Deserialize, Default)]
struct CacheTokens {
    #[serde(default)]
    read: Option<u64>,
}

#[derive(Deserialize, Default)]
struct MessageTime {
    #[serde(default)]
    created: Option<u64>,
    #[serde(default)]
    streamed: Option<u64>,
    #[serde(default)]
    completed: Option<u64>,
}

#[derive(Deserialize, Default)]
struct MessageModel {
    #[serde(default, rename = "providerID")]
    provider_id: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    variant: Option<String>,
}

impl MessageModel {
    fn full_id(&self) -> Option<String> {
        let provider = sanitize_part(self.provider_id.as_deref()?)?;
        let id = sanitize_part(self.id.as_deref()?)?;
        Some(format!("{}/{}", provider, id))
    }
}

pub fn default_path() -> Option<PathBuf> {
    crate::infra::model_catalog::default_path()
}

pub fn normalize_timestamp_secs(raw: i64) -> i64 {
    if raw <= 0 {
        0
    } else if raw > 1_000_000_000_000 {
        raw / 1000
    } else {
        raw
    }
}

pub fn parse_opencode_model_json(raw: &str) -> (Option<String>, Option<String>) {
    let Ok(parsed) = serde_json::from_str::<MessageModel>(raw) else {
        return (None, None);
    };
    let model = parsed.full_id();
    let effort = parsed
        .variant
        .as_deref()
        .and_then(sanitize_part)
        .map(str::to_string);
    (model, effort)
}

pub fn load_usage(session_id: &str) -> Option<(TokenUsage, Option<String>, Option<u64>)> {
    default_path().and_then(|path| load_usage_at(&path, session_id))
}

pub fn load_usage_at(
    path: &Path,
    session_id: &str,
) -> Option<(TokenUsage, Option<String>, Option<u64>)> {
    if !path.is_file() || !session_id.starts_with("ses_") {
        return None;
    }
    let connection = open_readonly(path)?;
    load_usage_from_conn(&connection, session_id)
}

pub(super) fn load_usage_from_conn(
    connection: &Connection,
    session_id: &str,
) -> Option<(TokenUsage, Option<String>, Option<u64>)> {
    if !session_id.starts_with("ses_") {
        return None;
    }
    let mut stmt = connection
        .prepare(
            "SELECT data FROM session_message
             WHERE session_id = ?1 AND type = 'assistant'
             ORDER BY seq DESC",
        )
        .ok()?;
    let mut rows = stmt.query([session_id]).ok()?;
    while let Ok(Some(row)) = rows.next() {
        let Ok(raw) = row.get::<_, String>(0) else {
            continue;
        };
        let Ok(payload) = serde_json::from_str::<AssistantPayload>(&raw) else {
            continue;
        };
        let Some(tokens) = payload.tokens.as_ref() else {
            continue;
        };
        let input = tokens.input.unwrap_or(0);
        let output = tokens.output.unwrap_or(0);
        let reasoning = tokens.reasoning.unwrap_or(0);
        let cache_read = tokens.cache.as_ref().and_then(|c| c.read).unwrap_or(0);
        if input == 0 && output == 0 && reasoning == 0 && cache_read == 0 {
            continue;
        }
        let duration_millis = payload.turn_duration_millis();
        let model = payload.model.and_then(|model| model.full_id());
        return Some((
            TokenUsage {
                input_tokens: input,
                output_tokens: output,
                thinking_tokens: reasoning,
                cache_read_tokens: cache_read,
                total_tokens: 0,
            },
            model,
            duration_millis,
        ));
    }
    None
}

pub fn load_opencode_conversations() -> Vec<SessionRecord> {
    default_path()
        .map(|path| load_opencode_conversations_at(&path))
        .unwrap_or_default()
}

pub fn load_opencode_conversations_at(path: &Path) -> Vec<SessionRecord> {
    let Some(conn) = open_readonly(path) else {
        return Vec::new();
    };
    let mut stmt = match conn.prepare(
        "SELECT id, title, model, COALESCE(time_updated, time_created, 0)
         FROM session_v2
         WHERE parent_id IS NULL
           AND (time_archived IS NULL OR time_archived = 0)
           AND id IS NOT NULL AND id != ''
         ORDER BY COALESCE(time_updated, time_created, 0) DESC
         LIMIT 200",
    ) {
        Ok(stmt) => stmt,
        Err(_) => return Vec::new(),
    };
    let mut records = Vec::new();
    if let Ok(mut rows) = stmt.query([]) {
        while let Ok(Some(row)) = rows.next() {
            let Ok(session_id) = row.get::<_, String>(0) else {
                continue;
            };
            let title: Option<String> = row.get(1).ok().flatten();
            let model_raw: Option<String> = row.get(2).ok().flatten();
            let raw_ts: i64 = row.get(3).unwrap_or(0);
            let final_title = clean_opencode_title(title);
            let (model, effort) = model_raw
                .as_deref()
                .map(parse_opencode_model_json)
                .unwrap_or((None, None));
            let title_source = if final_title.is_some() {
                TitleSource::Semantic
            } else {
                TitleSource::Default
            };
            records.push(SessionRecord {
                id: format!("ext-{}", session_id),
                conversation_id: Some(session_id),
                backend: Some(BackendKind::OpenCode),
                model,
                mode: None,
                effort,
                title: final_title,
                title_source,
                created_at: normalize_timestamp_secs(raw_ts),
            });
        }
    }
    records
}

fn query_session_col<T: rusqlite::types::FromSql>(
    path: &Path,
    session_id: &str,
    sql: &str,
) -> Option<T> {
    if !session_id.starts_with("ses_") {
        return None;
    }
    let conn = open_readonly(path)?;
    query_session_col_from_conn(&conn, session_id, sql)
}

fn query_session_col_from_conn<T: rusqlite::types::FromSql>(
    conn: &Connection,
    session_id: &str,
    sql: &str,
) -> Option<T> {
    if !session_id.starts_with("ses_") {
        return None;
    }
    conn.query_row(sql, params![session_id], |row| row.get(0))
        .ok()
}

pub fn query_opencode_title(session_id: &str) -> Option<String> {
    default_path().and_then(|path| query_opencode_title_at(&path, session_id))
}

pub fn query_opencode_title_at(path: &Path, session_id: &str) -> Option<String> {
    let title: Option<String> = query_session_col(
        path,
        session_id,
        "SELECT title FROM session_v2 WHERE id = ?1",
    )?;
    clean_opencode_title(title)
}

fn query_opencode_title_from_conn(conn: &Connection, session_id: &str) -> Option<String> {
    let title: Option<String> = query_session_col_from_conn(
        conn,
        session_id,
        "SELECT title FROM session_v2 WHERE id = ?1",
    )?;
    clean_opencode_title(title)
}

fn clean_opencode_title(raw: Option<String>) -> Option<String> {
    raw.as_deref()
        .map(str::trim)
        .filter(|t| {
            !t.is_empty()
                && !t.eq_ignore_ascii_case("new session")
                && !t.starts_with("New session - ")
                && !t.eq_ignore_ascii_case("untitled")
        })
        .map(str::to_string)
}

pub fn query_opencode_timestamp(session_id: &str) -> Option<i64> {
    default_path().and_then(|path| query_opencode_timestamp_at(&path, session_id))
}

pub fn query_opencode_timestamp_at(path: &Path, session_id: &str) -> Option<i64> {
    let raw_ts: i64 = query_session_col(
        path,
        session_id,
        "SELECT COALESCE(time_updated, time_created, 0) FROM session_v2 WHERE id = ?1",
    )?;
    let normalized = normalize_timestamp_secs(raw_ts);
    (normalized > 0).then_some(normalized)
}

fn query_opencode_timestamp_from_conn(conn: &Connection, session_id: &str) -> Option<i64> {
    let raw_ts: i64 = query_session_col_from_conn(
        conn,
        session_id,
        "SELECT COALESCE(time_updated, time_created, 0) FROM session_v2 WHERE id = ?1",
    )?;
    let normalized = normalize_timestamp_secs(raw_ts);
    (normalized > 0).then_some(normalized)
}

pub fn query_opencode_summary_at(path: &Path, session_id: &str) -> (Option<String>, i64) {
    let Some(conn) = open_readonly(path) else {
        return (None, 0);
    };
    let title = query_opencode_title_from_conn(&conn, session_id);
    let ts = query_opencode_timestamp_from_conn(&conn, session_id).unwrap_or(0);
    (title, ts)
}

pub fn query_opencode_model(session_id: &str) -> (Option<String>, Option<String>) {
    default_path()
        .map(|path| query_opencode_model_at(&path, session_id))
        .unwrap_or((None, None))
}

pub fn query_opencode_model_at(path: &Path, session_id: &str) -> (Option<String>, Option<String>) {
    let raw: Option<String> = query_session_col(
        path,
        session_id,
        "SELECT model FROM session_v2 WHERE id = ?1",
    )
    .flatten();
    raw.as_deref()
        .map(parse_opencode_model_json)
        .unwrap_or((None, None))
}

fn query_opencode_model_from_conn(
    conn: &Connection,
    session_id: &str,
) -> (Option<String>, Option<String>) {
    let raw: Option<String> = query_session_col_from_conn(
        conn,
        session_id,
        "SELECT model FROM session_v2 WHERE id = ?1",
    )
    .flatten();
    raw.as_deref()
        .map(parse_opencode_model_json)
        .unwrap_or((None, None))
}

#[derive(Default)]
pub(crate) struct OpenCodeHydration {
    pub messages: Vec<StoredMessage>,
    pub title: Option<String>,
    pub usage: Option<(TokenUsage, Option<String>, Option<u64>)>,
    pub model: (Option<String>, Option<String>),
}

pub(crate) fn load_opencode_hydration(session_id: &str, load_messages: bool) -> OpenCodeHydration {
    let Some(path) = default_path() else {
        return OpenCodeHydration::default();
    };
    load_opencode_hydration_at(&path, session_id, load_messages)
}

pub(crate) fn load_opencode_hydration_at(
    path: &Path,
    session_id: &str,
    load_messages: bool,
) -> OpenCodeHydration {
    if !session_id.starts_with("ses_") {
        return OpenCodeHydration::default();
    }
    let Some(conn) = open_readonly(path) else {
        return OpenCodeHydration::default();
    };
    let messages = if load_messages {
        messages::load_opencode_messages_from_conn(&conn, session_id)
    } else {
        Vec::new()
    };
    let title = query_opencode_title_from_conn(&conn, session_id);
    let usage = load_usage_from_conn(&conn, session_id);
    let model = query_opencode_model_from_conn(&conn, session_id);
    OpenCodeHydration {
        messages,
        title,
        usage,
        model,
    }
}

fn open_readonly(path: &Path) -> Option<Connection> {
    sqlite::open_readonly(path)
}

fn sanitize_part(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        None
    } else {
        Some(trimmed)
    }
}
