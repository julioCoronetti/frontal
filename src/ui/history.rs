use std::io::BufRead;
use std::path::Path;

use crate::infra::history::{
    load_hydration_data, load_transcript_blocks_and_usage, parse_transcript_reader,
    HydrationClient, HydrationData, StoredMessage, TelemetrySnapshot, TitleSource, TranscriptBlock,
};
use crate::ui::cache::{RenderCache, TurnMeta};

pub struct HydratedSession {
    pub hydrated: bool,
    pub cache: RenderCache,
    pub title: Option<String>,
    pub is_custom_title: bool,
    pub title_source: TitleSource,
    pub effort: Option<String>,
    pub telemetry: Option<TelemetrySnapshot>,
}

pub fn hydrate_session_from_data(data: HydrationData) -> HydratedSession {
    let mut cache = RenderCache::new();
    let hydrated = if !data.blocks.is_empty() {
        push_transcript_blocks(data.blocks, &data.stored_messages, &mut cache) > 0
    } else if !data.stored_messages.is_empty() {
        hydrate_stored_messages(&data.stored_messages, &mut cache);
        true
    } else {
        false
    };
    HydratedSession {
        hydrated,
        cache,
        title: data.title,
        is_custom_title: data.is_custom_title,
        title_source: data.title_source,
        effort: data.effort,
        telemetry: data.telemetry,
    }
}

pub fn hydrate_session_with_client(conv_id: &str, client: &HydrationClient) -> HydratedSession {
    hydrate_session_from_data(client.load(conv_id))
}

pub fn hydrate_session_blocking(conv_id: &str, db_path: Option<&Path>) -> HydratedSession {
    hydrate_session_from_data(load_hydration_data(conv_id, db_path))
}

pub(crate) fn backfill_last_assistant_turn_meta(
    cache: &mut RenderCache,
    snapshot: &TelemetrySnapshot,
    fallback_model: Option<String>,
    default_mode: &str,
    default_model: &str,
) {
    let blocks = cache.blocks();
    let last_turn_start = blocks
        .iter()
        .rposition(|block| matches!(block.kind, crate::ui::cache::BlockKind::User))
        .map(|idx| idx + 1)
        .unwrap_or(0);
    let last_turn_blocks = &blocks[last_turn_start..];
    let last_block_is_assistant = last_turn_blocks
        .last()
        .is_some_and(|block| matches!(block.kind, crate::ui::cache::BlockKind::Assistant));
    let snap_duration = snapshot
        .duration_millis
        .map(|millis| millis as f64 / 1000.0);
    let snap_output = (snapshot.last.output_tokens > 0).then_some(snapshot.last.output_tokens);
    if last_block_is_assistant {
        if let Some(mut meta) = last_turn_blocks
            .last()
            .and_then(|block| block.turn_meta.clone())
        {
            let mut updated = false;
            if meta.duration_seconds.is_none() && snap_duration.is_some() {
                meta.duration_seconds = snap_duration;
                updated = true;
            }
            if meta.output_tokens.unwrap_or(0) == 0 && snap_output.is_some() {
                meta.output_tokens = snap_output;
                updated = true;
            }
            if meta.model.trim().is_empty() {
                if let Some(model) = fallback_model {
                    meta.model = model;
                    updated = true;
                }
            }
            if updated {
                cache.set_last_assistant_turn_meta(meta);
            }
        } else if snapshot.turns > 0 || snapshot.last.output_tokens > 0 {
            let model = fallback_model.unwrap_or_else(|| default_model.to_string());
            cache.set_last_assistant_turn_meta(TurnMeta {
                mode: default_mode.to_string(),
                model,
                duration_seconds: snap_duration,
                output_tokens: snap_output,
            });
        }
    } else if !last_turn_blocks.is_empty()
        && (snapshot.turns > 0 || snapshot.last.output_tokens > 0)
    {
        let model = fallback_model.unwrap_or_else(|| default_model.to_string());
        cache.push_historical_assistant_message_with_meta(
            "",
            Some(TurnMeta {
                mode: default_mode.to_string(),
                model,
                duration_seconds: snap_duration,
                output_tokens: snap_output,
            }),
        );
    }
}

fn extract_local_turn_metas(messages: &[StoredMessage]) -> Vec<Option<TurnMeta>> {
    let mut turns = Vec::new();
    let mut current_meta: Option<TurnMeta> = None;
    let mut seen_any = false;
    let mut pending_slash_only = false;
    for msg in messages {
        if msg.role == "user" {
            if seen_any && !pending_slash_only {
                turns.push(current_meta.take());
            }
            seen_any = true;
            pending_slash_only = msg.content.trim().starts_with('/');
        } else {
            seen_any = true;
            pending_slash_only = false;
            if msg.role == "assistant" {
                if let Some(parsed) = msg
                    .turn_meta
                    .as_deref()
                    .and_then(|raw| serde_json::from_str::<TurnMeta>(raw).ok())
                {
                    current_meta = Some(parsed);
                }
            }
        }
    }
    if seen_any && !pending_slash_only {
        turns.push(current_meta);
    }
    turns
}

fn push_transcript_blocks(
    blocks: Vec<TranscriptBlock>,
    stored_messages: &[StoredMessage],
    cache: &mut RenderCache,
) -> usize {
    let initial_count = cache.block_count();
    let local_metas = extract_local_turn_metas(stored_messages);
    let mut final_assistant_by_turn: Vec<(usize, usize)> = Vec::new();
    let mut turn_idx: usize = 0;
    let mut seen_turn = false;
    let mut last_assistant_in_turn: Option<usize> = None;
    for (idx, block) in blocks.iter().enumerate() {
        match block {
            TranscriptBlock::UserMessage(_) => {
                if seen_turn {
                    if let Some(a_idx) = last_assistant_in_turn.take() {
                        final_assistant_by_turn.push((a_idx, turn_idx));
                    }
                    turn_idx += 1;
                }
                seen_turn = true;
            }
            TranscriptBlock::AssistantMessage { .. } => {
                seen_turn = true;
                last_assistant_in_turn = Some(idx);
            }
            _ => {}
        }
    }
    if let Some(a_idx) = last_assistant_in_turn {
        final_assistant_by_turn.push((a_idx, turn_idx));
    }
    let total_turns = turn_idx + usize::from(seen_turn);
    let local_offset = total_turns.saturating_sub(local_metas.len());

    let mut turn_cursor = 0;
    for (idx, block) in blocks.into_iter().enumerate() {
        match block {
            TranscriptBlock::UserMessage(msg) => {
                cache.push_user_message(&msg);
            }
            TranscriptBlock::Thought(thought) => {
                cache.push_historical_thought(&thought);
            }
            TranscriptBlock::ToolCall {
                step_index,
                name,
                args,
                output,
            } => {
                cache.push_historical_tool_call(
                    step_index,
                    &name,
                    args.as_deref(),
                    output.as_deref(),
                );
            }
            TranscriptBlock::AssistantMessage {
                content,
                model,
                output_tokens,
            } => {
                let is_turn_final = final_assistant_by_turn
                    .get(turn_cursor)
                    .copied()
                    .filter(|(a_idx, _)| *a_idx == idx);
                let resolved_meta = if let Some((_, t_idx)) = is_turn_final {
                    turn_cursor += 1;
                    let local = t_idx
                        .checked_sub(local_offset)
                        .and_then(|i| local_metas.get(i))
                        .and_then(|m| m.clone());
                    let tok = output_tokens.filter(|&t| t > 0);
                    match local {
                        Some(mut meta) => {
                            if meta.model.trim().is_empty() {
                                if let Some(m) = model {
                                    meta.model = m;
                                }
                            }
                            if meta.output_tokens.unwrap_or(0) == 0 && tok.is_some() {
                                meta.output_tokens = tok;
                            }
                            Some(meta)
                        }
                        None if model.is_some() || tok.is_some() => Some(TurnMeta {
                            mode: String::new(),
                            model: model.unwrap_or_default(),
                            duration_seconds: None,
                            output_tokens: tok,
                        }),
                        None => None,
                    }
                } else {
                    None
                };
                cache.push_historical_assistant_message_with_meta(&content, resolved_meta);
            }
        }
    }
    cache.consolidate_active_turn(None);
    cache.block_count().saturating_sub(initial_count)
}

pub fn hydrate_cache_from_reader<R: BufRead>(reader: R, cache: &mut RenderCache) -> usize {
    let blocks = parse_transcript_reader(reader);
    push_transcript_blocks(blocks, &[], cache)
}

pub fn hydrate_conversation(
    conv_id: &str,
    cache: &mut RenderCache,
    db_path: Option<&Path>,
) -> bool {
    let data = load_hydration_data(conv_id, db_path);
    if !data.blocks.is_empty() {
        return push_transcript_blocks(data.blocks, &data.stored_messages, cache) > 0;
    }
    if !data.stored_messages.is_empty() {
        hydrate_stored_messages(&data.stored_messages, cache);
        return true;
    }
    false
}

fn hydrate_stored_messages(messages: &[StoredMessage], cache: &mut RenderCache) {
    for message in messages {
        match message.role.as_str() {
            "user" => {
                cache.push_user_message(&message.content);
            }
            "assistant" => {
                let turn_meta = message
                    .turn_meta
                    .as_deref()
                    .and_then(|raw| serde_json::from_str::<crate::ui::cache::TurnMeta>(raw).ok());
                cache.push_historical_assistant_message_with_meta(&message.content, turn_meta);
            }
            "thought" => {
                cache.push_historical_thought(&message.content);
            }
            "tool" => {
                cache.push_historical_tool_call(
                    message.step_index,
                    message.tool_name.as_deref().unwrap_or("tool"),
                    message.tool_args.as_deref(),
                    Some(message.content.as_str()),
                );
            }
            _ => {}
        }
    }
}

pub fn hydrate_cache_from_transcript(conv_id: &str, cache: &mut RenderCache) -> bool {
    let (blocks, _) = load_transcript_blocks_and_usage(conv_id);
    push_transcript_blocks(blocks, &[], cache) > 0
}
