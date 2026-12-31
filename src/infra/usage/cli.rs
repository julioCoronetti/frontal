use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use crate::core::usage::{parse_quota_summary_groups, UsagePlanInfo, UsageSummary};
use crate::transport::EngineConfig;

pub fn run_bounded_command(
    mut cmd: Command,
    stdin_data: Option<Vec<u8>>,
    timeout: Duration,
) -> Result<Output, String> {
    cmd.stdin(if stdin_data.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

    let (mut child, guard) =
        crate::infra::process::spawn_std_isolated(&mut cmd).map_err(|e| e.to_string())?;
    let guard = std::sync::Arc::new(std::sync::Mutex::new(Some(guard)));
    let thread_guard = std::sync::Arc::clone(&guard);

    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();
        let stdout_handle = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut pipe) = stdout_pipe {
                let _ = pipe.read_to_end(&mut buf);
            }
            buf
        });
        let stderr_handle = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut pipe) = stderr_pipe {
                let _ = pipe.read_to_end(&mut buf);
            }
            buf
        });

        if let (Some(bytes), Some(mut stdin)) = (stdin_data, child.stdin.take()) {
            if let Err(err) = stdin.write_all(&bytes) {
                drop(stdin);
                if let Some(mut guard) = thread_guard
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take()
                {
                    guard.kill_sigkill_and_disarm();
                }
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                let _ = tx.send(Err(err));
                return;
            }
        }

        let wait_res = child.wait();
        let stdout = stdout_handle.join().unwrap_or_default();
        let stderr = stderr_handle.join().unwrap_or_default();
        if let Some(mut guard) = thread_guard
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            guard.disarm();
        }
        let out = wait_res.map(|status| Output {
            status,
            stdout,
            stderr,
        });
        let _ = tx.send(out);
    });

    match rx.recv_timeout(timeout) {
        Ok(res) => res.map_err(|e| e.to_string()),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            if let Ok(res) = rx.try_recv() {
                return res.map_err(|e| e.to_string());
            }
            if let Some(ref g) = *guard.lock().unwrap_or_else(|e| e.into_inner()) {
                g.terminate();
            }
            if rx.recv_timeout(Duration::from_millis(50)).is_err() {
                if let Some(mut g) = guard.lock().unwrap_or_else(|e| e.into_inner()).take() {
                    g.kill_sigkill_and_disarm();
                }
                let _ = rx.recv_timeout(Duration::from_millis(100));
            }
            Err("command timed out".to_string())
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            if let Some(mut g) = guard.lock().unwrap_or_else(|e| e.into_inner()).take() {
                g.disarm();
            }
            Err("command wait thread disconnected".to_string())
        }
    }
}

pub fn parse_agy_cli_usage_summary(
    val: &serde_json::Value,
    email: Option<String>,
) -> Result<UsageSummary, String> {
    let groups = parse_quota_summary_groups(val);
    if groups.is_empty() {
        return Err("agy usage returned no quota groups".to_string());
    }
    let plan = UsagePlanInfo {
        tier_name: "Google AI Pro".to_string(),
        account_email: email,
        upgrade_url: None,
        manage_url: None,
    };
    Ok(UsageSummary { plan, groups })
}

pub fn fetch_agy_cli_quota(agy_bin: Option<&Path>) -> Result<UsageSummary, String> {
    let bin = agy_bin
        .map(Path::to_path_buf)
        .unwrap_or_else(EngineConfig::resolve_agy_binary);
    let resolved = crate::infra::paths::resolve_windows_command(&bin);
    let mut cmd = Command::new(&resolved.program);
    cmd.args(&resolved.prefix_args);
    cmd.args(["usage", "--json"]);
    let output = run_bounded_command(cmd, None, Duration::from_secs(12)).map_err(|err| {
        if err == "command timed out" {
            "timeout executing agy usage".to_string()
        } else {
            err
        }
    })?;

    if !output.status.success() {
        return Err("agy usage returned failure status".to_string());
    }

    let val: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
    parse_agy_cli_usage_summary(&val, None)
}
