use super::collect_rs_files;
use super::lexer::{tokenize_rust_source, CodeToken};
use std::fs;
use std::path::Path;

fn check_source_isolation(rel: &str, content: &str) -> Vec<String> {
    let parsed = tokenize_rust_source(content);
    let tokens = &parsed.tokens;
    let mut violations = Vec::new();

    let mut calls_app_new = false;
    let mut has_env_restore = false;
    let mut has_pgid_lock = false;

    for i in 0..tokens.len() {
        if let CodeToken::Ident(id) = &tokens[i] {
            if id == "EnvRestore" {
                has_env_restore = true;
            } else if id == "PGID_TEST_LOCK" {
                has_pgid_lock = true;
            }

            if (id == "set_var" || id == "remove_var")
                && matches!(tokens.get(i + 1), Some(CodeToken::Punct('(')))
                && !matches!(
                    i.checked_sub(1).and_then(|p| tokens.get(p)),
                    Some(CodeToken::Punct('.'))
                )
            {
                violations.push(format!(
                    "{}: forbidden raw env mutation `{}()` (use crate::common::EnvRestore)",
                    rel, id
                ));
            }

            if id == "EngineConfig"
                && matches!(tokens.get(i + 1), Some(CodeToken::DoubleColon))
                && matches!(tokens.get(i + 2), Some(CodeToken::Ident(m)) if m == "default")
            {
                violations.push(format!(
                    "{}: forbidden `EngineConfig::default()` (use EngineConfig::new_isolated())",
                    rel
                ));
            }

            if id == "App"
                && matches!(tokens.get(i + 1), Some(CodeToken::DoubleColon))
                && matches!(tokens.get(i + 2), Some(CodeToken::Ident(m)) if m == "new")
                && matches!(tokens.get(i + 3), Some(CodeToken::Punct('(')))
            {
                calls_app_new = true;
            }
        }
    }

    if calls_app_new && !(has_env_restore && has_pgid_lock) {
        violations.push(format!(
            "{}: `App::new()` without both EnvRestore and PGID_TEST_LOCK (prefer App::new_isolated())",
            rel
        ));
    }

    violations
}

#[test]
fn test_domains_enforce_raii_env_and_isolated_fixtures() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let domains_dir = root.join("tests").join("domains");
    let mut violations = Vec::new();

    for path in collect_rs_files(&domains_dir) {
        let rel = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let content = fs::read_to_string(&path).unwrap();
        violations.extend(check_source_isolation(&rel, &content));
    }

    assert!(
        violations.is_empty(),
        "Test isolation ratchet violations:\n{}",
        violations.join("\n")
    );
}

#[test]
fn test_isolation_matcher_catches_bypasses() {
    let raw_set = check_source_isolation("fake.rs", "fn t() { std::env::set_var(\"K\", \"V\"); }");
    assert_eq!(raw_set.len(), 1);

    let imported_remove = check_source_isolation(
        "fake.rs",
        "use std::env::remove_var; fn t() { remove_var(\"K\"); }",
    );
    assert_eq!(imported_remove.len(), 1);

    let default_cfg =
        check_source_isolation("fake.rs", "fn t() { let _ = EngineConfig::default(); }");
    assert_eq!(default_cfg.len(), 1);

    let unguarded_app = check_source_isolation("fake.rs", "fn t() { let _ = App::new(); }");
    assert_eq!(unguarded_app.len(), 1);

    let guarded_app = check_source_isolation(
        "fake.rs",
        "fn t() { let _g = PGID_TEST_LOCK.lock(); let _e = EnvRestore::set(\"X\", \"1\"); let _ = App::new(); }",
    );
    assert!(guarded_app.is_empty());

    let string_ignored = check_source_isolation(
        "fake.rs",
        "fn t() { let _s = \"std::env::set_var EngineConfig::default() App::new()\"; }",
    );
    assert!(string_ignored.is_empty());
}
