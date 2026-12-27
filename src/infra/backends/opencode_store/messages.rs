use std::collections::HashMap;
use std::path::Path;

use rusqlite::{params, Connection};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::core::history::StoredMessage;
use crate::protocol::fnv1a_64;

use super::{default_path, open_readonly, AssistantPayload, MessageModel};

#[derive(Deserialize, Default)]
struct UserPayload {
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    content: Option<Vec<Value>>,
}

struct RawSessionPart {
    part_type: String,
    call_id: Option<String>,
    data: String,
}

pub fn load_opencode_messages(session_id: &str) -> Vec<StoredMessage> {
    default_path()
        .map(|path| load_opencode_messages_at(&path, session_id))
        .unwrap_or_default()
}

pub fn load_opencode_messages_at(path: &Path, session_id: &str) -> Vec<StoredMessage> {
    if !session_id.starts_with("ses_") {
        return Vec::new();
    }
    let Some(conn) = open_readonly(path) else {
        return Vec::new();
    };
    load_opencode_messages_from_conn(&conn, session_id)
}

pub(super) fn load_opencode_messages_from_conn(
    conn: &Connection,
    session_id: &str,
) -> Vec<StoredMessage> {
    if !session_id.starts_with("ses_") {
        return Vec::new();
    }
    let parts_by_message = load_session_parts(conn, session_id);
    let mut stmt = match conn.prepare(
        "SELECT id, type, data FROM session_message
         WHERE session_id = ?1
         ORDER BY seq ASC",
    ) {
        Ok(stmt) => stmt,
        Err(_) => return Vec::new(),
    };
    let mut messages = Vec::new();
    let mut pending_trailing_meta: Option<String> = None;
    if let Ok(mut rows) = stmt.query(params![session_id]) {
        while let Ok(Some(row)) = rows.next() {
            let Ok(message_id) = row.get::<_, String>(0) else {
                continue;
            };
            let Ok(kind) = row.get::<_, String>(1) else {
                continue;
            };
            let Ok(raw_data) = row.get::<_, String>(2) else {
                continue;
            };
            let external_parts = parts_by_message.get(&message_id).map(Vec::as_slice);
            match kind.as_str() {
                "user" => {
                    if let Some(meta) = pending_trailing_meta.take() {
                        messages.push(meta_only_assistant(meta));
                    }
                    if let Some(text) = extract_user_text(&raw_data)
                        .or_else(|| extract_user_parts_text(external_parts))
                    {
                        messages.push(text_message("user", text));
                    }
                }
                "assistant" => {
                    append_assistant_messages(
                        &raw_data,
                        external_parts,
                        &mut messages,
                        &mut pending_trailing_meta,
                    );
                }
                _ => {}
            }
        }
    }
    if let Some(meta) = pending_trailing_meta.take() {
        messages.push(meta_only_assistant(meta));
    }
    messages
}

fn meta_only_assistant(turn_meta: String) -> StoredMessage {
    StoredMessage {
        role: "assistant".to_string(),
        content: String::new(),
        tool_name: None,
        tool_args: None,
        step_index: None,
        turn_meta: Some(turn_meta),
    }
}

fn load_session_parts(conn: &Connection, session_id: &str) -> HashMap<String, Vec<RawSessionPart>> {
    let mut stmt = match conn.prepare(
        "SELECT message_id, type, call_id, data
         FROM session_part
         WHERE session_id = ?1
         ORDER BY message_id ASC, ordinal ASC, time_created ASC",
    ) {
        Ok(stmt) => stmt,
        Err(_) => return HashMap::new(),
    };
    let mut parts_by_message: HashMap<String, Vec<RawSessionPart>> = HashMap::new();
    if let Ok(mut rows) = stmt.query(params![session_id]) {
        while let Ok(Some(row)) = rows.next() {
            let Ok(message_id) = row.get::<_, String>(0) else {
                continue;
            };
            let part_type = row
                .get::<_, Option<String>>(1)
                .ok()
                .flatten()
                .unwrap_or_default();
            let call_id: Option<String> = row.get(2).ok().flatten();
            let Ok(data) = row.get::<_, String>(3) else {
                continue;
            };
            parts_by_message
                .entry(message_id)
                .or_default()
                .push(RawSessionPart {
                    part_type,
                    call_id,
                    data,
                });
        }
    }
    parts_by_message
}

fn extract_user_text(raw: &str) -> Option<String> {
    let payload: UserPayload = serde_json::from_str(raw).ok()?;
    if let Some(text) = non_empty_str(payload.text.as_deref()) {
        return Some(text.to_string());
    }
    let parts: Vec<&str> = payload
        .content
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .filter_map(|item| non_empty_str(item.get("text").and_then(Value::as_str)))
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

fn is_synthetic_or_ignored(value: &Value) -> bool {
    value
        .get("synthetic")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || value
            .get("ignored")
            .and_then(Value::as_bool)
            .unwrap_or(false)
}

fn extract_user_parts_text(parts: Option<&[RawSessionPart]>) -> Option<String> {
    let parts = parts?;
    let mut texts = Vec::new();
    for raw_part in parts {
        let Ok(value) = serde_json::from_str::<Value>(&raw_part.data) else {
            continue;
        };
        if is_synthetic_or_ignored(&value) {
            continue;
        }
        if resolved_part_type(Some(raw_part.part_type.as_str()), &value) == "text" {
            if let Some(text) = non_empty_str(value.get("text").and_then(Value::as_str)) {
                texts.push(text.to_string());
            }
        }
    }
    (!texts.is_empty()).then(|| texts.join("\n"))
}

fn append_assistant_messages(
    raw: &str,
    external_parts: Option<&[RawSessionPart]>,
    out: &mut Vec<StoredMessage>,
    pending_trailing_meta: &mut Option<String>,
) {
    let payload = serde_json::from_str::<AssistantPayload>(raw).unwrap_or_default();
    let model = payload
        .model
        .as_ref()
        .and_then(MessageModel::full_id)
        .unwrap_or_default();
    let duration_seconds = payload.turn_duration_millis().map(|ms| ms as f64 / 1000.0);
    let output_tokens = payload
        .tokens
        .as_ref()
        .and_then(|t| t.output)
        .filter(|count| *count > 0);
    let turn_meta_json = (!model.is_empty() || output_tokens.is_some()).then(|| {
        json!({
            "mode": "auto",
            "model": model,
            "duration_seconds": duration_seconds,
            "output_tokens": output_tokens,
        })
        .to_string()
    });

    let start_len = out.len();
    let mut last_assistant_idx: Option<usize> = None;
    let mut produced_from_parts = 0usize;
    if let Some(parts) = external_parts {
        for raw_part in parts {
            let Ok(value) = serde_json::from_str::<Value>(&raw_part.data) else {
                continue;
            };
            let part_type = resolved_part_type(Some(raw_part.part_type.as_str()), &value);
            if append_part(
                part_type,
                raw_part.call_id.as_deref(),
                &value,
                out,
                &mut last_assistant_idx,
            ) {
                produced_from_parts += 1;
            }
        }
    }

    if produced_from_parts == 0 {
        for part in payload.content.as_deref().unwrap_or(&[]) {
            let part_type = resolved_part_type(None, part);
            append_part(part_type, None, part, out, &mut last_assistant_idx);
        }
    }

    if out.len() > start_len {
        *pending_trailing_meta = None;
        if let Some(meta) = turn_meta_json {
            if let Some(idx) = last_assistant_idx.filter(|&i| i + 1 == out.len()) {
                out[idx].turn_meta = Some(meta);
            } else {
                *pending_trailing_meta = Some(meta);
            }
        }
    }
}

fn append_part(
    part_type: &str,
    call_id_override: Option<&str>,
    part: &Value,
    out: &mut Vec<StoredMessage>,
    last_assistant_idx: &mut Option<usize>,
) -> bool {
    if is_synthetic_or_ignored(part) {
        return false;
    }
    match part_type {
        "reasoning" | "thought" => {
            let text = part
                .get("text")
                .and_then(Value::as_str)
                .filter(|t| !t.trim().is_empty())
                .or_else(|| {
                    part.get("reasoning")
                        .and_then(Value::as_str)
                        .filter(|t| !t.trim().is_empty())
                });
            if let Some(text) = text {
                out.push(text_message("thought", text.to_string()));
                return true;
            }
            false
        }
        "tool" | "tool_use" => {
            let tool_name = non_empty_str(part.get("name").and_then(Value::as_str))
                .or_else(|| non_empty_str(part.get("tool").and_then(Value::as_str)))
                .unwrap_or("tool")
                .to_string();
            let step_index = non_empty_str(call_id_override)
                .or_else(|| non_empty_str(part.get("callID").and_then(Value::as_str)))
                .or_else(|| non_empty_str(part.get("call_id").and_then(Value::as_str)))
                .or_else(|| non_empty_str(part.get("id").and_then(Value::as_str)))
                .map(fnv1a_64);
            let state = part.get("state");
            let tool_args = state
                .and_then(|s| s.get("input"))
                .filter(|v| !v.is_null())
                .or_else(|| part.get("input").filter(|v| !v.is_null()))
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                });
            let output = state
                .map(extract_tool_output)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| extract_tool_output(part));
            out.push(StoredMessage {
                role: "tool".to_string(),
                content: output,
                tool_name: Some(tool_name),
                tool_args,
                step_index,
                turn_meta: None,
            });
            true
        }
        "text" => {
            if let Some(text) = part
                .get("text")
                .and_then(Value::as_str)
                .filter(|t| !t.trim().is_empty())
            {
                out.push(text_message("assistant", text.to_string()));
                *last_assistant_idx = Some(out.len() - 1);
                return true;
            }
            false
        }
        _ => false,
    }
}

fn resolved_part_type<'a>(row_type: Option<&'a str>, part: &'a Value) -> &'a str {
    non_empty_str(row_type)
        .or_else(|| non_empty_str(part.get("type").and_then(Value::as_str)))
        .unwrap_or("")
}

fn non_empty_str(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

fn extract_tool_output(state: &Value) -> String {
    if let Some(output) = state.get("output") {
        let s = match output {
            Value::String(text) => text.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        };
        if !s.trim().is_empty() {
            return s;
        }
    }
    if let Some(items) = state.get("content").and_then(Value::as_array) {
        let texts: Vec<&str> = items
            .iter()
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .collect();
        if !texts.is_empty() {
            return texts.join("\n");
        }
    }
    if let Some(err) = state.get("error").and_then(Value::as_str) {
        if !err.trim().is_empty() {
            return err.to_string();
        }
    }
    String::new()
}

fn text_message(role: &str, content: String) -> StoredMessage {
    StoredMessage {
        role: role.to_string(),
        content,
        tool_name: None,
        tool_args: None,
        step_index: None,
        turn_meta: None,
    }
}
