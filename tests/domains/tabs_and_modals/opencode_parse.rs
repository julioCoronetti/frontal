use std::time::{SystemTime, UNIX_EPOCH};

use frontal::core::usage::opencode_parse::{format_reset_epoch, parse_iso_ms, strip_ansi};

#[test]
fn strip_ansi_handles_csi_osc_bel_osc_st_and_unknown_escapes() {
    assert_eq!(strip_ansi("\x1b[31mhi\x1b[0m"), "hi");
    assert_eq!(strip_ansi("\x1b]0;title\x07ok"), "ok");
    assert_eq!(strip_ansi("\x1b]0;a\\b\x1b\\ok"), "ok");
    assert_eq!(strip_ansi("\x1b]0;x\x1bAy\x1b\\ok"), "ok");
    assert_eq!(strip_ansi("\x1b]0;title\x1b\\ok"), "ok");
    assert_eq!(strip_ansi("\x1bXok"), "Xok");
    assert_eq!(strip_ansi("hi\x1b"), "hi");
}

#[test]
fn parse_iso_ms_computes_exact_day_hour_minute_and_second_millis() {
    assert_eq!(parse_iso_ms("1970-01-02T03:04:05Z"), Some(97_445_000));
    assert!(parse_iso_ms("invalid").is_none());
}

#[test]
fn format_reset_epoch_covers_days_hours_minutes_and_fallbacks() {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_millis() as i64;

    let two_days_five_hours = now_ms + ((2 * 1_440 + 5 * 60 + 17) * 60_000 + 30_000);
    assert_eq!(
        format_reset_epoch(Some(two_days_five_hours)),
        "Refreshes in 2d 5h"
    );

    let three_hours_25m = now_ms + ((3 * 60 + 25) * 60_000 + 30_000);
    assert_eq!(
        format_reset_epoch(Some(three_hours_25m)),
        "Refreshes in 3h 25m"
    );

    let twelve_mins = now_ms + (12 * 60_000 + 30_000);
    assert_eq!(format_reset_epoch(Some(twelve_mins)), "Refreshes in 12m");

    assert_eq!(format_reset_epoch(Some(now_ms + 10_000)), "Refreshes in 1m");
    assert_eq!(format_reset_epoch(Some(now_ms - 5_000)), "Quota available");
    assert_eq!(format_reset_epoch(None), "Resets periodically");
}
