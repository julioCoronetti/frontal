use rusqlite::Connection;

use frontal::infra::history::{
    conversation_messages_at, PromptHistory, StoredMessage, TelemetrySnapshot,
};
use frontal::protocol::{SessionId, TokenUsage};
use frontal::ui::cache::{BlockKind, RenderCache, TurnMeta};
use frontal::ui::history::hydrate_conversation;

use crate::common::{TempDirGuard, PGID_TEST_LOCK};

#[test]
fn test_messages_schema_migrates_and_round_trips_turn_meta() {
    let guard = TempDirGuard::new("turn_meta_migration");
    let db_path = guard.path().join("history.db");
    let connection = Connection::open(&db_path).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE sessions (
                id TEXT PRIMARY KEY, conversation_id TEXT, model TEXT, mode TEXT,
                created_at INTEGER NOT NULL
             );
             CREATE TABLE prompt_history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                prompt TEXT NOT NULL, created_at INTEGER NOT NULL
             );
             CREATE TABLE messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT, conversation_id TEXT NOT NULL,
                role TEXT NOT NULL, content TEXT NOT NULL, tool_name TEXT,
                tool_args TEXT, step_index INTEGER, created_at INTEGER NOT NULL
             );",
        )
        .unwrap();
    drop(connection);

    let history = PromptHistory::open(&db_path).unwrap();
    drop(history);
    let history = PromptHistory::open(&db_path).unwrap();

    let meta = TurnMeta {
        mode: "auto".to_string(),
        model: "opencode-go/deepseek-v4.1-flash".to_string(),
        duration_seconds: Some(2.5),
        output_tokens: Some(120),
    };
    let encoded = serde_json::to_string(&meta).unwrap();
    history.append_messages(
        "conv-1".to_string(),
        vec![
            StoredMessage {
                role: "assistant".to_string(),
                content: "with meta".to_string(),
                tool_name: None,
                tool_args: None,
                step_index: None,
                turn_meta: Some(encoded.clone()),
            },
            StoredMessage {
                role: "assistant".to_string(),
                content: "legacy".to_string(),
                tool_name: None,
                tool_args: None,
                step_index: None,
                turn_meta: None,
            },
        ],
    );
    history.flush();
    drop(history);

    let messages = conversation_messages_at(&db_path, "conv-1");
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0].turn_meta.as_deref(), Some(encoded.as_str()));
    assert_eq!(messages[1].turn_meta, None);

    let mut cache = RenderCache::new();
    assert!(hydrate_conversation("conv-1", &mut cache, Some(&db_path)));
    let assistant = cache
        .blocks()
        .iter()
        .find(|block| matches!(block.kind, BlockKind::Assistant))
        .expect("assistant block expected");
    assert_eq!(assistant.turn_meta, Some(meta));
    assert!(serde_json::from_str::<TurnMeta>("not-json").is_err());
}

#[tokio::test]
async fn test_resume_synthesizes_turn_meta_from_telemetry() {
    use frontal::session::SessionManager;
    use frontal::ui::app::App;

    let _lock = PGID_TEST_LOCK.lock().await;
    let guard = TempDirGuard::new("turn_meta_resume");
    let _home = crate::common::EnvRestore::set("HOME", &guard.0);

    let mut manager = SessionManager::new();
    let session_id = SessionId::new();
    manager.register_mock_session(session_id.clone());
    let mut app = App::new(manager, session_id);

    let conv_id = "conv-meta-1";
    app.history.append_messages(
        conv_id.to_string(),
        vec![
            StoredMessage {
                role: "user".to_string(),
                content: "oi".to_string(),
                tool_name: None,
                tool_args: None,
                step_index: None,
                turn_meta: None,
            },
            StoredMessage {
                role: "assistant".to_string(),
                content: "resposta".to_string(),
                tool_name: None,
                tool_args: None,
                step_index: None,
                turn_meta: None,
            },
        ],
    );
    app.history.record_telemetry(
        conv_id,
        TelemetrySnapshot {
            last: TokenUsage {
                output_tokens: 120,
                total_tokens: 500,
                ..Default::default()
            },
            turns: 1,
            duration_millis: Some(2_500),
            model: Some("opencode-go/deepseek-v4.1-flash".to_string()),
            ..Default::default()
        },
    );
    app.history.flush();

    let result = app
        .respawn_active_session(Some(conv_id.to_string()), None, None, None)
        .await;
    assert!(result.is_ok());

    let (_, text) = crate::common::render_app(&mut app, 120, 30);
    assert!(text.contains("DeepSeek V4.1 Flash"));
    assert!(text.contains("2.5s"));
    assert!(text.contains("48.0 tok/s"));
}

#[test]
fn test_acp_context_used_preserves_output_tokens_on_result() {
    use frontal::protocol::{
        EngineEvent, ResultData, ResultEvent, SessionEnvelope, StepUpdateData, StepUpdateEvent,
        StreamEvent,
    };
    use frontal::session::SessionManager;
    use frontal::ui::app::App;

    let mut manager = SessionManager::new();
    let session_id = SessionId::new();
    manager.register_mock_session(session_id.clone());
    let mut app = App::new_isolated(manager, session_id.clone());

    let step = StreamEvent::StepUpdate(StepUpdateEvent {
        conversation_id: None,
        step_update: Some(StepUpdateData {
            context_used: Some(12_000),
            ..Default::default()
        }),
    });
    app.handle_engine_envelope(SessionEnvelope {
        session_id: session_id.clone(),
        event: EngineEvent::Stream(Box::new(step)),
    });

    let closing = StreamEvent::Result(ResultEvent {
        conversation_id: None,
        result: Some(ResultData {
            response: Some("done".to_string()),
            duration_seconds: Some(2.5),
            usage: Some(TokenUsage {
                input_tokens: 10_000,
                output_tokens: 250,
                thinking_tokens: 0,
                cache_read_tokens: 1_750,
                total_tokens: 12_000,
            }),
            ..Default::default()
        }),
    });
    app.handle_engine_envelope(SessionEnvelope {
        session_id,
        event: EngineEvent::Stream(Box::new(closing)),
    });

    let last = app
        .active_tab()
        .last_turn_usage
        .expect("last_turn_usage expected");
    assert_eq!(last.total_tokens, 12_000);
    assert_eq!(last.input_tokens, 10_000);
    assert_eq!(last.output_tokens, 250);
    assert_eq!(last.cache_read_tokens, 1_750);
}

#[tokio::test]
async fn test_agy_resume_restores_persisted_turn_meta_and_tok_per_sec_across_turns() {
    use frontal::session::SessionManager;
    use frontal::ui::app::App;

    let _lock = PGID_TEST_LOCK.lock().await;
    let guard = TempDirGuard::new("agy_resume_turn_meta");
    let _home = crate::common::EnvRestore::set("HOME", &guard.0);

    let conv_id = "11111111-2222-3333-4444-555555555555";
    let transcript_dir = guard
        .path()
        .join(".gemini/antigravity-cli/brain")
        .join(conv_id)
        .join(".system_generated/logs");
    std::fs::create_dir_all(&transcript_dir).unwrap();
    let transcript = [
        r#"{"type":"USER_INPUT","step_index":0,"content":"<USER_REQUEST>turn 1</USER_REQUEST>"}"#,
        r#"{"type":"PLANNER_RESPONSE","step_index":1,"model":"gemini-4-hydrogen-high","input_tokens":1000,"output_tokens":100,"cache_read_tokens":500,"content":"first reply"}"#,
        r#"{"type":"USER_INPUT","step_index":2,"content":"<USER_REQUEST>turn 2</USER_REQUEST>"}"#,
        r#"{"type":"PLANNER_RESPONSE","step_index":3,"model":"gemini-4-hydrogen-high","input_tokens":4000,"output_tokens":400,"cache_read_tokens":2000,"content":"second reply"}"#,
    ]
    .join("\n");
    std::fs::write(transcript_dir.join("transcript.jsonl"), transcript).unwrap();

    let mut manager = SessionManager::new();
    let session_id = SessionId::new();
    manager.register_mock_session(session_id.clone());
    let mut app = App::new(manager, session_id);

    let turn1_meta = serde_json::to_string(&TurnMeta {
        mode: "auto".to_string(),
        model: "gemini-4-hydrogen-high".to_string(),
        duration_seconds: Some(2.0),
        output_tokens: Some(100),
    })
    .unwrap();
    let turn2_meta = serde_json::to_string(&TurnMeta {
        mode: "auto".to_string(),
        model: "gemini-4-hydrogen-high".to_string(),
        duration_seconds: Some(4.0),
        output_tokens: Some(0),
    })
    .unwrap();
    app.history.append_messages(
        conv_id.to_string(),
        vec![
            StoredMessage {
                role: "user".to_string(),
                content: "turn 1".to_string(),
                tool_name: None,
                tool_args: None,
                step_index: None,
                turn_meta: None,
            },
            StoredMessage {
                role: "assistant".to_string(),
                content: "first reply".to_string(),
                tool_name: None,
                tool_args: None,
                step_index: None,
                turn_meta: Some(turn1_meta),
            },
            StoredMessage {
                role: "user".to_string(),
                content: "turn 2".to_string(),
                tool_name: None,
                tool_args: None,
                step_index: None,
                turn_meta: None,
            },
            StoredMessage {
                role: "assistant".to_string(),
                content: "second reply".to_string(),
                tool_name: None,
                tool_args: None,
                step_index: None,
                turn_meta: Some(turn2_meta),
            },
        ],
    );
    app.history.record_telemetry(
        conv_id,
        TelemetrySnapshot {
            last: TokenUsage {
                total_tokens: 15_000,
                ..Default::default()
            },
            steps: 2,
            turns: 2,
            duration_millis: Some(4_000),
            model: Some("gemini-4-hydrogen-high".to_string()),
            ..Default::default()
        },
    );
    app.history.flush();

    let result = app
        .respawn_active_session(Some(conv_id.to_string()), None, None, None)
        .await;
    assert!(result.is_ok());

    let last = app
        .active_tab()
        .last_turn_usage
        .expect("last_turn_usage expected");
    assert_eq!(last.total_tokens, 15_000);
    assert_eq!(last.output_tokens, 400);

    let (_, text) = crate::common::render_app(&mut app, 120, 40);
    assert!(text.contains("2.0s · 50.0 tok/s"), "rendered:\n{text}");
    assert!(text.contains("4.0s · 100.0 tok/s"), "rendered:\n{text}");
}

#[tokio::test]
async fn test_agy_external_resume_without_duration_renders_output_tokens() {
    use frontal::session::SessionManager;
    use frontal::ui::app::App;

    let _lock = PGID_TEST_LOCK.lock().await;
    let guard = TempDirGuard::new("agy_external_resume_tokens");
    let _home = crate::common::EnvRestore::set("HOME", &guard.0);

    let conv_id = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
    let transcript_dir = guard
        .path()
        .join(".gemini/antigravity-cli/brain")
        .join(conv_id)
        .join(".system_generated/logs");
    std::fs::create_dir_all(&transcript_dir).unwrap();
    let transcript = [
        r#"{"type":"USER_INPUT","step_index":0,"content":"<USER_REQUEST>hello</USER_REQUEST>"}"#,
        r#"{"type":"PLANNER_RESPONSE","step_index":1,"model":"gemini-4-hydrogen-high","input_tokens":3000,"output_tokens":497,"cache_read_tokens":1000,"content":"external reply"}"#,
    ]
    .join("\n");
    std::fs::write(transcript_dir.join("transcript.jsonl"), transcript).unwrap();

    let mut manager = SessionManager::new();
    let session_id = SessionId::new();
    manager.register_mock_session(session_id.clone());
    let mut app = App::new(manager, session_id);

    let result = app
        .respawn_active_session(Some(conv_id.to_string()), None, None, None)
        .await;
    assert!(result.is_ok());

    let last = app
        .active_tab()
        .last_turn_usage
        .expect("last_turn_usage expected");
    assert_eq!(last.output_tokens, 497);
    assert_eq!(last.effective_total(), 4_497);

    let (_, text) = crate::common::render_app(&mut app, 120, 30);
    assert!(
        text.contains("Gemini 4 Hydrogen · 497 tok"),
        "rendered:\n{text}"
    );
}

#[test]
fn test_result_without_usage_does_not_reuse_prior_turn_output_tokens() {
    use frontal::protocol::{EngineEvent, ResultData, ResultEvent, SessionEnvelope, StreamEvent};
    use frontal::session::SessionManager;
    use frontal::ui::app::App;

    let mut manager = SessionManager::new();
    let sid = SessionId::new();
    manager.register_mock_session(sid.clone());
    let mut app = App::new_isolated(manager, sid.clone());
    let emit = |app: &mut App, text: &str, dur: f64, usage: Option<TokenUsage>| {
        app.handle_engine_envelope(SessionEnvelope {
            session_id: sid.clone(),
            event: EngineEvent::Stream(Box::new(StreamEvent::Result(ResultEvent {
                conversation_id: None,
                result: Some(ResultData {
                    response: Some(text.to_string()),
                    duration_seconds: Some(dur),
                    usage,
                    ..Default::default()
                }),
            }))),
        });
    };
    emit(
        &mut app,
        "first",
        1.0,
        Some(TokenUsage {
            output_tokens: 250,
            total_tokens: 1_000,
            ..Default::default()
        }),
    );
    emit(&mut app, "second without usage", 2.0, None);
    let blocks = app.active_tab().cache.blocks();
    assert_eq!(
        blocks[0].turn_meta.as_ref().unwrap().output_tokens,
        Some(250)
    );
    assert_eq!(blocks[1].turn_meta.as_ref().unwrap().output_tokens, None);
}

#[test]
fn test_agy_merge_telemetry_preserves_acp_context_and_avoids_stale_duration() {
    use frontal::config::BackendKind;
    use frontal::infra::backends::BackendRegistry;

    let local = TelemetrySnapshot {
        last: TokenUsage {
            total_tokens: 18_000,
            ..Default::default()
        },
        steps: 0,
        turns: 1,
        duration_millis: Some(3_000),
        context_window: Some(1_000_000),
        model: Some("gemini-4-neon".to_string()),
        ..Default::default()
    };
    let same = TelemetrySnapshot {
        last: TokenUsage {
            input_tokens: 10_000,
            output_tokens: 300,
            ..Default::default()
        },
        steps: 2,
        turns: 1,
        model: Some("gemini-4-neon".to_string()),
        ..Default::default()
    };
    let merged =
        BackendRegistry::merge_telemetry(BackendKind::Agy, Some(local.clone()), Some(same))
            .unwrap();
    assert_eq!(merged.last.total_tokens, 18_000);
    assert_eq!(merged.last.output_tokens, 300);
    assert_eq!(merged.duration_millis, Some(3_000));

    let newer = TelemetrySnapshot {
        last: TokenUsage {
            input_tokens: 20_000,
            output_tokens: 600,
            ..Default::default()
        },
        steps: 4,
        turns: 2,
        model: Some("claude-sonnet-5-5".to_string()),
        ..Default::default()
    };
    let m2 = BackendRegistry::merge_telemetry(BackendKind::Agy, Some(local), Some(newer)).unwrap();
    assert_eq!(m2.last.output_tokens, 600);
    assert_eq!(m2.duration_millis, None);
    assert_eq!(m2.context_window, None);
}
