use frontal::core::protocol::acp::{
    encode_base64, parse_prompt_result, parse_session_update, AcpRpcError, AcpStreamState,
};
use frontal::core::protocol::{
    fnv1a_64, media_source_label, media_uri_to_path, percent_decode_utf8, InitEvent, MediaItem,
    OpenCodeStreamParser, PromptPayload, ProtocolError, ResultData, ResultEvent, ResultStatus,
    StepState, StepType, StreamEvent, ToolInfo,
};
use serde_json::{json, Value};

#[test]
fn protocol_mod_payload_from_percent_decode_media_labels_and_error_display() {
    let media = MediaItem {
        mime_type: "image/png".into(),
        uri: "file:///tmp/a.png".into(),
    };
    let payload = PromptPayload::new("hi", vec![media]).with_chat_text("   ");
    assert_eq!(payload.display_for_chat(), "hi [Image 1]\n\n[file] a.png");

    let owned = String::from("hello");
    assert_eq!(PromptPayload::from(&owned).text, "hello");
    assert_eq!(PromptPayload::from(owned).text, "hello");

    assert_eq!(percent_decode_utf8("%2"), "%2");
    assert_eq!(percent_decode_utf8("%2F%41"), "/A");

    assert_eq!(media_uri_to_path("file://"), "");
    assert_eq!(media_uri_to_path("file://C:/tmp/a.png"), "C:/tmp/a.png");

    assert_eq!(media_source_label("file:///tmp/img_42.png"), "img_42.png");
    assert_eq!(
        media_source_label("file:///tmp/cache/media/photo.png"),
        "photo.png"
    );
    assert_eq!(
        media_source_label("file:///tmp/frontal_isolated_media/img_1.png"),
        "clipboard"
    );

    assert_eq!(
        ProtocolError::EmptyPrompt.to_string(),
        "Prompt content cannot be empty"
    );
    assert_eq!(
        ProtocolError::UnsupportedMedia("gif".into()).to_string(),
        "Unsupported media: gif"
    );
    assert_eq!(
        ProtocolError::Serialization("bad".into()).to_string(),
        "Serialization error: bad"
    );
    assert_eq!(
        ProtocolError::Deserialization("eof".into()).to_string(),
        "Deserialization error: eof"
    );
}

#[test]
fn opencode_parser_matches_fnv1a_and_step_types() {
    assert!(OpenCodeStreamParser::matches(r#"{"sessionID":"ses_1"}"#));
    assert!(OpenCodeStreamParser::matches(r#"{"part":{}}"#));
    assert!(!OpenCodeStreamParser::matches(r#"{"other":1}"#));

    assert_eq!(fnv1a_64("a"), 0xaf63_dc4c_8601_ec8c);

    let thought = OpenCodeStreamParser::parse_line(r#"{"type":"reasoning","part":{"text":"hmm"}}"#)
        .unwrap()
        .expect("reasoning event");
    let StreamEvent::StepUpdate(su) = thought else {
        panic!("expected StepUpdate");
    };
    assert_eq!(su.step_update.unwrap().step_type, Some(StepType::Thought));

    let finish = OpenCodeStreamParser::parse_line(
        r#"{"type":"step_finish","part":{"tokens":{"input":10,"output":5}}}"#,
    )
    .unwrap()
    .expect("step_finish event");
    let StreamEvent::StepUpdate(su_fin) = finish else {
        panic!("expected StepUpdate");
    };
    assert_eq!(
        su_fin.step_update.unwrap().step_type,
        Some(StepType::AgentResponse)
    );
}

#[test]
fn acp_encode_base64_and_session_update_fields_and_states() {
    assert_eq!(encode_base64(b""), "");
    assert_eq!(encode_base64(b"a"), "YQ==");
    assert_eq!(encode_base64(b"ab"), "YWI=");
    assert_eq!(encode_base64(b"abc"), "YWJj");

    let mut state = AcpStreamState::default();
    let msg = parse_session_update(
        &json!({
            "sessionId": "s1",
            "update": {"sessionUpdate": "agent_message_chunk", "content": {"text": "hi"}}
        }),
        &mut state,
    )
    .expect("message chunk");
    assert_eq!(msg.conversation_id(), Some("s1"));

    let empty_sid = parse_session_update(
        &json!({
            "sessionId": "",
            "update": {"sessionUpdate": "agent_message_chunk", "content": {"text": "hi"}}
        }),
        &mut state,
    )
    .expect("empty sessionId message");
    assert_eq!(empty_sid.conversation_id(), None);

    let thought = parse_session_update(
        &json!({
            "sessionId": "s1",
            "update": {"sessionUpdate": "agent_thought_chunk", "content": {"text": "hmm"}}
        }),
        &mut state,
    )
    .expect("thought chunk");
    let StreamEvent::StepUpdate(su_thought) = thought else {
        panic!("expected StepUpdate");
    };
    assert_eq!(
        su_thought.step_update.unwrap().conversation_id.as_deref(),
        Some("s1")
    );

    for status in ["failed", "error", "cancelled"] {
        let ev = parse_session_update(
            &json!({
                "update": {"sessionUpdate": "tool_call_update", "toolCallId": "tc-err", "status": status}
            }),
            &mut state,
        )
        .expect("error status update");
        let StreamEvent::StepUpdate(su) = ev else {
            panic!("expected StepUpdate");
        };
        assert_eq!(su.step_update.unwrap().state, Some(StepState::Error));
    }

    let _ = parse_session_update(
        &json!({
            "sessionId": "s1",
            "update": {
                "sessionUpdate": "tool_call",
                "toolCallId": "t1",
                "name": "bash",
                "status": "in_progress",
                "rawInput": {"cmd": "ls"}
            }
        }),
        &mut state,
    )
    .expect("tool_call");

    let active_upd = parse_session_update(
        &json!({
            "update": {"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "in_progress"}
        }),
        &mut state,
    )
    .expect("active update");
    let StreamEvent::StepUpdate(su_active) = active_upd else {
        panic!("expected StepUpdate");
    };
    assert_eq!(
        su_active
            .step_update
            .unwrap()
            .tool_info
            .unwrap()
            .name
            .as_deref(),
        Some("bash")
    );
    assert!(state.tool_names.contains_key("t1"));

    let done_upd = parse_session_update(
        &json!({
            "update": {
                "sessionUpdate": "tool_call_update",
                "toolCallId": "t1",
                "status": "completed",
                "content": [{"content": {"text": "ok"}}, {"content": {"text": ""}}]
            }
        }),
        &mut state,
    )
    .expect("completed update");
    let StreamEvent::StepUpdate(su_done) = done_upd else {
        panic!("expected StepUpdate");
    };
    let done_tool = su_done.step_update.unwrap().tool_info.unwrap();
    assert_eq!(done_tool.name.as_deref(), Some("bash"));
    assert_eq!(done_tool.output, Some(Value::String("ok".into())));
    assert!(!state.tool_names.contains_key("t1"));

    let with_args = parse_session_update(
        &json!({
            "sessionId": "s1",
            "update": {
                "sessionUpdate": "tool_call",
                "toolCallId": "tc-1",
                "name": "read",
                "args": {"path": "a.rs"}
            }
        }),
        &mut state,
    )
    .expect("tool_call with args");
    let StreamEvent::StepUpdate(su_args) = with_args else {
        panic!("expected StepUpdate");
    };
    let su_args_data = su_args.step_update.unwrap();
    assert_eq!(su_args_data.conversation_id.as_deref(), Some("s1"));
    assert_eq!(su_args_data.step_index, Some(fnv1a_64("tc-1")));
    assert_eq!(
        su_args_data.tool_info.unwrap().parameters,
        Some(json!({"path": "a.rs"}))
    );

    let with_raw = parse_session_update(
        &json!({
            "update": {
                "sessionUpdate": "tool_call",
                "name": "bash",
                "rawInput": {"cmd": "pwd"}
            }
        }),
        &mut state,
    )
    .expect("tool_call with rawInput");
    let StreamEvent::StepUpdate(su_raw) = with_raw else {
        panic!("expected StepUpdate");
    };
    assert_eq!(
        su_raw.step_update.unwrap().tool_info.unwrap().parameters,
        Some(json!({"cmd": "pwd"}))
    );

    let used_only = parse_session_update(
        &json!({"update": {"sessionUpdate": "usage_update", "used": 5000}}),
        &mut state,
    )
    .expect("usage_update used only");
    let StreamEvent::StepUpdate(su_used) = used_only else {
        panic!("expected StepUpdate");
    };
    assert_eq!(su_used.step_update.unwrap().context_used, Some(5000));
    assert!(parse_session_update(
        &json!({"update": {"sessionUpdate": "usage_update"}}),
        &mut state,
    )
    .is_none());
}

#[test]
fn acp_parse_prompt_result_covers_error_branch_stop_reason_and_model() {
    let err = AcpRpcError {
        code: -32000,
        message: "boom".into(),
        data: None,
    };
    let ev_err = parse_prompt_result(
        Some("c1".into()),
        Some("m1".into()),
        Some(128_000),
        None,
        Some(&err),
    );
    let StreamEvent::Result(re_err) = ev_err else {
        panic!("expected Result");
    };
    let rd_err = re_err.result.unwrap();
    assert_eq!(rd_err.conversation_id.as_deref(), Some("c1"));
    assert_eq!(rd_err.status, Some(ResultStatus::Error));
    assert_eq!(rd_err.error.as_deref(), Some("boom"));
    assert_eq!(rd_err.context_window, Some(128_000));

    let ev_stop = parse_prompt_result(
        Some("c1".into()),
        Some("m1".into()),
        None,
        Some(&json!({"stopReason": "error"})),
        None,
    );
    let StreamEvent::Result(re_stop) = ev_stop else {
        panic!("expected Result");
    };
    let rd_stop = re_stop.result.unwrap();
    assert_eq!(rd_stop.status, Some(ResultStatus::Error));
    assert_eq!(rd_stop.model.as_deref(), Some("m1"));
}

#[test]
fn events_tool_info_parameters_text_and_stream_event_conversation_id() {
    let obj_info = ToolInfo {
        parameters: Some(json!({"cmd": "ls"})),
        ..Default::default()
    };
    assert_eq!(obj_info.parameters_text().as_deref(), Some("cmd: \"ls\""));

    let str_info = ToolInfo {
        parameters: Some(json!("raw")),
        ..Default::default()
    };
    assert_eq!(str_info.parameters_text().as_deref(), Some("raw"));
    assert_eq!(ToolInfo::default().parameters_text(), None);
    assert_eq!(
        ToolInfo {
            parameters: Some(Value::Null),
            ..Default::default()
        }
        .parameters_text(),
        None
    );

    let init_ev = StreamEvent::Init(InitEvent {
        conversation_id: Some("c-init".into()),
        init: None,
    });
    assert_eq!(init_ev.conversation_id(), Some("c-init"));

    let res_direct = StreamEvent::Result(ResultEvent {
        conversation_id: Some("c-res".into()),
        result: None,
    });
    assert_eq!(res_direct.conversation_id(), Some("c-res"));

    let res_nested = StreamEvent::Result(ResultEvent {
        conversation_id: None,
        result: Some(ResultData {
            conversation_id: Some("c-inner".into()),
            ..Default::default()
        }),
    });
    assert_eq!(res_nested.conversation_id(), Some("c-inner"));
}
