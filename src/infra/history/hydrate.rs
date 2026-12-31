use std::path::Path;

use rusqlite::{params, Connection};

use super::{messages, telemetry, StoredMessage, TelemetrySnapshot, TitleSource, TranscriptBlock};
use crate::core::backend::BackendKind;
use crate::infra::backends::BackendRegistry;
use crate::infra::sqlite;

pub struct HydrationData {
    pub blocks: Vec<TranscriptBlock>,
    pub stored_messages: Vec<StoredMessage>,
    pub title: Option<String>,
    pub is_custom_title: bool,
    pub title_source: TitleSource,
    pub effort: Option<String>,
    pub telemetry: Option<TelemetrySnapshot>,
}

fn resolve_backend_from_conn(conn: Option<&Connection>, conv_id: &str) -> BackendKind {
    let stored = conn.and_then(|c| {
        c.query_row(
            "SELECT backend FROM sessions
             WHERE (conversation_id = ?1 OR id = ?1)
               AND backend IS NOT NULL AND TRIM(backend) != ''
             LIMIT 1",
            params![conv_id],
            |row| row.get::<_, String>(0),
        )
        .ok()
        .map(|b| BackendKind::parse(&b))
    });
    BackendRegistry::infer_backend_for_conversation(Some(conv_id), stored)
}

pub fn resolve_session_telemetry(
    conv_id: &str,
    db_path: Option<&Path>,
) -> Option<TelemetrySnapshot> {
    let conn = db_path.and_then(sqlite::open_readonly);
    let backend = resolve_backend_from_conn(conn.as_ref(), conv_id);
    let local = conn
        .as_ref()
        .and_then(|c| telemetry::load_from_conn(c, conv_id));
    let fallback = BackendRegistry::load_external_telemetry(backend, conv_id);
    BackendRegistry::merge_telemetry(backend, local, fallback)
}

pub fn conversation_title(conv_id: &str, db_path: Option<&Path>) -> Option<String> {
    let conn = db_path.and_then(sqlite::open_readonly);
    let is_custom = conn
        .as_ref()
        .and_then(|c| messages::is_custom_title_from_conn(c, conv_id).ok())
        .unwrap_or(false);
    let local = conn.as_ref().and_then(|c| {
        messages::conversation_title_from_conn(c, conv_id)
            .ok()
            .flatten()
    });
    if is_custom {
        if let Some(title) = local {
            return Some(title);
        }
    }
    let backend = resolve_backend_from_conn(conn.as_ref(), conv_id);
    BackendRegistry::external_title(backend, conv_id)
        .map(|(title, _)| title)
        .or(local)
}

pub fn load_hydration_data(conv_id: &str, db_path: Option<&Path>) -> HydrationData {
    let conn = db_path.and_then(sqlite::open_readonly);
    load_hydration_data_with_conn(conn.as_ref(), conv_id)
}

pub(super) fn load_hydration_data_with_conn(
    conn: Option<&Connection>,
    conv_id: &str,
) -> HydrationData {
    let backend = resolve_backend_from_conn(conn, conv_id);
    let ext = BackendRegistry::load_external_hydration(backend, conv_id, true);

    let local_messages = conn
        .and_then(|c| messages::conversation_messages_from_conn(c, conv_id).ok())
        .unwrap_or_default();
    let stored_messages = if ext.blocks.is_empty() {
        select_stored_messages(ext.messages, local_messages)
    } else {
        local_messages
    };

    let is_custom_title = conn
        .and_then(|c| messages::is_custom_title_from_conn(c, conv_id).ok())
        .unwrap_or(false);
    let local_title = conn.and_then(|c| {
        messages::conversation_title_from_conn(c, conv_id)
            .ok()
            .flatten()
    });
    let (title, title_source) = if is_custom_title {
        let t = local_title.or_else(|| ext.title.map(|(title, _)| title));
        (t, TitleSource::Custom)
    } else if let Some((t, src)) = ext.title {
        (Some(t), src)
    } else {
        let src = if local_title.is_some() {
            TitleSource::Provisional
        } else {
            TitleSource::Default
        };
        (local_title, src)
    };

    let local_telemetry = conn.and_then(|c| telemetry::load_from_conn(c, conv_id));
    let mut telemetry = BackendRegistry::merge_telemetry(backend, local_telemetry, ext.telemetry);

    if let Some(ext_model) = ext.model {
        if let Some(ref mut snap) = telemetry {
            if snap
                .model
                .as_deref()
                .map(|m| m.trim().is_empty())
                .unwrap_or(true)
            {
                snap.model = Some(ext_model);
            }
        } else {
            telemetry = Some(TelemetrySnapshot {
                model: Some(ext_model),
                ..Default::default()
            });
        }
    }

    HydrationData {
        blocks: ext.blocks,
        stored_messages,
        title,
        is_custom_title,
        title_source,
        effort: ext.effort,
        telemetry,
    }
}

fn completeness_tier(messages: &[StoredMessage]) -> u8 {
    if messages.is_empty() {
        return 0;
    }
    let mut tier = 1;
    for msg in messages {
        match msg.role.as_str() {
            "assistant" if !msg.content.trim().is_empty() => return 3,
            "thought" | "tool" => tier = 2,
            _ => {}
        }
    }
    tier
}

fn substantive_count(messages: &[StoredMessage]) -> usize {
    messages
        .iter()
        .filter(|msg| !(msg.role == "assistant" && msg.content.trim().is_empty()))
        .count()
}

fn select_stored_messages(
    ext_messages: Vec<StoredMessage>,
    local_messages: Vec<StoredMessage>,
) -> Vec<StoredMessage> {
    let ext_tier = completeness_tier(&ext_messages);
    let local_tier = completeness_tier(&local_messages);
    if ext_tier > local_tier {
        ext_messages
    } else if local_tier > ext_tier {
        local_messages
    } else if substantive_count(&ext_messages) > substantive_count(&local_messages) {
        ext_messages
    } else {
        local_messages
    }
}
