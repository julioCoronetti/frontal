use std::os::unix::process::CommandExt;

use super::ProcessSignal;

pub(super) fn configure_std_command(cmd: &mut std::process::Command) {
    let parent_pid = unsafe { libc::getpid() };
    cmd.process_group(0);
    unsafe {
        cmd.pre_exec(move || {
            #[cfg(any(target_os = "linux", target_os = "android"))]
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            if libc::getppid() != parent_pid {
                libc::_exit(1);
            }
            Ok(())
        });
    }
}

pub(super) fn configure_tokio_command(cmd: &mut tokio::process::Command) {
    let parent_pid = unsafe { libc::getpid() };
    cmd.process_group(0);
    unsafe {
        cmd.pre_exec(move || {
            #[cfg(any(target_os = "linux", target_os = "android"))]
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            if libc::getppid() != parent_pid {
                libc::_exit(1);
            }
            Ok(())
        });
    }
}

pub(super) fn attach_std_child(_child: &std::process::Child) {}

pub(super) fn attach_tokio_child(_child: &tokio::process::Child) {}

pub(super) fn has_tracked_target(pgid: i32) -> bool {
    pgid > 0
}

pub(super) fn signal_group(pgid: i32, sig: ProcessSignal) {
    if pgid > 0 {
        let raw = match sig {
            ProcessSignal::Interrupt => libc::SIGINT,
            ProcessSignal::Terminate => libc::SIGTERM,
            ProcessSignal::Kill => libc::SIGKILL,
        };
        unsafe {
            libc::killpg(pgid, raw);
        }
    }
}

pub(super) fn take_job_for_release(_pgid: i32) -> Option<()> {
    None
}
