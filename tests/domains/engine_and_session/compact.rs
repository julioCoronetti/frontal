use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use frontal::config::BackendKind;
use frontal::core::backend::CompactPolicy;
use frontal::infra::backends::compact::{build_agy_compact_args, run_agy_compact};
use frontal::infra::backends::BackendRegistry;
use frontal::transport::EngineConfig;

use crate::common::mock_script::write_mock_bash;
#[cfg(unix)]
use crate::common::TempFileGuard;
use crate::common::{TempDirGuard, PGID_TEST_LOCK};

fn write_compact_script(name: &str, body: &str) -> (TempDirGuard, PathBuf) {
    let dir = TempDirGuard::new(&format!("frontal_compact_test_{}", name));
    let bin = write_mock_bash(dir.path(), name, body);
    (dir, bin)
}

#[test]
fn test_build_agy_compact_args_and_policies() {
    let args = build_agy_compact_args("conv-uuid-123");
    assert_eq!(
        args,
        vec![
            "--conversation".to_string(),
            "conv-uuid-123".to_string(),
            "--print".to_string(),
            "/compact".to_string(),
        ]
    );
    assert_eq!(
        BackendKind::Agy.descriptor().compact_policy,
        CompactPolicy::ManualRespawn
    );
    assert!(matches!(
        BackendKind::OpenCode.descriptor().compact_policy,
        CompactPolicy::AutoManaged(_)
    ));
}

#[tokio::test]
async fn test_run_agy_compact_success_isolated_process_group() {
    let _lock = PGID_TEST_LOCK.lock().await;
    #[cfg(unix)]
    let body = "#!/usr/bin/env bash\n\
         set -euo pipefail\n\
         if [[ \"$*\" != \"--conversation conv-uuid-42 --print /compact\" ]]; then\n\
           echo \"bad args: $*\" >&2\n\
           exit 2\n\
         fi\n\
         pgid=$(ps -o pgid= -p $$ | tr -d ' ')\n\
         if [[ \"$pgid\" != \"$$\" ]]; then\n\
           echo \"not pgid leader: pid=$$ pgid=$pgid\" >&2\n\
           exit 3\n\
         fi\n\
         echo \"Compacted 14 messages into summary.\"\n";
    #[cfg(windows)]
    let body = "#!/usr/bin/env bash\n\
         set -euo pipefail\n\
         if [[ \"$*\" != \"--conversation conv-uuid-42 --print /compact\" ]]; then\n\
           echo \"bad args: $*\" >&2\n\
           exit 2\n\
         fi\n\
         echo \"Compacted 14 messages into summary.\"\n";
    let (_dir, script_bin) = write_compact_script("ok", body);

    let res = run_agy_compact(&script_bin, None, "conv-uuid-42", Duration::from_secs(5)).await;
    assert_eq!(res.unwrap(), "Compacted 14 messages into summary.");
}

#[tokio::test]
async fn test_run_agy_compact_nonzero_exit_reports_stderr() {
    let (_dir, script_bin) = write_compact_script(
        "err",
        "#!/usr/bin/env bash\n\
         echo \"lock busy on conversation db\" >&2\n\
         exit 1\n",
    );

    let err = run_agy_compact(&script_bin, None, "conv-uuid-err", Duration::from_secs(5))
        .await
        .unwrap_err();
    assert!(err.contains("Compaction failed"));
    assert!(err.contains("lock busy on conversation db"));
}

#[tokio::test]
async fn test_run_agy_compact_rejects_empty_conversation_id() {
    let err = run_agy_compact(
        std::path::Path::new("unused_compact_bin"),
        None,
        "   ",
        Duration::from_secs(1),
    )
    .await
    .unwrap_err();
    assert!(err.contains("No active conversation"));
}

#[tokio::test]
async fn test_run_agy_compact_timeout_kills_process_group() {
    let _lock = PGID_TEST_LOCK.lock().await;
    #[cfg(unix)]
    let (pid_file, _dir, script_bin) = {
        let pid_file = TempFileGuard::new("frontal_compact_child_pid", "txt", "");
        let pid_path = pid_file.path().display().to_string().replace('\\', "/");
        let (dir, script_bin) = write_compact_script(
            "timeout",
            &format!(
                "#!/usr/bin/env bash\n\
                 sleep 30 &\n\
                 echo $! > \"{}\"\n\
                 wait\n",
                pid_path
            ),
        );
        (pid_file, dir, script_bin)
    };
    #[cfg(windows)]
    let (lock_file, ready_file, _dir, script_bin) = {
        let dir = crate::common::TempDirGuard::new("frontal_compact_timeout_win");
        let lock_file = dir.path().join("compact_gc.lock");
        let ready_file = dir.path().join("compact_gc.ready");
        let lock_fwd = lock_file.to_string_lossy().replace('\\', "/");
        let ready_fwd = ready_file.to_string_lossy().replace('\\', "/");
        let py_src = format!(
            "import subprocess, sys, time\nsubprocess.Popen([sys.executable, '-c', \"import time; f=open('{}','wb'); open('{}','wb').close(); time.sleep(30)\"], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)\ntime.sleep(30)\n",
            lock_fwd, ready_fwd
        );
        let script_bin =
            crate::common::mock_script::write_mock_python(dir.path(), "mock_agy_timeout", &py_src);
        (lock_file, ready_file, dir, script_bin)
    };

    let start = std::time::Instant::now();
    let err = run_agy_compact(
        &script_bin,
        None,
        "conv-uuid-timeout",
        Duration::from_millis(700),
    )
    .await
    .unwrap_err();
    assert!(err.contains("timed out"));
    assert!(start.elapsed() < Duration::from_secs(5));

    #[cfg(unix)]
    {
        tokio::time::sleep(Duration::from_millis(150)).await;
        if let Ok(raw) = fs::read_to_string(pid_file.path()) {
            if let Ok(child_pid) = raw.trim().parse::<i32>() {
                let alive = unsafe { libc::kill(child_pid, 0) == 0 };
                assert!(
                    !alive,
                    "child process {} survived compact timeout",
                    child_pid
                );
            }
        }
    }
    #[cfg(windows)]
    {
        assert!(
            ready_file.is_file(),
            "compact grandchild should have started"
        );
        let mut released = false;
        for _ in 0..100 {
            if fs::remove_file(&lock_file).is_ok() {
                released = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(
            released,
            "compact grandchild survived timeout and still holds lock file"
        );
    }
}

#[tokio::test]
async fn test_backend_registry_opencode_compact_returns_auto_managed_notice() {
    let cfg = EngineConfig {
        backend: BackendKind::OpenCode,
        ..EngineConfig::new_isolated()
    };
    let err = BackendRegistry::compact_session(BackendKind::OpenCode, &cfg, "ses_123")
        .await
        .unwrap_err();
    assert!(err.contains("automatically"));
}
