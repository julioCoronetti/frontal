use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

const ALLOWED_DEPENDENCIES: &[&str] = &[
    "arboard",
    "bytes",
    "crossterm",
    "futures-util",
    "libc",
    "pulldown-cmark",
    "ratatui",
    "ropey",
    "rusqlite",
    "serde",
    "serde_json",
    "syntect",
    "tokio",
    "tokio-util",
];

const REQUIRED_RUST_DENY_LINTS: &[&str] = &["unsafe_op_in_unsafe_fn", "unused_must_use"];

const REQUIRED_CLIPPY_DENY_LINTS: &[&str] = &[
    "await_holding_lock",
    "dbg_macro",
    "expect_used",
    "mem_forget",
    "panic",
    "todo",
    "unimplemented",
    "unwrap_used",
];

fn parse_toml_sections(content: &str) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut sections: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut current = String::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            current = line[1..line.len() - 1].trim().to_string();
            sections.entry(current.clone()).or_default();
            continue;
        }
        if let Some((key, val)) = line.split_once('=') {
            sections
                .entry(current.clone())
                .or_default()
                .insert(key.trim().to_string(), val.trim().to_string());
        }
    }
    sections
}

#[test]
fn test_cargo_dependencies_and_lint_governance() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let manifest = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    let sections = parse_toml_sections(&manifest);

    let deps: BTreeSet<&str> = sections
        .get("dependencies")
        .map(|m| m.keys().map(String::as_str).collect())
        .unwrap_or_default();
    let allowed: BTreeSet<&str> = ALLOWED_DEPENDENCIES.iter().copied().collect();

    let unauthorized: Vec<&str> = deps.difference(&allowed).copied().collect();
    let stale: Vec<&str> = allowed.difference(&deps).copied().collect();
    assert!(
        unauthorized.is_empty() && stale.is_empty(),
        "Cargo.toml [dependencies] governance ratchet failed.\nUnauthorized: {:?}\nRemoved/stale allowlist entries: {:?}",
        unauthorized,
        stale
    );

    assert!(
        sections
            .get("dev-dependencies")
            .is_none_or(|m| m.is_empty()),
        "Cargo.toml [dev-dependencies] must remain empty without explicit authorization"
    );
    assert!(
        sections
            .get("build-dependencies")
            .is_none_or(|m| m.is_empty()),
        "Cargo.toml [build-dependencies] must remain empty without explicit authorization"
    );

    let rust_lints = sections
        .get("lints.rust")
        .expect("Cargo.toml must declare [lints.rust]");
    for lint in REQUIRED_RUST_DENY_LINTS {
        assert_eq!(
            rust_lints.get(*lint).map(String::as_str),
            Some("\"deny\""),
            "Cargo.toml [lints.rust] must deny {}",
            lint
        );
    }

    let clippy_lints = sections
        .get("lints.clippy")
        .expect("Cargo.toml must declare [lints.clippy]");
    for lint in REQUIRED_CLIPPY_DENY_LINTS {
        assert_eq!(
            clippy_lints.get(*lint).map(String::as_str),
            Some("\"deny\""),
            "Cargo.toml [lints.clippy] must deny {}",
            lint
        );
    }

    assert!(
        root.join("clippy.toml").is_file(),
        "clippy.toml must exist at repository root"
    );
    assert!(
        root.join("rustfmt.toml").is_file(),
        "rustfmt.toml must exist at repository root"
    );
}
