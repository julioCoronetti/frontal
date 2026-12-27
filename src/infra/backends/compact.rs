use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::infra::paths::resolve_windows_command;
use crate::infra::process::spawn_tokio_isolated;

pub const DEFAULT_COMPACT_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_SUMMARY_CHARS: usize = 200;
const COMPACT_TIMEOUT_GRACE: Duration = Duration::from_millis(50);
const COMPACT_REAP_GRACE: Duration = Duration::from_millis(200);

pub fn build_agy_compact_args(conversation_id: &str) -> Vec<String> {
    vec![
        String::from("--conversation"),
        conversation_id.to_string(),
        String::from("--print"),
        String::from("/compact"),
    ]
}

fn summarize_output(raw: &[u8], fallback: &str) -> String {
    let text = String::from_utf8_lossy(raw);
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or(fallback);
    if line.chars().count() <= MAX_SUMMARY_CHARS {
        line.to_string()
    } else {
        let truncated: String = line.chars().take(MAX_SUMMARY_CHARS).collect();
        format!("{}...", truncated)
    }
}

pub async fn run_agy_compact(
    bin: &Path,
    cwd: Option<&Path>,
    conversation_id: &str,
    timeout: Duration,
) -> Result<String, String> {
    let trimmed = conversation_id.trim();
    if trimmed.is_empty() {
        return Err(String::from("No active conversation to compact."));
    }

    let args = build_agy_compact_args(trimmed);
    let resolved = resolve_windows_command(bin);
    let mut cmd = Command::new(&resolved.program);
    cmd.args(&resolved.prefix_args)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }

    let (mut child, mut guard) = spawn_tokio_isolated(&mut cmd)
        .map_err(|err| format!("Failed to spawn compact process: {}", err))?;

    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    let stdout_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(mut stream) = stdout.take() {
            let _ = stream.read_to_end(&mut buf).await;
        }
        buf
    });
    let stderr_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(mut stream) = stderr.take() {
            let _ = stream.read_to_end(&mut buf).await;
        }
        buf
    });

    match tokio::time::timeout(timeout, child.wait()).await {
        Ok(Ok(status)) => {
            guard.terminate();
            guard.disarm();
            let stdout_bytes = stdout_task.await.unwrap_or_default();
            let stderr_bytes = stderr_task.await.unwrap_or_default();
            if status.success() {
                Ok(summarize_output(
                    &stdout_bytes,
                    "Conversation context compacted.",
                ))
            } else {
                let detail = if stderr_bytes.iter().any(|b| !b.is_ascii_whitespace()) {
                    summarize_output(&stderr_bytes, "unknown error")
                } else {
                    summarize_output(&stdout_bytes, "unknown error")
                };
                Err(format!("Compaction failed ({}): {}", status, detail))
            }
        }
        Ok(Err(err)) => {
            guard.kill_sigkill_and_disarm();
            let _ = tokio::time::timeout(COMPACT_REAP_GRACE, child.wait()).await;
            stdout_task.abort();
            stderr_task.abort();
            Err(format!("Compaction I/O error: {}", err))
        }
        Err(_) => {
            guard.terminate();
            if tokio::time::timeout(COMPACT_TIMEOUT_GRACE, child.wait())
                .await
                .is_err()
            {
                guard.kill_sigkill_and_disarm();
                let _ = tokio::time::timeout(COMPACT_REAP_GRACE, child.wait()).await;
            } else {
                guard.disarm();
            }
            stdout_task.abort();
            stderr_task.abort();
            Err(format!("Compaction timed out after {}s", timeout.as_secs()))
        }
    }
}
