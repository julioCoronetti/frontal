use std::time::{SystemTime, UNIX_EPOCH};

use frontal::core::usage::parse::{
    civil_to_days, format_reset_time, is_valid_calendar, parse_available_models, parse_iso_ymd_hms,
    parse_quota_summary_groups,
};
use serde_json::json;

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
    let h = rem / 3600;
    let min = (rem % 3600) / 60;
    let s = rem % 60;
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{min:02}:{s:02}Z")
}

#[test]
fn is_valid_calendar_enforces_lengths_and_each_field_range() {
    assert!(is_valid_calendar(&[2026, 5, 1, 99], &[10, 20]));
    assert!(is_valid_calendar(&[2026, 5, 1], &[10, 20, 60]));
    assert!(!is_valid_calendar(&[2026, 5], &[10, 20]));
    assert!(!is_valid_calendar(&[2026, 5, 1], &[10]));

    assert!(!is_valid_calendar(&[1969, 5, 1], &[10, 20, 0]));
    assert!(!is_valid_calendar(&[10000, 5, 1], &[10, 20, 0]));
    assert!(!is_valid_calendar(&[2026, 0, 1], &[10, 20, 0]));
    assert!(!is_valid_calendar(&[2026, 13, 1], &[10, 20, 0]));
    assert!(!is_valid_calendar(&[2026, 5, 0], &[10, 20, 0]));
    assert!(!is_valid_calendar(&[2026, 5, 32], &[10, 20, 0]));
    assert!(!is_valid_calendar(&[2026, 5, 1], &[-1, 20, 0]));
    assert!(!is_valid_calendar(&[2026, 5, 1], &[24, 20, 0]));
    assert!(!is_valid_calendar(&[2026, 5, 1], &[10, -1, 0]));
    assert!(!is_valid_calendar(&[2026, 5, 1], &[10, 60, 0]));
    assert!(!is_valid_calendar(&[2026, 5, 1], &[10, 20, -1]));
    assert!(!is_valid_calendar(&[2026, 5, 1], &[10, 20, 61]));
}

#[test]
fn civil_to_days_and_parse_iso_ymd_hms_cover_negative_years_and_boundaries() {
    assert_eq!(civil_to_days(-1, 12, 31), -719529);
    assert_eq!(civil_to_days(0, 1, 1), -719528);
    assert_eq!(civil_to_days(1970, 1, 1), 0);
    assert_eq!(civil_to_days(1970, 2, 1), 31);
    assert_eq!(civil_to_days(1970, 3, 1), 59);

    assert_eq!(
        parse_iso_ymd_hms("2026-05-01T12:30Z"),
        Some(([2026, 5, 1], [12, 30, 0]))
    );
    assert!(parse_iso_ymd_hms("2026-05-01T12:30:xxZ").is_none());
    assert!(parse_iso_ymd_hms("2026-xx-01T12:30:00Z").is_none());
}

#[test]
fn format_reset_time_covers_hours_minutes_seconds_and_fallbacks() {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_secs() as i64;

    let mut picked = None;
    'outer: for dh in 2..=6 {
        for dm in 10..=25 {
            for ds in 20..=40 {
                if dm == ds {
                    continue;
                }
                let diff = dh * 3600 + dm * 60 + ds;
                let target = now + diff;
                let rem = target.rem_euclid(86_400);
                let uh = rem / 3600;
                let um = (rem % 3600) / 60;
                let us = rem % 60;
                if uh >= 2 && um >= 5 && us >= 10 {
                    picked = Some((target, dh, dm));
                    break 'outer;
                }
            }
        }
    }
    let (target, dh, dm) = picked.expect("must find deterministic future timestamp");
    assert_eq!(
        format_reset_time(&unix_secs_to_iso(target)),
        format!("Refreshes in {}h {}m", dh, dm)
    );

    assert_eq!(
        format_reset_time(&unix_secs_to_iso(now + 15 * 60 + 30)),
        "Refreshes in 15m"
    );
    assert_eq!(
        format_reset_time(&unix_secs_to_iso(now + 20)),
        "Refreshes in 1m"
    );
    assert_eq!(
        format_reset_time(&unix_secs_to_iso(now - 10)),
        "Quota available"
    );
    assert_eq!(format_reset_time("not-an-iso"), "Resets periodically");
}

#[test]
fn parse_available_models_covers_provider_and_family_predicates() {
    let flash_no_provider = json!({
        "models": {
            "gemini-2.5-flash": {
                "displayName": "Gemini 2.5 Flash",
                "remainingFraction": 0.4
            }
        }
    });
    let groups = parse_available_models(&flash_no_provider).expect("flash group");
    assert_eq!(groups[0].name, "GEMINI MODELS");
    assert_eq!(groups[0].buckets.len(), 2);
    assert_eq!(groups[0].buckets[1].name, "Five Hour Limit Remaining");

    let flash_before_pro = json!({
        "models": [
            {
                "id": "gemini-2.5-flash",
                "displayName": "Gemini 2.5 Flash",
                "modelProvider": "GOOGLE",
                "remainingFraction": 0.2
            },
            {
                "id": "gemini-2.5-pro",
                "displayName": "Gemini 2.5 Pro",
                "remainingFraction": 0.8
            }
        ]
    });
    let groups = parse_available_models(&flash_before_pro).expect("pro over flash");
    assert!((groups[0].buckets[0].remaining_pct - 80.0).abs() < 0.01);
    assert!((groups[0].buckets[1].remaining_pct - 20.0).abs() < 0.01);

    let gemini_only = json!({
        "models": {
            "gemini-custom": {
                "displayName": "Gemini Custom",
                "remainingFraction": 0.6
            }
        }
    });
    let groups = parse_available_models(&gemini_only).expect("gemini_any fallback");
    assert_eq!(groups[0].name, "GEMINI MODELS");
    assert_eq!(groups[0].buckets.len(), 1);

    let unrelated = json!({
        "models": {
            "other-model": {
                "displayName": "Other Model",
                "modelProvider": "OTHER",
                "remainingFraction": 0.5
            }
        }
    });
    assert!(parse_available_models(&unrelated).is_none());

    for payload in [
        json!({"models": {"gpt-oss-small": {"displayName": "GPT OSS", "remainingFraction": 0.5}}}),
        json!({"models": {"model-120b": {"displayName": "Model 120B", "remainingFraction": 0.5}}}),
        json!({"models": {"o3-mini": {"displayName": "O3 Mini", "modelProvider": "OPENAI", "remainingFraction": 0.5}}}),
    ] {
        let groups = parse_available_models(&payload).expect("gpt group");
        assert_eq!(groups[0].name, "CLAUDE AND GPT MODELS");
        assert_eq!(groups[0].buckets[0].name, "Five Hour Limit Remaining");
    }
}

#[test]
fn parse_quota_summary_groups_marks_exhausted_from_either_disabled_or_is_exhausted() {
    let payload = json!({
        "groups": [
            {
                "displayName": "Test Group",
                "buckets": [
                    {
                        "displayName": "Disabled Only",
                        "remainingFraction": 0.5,
                        "disabled": true,
                        "isExhausted": false
                    },
                    {
                        "displayName": "Exhausted Only",
                        "remainingFraction": 0.5,
                        "disabled": false,
                        "isExhausted": true
                    }
                ]
            }
        ]
    });
    let groups = parse_quota_summary_groups(&payload);
    assert_eq!(groups.len(), 1);
    assert!(groups[0].buckets[0].exhausted);
    assert!(groups[0].buckets[1].exhausted);
}
