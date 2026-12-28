use std::path::Path;

use frontal_core::backend::BackendKind;
use frontal_core::config::{sanitize_config_token, UserConfig};
use frontal_core::media::image_mime_for_path;
use frontal_core::model_spec::ModelSpec;
use frontal_core::protocol::acp::{parse_acp_line, AcpIncoming};
use frontal_core::protocol::{
    extract_opencode_session_id, OpenCodeStreamParser, StepState, StreamEvent,
};
use serde_json::json;

#[test]
fn backend_descriptor_methods_modes_and_labels_are_fully_verified() {
    let agy = BackendKind::Agy;
    let oc = BackendKind::OpenCode;

    assert!(!agy.descriptor().requires_qualified_model());
    assert!(oc.descriptor().requires_qualified_model());

    assert_eq!(agy.display_name(), "Antigravity");
    assert_eq!(oc.display_name(), "OpenCode");
    assert_eq!(agy.badge(), "Agy");
    assert_eq!(oc.badge(), "OpenCode");

    assert_eq!(BackendKind::normalize_mode("auto"), Some("auto"));
    assert_eq!(BackendKind::normalize_mode("AUTO"), Some("auto"));
    assert_eq!(BackendKind::normalize_mode("plan"), Some("plan"));
    assert_eq!(
        BackendKind::normalize_mode("accept-edits"),
        Some("accept-edits")
    );
    assert_eq!(
        BackendKind::normalize_mode("accept_edits"),
        Some("accept-edits")
    );
    assert_eq!(BackendKind::normalize_mode("unknown"), None);

    assert_eq!(
        agy.supported_modes(),
        &[
            ("auto", "Autonomous execution"),
            ("plan", "Read-only planning & architecture"),
            ("accept-edits", "Auto-accept file edits"),
        ]
    );
    assert_eq!(
        oc.supported_modes(),
        &[
            ("auto", "Autonomous execution (Build agent)"),
            ("plan", "Read-only planning (Plan agent)"),
        ]
    );

    assert!(agy.supports_mode("auto"));
    assert!(agy.supports_mode("accept-edits"));
    assert!(agy.supports_mode("plan"));
    assert!(!agy.supports_mode("nonexistent"));

    assert!(oc.supports_mode("auto"));
    assert!(oc.supports_mode("plan"));
    assert!(!oc.supports_mode("accept-edits"));
}

#[test]
fn config_sanitize_token_model_repair_effort_guard_and_to_toml() {
    assert_eq!(sanitize_config_token("aZ09-_./x!@"), "az09-_x");
    assert_eq!(sanitize_config_token("!!!"), "");

    let mut clean_model = UserConfig::new_isolated();
    clean_model.parse_content("model = \"claude-sonnet\"\n");
    assert_eq!(clean_model.model, "claude-sonnet");
    assert!(!clean_model.needs_repair);

    let mut dirty_model = UserConfig::new_isolated();
    dirty_model.parse_content("model = \"claude!sonnet\"\n");
    assert_eq!(dirty_model.model, "claudesonnet");
    assert!(dirty_model.needs_repair);

    let mut effort_keep = UserConfig::new_isolated();
    effort_keep.parse_content("effort = \"low\"\neffort = \"\"\n");
    assert_eq!(effort_keep.effort, "low");
    assert!(!effort_keep.needs_repair);

    let mut cfg = UserConfig::new_isolated();
    assert!(!cfg.to_toml().contains("[context_windows]"));
    cfg.set_context_window("claude-sonnet", 200_000);
    let rendered = cfg.to_toml();
    assert!(rendered.contains("[context_windows]"));
    assert!(rendered.contains("\"claude-sonnet\" = 200000"));
}

#[test]
fn core_media_model_spec_and_protocol_helpers_cover_remaining_surface() {
    assert_eq!(image_mime_for_path(Path::new("a.png")), Some("image/png"));
    assert_eq!(image_mime_for_path(Path::new("a.jpg")), Some("image/jpeg"));
    assert_eq!(image_mime_for_path(Path::new("a.jpeg")), Some("image/jpeg"));
    assert_eq!(image_mime_for_path(Path::new("a.webp")), Some("image/webp"));
    assert_eq!(image_mime_for_path(Path::new("a.gif")), Some("image/gif"));
    assert_eq!(image_mime_for_path(Path::new("a.txt")), None);

    let spec = ModelSpec::resolve(&["claude-3-7-sonnet"], None, &[]);
    assert!(spec.compaction_threshold().is_some());
    assert!(spec.compact_margin(10_000).is_some());
    assert!(!spec.is_compaction_recommended(10_000));
    assert!(spec.is_compaction_recommended(195_000));

    let notif = parse_acp_line(
        r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1"}}"#,
    )
    .unwrap()
    .expect("notification");
    assert!(matches!(notif, AcpIncoming::Notification { .. }));

    let req = parse_acp_line(
        r#"{"jsonrpc":"2.0","id":7,"method":"session/request_permission","params":{}}"#,
    )
    .unwrap()
    .expect("request");
    assert!(matches!(req, AcpIncoming::PermissionRequest { .. }));

    assert_eq!(
        extract_opencode_session_id(&json!({"sessionID": "ses_abc"})).as_deref(),
        Some("ses_abc")
    );
    let start = OpenCodeStreamParser::parse_line(r#"{"type":"step_start","sessionID":"ses_1"}"#)
        .unwrap()
        .expect("step_start");
    assert!(matches!(start, StreamEvent::Init(_)));
    assert_eq!(start.conversation_id(), Some("ses_1"));

    let err =
        OpenCodeStreamParser::parse_line(r#"{"type":"error","error":{"message":"rate limited"}}"#)
            .unwrap()
            .expect("error");
    assert!(matches!(err, StreamEvent::Error(_)));

    let running = OpenCodeStreamParser::parse_line(
        r#"{"type":"tool_use","part":{"tool":"bash","callID":"c1","state":{"status":"running","input":{"cmd":"ls"}}}}"#,
    )
    .unwrap()
    .expect("running tool");
    let StreamEvent::StepUpdate(su) = running else {
        panic!("expected StepUpdate");
    };
    assert_eq!(su.step_update.unwrap().state, Some(StepState::Active));
}
