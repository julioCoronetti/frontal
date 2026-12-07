use std::process::{Command, Stdio};
use std::time::Duration;

use crate::core::usage::{parse_quota_summary_groups, UsagePlanInfo, UsageSummary};
use crate::transport::EngineConfig;

pub fn run_bounded_command(
    mut cmd: Command,
    stdin_data: Option<Vec<u8>>,
    timeout: Duration,
) -> Result<std::process::Output, String> {
    cmd.stdin(if stdin_data.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

    let (mut child, guard) =
        crate::engine::spawn_std_isolated(&mut cmd).map_err(|e| e.to_string())?;
    let guard = std::sync::Arc::new(std::sync::Mutex::new(Some(guard)));
    let thread_guard = std::sync::Arc::clone(&guard);
    #[cfg(not(unix))]
    let timed_out = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    #[cfg(not(unix))]
    let thread_timed_out = std::sync::Arc::clone(&timed_out);

    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        if let (Some(bytes), Some(mut stdin)) = (stdin_data, child.stdin.take()) {
            use std::io::Write;
            if let Err(err) = stdin.write_all(&bytes) {
                if let Some(mut guard) = thread_guard
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take()
                {
                    guard.kill_sigkill_and_disarm();
                }
                #[cfg(not(unix))]
                let _ = child.kill();
                let _ = child.wait();
                let _ = tx.send(Err(err));
                return;
            }
        }
        #[cfg(not(unix))]
        let out = {
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break child.wait_with_output(),
                    Ok(None) => {
                        if thread_timed_out.load(std::sync::atomic::Ordering::Acquire) {
                            let _ = child.kill();
                            break child.wait_with_output();
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(e) => break Err(e),
                }
            }
        };
        #[cfg(unix)]
        let out = child.wait_with_output();
        if let Some(mut guard) = thread_guard
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            guard.disarm();
        }
        let _ = tx.send(out);
    });

    match rx.recv_timeout(timeout) {
        Ok(res) => res.map_err(|e| e.to_string()),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            if let Ok(res) = rx.try_recv() {
                return res.map_err(|e| e.to_string());
            }
            #[cfg(not(unix))]
            timed_out.store(true, std::sync::atomic::Ordering::Release);
            if let Some(ref g) = *guard.lock().unwrap_or_else(|e| e.into_inner()) {
                g.signal(libc::SIGTERM);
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
        return Err("agy /usage returned no quota groups".to_string());
    }
    let plan = UsagePlanInfo {
        tier_name: "Google AI Pro".to_string(),
        account_email: email,
        upgrade_url: None,
        manage_url: None,
    };
    Ok(UsageSummary { plan, groups })
}

pub fn fetch_agy_cli_quota() -> Result<UsageSummary, String> {
    let agy_bin = EngineConfig::resolve_agy_binary();
    let mut cmd = Command::new(&agy_bin);
    cmd.args(["-p", "/usage", "--output-format", "json"]);
    let output = run_bounded_command(cmd, None, Duration::from_secs(12)).map_err(|err| {
        if err == "command timed out" {
            "timeout executing agy /usage".to_string()
        } else {
            err
        }
    })?;

    if !output.status.success() {
        return Err("agy /usage returned failure status".to_string());
    }

    let val: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
    parse_agy_cli_usage_summary(&val, None)
}
