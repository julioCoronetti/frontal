#[cfg(unix)]
#[path = "unix.rs"]
mod os;
#[cfg(windows)]
#[path = "windows.rs"]
mod os;
mod reaper;

use std::collections::VecDeque;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::process::{Child, ChildStderr, Command};
use tokio::sync::{mpsc, Mutex};
use tokio::time::timeout;
use tokio_util::codec::{FramedRead, LinesCodec};

use futures_util::StreamExt;

use crate::protocol::{EngineEvent, SessionEnvelope, SessionId};
use crate::transport::EngineError;

#[cfg(test)]
use reaper::{
    active_pgids, drain_and_sigkill_active_pgids, existing_reaper_sender, reaper_cell,
    HAS_DRAIN_WAITERS,
};
use reaper::{clear_reaper_sender, reaper_sender, take_registered_pgid, ReaperCmd};
#[cfg(test)]
use std::sync::atomic::Ordering;
#[cfg(test)]
use std::sync::Mutex as StdMutex;

pub use reaper::{
    drain_pgid_reaper, init_pgid_reaper, kill_registered_subprocesses, register_child_pgid,
    unregister_child_pgid,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessSignal {
    Interrupt,
    Terminate,
    Kill,
}

pub struct ProcessGroupGuard {
    pgid: i32,
    armed: bool,
}

impl ProcessGroupGuard {
    pub fn from_pid(pid: u32) -> Self {
        let pgid = pid as i32;
        if pgid > 0 {
            register_child_pgid(pgid);
        }
        Self {
            pgid: pgid.max(0),
            armed: pgid > 0,
        }
    }

    pub fn pgid(&self) -> i32 {
        self.pgid
    }

    pub fn disarm(&mut self) {
        if self.armed {
            self.armed = false;
            unregister_child_pgid(self.pgid);
        }
    }

    pub fn interrupt(&self) {
        if self.armed {
            signal_process_group(self.pgid, ProcessSignal::Interrupt);
        }
    }

    pub fn terminate(&self) {
        if self.armed {
            signal_process_group(self.pgid, ProcessSignal::Terminate);
        }
    }

    pub fn kill_sigkill_and_disarm(&mut self) {
        if self.armed {
            signal_process_group(self.pgid, ProcessSignal::Kill);
        }
        self.disarm();
    }
}

pub fn signal_process_group(pgid: i32, sig: ProcessSignal) {
    os::signal_group(pgid, sig);
}

impl Drop for ProcessGroupGuard {
    fn drop(&mut self) {
        if !self.armed || self.pgid <= 0 {
            return;
        }
        self.armed = false;
        signal_process_group(self.pgid, ProcessSignal::Terminate);
        let deadline = Instant::now() + Duration::from_millis(250);
        if let Some((gen_id, tx)) = reaper_sender() {
            if tx
                .send(ReaperCmd::Schedule {
                    pgid: self.pgid,
                    deadline,
                })
                .is_ok()
            {
                return;
            }
            clear_reaper_sender(gen_id);
        }
        if take_registered_pgid(self.pgid) {
            signal_process_group(self.pgid, ProcessSignal::Kill);
            let _ = os::take_job_for_release(self.pgid);
        }
    }
}

pub fn spawn_std_isolated(
    cmd: &mut std::process::Command,
) -> std::io::Result<(std::process::Child, ProcessGroupGuard)> {
    os::configure_std_command(cmd);
    let child = cmd.spawn()?;
    os::attach_std_child(&child);
    let guard = ProcessGroupGuard::from_pid(child.id());
    Ok((child, guard))
}

pub(crate) fn spawn_tokio_isolated(
    cmd: &mut Command,
) -> std::io::Result<(Child, ProcessGroupGuard)> {
    os::configure_tokio_command(cmd);
    let child = cmd.spawn()?;
    os::attach_tokio_child(&child);
    let guard = ProcessGroupGuard::from_pid(child.id().unwrap_or(0));
    Ok((child, guard))
}

pub(crate) fn spawn_piped_isolated(
    bin: &Path,
    args: &[String],
    cwd: Option<&Path>,
) -> Result<(Child, ProcessGroupGuard), EngineError> {
    #[cfg(windows)]
    if bin
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
        && !bin.is_file()
    {
        return Err(EngineError::ProcessNotFound(bin.display().to_string()));
    }
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }

    spawn_tokio_isolated(&mut cmd).map_err(|e| {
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

#[cfg(test)]
#[path = "../process_tests.rs"]
mod tests;
