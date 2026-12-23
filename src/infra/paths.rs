use std::env;
use std::path::PathBuf;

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
    {
        if let Some(profile) = non_empty_env_path("USERPROFILE") {
            return Some(profile);
        }
    }
    None
}

pub fn frontal_dir() -> Option<PathBuf> {
    home_dir().map(|home| home.join(".frontal"))
}

pub fn agy_data_dir() -> Option<PathBuf> {
    home_dir().map(|home| home.join(".gemini").join("antigravity-cli"))
}

pub fn opencode_db_path() -> Option<PathBuf> {
    if let Some(data_home) = non_empty_env_path("XDG_DATA_HOME") {
        let candidate = data_home.join("opencode").join("opencode.db");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(home) = non_empty_env_path("HOME") {
        return Some(
            home.join(".local")
                .join("share")
                .join("opencode")
                .join("opencode.db"),
        );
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
            return Some(
                profile
                    .join(".local")
                    .join("share")
                    .join("opencode")
                    .join("opencode.db"),
            );
        }
    }
    None
}

pub fn default_agy_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    #[cfg(windows)]
    {
        if let Some(local_app_data) = non_empty_env_path("LOCALAPPDATA") {
            out.push(local_app_data.join("agy").join("bin").join("agy.exe"));
        }
        if let Some(home) = home_dir() {
            out.push(home.join(".local").join("bin").join("agy.exe"));
        }
    }
    if let Some(home) = home_dir() {
        out.push(home.join(".local").join("bin").join("agy"));
    }
    out
}

pub fn resolve_executable(default_name: &str, extra_candidates: &[PathBuf]) -> PathBuf {
    for candidate in extra_candidates {
        if candidate.is_file() {
            return candidate.clone();
        }
    }
    #[cfg(windows)]
    {
        if let Some(path_var) = env::var_os("PATH") {
            let exts = [".exe", ".cmd", ".bat", ""];
            for dir in env::split_paths(&path_var) {
                for ext in exts {
                    let candidate = dir.join(format!("{}{}", default_name, ext));
                    if candidate.is_file() {
                        return candidate;
                    }
                }
            }
        }
    }
    PathBuf::from(default_name)
}
