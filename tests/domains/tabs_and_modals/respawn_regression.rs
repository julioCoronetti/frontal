use frontal::config::BackendKind;
use frontal::core::security::{evaluate_command, DangerAssessment, RiskCategory};
use frontal::infra::history::TitleSource;
use frontal::protocol::{EngineEvent, SessionEnvelope, SessionId};
use frontal::session::SessionManager;
use frontal::ui::app::App;
use frontal::ui::cache::BlockKind;
use frontal::ui::modal::ModalAction;

#[tokio::test]
async fn dormant_respawn_preserves_tab_backend_and_conversation_id() {
    let mut manager = SessionManager::new();
    let sid = SessionId::new();
    manager.register_mock_session(sid.clone());
    manager.set_session_metadata(
        &sid,
        Some("ses_opencode_1".to_string()),
        Some("opencode/gpt-5".to_string()),
        None,
        None,
    );
    let mut app = App::new_isolated(manager, sid.clone());
    app.tabs[0].backend = BackendKind::OpenCode;
    app.user_config.backend = BackendKind::Agy;

    let new_id = app
        .respawn_active_session(None, None, None, None)
        .await
        .unwrap();
    assert_eq!(app.tabs[0].backend, BackendKind::OpenCode);
    assert_eq!(app.user_config.backend, BackendKind::Agy);
    assert_eq!(
        app.session_manager
            .get_metadata(&new_id)
            .and_then(|m| m.conversation_id.clone())
            .as_deref(),
        Some("ses_opencode_1")
    );
}

#[test]
fn reject_danger_consolidates_active_turn_blocks() {
    let mut manager = SessionManager::new();
    let sid = SessionId::new();
    manager.register_mock_session(sid.clone());
    let mut app = App::new_isolated(manager, sid);
    app.active_tab_mut()
        .cache
        .append_streaming_delta(BlockKind::Assistant, "partial response");
    assert!(app.active_tab().cache.has_unconsolidated_blocks());
    app.active_tab_mut().pending_danger = Some(DangerAssessment {
        step_index: Some(1),
        tool_name: "bash".to_string(),
        command: "rm -rf /tmp/x".to_string(),
        category: RiskCategory::RecursiveDeletion,
        target: "/tmp/x".to_string(),
        warning: "destructive".to_string(),
    });
    app.dispatch_modal_action(ModalAction::RejectDanger);
    assert!(!app.active_tab().cache.has_unconsolidated_blocks());
    assert!(!app.active_tab().is_waiting_for_response());
}

#[test]
fn protocol_error_consolidates_active_turn_and_clears_telemetry() {
    let mut manager = SessionManager::new();
    let sid = SessionId::new();
    manager.register_mock_session(sid.clone());
    let mut app = App::new_isolated(manager, sid.clone());
    app.active_tab_mut()
        .cache
        .append_streaming_delta(BlockKind::Assistant, "partial");
    app.active_tab_mut()
        .transition_turn(frontal::ui::tab::TurnEvent::Submit);

    app.handle_engine_envelope(SessionEnvelope {
        session_id: sid,
        event: EngineEvent::ProtocolError {
            message: "bad frame".to_string(),
            raw_preview: None,
        },
    });
    assert!(!app.active_tab().cache.has_unconsolidated_blocks());
    assert!(app.active_tab().turn_started_at().is_none());
    assert!(app.active_tab().in_flight_usage.is_none());
    assert!(!app.active_tab().is_waiting_for_response());
}

#[tokio::test]
async fn close_or_reset_tab_fast_path_resets_title_source() {
    let mut manager = SessionManager::new();
    let sid = SessionId::new();
    manager.register_mock_session(sid.clone());
    let mut app = App::new_isolated(manager, sid);
    app.tabs[0].title = "Custom".to_string();
    app.tabs[0].custom_title = true;
    app.tabs[0].title_source = TitleSource::Custom;

    let _ = app.close_or_reset_tab(0).await;
    assert_eq!(app.tabs[0].title, "New session");
    assert!(!app.tabs[0].custom_title);
    assert_eq!(app.tabs[0].title_source, TitleSource::Default);
}

#[test]
fn security_subshell_flags_and_sql_block_comments_detected() {
    assert!(evaluate_command(r#"bash -lc "rm -rf /tmp/x""#).is_some());
    assert!(evaluate_command(r#"sh -e -c "rm -rf /tmp/x""#).is_some());
    assert!(evaluate_command(r#"bash -o pipefail -c "rm -rf /tmp/x""#).is_some());
    assert!(evaluate_command(r#"sh -c -e "rm -rf /tmp/x""#).is_some());
    assert!(evaluate_command(r#"sh -co errexit "rm -rf /tmp/x""#).is_some());
    assert!(evaluate_command(r#"bash -oc pipefail "rm -rf /tmp/x""#).is_some());
    assert!(evaluate_command(r#"bash -O extglob -c "rm -rf /tmp/x""#).is_some());
    assert!(evaluate_command(r#"sh -- -c "rm -rf /tmp/x""#).is_none());

    assert!(evaluate_command("DROP /* comment */ TABLE users").is_some());
    assert!(evaluate_command("DROP/*x*/TABLE users").is_some());
    assert!(evaluate_command("/* /* */ DROP TABLE users").is_some());
    assert!(evaluate_command("SELECT '/* DROP TABLE users */'").is_none());
}

#[test]
fn set_opencode_models_preserves_selection_and_effort() {
    use frontal::ui::modal::{ModelEffortModal, ModelEffortStep};
    let mut modal = ModelEffortModal::new();
    modal.backend = BackendKind::OpenCode;
    modal.provider = Some("openai".to_string());
    modal.step = ModelEffortStep::SelectModel;
    modal.set_opencode_models(vec![
        ("openai/gpt-4".to_string(), "GPT-4".to_string()),
        ("openai/gpt-5".to_string(), "GPT-5".to_string()),
    ]);
    modal.selected_model_idx = 1;
    modal.selected_effort_idx = 1;
    modal.set_opencode_models(vec![
        ("anthropic/claude-4".to_string(), "Claude 4".to_string()),
        ("openai/gpt-4".to_string(), "GPT-4".to_string()),
        ("openai/gpt-5".to_string(), "GPT-5".to_string()),
    ]);
    assert_eq!(
        modal.scoped_models()[modal.selected_model_idx].id,
        "openai/gpt-5"
    );
    assert_eq!(modal.selected_effort_idx, 1);
}

#[test]
fn set_opencode_models_resets_effort_when_active_removed() {
    use frontal::ui::modal::{ModelEffortModal, ModelEffortStep};
    let mut modal = ModelEffortModal::new();
    modal.backend = BackendKind::OpenCode;
    modal.provider = Some("openai".to_string());
    modal.step = ModelEffortStep::SelectModel;
    modal.set_opencode_models(vec![
        ("openai/gpt-4".to_string(), "GPT-4".to_string()),
        ("openai/gpt-5".to_string(), "GPT-5".to_string()),
    ]);
    modal.selected_model_idx = 1;
    modal.selected_effort_idx = 0;
    modal.set_opencode_models(vec![("openai/gpt-4".to_string(), "GPT-4".to_string())]);
    assert_eq!(modal.step, ModelEffortStep::SelectModel);
    assert_eq!(modal.selected_effort_idx, 2);
}

#[tokio::test]
async fn dormant_respawn_preserves_unpersisted_user_prompt_block() {
    use frontal::infra::history::PromptHistory;
    use frontal::protocol::{ResultData, ResultEvent, ResultStatus, StreamEvent};
    let dir = crate::common::TempDirGuard::new("dormant_user_persist");
    let db_path = dir.path().join("history.db");

    let mut manager = SessionManager::new();
    let sid = SessionId::new();
    manager.register_mock_session(sid.clone());
    manager.set_session_metadata(
        &sid,
        Some("conv-dormant-persist".to_string()),
        None,
        None,
        None,
    );
    let mut app = App::new_isolated(manager, sid.clone());
    app.history = PromptHistory::open_with_external_dbs(&db_path, None, None).unwrap();

    let prev_id = app.active_tab_mut().cache.push_user_message("earlier");
    app.active_tab_mut()
        .cache
        .push_historical_assistant_message("earlier reply");
    app.tabs[0].persisted_block_id = prev_id + 1;

    let new_user_id = app
        .active_tab_mut()
        .cache
        .push_user_message("new dormant prompt");
    let new_sid = app
        .respawn_active_session(None, None, None, None)
        .await
        .unwrap();
    assert!(app.tabs[0].persisted_block_id < new_user_id);

    app.handle_engine_envelope(SessionEnvelope {
        session_id: new_sid,
        event: EngineEvent::Stream(Box::new(StreamEvent::Result(ResultEvent {
            conversation_id: Some("conv-dormant-persist".to_string()),
            result: Some(ResultData {
                status: Some(ResultStatus::Success),
                response: Some("assistant reply".to_string()),
                ..Default::default()
            }),
        }))),
    });
    app.history.flush();

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let msgs_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM messages WHERE conversation_id = 'conv-dormant-persist' AND role = 'user' AND content = 'new dormant prompt'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(msgs_count, 1);

    let _ = app
        .respawn_active_session(Some("conv-other".to_string()), None, None, None)
        .await
        .unwrap();
    assert_eq!(app.tabs[0].persisted_block_id, 0);
}

#[test]
fn process_exited_and_prompt_failure_clear_turn_telemetry() {
    use frontal::protocol::TokenUsage;
    let mut manager = SessionManager::new();
    let sid = SessionId::new();
    manager.register_mock_session(sid.clone());
    let mut app = App::new_isolated(manager, sid.clone());

    app.tabs[0].transition_turn(frontal::ui::tab::TurnEvent::Submit);
    app.tabs[0].in_flight_usage = Some(TokenUsage {
        input_tokens: 5,
        ..Default::default()
    });
    app.handle_engine_envelope(SessionEnvelope {
        session_id: sid.clone(),
        event: EngineEvent::ProcessExited {
            code: Some(1),
            stderr_tail: Vec::new(),
        },
    });
    assert!(app.tabs[0].turn_started_at().is_none());
    assert!(app.tabs[0].in_flight_usage.is_none());
    assert!(!app.tabs[0].is_waiting_for_response());

    app.tabs[0].transition_turn(frontal::ui::tab::TurnEvent::Submit);
    app.tabs[0].in_flight_usage = Some(TokenUsage {
        input_tokens: 10,
        ..Default::default()
    });
    app.handle_prompt_failure(&sid, "boom");
    assert!(app.tabs[0].in_flight_usage.is_none());
    assert!(app.tabs[0].turn_started_at().is_none());
    assert!(!app.tabs[0].is_waiting_for_response());
}

#[tokio::test]
async fn clear_command_resets_backend_session_and_clears_conversation_id() {
    use crossterm::event::{KeyCode, KeyModifiers};
    use frontal::protocol::{PromptPayload, TokenUsage};
    use frontal::transport::EngineConfig;
    use frontal::ui::app::AppAction;

    let mut manager = SessionManager::new();
    let cfg = EngineConfig {
        backend: BackendKind::OpenCode,
        conversation_id: Some("ses_opencode_active".to_string()),
        model: Some("openai/gpt-5".to_string()),
        effort: Some("high".to_string()),
        mode: Some("plan".to_string()),
        ..EngineConfig::new_isolated()
    };
    let (old_id, old_handle) = SessionManager::spawn_engine_detached(cfg, manager.event_sender())
        .await
        .expect("spawn initial opencode");
    manager.attach_engine(old_id.clone(), old_handle, true);

    let mut app = App::new_isolated(manager, old_id.clone());
    app.tabs[0].cache.push_user_message("old prompt");
    app.tabs[0].persisted_block_id = 1;
    app.tabs[0].last_turn_usage = Some(TokenUsage {
        input_tokens: 120,
        output_tokens: 80,
        total_tokens: 200,
        ..Default::default()
    });
    app.tabs[0].accumulated_usage.total_tokens = 500;
    app.tabs[0].context_window_hint = Some(128_000);
    app.tabs[0].served_model = Some("openai/gpt-5".to_string());
    app.tabs[0].steps_seen = 3;
    app.tabs[0].turns_completed = 2;
    app.tabs[0].last_turn_duration_seconds = Some(1.5);
    app.tabs[0].title = "Old Session".to_string();
    app.tabs[0].custom_title = true;
    app.tabs[0].title_source = TitleSource::Custom;
    app.tabs[0]
        .queued_prompts
        .push_back(PromptPayload::from_text("stale queued"));

    app.active_tab_mut().editor.insert_str("/clear");
    let action =
        app.handle_terminal_event(crate::common::press_key(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(action, Some(AppAction::ClearSession));
    assert_eq!(app.tabs[0].cache.blocks_count(), 0);
    assert_eq!(app.tabs[0].persisted_block_id, 0);
    assert!(app.tabs[0].queued_prompts.is_empty());
    assert_eq!(app.tabs[0].title, "New session");
    assert!(!app.tabs[0].custom_title);
    assert_eq!(app.tabs[0].title_source, TitleSource::Default);

    let new_id = app.clear_active_session().await.expect("clear respawns");
    assert_ne!(new_id, old_id);
    assert_eq!(app.tabs[0].session_id, new_id);
    assert_eq!(app.tabs[0].backend, BackendKind::OpenCode);
    let new_meta = app
        .session_manager
        .get_metadata(&new_id)
        .expect("new session metadata");
    assert_eq!(new_meta.conversation_id, None);
    assert_eq!(new_meta.model.as_deref(), Some("openai/gpt-5"));
    assert_eq!(new_meta.effort.as_deref(), Some("high"));
    assert_eq!(new_meta.mode.as_deref(), Some("plan"));
    let new_cfg = app
        .session_manager
        .get_engine_config(&new_id)
        .expect("new engine config");
    assert_eq!(new_cfg.conversation_id, None);

    app.session_manager
        .shutdown_all(std::time::Duration::from_millis(50))
        .await
        .expect("shutdown");
}

#[tokio::test]
async fn cross_backend_model_respawn_clears_cache_telemetry_and_queued_prompts() {
    use frontal::protocol::{PromptPayload, TokenUsage};

    for initial_conv_id in [Some("conv-agy-active".to_string()), None] {
        let mut manager = SessionManager::new();
        let old_id = SessionId::new();
        manager.register_mock_session_with_metadata(
            old_id.clone(),
            initial_conv_id,
            Some("gemini-3.8-pro".to_string()),
            Some("high".to_string()),
            Some("auto".to_string()),
        );
        let mut app = App::new_isolated(manager, old_id.clone());
        app.tabs[0].backend = BackendKind::Agy;
        app.tabs[0].cache.push_user_message("agy prompt");
        app.tabs[0]
            .cache
            .push_historical_assistant_message("agy reply");
        app.tabs[0].persisted_block_id = 2;
        app.tabs[0].last_turn_usage = Some(TokenUsage {
            input_tokens: 300,
            output_tokens: 150,
            total_tokens: 450,
            ..Default::default()
        });
        app.tabs[0].accumulated_usage.total_tokens = 900;
        app.tabs[0].context_window_hint = Some(1_000_000);
        app.tabs[0].served_model = Some("gemini-3.8-pro".to_string());
        app.tabs[0].steps_seen = 5;
        app.tabs[0].turns_completed = 3;
        app.tabs[0].last_turn_duration_seconds = Some(2.4);
        app.tabs[0].title = "Agy Conversation".to_string();
        app.tabs[0].custom_title = true;
        app.tabs[0].title_source = TitleSource::Custom;
        app.tabs[0]
            .queued_prompts
            .push_back(PromptPayload::from_text("pending agy prompt"));

        app.user_config.backend = BackendKind::OpenCode;
        let new_id = app
            .respawn_active_session(
                None,
                Some("openai/gpt-5".to_string()),
                Some("medium".to_string()),
                None,
            )
            .await
            .expect("cross-backend respawn succeeds");

        assert_ne!(new_id, old_id);
        assert_eq!(app.tabs[0].backend, BackendKind::OpenCode);
        assert_eq!(
            app.session_manager
                .get_metadata(&new_id)
                .and_then(|m| m.conversation_id.clone()),
            None
        );
        assert_eq!(app.tabs[0].cache.blocks_count(), 0);
        assert_eq!(app.tabs[0].persisted_block_id, 0);
        assert_eq!(app.tabs[0].last_turn_usage, None);
        assert_eq!(app.tabs[0].accumulated_usage, TokenUsage::default());
        assert_eq!(app.tabs[0].context_window_hint, None);
        assert_eq!(app.tabs[0].served_model, None);
        assert_eq!(app.tabs[0].steps_seen, 0);
        assert_eq!(app.tabs[0].turns_completed, 0);
        assert_eq!(app.tabs[0].last_turn_duration_seconds, None);
        assert!(app.tabs[0].queued_prompts.is_empty());
        assert_eq!(app.tabs[0].title, "New session");
        assert!(!app.tabs[0].custom_title);
        assert_eq!(app.tabs[0].title_source, TitleSource::Default);
    }
}
