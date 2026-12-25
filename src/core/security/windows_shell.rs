pub(super) enum PowerShellAction {
    Command(String),
    Encoded,
    None,
}

pub(super) fn extract_cmd_subshell(args: &[String]) -> Option<String> {
    let mut i = 0;
    while i < args.len() {
        let lower = args[i].to_ascii_lowercase();
        if lower == "/c" || lower == "/k" {
            let rest = &args[i + 1..];
            return if rest.is_empty() {
                None
            } else {
                Some(rest.join(" "))
            };
        }
        if lower.starts_with('/') {
            i += 1;
            continue;
        }
        break;
    }
    None
}

pub(super) fn is_ps_flag_prefix(arg: &str, full: &str, min_len: usize) -> bool {
    let Some(stripped) = arg.strip_prefix('-').or_else(|| arg.strip_prefix('/')) else {
        return false;
    };
    let lower = stripped.to_ascii_lowercase();
    lower.len() >= min_len && full.starts_with(&lower)
}

pub(super) fn extract_powershell_action(args: &[String]) -> PowerShellAction {
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if is_ps_flag_prefix(arg, "encodedcommand", 1)
            && !is_ps_flag_prefix(arg, "executionpolicy", 2)
        {
            return PowerShellAction::Encoded;
        }
        if is_ps_flag_prefix(arg, "command", 1) {
            let rest = &args[i + 1..];
            return if rest.is_empty() {
                PowerShellAction::None
            } else {
                PowerShellAction::Command(rest.join(" "))
            };
        }
        if is_ps_flag_prefix(arg, "file", 1) {
            return PowerShellAction::None;
        }
        if is_ps_flag_prefix(arg, "executionpolicy", 2)
            || arg.eq_ignore_ascii_case("-ep")
            || is_ps_flag_prefix(arg, "windowstyle", 1)
            || is_ps_flag_prefix(arg, "inputformat", 2)
            || is_ps_flag_prefix(arg, "outputformat", 2)
            || is_ps_flag_prefix(arg, "workingdirectory", 2)
        {
            i += 2;
            continue;
        }
        if arg.starts_with('-') || arg.starts_with('/') {
            i += 1;
            continue;
        }
        return PowerShellAction::Command(args[i..].join(" "));
    }
    PowerShellAction::None
}

pub(super) fn has_windows_slash_flag(args: &[String], flag_char: char) -> bool {
    args.iter().any(|a| {
        if !a.starts_with('/') {
            return false;
        }
        a.split('/')
            .skip(1)
            .any(|part| part.len() == 1 && part.eq_ignore_ascii_case(&flag_char.to_string()))
    })
}

pub(super) fn has_ps_recurse_flag(args: &[String]) -> bool {
    args.iter()
        .any(|a| is_ps_flag_prefix(a, "recurse", 1) || a == "--recursive")
}

pub(super) fn looks_like_windows_format_args(raw_exe: &str, args: &[String]) -> bool {
    let lower_exe = raw_exe
        .trim_matches('\'')
        .trim_matches('"')
        .to_ascii_lowercase();
    if lower_exe.ends_with(".com") || lower_exe.ends_with(".exe") {
        return true;
    }
    args.iter().any(|a| {
        let bytes = a.as_bytes();
        (bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
            || a.starts_with("\\\\.\\")
            || a.starts_with("\\\\?\\")
            || a.to_ascii_lowercase().starts_with("/fs:")
            || has_windows_slash_flag(std::slice::from_ref(a), 'q')
            || has_windows_slash_flag(std::slice::from_ref(a), 'y')
    })
}
