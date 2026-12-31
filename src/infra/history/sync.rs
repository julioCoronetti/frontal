use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::mpsc::Sender;
use std::sync::{Arc, RwLock};

use rusqlite::{params, Connection};

use super::external::{
    apply_pinned_titles, collect_known_models, load_external_conversations, upsert_external_session,
};
use super::sessions::normalize_title_source;
use super::{infer_backend, SessionRecord, SessionRecordExt, TitleSource};

pub(super) fn load_pinned_titles(conn: &Connection) -> HashMap<String, String> {
    let Ok(mut stmt) = conn.prepare(
        "SELECT conversation_id, title FROM sessions
         WHERE custom_title != 0 AND conversation_id IS NOT NULL AND title IS NOT NULL",
    ) else {
        return HashMap::new();
    };
    stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })
    .map(|rows| rows.flatten().collect())
    .unwrap_or_default()
}

struct ExistingSessionRow {
    id: String,
    conversation_id: Option<String>,
    backend: Option<String>,
    model: Option<String>,
    mode: Option<String>,
    effort: Option<String>,
    title: Option<String>,
    title_source: i64,
    custom_title: i64,
    created_at: i64,
}

pub(super) fn handle_record_session(
    conn: &Connection,
    mut record: SessionRecord,
    pinned_titles: &mut HashMap<String, String>,
    agent_db_path: Option<&Path>,
    opencode_db_path: Option<&Path>,
) {
    if record.id.trim().is_empty() {
        return;
    }
    if conn.execute_batch("BEGIN IMMEDIATE;").is_err() {
        return;
    }

    let existing_row: Option<ExistingSessionRow> = conn
        .query_row(
            "SELECT id, conversation_id, backend, model, mode, effort, title, title_source, custom_title, created_at
             FROM sessions
             WHERE id = ?1 OR (?2 IS NOT NULL AND ?2 != '' AND conversation_id = ?2)
             ORDER BY (id = ?1) DESC, created_at DESC
             LIMIT 1",
            params![record.id, record.conversation_id],
            |row| {
                Ok(ExistingSessionRow {
                    id: row.get(0)?,
                    conversation_id: row.get(1)?,
                    backend: row.get(2)?,
                    model: row.get(3)?,
                    mode: row.get(4)?,
                    effort: row.get(5)?,
                    title: row.get(6)?,
                    title_source: row.get(7)?,
                    custom_title: row.get(8)?,
                    created_at: row.get(9)?,
                })
            },
        )
        .ok();

    let mut is_custom = record.title_source == TitleSource::Custom;
    record.title_source = normalize_title_source(&record.title, record.title_source);
    let mut existing_created_at = 0i64;

    if let Some(ex) = existing_row {
        record.id = ex.id;
        if record.conversation_id.is_none() {
            record.conversation_id = ex.conversation_id;
        }
        if record.backend.is_none() {
            record.backend = ex
                .backend
                .as_deref()
                .map(str::trim)
                .filter(|b| !b.is_empty())
                .map(crate::config::BackendKind::parse);
        }
        if record.model.is_none() {
            record.model = ex.model;
        }
        if record.mode.is_none() {
            record.mode = ex.mode;
        }
        if record.effort.is_none() {
            record.effort = ex.effort;
        }
        let ex_src = if ex.custom_title != 0 {
            TitleSource::Custom
        } else {
            normalize_title_source(&ex.title, TitleSource::from_i64(ex.title_source))
        };
        if ex_src == TitleSource::Custom {
            is_custom = true;
            if record.title_source != TitleSource::Custom || record.title.is_none() {
                record.title = ex.title;
                record.title_source = TitleSource::Custom;
            }
        } else if !is_custom
            && ex.title.is_some()
            && (!record.title_source.can_override(ex_src)
                || ex_src == record.title_source
                || record.title.is_none())
        {
            record.title = ex.title;
            record.title_source = ex_src;
        }
        existing_created_at = ex.created_at;
    }

    if let Some(ref cid) = record.conversation_id {
        if !cid.trim().is_empty() {
            if let Some(pinned) = pinned_titles
                .get(cid)
                .cloned()
                .or_else(|| pinned_titles.remove(&record.id))
            {
                pinned_titles.insert(cid.clone(), pinned.clone());
                is_custom = true;
                record.title = Some(pinned);
            } else if is_custom {
                if let Some(ref t) = record.title {
                    if !t.trim().is_empty() {
                        pinned_titles.insert(cid.clone(), t.clone());
                    }
                }
            }
            if record.created_at <= 0 {
                let backend = record.effective_backend();
                let external_ts = crate::infra::backends::BackendRegistry::external_timestamp_at(
                    backend,
                    cid,
                    crate::infra::backends::ExternalStoragePaths {
                        agent_db: agent_db_path,
                        opencode_db: opencode_db_path,
                    },
                );
                if let Some(ts) = external_ts {
                    record.created_at = ts;
                }
            }
            if conn
                .execute(
                    "DELETE FROM sessions WHERE conversation_id = ?1 AND id != ?2",
                    params![cid, record.id],
                )
                .is_err()
            {
                let _ = conn.execute_batch("ROLLBACK;");
                return;
            }
        }
    }

    if record.created_at <= 0 && existing_created_at > 0 {
        record.created_at = existing_created_at;
    }
    if record.created_at <= 0 {
        record.created_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
    }
    let title_source = if is_custom {
        TitleSource::Custom
    } else {
        normalize_title_source(&record.title, record.title_source)
    };
    let backend = Some(record.effective_backend().as_str().to_string());
    let custom_flag = i64::from(is_custom);
    let upsert_res = conn.execute(
        "INSERT INTO sessions (id, conversation_id, backend, model, mode, effort, title, title_source, custom_title, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT(id) DO UPDATE SET
             conversation_id = COALESCE(excluded.conversation_id, sessions.conversation_id),
             backend = COALESCE(excluded.backend, sessions.backend),
             model = COALESCE(excluded.model, sessions.model),
             mode = COALESCE(excluded.mode, sessions.mode),
             effort = COALESCE(excluded.effort, sessions.effort),
             title = CASE
                 WHEN excluded.custom_title != 0 AND excluded.title IS NOT NULL THEN excluded.title
                 WHEN sessions.custom_title != 0 THEN sessions.title
                 WHEN excluded.title IS NOT NULL AND excluded.title_source >= sessions.title_source THEN excluded.title
                 ELSE COALESCE(sessions.title, excluded.title)
             END,
             title_source = MAX(sessions.title_source, excluded.title_source),
             custom_title = MAX(sessions.custom_title, excluded.custom_title),
             created_at = CASE
                 WHEN excluded.created_at > 0 THEN excluded.created_at
                 ELSE sessions.created_at
             END",
        params![
            record.id,
            record.conversation_id,
            backend,
            record.model,
            record.mode,
            record.effort,
            record.title,
            title_source.as_i64(),
            custom_flag,
            record.created_at,
        ],
    );
    if upsert_res.is_err() || conn.execute_batch("COMMIT;").is_err() {
        let _ = conn.execute_batch("ROLLBACK;");
    }
}

pub(super) struct RefreshAgentCtx<'a> {
    pub(super) conn: &'a Connection,
    pub(super) pinned_titles: &'a HashMap<String, String>,
    pub(super) deleted_ids: &'a HashSet<String>,
    pub(super) agent_db_path: Option<&'a Path>,
    pub(super) opencode_db_path: Option<&'a Path>,
    pub(super) agent_cache: &'a Arc<RwLock<Vec<SessionRecord>>>,
    pub(super) agent_updates_tx: &'a Sender<(String, String)>,
    pub(super) probed_empty: &'a mut HashSet<String>,
}

pub(super) fn handle_refresh_agent(ctx: RefreshAgentCtx<'_>, maybe_cid: Option<String>) {
    let RefreshAgentCtx {
        conn,
        pinned_titles,
        deleted_ids,
        agent_db_path,
        opencode_db_path,
        agent_cache,
        agent_updates_tx,
        probed_empty,
    } = ctx;
    match maybe_cid {
        Some(raw_cid) => {
            let cid = raw_cid.strip_prefix("ext-").unwrap_or(&raw_cid).to_string();
            if cid.is_empty()
                || super::sessions::is_deleted_key(deleted_ids, &raw_cid)
                || super::sessions::is_deleted_key(deleted_ids, &cid)
            {
                return;
            }
            let pinned = pinned_titles.get(&cid).cloned();
            let stored_backend = conn
                .query_row(
                    "SELECT backend FROM sessions
                     WHERE (conversation_id = ?1 OR id = ?1)
                       AND backend IS NOT NULL AND TRIM(backend) != ''
                     LIMIT 1",
                    params![cid],
                    |row| row.get::<_, String>(0),
                )
                .ok()
                .map(|b| crate::core::backend::BackendKind::parse(&b));
            let backend = crate::infra::backends::BackendRegistry::infer_backend_for_conversation(
                Some(&cid),
                stored_backend,
            );
            let Some((queried_title, queried_src, ts_opt)) =
                crate::infra::backends::BackendRegistry::external_summary_at(
                    backend,
                    &cid,
                    crate::infra::backends::ExternalStoragePaths {
                        agent_db: agent_db_path,
                        opencode_db: opencode_db_path,
                    },
                )
            else {
                return;
            };
            let (title, title_source, ts) = if pinned.is_some() {
                (None, TitleSource::Custom, ts_opt.unwrap_or(0))
            } else {
                (queried_title, queried_src, ts_opt.unwrap_or(0))
            };
            let cache_title = pinned.clone().or_else(|| title.clone());
            let cache_src = if pinned.is_some() {
                TitleSource::Custom
            } else {
                title_source
            };
            update_cache_record(agent_cache, &cid, cache_title, cache_src, ts);
            if title_source == TitleSource::Semantic {
                if let Some(resolved_title) = title {
                    let _ = conn.execute(
                        "UPDATE sessions SET title = ?1, title_source = 2
                         WHERE (id = ?2 OR conversation_id = ?2)
                           AND custom_title = 0 AND title_source <= 2",
                        params![resolved_title, cid],
                    );
                    let _ = agent_updates_tx.send((cid, resolved_title));
                }
            }
        }
        None => {
            let known_models = collect_known_models(conn, agent_cache);
            let mut records = load_external_conversations(
                agent_db_path,
                opencode_db_path,
                &known_models,
                probed_empty,
            );
            apply_pinned_titles(conn, &mut records, pinned_titles, deleted_ids);
            records.retain(|r| !super::sessions::is_deleted_record(r, deleted_ids));
            if conn.execute_batch("BEGIN IMMEDIATE;").is_ok() {
                let mut db_ok = true;
                for rec in &records {
                    if upsert_external_session(conn, rec).is_err() {
                        db_ok = false;
                        break;
                    }
                }
                if !db_ok || conn.execute_batch("COMMIT;").is_err() {
                    let _ = conn.execute_batch("ROLLBACK;");
                }
            }
            if let Ok(mut guard) = agent_cache.write() {
                *guard = records;
            }
        }
    }
}

pub(super) fn update_cache_record(
    agent_cache: &Arc<RwLock<Vec<SessionRecord>>>,
    conv_id: &str,
    title: Option<String>,
    title_source: TitleSource,
    ts: i64,
) {
    if let Ok(mut guard) = agent_cache.write() {
        if let Some(existing) = guard
            .iter_mut()
            .find(|s| s.conversation_id.as_deref() == Some(conv_id))
        {
            if title_source >= existing.title_source {
                if let Some(t) = title {
                    existing.title = Some(t);
                    existing.title_source = title_source;
                }
            }
            if ts > 0 {
                existing.created_at = ts;
            }
        } else {
            guard.push(SessionRecord {
                id: format!("ext-{}", conv_id),
                conversation_id: Some(conv_id.to_string()),
                backend: Some(infer_backend(Some(conv_id), None)),
                model: None,
                mode: None,
                effort: None,
                title,
                title_source,
                created_at: ts,
            });
        }
    }
}
