use super::boundary_matchers::strip_cfg_test_items;
use super::collect_rs_files;
use super::lexer::{has_ident, has_path_or_grouped_use, tokenize_rust_source, CodeToken};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

const INFRA_THREAD_SLEEP_ALLOWLIST: &[&str] = &[
    "src/infra/clipboard/platform.rs",
    "src/infra/transport/opencode.rs",
    "src/infra/usage/cli.rs",
];

fn has_thread_sleep(tokens: &[CodeToken]) -> bool {
    has_path_or_grouped_use(tokens, "thread", "sleep")
}

fn has_mem_swap_or_replace(tokens: &[CodeToken]) -> bool {
    has_path_or_grouped_use(tokens, "mem", "swap")
        || has_path_or_grouped_use(tokens, "mem", "replace")
}

fn has_deref_impl_for_tab_state(tokens: &[CodeToken]) -> bool {
    let mut i = 0usize;
    while i < tokens.len() {
        if matches!(&tokens[i], CodeToken::Ident(id) if id == "impl") {
            let window_end = (i + 16).min(tokens.len());
            let slice = &tokens[i..window_end];
            let has_deref = slice
                .iter()
                .any(|t| matches!(t, CodeToken::Ident(id) if id == "Deref" || id == "DerefMut"));
            let has_tab = slice
                .iter()
                .any(|t| matches!(t, CodeToken::Ident(id) if id == "TabState"));
            if has_deref && has_tab {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn has_process_group_primitive(tokens: &[CodeToken]) -> bool {
    has_ident(tokens, "killpg")
        || has_ident(tokens, "setpgid")
        || has_ident(tokens, "PR_SET_PDEATHSIG")
        || has_ident(tokens, "CreateJobObjectW")
        || has_ident(tokens, "AssignProcessToJobObject")
        || has_ident(tokens, "TerminateJobObject")
}

fn has_raw_subprocess_spawn(tokens: &[CodeToken]) -> bool {
    if !has_ident(tokens, "Command") {
        return false;
    }
    tokens.windows(3).any(|w| {
        matches!(
            (&w[0], &w[1], &w[2]),
            (
                CodeToken::Punct('.'),
                CodeToken::Ident(method),
                CodeToken::Punct('(')
            ) if matches!(method.as_str(), "spawn" | "output" | "status")
        )
    })
}

fn extract_select_block(source: &str) -> Option<&str> {
    let start = source.find("tokio::select!")?;
    let brace_rel = source[start..].find('{')?;
    let mut i = start + brace_rel;
    let bytes = source.as_bytes();
    let mut depth = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(&source[start..=i]);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

#[test]
fn test_runtime_safety_anti_pattern_ratchets() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut violations = Vec::new();
    let mut observed_infra_sleeps = BTreeSet::new();

    for file in collect_rs_files(&root.join("src")) {
        let rel = file
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if rel.ends_with("_tests.rs") {
            continue;
        }
        let content = fs::read_to_string(&file).unwrap();
        let stripped = strip_cfg_test_items(&content);
        let tokens = tokenize_rust_source(&stripped).tokens;

        if has_thread_sleep(&tokens) {
            if rel.starts_with("src/infra/") {
                observed_infra_sleeps.insert(rel.clone());
            } else {
                violations.push(format!(
                    "{}: blocking thread::sleep forbidden outside infra allowlist",
                    rel
                ));
            }
        }

        if has_process_group_primitive(&tokens) && !rel.starts_with("src/infra/engine/process/") {
            violations.push(format!(
                "{}: killpg/setpgid/PR_SET_PDEATHSIG must be centralized in src/infra/engine/process/",
                rel
            ));
        }

        if has_raw_subprocess_spawn(&tokens) && !rel.starts_with("src/infra/engine/process/") {
            violations.push(format!(
                "{}: raw Command .spawn()/.output()/.status() forbidden outside src/infra/engine/process/ (use spawn_*_isolated)",
                rel
            ));
        }

        if rel.starts_with("src/ui/") && has_mem_swap_or_replace(&tokens) {
            violations.push(format!(
                "{}: std::mem::swap/replace forbidden in src/ui/ (preserve TabState single source of truth)",
                rel
            ));
        }

        if has_deref_impl_for_tab_state(&tokens) {
            violations.push(format!(
                "{}: implicit Deref/DerefMut for TabState is forbidden",
                rel
            ));
        }
    }

    let allowed_sleeps: BTreeSet<String> = INFRA_THREAD_SLEEP_ALLOWLIST
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    for path in observed_infra_sleeps.difference(&allowed_sleeps) {
        violations.push(format!("{}: unapproved thread::sleep in src/infra/", path));
    }
    for path in allowed_sleeps.difference(&observed_infra_sleeps) {
        violations.push(format!(
            "{}: stale INFRA_THREAD_SLEEP_ALLOWLIST entry (remove)",
            path
        ));
    }

    let ui_mod = fs::read_to_string(root.join("src/ui/mod.rs")).unwrap();
    let ui_mod_tokens = tokenize_rust_source(&strip_cfg_test_items(&ui_mod)).tokens;
    if !has_ident(&ui_mod_tokens, "active_op_token") || !has_ident(&ui_mod_tokens, "generation_id")
    {
        violations.push(
            "src/ui/mod.rs: missing active_op_token / generation_id monotonic guards for async UI tasks"
                .to_string(),
        );
    }

    match extract_select_block(&ui_mod) {
        Some(select_block) => {
            let select_tokens = tokenize_rust_source(select_block).tokens;
            for banned in ["spawn_engine", "hydrate_session_blocking", "shutdown_all"] {
                if has_ident(&select_tokens, banned) {
                    violations.push(format!(
                        "src/ui/mod.rs: blocking lifecycle call '{}' forbidden inside tokio::select!",
                        banned
                    ));
                }
            }
        }
        None => {
            violations.push("src/ui/mod.rs: missing tokio::select! event loop block".to_string());
        }
    }

    assert!(
        violations.is_empty(),
        "Runtime safety anti-pattern ratchet failed:\n{}",
        violations.join("\n")
    );
}

#[test]
fn test_runtime_safety_matchers_adversarial() {
    let sleep_toks = tokenize_rust_source("fn f() { std::thread::sleep(d); }").tokens;
    assert!(has_thread_sleep(&sleep_toks));

    let swap_toks = tokenize_rust_source("fn f() { std::mem::swap(&mut a, &mut b); }").tokens;
    assert!(has_mem_swap_or_replace(&swap_toks));

    let deref_toks = tokenize_rust_source("impl Deref for App { type Target = TabState; }").tokens;
    assert!(has_deref_impl_for_tab_state(&deref_toks));

    let pgid_toks = tokenize_rust_source("fn f() { libc::killpg(p, 9); }").tokens;
    assert!(has_process_group_primitive(&pgid_toks));

    let raw_spawn_toks =
        tokenize_rust_source("fn f() { let _ = std::process::Command::new(\"ls\").spawn(); }")
            .tokens;
    assert!(has_raw_subprocess_spawn(&raw_spawn_toks));

    let isolated_spawn_toks = tokenize_rust_source(
        "fn f() { let mut cmd = Command::new(\"ls\"); spawn_std_isolated(&mut cmd); }",
    )
    .tokens;
    assert!(!has_raw_subprocess_spawn(&isolated_spawn_toks));
}
