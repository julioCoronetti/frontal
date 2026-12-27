#[cfg(unix)]
#[path = "unix.rs"]
mod os;
#[cfg(windows)]
#[path = "windows.rs"]
mod os;
mod reaper;

use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::process::{Child, Command};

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
        if !os::has_tracked_target(self.pgid) {
            let _ = take_registered_pgid(self.pgid);
            return;
        }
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

#[cfg(windows)]
fn ensure_windows_batch_exists(program: &std::ffi::OsStr) -> std::io::Result<()> {
    let path = Path::new(program);
    let has_parent = path
        .parent()
        .is_some_and(|parent| !parent.as_os_str().is_empty());
    if has_parent
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
        && !path.is_file()
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("batch executable not found: {}", path.display()),
        ));
    }
    Ok(())
}

pub fn spawn_std_isolated(
    cmd: &mut std::process::Command,
) -> std::io::Result<(std::process::Child, ProcessGroupGuard)> {
    #[cfg(windows)]
    ensure_windows_batch_exists(cmd.get_program())?;
    os::configure_std_command(cmd);
    let child = cmd.spawn()?;
    os::attach_std_child(&child);
    let guard = ProcessGroupGuard::from_pid(child.id());
    Ok((child, guard))
}

pub(crate) fn spawn_tokio_isolated(
    cmd: &mut Command,
) -> std::io::Result<(Child, ProcessGroupGuard)> {
    #[cfg(windows)]
    ensure_windows_batch_exists(cmd.as_std().get_program())?;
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
) -> std::io::Result<(Child, ProcessGroupGuard)> {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }

    spawn_tokio_isolated(&mut cmd)
}

#[cfg(test)]
#[path = "../process_tests.rs"]
mod tests;
