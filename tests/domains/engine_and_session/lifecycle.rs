use std::time::Duration;
use tokio::sync::mpsc;

use frontal::engine::{
    kill_registered_subprocesses, register_child_pgid, unregister_child_pgid, AcpEngine,
};
use frontal::protocol::{EngineEvent, SessionId, StreamEvent};
use frontal::session::{SessionManager, SessionStatus};
use frontal::transport::{EngineConfig, EngineError, FixtureReplayEngine, ReplayMode};

#[cfg(unix)]
use crate::common::mock_script::write_mock_bash;
use crate::common::{TempDirGuard, TempFileGuard, PGID_TEST_LOCK};

#[tokio::test]
async fn test_fixture_replay_engine_immediate_and_turn_gated() {
    let fixtures = vec![
        r#"{"event":"init","conversation_id":"c1","init":{"tools":["read_file"]}}"#.to_string(),
        r#"{"event":"step_update","step_update":{"conversation_id":"c1","step_index":1,"state":"DONE","step_type":"agent_response","text_delta":"answer 1"}}"#.to_string(),
        r#"{"event":"result","result":{"conversation_id":"c1","status":"SUCCESS","response":"answer 1"}}"#.to_string(),
        r#"{"event":"step_update","step_update":{"conversation_id":"c1","step_index":2,"state":"DONE","step_type":"agent_response","text_delta":"answer 2"}}"#.to_string(),
        r#"{"event":"result","result":{"conversation_id":"c1","status":"SUCCESS","response":"answer 2"}}"#.to_string(),
    ];

    let session_id = SessionId::new();
    let (tx, mut rx) = mpsc::channel(100);
    let mut replay =
        FixtureReplayEngine::from_lines(session_id.clone(), fixtures, ReplayMode::TurnGated, tx);

    replay.start().await.unwrap();
    let init_env = rx.recv().await.unwrap();
    assert_eq!(init_env.session_id, session_id);
    assert!(matches!(
        *match init_env.event {
            EngineEvent::Stream(s) => s,
            _ => panic!(),
        },
        StreamEvent::Init(_)
    ));

    replay.send_prompt("first prompt").await.unwrap();
    let step1 = rx.recv().await.unwrap();
    assert_eq!(
        match step1.event {
            EngineEvent::Stream(s) => s.text_delta().map(|t| t.to_string()),
            _ => None,
        },
        Some("answer 1".to_string())
    );
    let res1 = rx.recv().await.unwrap();
    assert!(matches!(
        *match res1.event {
            EngineEvent::Stream(s) => s,
            _ => panic!(),
        },
        StreamEvent::Result(_)
    ));

    replay.send_prompt("second prompt").await.unwrap();
    let step2 = rx.recv().await.unwrap();
    assert_eq!(
        match step2.event {
            EngineEvent::Stream(s) => s.text_delta().map(|t| t.to_string()),
            _ => None,
        },
        Some("answer 2".to_string())
    );
    let res2 = rx.recv().await.unwrap();
    assert!(matches!(
        *match res2.event {
            EngineEvent::Stream(s) => s,
            _ => panic!(),
        },
        StreamEvent::Result(_)
    ));
}

#[tokio::test]
async fn test_fixture_replay_engine_cancellation() {
    let lines = [
        r#"{"event":"init","conversation_id":"cancel-conv"}"#,
        r#"{"event":"step_update","step_update":{"step_index":1,"type":"thought","thought":"thinking..."}}"#,
        r#"{"event":"result","result":{"status":"success"}}"#,
    ];
    let fixture_guard = TempFileGuard::new("fixture_cancel", "jsonl", &lines.join("\n"));

    let session_id = SessionId::new();
    let (tx, mut rx) = mpsc::channel(100);

    let mut engine =
        FixtureReplayEngine::from_file(session_id, fixture_guard.path(), ReplayMode::TurnGated, tx)
            .unwrap();

    engine.start().await.unwrap();
    let init_env = rx.recv().await.unwrap();
    match init_env.event {
        EngineEvent::Stream(s) => match *s {
            StreamEvent::Init(ev) => {
                assert_eq!(ev.conversation_id.as_deref(), Some("cancel-conv"));
            }
            other => panic!("Expected Init event, got: {:?}", other),
        },
        other => panic!("Expected Stream event, got: {:?}", other),
    }

    engine.interrupt().unwrap();
    let _ = engine.shutdown();

    let timeout_res = tokio::time::timeout(Duration::from_millis(50), rx.recv()).await;
    assert!(timeout_res.is_err() || timeout_res.unwrap().is_none());
}

#[tokio::test]
async fn test_session_manager_multiple_sessions_multiplexing() {
    let mut manager = SessionManager::new();

    let lines1 = vec![
        r#"{"event":"init","conversation_id":"conv-1"}"#.to_string(),
        r#"{"event":"result","result":{"conversation_id":"conv-1","status":"SUCCESS","response":"res1"}}"#.to_string(),
    ];
    let lines2 = vec![
        r#"{"event":"init","conversation_id":"conv-2"}"#.to_string(),
        r#"{"event":"result","result":{"conversation_id":"conv-2","status":"SUCCESS","response":"res2"}}"#.to_string(),
    ];

    let s1 = manager
        .create_replay_session_from_lines(lines1, ReplayMode::TurnGated)
        .await
        .unwrap();
    let s2 = manager
        .create_replay_session_from_lines(lines2, ReplayMode::TurnGated)
        .await
        .unwrap();

    assert_ne!(s1, s2);
    assert_eq!(manager.active_session_id(), Some(&s1));

    manager.set_active_session(s2.clone());
    assert_eq!(manager.active_session_id(), Some(&s2));

    manager.send_prompt(&s1, "prompt 1").await.unwrap();
    manager.send_prompt(&s2, "prompt 2").await.unwrap();

    let mut received_s1 = false;
    let mut received_s2 = false;

    for _ in 0..4 {
        if let Some(env) = manager.recv().await {
            if env.session_id == s1 {
                received_s1 = true;
            }
            if env.session_id == s2 {
                received_s2 = true;
            }
        }
    }

    assert!(received_s1);
    assert!(received_s2);

    let meta1 = manager.get_metadata(&s1).unwrap();
    assert_eq!(meta1.status, SessionStatus::Ready);
    assert_eq!(meta1.turns, 1);

    let meta2 = manager.get_metadata(&s2).unwrap();
    assert_eq!(meta2.status, SessionStatus::Ready);
    assert_eq!(meta2.turns, 1);
}

#[tokio::test]
async fn test_acp_grandchild_process_group_cleanup() {
    let _lock = PGID_TEST_LOCK.lock().await;
    let script_dir = TempDirGuard::new("grandchild_test");
    #[cfg(unix)]
    let (pid_guard, script_bin) = {
        let pid_guard = TempFileGuard::new("grandchild_pid", "txt", "");
        let pid_path = pid_guard.path().display().to_string().replace('\\', "/");
        let script = format!(
            "#!/usr/bin/env bash\nsleep 30 >/dev/null 2>&1 &\necho $! > \"{}\"\nwhile IFS= read -r _; do :; done\n",
            pid_path
        );
        let script_bin = write_mock_bash(script_dir.path(), "grandchild_test", &script);
        (pid_guard, script_bin)
    };
    #[cfg(windows)]
    let (lock_file, ready_file, script_bin) = {
        let lock_file = script_dir.path().join("acp_gc.lock");
        let ready_file = script_dir.path().join("acp_gc.ready");
        let lock_fwd = lock_file.to_string_lossy().replace('\\', "/");
        let ready_fwd = ready_file.to_string_lossy().replace('\\', "/");
        let py_src = format!(
            "import subprocess, sys, time\nsubprocess.Popen([sys.executable, '-c', \"import time; f=open('{}','wb'); open('{}','wb').close(); time.sleep(30)\"], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)\nfor _ in sys.stdin:\n    pass\n",
            lock_fwd, ready_fwd
        );
        let script_bin = crate::common::mock_script::write_mock_python(
            script_dir.path(),
            "grandchild_test",
            &py_src,
        );
        (lock_file, ready_file, script_bin)
    };

    let session_id = SessionId::new();
    let (tx, _rx) = mpsc::channel(100);
    let mut config = EngineConfig::new_isolated();
    config.agy_bin = script_bin;

    let mut engine = AcpEngine::spawn(session_id, config, tx).await.unwrap();

    #[cfg(unix)]
    let grandchild_pid = {
        let mut grandchild_pid = None;
        for _ in 0..100 {
            if let Ok(pid_str) = std::fs::read_to_string(pid_guard.path()) {
                if let Ok(pid) = pid_str.trim().parse::<i32>() {
                    grandchild_pid = Some(pid);
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let pid = grandchild_pid.expect("grandchild pid should be recorded");
        unsafe {
            assert_eq!(libc::kill(pid, 0), 0);
        }
        pid
    };

    #[cfg(windows)]
    {
        let mut locked = false;
        for _ in 0..160 {
            if ready_file.is_file() {
                locked = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(locked, "grandchild should acquire lock file");
        assert!(std::fs::remove_file(&lock_file).is_err());
    }
    let start = std::time::Instant::now();
    let _ = engine.shutdown(Duration::from_millis(200)).await;
    assert!(start.elapsed() < Duration::from_secs(3));
    #[cfg(unix)]
    {
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(unsafe { libc::kill(grandchild_pid, 0) }, -1);
    }
    #[cfg(windows)]
    {
        let mut released = false;
        for _ in 0..100 {
            if std::fs::remove_file(&lock_file).is_ok() {
                released = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(released, "ACP grandchild survived shutdown");
    }
}

#[test]
fn test_child_pgid_registry_and_kill_safeguard() {
    use std::process::Command;

    let _lock = PGID_TEST_LOCK.blocking_lock();
    #[cfg(unix)]
    let mut child = {
        use std::os::unix::process::CommandExt;
        Command::new("sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .expect("Failed to spawn sleep")
    };
    #[cfg(windows)]
    let mut child = Command::new(crate::common::mock_script::python_executable())
        .args(["-c", "import time; time.sleep(30)"])
        .spawn()
        .expect("Failed to spawn sleeper");
    let pid = child.id() as i32;

    register_child_pgid(pid);
    unregister_child_pgid(pid);
    kill_registered_subprocesses();

    #[cfg(unix)]
    unsafe {
        assert_eq!(
            libc::kill(pid, 0),
            0,
            "Unregistered child should not be killed by kill_registered_subprocesses"
        );
        let _ = libc::kill(pid, libc::SIGKILL);
    }
    #[cfg(windows)]
    {
        assert!(
            child.try_wait().unwrap().is_none(),
            "Unregistered child should not be killed by kill_registered_subprocesses"
        );
        let _ = child.kill();
    }
    let _ = child.wait();
}

#[test]
fn test_kill_registered_subprocesses_real_termination() {
    use std::process::Command;

    let _lock = PGID_TEST_LOCK.blocking_lock();
    #[cfg(unix)]
    let mut cmd = {
        let mut c = Command::new("sleep");
        c.arg("30");
        c
    };
    #[cfg(windows)]
    let mut cmd = {
        let mut c = Command::new(crate::common::mock_script::python_executable());
        c.args(["-c", "import time; time.sleep(30)"]);
        c
    };
    let (mut child, guard) =
        frontal::infra::process::spawn_std_isolated(&mut cmd).expect("Failed to spawn sleeper");
    let pid = guard.pgid();
    let _leaked_guard = std::mem::ManuallyDrop::new(guard);

    kill_registered_subprocesses();

    #[cfg(unix)]
    {
        let _ = child.wait();
        unsafe {
            let res = libc::kill(pid, 0);
            assert_eq!(res, -1);
        }
    }
    #[cfg(windows)]
    {
        let mut exited = false;
        for _ in 0..40 {
            if child.try_wait().unwrap().is_some() {
                exited = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if !exited {
            let _ = child.kill();
            let _ = child.wait();
        }
        assert!(exited, "Registered child should be terminated");
    }
    unregister_child_pgid(pid);
}

#[tokio::test]
async fn test_session_manager_get_engine_config() {
    let mut manager = SessionManager::new();
    let sid = SessionId::new();
    manager.register_mock_session(sid.clone());
    assert_eq!(manager.get_engine_config(&sid), None);
}

#[tokio::test]
async fn test_detach_and_shutdown_background_drained_by_shutdown_all() {
    let mut manager = SessionManager::new();
    let sid = SessionId::new();
    manager.register_mock_session(sid.clone());
    manager.detach_and_shutdown_background(&sid, std::time::Duration::from_millis(50));
    assert!(manager.get_metadata(&sid).is_none());
    manager
        .shutdown_all(std::time::Duration::from_millis(50))
        .await
        .expect("shutdown_all should await detached background tasks");
}

#[test]
fn test_dormant_metadata_lifecycle() {
    let mut manager = SessionManager::new();
    let sid = SessionId::new();
    let meta = frontal::infra::session::SessionMetadata {
        session_id: sid.clone(),
        conversation_id: Some("conv-dormant".to_string()),
        model: Some("gemini-3.8-flash-high".to_string()),
        mode: Some("default".to_string()),
        effort: Some("high".to_string()),
        turns: 1,
        last_prompt: None,
        status: frontal::infra::session::SessionStatus::Closed,
    };
    let cfg = frontal::transport::EngineConfig {
        conversation_id: Some("conv-dormant".to_string()),
        ..frontal::transport::EngineConfig::new_isolated()
    };
    assert!(manager.save_dormant_metadata(sid.clone(), meta, cfg));
    assert!(manager.is_dormant(&sid));
    assert!(!manager.is_replay_session(&sid));
    assert_eq!(
        manager
            .get_metadata(&sid)
            .and_then(|m| m.conversation_id.as_deref()),
        Some("conv-dormant")
    );
    assert_eq!(
        manager
            .get_engine_config(&sid)
            .and_then(|c| c.conversation_id),
        Some("conv-dormant".to_string())
    );
    manager.remove_dormant_metadata(&sid);
    assert!(!manager.is_dormant(&sid));
    assert!(manager.get_metadata(&sid).is_none());
}

#[test]
fn test_session_handle_drop_and_collision_outside_tokio_runtime() {
    let mut manager = SessionManager::new();
    let sid = SessionId::new();
    let meta = frontal::infra::session::SessionMetadata {
        session_id: sid.clone(),
        conversation_id: Some("conv-sync-drop".to_string()),
        model: None,
        mode: None,
        effort: None,
        turns: 0,
        last_prompt: None,
        status: SessionStatus::Ready,
    };
    assert!(manager.save_dormant_metadata(sid.clone(), meta, EngineConfig::new_isolated()));
    assert!(manager.is_dormant(&sid));
    manager.register_mock_session(sid.clone());
    assert!(!manager.is_dormant(&sid));
    manager.register_mock_session(sid.clone());
    drop(manager);
}

#[tokio::test]
async fn test_closed_session_rejects_prompt_and_preserves_metadata() {
    let mut manager = SessionManager::new();
    let sid = SessionId::new();
    manager.register_mock_session(sid.clone());
    manager.set_session_status(&sid, SessionStatus::Closed);

    assert!(matches!(
        manager.dispatch_prompt_sync(&sid, "hello sync"),
        Err(EngineError::ProcessNotRunning)
    ));
    assert!(matches!(
        manager.send_prompt(&sid, "hello async").await,
        Err(EngineError::ProcessNotRunning)
    ));
    let meta = manager.get_metadata(&sid).expect("metadata exists");
    assert_eq!(meta.status, SessionStatus::Closed);
    assert_eq!(meta.last_prompt, None);

    manager
        .shutdown_all(Duration::from_millis(50))
        .await
        .expect("shutdown_all");
}

#[tokio::test]
async fn test_attach_engine_collision_clears_dormant_and_commits_prompt_on_ok() {
    let mut manager = SessionManager::new();
    let sid = SessionId::new();
    let meta = frontal::infra::session::SessionMetadata {
        session_id: sid.clone(),
        conversation_id: Some("conv-collide".to_string()),
        model: None,
        mode: None,
        effort: None,
        turns: 0,
        last_prompt: None,
        status: SessionStatus::Closed,
    };
    assert!(manager.save_dormant_metadata(sid.clone(), meta, EngineConfig::new_isolated()));
    assert!(manager.is_dormant(&sid));

    manager.register_mock_session(sid.clone());
    assert!(!manager.is_dormant(&sid));

    manager
        .dispatch_prompt_sync(&sid, "first prompt")
        .expect("ready mock accepts prompt");
    let updated = manager.get_metadata(&sid).expect("metadata exists");
    assert_eq!(updated.status, SessionStatus::RunningTurn);
    assert_eq!(updated.last_prompt.as_deref(), Some("first prompt"));

    manager.register_mock_session(sid.clone());
    manager
        .shutdown_all(Duration::from_millis(50))
        .await
        .expect("shutdown_all drains overwritten handle");
}
