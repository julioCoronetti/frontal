use super::collect_rs_files;
use std::fs;
use std::path::{Path, PathBuf};

pub(super) fn collect_canonical_markdown_files(root: &Path) -> Vec<PathBuf> {
    let mut files = vec![
        root.join("README.md"),
        root.join("AGENTS.md"),
        root.join("ARCHITECTURE.md"),
    ];
    for dir in [
        root.join("docs").join("wiki"),
        root.join(".agents").join("docs"),
    ] {
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) == Some("md") {
                    files.push(path);
                }
            }
        }
    }
    let skills_dir = root.join(".agents").join("skills");
    if let Ok(entries) = fs::read_dir(&skills_dir) {
        for entry in entries.flatten() {
            let skill_md = entry.path().join("SKILL.md");
            if skill_md.is_file() {
                files.push(skill_md);
            }
        }
    }
    files.sort();
    files
}

fn extract_backtick_tokens(markdown: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut in_fence = false;
    for (idx, line) in markdown.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let mut rest = line;
        while let Some(start) = rest.find('`') {
            let after = &rest[start + 1..];
            let Some(end) = after.find('`') else {
                break;
            };
            let token = after[..end].trim();
            if !token.is_empty() {
                out.push((idx + 1, token.to_string()));
            }
            rest = &after[end + 1..];
        }
    }
    out
}

fn expand_brace_path(raw: &str) -> Vec<String> {
    let Some(open) = raw.find('{') else {
        return vec![raw.to_string()];
    };
    let Some(close_rel) = raw[open + 1..].find('}') else {
        return vec![raw.to_string()];
    };
    let close = open + 1 + close_rel;
    let prefix = &raw[..open];
    let suffix = &raw[close + 1..];
    raw[open + 1..close]
        .split(',')
        .map(|part| format!("{}{}{}", prefix, part.trim(), suffix))
        .collect()
}

fn strip_line_suffix(token: &str) -> &str {
    if let Some((head, tail)) = token.rsplit_once(':') {
        if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit() || c == '-') {
            return head;
        }
    }
    token
}

fn is_repo_path_token(token: &str) -> bool {
    let prefixes = ["src/", "tests/", ".agents/", ".github/", "docs/"];
    prefixes.iter().any(|p| token.starts_with(p))
        && !token.contains('*')
        && !token.contains('<')
        && !token.contains('>')
        && !token.contains(' ')
        && !token.contains("..")
}

#[test]
fn test_markdown_backtick_paths_exist() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut missing = Vec::new();

    for md_path in collect_canonical_markdown_files(root) {
        let rel_md = md_path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let content = fs::read_to_string(&md_path).unwrap();
        for (line_no, raw_token) in extract_backtick_tokens(&content) {
            if !is_repo_path_token(&raw_token) {
                continue;
            }
            let cleaned = strip_line_suffix(&raw_token).trim_end_matches('/');
            for candidate in expand_brace_path(cleaned) {
                if !root.join(&candidate).exists() {
                    missing.push(format!(
                        "{}:{}: missing path `{}`",
                        rel_md, line_no, candidate
                    ));
                }
            }
        }
    }

    assert!(
        missing.is_empty(),
        "Documentation path drift detected:\n{}",
        missing.join("\n")
    );
}

#[test]
fn test_markdown_code_symbols_and_no_removed_identifiers() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut all_src = String::new();
    for file in collect_rs_files(&root.join("src")) {
        all_src.push_str(&fs::read_to_string(file).unwrap());
        all_src.push('\n');
    }

    for required_sym in [
        "TerminalGuard",
        "draw_frame",
        "signal_process_group",
        "ProcessGroupGuard",
        "BackendRegistry",
        "TabState",
        "apply_stream_event",
        "home_dir",
        "resolve_executable",
    ] {
        assert!(
            all_src.contains(required_sym),
            "Documented canonical symbol `{}` missing from src/",
            required_sym
        );
    }

    let banned_stale_symbols = ["process::signal_pgid", "offline_summary"];
    let mut stale_hits = Vec::new();
    for md_path in collect_canonical_markdown_files(root) {
        let rel_md = md_path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let content = fs::read_to_string(&md_path).unwrap();
        for sym in banned_stale_symbols {
            if content.contains(sym) {
                stale_hits.push(format!("{}: stale removed symbol `{}`", rel_md, sym));
            }
        }
    }

    assert!(
        stale_hits.is_empty(),
        "Stale removed symbols found in documentation:\n{}",
        stale_hits.join("\n")
    );
}

#[test]
fn test_config_and_cross_platform_parity() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));

    let gitattributes = fs::read_to_string(root.join(".gitattributes"))
        .expect(".gitattributes must exist at repository root");
    for rule in [
        "*.rs text eol=lf",
        "*.sh text eol=lf",
        "*.py text eol=lf",
        "*.toml text eol=lf",
        "*.md text eol=lf",
        "*.yml text eol=lf",
        "*.json text eol=lf",
    ] {
        assert!(
            gitattributes.contains(rule),
            ".gitattributes missing required LF rule: {}",
            rule
        );
    }

    let gitignore = fs::read_to_string(root.join(".gitignore")).unwrap();
    for rule in ["__pycache__/", "*.py[cod]", "target/", ".wiki/"] {
        assert!(
            gitignore.contains(rule),
            ".gitignore missing required entry: {}",
            rule
        );
    }

    let ci_yml = fs::read_to_string(root.join(".github/workflows/ci.yml")).unwrap();
    let deny_toml = fs::read_to_string(root.join("deny.toml")).unwrap();
    if ci_yml.contains("ubuntu-latest") {
        assert!(
            deny_toml.contains("x86_64-unknown-linux-gnu"),
            "deny.toml must include x86_64-unknown-linux-gnu matching ci.yml"
        );
    }
    if ci_yml.contains("windows-latest") {
        assert!(
            deny_toml.contains("x86_64-pc-windows-msvc"),
            "deny.toml must include x86_64-pc-windows-msvc matching ci.yml"
        );
    }

    let hook_state = fs::read_to_string(root.join(".agents/hooks/_state.py")).unwrap();
    assert!(
        !hook_state.contains("\"/tmp/"),
        ".agents/hooks/_state.py must not hardcode /tmp/ (use tempfile.gettempdir())"
    );
    assert!(
        hook_state.contains("tempfile.gettempdir()"),
        ".agents/hooks/_state.py must use tempfile.gettempdir()"
    );

    for sh_rel in [
        ".agents/hooks/pre_tool_use.sh",
        ".agents/hooks/post_tool_use.sh",
        ".agents/hooks/session_start.sh",
        ".agents/hooks/stop_cleanup.sh",
        ".agents/scripts/sync_generated.sh",
        ".agents/scripts/health_metrics.sh",
        ".agents/skills/frontal-quality-gate/scripts/quality_gate.sh",
    ] {
        let content = fs::read_to_string(root.join(sh_rel)).unwrap();
        assert!(
            content.contains("PYTHON_BIN"),
            "{} must resolve Python via PYTHON_BIN fallback for Windows compatibility",
            sh_rel
        );
    }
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
