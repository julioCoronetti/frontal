use frontal::core::security::{evaluate_command, evaluate_shell_segment, RiskCategory};

#[test]
fn evaluate_shell_segment_direct_and_subshell_flag_parsing() {
    let direct = evaluate_shell_segment("rm -rf build", "rm -rf build")
        .expect("direct evaluate_shell_segment must detect recursive deletion");
    assert_eq!(direct.category, RiskCategory::RecursiveDeletion);
    assert_eq!(direct.target, "build");

    assert!(evaluate_command("bash -c").is_none());
    assert!(evaluate_command("bash -- 'rm -rf build'").is_none());
    assert!(evaluate_command("bash - -c 'rm -rf build'").is_none());

    for cmd in [
        "bash -c -- 'rm -rf build'",
        "bash -x --rcfile /etc/profile -c 'rm -rf build'",
        "bash --init-file /etc/rc -c 'rm -rf build'",
        "bash --login -c 'rm -rf build'",
        "bash -o errexit -c 'rm -rf build'",
        "bash +O extglob -c 'rm -rf build'",
    ] {
        let danger = evaluate_command(cmd).unwrap_or_else(|| panic!("expected danger for: {cmd}"));
        assert_eq!(danger.category, RiskCategory::RecursiveDeletion);
        assert_eq!(danger.target, "build");
    }
}

#[test]
fn env_assignments_wrappers_and_subshell_depth_limit() {
    assert!(evaluate_command("FOO=1").is_none());
    assert!(evaluate_command("-x=1 rm -rf build").is_none());
    assert!(evaluate_command("sudo -n").is_none());

    let env_rm = evaluate_command("FOO=1 BAR=2 rm -rf build").expect("env prefix rm");
    assert_eq!(env_rm.category, RiskCategory::RecursiveDeletion);
    assert_eq!(env_rm.target, "build");

    let sudo_rm = evaluate_command("sudo -n rm -rf build").expect("sudo flag rm");
    assert_eq!(sudo_rm.category, RiskCategory::RecursiveDeletion);
    assert_eq!(sudo_rm.target, "build");

    let seven_cmd = "cmd /c cmd /c cmd /c cmd /c cmd /c cmd /c cmd /c echo ok";
    assert!(evaluate_command(seven_cmd).is_none());

    let sh_depth_8 = format!("sh -c '{seven_cmd}'");
    let sh_limit = evaluate_command(&sh_depth_8).expect("sh outer depth 8");
    assert_eq!(sh_limit.category, RiskCategory::RecursiveDeletion);
    assert_eq!(sh_limit.target, "nested subshell");

    let seven_pwsh = "pwsh -c pwsh -c pwsh -c pwsh -c pwsh -c pwsh -c pwsh -c echo ok";
    let cmd_depth_8 = format!("cmd /c {seven_pwsh}");
    let cmd_limit = evaluate_command(&cmd_depth_8).expect("cmd outer depth 8");
    assert_eq!(cmd_limit.target, "nested subshell");

    let pwsh_depth_8 = format!("pwsh -c {seven_cmd}");
    let pwsh_limit = evaluate_command(&pwsh_depth_8).expect("pwsh outer depth 8");
    assert_eq!(pwsh_limit.target, "nested subshell");
}

#[test]
fn deletion_flags_positional_targets_and_safe_read_regressions() {
    assert!(evaluate_command("rm report.txt").is_none());
    assert!(evaluate_command("rm -f file.txt").is_none());
    assert!(evaluate_command("cp -r a b").is_none());

    let rm_upper = evaluate_command("rm -R build").expect("rm -R");
    assert_eq!(rm_upper.category, RiskCategory::RecursiveDeletion);
    assert_eq!(rm_upper.target, "build");

    let rm_abs = evaluate_command("rm -rf /tmp/x").expect("rm -rf /tmp/x");
    assert_eq!(rm_abs.target, "filesystem paths");

    let erase_s = evaluate_command("erase /s build").expect("erase /s");
    assert_eq!(erase_s.category, RiskCategory::RecursiveDeletion);
    assert_eq!(erase_s.target, "build");

    for safe in [
        "cat rm -rf /",
        "ls -rf /",
        "grep 'DROP TABLE users' schema.sql",
        "rg 'git push --force' src",
        "echo rm -rf build",
        "find . -name '*.rs'",
    ] {
        assert!(
            evaluate_command(safe).is_none(),
            "expected safe read command: {safe}"
        );
    }
}

#[test]
fn git_destructive_commands_and_safe_counterparts() {
    for safe in [
        "git -C repo",
        "git reset --soft HEAD~1",
        "git clean -n",
        "git status --force",
        "git push origin main",
        "git push --force-with-lease origin main",
        "git status -f",
        "git branch -d feat",
        "git status -D",
    ] {
        assert!(
            evaluate_command(safe).is_none(),
            "expected safe git command: {safe}"
        );
    }

    let reset_hard = evaluate_command("git reset --hard HEAD~1").expect("git reset --hard");
    assert_eq!(reset_hard.category, RiskCategory::DestructiveVcs);
    assert_eq!(reset_hard.target, "HEAD~1");

    let reset_c = evaluate_command("git -C repo reset --hard").expect("git -C reset --hard");
    assert_eq!(reset_c.target, "HEAD");

    let clean_fd = evaluate_command("git clean -fd").expect("git clean -fd");
    assert_eq!(clean_fd.category, RiskCategory::DestructiveVcs);

    let clean_force = evaluate_command("git clean --force").expect("git clean --force");
    assert_eq!(clean_force.category, RiskCategory::DestructiveVcs);

    let push_force = evaluate_command("git push --force origin main").expect("git push --force");
    assert_eq!(push_force.target, "origin");

    let push_f = evaluate_command("git push -f origin main").expect("git push -f");
    assert_eq!(push_f.target, "origin");

    let branch_d = evaluate_command("git branch -D feat").expect("git branch -D");
    assert_eq!(branch_d.target, "feat");
}
