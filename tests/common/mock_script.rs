use std::path::{Path, PathBuf};

#[cfg(windows)]
pub fn bash_executable() -> PathBuf {
    for candidate in [
        r"C:\Program Files\Git\bin\bash.exe",
        r"C:\Program Files\Git\usr\bin\bash.exe",
    ] {
        let path = PathBuf::from(candidate);
        if path.is_file() {
            return path;
        }
    }
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join("bash.exe");
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    PathBuf::from("bash")
}

#[cfg(not(windows))]
pub fn bash_executable() -> PathBuf {
    PathBuf::from("bash")
}

#[cfg(windows)]
pub fn python_executable() -> PathBuf {
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let dir_str = dir.to_string_lossy();
            if dir_str.contains("WindowsApps") {
                continue;
            }
            for name in ["python3.exe", "python.exe"] {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return candidate;
                }
            }
        }
    }
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        let base = PathBuf::from(local_app_data)
            .join("Programs")
            .join("Python");
        for ver in [
            "Python314",
            "Python313",
            "Python312",
            "Python311",
            "Python310",
        ] {
            let candidate = base.join(ver).join("python.exe");
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    PathBuf::from("python")
}

#[cfg(not(windows))]
pub fn python_executable() -> PathBuf {
    PathBuf::from("python3")
}

#[cfg(unix)]
fn set_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = std::fs::metadata(path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(path, perms).unwrap();
}

pub fn write_mock_bash(dir: &Path, stem: &str, source: &str) -> PathBuf {
    let normalized = source.replace("\r\n", "\n");
    let script_body = if normalized.starts_with("#!") {
        normalized
    } else {
        format!("#!/usr/bin/env bash\n{}", normalized)
    };
    #[cfg(unix)]
    {
        let path = dir.join(stem);
        std::fs::write(&path, script_body).unwrap();
        set_executable(&path);
        path
    }
    #[cfg(windows)]
    {
        let sh_name = format!("{}.sh", stem);
        let sh_path = dir.join(&sh_name);
        std::fs::write(&sh_path, script_body).unwrap();
        let cmd_path = dir.join(format!("{}.cmd", stem));
        let bash = bash_executable();
        let wrapper = format!(
            "@echo off\r\nset MSYS_NO_PATHCONV=1\r\n\"{}\" \"%~dp0{}\" %*\r\n",
            bash.display(),
            sh_name
        );
        std::fs::write(&cmd_path, wrapper).unwrap();
        cmd_path
    }
}

pub fn write_mock_python(dir: &Path, stem: &str, source: &str) -> PathBuf {
    let normalized = source.replace("\r\n", "\n");
    let script_body = if normalized.starts_with("#!") {
        normalized
    } else {
        format!("#!/usr/bin/env python3\n{}", normalized)
    };
    #[cfg(unix)]
    {
        let path = dir.join(stem);
        std::fs::write(&path, script_body).unwrap();
        set_executable(&path);
        path
    }
    #[cfg(windows)]
    {
        let py_name = format!("{}.py", stem);
        let py_path = dir.join(&py_name);
        std::fs::write(&py_path, script_body).unwrap();
        let cmd_path = dir.join(format!("{}.cmd", stem));
        let py = python_executable();
        let wrapper = format!(
            "@echo off\r\n\"{}\" \"%~dp0{}\" %*\r\n",
            py.display(),
            py_name
        );
        std::fs::write(&cmd_path, wrapper).unwrap();
        cmd_path
    }
}

pub fn write_executable_script(dir: &Path, stem: &str, source: &str) -> PathBuf {
    let first_line = source.lines().next().unwrap_or("");
    if first_line.contains("python") {
        write_mock_python(dir, stem, source)
    } else {
        write_mock_bash(dir, stem, source)
    }
}
