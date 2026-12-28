use frontal_core::config::{UserConfig, DEFAULT_MODEL};
use frontal_core::media::extract_pasted_image_path;
use frontal_core::model_catalog::ModelCatalog;
use frontal_core::model_spec::ModelSpec;
use frontal_core::security::check_sql_statement;
use frontal_core::usage::opencode_parse::{
    parse_go_usage, parse_opencode_stats_json, summary_from_go,
};
use frontal_core::usage::parse::{parse_available_models, parse_iso_ymd_hms};
use serde_json::json;

#[test]
fn model_spec_resolve_remaining_compaction_and_margin_exact_values() {
    let from_hint = ModelSpec::resolve_with_catalog(&["unknown-m"], Some(150_000), &[], None);
    assert_eq!(from_hint.usable(), Some(150_000));

    let from_override = ModelSpec::resolve_with_catalog(
        &["claude-3-7-sonnet"],
        None,
        &[("claude-3-7-sonnet".to_string(), 180_000)],
        None,
    );
    assert_eq!(from_override.usable(), Some(180_000));

    let spec = ModelSpec::resolve(&["claude-3-7-sonnet"], None, &[]);
    assert_eq!(spec.usable(), Some(200_000));
    assert_eq!(spec.remaining(50_000), Some(150_000));
    assert_eq!(spec.compaction_threshold(), Some(150_000));
    assert_eq!(spec.compact_margin(100_000), Some(50_000));
}

#[test]
fn usage_opencode_summary_sanitization_variants_and_parse_boundaries() {
    let go = parse_go_usage(
        r#"{"usage":{"rolling":{"percent":25.0},"weekly":{"percent":50.0},"monthly":{"percent":100.0}}}"#,
    )
    .expect("go usage");
    let sum = summary_from_go(&go);
    assert!((sum.groups[0].buckets[0].remaining_pct - 75.0).abs() < 0.01);
    assert!((sum.groups[0].buckets[1].remaining_pct - 50.0).abs() < 0.01);

    let stats = parse_opencode_stats_json(
        r#"{
            "cost": -5.0,
            "models": [
                {"model": {"id": "m1", "variant": ""}, "steps": 3, "cost": 1.25},
                {"model": {"id": "m2", "variant": "default"}, "steps": 2, "cost": -2.0},
                {"model": {"id": "m3", "variant": "high"}, "steps": 1, "cost": 0.0}
            ],
            "tools": {
                "usage": [
                    {"name": "t1", "calls": 2, "durationP50": 12.5},
                    {"name": "t2", "calls": 1, "durationP50": -1.0}
                ]
            }
        }"#,
    )
    .expect("stats");
    assert_eq!(stats.cost, 0.0);
    assert_eq!(stats.models[0].variant, None);
    assert!((stats.models[0].cost - 1.25).abs() < 1e-6);
    assert_eq!(stats.models[1].variant, None);
    assert_eq!(stats.models[1].cost, 0.0);
    assert_eq!(stats.models[2].variant.as_deref(), Some("high"));
    assert_eq!(stats.tools[0].duration_p50_ms, Some(12.5));
    assert_eq!(stats.tools[1].duration_p50_ms, None);

    assert!(parse_iso_ymd_hms("2026-05T12:00:00Z").is_none());
    assert!(parse_iso_ymd_hms("2026-05-01T12:30:00:00Z").is_none());

    let models_payload = json!({
        "models": [
            {
                "id": "gemini-2.5-pro",
                "displayName": "Gemini 2.5 Pro",
                "disabled": true,
                "isExhausted": false,
                "remainingFraction": 0.5
            },
            {
                "id": "gemini-2.5-flash",
                "displayName": "Gemini 2.5 Flash",
                "disabled": false,
                "isExhausted": true,
                "remainingFraction": 0.5
            }
        ]
    });
    let groups = parse_available_models(&models_payload).expect("groups");
    assert!(groups[0].buckets[0].exhausted);
    assert!(groups[0].buckets[1].exhausted);

    let frac_payload = json!({
        "models": [
            {
                "id": "gemini-2.5-pro",
                "displayName": "Gemini 2.5 Pro",
                "remainingFraction": 0.0
            },
            {
                "id": "gemini-2.5-flash",
                "displayName": "Gemini 2.5 Flash",
                "remainingFraction": 0.5,
                "resetTime": "2099-01-01T00:00:00Z"
            }
        ]
    });
    let frac_groups = parse_available_models(&frac_payload).expect("frac groups");
    assert!(frac_groups[0].buckets[0].exhausted);
    assert!(!frac_groups[0].buckets[1].exhausted);
    assert!(frac_groups[0].buckets[1]
        .reset_label
        .starts_with("Refreshes in "));
}

#[test]
fn catalog_config_media_unescape_and_sql_block_comment_flush() {
    assert!(ModelCatalog::default().is_empty());

    let from_body_str = ModelCatalog::parse_catalog(
        r#"{"body":"{\"p\":{\"models\":{\"m\":{\"limit\":{\"context\":32000}}}}}"}"#,
    )
    .unwrap();
    assert!(!from_body_str.is_empty());
    assert_eq!(from_body_str.get("p/m"), Some(32_000));

    let from_body_obj_ok = ModelCatalog::parse_catalog(
        r#"{"body":{"p":{"models":{"m":{"limit":{"context":32000}}}}}}"#,
    )
    .unwrap();
    assert_eq!(from_body_obj_ok.get("p/m"), Some(32_000));

    let isolated = UserConfig::new_isolated();
    assert!(isolated.isolated);
    assert_eq!(isolated.model, DEFAULT_MODEL);

    let default_cfg = UserConfig::default_config();
    assert!(!default_cfg.isolated);
    assert_eq!(default_cfg.model, DEFAULT_MODEL);

    let dir = std::env::temp_dir().join(format!("frontal_core_unescape_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let img_path = dir.join("my image.png");
    std::fs::write(&img_path, b"png").unwrap();

    let escaped = format!(
        r"{}/my\ image.png",
        dir.display().to_string().replace('\\', "/")
    );
    let parsed = extract_pasted_image_path(&escaped).expect("escaped space path");
    assert_eq!(parsed.1, "image/png");
    assert!(parsed.0.ends_with("my image.png"));

    let _ = std::fs::remove_dir_all(&dir);

    let sql_block =
        check_sql_statement("DROP TABLE users/*c*/SELECT 1").expect("flush before block comment");
    assert_eq!(sql_block.target, "users");
}
