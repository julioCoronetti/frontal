use std::process::Command;
use std::time::Duration;

use frontal::core::media::extract_pasted_image_path;
use frontal::core::protocol::media_uri_to_path;
use frontal::core::security::{evaluate_command, RiskCategory};
use frontal::infra::paths::{
    home_dir, opencode_db_path, resolve_executable, unwrap_windows_cmd_exe_shim,
};
use frontal::infra::usage::cli::run_bounded_command;
use frontal::ui::autocomplete::FileSearchWorker;

use crate::common::mock_script::write_mock_python;
use crate::common::{EnvRestore, TempDirGuard, PGID_TEST_LOCK};

#[test]
fn test_paths_opencode_db_precedence_and_env_isolation() {
    let _lock = PGID_TEST_LOCK.blocking_lock();
    let dir = TempDirGuard::new("paths_precedence");

    let xdg_dir = dir.path().join("xdg");
    let home_root = dir.path().join("home");
    let local_app = dir.path().join("localappdata");
    let profile_root = dir.path().join("profile");

    let xdg_db = xdg_dir.join("opencode").join("opencode.db");
    let local_db = local_app.join("opencode").join("opencode.db");
    std::fs::create_dir_all(xdg_db.parent().unwrap()).unwrap();
    std::fs::create_dir_all(local_db.parent().unwrap()).unwrap();
    std::fs::create_dir_all(&home_root).unwrap();
    std::fs::create_dir_all(&profile_root).unwrap();
    std::fs::write(&xdg_db, b"").unwrap();
    std::fs::write(&local_db, b"").unwrap();

    let _xdg = EnvRestore::set("XDG_DATA_HOME", &xdg_dir);
    let _home = EnvRestore::set("HOME", &home_root);
    let _local = EnvRestore::set("LOCALAPPDATA", &local_app);
    let _profile = EnvRestore::set("USERPROFILE", &profile_root);

    assert_eq!(opencode_db_path(), Some(xdg_db));

    let _xdg_removed = EnvRestore::remove("XDG_DATA_HOME");
    #[cfg(windows)]
    assert_eq!(opencode_db_path(), Some(local_db));

    let _home_removed = EnvRestore::remove("HOME");
    #[cfg(windows)]
    assert_eq!(home_dir(), Some(profile_root));
    #[cfg(not(windows))]
    assert_eq!(home_dir(), None);
}

#[test]
fn test_paths_cmd_shim_unwrap_strict_grammar() {
    let dir = TempDirGuard::new("cmd_shim_unwrap");
    let bin_dir = dir
        .path()
        .join("node_modules")
        .join("@opencode")
        .join("cli")
        .join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let real_exe = bin_dir.join("opencode.exe");
    std::fs::write(&real_exe, b"MZ").unwrap();

    let valid_cmd = dir.path().join("opencode.cmd");
    std::fs::write(
        &valid_cmd,
        "@ECHO off\r\nGOTO start\r\n:find_dp0\r\nSET dp0=%~dp0\r\nEXIT /b\r\n:start\r\nSETLOCAL\r\nCALL :find_dp0\r\n\"%dp0%\\node_modules\\@opencode\\cli\\bin\\opencode.exe\"   %*\r\n",
    )
    .unwrap();
    assert_eq!(unwrap_windows_cmd_exe_shim(&valid_cmd), real_exe);

    let node_wrapper = dir.path().join("node_shim.cmd");
    std::fs::write(
        &node_wrapper,
        "@echo off\r\n\"%dp0%\\node.exe\" cli.js %*\r\n",
    )
    .unwrap();
    assert_eq!(unwrap_windows_cmd_exe_shim(&node_wrapper), node_wrapper);

    let meta_wrapper = dir.path().join("meta_shim.cmd");
    std::fs::write(
        &meta_wrapper,
        "@echo off\r\n\"%dp0%\\node_modules\\@opencode\\cli\\bin\\opencode.exe\" %* & echo hi\r\n",
    )
    .unwrap();
    assert_eq!(unwrap_windows_cmd_exe_shim(&meta_wrapper), meta_wrapper);

    let escape_wrapper = dir.path().join("escape_shim.cmd");
    std::fs::write(
        &escape_wrapper,
        "@echo off\r\n\"%dp0%\\..\\evil.exe\" %*\r\n",
    )
    .unwrap();
    assert_eq!(unwrap_windows_cmd_exe_shim(&escape_wrapper), escape_wrapper);

    let missing_wrapper = dir.path().join("missing_shim.cmd");
    std::fs::write(
        &missing_wrapper,
        "@echo off\r\n\"%dp0%\\missing.exe\" %*\r\n",
    )
    .unwrap();
    assert_eq!(
        unwrap_windows_cmd_exe_shim(&missing_wrapper),
        missing_wrapper
    );

    #[cfg(windows)]
    {
        let _lock = PGID_TEST_LOCK.blocking_lock();
        let dir_posix = dir.path().join("path_first");
        std::fs::create_dir_all(&dir_posix).unwrap();
        std::fs::write(dir_posix.join("opencode"), b"#!/bin/sh\n").unwrap();
        let joined_path = std::env::join_paths([dir_posix.as_path(), dir.path()]).unwrap();
        let _path = EnvRestore::set("PATH", joined_path);
        assert_eq!(resolve_executable("opencode", &[]), real_exe);
    }
    #[cfg(not(windows))]
    {
        let _ = resolve_executable("opencode", std::slice::from_ref(&real_exe));
    }
}

#[test]
fn test_windows_file_uris_unc_and_literal_media_paths() {
    assert_eq!(
        media_uri_to_path("file:///C:/Users/a%20b/shot.png"),
        "C:/Users/a b/shot.png"
    );
    assert_eq!(
        media_uri_to_path("FILE:///C:/Users/shot.png"),
        "C:/Users/shot.png"
    );
    assert_eq!(
        media_uri_to_path("file://localhost/C:/Users/shot.png"),
        "C:/Users/shot.png"
    );
    assert_eq!(
        media_uri_to_path("file://server/share/img%201.png"),
        "\\\\server\\share\\img 1.png"
    );

    let dir = TempDirGuard::new("literal_media_paths");
    let nested = dir.path().join("folder name");
    std::fs::create_dir_all(&nested).unwrap();
    let img = nested.join("shot.png");
    std::fs::write(&img, b"\x89PNG\r\n\x1a\n").unwrap();

    let raw_literal = img.to_string_lossy().to_string();
    let (parsed, mime) = extract_pasted_image_path(&raw_literal).unwrap();
    assert_eq!(parsed, img);
    assert_eq!(mime, "image/png");

    let upper_uri = format!(
        "FILE:///{}",
        img.to_string_lossy()
            .replace('\\', "/")
            .trim_start_matches('/')
    );
    let (uri_parsed, uri_mime) = extract_pasted_image_path(&upper_uri).unwrap();
    assert_eq!(uri_mime, "image/png");
    assert!(uri_parsed.is_file());
}

#[test]
fn test_fs_search_normalizes_nested_subdirectories() {
    let worker = FileSearchWorker::new();
    let dir = TempDirGuard::new("fs_search_nested");
    let nested = dir.path().join("alpha").join("beta");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::write(nested.join("gamma_target.rs"), b"fn main() {}").unwrap();

    worker.start_background_scan(dir.path().to_path_buf(), 100);
    let mut found = false;
    for _ in 0..50 {
        std::thread::sleep(Duration::from_millis(20));
        let files = worker.cached_files();
        if files.iter().any(|f| f == "alpha/beta/gamma_target.rs") {
            found = true;
            break;
        }
    }
    assert!(found);
    assert!(!worker.cached_files().iter().any(|f| f.contains('\\')));
}

#[test]
fn test_security_guardian_windows_and_powershell_rules() {
    let dangerous = [
        ("git.exe reset --hard HEAD~1", RiskCategory::DestructiveVcs),
        (
            r#""C:\Program Files\Git\cmd\GIT.EXE" push --force origin main"#,
            RiskCategory::DestructiveVcs,
        ),
        (r"rm.exe -rf C:\tmp\build", RiskCategory::RecursiveDeletion),
        (
            r#"cmd /c "rd /s /q C:\tmp\old""#,
            RiskCategory::RecursiveDeletion,
        ),
        (
            r"cmd.exe /d /c del /s/q C:\tmp\logs",
            RiskCategory::RecursiveDeletion,
        ),
        (
            r#"powershell -NoProfile -Command "Remove-Item -Recurse C:\tmp\x""#,
            RiskCategory::RecursiveDeletion,
        ),
        (
            r#"pwsh -c "ri -rec ./target""#,
            RiskCategory::RecursiveDeletion,
        ),
        ("powershell -enc SQBFAFgA", RiskCategory::RecursiveDeletion),
        ("diskpart", RiskCategory::DiskManipulation),
        ("format D: /fs:ntfs /q", RiskCategory::DiskManipulation),
        ("Clear-Disk -Number 1", RiskCategory::DiskManipulation),
        (
            r"echo ok & rd /s /q C:\temp\foo",
            RiskCategory::RecursiveDeletion,
        ),
    ];
    for (cmd, expected) in dangerous {
        let assessed = evaluate_command(cmd);
        assert_eq!(
            assessed.as_ref().map(|d| d.category),
            Some(expected),
            "command should be flagged: {}",
            cmd
        );
    }

    let benign = [
        "git format-patch -1",
        "git.exe status",
        "cmd /c echo hello",
        r#"powershell -NoProfile -Command "Get-ChildItem""#,
        "cargo fmt --check",
    ];
    for cmd in benign {
        assert!(
            evaluate_command(cmd).is_none(),
            "benign command should not be flagged: {}",
            cmd
        );
    }
}

#[test]
fn test_run_bounded_command_drains_large_output_without_deadlock() {
    let _lock = PGID_TEST_LOCK.blocking_lock();
    let dir = TempDirGuard::new("pipe_drain_large");
    let script = write_mock_python(
        dir.path(),
        "emit_large",
        "import sys\nsys.stdout.write('A' * 32768)\nsys.stdout.flush()\nsys.stderr.write('B' * 16384)\nsys.stderr.flush()\n",
    );
    let cmd = Command::new(&script);
    let output = run_bounded_command(cmd, None, Duration::from_secs(5)).unwrap();
    assert!(output.status.success());
    assert!(output.stdout.len() >= 32768);
    assert!(output.stderr.len() >= 16384);
}

#[test]
fn test_windows_and_wsl_clipboard_powershell_scripts_force_utf8_output() {
    use frontal::infra::clipboard::{WINDOWS_FILE_DROP_PS_SCRIPT, WSL_POWERSHELL_MEDIA_SCRIPT};
    let utf8_decl = "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8;";
    assert!(WINDOWS_FILE_DROP_PS_SCRIPT.starts_with(utf8_decl));
    assert!(WSL_POWERSHELL_MEDIA_SCRIPT.starts_with(utf8_decl));
}

#[test]
fn test_resolve_windows_command_unwraps_npm_and_scoop_shims() {
    use frontal::infra::paths::{resolve_env_binary, resolve_windows_command};

    let _lock = PGID_TEST_LOCK.blocking_lock();
    let dir = TempDirGuard::new("npm_scoop_shims");

    let node_exe = dir.path().join("node.exe");
    let script = dir
        .path()
        .join("node_modules")
        .join("opencode-ai")
        .join("bin")
        .join("opencode");
    std::fs::create_dir_all(script.parent().unwrap()).unwrap();
    std::fs::write(&node_exe, b"MZ").unwrap();
    std::fs::write(&script, b"console.log('ok');\n").unwrap();

    let npm_cmd = dir.path().join("opencode.cmd");
    let npm_body = concat!(
        "@ECHO off\r\n",
        "GOTO start\r\n",
        ":find_dp0\r\n",
        "SET dp0=%~dp0\r\n",
        "EXIT /b\r\n",
        ":start\r\n",
        "SETLOCAL\r\n",
        "CALL :find_dp0\r\n",
        "IF EXIST \"%dp0%\\node.exe\" (\r\n",
        "  SET \"_prog=%dp0%\\node.exe\"\r\n",
        ") ELSE (\r\n",
        "  SET \"_prog=node\"\r\n",
        ")\r\n",
        "endLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\opencode-ai\\bin\\opencode\" %*\r\n",
    );
    std::fs::write(&npm_cmd, npm_body).unwrap();
    let resolved = resolve_windows_command(&npm_cmd);
    assert_eq!(resolved.program, node_exe);
    assert_eq!(resolved.prefix_args, vec![script.clone().into_os_string()]);

    let scoop_exe = dir.path().join("bin").join("agy.exe");
    std::fs::create_dir_all(scoop_exe.parent().unwrap()).unwrap();
    std::fs::write(&scoop_exe, b"MZ").unwrap();
    let scoop_cmd = dir.path().join("agy.cmd");
    std::fs::write(&scoop_cmd, "@\"%~dp0\\bin\\agy.exe\" %*\r\n").unwrap();
    let scoop_resolved = resolve_windows_command(&scoop_cmd);
    assert_eq!(scoop_resolved.program, scoop_exe);
    assert!(scoop_resolved.prefix_args.is_empty());

    let posix_shim = dir.path().join("opencode");
    std::fs::write(&posix_shim, "#!/bin/sh\nexec node \"$@\"\n").unwrap();
    let _env = EnvRestore::set("FRONTAL_TEST_SHIM_BIN", &posix_shim);
    let env_resolved = resolve_env_binary("FRONTAL_TEST_SHIM_BIN").unwrap();
    #[cfg(windows)]
    assert_eq!(env_resolved, npm_cmd);
    #[cfg(not(windows))]
    assert_eq!(env_resolved, posix_shim);

    let cli = frontal::cli::CliArgs {
        agy_bin: Some(scoop_cmd.clone()),
        opencode_bin: Some(npm_cmd.clone()),
        ..Default::default()
    };
    let mut cfg = frontal::transport::EngineConfig::new_isolated();
    cli.apply_to_config(&mut cfg);
    #[cfg(windows)]
    assert_eq!(cfg.agy_bin, scoop_exe);
    #[cfg(not(windows))]
    assert_eq!(cfg.agy_bin, scoop_cmd);
}
