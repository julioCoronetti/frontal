use crate::common::PGID_TEST_LOCK;
use frontal::infra::process::spawn_std_isolated;
use std::process::Command;
use std::time::{Duration, Instant};

#[cfg(unix)]
#[tokio::test]
async fn test_process_group_guard_eliminates_nested_grandchildren_in_real_kernel() {
    let _lock = PGID_TEST_LOCK.lock().await;

    let mut cmd = Command::new("sh");
    cmd.args(["-c", "sleep 30 & sleep 30 & wait"]);
    let (mut child, mut guard) = spawn_std_isolated(&mut cmd).expect("spawn isolated shell group");
    let pgid = guard.pgid();
    assert!(pgid > 0);

    tokio::time::sleep(Duration::from_millis(60)).await;
    let alive_before = unsafe { libc::kill(-pgid, 0) };
    assert_eq!(
        alive_before, 0,
        "expected process group {} to be alive",
        pgid
    );

    guard.kill_sigkill_and_disarm();
    let _ = child.wait();

    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let rc = unsafe { libc::kill(-pgid, 0) };
        if rc == -1 {
            let err = std::io::Error::last_os_error();
            assert_eq!(
                err.raw_os_error(),
                Some(libc::ESRCH),
                "expected ESRCH after PGID teardown, got {:?}",
                err
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "orphan process survived in PGID {} after kill_sigkill_and_disarm",
            pgid
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[cfg(windows)]
#[tokio::test]
async fn test_process_group_guard_eliminates_nested_grandchildren_in_real_kernel() {
    use crate::common::mock_script::python_executable;
    use crate::common::TempDirGuard;

    let _lock = PGID_TEST_LOCK.lock().await;
    let dir = TempDirGuard::new("win_job_grandchild");
    let lock_file = dir.path().join("grandchild.lock");
    let ready_file = dir.path().join("grandchild.ready");
    let lock_fwd = lock_file.to_string_lossy().replace('\\', "/");
    let ready_fwd = ready_file.to_string_lossy().replace('\\', "/");
    let child_code = format!(
        "import subprocess, sys, time; subprocess.Popen([sys.executable, '-c', \"import time; f=open('{}','wb'); open('{}','wb').close(); time.sleep(30)\"]); time.sleep(30)",
        lock_fwd, ready_fwd
    );

    let mut cmd = Command::new(python_executable());
    cmd.args(["-c", &child_code]);
    let (mut child, mut guard) = spawn_std_isolated(&mut cmd).expect("spawn isolated job group");
    let pgid = guard.pgid();
    assert!(pgid > 0);

    let ready_deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if ready_file.is_file() {
            break;
        }
        assert!(
            Instant::now() < ready_deadline,
            "grandchild never acquired lock file"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    assert!(
        std::fs::remove_file(&lock_file).is_err(),
        "grandchild must hold lock file open before teardown"
    );

    guard.kill_sigkill_and_disarm();

    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if let Some(status) = child.try_wait().expect("try_wait after kill") {
            assert!(!status.success());
            break;
        }
        assert!(
            Instant::now() < deadline,
            "isolated process {} survived after kill_sigkill_and_disarm",
            pgid
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let gc_deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if std::fs::remove_file(&lock_file).is_ok() {
            break;
        }
        assert!(
            Instant::now() < gc_deadline,
            "nested grandchild survived Job Object teardown and still holds lock file"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}
