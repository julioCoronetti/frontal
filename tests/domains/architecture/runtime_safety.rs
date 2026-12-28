use super::boundary_matchers::strip_cfg_test_items;
use super::collect_rs_files;
use super::lexer::{has_ident, has_path_or_grouped_use, tokenize_rust_source, CodeToken};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

const INFRA_THREAD_SLEEP_ALLOWLIST: &[&str] = &[
    "src/infra/clipboard/platform.rs",
    "src/infra/transport/opencode.rs",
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
            let mut j = i + 1;
            let mut has_deref = false;
            let mut has_tab = false;
            let mut depth = 0usize;
            let mut saw_brace = false;
            while j < tokens.len() {
                match &tokens[j] {
                    CodeToken::Ident(id) if id == "Deref" || id == "DerefMut" => has_deref = true,
                    CodeToken::Ident(id) if id == "TabState" => has_tab = true,
                    CodeToken::Punct('{') => {
                        depth += 1;
                        saw_brace = true;
                    }
                    CodeToken::Punct('}') => {
                        depth = depth.saturating_sub(1);
                        if saw_brace && depth == 0 {
                            break;
                        }
                    }
                    CodeToken::Punct(';') if !saw_brace => break,
                    _ => {}
                }
                j += 1;
            }
            if has_deref && has_tab {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn has_process_group_primitive(tokens: &[CodeToken]) -> bool {
    const PRIMITIVES: &[&str] = &[
        "killpg",
        "setpgid",
        "prctl",
        "PR_SET_PDEATHSIG",
        "process_group",
        "pre_exec",
        "CreateJobObjectW",
        "SetInformationJobObject",
        "AssignProcessToJobObject",
        "TerminateJobObject",
        "DuplicateHandle",
        "OpenProcess",
        "TerminateProcess",
        "CloseHandle",
        "CREATE_NEW_PROCESS_GROUP",
        "creation_flags",
    ];
    PRIMITIVES.iter().any(|p| has_ident(tokens, p))
}

fn collect_command_aliases(tokens: &[CodeToken]) -> BTreeSet<String> {
    let mut aliases = BTreeSet::from(["Command".to_string()]);
    for w in tokens.windows(3) {
        if let (CodeToken::Ident(src), CodeToken::Ident(as_kw), CodeToken::Ident(alias)) =
            (&w[0], &w[1], &w[2])
        {
            if src == "Command" && as_kw == "as" && alias != "_" {
                aliases.insert(alias.clone());
            }
        }
    }
    aliases
}

fn has_raw_subprocess_spawn(tokens: &[CodeToken]) -> bool {
    let aliases = collect_command_aliases(tokens);
    let uses_command = tokens
        .iter()
        .any(|t| matches!(t, CodeToken::Ident(id) if aliases.contains(id)));
    if !uses_command {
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

fn extract_select_blocks(tokens: &[CodeToken]) -> Vec<Vec<CodeToken>> {
    let mut blocks = Vec::new();
    let mut i = 0usize;
    while i + 4 < tokens.len() {
        let is_select = matches!(&tokens[i], CodeToken::Ident(a) if a == "tokio")
            && matches!(tokens.get(i + 1), Some(CodeToken::DoubleColon))
            && matches!(&tokens[i + 2], CodeToken::Ident(b) if b == "select")
            && matches!(tokens.get(i + 3), Some(CodeToken::Punct('!')))
            && matches!(tokens.get(i + 4), Some(CodeToken::Punct('{')));
        if is_select {
            let mut depth = 1usize;
            let mut j = i + 5;
            while j < tokens.len() && depth > 0 {
                match tokens[j] {
                    CodeToken::Punct('{') => depth += 1,
                    CodeToken::Punct('}') => depth -= 1,
                    _ => {}
                }
                j += 1;
            }
            blocks.push(tokens[i + 5..j.saturating_sub(1)].to_vec());
            i = j;
            continue;
        }
        i += 1;
    }
    blocks
}

#[test]
fn test_runtime_safety_anti_pattern_ratchets() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut violations = Vec::new();
    let mut observed_infra_sleeps = BTreeSet::new();

    let mut files = collect_rs_files(&root.join("src"));
    files.extend(collect_rs_files(&root.join("crates/frontal-core/src")));
    for file in files {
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

        if has_process_group_primitive(&tokens) && !rel.starts_with("src/infra/process/") {
            violations.push(format!(
                "{}: OS process-group/Job primitives must be centralized in src/infra/process/",
                rel
            ));
        }

        if has_raw_subprocess_spawn(&tokens) && !rel.starts_with("src/infra/process/") {
            violations.push(format!(
                "{}: raw Command .spawn()/.output()/.status() forbidden outside src/infra/process/ (use spawn_*_isolated)",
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

    let select_blocks = extract_select_blocks(&ui_mod_tokens);
    if select_blocks.is_empty() {
        violations.push("src/ui/mod.rs: missing tokio::select! event loop block".to_string());
    } else {
        for select_tokens in select_blocks {
            for banned in [
                "spawn_engine",
                "hydrate_session_blocking",
                "shutdown_all",
                "flush_with_timeout",
                "read_system_clipboard_media_or_text",
                "drain_pgid_reaper",
                "kill_registered_subprocesses",
                "config_store",
            ] {
                if has_ident(&select_tokens, banned) {
                    violations.push(format!(
                        "src/ui/mod.rs: blocking lifecycle call '{}' forbidden inside tokio::select!",
                        banned
                    ));
                }
            }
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

    let deref_toks = tokenize_rust_source(
        "impl<A, B, C, D> std::ops::Deref for Wrapper<A, B, C, D> { type Target = TabState; }",
    )
    .tokens;
    assert!(has_deref_impl_for_tab_state(&deref_toks));

    for prim in [
        "fn f() { libc::killpg(p, 9); }",
        "fn f() { TerminateJobObject(j, 1); }",
        "fn f() { OpenProcess(1, 0, pid); }",
        "fn f() { cmd.creation_flags(0); }",
        "fn f() { libc::prctl(1, 15); }",
    ] {
        assert!(has_process_group_primitive(
            &tokenize_rust_source(prim).tokens
        ));
    }

    let raw_spawn_toks =
        tokenize_rust_source("fn f() { let _ = std::process::Command::new(\"ls\").spawn(); }")
            .tokens;
    assert!(has_raw_subprocess_spawn(&raw_spawn_toks));

    let aliased_spawn_toks = tokenize_rust_source(
        "use std::process::Command as Cmd; fn f() { let _ = Cmd::new(\"ls\").spawn(); }",
    )
    .tokens;
    assert!(has_raw_subprocess_spawn(&aliased_spawn_toks));

    let isolated_spawn_toks = tokenize_rust_source(
        "fn f() { let mut cmd = Command::new(\"ls\"); spawn_std_isolated(&mut cmd); }",
    )
    .tokens;
    assert!(!has_raw_subprocess_spawn(&isolated_spawn_toks));

    let select_with_brace_lit = tokenize_rust_source(
        "fn f() { tokio::select! { _ = a => { let _ = \"}\"; spawn_engine(); } } }",
    )
    .tokens;
    let blocks = extract_select_blocks(&select_with_brace_lit);
    assert_eq!(blocks.len(), 1);
    assert!(has_ident(&blocks[0], "spawn_engine"));
}
