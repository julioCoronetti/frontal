use std::time::Duration;

use rusqlite::Connection;

use frontal::infra::history::{PromptHistory, SessionRecord, TitleSource};

use crate::common::TempDirGuard;

#[test]
fn test_legacy_user_version_zero_migration_and_indexes() {
    let dir = TempDirGuard::new("history-migrations");
    let db_path = dir.path().join("history.db");

    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions (
                 id TEXT PRIMARY KEY,
                 conversation_id TEXT,
                 backend TEXT,
                 model TEXT,
                 mode TEXT,
                 effort TEXT,
                 title TEXT,
                 custom_title INTEGER NOT NULL DEFAULT 0,
                 title_source INTEGER NOT NULL DEFAULT 0,
                 created_at INTEGER NOT NULL
             );
             CREATE TABLE messages (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 conversation_id TEXT NOT NULL,
                 role TEXT NOT NULL,
                 content TEXT NOT NULL,
                 tool_name TEXT,
                 tool_args TEXT,
                 step_index INTEGER,
                 turn_meta TEXT,
                 created_at INTEGER NOT NULL
             );
             INSERT INTO sessions (id, conversation_id, title, custom_title, title_source, created_at)
             VALUES ('s1', 'ses_legacy1', 'Legacy Custom', 1, 0, 100);
             PRAGMA user_version = 0;",
        )
        .unwrap();
    }

    let history = PromptHistory::open_with_external_dbs(&db_path, None, None).unwrap();
    assert!(history.flush_with_timeout(Duration::from_secs(5)));
    drop(history);

    let conn = Connection::open(&db_path).unwrap();
    conn.busy_timeout(Duration::from_secs(5)).unwrap();
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 2);

    let (title_source, backend): (i64, String) = conn
        .query_row(
            "SELECT title_source, backend FROM sessions WHERE id = 's1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(title_source, 3);
    assert_eq!(backend, "opencode");

    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'index'")
        .unwrap();
    let indexes: Vec<String> = stmt
        .query_map([], |row| row.get(0))
        .unwrap()
        .flatten()
        .collect();
    assert!(indexes.iter().any(|n| n == "idx_sessions_conversation_id"));
    assert!(indexes.iter().any(|n| n == "idx_sessions_created_at"));
}

#[test]
fn test_title_source_can_override_matrix() {
    assert!(TitleSource::Default.can_override(TitleSource::Default));
    assert!(!TitleSource::Default.can_override(TitleSource::Provisional));
    assert!(TitleSource::Provisional.can_override(TitleSource::Default));
    assert!(TitleSource::Provisional.can_override(TitleSource::Provisional));
    assert!(!TitleSource::Provisional.can_override(TitleSource::Semantic));
    assert!(TitleSource::Semantic.can_override(TitleSource::Provisional));
    assert!(TitleSource::Semantic.can_override(TitleSource::Semantic));
    assert!(!TitleSource::Semantic.can_override(TitleSource::Custom));
    assert!(TitleSource::Custom.can_override(TitleSource::Semantic));
    assert!(TitleSource::Custom.can_override(TitleSource::Custom));
}

#[test]
fn test_title_source_i64_roundtrip_and_clamping() {
    assert_eq!(TitleSource::from_i64(-1), TitleSource::Default);
    assert_eq!(TitleSource::from_i64(0), TitleSource::Default);
    assert_eq!(TitleSource::from_i64(1), TitleSource::Provisional);
    assert_eq!(TitleSource::from_i64(2), TitleSource::Semantic);
    assert_eq!(TitleSource::from_i64(3), TitleSource::Custom);
    assert_eq!(TitleSource::from_i64(42), TitleSource::Custom);

    for (variant, expected) in [
        (TitleSource::Default, 0),
        (TitleSource::Provisional, 1),
        (TitleSource::Semantic, 2),
        (TitleSource::Custom, 3),
    ] {
        assert_eq!(variant.as_i64(), expected);
        assert_eq!(TitleSource::from_i64(variant.as_i64()), variant);
    }
}

#[test]
fn test_history_snapshot_publishes_versioned_updates() {
    let dir = TempDirGuard::new("history-snapshot");
    let db_path = dir.path().join("history.db");
    let mut history = PromptHistory::open_with_external_dbs(&db_path, None, None).unwrap();
    let initial = history.snapshot();
    assert_eq!(initial.version, 0);

    history.record_session(SessionRecord {
        id: "tab-snap-1".to_string(),
        conversation_id: Some("conv-snap-1".to_string()),
        backend: None,
        model: None,
        mode: None,
        effort: None,
        title: Some("Snapshot Title".to_string()),
        title_source: TitleSource::Semantic,
        created_at: 1234,
    });
    assert!(history.flush_with_timeout(Duration::from_secs(5)));
    let updated = history.snapshot();
    assert!(updated.version >= 1);
    assert!(updated
        .sessions
        .iter()
        .any(|s| s.conversation_id.as_deref() == Some("conv-snap-1")));
}

#[test]
fn test_v1_to_v2_backend_backfill_and_idempotent_reopen() {
    let dir = TempDirGuard::new("history-migrations-v1-v2");
    let db_path = dir.path().join("history.db");

    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions (
                 id TEXT PRIMARY KEY,
                 conversation_id TEXT,
                 backend TEXT,
                 model TEXT,
                 mode TEXT,
                 effort TEXT,
                 title TEXT,
                 custom_title INTEGER NOT NULL DEFAULT 0,
                 title_source INTEGER NOT NULL DEFAULT 0,
                 created_at INTEGER NOT NULL
             );
             CREATE TABLE messages (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 conversation_id TEXT NOT NULL,
                 role TEXT NOT NULL,
                 content TEXT NOT NULL,
                 tool_name TEXT,
                 tool_args TEXT,
                 step_index INTEGER,
                 turn_meta TEXT,
                 created_at INTEGER NOT NULL
             );
             CREATE TABLE deleted_sessions (
                 id TEXT PRIMARY KEY,
                 deleted_at INTEGER NOT NULL
             );
             INSERT INTO sessions (id, conversation_id, backend, title, created_at)
             VALUES
                 ('s-null', 'conv-agy-1', NULL, 'Null Backend', 100),
                 ('s-empty', 'conv-agy-2', '   ', 'Blank Backend', 101),
                 ('s-ses', 'ses_abc123', NULL, 'OpenCode Legacy', 102),
                 ('s-explicit', 'conv-explicit', 'opencode', 'Explicit OpenCode', 103);
             PRAGMA user_version = 1;",
        )
        .unwrap();
    }

    let history = PromptHistory::open_with_external_dbs(&db_path, None, None).unwrap();
    assert!(history.flush_with_timeout(Duration::from_secs(5)));
    drop(history);

    let reopened = PromptHistory::open_with_external_dbs(&db_path, None, None).unwrap();
    assert!(reopened.flush_with_timeout(Duration::from_secs(5)));
    drop(reopened);

    let conn = Connection::open(&db_path).unwrap();
    conn.busy_timeout(Duration::from_secs(5)).unwrap();
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 2);

    let query_backend = |id: &str| -> String {
        conn.query_row("SELECT backend FROM sessions WHERE id = ?1", [id], |row| {
            row.get(0)
        })
        .unwrap()
    };
    assert_eq!(query_backend("s-null"), "agy");
    assert_eq!(query_backend("s-empty"), "agy");
    assert_eq!(query_backend("s-ses"), "opencode");
    assert_eq!(query_backend("s-explicit"), "opencode");
}

#[test]
fn test_external_delete_isolation_respects_per_backend_storage_path() {
    use frontal::core::backend::{BackendKind, SessionKey};
    use frontal::infra::backends::{BackendRegistry, ExternalStoragePaths};

    let dir = TempDirGuard::new("external-delete-isolation");
    let agent_db = dir.path().join("agent.db");
    let opencode_db = dir.path().join("opencode.db");
    let ses_key = SessionKey::new(BackendKind::OpenCode, "ses_0123456789abcdef");

    let agent_only = ExternalStoragePaths {
        agent_db: Some(agent_db.as_path()),
        opencode_db: None,
    };
    assert!(!BackendRegistry::should_delete_external_session(
        &ses_key, agent_only
    ));

    let with_opencode = ExternalStoragePaths {
        agent_db: Some(agent_db.as_path()),
        opencode_db: Some(opencode_db.as_path()),
    };
    assert!(BackendRegistry::should_delete_external_session(
        &ses_key,
        with_opencode
    ));
}
