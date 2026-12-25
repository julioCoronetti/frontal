use super::boundary_matchers::strip_cfg_test_items;
use super::collect_rs_files;
use super::lexer::{tokenize_rust_source, CodeToken};
use frontal::ui::commands_registry::COMMANDS;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

pub(super) fn collect_canonical_markdown_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for top in ["README.md", "AGENTS.md", "ARCHITECTURE.md"] {
        let p = root.join(top);
        assert!(p.is_file(), "Missing canonical root markdown file: {}", top);
        files.push(p);
    }
    for rel_dir in ["docs/wiki", ".agents/docs"] {
        let dir = root.join(rel_dir);
        assert!(
            dir.is_dir(),
            "Missing canonical markdown directory: {}",
            rel_dir
        );
        let entries =
            fs::read_dir(&dir).unwrap_or_else(|e| panic!("Failed to read {}: {}", rel_dir, e));
        let mut found = 0usize;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) == Some("md") {
                files.push(path);
                found += 1;
            }
        }
        assert!(
            found > 0,
            "Canonical markdown directory {} must contain at least one .md file",
            rel_dir
        );
    }
    let skills_dir = root.join(".agents").join("skills");
    assert!(
        skills_dir.is_dir(),
        "Missing canonical skills directory: .agents/skills"
    );
    let mut skills_found = 0usize;
    for entry in fs::read_dir(&skills_dir)
        .expect("Failed to read .agents/skills")
        .flatten()
    {
        let skill_md = entry.path().join("SKILL.md");
        if skill_md.is_file() {
            files.push(skill_md);
            skills_found += 1;
        }
    }
    assert!(
        skills_found > 0,
        "Canonical .agents/skills directory must contain at least one SKILL.md"
    );
    files.sort();
    files
}

fn extract_backtick_tokens(markdown: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut in_fence = false;
    for (idx, line) in markdown.lines().enumerate() {
        if line.trim_start().starts_with("```") {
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

fn strip_inline_backticks(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_code = false;
    for ch in line.chars() {
        if ch == '`' {
            in_code = !in_code;
        } else if !in_code {
            out.push(ch);
        }
    }
    out
}

fn extract_relative_markdown_links(markdown: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut in_fence = false;
    for (idx, line) in markdown.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let cleaned = strip_inline_backticks(line);
        let bytes = cleaned.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b']' && i + 1 < bytes.len() && bytes[i + 1] == b'(' {
                let start = i + 2;
                if let Some(close_rel) = cleaned[start..].find(')') {
                    let raw = cleaned[start..start + close_rel].trim();
                    let target = raw
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .trim_matches(|c| c == '<' || c == '>');
                    if !target.is_empty()
                        && !target.starts_with('#')
                        && !target.starts_with("http://")
                        && !target.starts_with("https://")
                        && !target.starts_with("mailto:")
                    {
                        let without_frag = target.split('#').next().unwrap_or("");
                        let without_query = without_frag.split('?').next().unwrap_or("");
                        if !without_query.is_empty() {
                            out.push((idx + 1, without_query.to_string()));
                        }
                    }
                    i = start + close_rel + 1;
                    continue;
                }
            }
            i += 1;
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

fn extract_leading_path_token(raw: &str) -> Option<&str> {
    for part in raw.split_whitespace() {
        let trimmed = part.trim_matches(|c| c == '\'' || c == '"');
        if trimmed == "bash" || trimmed == "sh" {
            continue;
        }
        if !trimmed.starts_with('.') && !trimmed.starts_with('/') && trimmed.contains('=') {
            continue;
        }
        return Some(trimmed);
    }
    None
}

fn is_repo_path_token(token: &str) -> bool {
    let prefixes = [
        "src/",
        "tests/",
        ".agents/",
        ".github/",
        ".githooks/",
        "docs/",
    ];
    prefixes.iter().any(|p| token.starts_with(p))
        && !token.contains('*')
        && !token.contains('<')
        && !token.contains('>')
        && !token.contains("..")
        && !token.contains('(')
        && !token.contains(')')
        && !token.contains('[')
        && !token.contains(']')
}

#[test]
fn test_markdown_backtick_paths_and_relative_links_exist() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut missing = Vec::new();

    for md_path in collect_canonical_markdown_files(root) {
        let rel_md = md_path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let content = fs::read_to_string(&md_path).unwrap();
        let md_dir = md_path.parent().unwrap();

        for (line_no, raw_token) in extract_backtick_tokens(&content) {
            let Some(lead) = extract_leading_path_token(&raw_token) else {
                continue;
            };
            if !is_repo_path_token(lead) {
                continue;
            }
            let cleaned = strip_line_suffix(lead).trim_end_matches('/');
            for candidate in expand_brace_path(cleaned) {
                if !root.join(&candidate).exists() {
                    missing.push(format!(
                        "{}:{}: missing backtick path `{}`",
                        rel_md, line_no, candidate
                    ));
                }
            }
        }

        for (line_no, target) in extract_relative_markdown_links(&content) {
            if !md_dir.join(&target).exists() {
                missing.push(format!(
                    "{}:{}: broken relative link `{}`",
                    rel_md, line_no, target
                ));
            }
        }
    }

    assert!(
        missing.is_empty(),
        "Documentation path or relative link drift detected:\n{}",
        missing.join("\n")
    );
}

#[test]
fn test_markdown_code_symbols_and_no_removed_identifiers() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut prod_idents = HashSet::new();
    for file in collect_rs_files(&root.join("src")) {
        let name = file.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if name.ends_with("_tests.rs") {
            continue;
        }
        let raw = fs::read_to_string(&file).unwrap();
        let stripped = strip_cfg_test_items(&raw);
        let parsed = tokenize_rust_source(&stripped);
        for tok in parsed.tokens {
            if let CodeToken::Ident(id) = tok {
                prod_idents.insert(id);
            }
        }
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
        "unwrap_windows_cmd_exe_shim",
        "CommandRegistry",
    ] {
        assert!(
            prod_idents.contains(required_sym),
            "Documented canonical symbol `{}` missing from production src/",
            required_sym
        );
    }

    let banned_stale_symbols = [
        "process::signal_pgid",
        "offline_summary",
        "wiki_sync.sh commit",
    ];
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
        for (idx, line) in content.lines().enumerate() {
            if line.contains(".wiki/") {
                let lower = line.to_ascii_lowercase();
                let is_negation = lower.contains("never") && lower.contains("manual");
                if !is_negation {
                    stale_hits.push(format!(
                        "{}:{}: stale operational `.wiki/` reference",
                        rel_md,
                        idx + 1
                    ));
                }
            }
        }
    }

    assert!(
        stale_hits.is_empty(),
        "Stale removed symbols or .wiki/ references found in documentation:\n{}",
        stale_hits.join("\n")
    );
}

#[test]
fn test_markdown_slash_commands_match_registry() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut valid: HashSet<&'static str> = HashSet::from(["/command"]);
    for def in COMMANDS {
        if let Some(s) = def.slash {
            valid.insert(s);
        }
        if let Some(a) = def.alias {
            valid.insert(a);
        }
    }

    let mut invalid = Vec::new();
    for md_path in collect_canonical_markdown_files(root) {
        let rel_md = md_path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let content = fs::read_to_string(&md_path).unwrap();
        for (line_no, raw_token) in extract_backtick_tokens(&content) {
            let word = raw_token.split_whitespace().next().unwrap_or("");
            if word.starts_with('/')
                && word.len() > 1
                && !word[1..].contains('/')
                && word[1..]
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                && !valid.contains(word)
            {
                invalid.push(format!(
                    "{}:{}: unknown slash command `{}` not in CommandRegistry",
                    rel_md, line_no, word
                ));
            }
        }
    }

    assert!(
        invalid.is_empty(),
        "Documented slash commands missing from CommandRegistry:\n{}",
        invalid.join("\n")
    );
}
