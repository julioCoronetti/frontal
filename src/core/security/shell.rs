use super::sql::{check_sql_statement, is_likely_sql};
use super::windows_shell::{
    extract_cmd_subshell, extract_powershell_action, has_ps_recurse_flag, has_windows_slash_flag,
    looks_like_windows_format_args, PowerShellAction,
};
use super::{danger_assessment, DangerAssessment, RiskCategory};

const MAX_EVAL_DEPTH: usize = 8;

pub fn evaluate_command(raw: &str) -> Option<DangerAssessment> {
    evaluate_command_with_depth(raw, 0)
}

fn evaluate_command_with_depth(raw: &str, depth: usize) -> Option<DangerAssessment> {
    if depth >= MAX_EVAL_DEPTH {
        return Some(danger_assessment(
            RiskCategory::RecursiveDeletion,
            raw,
            "nested subshell".to_string(),
            "Nested subshell evaluation depth limit exceeded",
        ));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if is_likely_sql(trimmed) {
        if let danger @ Some(_) = check_sql_statement(trimmed) {
            return danger;
        }
    }
    split_shell_segments(trimmed)
        .into_iter()
        .find_map(|seg| evaluate_shell_segment_with_depth(seg, trimmed, depth))
}

fn is_posix_escape_target(next: char) -> bool {
    matches!(next, '\'' | '"' | ';' | '|' | '&' | '\n')
}

pub fn split_shell_segments(cmd: &str) -> Vec<&str> {
    let mut segments = Vec::new();
    let (mut in_single, mut in_double) = (false, false);
    let mut start = 0;
    let chars: Vec<(usize, char)> = cmd.char_indices().collect();
    let n = chars.len();
    let mut idx = 0;

    while idx < n {
        let (byte_pos, ch) = chars[idx];
        if ch == '\\'
            && !in_single
            && idx + 1 < n
            && (is_posix_escape_target(chars[idx + 1].1) || chars[idx + 1].1 == '\\')
        {
            idx += 2;
            continue;
        }
        if ch == '\'' && !in_double {
            in_single = !in_single;
        } else if ch == '"' && !in_single {
            in_double = !in_double;
        } else if !in_single && !in_double {
            let is_and_or = (ch == '&' || ch == '|') && idx + 1 < n && chars[idx + 1].1 == ch;
            let is_redirection_amp = ch == '&'
                && ((idx > 0 && matches!(chars[idx - 1].1, '>' | '<'))
                    || (idx + 1 < n && matches!(chars[idx + 1].1, '>' | '<')));
            let is_single_amp = ch == '&' && !is_and_or && !is_redirection_amp;
            if is_and_or || is_single_amp || ch == ';' || ch == '\n' || ch == '|' {
                let seg = cmd[start..byte_pos].trim();
                if !seg.is_empty() {
                    segments.push(seg);
                }
                if is_and_or {
                    start = chars[idx + 1].0 + chars[idx + 1].1.len_utf8();
                    idx += 2;
                    continue;
                }
                start = byte_pos + ch.len_utf8();
            }
        }
        idx += 1;
    }
    let tail = cmd[start..].trim();
    if !tail.is_empty() {
        segments.push(tail);
    }
    segments
}

pub fn tokenize_words(segment: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let (mut in_single, mut in_double) = (false, false);
    let chars: Vec<char> = segment.chars().collect();
    let n = chars.len();
    let mut i = 0;

    while i < n {
        let ch = chars[i];
        if ch == '\\' && !in_single && i + 1 < n {
            let next = chars[i + 1];
            let escapes_quote_or_ws = if in_double {
                next == '"'
            } else {
                matches!(next, ' ' | '\t' | '\'' | '"' | ';' | '|' | '&')
            };
            if escapes_quote_or_ws {
                current.push(next);
                i += 2;
                continue;
            }
        }
        if ch == '\'' && !in_double {
            in_single = !in_single;
        } else if ch == '"' && !in_single {
            in_double = !in_double;
        } else if ch.is_whitespace() && !in_single && !in_double {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
        i += 1;
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

pub fn evaluate_shell_segment(seg: &str, full_cmd: &str) -> Option<DangerAssessment> {
    evaluate_shell_segment_with_depth(seg, full_cmd, 0)
}

fn extract_subshell_command(args: &[String]) -> Option<&str> {
    let mut i = 0;
    let mut saw_c = false;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--" {
            return if saw_c {
                args.get(i + 1).map(String::as_str)
            } else {
                None
            };
        }
        if matches!(arg.as_str(), "--rcfile" | "--init-file") {
            i += 2;
            continue;
        }
        if arg.starts_with("--") {
            i += 1;
            continue;
        }
        if (arg.starts_with('-') || arg.starts_with('+')) && arg.len() > 1 {
            let flags = &arg[1..];
            if arg.starts_with('-') && flags.contains('c') {
                saw_c = true;
            }
            if flags.contains('o') || flags.contains('O') {
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }
        return if saw_c { Some(arg.as_str()) } else { None };
    }
    None
}

fn evaluate_shell_segment_with_depth(
    seg: &str,
    full_cmd: &str,
    depth: usize,
) -> Option<DangerAssessment> {
    let raw_words = tokenize_words(seg);
    if raw_words.is_empty() {
        return None;
    }

    let mut idx = 0;
    while idx < raw_words.len() && raw_words[idx].contains('=') && !raw_words[idx].starts_with('-')
    {
        idx += 1;
    }
    while idx < raw_words.len() {
        let base = extract_basename(&raw_words[idx]);
        if !matches!(
            base.as_str(),
            "sudo" | "env" | "nohup" | "time" | "command" | "exec"
        ) {
            break;
        }
        idx += 1;
        while idx < raw_words.len() && raw_words[idx].starts_with('-') {
            idx += 1;
        }
    }
    if idx >= raw_words.len() {
        return None;
    }

    let raw_exe = &raw_words[idx];
    let exe = extract_basename(raw_exe);
    let args = &raw_words[idx + 1..];

    if is_safe_read_command(&exe) {
        return None;
    }
    if matches!(exe.as_str(), "sh" | "bash" | "zsh" | "dash") {
        if let Some(inner) = extract_subshell_command(args) {
            return evaluate_command_with_depth(inner, depth + 1);
        }
    }
    if exe == "cmd" {
        if let Some(inner) = extract_cmd_subshell(args) {
            return evaluate_command_with_depth(&inner, depth + 1);
        }
    }
    if matches!(exe.as_str(), "powershell" | "pwsh") {
        match extract_powershell_action(args) {
            PowerShellAction::Command(inner) => {
                return evaluate_command_with_depth(&inner, depth + 1);
            }
            PowerShellAction::Encoded => {
                return Some(danger_assessment(
                    RiskCategory::RecursiveDeletion,
                    full_cmd,
                    String::from("encoded PowerShell command"),
                    "Obfuscated PowerShell -EncodedCommand execution",
                ));
            }
            PowerShellAction::None => {}
        }
    }
    if exe == "rm"
        && (has_ps_recurse_flag(args)
            || args.iter().any(|a| {
                a.starts_with('-') && !a.starts_with("--") && (a.contains('r') || a.contains('R'))
            }))
    {
        return Some(danger_assessment(
            RiskCategory::RecursiveDeletion,
            full_cmd,
            first_positional_arg(args, "filesystem paths"),
            "Recursive file or directory deletion",
        ));
    }
    if matches!(exe.as_str(), "remove-item" | "ri")
        && (has_ps_recurse_flag(args) || has_windows_slash_flag(args, 's'))
    {
        return Some(danger_assessment(
            RiskCategory::RecursiveDeletion,
            full_cmd,
            first_positional_arg(args, "filesystem paths"),
            "Recursive file or directory deletion",
        ));
    }
    if matches!(exe.as_str(), "del" | "erase")
        && (has_windows_slash_flag(args, 's') || has_ps_recurse_flag(args))
    {
        return Some(danger_assessment(
            RiskCategory::RecursiveDeletion,
            full_cmd,
            first_positional_arg(args, "filesystem paths"),
            "Recursive Windows file deletion",
        ));
    }
    if matches!(exe.as_str(), "rmdir" | "rd") {
        return Some(danger_assessment(
            RiskCategory::RecursiveDeletion,
            full_cmd,
            first_positional_arg(args, "directory"),
            "Directory removal",
        ));
    }
    if exe == "git" && !args.is_empty() {
        return evaluate_git_command(args, full_cmd);
    }
    if matches!(
        exe.as_str(),
        "psql" | "sqlite3" | "sqlite" | "mysql" | "duckdb" | "mariadb"
    ) {
        for arg in args {
            if let Some(danger) = check_sql_statement(arg) {
                return Some(danger_assessment(
                    danger.category,
                    full_cmd,
                    danger.target,
                    "Destructive SQL executed via database CLI",
                ));
            }
        }
    }
    if matches!(
        exe.as_str(),
        "dd" | "shred" | "wipefs" | "fdisk" | "parted" | "diskpart" | "clear-disk"
    ) {
        let target = args
            .iter()
            .find(|a| a.starts_with("of="))
            .map(|a| a.trim_start_matches("of=").to_string())
            .unwrap_or_else(|| first_positional_arg(args, "storage device"));
        return Some(danger_assessment(
            RiskCategory::DiskManipulation,
            full_cmd,
            target,
            "Direct disk or block device manipulation",
        ));
    }
    if exe.starts_with("mkfs") || (exe == "format" && looks_like_windows_format_args(raw_exe, args))
    {
        return Some(danger_assessment(
            RiskCategory::DiskManipulation,
            full_cmd,
            first_positional_arg(args, "target partition"),
            "Filesystem formatting will erase partition data",
        ));
    }
    None
}

fn evaluate_git_command(args: &[String], full_cmd: &str) -> Option<DangerAssessment> {
    let mut i = 0;
    while i < args.len() && args[i].starts_with('-') {
        i += if matches!(
            args[i].as_str(),
            "-C" | "-c" | "--work-tree" | "--git-dir" | "--namespace"
        ) {
            2
        } else {
            1
        };
    }
    if i >= args.len() {
        return None;
    }
    let (sub, sub_args) = (&args[i], &args[i + 1..]);
    if sub == "reset" && sub_args.iter().any(|a| a == "--hard") {
        return Some(danger_assessment(
            RiskCategory::DestructiveVcs,
            full_cmd,
            first_positional_arg(sub_args, "HEAD"),
            "Hard reset will discard all uncommitted changes",
        ));
    }
    if sub == "clean"
        && sub_args
            .iter()
            .any(|a| a == "--force" || (a.starts_with('-') && a.contains('f')))
    {
        return Some(danger_assessment(
            RiskCategory::DestructiveVcs,
            full_cmd,
            String::from("untracked files and directories"),
            "Permanent deletion of untracked workspace files",
        ));
    }
    if sub == "push"
        && sub_args
            .iter()
            .any(|a| (a == "--force" || a == "-f") && a != "--force-with-lease")
    {
        return Some(danger_assessment(
            RiskCategory::DestructiveVcs,
            full_cmd,
            first_positional_arg(sub_args, "remote repository"),
            "Forced push will overwrite remote commit history",
        ));
    }
    if sub == "branch" && sub_args.iter().any(|a| a == "-D") {
        return Some(danger_assessment(
            RiskCategory::DestructiveVcs,
            full_cmd,
            first_positional_arg(sub_args, "branch"),
            "Forced branch deletion",
        ));
    }
    None
}

fn first_positional_arg(args: &[String], default: &'static str) -> String {
    args.iter()
        .find(|a| !a.starts_with('-') && !a.starts_with('/'))
        .cloned()
        .unwrap_or_else(|| default.to_string())
}

fn extract_basename(path_str: &str) -> String {
    let trimmed = path_str.trim_matches('\'').trim_matches('"');
    let base = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let lower = base.to_ascii_lowercase();
    for ext in [".exe", ".cmd", ".bat", ".com"] {
        if let Some(stem) = lower.strip_suffix(ext) {
            if !stem.is_empty() {
                return stem.to_string();
            }
        }
    }
    lower
}

fn is_safe_read_command(exe: &str) -> bool {
    matches!(
        exe,
        "cat"
            | "ls"
            | "grep"
            | "rg"
            | "echo"
            | "printf"
            | "head"
            | "tail"
            | "less"
            | "more"
            | "wc"
            | "stat"
            | "find"
    )
}
