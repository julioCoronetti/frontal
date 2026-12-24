use std::process::Command;

#[cfg(unix)]
use crate::common::TempDirGuard;
#[cfg(unix)]
use std::fs;
#[cfg(unix)]
use std::io;
#[cfg(unix)]
use std::os::unix::io::FromRawFd;
#[cfg(unix)]
use std::os::unix::process::CommandExt;
#[cfg(unix)]
use std::process::Stdio;
#[cfg(unix)]
use std::time::{Duration, Instant};

#[cfg(unix)]
struct FdGuard(libc::c_int);

#[cfg(unix)]
impl Drop for FdGuard {
    fn drop(&mut self) {
        if self.0 >= 0 {
            unsafe {
                libc::close(self.0);
            }
        }
    }
}

#[cfg(unix)]
struct ChildPgidGuard(std::process::Child);

#[cfg(unix)]
impl Drop for ChildPgidGuard {
    fn drop(&mut self) {
        let pid = self.0.id() as libc::pid_t;
        if self.0.try_wait().ok().flatten().is_none() {
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
            let _ = self.0.wait();
        }
    }
}

#[cfg(unix)]
fn drain_nonblocking(fd: libc::c_int, out: &mut Vec<u8>) {
    let mut buf = [0u8; 4096];
    loop {
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n > 0 {
            out.extend_from_slice(&buf[..n as usize]);
        } else {
            break;
        }
    }
}

#[cfg(unix)]
fn wait_for_ctrl_q_exit(
    master_fd: libc::c_int,
    child: &mut std::process::Child,
    captured: &mut Vec<u8>,
    timeout: Duration,
) -> Option<std::process::ExitStatus> {
    let ctrl_q = [0x11u8];
    let deadline = Instant::now() + timeout;
    let mut next_send = Instant::now();
    while Instant::now() < deadline {
        if Instant::now() >= next_send {
            let _ = unsafe { libc::write(master_fd, ctrl_q.as_ptr().cast(), ctrl_q.len()) };
            next_send = Instant::now() + Duration::from_millis(200);
        }
        drain_nonblocking(master_fd, captured);
        if let Some(st) = child.try_wait().unwrap() {
            drain_nonblocking(master_fd, captured);
            return Some(st);
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    drain_nonblocking(master_fd, captured);
    child.try_wait().unwrap()
}

#[test]
fn test_frontal_cli_version_matches_cargo_pkg_version() {
    let output = Command::new(env!("CARGO_BIN_EXE_frontal"))
        .arg("-V")
        .output()
        .expect("failed to run frontal -V");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        stdout.trim(),
        format!("frontal {}", env!("CARGO_PKG_VERSION"))
    );
}

#[cfg(unix)]
#[test]
fn test_frontal_binary_real_pty_startup_render_and_clean_exit() {
    let tmp = TempDirGuard::new("pty_runtime");
    let fixture_path = tmp.path().join("replay.ndjson");
    fs::write(
        &fixture_path,
        "{\"type\":\"init\",\"conversation_id\":\"pty-runtime-test\"}\n",
    )
    .unwrap();

    let mut master_fd: libc::c_int = -1;
    let mut slave_fd: libc::c_int = -1;
    let winsize = libc::winsize {
        ws_row: 30,
        ws_col: 100,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let rc = unsafe {
        libc::openpty(
            &mut master_fd,
            &mut slave_fd,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &winsize,
        )
    };
    assert_eq!(rc, 0, "openpty failed: {}", io::Error::last_os_error());
    let master = FdGuard(master_fd);

    let flags = unsafe { libc::fcntl(master.0, libc::F_GETFL) };
    assert!(flags >= 0);
    assert_eq!(
        unsafe { libc::fcntl(master.0, libc::F_SETFL, flags | libc::O_NONBLOCK) },
        0
    );

    let slave_in = unsafe { libc::dup(slave_fd) };
    let slave_out = unsafe { libc::dup(slave_fd) };
    let slave_err = unsafe { libc::dup(slave_fd) };
    assert!(slave_in >= 0 && slave_out >= 0 && slave_err >= 0);

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_frontal"));
    cmd.arg("--replay-file")
        .arg(&fixture_path)
        .env("HOME", tmp.path())
        .env("TERM", "xterm-256color")
        .env("PATH", "")
        .env_remove("FRONTAL_OPENCODE_BIN")
        .env_remove("FRONTAL_AGY_BIN")
        .stdin(unsafe { Stdio::from_raw_fd(slave_in) })
        .stdout(unsafe { Stdio::from_raw_fd(slave_out) })
        .stderr(unsafe { Stdio::from_raw_fd(slave_err) });

    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            libc::ioctl(0, libc::TIOCSCTTY as libc::c_ulong, 0);
            Ok(())
        });
    }

    let mut child = ChildPgidGuard(cmd.spawn().expect("failed to spawn frontal under PTY"));
    unsafe {
        libc::close(slave_fd);
    }

    let pid = child.0.id() as libc::pid_t;
    let mut captured = Vec::new();
    let render_deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < render_deadline {
        drain_nonblocking(master.0, &mut captured);
        if captured.windows(8).any(|w| w == b"\x1b[?1049h") {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(
        captured.windows(8).any(|w| w == b"\x1b[?1049h"),
        "frontal did not enter alternate screen on real PTY (captured {} bytes)",
        captured.len()
    );
    assert!(
        captured.windows(8).any(|w| w == b"\x1b[?2026h"),
        "frontal did not emit BeginSynchronizedUpdate on real PTY"
    );
    assert!(
        captured.windows(8).any(|w| w == b"\x1b[?2026l"),
        "frontal did not emit EndSynchronizedUpdate on real PTY"
    );

    let exit_status = wait_for_ctrl_q_exit(
        master.0,
        &mut child.0,
        &mut captured,
        Duration::from_secs(10),
    );

    let status = exit_status.expect("frontal did not exit cleanly after Ctrl+Q within 10s");
    assert!(
        status.success(),
        "frontal exited with non-zero status on Ctrl+Q: {:?}",
        status
    );
    assert!(
        captured.windows(8).any(|w| w == b"\x1b[?1049l"),
        "frontal did not restore main screen on exit"
    );
    assert!(
        captured.windows(8).any(|w| w == b"\x1b[?2004l"),
        "frontal did not disable bracketed paste on exit"
    );

    let pgid_probe = unsafe { libc::kill(-pid, 0) };
    let err = io::Error::last_os_error().raw_os_error();
    assert_eq!(
        pgid_probe, -1,
        "process group {} still alive after frontal exit",
        pid
    );
    assert_eq!(
        err,
        Some(libc::ESRCH),
        "expected ESRCH for terminated process group {}, got {:?}",
        pid,
        err
    );
}

#[cfg(unix)]
#[test]
fn test_frontal_binary_real_pty_sigwinch_and_bracketed_paste() {
    let tmp = TempDirGuard::new("pty_sigwinch");
    let fixture_path = tmp.path().join("replay.ndjson");
    fs::write(
        &fixture_path,
        "{\"type\":\"init\",\"conversation_id\":\"pty-sigwinch-test\"}\n",
    )
    .unwrap();

    let mut master_fd: libc::c_int = -1;
    let mut slave_fd: libc::c_int = -1;
    let winsize = libc::winsize {
        ws_row: 30,
        ws_col: 100,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let rc = unsafe {
        libc::openpty(
            &mut master_fd,
            &mut slave_fd,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &winsize,
        )
    };
    assert_eq!(rc, 0, "openpty failed: {}", io::Error::last_os_error());
    let master = FdGuard(master_fd);

    let flags = unsafe { libc::fcntl(master.0, libc::F_GETFL) };
    assert!(flags >= 0);
    assert_eq!(
        unsafe { libc::fcntl(master.0, libc::F_SETFL, flags | libc::O_NONBLOCK) },
        0
    );

    let slave_in = unsafe { libc::dup(slave_fd) };
    let slave_out = unsafe { libc::dup(slave_fd) };
    let slave_err = unsafe { libc::dup(slave_fd) };
    assert!(slave_in >= 0 && slave_out >= 0 && slave_err >= 0);

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_frontal"));
    cmd.arg("--replay-file")
        .arg(&fixture_path)
        .env("HOME", tmp.path())
        .env("TERM", "xterm-256color")
        .env("PATH", "")
        .env_remove("FRONTAL_OPENCODE_BIN")
        .env_remove("FRONTAL_AGY_BIN")
        .stdin(unsafe { Stdio::from_raw_fd(slave_in) })
        .stdout(unsafe { Stdio::from_raw_fd(slave_out) })
        .stderr(unsafe { Stdio::from_raw_fd(slave_err) });

    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            libc::ioctl(0, libc::TIOCSCTTY as libc::c_ulong, 0);
            Ok(())
        });
    }

    let mut child = ChildPgidGuard(cmd.spawn().expect("failed to spawn frontal under PTY"));
    unsafe {
        libc::close(slave_fd);
    }

    let pid = child.0.id() as libc::pid_t;
    let mut captured = Vec::new();
    let start_deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < start_deadline {
        drain_nonblocking(master.0, &mut captured);
        if captured.windows(8).any(|w| w == b"\x1b[?1049h") {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(captured.windows(8).any(|w| w == b"\x1b[?1049h"));

    std::thread::sleep(Duration::from_millis(80));
    drain_nonblocking(master.0, &mut captured);
    let before_resize = captured.len();

    let resized = libc::winsize {
        ws_row: 40,
        ws_col: 120,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    assert_eq!(
        unsafe { libc::ioctl(master.0, libc::TIOCSWINSZ as libc::c_ulong, &resized) },
        0
    );
    unsafe {
        libc::kill(-pid, libc::SIGWINCH);
    }

    let resize_deadline = Instant::now() + Duration::from_secs(3);
    let mut saw_resized_row = false;
    while Instant::now() < resize_deadline {
        drain_nonblocking(master.0, &mut captured);
        let after = &captured[before_resize..];
        if after
            .windows(5)
            .any(|w| w == b"\x1b[40;" || w == b"\x1b[39;")
        {
            saw_resized_row = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(
        saw_resized_row,
        "frontal did not render new terminal rows (>30) after TIOCSWINSZ (40x120) + SIGWINCH"
    );

    let before_paste = captured.len();
    let paste = b"\x1b[200~line1\nline2\nline3\nline4\nline5\nline6\x1b[201~";
    let written_paste = unsafe { libc::write(master.0, paste.as_ptr().cast(), paste.len()) };
    assert_eq!(written_paste as usize, paste.len());
    let paste_deadline = Instant::now() + Duration::from_secs(3);
    let mut saw_paste = false;
    while Instant::now() < paste_deadline {
        drain_nonblocking(master.0, &mut captured);
        let after = &captured[before_paste..];
        if after.windows(7).any(|w| w == b"[Pasted")
            && after.windows(3).any(|w| w == b"#1:")
            && after.windows(2).any(|w| w == b"~6")
            && after.windows(6).any(|w| w == b"lines]")
        {
            saw_paste = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(
        saw_paste,
        "frontal did not render bracketed-paste pill in editor after paste input"
    );

    let exit_status = wait_for_ctrl_q_exit(
        master.0,
        &mut child.0,
        &mut captured,
        Duration::from_secs(10),
    );

    let status = exit_status.expect("frontal did not exit after SIGWINCH + bracketed paste");
    assert!(status.success());
    assert!(captured.windows(8).any(|w| w == b"\x1b[?2004l"));
    assert!(captured.windows(8).any(|w| w == b"\x1b[?1049l"));
    assert_eq!(unsafe { libc::kill(-pid, 0) }, -1);
    assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::ESRCH));
}
