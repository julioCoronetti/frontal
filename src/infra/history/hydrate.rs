use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::time::Duration;

use rusqlite::{params, Connection, OpenFlags};

use super::{
    messages, telemetry, transcript, StoredMessage, TelemetrySnapshot, TitleSource, TranscriptBlock,
};
use crate::core::backend::BackendKind;
use crate::infra::backends::BackendRegistry;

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
    let conn = db_path
        .filter(|path| path.is_file())
        .and_then(|path| Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok())
        .inspect(|c| {
            let _ = c.busy_timeout(Duration::from_millis(300));
        });
    let backend = resolve_backend_from_conn(conn.as_ref(), conv_id);
    let local = conn
        .as_ref()
        .and_then(|c| telemetry::load_from_conn(c, conv_id));
    let fallback = BackendRegistry::load_external_telemetry(backend, conv_id);
    BackendRegistry::merge_telemetry(backend, local, fallback)
}

pub fn conversation_title(conv_id: &str, db_path: Option<&Path>) -> Option<String> {
    let conn = db_path
        .filter(|path| path.is_file())
        .and_then(|path| Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok())
        .inspect(|c| {
            let _ = c.busy_timeout(Duration::from_millis(300));
        });
    let backend = resolve_backend_from_conn(conn.as_ref(), conv_id);
    let external = BackendRegistry::external_title(backend, conv_id).map(|(title, _)| title);
    external.or_else(|| {
        conn.as_ref().and_then(|c| {
            messages::conversation_title_from_conn(c, conv_id)
                .ok()
                .flatten()
        })
    })
}

pub fn load_transcript_blocks_and_usage(
    conv_id: &str,
) -> (Vec<TranscriptBlock>, Option<TelemetrySnapshot>) {
    let Some(path) = super::transcript_path_for_conversation(conv_id) else {
        return (Vec::new(), None);
    };
    let Ok(file) = File::open(&path) else {
        return (Vec::new(), None);
    };
    transcript::parse_transcript_all(BufReader::new(file))
}

pub fn load_hydration_data(conv_id: &str, db_path: Option<&Path>) -> HydrationData {
    let conn = db_path
        .filter(|path| path.is_file())
        .and_then(|path| Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok())
        .inspect(|c| {
            let _ = c.busy_timeout(Duration::from_millis(300));
        });
    load_hydration_data_with_conn(conn.as_ref(), conv_id)
}

pub(super) fn load_hydration_data_with_conn(
    conn: Option<&Connection>,
    conv_id: &str,
) -> HydrationData {
    let backend = resolve_backend_from_conn(conn, conv_id);
    let ext = BackendRegistry::load_external_hydration(backend, conv_id, true);

    let stored_messages = if ext.blocks.is_empty() {
        let local_messages = conn
            .and_then(|c| messages::conversation_messages_from_conn(c, conv_id).ok())
            .unwrap_or_default();
        if ext.messages.len() > local_messages.len() {
            ext.messages
        } else {
            local_messages
        }
    } else {
        Vec::new()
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
