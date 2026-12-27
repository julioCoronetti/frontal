use frontal::infra::model_catalog::load_from_path_detailed;
use frontal::model_catalog::ModelCatalog;
use frontal::model_spec::ContextSemaphore;
use frontal::protocol::{
    EngineEvent, ResultData, ResultEvent, ResultStatus, SessionEnvelope, StreamEvent, TokenUsage,
};
use rusqlite::Connection;

const V5_GZIP_BASE64_FIXTURE: &str = "H4sIAAAAAAACA4uuVsrMS8tXslIAMlKAlFJ+QWpecn5Kqm56vlKtjoJSLpCdUwyUiYapSElNLShOTc3WLTPRM9RNy0kszlCCKfR0waOioCi/LDMltQiiCNkioGROZm5mCdgdyfl5JakVILahARgAZfNLSwpKQULGFiZAkdra2NpYAMkcQ6C8AAAA";

fn gzip_stored_base64(payload: &[u8]) -> String {
    let mut bytes = vec![0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff];
    let len = payload.len() as u16;
    let nlen = !len;
    bytes.push(0x01);
    bytes.extend_from_slice(&len.to_le_bytes());
    bytes.extend_from_slice(&nlen.to_le_bytes());
    bytes.extend_from_slice(payload);
    bytes.extend_from_slice(&[0u8; 8]);
    frontal::protocol::acp::encode_base64(&bytes)
}

#[test]
fn test_parse_catalog_v2_body_string_and_object() {
    let body_obj = serde_json::json!({
        "opencode-go": {
            "models": {
                "deepseek-v4.1-flash": { "limit": { "context": 1_000_000 } }
            }
        }
    });
    let from_string = ModelCatalog::parse_catalog_detailed(
        &serde_json::json!({ "body": body_obj.to_string() }).to_string(),
    )
    .expect("string body should parse");
    assert_eq!(
        from_string.get("opencode-go/deepseek-v4.1-flash"),
        Some(1_000_000)
    );

    let from_object =
        ModelCatalog::parse_catalog_detailed(&serde_json::json!({ "body": body_obj }).to_string())
            .expect("object body should parse");
    assert_eq!(
        from_object.get("opencode-go/deepseek-v4.1-flash"),
        Some(1_000_000)
    );
    assert_eq!(from_object.get("deepseek-v4.1-flash"), Some(1_000_000));
}

#[test]
fn test_parse_catalog_v5_gzip_and_db_version_precedence() {
    let v5_envelope = serde_json::json!({
        "version": "2.5.0",
        "base": V5_GZIP_BASE64_FIXTURE
    })
    .to_string();
    let parsed =
        ModelCatalog::parse_catalog_detailed(&v5_envelope).expect("v5 gzip catalog should parse");
    assert_eq!(
        parsed.get("opencode-go/deepseek-v4.1-flash"),
        Some(1_000_000)
    );
    assert_eq!(parsed.get("deepseek-v4.1-flash"), Some(1_000_000));

    let stored_payload = serde_json::json!([
        {
            "info": { "id": "opencode-go" },
            "models": [
                {
                    "id": "deepseek-v4-pro",
                    "modelID": "deepseek-v4-pro",
                    "providerID": "opencode-go",
                    "limit": { "context": 512_000 }
                }
            ]
        }
    ])
    .to_string();
    let stored_envelope = serde_json::json!({
        "version": "2.5.0",
        "base": gzip_stored_base64(stored_payload.as_bytes())
    })
    .to_string();
    let parsed_stored = ModelCatalog::parse_catalog_detailed(&stored_envelope)
        .expect("v5 stored-block gzip catalog should parse");
    assert_eq!(
        parsed_stored.get("opencode-go/deepseek-v4-pro"),
        Some(512_000)
    );

    let guard = crate::common::TempDirGuard::new("model_catalog_v5");
    let db_path = guard.path().join("opencode.db");
    let conn = Connection::open(&db_path).expect("open temp sqlite");
    conn.execute("CREATE TABLE kv (key TEXT PRIMARY KEY, value TEXT)", [])
        .expect("create kv");
    let v2_envelope = serde_json::json!({
        "body": serde_json::json!({
            "opencode-go": {
                "models": {
                    "deepseek-v4.1-flash": { "limit": { "context": 128_000 } }
                }
            }
        })
        .to_string()
    })
    .to_string();
    conn.execute(
        "INSERT INTO kv (key, value) VALUES (?1, ?2)",
        ["models-dev:v2:catalog", v2_envelope.as_str()],
    )
    .expect("insert v2");
    conn.execute(
        "INSERT INTO kv (key, value) VALUES (?1, ?2)",
        ["models-dev:v5:catalog", v5_envelope.as_str()],
    )
    .expect("insert v5");

    let loaded = load_from_path_detailed(&db_path).expect("v5 should take precedence over v2");
    assert_eq!(
        loaded.get("opencode-go/deepseek-v4.1-flash"),
        Some(1_000_000)
    );

    conn.execute(
        "UPDATE kv SET value = ?1 WHERE key = 'models-dev:v5:catalog'",
        ["{corrupt"],
    )
    .expect("corrupt v5");
    let fallback = load_from_path_detailed(&db_path).expect("should fall back to valid v2");
    assert_eq!(
        fallback.get("opencode-go/deepseek-v4.1-flash"),
        Some(128_000)
    );
}

#[test]
fn test_catalog_failure_diagnostic_retry_and_indicator_recovery() {
    let (mut app, _) = crate::common::test_app();
    app.active_tab_mut()
        .cache
        .push_user_message("check deepseek context");
    app.user_config.model = "opencode-go/deepseek-v4.1-flash".to_string();
    let session_id = app.active_session_id().clone();
    app.session_manager.set_session_metadata(
        &session_id,
        None,
        Some("opencode-go/deepseek-v4.1-flash".to_string()),
        None,
        None,
    );
    app.active_tab_mut().last_turn_usage = Some(TokenUsage {
        input_tokens: 933_466,
        total_tokens: 933_466,
        ..Default::default()
    });

    app.set_model_catalog_result(Err(String::from("no models-dev:*:catalog key found")));
    assert!(app.model_catalog_error.is_some());
    assert!(app.active_tab().status_text.contains("Catalog unavailable"));

    let (_, failed_sidebar) = crate::common::render_app(&mut app, 120, 30);
    assert!(failed_sidebar.contains("window unknown"));
    assert!(failed_sidebar.contains("catalog unavailable"));
    assert!(!failed_sidebar.contains("Run /compact"));

    app.request_model_catalog_retry_if_needed();
    assert!(app.take_model_catalog_retry());
    assert!(!app.take_model_catalog_retry());

    let catalog = ModelCatalog::parse_catalog_detailed(
        &serde_json::json!({ "version": "2.5.0", "base": V5_GZIP_BASE64_FIXTURE }).to_string(),
    )
    .expect("fixture catalog");
    app.set_model_catalog_result(Ok(catalog));
    assert!(app.model_catalog_error.is_none());
    assert_eq!(
        app.active_model_spec().semaphore(933_466),
        Some(ContextSemaphore::Red)
    );

    let (_, recovered_sidebar) = crate::common::render_app(&mut app, 120, 30);
    assert!(recovered_sidebar.contains("93% used"));
    assert!(!recovered_sidebar.contains("catalog unavailable"));
    assert!(recovered_sidebar.contains("Run /compact"));

    app.sidebar_visible = false;
    let (_, recovered_footer) = crate::common::render_app(&mut app, 120, 30);
    assert!(recovered_footer.contains("/compact"));
}

#[test]
fn test_persist_completed_turn_records_catalog_resolved_context_window() {
    let guard = crate::common::TempDirGuard::new("catalog_telemetry_persist");
    let db_path = guard.path().join("history.db");
    let (mut app, _) = crate::common::test_app();
    app.history = frontal::infra::history::PromptHistory::open(&db_path).expect("open history db");

    let session_id = app.active_session_id().clone();
    app.session_manager.set_session_metadata(
        &session_id,
        Some("ses_cat_persist".to_string()),
        Some("opencode-go/deepseek-v4.1-flash".to_string()),
        None,
        None,
    );

    let catalog = ModelCatalog::parse_catalog_detailed(
        &serde_json::json!({ "version": "2.5.0", "base": V5_GZIP_BASE64_FIXTURE }).to_string(),
    )
    .expect("fixture catalog");
    app.set_model_catalog(catalog);
    assert_eq!(app.active_tab().context_window_hint, None);

    app.handle_engine_envelope(SessionEnvelope {
        session_id: session_id.clone(),
        event: EngineEvent::Stream(Box::new(StreamEvent::Result(ResultEvent {
            conversation_id: Some("ses_cat_persist".to_string()),
            result: Some(ResultData {
                status: Some(ResultStatus::Success),
                usage: Some(TokenUsage {
                    input_tokens: 400_000,
                    output_tokens: 1_200,
                    total_tokens: 401_200,
                    ..Default::default()
                }),
                duration_seconds: Some(2.0),
                ..Default::default()
            }),
        }))),
    });

    app.history.flush();
    let conn = Connection::open(&db_path).expect("reopen history db");
    let payload: String = conn
        .query_row(
            "SELECT payload FROM conversation_telemetry WHERE conversation_id = ?1",
            ["ses_cat_persist"],
            |row| row.get(0),
        )
        .expect("telemetry row should be persisted");
    let snapshot: frontal::infra::history::TelemetrySnapshot =
        serde_json::from_str(&payload).expect("valid telemetry json");
    assert_eq!(snapshot.context_window, Some(1_000_000));
}

#[tokio::test]
async fn test_catalog_retry_fires_after_respawn_from_heuristic_model_and_config_override_wins() {
    let (mut app, _) = crate::common::test_app();
    app.user_config.model = "gemini-3.8-flash-high".to_string();
    app.set_model_catalog_result(Err(String::from("db locked at startup")));
    app.request_model_catalog_retry_if_needed();
    assert!(!app.take_model_catalog_retry());

    let _ = app
        .respawn_active_session(
            None,
            Some("opencode-go/deepseek-v4.1-flash".to_string()),
            None,
            None,
        )
        .await
        .unwrap();
    assert!(app.take_model_catalog_retry());

    app.user_config
        .context_windows
        .push(("opencode-go/deepseek-v4.1-flash".to_string(), 256_000));
    app.history.record_telemetry(
        "ses_override_win",
        frontal::infra::history::TelemetrySnapshot {
            last: TokenUsage {
                total_tokens: 100_000,
                ..Default::default()
            },
            context_window: Some(1_000_000),
            model: Some("opencode-go/deepseek-v4.1-flash".to_string()),
            ..Default::default()
        },
    );
    app.history.flush();
    let _ = app
        .respawn_active_session(Some("ses_override_win".to_string()), None, None, None)
        .await
        .unwrap();
    assert_eq!(app.active_tab().context_window_hint, None);
    assert_eq!(app.active_model_spec().usable(), Some(256_000));
}
