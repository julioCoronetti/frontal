use std::time::Duration;

use frontal::config::BackendKind;
use frontal::infra::session::{SessionManager, SessionStatus};
use frontal::protocol::{
    EngineEvent, InitData, InitEvent, SessionEnvelope, SessionId, StreamEvent,
};
use frontal::transport::EngineConfig;
use frontal::ui::app::App;

#[tokio::test]
async fn test_init_event_race_before_attach_preserved_100_iterations() {
    for iter in 0..100usize {
        let mut sm = SessionManager::new();
        let initial_sid = SessionId::new();
        sm.register_mock_session(initial_sid.clone());
        let mut app = App::new_isolated(sm, initial_sid);
        let tx = app.session_manager.event_sender();
        let (bg_tx, mut bg_rx) = tokio::sync::mpsc::channel(1);
        let conv_id = format!("conv-race-{}", iter);
        let cfg = EngineConfig {
            backend: BackendKind::OpenCode,
            conversation_id: Some(conv_id.clone()),
            ..EngineConfig::new_isolated()
        };
        let tx_clone = tx.clone();
        let conv_clone = conv_id.clone();
        tokio::spawn(async move {
            let (sid, handle) = SessionManager::spawn_engine_detached(cfg, tx_clone.clone())
                .await
                .expect("spawn opencode detached");
            let _ = tx_clone
                .send(SessionEnvelope {
                    session_id: sid.clone(),
                    event: EngineEvent::Stream(Box::new(StreamEvent::Init(InitEvent {
                        conversation_id: Some(conv_clone),
                        init: Some(InitData {
                            permission_mode: Some("plan".to_string()),
                            model: Some("test-served-model".to_string()),
                            context_window: Some(128_000),
                            ..InitData::default()
                        }),
                    }))),
                })
                .await;
            tokio::task::yield_now().await;
            let _ = bg_tx.send((sid, handle)).await;
        });

        let mut attached_sid = None;
        for _ in 0..8 {
            if let Some(sid) = &attached_sid {
                let ready = app
                    .session_manager
                    .get_metadata(sid)
                    .is_some_and(|m| m.status != SessionStatus::Initializing)
                    && app.tabs.iter().any(|t| {
                        &t.session_id == sid
                            && t.served_model.as_deref() == Some("test-served-model")
                            && t.context_window_hint == Some(128_000)
                    });
                if ready {
                    break;
                }
            }
            tokio::select! {
                biased;
                maybe_env = app.session_manager.recv() => {
                    if let Some(env) = maybe_env {
                        app.handle_engine_envelope(env);
                    }
                }
                Some((sid, handle)) = bg_rx.recv(), if attached_sid.is_none() => {
                    app.session_manager.attach_engine(sid.clone(), handle, false);
                    match iter % 3 {
                        0 => {
                            app.add_tab(sid.clone(), None);
                        }
                        1 => {
                            app.tabs[0].session_id = sid.clone();
                            app.session_manager.set_active_session(sid.clone());
                        }
                        _ => {
                            app.tabs[0].session_id = sid.clone();
                            app.session_manager.set_active_session(sid.clone());
                        }
                    }
                    attached_sid = Some(sid);
                }
            }
        }
        let sid = attached_sid.expect("spawn completed");
        let meta = app.session_manager.get_metadata(&sid).expect("meta");
        assert_ne!(meta.status, SessionStatus::Initializing, "iter {}", iter);
        assert_eq!(meta.conversation_id.as_deref(), Some(conv_id.as_str()));
        let tab = app.tabs.iter().find(|t| t.session_id == sid).expect("tab");
        assert_eq!(tab.served_model.as_deref(), Some("test-served-model"));
        assert_eq!(tab.context_window_hint, Some(128_000));
        app.session_manager
            .shutdown_all(Duration::from_millis(50))
            .await
            .expect("shutdown");
    }
}
