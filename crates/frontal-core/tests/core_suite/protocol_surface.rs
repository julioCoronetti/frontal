use frontal_core::protocol::acp::{
    format_method_not_found, format_permission_response, parse_prompt_result, parse_session_update,
    select_permission_option_id, AcpNotification, AcpPermissionOption, AcpRequest, AcpStreamState,
};
use frontal_core::protocol::{
    fnv1a_64, format_user_payload, media_uri_to_path, parse_engine_line, MediaItem,
    OpenCodeStreamParser, PromptPayload, ResultStatus, SessionId, StepState, StepType,
    StepUpdateData, StepUpdateEvent, StreamEvent, TokenUsage, ToolInfo,
};
use serde_json::{json, Value};

#[test]
fn acp_ndjson_permissions_session_update_and_prompt_result_surface() {
    let req_line = AcpRequest::new(42, "session/prompt", json!({"k": 1}))
        .to_ndjson()
        .unwrap();
    assert!(req_line.ends_with('\n'));
    let req_val: Value = serde_json::from_str(req_line.trim()).unwrap();
    assert_eq!(req_val["jsonrpc"], "2.0");
    assert_eq!(req_val["id"], 42);
    assert_eq!(req_val["method"], "session/prompt");

    let notif_line = AcpNotification::new("session/cancel", json!({"sessionId": "s1"}))
        .to_ndjson()
        .unwrap();
    assert!(notif_line.ends_with('\n'));
    let notif_val: Value = serde_json::from_str(notif_line.trim()).unwrap();
    assert_eq!(notif_val["method"], "session/cancel");

    let opts = vec![
        AcpPermissionOption {
            option_id: "o-once".into(),
            name: None,
            kind: Some("allow_once".into()),
        },
        AcpPermissionOption {
            option_id: "o-always".into(),
            name: None,
            kind: Some("allow_always".into()),
        },
    ];
    assert_eq!(
        select_permission_option_id(&opts).as_deref(),
        Some("o-always")
    );
    assert_eq!(select_permission_option_id(&[]), None);

    let perm_sel = format_permission_response(json!(7), Some("o-always")).unwrap();
    let perm_sel_val: Value = serde_json::from_str(perm_sel.trim()).unwrap();
    assert_eq!(perm_sel_val["id"], 7);
    assert_eq!(perm_sel_val["result"]["outcome"]["outcome"], "selected");
    assert_eq!(perm_sel_val["result"]["outcome"]["optionId"], "o-always");

    let perm_cancel = format_permission_response(json!(8), None).unwrap();
    let perm_cancel_val: Value = serde_json::from_str(perm_cancel.trim()).unwrap();
    assert_eq!(perm_cancel_val["result"]["outcome"]["outcome"], "cancelled");

    let not_found = format_method_not_found(json!(9), "unknown/op").unwrap();
    let nf_val: Value = serde_json::from_str(not_found.trim()).unwrap();
    assert_eq!(nf_val["error"]["code"], -32601);
    assert_eq!(nf_val["error"]["message"], "Method not found: unknown/op");

    let mut state = AcpStreamState::default();
    let msg = parse_session_update(
        &json!({
            "sessionId": "s1",
            "update": {"sessionUpdate": "agent_message_chunk", "content": {"text": "hi"}}
        }),
        &mut state,
    )
    .expect("msg");
    let StreamEvent::StepUpdate(su_msg) = msg else {
        panic!("expected StepUpdate");
    };
    let su_msg_data = su_msg.step_update.unwrap();
    assert_eq!(su_msg_data.step_type, Some(StepType::AgentResponse));
    assert_eq!(su_msg_data.text_delta.as_deref(), Some("hi"));

    assert!(parse_session_update(
        &json!({
            "sessionId": "s1",
            "update": {"sessionUpdate": "agent_message_chunk", "content": {"text": ""}}
        }),
        &mut state,
    )
    .is_none());

    let thought = parse_session_update(
        &json!({
            "sessionId": "s1",
            "update": {"sessionUpdate": "agent_thought_chunk", "content": {"text": "hmm"}}
        }),
        &mut state,
    )
    .expect("thought");
    let StreamEvent::StepUpdate(su_th) = thought else {
        panic!("expected StepUpdate");
    };
    let su_th_data = su_th.step_update.unwrap();
    assert_eq!(su_th_data.step_type, Some(StepType::Thought));
    assert_eq!(su_th_data.thought.as_deref(), Some("hmm"));

    let tool = parse_session_update(
        &json!({
            "sessionId": "s1",
            "update": {
                "sessionUpdate": "tool_call_update",
                "name": "bash",
                "status": "completed",
                "rawOutput": {"exit": 0}
            }
        }),
        &mut state,
    )
    .expect("tool");
    let StreamEvent::StepUpdate(su_tool) = tool else {
        panic!("expected StepUpdate");
    };
    let su_tool_data = su_tool.step_update.unwrap();
    assert_eq!(su_tool_data.step_type, Some(StepType::Tool));
    assert_eq!(su_tool_data.tool_name.as_deref(), Some("bash"));
    assert_eq!(
        su_tool_data.tool_info.unwrap().output,
        Some(json!({"exit": 0}))
    );

    let usage = parse_session_update(
        &json!({
            "sessionId": "s1",
            "update": {"sessionUpdate": "usage_update", "used": 100, "size": 1000}
        }),
        &mut state,
    )
    .expect("usage");
    let StreamEvent::StepUpdate(su_u) = usage else {
        panic!("expected StepUpdate");
    };
    assert_eq!(su_u.step_update.unwrap().context_window, Some(1000));

    let res = parse_prompt_result(
        Some("c1".into()),
        Some("m1".into()),
        Some(128_000),
        Some(&json!({
            "stopReason": "cancelled",
            "usage": {
                "inputTokens": 10,
                "outputTokens": 20,
                "thoughtTokens": 5,
                "cachedReadTokens": 4,
                "totalTokens": 35
            }
        })),
        None,
    );
    let StreamEvent::Result(re) = res else {
        panic!("expected Result");
    };
    let rd = re.result.unwrap();
    assert_eq!(rd.status, Some(ResultStatus::Other));
    assert_eq!(rd.context_window, Some(128_000));
    let u = rd.usage.expect("usage");
    assert_eq!(u.input_tokens, 10);
    assert_eq!(u.output_tokens, 20);
    assert_eq!(u.thinking_tokens, 5);
    assert_eq!(u.cache_read_tokens, 4);
    assert_eq!(u.total_tokens, 35);
}

#[test]
fn events_token_usage_tool_output_resolved_name_and_thought_delta() {
    let mut u = TokenUsage {
        input_tokens: 150,
        output_tokens: 40,
        thinking_tokens: 10,
        cache_read_tokens: 50,
        total_tokens: 0,
    };
    assert_eq!(u.effective_total(), 250);
    assert!((u.cache_hit_percentage() - 25.0).abs() < 0.01);

    let zero_u = TokenUsage::default();
    assert_eq!(zero_u.effective_total(), 0);
    assert_eq!(zero_u.cache_hit_percentage(), 0.0);

    let with_total = TokenUsage {
        input_tokens: 10,
        output_tokens: 5,
        total_tokens: 99,
        ..Default::default()
    };
    assert_eq!(with_total.effective_total(), 99);

    u.accumulate(&TokenUsage {
        input_tokens: 5,
        output_tokens: 6,
        thinking_tokens: 7,
        cache_read_tokens: 8,
        total_tokens: 0,
    });
    assert_eq!(u.input_tokens, 155);
    assert_eq!(u.output_tokens, 46);
    assert_eq!(u.thinking_tokens, 17);
    assert_eq!(u.cache_read_tokens, 58);

    assert_eq!(ToolInfo::default().output_text(), None);
    assert_eq!(
        ToolInfo {
            output: Some(Value::Null),
            ..Default::default()
        }
        .output_text()
        .as_deref(),
        Some("null")
    );
    assert_eq!(
        ToolInfo {
            output: Some(json!("ok")),
            ..Default::default()
        }
        .output_text()
        .as_deref(),
        Some("ok")
    );
    assert!(ToolInfo {
        output: Some(json!({"a": 1})),
        ..Default::default()
    }
    .output_text()
    .is_some());

    let su_direct = StepUpdateData {
        tool_name: Some("bash".into()),
        ..Default::default()
    };
    assert_eq!(su_direct.resolved_tool_name(), Some("bash"));

    let su_fallback = StepUpdateData {
        tool_info: Some(ToolInfo {
            name: Some("read".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert_eq!(su_fallback.resolved_tool_name(), Some("read"));
    assert_eq!(StepUpdateData::default().resolved_tool_name(), None);

    let th_ev = StreamEvent::StepUpdate(StepUpdateEvent {
        conversation_id: None,
        step_update: Some(StepUpdateData {
            thought: Some("thinking".into()),
            ..Default::default()
        }),
    });
    assert_eq!(th_ev.thought_delta(), Some("thinking"));
    assert_eq!(StreamEvent::Unknown.thought_delta(), None);
}

#[test]
fn opencode_protocol_mod_and_agy_payload_surface() {
    assert!(OpenCodeStreamParser::matches(r#"{"type":"text"}"#));

    let text_ev = OpenCodeStreamParser::parse_line(r#"{"type":"text","part":{"text":"hello"}}"#)
        .unwrap()
        .expect("text");
    let StreamEvent::StepUpdate(su_txt) = text_ev else {
        panic!("expected StepUpdate");
    };
    assert_eq!(
        su_txt.step_update.unwrap().step_type,
        Some(StepType::AgentResponse)
    );

    let th_ev = OpenCodeStreamParser::parse_line(r#"{"type":"reasoning","part":{"text":"hmm"}}"#)
        .unwrap()
        .expect("thought");
    let StreamEvent::StepUpdate(su_th) = th_ev else {
        panic!("expected StepUpdate");
    };
    assert_eq!(su_th.step_update.unwrap().thought.as_deref(), Some("hmm"));

    let done_tool = OpenCodeStreamParser::parse_line(
        r#"{"type":"tool_use","part":{"tool":"bash","callID":"c1","state":{"status":"completed","input":{"cmd":"ls"},"output":"ok"}}}"#,
    )
    .unwrap()
    .expect("completed tool");
    let StreamEvent::StepUpdate(su_done) = done_tool else {
        panic!("expected StepUpdate");
    };
    let sd = su_done.step_update.unwrap();
    assert_eq!(sd.state, Some(StepState::Done));
    assert_eq!(sd.step_index, Some(fnv1a_64("c1")));
    assert_eq!(sd.tool_name.as_deref(), Some("bash"));
    assert!(sd.tool_info.is_some());

    let empty_id_tool = OpenCodeStreamParser::parse_line(
        r#"{"type":"tool_use","part":{"tool":"bash","callID":"","state":{"status":"error","error":"boom"}}}"#,
    )
    .unwrap()
    .expect("error tool");
    let StreamEvent::StepUpdate(su_err) = empty_id_tool else {
        panic!("expected StepUpdate");
    };
    let se = su_err.step_update.unwrap();
    assert_eq!(se.state, Some(StepState::Error));
    assert_eq!(se.step_index, None);

    let fin = OpenCodeStreamParser::parse_line(
        r#"{"type":"step_finish","part":{"tokens":{"input":10,"output":5}}}"#,
    )
    .unwrap()
    .expect("step_finish");
    let StreamEvent::StepUpdate(su_fin) = fin else {
        panic!("expected StepUpdate");
    };
    let fin_usage = su_fin.step_update.unwrap().usage.expect("usage");
    assert_eq!(fin_usage.input_tokens, 10);
    assert_eq!(fin_usage.output_tokens, 5);

    let err_ev =
        OpenCodeStreamParser::parse_line(r#"{"type":"error","error":{"message":"rate limited"}}"#)
            .unwrap()
            .expect("error");
    let StreamEvent::Error(ee) = err_ev else {
        panic!("expected Error");
    };
    assert_eq!(ee.error.as_deref(), Some("rate limited"));

    assert_eq!(PromptPayload::from("hello").text, "hello");
    assert_eq!(PromptPayload::from_text("hello").summary_text(), "hello");
    let img_only = PromptPayload::new(
        "",
        vec![MediaItem {
            mime_type: "image/png".into(),
            uri: "file:///tmp/a.png".into(),
        }],
    );
    assert_eq!(img_only.summary_text(), "[1 attached image(s)]");
    assert_eq!(
        img_only.with_chat_text("custom ").display_for_chat(),
        "custom\n\n[file] a.png"
    );

    assert_eq!(media_uri_to_path("file:///C:/tmp/a.png"), "C:/tmp/a.png");
    assert_eq!(
        media_uri_to_path("file://localhost/tmp/a.png"),
        "/tmp/a.png"
    );

    assert!(matches!(
        parse_engine_line(r#"{"event":"init"}"#),
        Ok(Some(StreamEvent::Init(_)))
    ));
    assert!(matches!(
        parse_engine_line(r#"{"type":"text","part":{"text":"x"}}"#),
        Ok(Some(StreamEvent::StepUpdate(_)))
    ));

    let sid = SessionId::new();
    assert!(!sid.as_str().is_empty());
    assert_eq!(sid.to_string(), sid.as_str());

    let agy_ndjson = format_user_payload(&PromptPayload::from_text("hi")).unwrap();
    let agy_val: Value = serde_json::from_str(agy_ndjson.trim()).unwrap();
    assert_eq!(agy_val["event"], "user");
    assert_eq!(agy_val["message"]["content"], "hi");
}
