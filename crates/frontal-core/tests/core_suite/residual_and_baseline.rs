use std::time::{SystemTime, UNIX_EPOCH};

use frontal_core::backend::{BackendKind, SessionKey};
use frontal_core::config::UserConfig;
use frontal_core::gzip::inflate_gzip;
use frontal_core::history::TitleSource;
use frontal_core::model_catalog::ModelCatalog;
use frontal_core::model_spec::{format_compact_tokens, ContextSemaphore, ModelSpec};
use frontal_core::protocol::acp::{
    parse_acp_line, parse_prompt_result, parse_session_update, AcpIncoming, AcpRequest,
    AcpRpcError, AcpStreamState,
};
use frontal_core::protocol::{
    format_user_message, format_user_payload, media_source_label, OpenCodeStreamParser,
    PromptPayload, ProtocolError, ResultStatus, StepType, StreamEvent,
};
use frontal_core::security::{check_sql_statement, evaluate_command};
use frontal_core::usage::opencode_parse::{
    parse_credential_value, parse_go_usage, parse_opencode_stats_json, summary_from_go,
};
use frontal_core::usage::parse::{
    build_usage_summary, clean_text, format_reset_time, parse_plan_info,
};
use serde_json::{json, Value};

struct BitWriter {
    bytes: Vec<u8>,
    buf: u64,
    count: u8,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            bytes: Vec::new(),
            buf: 0,
            count: 0,
        }
    }

    fn write_lsb(&mut self, val: u32, bits: u8) {
        for i in 0..bits {
            self.push_bit((val >> i) & 1);
        }
    }

    fn write_msb(&mut self, val: u32, bits: u8) {
        for i in 0..bits {
            self.push_bit((val >> (bits - 1 - i)) & 1);
        }
    }

    fn push_bit(&mut self, bit: u32) {
        self.buf |= u64::from(bit) << self.count;
        self.count += 1;
        if self.count == 8 {
            self.bytes.push(self.buf as u8);
            self.buf = 0;
            self.count = 0;
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.count > 0 {
            self.bytes.push(self.buf as u8);
        }
        self.bytes
    }
}

fn wrap_gzip(deflate: &[u8]) -> Vec<u8> {
    let mut raw = vec![0x1f, 0x8b, 0x08, 0, 0, 0, 0, 0, 0, 0];
    raw.extend_from_slice(deflate);
    raw.extend_from_slice(&[0; 8]);
    raw
}

fn write_uniform_cl(bw: &mut BitWriter, hlit: u32, hdist: u32) {
    bw.write_lsb(1, 1);
    bw.write_lsb(2, 2);
    bw.write_lsb(hlit - 257, 5);
    bw.write_lsb(hdist - 1, 5);
    bw.write_lsb(19 - 4, 4);
    for _ in 0..19 {
        bw.write_lsb(5, 3);
    }
}

fn days_to_civil(z: i64) -> (i64, u64, u64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (y + (m <= 2) as i64, m, d)
}

fn unix_secs_to_iso(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = days_to_civil(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

#[test]
fn residual_gzip_headers_and_dynamic_table_exact_bounds() {
    let mut bad_b1 = vec![0x1f, 0x8a, 0x08, 0, 0, 0, 0, 0, 0, 0];
    bad_b1.extend_from_slice(&[0; 10]);
    assert_eq!(inflate_gzip(&bad_b1).unwrap_err(), "invalid gzip header");

    let mut bad_b2 = vec![0x1f, 0x8b, 0x09, 0, 0, 0, 0, 0, 0, 0];
    bad_b2.extend_from_slice(&[0; 10]);
    assert_eq!(inflate_gzip(&bad_b2).unwrap_err(), "invalid gzip header");

    let mut over16 = BitWriter::new();
    write_uniform_cl(&mut over16, 257, 1);
    over16.write_msb(18, 5);
    over16.write_lsb(138 - 11, 7);
    over16.write_msb(18, 5);
    over16.write_lsb(118 - 11, 7);
    over16.write_msb(1, 5);
    over16.write_msb(16, 5);
    over16.write_lsb(0, 2);
    assert_eq!(
        inflate_gzip(&wrap_gzip(&over16.finish())).unwrap_err(),
        "huffman code length overflow"
    );

    let mut exact17 = BitWriter::new();
    write_uniform_cl(&mut exact17, 257, 3);
    exact17.write_msb(18, 5);
    exact17.write_lsb(65 - 11, 7);
    exact17.write_msb(1, 5);
    exact17.write_msb(18, 5);
    exact17.write_lsb(138 - 11, 7);
    exact17.write_msb(18, 5);
    exact17.write_lsb(52 - 11, 7);
    exact17.write_msb(1, 5);
    exact17.write_msb(17, 5);
    exact17.write_lsb(0, 3);
    exact17.write_msb(0, 1);
    exact17.write_msb(1, 1);
    assert_eq!(inflate_gzip(&wrap_gzip(&exact17.finish())).unwrap(), b"A");

    let mut exact18 = BitWriter::new();
    write_uniform_cl(&mut exact18, 257, 11);
    exact18.write_msb(18, 5);
    exact18.write_lsb(65 - 11, 7);
    exact18.write_msb(1, 5);
    exact18.write_msb(18, 5);
    exact18.write_lsb(138 - 11, 7);
    exact18.write_msb(18, 5);
    exact18.write_lsb(52 - 11, 7);
    exact18.write_msb(1, 5);
    exact18.write_msb(18, 5);
    exact18.write_lsb(0, 7);
    exact18.write_msb(0, 1);
    exact18.write_msb(1, 1);
    assert_eq!(inflate_gzip(&wrap_gzip(&exact18.finish())).unwrap(), b"A");
}

#[test]
fn residual_security_config_catalog_usage_and_protocol_mutants() {
    assert!(evaluate_command("bash +c 'rm -rf build'").is_none());
    assert!(evaluate_command("bash -x 'rm -rf build'").is_none());

    let sql_inline =
        check_sql_statement("DROP TABLE users--c\nSELECT 1").expect("flush before comment");
    assert_eq!(sql_inline.target, "users");

    let mut cfg = UserConfig::new_isolated();
    cfg.parse_content("effort = \"high\"\neffort = \"\"\n");
    assert_eq!(cfg.effort, "high");
    assert!(cfg.to_toml().contains("effort = \"high\""));

    let cat_str_obj = ModelCatalog::parse_catalog(
        r#"{"v":5,"base":"{\"p\":{\"models\":{\"m\":{\"limit\":{\"context\":50000}}}}}"}"#,
    )
    .unwrap();
    assert_eq!(cat_str_obj.get("p/m"), Some(50_000));

    let cat_inline = ModelCatalog::parse_catalog(
        r#"{"v":5,"base":{"p":{"models":{"m":{"limit":{"context":50000}},"z":{"limit":{"context":0}}}}}}"#,
    )
    .unwrap();
    assert_eq!(cat_inline.get("p/m"), Some(50_000));
    assert_eq!(cat_inline.get("p/z"), None);

    assert_eq!(
        media_source_label("file:///tmp/other/media/img_1.png"),
        "img_1.png"
    );
    assert_eq!(
        media_source_label("file:///tmp/cache/other/img_1.png"),
        "img_1.png"
    );

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_secs() as i64;
    let mut picked = None;
    'outer: for dh in 2..=6 {
        for dm in 10..=25 {
            for ds in 15..=50 {
                if dm == ds {
                    continue;
                }
                let target = now + dh * 3600 + dm * 60 + ds;
                let rem = target.rem_euclid(86_400);
                if rem / 3600 >= 2 && (rem % 3600) / 60 >= 5 && rem % 60 >= 35 {
                    picked = Some((target, dh, dm));
                    break 'outer;
                }
            }
        }
    }
    let (target, dh, dm) = picked.expect("future time with us >= 35");
    assert_eq!(
        format_reset_time(&unix_secs_to_iso(target)),
        format!("Refreshes in {}h {}m", dh, dm)
    );
}

#[test]
fn residual_acp_fields_and_flat_tool_output() {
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
    assert_eq!(
        su_msg.step_update.unwrap().conversation_id.as_deref(),
        Some("s1")
    );

    let usage = parse_session_update(
        &json!({
            "sessionId": "s1",
            "update": {"sessionUpdate": "usage_update", "used": 100, "size": 1000}
        }),
        &mut state,
    )
    .expect("usage");
    let StreamEvent::StepUpdate(su_usage) = usage else {
        panic!("expected StepUpdate");
    };
    assert_eq!(
        su_usage.step_update.unwrap().conversation_id.as_deref(),
        Some("s1")
    );

    let flat = parse_session_update(
        &json!({
            "update": {
                "sessionUpdate": "tool_call_update",
                "name": "bash",
                "status": "completed",
                "content": [{"text": "flat_ok"}, {"text": ""}]
            }
        }),
        &mut state,
    )
    .expect("flat output");
    let StreamEvent::StepUpdate(su_flat) = flat else {
        panic!("expected StepUpdate");
    };
    assert_eq!(
        su_flat.step_update.unwrap().tool_info.unwrap().output,
        Some(Value::String("flat_ok".into()))
    );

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
    assert_eq!(re_err.result.unwrap().model.as_deref(), Some("m1"));

    let ev_ok = parse_prompt_result(
        Some("c1".into()),
        Some("m1".into()),
        None,
        Some(&json!({"stopReason": "end_turn"})),
        None,
    );
    let StreamEvent::Result(re_ok) = ev_ok else {
        panic!("expected Result");
    };
    let rd_ok = re_ok.result.unwrap();
    assert_eq!(rd_ok.conversation_id.as_deref(), Some("c1"));
    assert_eq!(rd_ok.status, Some(ResultStatus::Success));
}

#[test]
fn core_crate_self_contained_baseline_coverage() {
    assert_eq!(TitleSource::from_i64(1), TitleSource::Provisional);
    assert_eq!(TitleSource::from_i64(2), TitleSource::Semantic);
    assert_eq!(TitleSource::from_i64(3), TitleSource::Custom);
    assert_eq!(TitleSource::from_i64(0), TitleSource::Default);
    assert!(TitleSource::Custom.can_override(TitleSource::Semantic));
    assert!(!TitleSource::Default.can_override(TitleSource::Provisional));

    let sk = SessionKey::new(BackendKind::Agy, "abc");
    assert_eq!(sk.backend, BackendKind::Agy);
    assert_eq!(sk.id, "abc");

    let spec = ModelSpec::resolve(&["claude-3-7-sonnet"], None, &[]);
    assert_eq!(spec.usable(), Some(200_000));
    assert_eq!(spec.semaphore(10_000), Some(ContextSemaphore::Green));
    assert_eq!(spec.semaphore(120_000), Some(ContextSemaphore::Yellow));
    assert_eq!(spec.semaphore(190_000), Some(ContextSemaphore::Red));
    assert_eq!(format_compact_tokens(1_500), "1.5k");
    assert_eq!(format_compact_tokens(1_500_000), "1.5M");
    assert_eq!(format_compact_tokens(500), "500");

    assert_eq!(clean_text("a\x00b\tc"), "abc");
    let plan = parse_plan_info(
        Some(&json!({"paidTier": {"name": "Pro"}, "manageSubscriptionUri": "https://x"})),
        Some("u@x.com".into()),
    );
    assert_eq!(plan.tier_name, "Pro");
    assert_eq!(plan.manage_url.as_deref(), Some("https://x"));
    let summary = build_usage_summary(
        None,
        None,
        &json!({"models": {"gemini-2.5-pro": {"remainingFraction": 0.5}}}),
        None,
    )
    .expect("summary");
    assert!(!summary.groups.is_empty());

    let go = parse_go_usage(
        r#"{"usage":{"rolling":{"percent":25.0,"resetsAt":"2099-01-01T00:00:00Z"},"weekly":{"percent":50.0},"monthly":{"percent":100.0}}}"#,
    )
    .expect("go usage");
    let go_sum = summary_from_go(&go);
    assert_eq!(go_sum.groups[0].buckets.len(), 3);
    assert!(go_sum.groups[0].buckets[2].exhausted);
    assert_eq!(
        parse_credential_value(r#"{"key":" sk-1 "}"#).as_deref(),
        Some("sk-1")
    );
    let stats = parse_opencode_stats_json(
        r#"{"sessions":2,"prompts":5,"steps":9,"cost":1.25,"tokens":{"input":10,"output":20,"cache":{"read":3,"write":4}},"models":[{"model":{"id":"m","providerID":"p","variant":"high"},"steps":3,"cost":0.5}],"tools":{"totals":{"calls":2,"succeeded":2},"usage":[{"name":"bash","calls":2,"succeeded":2,"durationP50":12.5}]}}"#,
    )
    .expect("stats");
    assert_eq!(stats.sessions, 2);
    assert_eq!(stats.models.len(), 1);
    assert_eq!(stats.tools.len(), 1);

    let req = AcpRequest::new(1, "initialize", json!({}));
    assert_eq!(req.id, 1);
    let parsed_resp = parse_acp_line(r#"{"jsonrpc":"2.0","id":1,"result":{"ok":true}}"#)
        .unwrap()
        .expect("acp resp");
    assert!(matches!(parsed_resp, AcpIncoming::Response { .. }));

    assert!(format_user_message("hi").unwrap().ends_with('\n'));
    assert!(matches!(
        format_user_message("  "),
        Err(ProtocolError::EmptyPrompt)
    ));
    assert!(format_user_payload(&PromptPayload::from_text("hi")).is_ok());

    let oc_text = OpenCodeStreamParser::parse_line(r#"{"type":"text","part":{"text":"hello"}}"#)
        .unwrap()
        .expect("text");
    assert_eq!(oc_text.text_delta(), Some("hello"));
    let oc_tool = OpenCodeStreamParser::parse_line(
        r#"{"type":"tool_use","part":{"tool":"bash","callID":"c1","state":{"status":"completed","input":{"cmd":"ls"},"output":"ok"}}}"#,
    )
    .unwrap()
    .expect("tool_use");
    let StreamEvent::StepUpdate(su) = oc_tool else {
        panic!("expected StepUpdate");
    };
    assert_eq!(su.step_update.unwrap().step_type, Some(StepType::Tool));
}
