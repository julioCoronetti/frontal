use crate::common::PGID_TEST_LOCK;
use frontal::infra::engine::spawn_std_isolated;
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
    let _lock = PGID_TEST_LOCK.lock().await;

    let mut cmd = Command::new("cmd");
    cmd.args(["/C", "cmd /C ping -n 30 127.0.0.1 >nul"]);
    let (mut child, mut guard) = spawn_std_isolated(&mut cmd).expect("spawn isolated job group");
    let pgid = guard.pgid();
    assert!(pgid > 0);

    tokio::time::sleep(Duration::from_millis(120)).await;
    assert!(
        child.try_wait().expect("try_wait child").is_none(),
        "expected isolated process {} to be alive before teardown",
        pgid
    );

    guard.kill_sigkill_and_disarm();

    let deadline = Instant::now() + Duration::from_secs(2);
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
}
