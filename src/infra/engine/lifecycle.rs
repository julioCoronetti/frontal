use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use tokio::process::{Child, ChildStderr};
use tokio::sync::{mpsc, Mutex};
use tokio::time::timeout;
use tokio_util::codec::{FramedRead, LinesCodec};

use crate::infra::process::{
    signal_process_group, spawn_piped_isolated as spawn_piped_raw, unregister_child_pgid,
    ProcessGroupGuard, ProcessSignal,
};
use crate::protocol::{EngineEvent, SessionEnvelope, SessionId};
use crate::transport::EngineError;

pub(crate) fn spawn_piped_isolated(
    bin: &Path,
    args: &[String],
    cwd: Option<&Path>,
) -> Result<(Child, ProcessGroupGuard), EngineError> {
    let resolved = crate::infra::paths::resolve_windows_command(bin);
    let mut full_args: Vec<String> = resolved
        .prefix_args
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    full_args.extend(args.iter().cloned());
    spawn_piped_raw(&resolved.program, &full_args, cwd).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            EngineError::ProcessNotFound(bin.display().to_string())
        } else {
            EngineError::Io(e.to_string())
        }
    })
}

pub(crate) fn spawn_stderr_tail_task(
    stderr: ChildStderr,
    session_id: SessionId,
    sender: mpsc::Sender<SessionEnvelope>,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
) {
    tokio::spawn(async move {
        let codec = LinesCodec::new_with_max_length(64 * 1024);
        let mut reader = FramedRead::new(stderr, codec);

        while let Some(line_res) = reader.next().await {
            match line_res {
                Ok(line) => {
                    {
                        let mut tail = stderr_tail.lock().await;
                        if tail.len() >= 256 {
                            tail.pop_front();
                        }
                        tail.push_back(line.clone());
                    }
                    let envelope = SessionEnvelope {
                        session_id: session_id.clone(),
                        event: EngineEvent::Stderr(line),
                    };
                    if sender.send(envelope).await.is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
}

pub(crate) async fn shutdown_isolated_child(
    child: &mut Child,
    guard: Option<&mut ProcessGroupGuard>,
    grace: Duration,
    stderr_tail: &Arc<Mutex<VecDeque<String>>>,
    session_id: &SessionId,
    sender: &mpsc::Sender<SessionEnvelope>,
) -> Result<Option<i32>, EngineError> {
    let child_pid = child.id();

    let wait_result = timeout(grace, child.wait()).await;
    let exit_status = match wait_result {
        Ok(Ok(status)) => {
            if let Some(pid) = child_pid {
                signal_process_group(pid as i32, ProcessSignal::Terminate);
            }
            status.code()
        }
        _ => {
            if let Some(pid) = child_pid {
                signal_process_group(pid as i32, ProcessSignal::Terminate);
            }
            match timeout(Duration::from_millis(1000), child.wait()).await {
                Ok(Ok(status)) => status.code(),
                _ => {
                    if let Some(pid) = child_pid {
                        signal_process_group(pid as i32, ProcessSignal::Kill);
                    }
                    child.wait().await.ok().and_then(|s| s.code())
                }
            }
        }
    };

    if let Some(g) = guard {
        g.disarm();
    } else if let Some(pid) = child_pid {
        unregister_child_pgid(pid as i32);
    }

    let tail = {
        let guard = stderr_tail.lock().await;
        guard.iter().cloned().collect()
    };

    let _ = sender
        .send(SessionEnvelope {
            session_id: session_id.clone(),
            event: EngineEvent::ProcessExited {
                code: exit_status,
                stderr_tail: tail,
            },
        })
        .await;

    Ok(exit_status)
}
