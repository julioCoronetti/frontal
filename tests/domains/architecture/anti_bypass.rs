use super::boundary_matchers::strip_cfg_test_items;
use super::collect_rs_files;
use super::lexer::{tokenize_rust_source, CodeToken};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

const ALLOW_SUPPRESSION_ALLOWLIST: &[(&str, usize)] = &[("tests/suite.rs", 1)];

const UNSAFE_PROD_ALLOWLIST: &[(&str, usize)] = &[
    ("src/infra/engine/process/unix.rs", 5),
    ("src/infra/engine/process/windows.rs", 8),
];

pub fn count_lint_suppressions(content: &str) -> usize {
    let tokens = tokenize_rust_source(content).tokens;
    let mut count = 0usize;
    let mut i = 0usize;
    while i < tokens.len() {
        if matches!(tokens[i], CodeToken::Punct('#')) {
            let mut j = i + 1;
            if matches!(tokens.get(j), Some(CodeToken::Punct('!'))) {
                j += 1;
            }
            if matches!(tokens.get(j), Some(CodeToken::Punct('['))) {
                let mut depth = 1usize;
                let mut k = j + 1;
                let mut has_suppression = false;
                while k < tokens.len() && depth > 0 {
                    match &tokens[k] {
                        CodeToken::Punct('[') => depth += 1,
                        CodeToken::Punct(']') => depth -= 1,
                        CodeToken::Ident(id)
                            if (id == "allow" || id == "expect")
                                && matches!(tokens.get(k + 1), Some(CodeToken::Punct('('))) =>
                        {
                            has_suppression = true;
                        }
                        _ => {}
                    }
                    k += 1;
                }
                if has_suppression {
                    count += 1;
                }
                i = k;
                continue;
            }
        }
        i += 1;
    }
    count
}

pub fn count_unsafe_tokens(content: &str) -> usize {
    let stripped = strip_cfg_test_items(content);
    tokenize_rust_source(&stripped)
        .tokens
        .iter()
        .filter(|t| matches!(t, CodeToken::Ident(id) if id == "unsafe"))
        .count()
}

fn verify_count_ratchet(
    label: &str,
    observed: &BTreeMap<String, usize>,
    allowlist: &[(&str, usize)],
) {
    let expected: BTreeMap<String, usize> = allowlist
        .iter()
        .map(|(k, v)| ((*k).to_string(), *v))
        .collect();

    let mut errors = Vec::new();
    for (path, count) in observed {
        match expected.get(path) {
            None => errors.push(format!("Unapproved {}: {} (count={})", label, path, count)),
            Some(allowed) if count > allowed => errors.push(format!(
                "{} count grew in {}: observed {}, allowed {}",
                label, path, count, allowed
            )),
            Some(allowed) if count < allowed => errors.push(format!(
                "Stale {} allowlist in {}: observed {}, allowed {} (tighten allowlist)",
                label, path, count, allowed
            )),
            _ => {}
        }
    }
    for path in expected.keys() {
        if !observed.contains_key(path) {
            errors.push(format!(
                "Stale {} allowlist entry (0 observed, remove): {}",
                label, path
            ));
        }
    }

    assert!(
        errors.is_empty(),
        "Anti-bypass ratchet ({}) failed:\n{}",
        label,
        errors.join("\n")
    );
}

#[test]
fn test_anti_bypass_lint_suppressions_and_unsafe_ratchet() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut allow_counts = BTreeMap::new();
    let mut unsafe_counts = BTreeMap::new();

    for dir in ["src", "tests"] {
        for file in collect_rs_files(&root.join(dir)) {
            let rel = file
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let content = fs::read_to_string(&file).unwrap();

            let sup = count_lint_suppressions(&content);
            if sup > 0 {
                allow_counts.insert(rel.clone(), sup);
            }

            if dir == "src" && !rel.ends_with("_tests.rs") {
                let u = count_unsafe_tokens(&content);
                if u > 0 {
                    unsafe_counts.insert(rel, u);
                }
            }
        }
    }

    verify_count_ratchet(
        "#[allow]/#[expect]",
        &allow_counts,
        ALLOW_SUPPRESSION_ALLOWLIST,
    );
    verify_count_ratchet("unsafe", &unsafe_counts, UNSAFE_PROD_ALLOWLIST);
}

#[test]
fn test_anti_bypass_scanner_adversarial_matrix() {
    assert_eq!(count_lint_suppressions("#[allow(dead_code)]\nfn f() {}"), 1);
    assert_eq!(
        count_lint_suppressions("#![allow(clippy::unwrap_used)]\nfn f() {}"),
        1
    );
    assert_eq!(
        count_lint_suppressions("#[expect(clippy::too_many_arguments)]\nfn f() {}"),
        1
    );
    assert_eq!(
        count_lint_suppressions("#[cfg_attr(all(), allow(unused_variables))]\nfn f() {}"),
        1
    );
    assert_eq!(
        count_lint_suppressions("let s = \"#[allow(dead_code)]\";"),
        0
    );
    assert_eq!(count_unsafe_tokens("fn f() { unsafe { do_it(); } }"), 1);
    assert_eq!(
        count_unsafe_tokens("fn f() { let s = \"unsafe { do_it(); }\"; }"),
        0
    );
    assert_eq!(
        count_unsafe_tokens(
            "fn f() {}\n#[cfg(test)]\nmod tests {\n    fn t() { unsafe { do_it(); } }\n}"
        ),
        0
    );
}
