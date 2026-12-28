mod shell_eval;
mod shell_parsing;
mod sql;

use frontal::core::security::{evaluate_command, evaluate_tool_call, RiskCategory};
use serde_json::json;

#[test]
fn risk_category_titles_match_expected_labels() {
    assert_eq!(
        RiskCategory::RecursiveDeletion.title(),
        "Recursive Deletion"
    );
    assert_eq!(
        RiskCategory::DestructiveVcs.title(),
        "Destructive VCS Action"
    );
    assert_eq!(RiskCategory::DiskManipulation.title(), "Disk Manipulation");
    assert_eq!(
        RiskCategory::DestructiveSql.title(),
        "Destructive SQL Operation"
    );
}

#[test]
fn evaluate_tool_call_extracts_string_params_and_fallback_respecting_non_exec_tools() {
    assert!(evaluate_tool_call("read_file", Some(1), Some(&json!("rm -rf build")), None).is_none());
    assert!(evaluate_tool_call("grep_search", None, None, Some("rm -rf build")).is_none());

    let direct = evaluate_tool_call("run_command", Some(7), Some(&json!("rm -rf build")), None)
        .expect("string param must trigger assessment");
    assert_eq!(direct.category, RiskCategory::RecursiveDeletion);
    assert_eq!(direct.tool_name, "run_command");
    assert_eq!(direct.step_index, Some(7));
    assert_eq!(direct.target, "build");

    let from_fallback = evaluate_tool_call(
        "run_command",
        Some(9),
        Some(&json!("   \t\n  ")),
        Some("rm -rf build"),
    )
    .expect("whitespace string param must fall back to fallback_args");
    assert_eq!(from_fallback.category, RiskCategory::RecursiveDeletion);
    assert_eq!(from_fallback.step_index, Some(9));

    let from_obj = evaluate_tool_call(
        "run_command",
        None,
        Some(&json!({"CommandLine": "  ", "query": "DROP TABLE users"})),
        None,
    )
    .expect("object query key must trigger SQL assessment");
    assert_eq!(from_obj.category, RiskCategory::DestructiveSql);
    assert_eq!(from_obj.target, "users");

    assert!(evaluate_tool_call("run_command", None, Some(&json!(42)), Some("   ")).is_none());
}

#[test]
fn cmd_subshell_handles_flags_empty_command_and_nested_danger() {
    assert!(evaluate_command("cmd /v /q").is_none());
    assert!(evaluate_command("cmd /c").is_none());
    assert!(evaluate_command("cmd /k").is_none());
    assert!(evaluate_command("cmd /q echo safe").is_none());

    let danger_c = evaluate_command("cmd /q /c rm -rf build").expect("cmd /c danger");
    assert_eq!(danger_c.category, RiskCategory::RecursiveDeletion);
    assert_eq!(danger_c.target, "build");

    let danger_k = evaluate_command("cmd.exe /v /k del /s build").expect("cmd /k danger");
    assert_eq!(danger_k.category, RiskCategory::RecursiveDeletion);
    assert_eq!(danger_k.target, "build");
}

#[test]
fn powershell_action_skips_valued_flags_and_handles_encoded_and_file() {
    for cmd in [
        "pwsh -ExecutionPolicy Bypass rm -rf build",
        "pwsh -ep Bypass rm -rf build",
        "pwsh -WindowStyle Hidden rm -rf build",
        "pwsh -InputFormat Text rm -rf build",
        "pwsh -OutputFormat Text rm -rf build",
        "pwsh -WorkingDirectory C:\\tmp rm -rf build",
        "pwsh -NoProfile -NonInteractive rm -rf build",
        "powershell.exe -Command rm -rf build",
    ] {
        let danger = evaluate_command(cmd).unwrap_or_else(|| panic!("expected danger for: {cmd}"));
        assert_eq!(danger.category, RiskCategory::RecursiveDeletion);
        assert_eq!(danger.target, "build");
    }

    assert!(evaluate_command("pwsh -File script.ps1 rm -rf build").is_none());
    assert!(evaluate_command("pwsh -Command").is_none());
    assert!(evaluate_command("pwsh -NoProfile").is_none());

    let encoded = evaluate_command("pwsh -EncodedCommand SQB=").expect("encoded command danger");
    assert_eq!(encoded.category, RiskCategory::RecursiveDeletion);
    assert_eq!(encoded.target, "encoded PowerShell command");
}

#[test]
fn windows_slash_and_ps_recurse_flags_avoid_false_positives() {
    assert!(evaluate_command("del foo.txt").is_none());
    assert!(evaluate_command("del /q foo.txt").is_none());
    assert!(evaluate_command("erase /f foo.txt").is_none());
    assert!(evaluate_command("rm foo.txt").is_none());
    assert!(evaluate_command("remove-item foo.txt").is_none());
    assert!(evaluate_command("ri foo.txt").is_none());

    let del_s = evaluate_command("del /s build").expect("del /s");
    assert_eq!(del_s.category, RiskCategory::RecursiveDeletion);
    assert_eq!(del_s.target, "build");

    let del_combo = evaluate_command("del /f/s build").expect("del /f/s");
    assert_eq!(del_combo.category, RiskCategory::RecursiveDeletion);
    assert_eq!(del_combo.target, "build");

    let rm_long = evaluate_command("rm --recursive build").expect("rm --recursive");
    assert_eq!(rm_long.category, RiskCategory::RecursiveDeletion);
    assert_eq!(rm_long.target, "build");

    let ri_rec = evaluate_command("remove-item -r build").expect("remove-item -r");
    assert_eq!(ri_rec.category, RiskCategory::RecursiveDeletion);
    assert_eq!(ri_rec.target, "build");
}

#[test]
fn windows_format_detection_enforces_drive_device_and_flag_boundaries() {
    for safe in [
        "format json",
        "format --check",
        "format a:extra",
        "format 1:",
        "format ab",
    ] {
        assert!(
            evaluate_command(safe).is_none(),
            "expected safe format command: {safe}"
        );
    }

    for dangerous in [
        "format C:",
        r"format \\.\PhysicalDrive1",
        r"format \\?\Volume{123}",
        "format /fs:ntfs D:",
        "format /q disk",
        "format /y disk",
        "format.com disk",
        "format.exe disk",
    ] {
        let danger = evaluate_command(dangerous)
            .unwrap_or_else(|| panic!("expected disk manipulation for: {dangerous}"));
        assert_eq!(danger.category, RiskCategory::DiskManipulation);
    }
}
