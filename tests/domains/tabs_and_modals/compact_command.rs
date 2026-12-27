use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use frontal::config::BackendKind;
use frontal::core::backend::CompactPolicy;
use frontal::protocol::SessionId;
use frontal::session::SessionManager;
use frontal::transport::EngineConfig;
use frontal::ui::app::{App, AppAction};
use frontal::ui::autocomplete::AutocompletePopover;
use frontal::ui::modal::CommandsModal;
use frontal::ui::tab::TurnEvent;

use crate::common::mock_script::write_mock_bash;
use crate::common::{press_key, test_app, TempDirGuard};

fn write_mock_agy_binary(
    name: &str,
    compact_exit: i32,
    compact_out: &str,
) -> (TempDirGuard, PathBuf) {
    let body = format!(
        "#!/usr/bin/env bash\n\
         if [[ \"${{1:-}}\" == \"--conversation\" ]]; then\n\
           if [[ \"{exit_code}\" -eq 0 ]]; then\n\
             echo \"{msg}\"\n\
           else\n\
             echo \"{msg}\" >&2\n\
           fi\n\
           exit {exit_code}\n\
         fi\n\
         if [[ \"${{1:-}}\" == \"acp\" ]]; then\n\
           while IFS= read -r line; do\n\
             if [[ \"$line\" == *'\"method\":\"initialize\"'* ]]; then\n\
               echo '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"protocolVersion\":1,\"agentCapabilities\":{{\"loadSession\":true}}}}}}'\n\
             elif [[ \"$line\" == *'\"method\":\"session/load\"'* ]]; then\n\
               echo '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"sessionId\":\"conv-compact-99\"}}}}'\n\
             elif [[ \"$line\" == *'\"method\":\"session/new\"'* ]]; then\n\
               echo '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"sessionId\":\"conv-compact-99\"}}}}'\n\
             fi\n\
           done\n\
           exit 0\n\
         fi\n\
         exit 1\n",
        exit_code = compact_exit,
        msg = compact_out
    );
    let dir = TempDirGuard::new(&format!("frontal_mock_agy_compact_{}", name));
    let bin = write_mock_bash(dir.path(), "agy", &body);
    (dir, bin)
}

#[test]
fn test_compact_command_discovery_autocomplete_palette_and_help() {
    let suggestions = AutocompletePopover::filter_commands("/co");
    assert!(suggestions.iter().any(|item| item.label == "/compact"));

    let mut commands = CommandsModal::new();
    for c in ['c', 'o', 'm', 'p', 'a', 'c', 't'] {
        commands.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
    }
    let filtered = commands.filtered_indices();
    assert!(filtered
        .iter()
        .any(|&idx| commands.items[idx].id == "compact_session"));

    let (mut app, _) = test_app();
    app.active_tab_mut().editor.insert_str("/help");
    assert_eq!(
        app.handle_terminal_event(press_key(KeyCode::Enter, KeyModifiers::NONE)),
        None
    );
    assert!(
        app.active_tab()
            .cache
            .blocks()
            .iter()
            .any(|b| b.kind == frontal::ui::cache::BlockKind::Notice
                && b.content.contains("/compact"))
    );
}

#[test]
fn test_compact_command_opencode_displays_auto_managed_notice() {
    let (mut app, _) = test_app();
    app.active_tab_mut().backend = BackendKind::OpenCode;
    app.active_tab_mut().editor.insert_str("/compact");
    let action = app.handle_terminal_event(press_key(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(action, None);

    let expected = match BackendKind::OpenCode.descriptor().compact_policy {
        CompactPolicy::AutoManaged(msg) => msg,
        CompactPolicy::ManualRespawn => "",
    };
    assert_eq!(app.active_tab().status_text, expected);
    assert!(app
        .active_tab()
        .cache
        .blocks()
        .iter()
        .any(|b| b.kind == frontal::ui::cache::BlockKind::Notice && b.content.contains(expected)));
    let total = app.active_tab_mut().cache.ensure_visual_lines(80);
    let rendered: String = app
        .active_tab()
        .cache
        .visible_slice(0, total)
        .iter()
        .map(|l| {
            l.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(rendered.contains("● Info: "));
    assert!(rendered.contains("automatically"));
    assert!(!rendered.contains("Error:"));
}

#[test]
fn test_compact_command_agy_pre_flight_guards() {
    let (mut app, sid) = test_app();
    app.active_tab_mut().backend = BackendKind::Agy;

    app.active_tab_mut().editor.insert_str("/compact extra");
    assert_eq!(
        app.handle_terminal_event(press_key(KeyCode::Enter, KeyModifiers::NONE)),
        None
    );
    assert!(app
        .active_tab()
        .status_text
        .contains("Unknown command: /compact"));

    app.active_tab_mut().editor.insert_str("/compact");
    assert_eq!(
        app.handle_terminal_event(press_key(KeyCode::Enter, KeyModifiers::NONE)),
        None
    );
    assert!(app
        .active_tab()
        .status_text
        .contains("No active conversation"));

    app.session_manager.set_session_metadata(
        &sid,
        Some("conv-guard-1".to_string()),
        None,
        None,
        None,
    );
    app.active_tab_mut().transition_turn(TurnEvent::Submit);
    app.active_tab_mut().editor.insert_str("/compact");
    assert_eq!(
        app.handle_terminal_event(press_key(KeyCode::Enter, KeyModifiers::NONE)),
        None
    );
    assert!(app
        .active_tab()
        .status_text
        .contains("Cannot compact while a turn is active"));

    app.active_tab_mut()
        .transition_turn(TurnEvent::RespawnReset);
    let token = app.active_tab_mut().bump_generation();
    app.active_tab_mut().pending_spawn_op = Some(token);
    app.active_tab_mut().editor.insert_str("/compact");
    assert_eq!(
        app.handle_terminal_event(press_key(KeyCode::Enter, KeyModifiers::NONE)),
        None
    );
    assert!(app.active_tab().status_text.contains("already in progress"));

    app.active_tab_mut().pending_spawn_op = None;
    app.active_tab_mut().editor.insert_str("/compact");
    let action = app.handle_terminal_event(press_key(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(action, Some(AppAction::CompactSession));
    assert_eq!(
        app.active_tab().status_text,
        "Compacting conversation context..."
    );
}

#[tokio::test]
async fn test_compact_active_session_agy_success_and_failure_reconnect_preserve_uuid() {
    let _lock = crate::common::PGID_TEST_LOCK.lock().await;
    let (_ok_dir, ok_bin) = write_mock_agy_binary("ok", 0, "Context compacted to 1.2k tokens.");
    let mut manager = SessionManager::new();
    let cfg = EngineConfig {
        backend: BackendKind::Agy,
        agy_bin: ok_bin,
        conversation_id: Some("conv-compact-99".to_string()),
        ..EngineConfig::new_isolated()
    };
    let (raw_sid, handle) = SessionManager::spawn_engine_detached(cfg, manager.event_sender())
        .await
        .unwrap();
    let sid = manager.attach_engine(raw_sid, handle, true);
    manager.set_session_metadata(
        &sid,
        Some("conv-compact-99".to_string()),
        None,
        None,
        Some("auto".to_string()),
    );
    let mut app = App::new_isolated(manager, sid);
    app.active_tab_mut().cache.push_user_message("hello before");

    let new_sid = app.compact_active_session().await.unwrap().unwrap();
    assert_eq!(
        app.session_manager
            .get_metadata(&new_sid)
            .and_then(|m| m.conversation_id.as_deref()),
        Some("conv-compact-99")
    );
    assert_eq!(app.active_tab().status_text, "Context compacted");
    assert!(app
        .active_tab()
        .cache
        .blocks()
        .iter()
        .any(|b| b.content.contains("hello before")));
    assert!(app
        .active_tab()
        .cache
        .blocks()
        .iter()
        .any(|b| b.content.contains("Context compacted to 1.2k tokens.")));

    let _ = app
        .session_manager
        .shutdown_all(std::time::Duration::from_millis(200))
        .await;

    let (_fail_dir, fail_bin) = write_mock_agy_binary("fail", 1, "context db temporarily locked");
    let mut manager_fail = SessionManager::new();
    let cfg_fail = EngineConfig {
        backend: BackendKind::Agy,
        agy_bin: fail_bin,
        conversation_id: Some("conv-compact-99".to_string()),
        ..EngineConfig::new_isolated()
    };
    let (raw_sid_fail, handle_fail) =
        SessionManager::spawn_engine_detached(cfg_fail, manager_fail.event_sender())
            .await
            .unwrap();
    let sid_fail: SessionId = manager_fail.attach_engine(raw_sid_fail, handle_fail, true);
    manager_fail.set_session_metadata(
        &sid_fail,
        Some("conv-compact-99".to_string()),
        None,
        None,
        Some("auto".to_string()),
    );
    let mut app_fail = App::new_isolated(manager_fail, sid_fail);
    let reconnected_sid = app_fail.compact_active_session().await.unwrap().unwrap();
    assert_eq!(
        app_fail
            .session_manager
            .get_metadata(&reconnected_sid)
            .and_then(|m| m.conversation_id.as_deref()),
        Some("conv-compact-99")
    );
    assert!(app_fail
        .active_tab()
        .status_text
        .contains("Compact failed (session reconnected)"));
    assert!(app_fail
        .active_tab()
        .cache
        .blocks()
        .iter()
        .any(|b| b.content.contains("context db temporarily locked")));

    let _ = app_fail
        .session_manager
        .shutdown_all(std::time::Duration::from_millis(200))
        .await;
}

#[tokio::test]
async fn test_compact_renders_progress_blocks_concurrent_mode_and_preserves_user_backend() {
    let _lock = crate::common::PGID_TEST_LOCK.lock().await;
    let (_ok_dir, ok_bin) = write_mock_agy_binary("preserve", 0, "Compacted cleanly.");
    let mut manager = SessionManager::new();
    let cfg = EngineConfig {
        backend: BackendKind::Agy,
        agy_bin: ok_bin,
        conversation_id: Some("conv-compact-preserve".to_string()),
        ..EngineConfig::new_isolated()
    };
    let (raw_sid, handle) = SessionManager::spawn_engine_detached(cfg, manager.event_sender())
        .await
        .unwrap();
    let sid = manager.attach_engine(raw_sid, handle, true);
    manager.set_session_metadata(
        &sid,
        Some("conv-compact-preserve".to_string()),
        None,
        None,
        Some("auto".to_string()),
    );
    let mut app = App::new_isolated(manager, sid);
    app.user_config.backend = BackendKind::OpenCode;
    app.active_tab_mut().cache.push_user_message("/compact");
    let token = app.active_tab().op_token();
    app.active_tab_mut().pending_spawn_op = Some(token);
    app.active_tab_mut().status_text = String::from("Compacting conversation context...");

    let (_, frame_text) = crate::common::render_app(&mut app, 100, 30);
    assert!(frame_text.contains("Compacting conversation context..."));

    app.active_tab_mut().editor.insert_str("/mode plan");
    assert_eq!(
        app.handle_terminal_event(press_key(KeyCode::Enter, KeyModifiers::NONE)),
        None
    );
    assert!(app
        .active_tab()
        .cache
        .blocks()
        .iter()
        .any(|b| b.content.contains("Session operation already in progress.")));

    app.active_tab_mut().pending_spawn_op = None;
    let _ = app.compact_active_session().await.unwrap().unwrap();
    assert_eq!(app.user_config.backend, BackendKind::OpenCode);

    let _ = app
        .session_manager
        .shutdown_all(std::time::Duration::from_millis(200))
        .await;
}
