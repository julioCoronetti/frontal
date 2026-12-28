use frontal::core::backend::BackendKind;
use frontal::core::config::{sanitize_model_id, UserConfig, DEFAULT_MODE, DEFAULT_MODEL};
use frontal::core::gzip::{decode_base64, inflate_gzip};
use frontal::core::media::extract_pasted_image_path;
use frontal::core::model_catalog::ModelCatalog;
use frontal::core::model_spec::{ContextWindow, ContextWindowSource, ModelSpec};
use frontal::core::protocol::{media_uri_to_path, percent_decode_utf8, PromptPayload};

const STORED_WITH_ALL_HEADERS_B64: &str = "H4sIHgAAAAAAAwQARVgxMnRlc3QuYmluAGNvbW1lbnQhAJmpASAA3/9TdG9yZWQgYmxvY2sgcGF5bG9hZCAwMTIzNDU2Nzg5IUC8RDUgAAAA";

const DYNAMIC_HUFFMAN_B64: &str = concat!(
    "H4sIAHOBMWsC/+3S104CQRSA4XufYrE3dKctxQr23nsdZIWVXVgFG5ZnF3wCkj8xMeFk5mSSSf6rLwyqftJ1s44N47J1",
    "Cn7DOiUbRdYp+mHr7cf1IKxVnWb7o30b5fYOaq1VsXFsEz3hb0LwhOQJxROaJwxPeDyR4ok0T2RwQnCdgusUXKfgOgXX",
    "KbhOwXUKrlNwnYLrlFyn5Dol1ym5Tsl1Sq5Tcp2S65Rcp+Q6FdepuE7FdSquU3GdiutUXKfiOhXXqbhOzXVqrlNznZrr",
    "1Fyn5jo116m5Ts11aq7TcJ2G6zRcp+E6DddpuE7DdRqu03Cdhuv0uE6P6/S4Tg/pdBK9ff0Dg0PDI6Nj48mJSVdIpY2X",
    "SmeyU9Mzs3PzufzC4tLyyura+sbm1vbO7t7+weHR8cnp2fnF5dX1za0t3BX9+1I5eKiEUbUWPz7VG88vr2/vzY/Pr+//",
    "nc91p+PJd6fjafHrnj84P8ZI+ESdFQAA",
);

#[test]
fn base64_padding_and_error_cases_are_enforced() {
    assert_eq!(decode_base64("TQ==").unwrap(), b"M");
    assert_eq!(decode_base64(" T Q = = \n ").unwrap(), b"M");
    assert_eq!(decode_base64("TWE=").unwrap(), b"Ma");
    assert_eq!(decode_base64("TWFu").unwrap(), b"Man");
    assert!(decode_base64("TQ===").is_err());
    assert!(decode_base64("TQ=A").is_err());
    assert!(decode_base64("T@==").is_err());
}

#[test]
fn gzip_stored_block_with_all_header_flags_inflates_and_rejects_truncation() {
    let raw = decode_base64(STORED_WITH_ALL_HEADERS_B64).unwrap();
    let inflated = inflate_gzip(&raw).unwrap();
    assert_eq!(inflated, b"Stored block payload 0123456789!");

    assert!(inflate_gzip(&raw[..17]).is_err());

    let mut bad_magic = raw.clone();
    bad_magic[0] = 0x1e;
    assert!(inflate_gzip(&bad_magic).is_err());

    let mut bad_extra = vec![0x1f, 0x8b, 0x08, 0x04, 0, 0, 0, 0, 0, 0];
    bad_extra.extend_from_slice(&[100, 0, 0, 0, 0, 0, 0, 0]);
    assert!(inflate_gzip(&bad_extra).is_err());

    let unterminated_name = [
        0x1f, 0x8b, 0x08, 0x08, 0, 0, 0, 0, 0, 0, b'a', b'b', b'c', b'd', b'e', b'f', b'g', b'h',
    ];
    assert!(inflate_gzip(&unterminated_name).is_err());

    let unterminated_comment = [
        0x1f, 0x8b, 0x08, 0x10, 0, 0, 0, 0, 0, 0, b'c', b'o', b'm', b'm', b'e', b'n', b't', b'!',
    ];
    assert!(inflate_gzip(&unterminated_comment).is_err());

    let truncated_hcrc = [
        0x1f, 0x8b, 0x08, 0x02, 0, 0, 0, 0, 0, 0, 0xaa, 0xbb, 0, 0, 0, 0, 0, 0,
    ];
    assert!(inflate_gzip(&truncated_hcrc).is_err());

    let mut corrupt_nlen = raw;
    let deflate_start = 10 + 2 + 4 + 9 + 9 + 2;
    corrupt_nlen[deflate_start + 3] ^= 0xff;
    assert!(inflate_gzip(&corrupt_nlen).is_err());
}

#[test]
fn gzip_dynamic_huffman_and_large_payload_inflate_accurately() {
    let dyn_bytes = decode_base64(DYNAMIC_HUFFMAN_B64).unwrap();
    let inflated = inflate_gzip(&dyn_bytes).unwrap();

    let mut expected = Vec::new();
    for i in 0..64 {
        expected.extend_from_slice(
            format!("line-{i:02}: alpha beta gamma delta epsilon zeta eta theta iota kappa!\n")
                .as_bytes(),
        );
    }
    for _ in 0..3 {
        expected.extend(32u8..127u8);
    }
    expected.extend(std::iter::repeat_n(b'A', 300));
    expected.extend(std::iter::repeat_n(b'B', 300));
    for _ in 0..120 {
        expected.extend_from_slice(b"XYZ");
    }
    assert_eq!(inflated, expected);

    let big_b64 = format!(
        "H4sIAJGBMWsC/+3BgQAAAADDoPlTX+EAVQE{}rwEVuSY6gE8SAA==",
        "A".repeat(1549)
    );
    let big_gz = decode_base64(&big_b64).unwrap();
    let big_out = inflate_gzip(&big_gz).unwrap();
    assert_eq!(big_out.len(), 1_200_000);
    assert!(big_out.iter().all(|&b| b == 0));
}

#[test]
fn user_config_empty_values_comments_and_zero_context_windows() {
    let mut cfg = UserConfig::new_isolated();
    cfg.parse_content(
        "model = \"\"\nmode = \"\"\nbackend = \"\"\n[context_windows]\n\"zero-m\" = 0\n\"good-m\" = 128_000\n",
    );
    assert_eq!(cfg.model, DEFAULT_MODEL);
    assert_eq!(cfg.mode, DEFAULT_MODE);
    assert_eq!(cfg.backend, BackendKind::Agy);
    assert!(!cfg.needs_repair);
    assert_eq!(cfg.context_windows, vec![("good-m".to_string(), 128_000)]);

    cfg.set_context_window("", 100_000);
    cfg.set_context_window("ignored-zero", 0);
    assert_eq!(cfg.context_windows.len(), 1);

    let mut quoted = UserConfig::new_isolated();
    quoted.parse_content(
        "model = \"claude#high\" # inline comment\nmode = 'plan' # another comment\nbackend = \"opencode\" # tail\n",
    );
    assert_eq!(quoted.model, "claude#high");
    assert_eq!(quoted.mode, "plan");
    assert_eq!(quoted.backend, BackendKind::OpenCode);
}

#[test]
fn model_spec_sources_and_zero_protocol_hint_fallthrough() {
    assert_eq!(ContextWindowSource::Protocol.as_str(), "protocol");
    assert_eq!(ContextWindowSource::Config.as_str(), "config");
    assert_eq!(ContextWindowSource::Catalog.as_str(), "catalog");
    assert_eq!(ContextWindowSource::Heuristic.as_str(), "family");

    let resolved = ModelSpec::resolve_with_catalog(&["claude-3-7-sonnet"], Some(0), &[], None);
    let window = resolved.context_window.expect("heuristic fallback");
    assert_eq!(window.source, ContextWindowSource::Heuristic);
    assert_eq!(window.tokens, 200_000);
}

#[test]
fn model_catalog_array_secondary_id_handling() {
    let raw = r#"[
        {
            "id": "prov",
            "models": [
                { "id": "primary-m", "modelID": "secondary-m", "limit": { "context": 64000 } },
                { "id": "same-m", "modelID": "same-m", "limit": { "context": 32000 } },
                { "id": "only-id", "modelID": "", "limit": { "context": 16000 } }
            ]
        }
    ]"#;
    let catalog = ModelCatalog::parse_catalog_detailed(raw).unwrap();
    assert_eq!(catalog.get("prov/primary-m"), Some(64_000));
    assert_eq!(catalog.get("prov/secondary-m"), Some(64_000));
    assert_eq!(catalog.get("prov/same-m"), Some(32_000));
    assert_eq!(catalog.get("prov/only-id"), Some(16_000));
    assert_eq!(catalog.get("prov/"), None);
}

#[test]
fn protocol_payload_percent_decode_uri_and_backend_strings() {
    assert!(PromptPayload::from_text("   \t\n  ").is_empty());
    assert!(!PromptPayload::from_text("hello").is_empty());

    assert_eq!(percent_decode_utf8("%2f%3a%61%66"), "/:af");

    assert_eq!(
        media_uri_to_path("file://server/share/img.png"),
        "\\\\server\\share\\img.png"
    );
    assert_eq!(
        media_uri_to_path("file://host:8080/share/img.png"),
        "host:8080/share/img.png"
    );
    assert_eq!(media_uri_to_path("file://server/"), "server/");

    assert_eq!(BackendKind::Agy.as_str(), "agy");
    assert_eq!(BackendKind::OpenCode.as_str(), "opencode");
}

#[test]
fn extract_pasted_image_path_handles_single_double_and_unmatched_quotes() {
    let dir =
        std::env::temp_dir().join(format!("frontal_core_mutants_media_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let img_path = dir.join("sample.png");
    std::fs::write(&img_path, b"png").unwrap();

    let single = format!("'{}'", img_path.display());
    assert_eq!(
        extract_pasted_image_path(&single),
        Some((img_path.clone(), "image/png"))
    );

    let double = format!("\"{}\"", img_path.display());
    assert_eq!(
        extract_pasted_image_path(&double),
        Some((img_path.clone(), "image/png"))
    );

    let unmatched_single = format!("'{}", img_path.display());
    assert_eq!(extract_pasted_image_path(&unmatched_single), None);

    let unmatched_double = format!("\"{}", img_path.display());
    assert_eq!(extract_pasted_image_path(&unmatched_double), None);

    let unmatched_single_padded = format!("'{}x", img_path.display());
    assert_eq!(extract_pasted_image_path(&unmatched_single_padded), None);

    let unmatched_double_padded = format!("\"{}x", img_path.display());
    assert_eq!(extract_pasted_image_path(&unmatched_double_padded), None);

    assert_eq!(extract_pasted_image_path("'"), None);
    assert_eq!(extract_pasted_image_path("\""), None);
    assert_eq!(extract_pasted_image_path(""), None);
    assert_eq!(extract_pasted_image_path("a\nb.png"), None);
    assert_eq!(extract_pasted_image_path("a\rb.png"), None);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn config_sanitize_unclosed_section_mode_repair_and_empty_backend_guard() {
    assert_eq!(sanitize_model_id("#high"), "");

    let mut unclosed = UserConfig::new_isolated();
    unclosed.parse_content("[unclosed\nmodel = \"claude-sonnet\"\n");
    assert_eq!(unclosed.model, "claude-sonnet");

    let mut clean_mode = UserConfig::new_isolated();
    clean_mode.parse_content("mode = \"auto\"\n");
    assert_eq!(clean_mode.mode, "auto");
    assert!(!clean_mode.needs_repair);

    let mut dirty_mode = UserConfig::new_isolated();
    dirty_mode.parse_content("mode = \"AUTO!\"\n");
    assert_eq!(dirty_mode.mode, "auto");
    assert!(dirty_mode.needs_repair);

    let mut keep_backend = UserConfig::new_isolated();
    keep_backend.parse_content("backend = \"opencode\"\nbackend = \"\"\n");
    assert_eq!(keep_backend.backend, BackendKind::OpenCode);
}

#[test]
fn model_catalog_merge_and_provider_id_override_handling() {
    let mut base =
        ModelCatalog::parse_catalog(r#"{"p1":{"models":{"m1":{"limit":{"context":100000}}}}}"#)
            .unwrap();
    let extra = ModelCatalog::parse_catalog(
        r#"{"p1":{"models":{"m1":{"limit":{"context":200000}},"m2":{"limit":{"context":300000}}}}}"#,
    )
    .unwrap();
    base.merge(extra);
    assert_eq!(base.get("m2"), Some(300_000));
    assert_eq!(base.get("m1"), Some(100_000));

    let raw = r#"{
        "default_prov": {
            "models": [
                {"providerID": "custom_prov", "id": "m1", "limit": {"context": 128000}},
                {"providerID": "", "id": "m2", "limit": {"context": 64000}}
            ]
        }
    }"#;
    let catalog = ModelCatalog::parse_catalog(raw).unwrap();
    assert_eq!(catalog.get("custom_prov/m1"), Some(128_000));
    assert_eq!(catalog.get("default_prov/m2"), Some(64_000));
}

#[test]
fn model_spec_usable_zero_empty_candidate_and_strip_effort_catalog_resolution() {
    let zero = ModelSpec {
        context_window: Some(ContextWindow {
            tokens: 0,
            source: ContextWindowSource::Protocol,
        }),
    };
    assert_eq!(zero.usable(), None);

    let empty_candidate =
        ModelSpec::resolve(&["a/-high"], None, &[("b/-low".to_string(), 123_456)]);
    assert_eq!(empty_candidate.context_window, None);

    let unrelated = ModelSpec::resolve(&["gpt-5"], None, &[("llama-3".to_string(), 128_000)]);
    assert_eq!(unrelated.context_window, None);

    let catalog = ModelCatalog::parse_catalog(
        r#"{"other":{"models":{"gpt-5":{"limit":{"context":400000}}}}}"#,
    )
    .unwrap();
    let resolved =
        ModelSpec::resolve_with_catalog(&["openai/gpt-5-high"], None, &[], Some(&catalog));
    assert_eq!(resolved.usable(), Some(400_000));
}
