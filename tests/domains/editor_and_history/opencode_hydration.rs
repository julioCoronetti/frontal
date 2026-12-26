use rusqlite::Connection;

use frontal::config::BackendKind;
use frontal::infra::history::opencode::{load_opencode_messages_at, load_usage_at};
use frontal::infra::history::{
    load_hydration_data, PromptHistory, SessionRecord, StoredMessage, TitleSource,
};
use frontal::protocol::fnv1a_64;

use crate::common::TempDirGuard;

fn create_opencode_db_with_parts(path: &std::path::Path) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "CREATE TABLE session_v2 (
            id TEXT PRIMARY KEY,
            parent_id TEXT,
            title TEXT,
            model TEXT,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            time_archived INTEGER
        );
        CREATE TABLE session_message (
            id TEXT PRIMARY KEY,
            session_id TEXT NOT NULL,
            type TEXT NOT NULL,
            seq INTEGER NOT NULL,
            data TEXT NOT NULL
        );
        CREATE TABLE session_part (
            message_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            ordinal INTEGER NOT NULL,
            type TEXT NOT NULL,
            call_id TEXT,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL,
            data TEXT NOT NULL,
            PRIMARY KEY(message_id, ordinal)
        );",
    )
    .unwrap();
}

fn msg(role: &str, content: &str, turn_meta: Option<&str>) -> StoredMessage {
    StoredMessage {
        role: role.to_string(),
        content: content.to_string(),
        tool_name: None,
        tool_args: None,
        step_index: None,
        turn_meta: turn_meta.map(str::to_string),
    }
}

#[test]
fn test_opencode_session_part_resilience_to_nulls_malformed_json_and_user_parts() {
    let dir = TempDirGuard::new("opencode_parts_resilience");
    let db_path = dir.path().join("opencode.db");
    create_opencode_db_with_parts(&db_path);

    let conn = Connection::open(&db_path).unwrap();
    conn.execute(
        "INSERT INTO session_v2 (id, parent_id, title, model, time_created, time_updated)
         VALUES ('ses_res_1', NULL, 'Resilience Check', '{\"id\":\"glm-5.4\",\"providerID\":\"opencode-go\"}', 1000, 3000)",
        [],
    )
    .unwrap();
    conn.execute_batch(
        r#"
        INSERT INTO session_message (id, session_id, type, seq, data) VALUES
            ('u1', 'ses_res_1', 'user', 1, '{"text":null,"content":null}'),
            ('a1', 'ses_res_1', 'assistant', 2, 'not-valid-json'),
            ('a2', 'ses_res_1', 'assistant', 3, '{"time":null,"content":null,"model":{"providerID":"opencode-go","id":"glm-5.4"},"tokens":{"input":500,"output":42,"reasoning":null,"cache":null}}');
        INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data) VALUES
            ('u1', 'ses_res_1', 0, 'text', NULL, 1000, 1000, '{"text":"first user line"}'),
            ('u1', 'ses_res_1', 1, 'text', NULL, 1010, 1010, '{"text":"   "}'),
            ('u1', 'ses_res_1', 2, 'text', NULL, 1020, 1020, '{"text":"second user line"}'),
            ('a1', 'ses_res_1', 0, 'reasoning', NULL, 1100, 1100, '{"reasoning":"Fallback reasoning key"}'),
            ('a1', 'ses_res_1', 1, 'reasoning', NULL, 1110, 1110, '{"text":"   "}'),
            ('a1', 'ses_res_1', 2, 'tool', '   ', 1120, 1120, '{"name":"","tool":"grep","callID":"call_fallback_9","input":{"pattern":"fn"},"error":"no match"}'),
            ('a1', 'ses_res_1', 3, 'text', NULL, 1130, 1130, '{broken json'),
            ('a2', 'ses_res_1', 0, 'text', NULL, 1200, 1200, '{"text":"   "}'),
            ('a2', 'ses_res_1', 1, 'text', NULL, 1210, 1210, '{"text":"Recovered answer"}');
        "#,
    )
    .unwrap();

    let messages = load_opencode_messages_at(&db_path, "ses_res_1");
    assert_eq!(messages.len(), 4);
    assert_eq!(messages[0].role, "user");
    assert_eq!(messages[0].content, "first user line\nsecond user line");
    assert_eq!(messages[1].role, "thought");
    assert_eq!(messages[1].content, "Fallback reasoning key");
    assert_eq!(messages[2].role, "tool");
    assert_eq!(messages[2].tool_name.as_deref(), Some("grep"));
    assert_eq!(messages[2].step_index, Some(fnv1a_64("call_fallback_9")));
    assert_eq!(
        messages[2].tool_args.as_deref(),
        Some("{\"pattern\":\"fn\"}")
    );
    assert_eq!(messages[2].content, "no match");
    assert_eq!(messages[3].role, "assistant");
    assert_eq!(messages[3].content, "Recovered answer");
    assert!(messages[3].turn_meta.is_some());

    let (usage, model, duration) = load_usage_at(&db_path, "ses_res_1").unwrap();
    assert_eq!(usage.input_tokens, 500);
    assert_eq!(usage.output_tokens, 42);
    assert_eq!(usage.thinking_tokens, 0);
    assert_eq!(usage.cache_read_tokens, 0);
    assert_eq!(model.as_deref(), Some("opencode-go/glm-5.4"));
    assert_eq!(duration, None);
}

#[test]
fn test_hydration_heuristic_preserves_complete_local_and_upgrades_incomplete() {
    let _lock = crate::common::PGID_TEST_LOCK.blocking_lock();
    let dir = TempDirGuard::new("hydrate_heuristic_matrix");
    let _home = crate::common::EnvRestore::set("HOME", dir.path());
    let _xdg = crate::common::EnvRestore::remove("XDG_DATA_HOME");

    let oc_dir = dir.path().join(".local/share/opencode");
    std::fs::create_dir_all(&oc_dir).unwrap();
    let oc_db = oc_dir.join("opencode.db");
    let history_db = dir.path().join("history.db");
    create_opencode_db_with_parts(&oc_db);

    {
        let conn = Connection::open(&oc_db).unwrap();
        conn.execute_batch(
            r#"
            INSERT INTO session_v2 (id, parent_id, title, model, time_created, time_updated) VALUES
                ('ses_case_local_wins', NULL, 'Local Complete', '{"id":"glm-5.4","providerID":"opencode-go"}', 1000, 2000),
                ('ses_case_tool_only', NULL, 'External Tool Only', '{"id":"glm-5.4","providerID":"opencode-go"}', 1000, 2000),
                ('ses_case_ext_fixes', NULL, 'External Fixes Tie', '{"id":"glm-5.4","providerID":"opencode-go"}', 1000, 2000),
                ('ses_case_ext_richer', NULL, 'External Richer', '{"id":"glm-5.4","providerID":"opencode-go"}', 1000, 2000),
                ('ses_case_tie_local', NULL, 'Tie Keeps Local', '{"id":"glm-5.4","providerID":"opencode-go"}', 1000, 2000);
            INSERT INTO session_message (id, session_id, type, seq, data) VALUES
                ('m1', 'ses_case_local_wins', 'user', 1, '{"text":"u1"}'),
                ('m2', 'ses_case_local_wins', 'user', 2, '{"text":"u2"}'),
                ('m3', 'ses_case_local_wins', 'user', 3, '{"text":"u3"}'),
                ('t1', 'ses_case_tool_only', 'user', 1, '{"text":"run"}'),
                ('t2', 'ses_case_tool_only', 'assistant', 2, '{}'),
                ('f1', 'ses_case_ext_fixes', 'user', 1, '{"text":"q"}'),
                ('f2', 'ses_case_ext_fixes', 'assistant', 2, '{}'),
                ('r1', 'ses_case_ext_richer', 'user', 1, '{"text":"q"}'),
                ('r2', 'ses_case_ext_richer', 'assistant', 2, '{}'),
                ('e1', 'ses_case_tie_local', 'user', 1, '{"text":"q"}'),
                ('e2', 'ses_case_tie_local', 'assistant', 2, '{}');
            INSERT INTO session_part (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data) VALUES
                ('t2', 'ses_case_tool_only', 0, 'reasoning', NULL, 1000, 1000, '{"text":"thinking"}'),
                ('t2', 'ses_case_tool_only', 1, 'tool', 'c1', 1001, 1001, '{"tool":"read","state":{"output":"ok"}}'),
                ('t2', 'ses_case_tool_only', 2, 'tool', 'c2', 1002, 1002, '{"tool":"bash","state":{"output":"ok"}}'),
                ('f2', 'ses_case_ext_fixes', 0, 'text', NULL, 1000, 1000, '{"text":"external complete answer"}'),
                ('r2', 'ses_case_ext_richer', 0, 'reasoning', NULL, 1000, 1000, '{"text":"deep thought"}'),
                ('r2', 'ses_case_ext_richer', 1, 'tool', 'c3', 1001, 1001, '{"tool":"read","state":{"output":"ok"}}'),
                ('r2', 'ses_case_ext_richer', 2, 'text', NULL, 1002, 1002, '{"text":"richer external answer"}'),
                ('e2', 'ses_case_tie_local', 0, 'text', NULL, 1000, 1000, '{"text":"external equal answer"}');
            "#,
        )
        .unwrap();
    }

    let mut history = PromptHistory::open_with_external_dbs(&history_db, None, None).unwrap();
    for cid in [
        "ses_case_local_wins",
        "ses_case_tool_only",
        "ses_case_ext_fixes",
        "ses_case_ext_richer",
        "ses_case_tie_local",
    ] {
        history.record_session(SessionRecord {
            id: cid.to_string(),
            conversation_id: Some(cid.to_string()),
            backend: Some(BackendKind::OpenCode),
            title_source: TitleSource::Default,
            created_at: 100,
            ..Default::default()
        });
    }
    history.append_messages(
        "ses_case_local_wins".to_string(),
        vec![
            msg("user", "u1", None),
            msg("assistant", "local answer", None),
        ],
    );
    history.append_messages(
        "ses_case_tool_only".to_string(),
        vec![
            msg("user", "run", None),
            msg("assistant", "local answer", None),
        ],
    );
    history.append_messages(
        "ses_case_ext_fixes".to_string(),
        vec![msg("user", "q", None), msg("user", "q2", None)],
    );
    history.append_messages(
        "ses_case_ext_richer".to_string(),
        vec![msg("user", "q", None), msg("assistant", "old local", None)],
    );
    history.append_messages(
        "ses_case_tie_local".to_string(),
        vec![
            msg("user", "q", None),
            msg(
                "assistant",
                "local equal answer",
                Some(
                    r#"{"mode":"auto","model":"local-m","duration_seconds":1.2,"output_tokens":9}"#,
                ),
            ),
        ],
    );
    history.flush();

    let case1 = load_hydration_data("ses_case_local_wins", Some(&history_db));
    assert_eq!(case1.stored_messages.len(), 2);
    assert_eq!(case1.stored_messages[1].content, "local answer");

    let case2 = load_hydration_data("ses_case_tool_only", Some(&history_db));
    assert_eq!(case2.stored_messages.len(), 2);
    assert_eq!(case2.stored_messages[1].content, "local answer");

    let case3 = load_hydration_data("ses_case_ext_fixes", Some(&history_db));
    assert_eq!(case3.stored_messages.len(), 2);
    assert_eq!(case3.stored_messages[1].role, "assistant");
    assert_eq!(case3.stored_messages[1].content, "external complete answer");

    let case4 = load_hydration_data("ses_case_ext_richer", Some(&history_db));
    assert_eq!(case4.stored_messages.len(), 4);
    assert_eq!(case4.stored_messages[3].content, "richer external answer");

    let case5 = load_hydration_data("ses_case_tie_local", Some(&history_db));
    assert_eq!(case5.stored_messages.len(), 2);
    assert_eq!(case5.stored_messages[1].content, "local equal answer");
    assert!(case5.stored_messages[1].turn_meta.is_some());
}

#[test]
fn test_opencode_null_type_synthetic_trailing_tool_meta_and_usage_fallback() {
    let _lock = crate::common::PGID_TEST_LOCK.blocking_lock();
    let dir = TempDirGuard::new("opencode_null_type_and_meta");
    let _home = crate::common::EnvRestore::set("HOME", dir.path());
    let _xdg = crate::common::EnvRestore::remove("XDG_DATA_HOME");

    let oc_dir = dir.path().join(".local/share/opencode");
    std::fs::create_dir_all(&oc_dir).unwrap();
    let oc_db = oc_dir.join("opencode.db");
    let history_db = dir.path().join("history.db");

    let conn = Connection::open(&oc_db).unwrap();
    conn.execute_batch(
        "CREATE TABLE session_v2 (
            id TEXT PRIMARY KEY, parent_id TEXT, title TEXT, model TEXT,
            time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL, time_archived INTEGER
        );
        CREATE TABLE session_message (
            id TEXT PRIMARY KEY, session_id TEXT NOT NULL, type TEXT NOT NULL,
            seq INTEGER NOT NULL, data TEXT NOT NULL
        );
        CREATE TABLE session_part (
            message_id TEXT NOT NULL, session_id TEXT NOT NULL, ordinal INTEGER NOT NULL,
            type TEXT, call_id TEXT, time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL, data TEXT NOT NULL,
            PRIMARY KEY(message_id, ordinal)
        );
        INSERT INTO session_v2 VALUES ('ses_null_1', NULL, 'Null Type', NULL, 1000, 3000, NULL);
        INSERT INTO session_message VALUES
            ('u1', 'ses_null_1', 'user', 1, '{}'),
            ('a1', 'ses_null_1', 'assistant', 2, '{\"model\":{\"providerID\":\"opencode-go\",\"id\":\"glm-5.4\"},\"tokens\":{\"input\":800,\"output\":90}}'),
            ('a2', 'ses_null_1', 'assistant', 3, '{\"tokens\":{\"input\":0,\"output\":0}}');
        INSERT INTO session_part VALUES
            ('u1', 'ses_null_1', 0, NULL, NULL, 1000, 1000, '{\"type\":\"text\",\"text\":\"synthetic hint\",\"synthetic\":true}'),
            ('u1', 'ses_null_1', 1, NULL, NULL, 1001, 1001, '{\"type\":\"text\",\"text\":\"real prompt\"}'),
            ('a1', 'ses_null_1', 0, NULL, NULL, 1100, 1100, '{\"type\":\"text\",\"text\":\"preamble\"}'),
            ('a1', 'ses_null_1', 1, NULL, 'c9', 1101, 1101, '{\"type\":\"tool\",\"tool\":\"bash\",\"state\":{\"output\":\"done\"}}');",
    )
    .unwrap();
    drop(conn);

    let messages = load_opencode_messages_at(&oc_db, "ses_null_1");
    assert_eq!(messages.len(), 4);
    assert_eq!(messages[0].content, "real prompt");
    assert_eq!(messages[1].role, "assistant");
    assert_eq!(messages[1].content, "preamble");
    assert!(messages[1].turn_meta.is_none());
    assert_eq!(messages[2].role, "tool");
    assert_eq!(messages[3].role, "assistant");
    assert!(messages[3].content.is_empty());
    assert!(messages[3].turn_meta.is_some());

    let (usage, model, _) = load_usage_at(&oc_db, "ses_null_1").unwrap();
    assert_eq!(usage.input_tokens, 800);
    assert_eq!(usage.output_tokens, 90);
    assert_eq!(model.as_deref(), Some("opencode-go/glm-5.4"));

    let mut history = PromptHistory::open_with_external_dbs(&history_db, None, None).unwrap();
    history.record_session(SessionRecord {
        id: "ses_null_1".to_string(),
        conversation_id: Some("ses_null_1".to_string()),
        backend: Some(BackendKind::OpenCode),
        title_source: TitleSource::Default,
        created_at: 100,
        ..Default::default()
    });
    history.append_messages(
        "ses_null_1".to_string(),
        vec![
            msg("user", "real prompt", None),
            msg("tool", "partial", None),
            msg("assistant", "", Some(r#"{"mode":"auto","model":"m"}"#)),
        ],
    );
    history.flush();
    let hydrated = load_hydration_data("ses_null_1", Some(&history_db));
    assert_eq!(hydrated.stored_messages[1].content, "preamble");
}
