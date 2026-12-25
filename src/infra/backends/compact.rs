use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

use crate::infra::process::spawn_tokio_isolated;

pub const DEFAULT_COMPACT_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_SUMMARY_CHARS: usize = 200;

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
    let mut cmd = Command::new(bin);
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }

    let (child, mut guard) = spawn_tokio_isolated(&mut cmd)
        .map_err(|err| format!("Failed to spawn compact process: {}", err))?;

    let wait_result = tokio::time::timeout(timeout, async move {
        let res = child.wait_with_output().await;
        guard.disarm();
        res
    })
    .await;

    match wait_result {
        Ok(Ok(output)) if output.status.success() => Ok(summarize_output(
            &output.stdout,
            "Conversation context compacted.",
        )),
        Ok(Ok(output)) => {
            let detail = if output.stderr.iter().any(|b| !b.is_ascii_whitespace()) {
                summarize_output(&output.stderr, "unknown error")
            } else {
                summarize_output(&output.stdout, "unknown error")
            };
            Err(format!("Compaction failed ({}): {}", output.status, detail))
        }
        Ok(Err(err)) => Err(format!("Compaction I/O error: {}", err)),
        Err(_) => Err(format!("Compaction timed out after {}s", timeout.as_secs())),
    }
}
