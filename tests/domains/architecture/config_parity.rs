use super::doc_drift::collect_canonical_markdown_files;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn collect_repo_scripts(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(dir).unwrap();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if path.is_dir() {
            if name_str != "__pycache__" {
                collect_repo_scripts(&path, out);
            }
        } else if path.extension().and_then(|s| s.to_str()) == Some("sh") {
            out.push(path);
        }
    }
}

fn assert_paired_autogen(file_label: &str, content: &str, name: &str) {
    let start_marker = format!("<!-- AUTO-GEN:{}:START -->", name);
    let end_marker = format!("<!-- AUTO-GEN:{}:END -->", name);
    let starts: Vec<usize> = content
        .match_indices(&start_marker)
        .map(|(i, _)| i)
        .collect();
    let ends: Vec<usize> = content.match_indices(&end_marker).map(|(i, _)| i).collect();
    assert_eq!(
        starts.len(),
        1,
        "{} must contain exactly one `{}`",
        file_label,
        start_marker
    );
    assert_eq!(
        ends.len(),
        1,
        "{} must contain exactly one `{}`",
        file_label,
        end_marker
    );
    assert!(
        starts[0] < ends[0],
        "{} has misordered AUTO-GEN markers for {}",
        file_label,
        name
    );
}

#[test]
fn test_autogen_markers_and_platform_parity() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let readme = fs::read_to_string(root.join("README.md")).unwrap();
    let wiki_home = fs::read_to_string(root.join("docs/wiki/Home.md")).unwrap();
    let agents_md = fs::read_to_string(root.join("AGENTS.md")).unwrap();
    let ci_yml = fs::read_to_string(root.join(".github/workflows/ci.yml")).unwrap();
    let deny_toml = fs::read_to_string(root.join("deny.toml")).unwrap();

    assert_paired_autogen("README.md", &readme, "COMMANDS");
    assert_paired_autogen("README.md", &readme, "CI_PLATFORMS");
    assert_paired_autogen("docs/wiki/Home.md", &wiki_home, "DEPENDENCIES");

    assert!(
        ci_yml.contains("ubuntu-latest"),
        "ci.yml must unconditionally run ubuntu-latest"
    );
    assert!(
        ci_yml.contains("windows-latest"),
        "ci.yml must unconditionally run windows-latest"
    );
    assert!(
        deny_toml.contains("x86_64-unknown-linux-gnu"),
        "deny.toml must include x86_64-unknown-linux-gnu"
    );
    assert!(
        deny_toml.contains("x86_64-pc-windows-msvc"),
        "deny.toml must include x86_64-pc-windows-msvc"
    );

    for (label, text) in [
        ("README.md", &readme),
        ("docs/wiki/Home.md", &wiki_home),
        ("AGENTS.md", &agents_md),
    ] {
        let lower = text.to_ascii_lowercase();
        assert!(
            lower.contains("linux") && lower.contains("windows"),
            "{} must document both Linux and Windows support",
            label
        );
    }

    if !ci_yml.contains("macos-") {
        let mut unsupported_claims = Vec::new();
        for md_path in collect_canonical_markdown_files(root) {
            let rel_md = md_path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let content = fs::read_to_string(&md_path).unwrap();
            if content.to_ascii_lowercase().contains("macos") {
                unsupported_claims.push(rel_md);
            }
        }
        assert!(
            unsupported_claims.is_empty(),
            "Unverified macOS claims in docs without macOS CI runner: {:?}",
            unsupported_claims
        );
    }
}

#[test]
fn test_config_hooks_workflows_and_script_hygiene() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));

    let gitattributes = fs::read_to_string(root.join(".gitattributes"))
        .expect(".gitattributes must exist at repository root");
    for rule in [
        "* text=auto",
        "*.rs text eol=lf",
        "*.sh text eol=lf",
        "*.py text eol=lf",
        "*.toml text eol=lf",
        "*.md text eol=lf",
        "*.yml text eol=lf",
        "*.yaml text eol=lf",
        "*.json text eol=lf",
        "*.qnt text eol=lf",
        ".githooks/* text eol=lf",
        "*.cmd text eol=crlf",
        "*.bat text eol=crlf",
        "*.ps1 text eol=crlf",
    ] {
        assert!(
            gitattributes.contains(rule),
            ".gitattributes missing required rule: {}",
            rule
        );
    }

    let rustfmt = fs::read_to_string(root.join("rustfmt.toml")).unwrap();
    assert!(
        rustfmt.contains("newline_style = \"Unix\""),
        "rustfmt.toml must enforce newline_style = \"Unix\""
    );

    let gitignore = fs::read_to_string(root.join(".gitignore")).unwrap();
    for rule in [
        "__pycache__/",
        "*.py[cod]",
        "target/",
        ".wiki/",
        ".wiki-publish/",
        "pr.diff",
    ] {
        assert!(
            gitignore.contains(rule),
            ".gitignore missing required entry: {}",
            rule
        );
    }

    let pre_commit = fs::read_to_string(root.join(".githooks/pre-commit")).unwrap();
    assert!(pre_commit.contains("sync_generated.sh"));
    let pre_push = fs::read_to_string(root.join(".githooks/pre-push")).unwrap();
    assert!(pre_push.contains("quality_gate.sh"));
    assert!(pre_push.contains("0000000000000000000000000000000000000000"));

    let sync_wiki = fs::read_to_string(root.join(".github/workflows/sync-wiki.yml")).unwrap();
    for req in ["docs/wiki", "wiki_sync.sh", "refs/heads/main", "rsync"] {
        assert!(
            sync_wiki.contains(req),
            "sync-wiki.yml missing required invariant `{}`",
            req
        );
    }

    let doc_guard = fs::read_to_string(root.join(".github/workflows/doc-guard.yml")).unwrap();
    for req in [
        "labeled",
        "docs-not-needed",
        "Structural Doc & Context Guard",
    ] {
        assert!(
            doc_guard.contains(req),
            "doc-guard.yml missing required invariant `{}`",
            req
        );
    }

    let hook_state = fs::read_to_string(root.join(".agents/hooks/_state.py")).unwrap();
    assert!(!hook_state.contains("\"/tmp/"));
    assert!(hook_state.contains("tempfile.gettempdir()"));

    let mut script_paths = Vec::new();
    collect_repo_scripts(&root.join(".agents"), &mut script_paths);
    for entry in fs::read_dir(root.join(".githooks")).unwrap().flatten() {
        let p = entry.path();
        if p.is_file() {
            script_paths.push(p);
        }
    }
    script_paths.sort();
    assert!(
        script_paths.len() >= 10,
        "Expected >= 10 repo scripts/.githooks, found {}",
        script_paths.len()
    );

    let mut mode_errors = Vec::new();
    let mut python_errors = Vec::new();
    for abs in &script_paths {
        let rel_path = abs
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perm = fs::metadata(abs).unwrap().permissions().mode();
            if perm & 0o111 == 0 {
                mode_errors.push(format!("{}: missing filesystem +x bit", rel_path));
            }
        }
        let content = fs::read_to_string(abs).unwrap();
        if content.to_ascii_lowercase().contains("python") && !content.contains("PYTHON_BIN") {
            python_errors.push(rel_path);
        }
    }

    if root.join(".git").exists() {
        let out = Command::new("git")
            .current_dir(root)
            .args(["ls-files", "--stage"])
            .output()
            .expect("git ls-files --stage must succeed");
        assert!(out.status.success(), "git ls-files --stage failed");
        let stdout = String::from_utf8(out.stdout).unwrap();
        let mut tracked_count = 0usize;
        for line in stdout.lines() {
            let Some((meta, rel_path)) = line.split_once('\t') else {
                continue;
            };
            if !(rel_path.ends_with(".sh") || rel_path.starts_with(".githooks/")) {
                continue;
            }
            tracked_count += 1;
            let mode = meta.split_whitespace().next().unwrap_or("");
            if mode != "100755" {
                mode_errors.push(format!(
                    "{}: expected git mode 100755, got {}",
                    rel_path, mode
                ));
            }
        }
        assert!(
            tracked_count >= 10,
            "Expected >= 10 tracked scripts/.githooks, found {}",
            tracked_count
        );
    }
    assert!(
        mode_errors.is_empty(),
        "Non-executable tracked scripts detected:\n{}",
        mode_errors.join("\n")
    );
    assert!(
        python_errors.is_empty(),
        "Scripts invoking python without PYTHON_BIN fallback:\n{}",
        python_errors.join("\n")
    );
}

#[test]
fn test_agents_md_instruction_budget_and_cross_platform_guardrails() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let agents_md = fs::read_to_string(root.join("AGENTS.md")).unwrap();
    let line_count = agents_md.lines().count();
    assert!(
        line_count <= 120,
        "AGENTS.md exceeds concise instruction budget (120 lines): observed {}",
        line_count
    );

    for required in [
        "ubuntu-latest",
        "windows-latest",
        "src/infra/paths.rs",
        "tests/common/mock_script.rs",
        "#[cfg(unix)]",
        "FRONTAL_TEST_THREADS",
        ".githooks",
    ] {
        assert!(
            agents_md.contains(required),
            "AGENTS.md missing required cross-platform/governance guardrail `{}`",
            required
        );
    }
}
