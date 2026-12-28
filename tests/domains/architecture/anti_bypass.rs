use super::boundary_matchers::strip_cfg_test_items;
use super::collect_rs_files;
use super::lexer::{tokenize_rust_source, CodeToken};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

const ALLOW_SUPPRESSION_ALLOWLIST: &[(&str, usize)] = &[("tests/suite.rs", 1)];

const EXPECTED_SUITE_ALLOW_LINE: &str =
    "#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]";

const UNSAFE_PROD_ALLOWLIST: &[(&str, usize)] = &[
    ("src/infra/process/unix.rs", 5),
    ("src/infra/process/windows.rs", 8),
];

const EXTERN_FFI_ALLOWLIST: &[(&str, usize)] = &[("src/infra/process/windows.rs", 1)];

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

pub fn count_extern_ffi_blocks(content: &str) -> usize {
    let stripped = strip_cfg_test_items(content);
    let tokens = tokenize_rust_source(&stripped).tokens;
    let mut count = 0usize;
    for i in 0..tokens.len() {
        if matches!(&tokens[i], CodeToken::Ident(id) if id == "extern")
            && matches!(tokens.get(i + 1), Some(CodeToken::Punct('{')))
        {
            count += 1;
        }
        if matches!(&tokens[i], CodeToken::Punct('#'))
            && matches!(tokens.get(i + 1), Some(CodeToken::Punct('[')))
            && matches!(tokens.get(i + 2), Some(CodeToken::Ident(id)) if id == "link")
        {
            count += 1;
        }
    }
    count / 2 + (count % 2)
}

fn verify_test_files_are_cfg_test_mounted(root: &Path) {
    let mut all_src = collect_rs_files(&root.join("src"));
    all_src.extend(collect_rs_files(&root.join("crates/frontal-core/src")));
    let mut all_contents: Vec<(String, String)> = Vec::new();
    for file in &all_src {
        let rel = file
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        all_contents.push((rel, fs::read_to_string(file).unwrap()));
    }
    for (rel, _) in &all_contents {
        if !rel.ends_with("_tests.rs") {
            continue;
        }
        let file_name = Path::new(rel).file_name().unwrap().to_str().unwrap();
        let mod_stem = file_name.trim_end_matches(".rs");
        let mut mounted_under_cfg_test = false;
        let mut mounted_in_prod = false;
        for (other_rel, content) in &all_contents {
            if other_rel == rel {
                continue;
            }
            let prod_stripped = strip_cfg_test_items(content);
            if prod_stripped.contains(&format!("mod {};", mod_stem))
                || prod_stripped.contains(file_name)
            {
                mounted_in_prod = true;
            }
            if content.contains(file_name) && !prod_stripped.contains(file_name) {
                mounted_under_cfg_test = true;
            }
        }
        assert!(
            mounted_under_cfg_test && !mounted_in_prod,
            "Test-only file '{}' must be mounted exclusively under #[cfg(test)]",
            rel
        );
    }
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
    let mut ffi_counts = BTreeMap::new();

    for dir in [
        "src",
        "tests",
        "crates/frontal-core/src",
        "crates/frontal-core/tests",
    ] {
        let dir_path = root.join(dir);
        if !dir_path.is_dir() {
            continue;
        }
        for file in collect_rs_files(&dir_path) {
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

            if (dir == "src" || dir == "crates/frontal-core/src") && !rel.ends_with("_tests.rs") {
                let u = count_unsafe_tokens(&content);
                if u > 0 {
                    unsafe_counts.insert(rel.clone(), u);
                }
                let ffi = count_extern_ffi_blocks(&content);
                if ffi > 0 {
                    ffi_counts.insert(rel, ffi);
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
    verify_count_ratchet("extern/link FFI", &ffi_counts, EXTERN_FFI_ALLOWLIST);

    let suite_src = fs::read_to_string(root.join("tests/suite.rs")).unwrap();
    let first_line = suite_src.lines().next().unwrap_or("").trim();
    assert_eq!(
        first_line, EXPECTED_SUITE_ALLOW_LINE,
        "tests/suite.rs line 1 allowlist must stay locked to exact test lints"
    );

    verify_test_files_are_cfg_test_mounted(root);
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
    assert_eq!(
        count_extern_ffi_blocks("#[link(name = \"kernel32\")] extern \"system\" { fn F(); }"),
        1
    );
    assert_eq!(count_extern_ffi_blocks("extern \"C\" { fn F(); }"), 1);
    assert_eq!(
        count_extern_ffi_blocks("let s = \"extern \\\"C\\\" {}\";"),
        0
    );
}
