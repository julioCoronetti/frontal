use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

const ADR_ENFORCEMENT_MAP: &[(&str, &str)] = &[
    ("ADR-001", "tests/domains/architecture/boundaries.rs"),
    ("ADR-002", "src/infra/process_tests.rs"),
    ("ADR-003", "tests/domains/architecture/boundaries.rs"),
    ("ADR-004", "tests/domains/architecture/boundaries.rs"),
    ("ADR-005", "tests/domains/architecture/dependencies.rs"),
    ("ADR-006", ".agents/scripts/worktree.sh"),
    ("ADR-007", "tests/domains/architecture/governance.rs"),
    ("ADR-008", "tests/domains/architecture/dag.rs"),
    (
        "ADR-009",
        "tests/domains/engine_and_session/pgid_runtime.rs",
    ),
    ("ADR-010", "tests/domains/architecture/dependencies.rs"),
];

const REQUIRED_AUDIT_SURFACES: &[&str] = &[
    "crates/frontal-core/src",
    "src/infra",
    "src/ui/app",
    "src/ui",
    "tests/domains",
    "tests/specs",
    "tests/fuzz",
    ".agents/hooks",
    ".agents/scripts",
    ".agents/skills",
    ".agents/docs",
    ".github",
    "ARCHITECTURE.md",
    "AGENTS.md",
    "README.md",
];

fn parse_hook_scripts_from_constants(content: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut in_array = false;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("HOOK_SCRIPTS=(") {
            in_array = true;
            continue;
        }
        if in_array {
            if trimmed == ")" {
                break;
            }
            if !trimmed.is_empty() {
                out.insert(trimmed.to_string());
            }
        }
    }
    out
}

fn collect_hook_commands(val: &Value, out: &mut BTreeSet<String>) {
    match val {
        Value::Object(map) => {
            if let Some(Value::String(cmd)) = map.get("command") {
                let name = cmd.strip_prefix("./hooks/").unwrap_or_else(|| {
                    panic!(
                        "Every hook command in .agents/hooks.json must start with './hooks/', observed '{}'",
                        cmd
                    )
                });
                out.insert(name.to_string());
            }
            for v in map.values() {
                collect_hook_commands(v, out);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_hook_commands(v, out);
            }
        }
        _ => {}
    }
}

fn run_agent_hook(root: &Path, script_rel: &str, payload: &Value) -> Value {
    let hook = root.join(script_rel);
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new(crate::common::mock_script::bash_executable());
        c.arg(&hook);
        c.env(
            "PYTHON_BIN",
            crate::common::mock_script::python_executable(),
        );
        c
    } else {
        Command::new(&hook)
    };
    let mut child = cmd
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("failed to spawn {}: {}", script_rel, e));
    {
        let stdin = child.stdin.as_mut().unwrap();
        let body = serde_json::to_string(payload).unwrap();
        stdin.write_all(body.as_bytes()).unwrap();
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{} exited with failure: {}",
        script_rel,
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|e| panic!("invalid JSON from {}: {}", script_rel, e))
}

fn run_pre_tool_use(root: &Path, payload: &Value) -> Value {
    run_agent_hook(root, ".agents/hooks/pre_tool_use.sh", payload)
}

fn parse_audit_workflow_targets(wf_src: &str) -> Vec<String> {
    let mut targets = Vec::new();
    let mut in_list = false;
    for line in wf_src.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("targets = args.get(") {
            in_list = true;
            continue;
        }
        if in_list {
            if trimmed == "]" {
                break;
            }
            let cleaned = trimmed.trim_end_matches(',').trim_matches('"');
            if !cleaned.is_empty() {
                targets.push(cleaned.to_string());
            }
        }
    }
    targets
}

#[test]
fn test_audit_workflow_and_governance_coverage() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));

    let hooks_json: Value =
        serde_json::from_str(&fs::read_to_string(root.join(".agents/hooks.json")).unwrap())
            .unwrap();
    let mut json_hooks = BTreeSet::new();
    collect_hook_commands(&hooks_json, &mut json_hooks);

    let constants = fs::read_to_string(root.join(".agents/scripts/constants.sh")).unwrap();
    let const_hooks = parse_hook_scripts_from_constants(&constants);
    assert_eq!(
        json_hooks, const_hooks,
        "HOOK_SCRIPTS in constants.sh must match .agents/hooks.json"
    );
    for script in &const_hooks {
        assert!(
            root.join(".agents/hooks").join(script).is_file(),
            "Missing hook script .agents/hooks/{}",
            script
        );
    }
    assert!(root.join(".agents/hooks/_state.py").is_file());

    let wf_src = fs::read_to_string(
        root.join(".agents/skills/frontal-quality-gate/scripts/audit_workflow.py"),
    )
    .unwrap();
    let wf_targets = parse_audit_workflow_targets(&wf_src);
    assert!(
        !wf_targets.is_empty(),
        "audit_workflow.py default targets list must not be empty"
    );
    for target in &wf_targets {
        assert!(
            root.join(target).exists(),
            "audit_workflow.py target '{}' does not exist on disk",
            target
        );
    }
    for surface in REQUIRED_AUDIT_SURFACES {
        assert!(
            wf_targets.iter().any(|t| t == surface),
            "audit_workflow.py default targets missing surface '{}'",
            surface
        );
    }

    let arch = fs::read_to_string(root.join("ARCHITECTURE.md")).unwrap();
    let mut doc_adrs = BTreeSet::new();
    for line in arch.lines() {
        if let Some(rest) = line.trim().strip_prefix("### ") {
            if let Some(adr_id) = rest.split(':').next() {
                if adr_id.starts_with("ADR-") {
                    doc_adrs.insert(adr_id.trim().to_string());
                }
            }
        }
    }
    let mapped_adrs: BTreeSet<String> = ADR_ENFORCEMENT_MAP
        .iter()
        .map(|(id, _)| (*id).to_string())
        .collect();
    assert_eq!(
        doc_adrs, mapped_adrs,
        "ADR_ENFORCEMENT_MAP must cover every ADR in ARCHITECTURE.md"
    );
    for (adr, target) in ADR_ENFORCEMENT_MAP {
        assert!(
            root.join(target).is_file(),
            "Enforcement target '{}' for {} does not exist",
            target,
            adr
        );
    }
}

#[test]
fn test_pre_tool_use_and_session_start_hooks_behavioral_blocks() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let conv_id = format!("test-hook-{}", std::process::id());

    let session_resp = run_agent_hook(
        root,
        ".agents/hooks/session_start.sh",
        &serde_json::json!({ "conversationId": conv_id }),
    );
    let injected = session_resp["injectSteps"][0]["content"]
        .as_str()
        .expect("session_start.sh must return injectSteps content");
    assert!(injected.contains("sync_generated.sh"));
    if root.join(".git").exists() {
        assert!(injected.contains("FRONTAL SNAPSHOT"));
    }

    let edits_comment = serde_json::json!({
        "conversationId": conv_id,
        "toolCall": {
            "name": "edit_file",
            "id": "t1",
            "args": {
                "Path": root.join("src/ui/mod.rs").to_string_lossy(),
                "Edits": [
                    {"Target": "x", "Replacement": "let a = 1;"},
                    {"Target": "y", "Replacement": "let b = 2; // hidden comment"}
                ]
            }
        }
    });
    assert_eq!(run_pre_tool_use(root, &edits_comment)["decision"], "deny");

    let write_comment = serde_json::json!({
        "conversationId": conv_id,
        "toolCall": {
            "name": "write_file",
            "id": "t1b",
            "args": {
                "Path": root.join("src/ui/new_tmp.rs").to_string_lossy(),
                "Content": "/* blocked */\nfn x() {}"
            }
        }
    });
    assert_eq!(run_pre_tool_use(root, &write_comment)["decision"], "deny");

    let allow_in_src = serde_json::json!({
        "conversationId": conv_id,
        "toolCall": {
            "name": "edit_file",
            "id": "t2",
            "args": {
                "Path": root.join("src/ui/mod.rs").to_string_lossy(),
                "Replacement": "#[allow(dead_code)]\nfn helper() {}"
            }
        }
    });
    assert_eq!(run_pre_tool_use(root, &allow_in_src)["decision"], "deny");

    let cfg_attr_allow = serde_json::json!({
        "conversationId": conv_id,
        "toolCall": {
            "name": "edit_file",
            "id": "t2b",
            "args": {
                "Path": root.join("tests/domains/architecture/doc_drift.rs").to_string_lossy(),
                "Replacement": "#[cfg_attr(all(), allow(dead_code))]\nfn helper() {}"
            }
        }
    });
    assert_eq!(run_pre_tool_use(root, &cfg_attr_allow)["decision"], "deny");

    let generated_edit = serde_json::json!({
        "conversationId": conv_id,
        "toolCall": {
            "name": "edit_file",
            "id": "t3",
            "args": {
                "Path": root.join(".agents/feature_map.json").to_string_lossy(),
                "Replacement": "{}"
            }
        }
    });
    assert_eq!(run_pre_tool_use(root, &generated_edit)["decision"], "deny");

    let semver_in_readme = serde_json::json!({
        "conversationId": conv_id,
        "toolCall": {
            "name": "edit_file",
            "id": "t4",
            "args": {
                "Path": root.join("README.md").to_string_lossy(),
                "Replacement": "Release 0.99.1 notes"
            }
        }
    });
    assert_eq!(
        run_pre_tool_use(root, &semver_in_readme)["decision"],
        "deny"
    );

    let semver_in_agent_doc = serde_json::json!({
        "conversationId": conv_id,
        "toolCall": {
            "name": "edit_file",
            "id": "t4b",
            "args": {
                "Path": root.join(".agents/docs/sources.md").to_string_lossy(),
                "Replacement": "Frontal **v0.99.1** notes"
            }
        }
    });
    assert_eq!(
        run_pre_tool_use(root, &semver_in_agent_doc)["decision"],
        "deny"
    );

    let git_exe_commit = serde_json::json!({
        "conversationId": conv_id,
        "toolCall": {
            "name": "run_command",
            "id": "t4c",
            "args": {
                "CommandLine": "git.exe commit -m \"bypass\""
            }
        }
    });
    let git_resp = run_pre_tool_use(root, &git_exe_commit);
    assert_eq!(git_resp["decision"], "deny");
    assert!(
        !git_resp["reason"]
            .as_str()
            .unwrap_or("")
            .contains("wiki_sync.sh"),
        "deny reason must not reference removed wiki_sync.sh commit"
    );

    let bash_n_gate = serde_json::json!({
        "conversationId": conv_id,
        "toolCall": {
            "name": "run_command",
            "id": "t4d",
            "args": {
                "CommandLine": "bash -n .agents/skills/frontal-quality-gate/scripts/quality_gate.sh",
                "WaitMsBeforeAsync": 10000
            }
        }
    });
    let bash_resp = run_pre_tool_use(root, &bash_n_gate);
    assert_eq!(bash_resp["decision"], "allow");
    assert!(bash_resp.get("overwrite").is_none());

    let clean_edit = serde_json::json!({
        "conversationId": conv_id,
        "toolCall": {
            "name": "edit_file",
            "id": "t5",
            "args": {
                "Path": root.join("src/ui/mod.rs").to_string_lossy(),
                "Replacement": "let clean = 42;"
            }
        }
    });
    assert_eq!(run_pre_tool_use(root, &clean_edit)["decision"], "allow");
}
