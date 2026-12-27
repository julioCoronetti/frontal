use frontal::protocol::SessionId;

use crate::common::{EnvRestore, TempDirGuard, PGID_TEST_LOCK};

#[tokio::test]
async fn test_respawn_applies_persisted_telemetry() {
    use frontal::infra::history::StoredMessage;
    use frontal::infra::history::TelemetrySnapshot;
    use frontal::protocol::TokenUsage;
    use frontal::session::SessionManager;
    use frontal::ui::app::App;

    let _lock = PGID_TEST_LOCK.lock().await;
    let guard = TempDirGuard::new("respawn_telemetry");
    let _home = EnvRestore::set("HOME", &guard.0);

    let mut manager = SessionManager::new();
    let session_id = SessionId::new();
    manager.register_mock_session(session_id.clone());
    let mut app = App::new(manager, session_id);

    let conv_id = "conv-telemetry-1";
    app.history.append_messages(
        conv_id.to_string(),
        vec![StoredMessage {
            role: "user".to_string(),
            content: "hello".to_string(),
            tool_name: None,
            tool_args: None,
            step_index: None,
            turn_meta: None,
        }],
    );
    app.history.record_telemetry(
        conv_id,
        TelemetrySnapshot {
            last: TokenUsage {
                total_tokens: 250_000,
                ..Default::default()
            },
            accumulated: TokenUsage {
                total_tokens: 400_000,
                ..Default::default()
            },
            steps: 4,
            turns: 2,
            duration_millis: Some(1_500),
            context_window: Some(1_000_000),
            model: Some("opencode-go/deepseek-v4.1-flash".to_string()),
        },
    );
    app.history.flush();

    let result = app
        .respawn_active_session(Some(conv_id.to_string()), None, None, None)
        .await;
    assert!(result.is_ok());
    assert_eq!(
        app.active_tab()
            .last_turn_usage
            .map(|usage| usage.total_tokens),
        Some(250_000)
    );
    assert_eq!(app.active_tab().accumulated_usage.total_tokens, 400_000);
    assert_eq!(app.active_tab().steps_seen, 4);
    assert_eq!(app.active_tab().turns_completed, 2);
    assert_eq!(app.active_tab().last_turn_duration_seconds, Some(1.5));
    assert_eq!(app.active_tab().context_window_hint, Some(1_000_000));
    assert_eq!(
        app.active_tab().served_model.as_deref(),
        Some("opencode-go/deepseek-v4.1-flash")
    );

    let (_, text) = crate::common::render_app(&mut app, 120, 30);
    assert!(text.contains("250,000 tokens"));
    assert!(text.contains("25% used"));
}

#[tokio::test]
async fn test_resume_with_different_model_preserves_context_window_and_served_model() {
    use frontal::infra::history::{StoredMessage, TelemetrySnapshot};
    use frontal::protocol::TokenUsage;
    use frontal::session::SessionManager;
    use frontal::ui::app::App;

    let _lock = PGID_TEST_LOCK.lock().await;
    let guard = TempDirGuard::new("respawn_telemetry_model");
    let _home = EnvRestore::set("HOME", &guard.0);

    let mut manager = SessionManager::new();
    let session_id = SessionId::new();
    manager.register_mock_session_with_metadata(
        session_id.clone(),
        Some("conv-current".to_string()),
        Some("gemini-3.8-flash".to_string()),
        None,
        None,
    );
    let mut app = App::new(manager, session_id);

    let conv_id = "conv-resumed-custom";
    app.history.append_messages(
        conv_id.to_string(),
        vec![StoredMessage {
            role: "user".to_string(),
            content: "resume me".to_string(),
            tool_name: None,
            tool_args: None,
            step_index: None,
            turn_meta: None,
        }],
    );
    app.history.record_telemetry(
        conv_id,
        TelemetrySnapshot {
            last: TokenUsage {
                total_tokens: 32_000,
                ..Default::default()
            },
            accumulated: TokenUsage {
                total_tokens: 64_000,
                ..Default::default()
            },
            steps: 2,
            turns: 1,
            duration_millis: Some(1_000),
            context_window: Some(128_000),
            model: Some("opencode-go/deepseek-v4.1-flash".to_string()),
        },
    );
    app.history.flush();

    let result = app
        .respawn_active_session(
            Some(conv_id.to_string()),
            Some("opencode-go/deepseek-v4.1-flash".to_string()),
            None,
            None,
        )
        .await;
    assert!(result.is_ok());
    assert_eq!(app.active_tab().context_window_hint, Some(128_000));
    assert_eq!(
        app.active_tab().served_model.as_deref(),
        Some("opencode-go/deepseek-v4.1-flash")
    );

    let (_, text) = crate::common::render_app(&mut app, 120, 30);
    assert!(text.contains("32,000 tokens"));
    assert!(text.contains("25% used (32k/128k)"));
    assert!(!text.contains("window unknown"));

    let switch = app
        .respawn_active_session(
            None,
            Some("opencode-go/another-model".to_string()),
            None,
            None,
        )
        .await;
    assert!(switch.is_ok());
    assert_eq!(app.active_tab().context_window_hint, None);
    assert_eq!(app.active_tab().served_model, None);
}

#[tokio::test]
async fn test_resume_tool_only_final_turn_does_not_overwrite_prior_turn_meta() {
    use frontal::infra::history::{StoredMessage, TelemetrySnapshot};
    use frontal::protocol::TokenUsage;
    use frontal::session::SessionManager;
    use frontal::ui::app::App;
    use frontal::ui::cache::{BlockKind, TurnMeta};

    let _lock = crate::common::PGID_TEST_LOCK.lock().await;
    let guard = crate::common::TempDirGuard::new("tool_only_final_turn_meta");
    let _home = crate::common::EnvRestore::set("HOME", &guard.0);
    let mut manager = SessionManager::new();
    let sid = SessionId::new();
    manager.register_mock_session(sid.clone());
    let mut app = App::new(manager, sid);
    let conv_id = "conv-tool-only-final";
    let meta1 = serde_json::to_string(&TurnMeta {
        mode: "auto".to_string(),
        model: "gemini-4-neon".to_string(),
        duration_seconds: Some(1.5),
        output_tokens: Some(90),
    })
    .unwrap();
    let row = |role: &str, content: &str, tool: Option<&str>, tm: Option<String>| StoredMessage {
        role: role.to_string(),
        content: content.to_string(),
        tool_name: tool.map(str::to_string),
        tool_args: None,
        step_index: None,
        turn_meta: tm,
    };
    app.history.append_messages(
        conv_id.to_string(),
        vec![
            row("user", "turn 1", None, None),
            row("assistant", "reply 1", None, Some(meta1)),
            row("user", "turn 2", None, None),
            row("tool", "ok", Some("bash"), None),
        ],
    );
    app.history.record_telemetry(
        conv_id,
        TelemetrySnapshot {
            last: TokenUsage {
                output_tokens: 45,
                total_tokens: 900,
                ..Default::default()
            },
            turns: 2,
            duration_millis: Some(5_000),
            model: Some("gemini-4-neon".to_string()),
            ..Default::default()
        },
    );
    app.history.flush();
    app.respawn_active_session(Some(conv_id.to_string()), None, None, None)
        .await
        .unwrap();
    let blocks = app.active_tab().cache.blocks();
    assert_eq!(
        blocks[1].turn_meta.as_ref().unwrap().output_tokens,
        Some(90)
    );
    let last = blocks.last().unwrap();
    assert!(matches!(last.kind, BlockKind::Assistant) && last.content.is_empty());
    assert_eq!(last.turn_meta.as_ref().unwrap().output_tokens, Some(45));
}
