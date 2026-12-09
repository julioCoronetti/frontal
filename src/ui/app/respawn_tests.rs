use super::*;
use crate::infra::session::SessionManager;

fn base_plan(app: &App, old_id: SessionId, was_replay: bool) -> RespawnPlan {
    let tab = app.active_tab();
    RespawnPlan {
        token: OpToken {
            tab_id: tab.tab_id,
            generation_id: tab.generation_id,
        },
        old_id,
        was_replay,
        target_backend: BackendKind::Agy,
        requested_backend: None,
        is_different_conv: false,
        model_changed: false,
        final_conv_id: Some("conv-dormant".to_string()),
        final_mode: Some("ask".to_string()),
        is_explicit_config_change: false,
        shares_active_conv: true,
        prev_meta: None,
        dormant_config: None,
        warnings: Vec::new(),
    }
}

fn empty_outcome() -> RespawnIoResult {
    RespawnIoResult {
        hydrated_session: None,
        final_model: None,
        final_effort: None,
        final_mode: None,
        spawned: None,
        compact_result: None,
        warnings: Vec::new(),
    }
}

#[test]
fn apply_respawn_outcome_missing_spawned_rolls_back_dormant_and_sets_protocol_error() {
    let manager = SessionManager::new();
    let old_id = SessionId::new();
    let mut app = App::new_isolated(manager, old_id.clone());
    app.dirty = false;
    app.tabs[0].transition_turn(TurnEvent::Submit);
    assert!(app.tabs[0].is_waiting_for_response());

    let mut plan = base_plan(&app, old_id.clone(), false);
    plan.prev_meta = Some(SessionMetadata {
        session_id: old_id.clone(),
        conversation_id: Some("conv-dormant".to_string()),
        model: Some("gemini-3.8-flash".to_string()),
        mode: Some("ask".to_string()),
        effort: Some("low".to_string()),
        turns: 2,
        last_prompt: Some("hi".to_string()),
        status: SessionStatus::Ready,
    });
    plan.dormant_config = Some(EngineConfig {
        backend: BackendKind::Agy,
        conversation_id: Some("conv-dormant".to_string()),
        ..Default::default()
    });

    let mut outcome = empty_outcome();
    outcome.final_model = Some("gemini-3.8-pro".to_string());
    outcome.final_effort = Some("high".to_string());
    outcome.final_mode = Some("act".to_string());
    outcome.spawned = None;

    let res = app.apply_respawn_outcome(plan, outcome);
    assert!(
        matches!(res, Err(EngineError::Protocol(ref msg)) if msg.contains("missing spawned engine"))
    );
    assert!(!app.tabs[0].is_waiting_for_response());
    assert!(app.dirty);
    assert!(app.tabs[0].status_text.contains("missing spawned engine"));

    let restored_meta = app
        .session_manager
        .get_metadata(&old_id)
        .expect("restored dormant metadata");
    assert_eq!(restored_meta.status, SessionStatus::Closed);
    assert_eq!(restored_meta.model.as_deref(), Some("gemini-3.8-pro"));
    assert_eq!(restored_meta.effort.as_deref(), Some("high"));
    assert_eq!(restored_meta.mode.as_deref(), Some("act"));
    let restored_cfg = app
        .session_manager
        .get_engine_config(&old_id)
        .expect("restored dormant config");
    assert_eq!(restored_cfg.model.as_deref(), Some("gemini-3.8-pro"));
    assert_eq!(restored_cfg.effort.as_deref(), Some("high"));
    assert_eq!(restored_cfg.mode.as_deref(), Some("act"));
}

#[test]
fn apply_respawn_outcome_merges_plan_and_io_warnings() {
    let mut manager = SessionManager::new();
    let old_id = SessionId::new();
    manager.register_mock_session(old_id.clone());
    let mut app = App::new_isolated(manager, old_id.clone());

    let mut plan = base_plan(&app, old_id, true);
    plan.warnings.push("dormant warn".to_string());
    let mut outcome = empty_outcome();
    outcome.warnings.push("io warn".to_string());

    let new_id = app
        .apply_respawn_outcome(plan, outcome)
        .expect("replay respawn succeeds")
        .expect("applied session id");
    assert!(app.tabs[0].status_text.contains(&new_id.to_string()));
    assert!(app.tabs[0].status_text.contains("dormant warn; io warn"));
}

#[test]
fn apply_respawn_outcome_err_merges_plan_io_and_dormant_rollback_warnings() {
    let mut manager = SessionManager::new();
    let old_id = SessionId::new();
    manager.register_mock_session(old_id.clone());
    let mut app = App::new_isolated(manager, old_id.clone());
    app.dirty = false;

    let mut plan = base_plan(&app, old_id.clone(), false);
    plan.warnings.push("plan warn".to_string());
    plan.prev_meta = Some(SessionMetadata {
        session_id: old_id.clone(),
        conversation_id: Some("conv-dormant".to_string()),
        model: None,
        mode: None,
        effort: None,
        turns: 0,
        last_prompt: None,
        status: SessionStatus::Ready,
    });
    plan.dormant_config = Some(EngineConfig::default());

    let mut outcome = empty_outcome();
    outcome.spawned = Some(Err(EngineError::Timeout));
    outcome.warnings.push("io warn".to_string());

    let res = app.apply_respawn_outcome(plan, outcome);
    assert!(matches!(res, Err(EngineError::Timeout)));
    assert!(app.dirty);
    assert!(app.tabs[0].status_text.contains(&format!(
        "plan warn; io warn; dormant rollback skipped for active session {}",
        old_id
    )));
}

#[test]
fn apply_respawn_outcome_discards_stale_generation_token() {
    let mut manager = SessionManager::new();
    let old_id = SessionId::new();
    manager.register_mock_session(old_id.clone());
    let mut app = App::new_isolated(manager, old_id.clone());
    app.dirty = false;

    let plan = base_plan(&app, old_id.clone(), true);
    app.tabs[0].bump_generation();
    let res = app.apply_respawn_outcome(plan, empty_outcome());
    assert!(matches!(res, Ok(None)));
    assert!(!app.dirty);
    assert_eq!(app.tabs[0].session_id, old_id);
}

#[test]
fn apply_respawn_outcome_cleans_dormant_metadata_when_tab_closed() {
    let mut manager = SessionManager::new();
    let old_id = SessionId::new();
    let keep_id = SessionId::new();
    manager.register_mock_session(keep_id.clone());
    let mut app = App::new_isolated(manager, keep_id.clone());
    app.add_tab(old_id.clone(), None);
    app.switch_tab(1);

    let plan = base_plan(&app, old_id.clone(), false);
    assert!(app.session_manager.save_dormant_metadata(
        old_id.clone(),
        SessionMetadata {
            session_id: old_id.clone(),
            conversation_id: Some("conv-dormant".to_string()),
            model: None,
            mode: None,
            effort: None,
            turns: 1,
            last_prompt: None,
            status: SessionStatus::Closed,
        },
        EngineConfig::default(),
    ));
    app.tabs.remove(1);
    app.active_tab_index = 0;

    let res = app.apply_respawn_outcome(plan, empty_outcome());
    assert!(matches!(res, Ok(None)));
    assert!(!app.session_manager.is_dormant(&old_id));
}

#[test]
fn apply_respawn_outcome_on_inactive_tab_preserves_active_session_modal_and_meta() {
    let mut manager = SessionManager::new();
    let tab0_id = SessionId::new();
    let tab1_id = SessionId::new();
    manager.register_mock_session_with_metadata(
        tab0_id.clone(),
        Some("conv-0".to_string()),
        Some("model-tab-0".to_string()),
        Some("high".to_string()),
        Some("plan".to_string()),
    );
    manager.register_mock_session_with_metadata(
        tab1_id.clone(),
        Some("conv-1".to_string()),
        Some("model-tab-1".to_string()),
        Some("low".to_string()),
        Some("fast".to_string()),
    );
    let mut app = App::new_isolated(manager, tab0_id.clone());
    app.add_tab(tab1_id.clone(), None);
    app.switch_tab(0);

    let (plan, _io) = app.prepare_respawn(None, None, None, None);

    app.switch_tab(1);
    app.modals.push(crate::ui::modal::Modal::DangerConfirmation(
        crate::ui::modal::DangerConfirmationModal::new(crate::security::DangerAssessment {
            category: crate::security::RiskCategory::DestructiveSql,
            command: "rm -rf /tmp/x".to_string(),
            target: "/tmp/x".to_string(),
            warning: "destructive".to_string(),
            tool_name: "run_command".to_string(),
            step_index: Some(1),
        }),
    ));

    let mut hydrated_cache = crate::ui::cache::RenderCache::new();
    hydrated_cache.push_historical_assistant_message("hydrated reply");
    let mut outcome = empty_outcome();
    outcome.final_model = Some("model-tab-0".to_string());
    outcome.final_mode = Some("plan".to_string());
    outcome.hydrated_session = Some(crate::ui::history::HydratedSession {
        cache: hydrated_cache,
        hydrated: true,
        title: None,
        is_custom_title: false,
        title_source: crate::infra::history::TitleSource::Default,
        effort: None,
        telemetry: Some(crate::infra::history::TelemetrySnapshot {
            turns: 1,
            steps: 1,
            last: crate::protocol::TokenUsage {
                output_tokens: 42,
                ..Default::default()
            },
            accumulated: crate::protocol::TokenUsage::default(),
            duration_millis: Some(1500),
            model: None,
            context_window: None,
        }),
    });

    app.apply_respawn_outcome(plan, outcome)
        .expect("inactive tab respawn succeeds");

    assert_eq!(app.active_tab_index, 1);
    assert_eq!(app.session_manager.active_session_id(), Some(&tab1_id));
    assert!(matches!(
        app.modals.top(),
        Some(crate::ui::modal::Modal::DangerConfirmation(_))
    ));
    let last_meta = app.tabs[0]
        .cache
        .blocks()
        .iter()
        .rev()
        .find_map(|b| b.turn_meta.as_ref())
        .expect("hydrated turn meta on tab 0");
    assert_eq!(last_meta.mode, "plan");
    assert_eq!(last_meta.model, "model-tab-0");
}

#[test]
fn apply_respawn_outcome_preserves_queued_prompts_on_same_conversation() {
    let mut manager = SessionManager::new();
    let old_id = SessionId::new();
    manager.register_mock_session_with_metadata(
        old_id.clone(),
        Some("conv-same".to_string()),
        None,
        None,
        None,
    );
    let mut app = App::new_isolated(manager, old_id);

    let (plan, _io) = app.prepare_respawn(None, None, None, None);
    app.tabs[0]
        .queued_prompts
        .push_back(crate::protocol::PromptPayload::from_text("follow-up"));

    app.apply_respawn_outcome(plan, empty_outcome())
        .expect("same-conv respawn");
    assert_eq!(app.tabs[0].queued_prompts.len(), 1);
    assert_eq!(app.tabs[0].queued_prompts[0].text, "follow-up");

    let (diff_plan, _io2) = app.prepare_respawn(Some("conv-other".to_string()), None, None, None);
    app.apply_respawn_outcome(diff_plan, empty_outcome())
        .expect("different-conv respawn");
    assert!(app.tabs[0].queued_prompts.is_empty());
}

#[tokio::test]
async fn prompt_submitted_during_in_flight_respawn_is_queued_and_dispatched_after_attach() {
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

    for shares_active in [false, true] {
        let mut manager = SessionManager::new();
        let old_id = SessionId::new();
        manager.register_mock_session_with_metadata(
            old_id.clone(),
            Some("conv-inflight".to_string()),
            Some("model-a".to_string()),
            Some("high".to_string()),
            Some("fast".to_string()),
        );
        let mut app = App::new_isolated(manager, old_id);
        let (plan, _io) = if shares_active {
            app.prepare_respawn(None, Some("model-b".to_string()), None, None)
        } else {
            app.prepare_respawn(Some("conv-new".to_string()), None, None, None)
        };
        assert_eq!(app.tabs[0].pending_spawn_op, Some(plan.token));

        app.active_tab_mut()
            .editor
            .insert_str("queued during respawn");
        let action = app.handle_terminal_event(Event::Key(KeyEvent::new(
            KeyCode::Enter,
            KeyModifiers::NONE,
        )));
        assert!(action.is_none());
        assert_eq!(app.tabs[0].queued_prompts.len(), 1);
        assert_eq!(app.tabs[0].queued_prompts[0].text, "queued during respawn");

        let new_id = app
            .apply_respawn_outcome(plan, empty_outcome())
            .expect("apply respawn")
            .expect("new id");
        assert!(app.tabs[0].pending_spawn_op.is_none());
        assert_eq!(app.tabs[0].queued_prompts.len(), 1);
        app.dispatch_queued_prompt_if_idle(&new_id);
        assert!(app.tabs[0].queued_prompts.is_empty());
        assert!(app.tabs[0].is_waiting_for_response());
        assert_eq!(
            app.session_manager
                .get_metadata(&new_id)
                .and_then(|m| m.last_prompt.as_deref()),
            Some("queued during respawn")
        );
    }
}

#[tokio::test]
async fn single_tab_reset_preserves_metadata_and_queues_prompt_until_finish() {
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

    let mut manager = SessionManager::new();
    let cfg = EngineConfig {
        backend: BackendKind::OpenCode,
        model: Some("opencode-model".to_string()),
        effort: Some("medium".to_string()),
        mode: Some("plan".to_string()),
        ..EngineConfig::default()
    };
    let (old_id, old_handle) =
        SessionManager::spawn_engine_detached(cfg.clone(), manager.event_sender())
            .await
            .expect("spawn initial opencode");
    manager.attach_engine(old_id.clone(), old_handle, true);
    let mut app = App::new_isolated(manager, old_id);
    app.tabs[0].cache.push_user_message("seed");

    let pending = app
        .close_or_reset_tab_sync(0)
        .expect("single-tab reset yields pending");
    assert_eq!(app.tabs[0].pending_spawn_op, Some(pending.token));
    assert_eq!(app.active_model_name(), "opencode-model");
    assert_eq!(app.active_mode_name(), "plan");

    app.active_tab_mut()
        .editor
        .insert_str("prompt during reset");
    let action = app.handle_terminal_event(Event::Key(KeyEvent::new(
        KeyCode::Enter,
        KeyModifiers::NONE,
    )));
    assert!(action.is_none());
    assert_eq!(app.tabs[0].queued_prompts.len(), 1);

    let (new_id, new_handle) =
        SessionManager::spawn_engine_detached(cfg, app.session_manager.event_sender())
            .await
            .expect("spawn replacement opencode");
    let finished_id = app.finish_tab_reset(pending, Ok((new_id.clone(), new_handle)));
    assert_eq!(finished_id, Some(new_id.clone()));
    assert!(app.tabs[0].pending_spawn_op.is_none());
    app.dispatch_queued_prompt_if_idle(&new_id);
    assert!(app.tabs[0].queued_prompts.is_empty());
    assert!(app.tabs[0].is_waiting_for_response());
    app.session_manager
        .shutdown_all(std::time::Duration::from_millis(50))
        .await
        .expect("shutdown");
}

#[tokio::test]
async fn repeated_single_tab_reset_during_in_flight_spawn_does_not_deadlock() {
    let mut manager = SessionManager::new();
    let cfg = EngineConfig {
        backend: BackendKind::OpenCode,
        ..EngineConfig::default()
    };
    let (old_id, old_handle) =
        SessionManager::spawn_engine_detached(cfg.clone(), manager.event_sender())
            .await
            .expect("spawn initial");
    manager.attach_engine(old_id.clone(), old_handle, true);
    let mut app = App::new_isolated(manager, old_id);
    app.tabs[0].cache.push_user_message("seed");

    let first_pending = app
        .close_or_reset_tab_sync(0)
        .expect("first reset yields pending");
    assert_eq!(app.tabs[0].cache.blocks_count(), 0);
    assert_eq!(app.tabs[0].pending_spawn_op, Some(first_pending.token));

    let second_pending = app
        .close_or_reset_tab_sync(0)
        .expect("second Ctrl+W on empty in-flight tab spawns fresh reset");
    assert_ne!(first_pending.token, second_pending.token);
    assert_eq!(app.tabs[0].pending_spawn_op, Some(second_pending.token));

    let (stale_id, stale_handle) =
        SessionManager::spawn_engine_detached(cfg.clone(), app.session_manager.event_sender())
            .await
            .expect("spawn stale");
    assert_eq!(
        app.finish_tab_reset(first_pending, Ok((stale_id, stale_handle))),
        None
    );
    assert_eq!(app.tabs[0].pending_spawn_op, Some(second_pending.token));

    let (fresh_id, fresh_handle) =
        SessionManager::spawn_engine_detached(cfg, app.session_manager.event_sender())
            .await
            .expect("spawn fresh");
    assert_eq!(
        app.finish_tab_reset(second_pending, Ok((fresh_id.clone(), fresh_handle))),
        Some(fresh_id)
    );
    assert!(app.tabs[0].pending_spawn_op.is_none());
    app.session_manager
        .shutdown_all(std::time::Duration::from_millis(50))
        .await
        .expect("shutdown");
}
