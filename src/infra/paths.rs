use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_CMD_SHIM_BYTES: usize = 8 * 1024;

fn non_empty_env_path(key: &str) -> Option<PathBuf> {
    env::var_os(key)
        .filter(|val| !val.is_empty())
        .map(PathBuf::from)
}

pub fn home_dir() -> Option<PathBuf> {
    if let Some(home) = non_empty_env_path("HOME") {
        return Some(home);
    }
    #[cfg(windows)]
    if let Some(profile) = non_empty_env_path("USERPROFILE") {
        return Some(profile);
    }
    None
}

pub fn frontal_dir() -> Option<PathBuf> {
    Some(home_dir()?.join(".frontal"))
}

pub fn agy_data_dir() -> Option<PathBuf> {
    Some(home_dir()?.join(".gemini").join("antigravity-cli"))
}

pub fn opencode_db_path() -> Option<PathBuf> {
    if let Some(data_home) = non_empty_env_path("XDG_DATA_HOME") {
        let candidate = data_home.join("opencode").join("opencode.db");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(home) = non_empty_env_path("HOME") {
        let candidate = home
            .join(".local")
            .join("share")
            .join("opencode")
            .join("opencode.db");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    #[cfg(windows)]
    {
        for key in ["LOCALAPPDATA", "APPDATA"] {
            if let Some(base) = non_empty_env_path(key) {
                let candidate = base.join("opencode").join("opencode.db");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        if let Some(profile) = non_empty_env_path("USERPROFILE") {
            let candidate = profile
                .join(".local")
                .join("share")
                .join("opencode")
                .join("opencode.db");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    if let Some(home) = home_dir() {
        return Some(
            home.join(".local")
                .join("share")
                .join("opencode")
                .join("opencode.db"),
        );
    }
    None
}

pub fn default_agy_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    #[cfg(windows)]
    {
        if let Some(local_app_data) = non_empty_env_path("LOCALAPPDATA") {
            let bin_dir = local_app_data.join("agy").join("bin");
            out.push(bin_dir.join("agy.exe"));
            out.push(bin_dir.join("agy.cmd"));
        }
        if let Some(home) = home_dir() {
            let bin_dir = home.join(".local").join("bin");
            out.push(bin_dir.join("agy.exe"));
            out.push(bin_dir.join("agy.cmd"));
        }
    }
    #[cfg(not(windows))]
    if let Some(home) = home_dir() {
        out.push(home.join(".local").join("bin").join("agy"));
    }
    out
}

fn is_shim_boilerplate(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.is_empty()
        || lower == "@echo off"
        || lower == "echo off"
        || lower == "setlocal"
        || lower == "endlocal"
        || lower == "exit /b"
        || lower.starts_with(':')
        || lower.starts_with("goto ")
        || lower.starts_with("call :")
        || lower.starts_with("set dp0=")
        || lower.starts_with("rem ")
}

fn parse_cmd_exe_shim_target(cmd_dir: &Path, content: &str) -> Option<PathBuf> {
    let mut exec_lines = content
        .lines()
        .map(str::trim)
        .filter(|line| !is_shim_boilerplate(line));
    let line = exec_lines.next()?;
    if exec_lines.next().is_some() {
        return None;
    }
    if line
        .chars()
        .any(|c| matches!(c, '&' | '|' | '<' | '>' | '^' | ';'))
    {
        return None;
    }
    let (raw_target, rest) = if let Some(after_quote) = line.strip_prefix('"') {
        let end = after_quote.find('"')?;
        (&after_quote[..end], after_quote[end + 1..].trim())
    } else {
        let mut parts = line.splitn(2, char::is_whitespace);
        (parts.next()?, parts.next().unwrap_or("").trim())
    };
    if rest != "%*" {
        return None;
    }
    let lower_target = raw_target.to_ascii_lowercase();
    let rel_raw = if lower_target.starts_with("%dp0%") {
        &raw_target[5..]
    } else if lower_target.starts_with("%~dp0") {
        &raw_target[5..]
    } else {
        return None;
    };
    let rel_trimmed = rel_raw.trim_start_matches(['\\', '/']);
    if rel_trimmed.is_empty() || rel_trimmed.contains('%') {
        return None;
    }
    let mut resolved = cmd_dir.to_path_buf();
    for segment in rel_trimmed.split(['\\', '/']) {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return None;
        }
        resolved.push(segment);
    }
    if !resolved
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    {
        return None;
    }
    if resolved.is_file() {
        Some(resolved)
    } else {
        None
    }
}

pub fn unwrap_windows_cmd_exe_shim(path: &Path) -> PathBuf {
    let is_batch = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
    if !is_batch || !path.is_file() {
        return path.to_path_buf();
    }
    let Ok(meta) = fs::metadata(path) else {
        return path.to_path_buf();
    };
    if meta.len() as usize > MAX_CMD_SHIM_BYTES {
        return path.to_path_buf();
    }
    let Ok(content) = fs::read_to_string(path) else {
        return path.to_path_buf();
    };
    let Some(parent) = path.parent() else {
        return path.to_path_buf();
    };
    parse_cmd_exe_shim_target(parent, &content).unwrap_or_else(|| path.to_path_buf())
}

pub fn resolve_env_binary(var: &str) -> Option<PathBuf> {
    let raw = env::var_os(var).filter(|val| !val.is_empty())?;
    let candidate = PathBuf::from(&raw);
    if candidate.is_file() {
        #[cfg(windows)]
        return Some(unwrap_windows_cmd_exe_shim(&candidate));
        #[cfg(not(windows))]
        return Some(candidate);
    }
    #[cfg(windows)]
    {
        if candidate.extension().is_none() {
            let base = candidate.as_os_str().to_string_lossy();
            for ext in [".exe", ".cmd", ".bat", ".com"] {
                let with_ext = PathBuf::from(format!("{}{}", base, ext));
                if with_ext.is_file() {
                    return Some(unwrap_windows_cmd_exe_shim(&with_ext));
                }
            }
        }
    }
    None
}

pub fn resolve_executable(default_name: &str, extra_candidates: &[PathBuf]) -> PathBuf {
    for candidate in extra_candidates {
        if candidate.is_file() {
            #[cfg(windows)]
            return unwrap_windows_cmd_exe_shim(candidate);
            #[cfg(not(windows))]
            return candidate.clone();
        }
    }
    #[cfg(windows)]
    {
        if let Some(path_var) = env::var_os("PATH") {
            let exts = [".exe", ".cmd", ".bat", ".com"];
            for dir in env::split_paths(&path_var) {
                for ext in exts {
                    let candidate = dir.join(format!("{}{}", default_name, ext));
                    if candidate.is_file() {
                        return unwrap_windows_cmd_exe_shim(&candidate);
                    }
                }
            }
        }
    }
    PathBuf::from(default_name)
}
