use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

const ALLOWED_DEPENDENCIES: &[&str] = &[
    "arboard",
    "bytes",
    "crossterm",
    "frontal-core",
    "futures-util",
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

const ALLOWED_CORE_DEPENDENCIES: &[&str] = &["serde", "serde_json"];

const ALLOWED_UNIX_DEPENDENCIES: &[&str] = &["libc"];

const ALLOWED_DEV_DEPENDENCIES: &[&str] = &["loom", "proptest"];

const ALLOWED_CARGO_SECTIONS: &[&str] = &[
    "workspace",
    "workspace.package",
    "workspace.lints.rust",
    "workspace.lints.clippy",
    "package",
    "dependencies",
    "target.'cfg(unix)'.dependencies",
    "dev-dependencies",
    "lints",
    "lints.rust",
    "lints.clippy",
    "profile.dev",
    "profile.release",
    "lib",
    "bin",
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

fn strip_toml_inline_comment(raw: &str) -> &str {
    let bytes = raw.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if in_double => {
                i += 2;
                continue;
            }
            b'"' if !in_single => in_double = !in_double,
            b'\'' if !in_double => in_single = !in_single,
            b'#' if !in_single && !in_double => return &raw[..i],
            _ => {}
        }
        i += 1;
    }
    raw
}

fn parse_toml_sections(content: &str) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut sections: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut current = String::new();
    for raw_line in content.lines() {
        let line = strip_toml_inline_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let trimmed_inner = line
                .trim_start_matches('[')
                .trim_end_matches(']')
                .trim()
                .to_string();
            current = trimmed_inner;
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

fn validate_cargo_manifest_policy(manifest: &str) -> Result<(), String> {
    let sections = parse_toml_sections(manifest);

    let allowed_sections: BTreeSet<&str> = ALLOWED_CARGO_SECTIONS.iter().copied().collect();
    let unexpected_sections: Vec<&str> = sections
        .keys()
        .map(String::as_str)
        .filter(|s| !s.is_empty() && !allowed_sections.contains(s))
        .collect();
    if !unexpected_sections.is_empty() {
        return Err(format!(
            "Unauthorized Cargo.toml section(s): {:?}",
            unexpected_sections
        ));
    }

    for (sec, keys) in &sections {
        for key in keys.keys() {
            if key.starts_with("dependencies.")
                || key.starts_with("dev-dependencies.")
                || key.starts_with("build-dependencies.")
            {
                return Err(format!(
                    "Forbidden dotted dependency key '{}' in [{}]",
                    key, sec
                ));
            }
        }
    }

    let deps: BTreeSet<&str> = sections
        .get("dependencies")
        .map(|m| m.keys().map(String::as_str).collect())
        .unwrap_or_default();
    let allowed: BTreeSet<&str> = ALLOWED_DEPENDENCIES.iter().copied().collect();
    let unauthorized: Vec<&str> = deps.difference(&allowed).copied().collect();
    let stale: Vec<&str> = allowed.difference(&deps).copied().collect();
    if !unauthorized.is_empty() || !stale.is_empty() {
        return Err(format!(
            "Cargo.toml [dependencies] ratchet failed. Unauthorized: {:?} Stale: {:?}",
            unauthorized, stale
        ));
    }

    let unix_deps: BTreeSet<&str> = sections
        .get("target.'cfg(unix)'.dependencies")
        .map(|m| m.keys().map(String::as_str).collect())
        .unwrap_or_default();
    let allowed_unix: BTreeSet<&str> = ALLOWED_UNIX_DEPENDENCIES.iter().copied().collect();
    let unauthorized_unix: Vec<&str> = unix_deps.difference(&allowed_unix).copied().collect();
    let stale_unix: Vec<&str> = allowed_unix.difference(&unix_deps).copied().collect();
    if !unauthorized_unix.is_empty() || !stale_unix.is_empty() {
        return Err(format!(
            "Cargo.toml [target.'cfg(unix)'.dependencies] ratchet failed. Unauthorized: {:?} Stale: {:?}",
            unauthorized_unix, stale_unix
        ));
    }

    let dev_deps: BTreeSet<&str> = sections
        .get("dev-dependencies")
        .map(|m| m.keys().map(String::as_str).collect())
        .unwrap_or_default();
    let allowed_dev: BTreeSet<&str> = ALLOWED_DEV_DEPENDENCIES.iter().copied().collect();
    let unauthorized_dev: Vec<&str> = dev_deps.difference(&allowed_dev).copied().collect();
    let stale_dev: Vec<&str> = allowed_dev.difference(&dev_deps).copied().collect();
    if !unauthorized_dev.is_empty() || !stale_dev.is_empty() {
        return Err(format!(
            "Cargo.toml [dev-dependencies] ratchet failed. Unauthorized: {:?} Stale: {:?}",
            unauthorized_dev, stale_dev
        ));
    }

    let rust_lints = sections
        .get("workspace.lints.rust")
        .or_else(|| sections.get("lints.rust"))
        .ok_or_else(|| {
            "Cargo.toml must declare [workspace.lints.rust] or [lints.rust]".to_string()
        })?;
    for lint in REQUIRED_RUST_DENY_LINTS {
        if rust_lints.get(*lint).map(String::as_str) != Some("\"deny\"") {
            return Err(format!("Cargo.toml rust lints must deny {}", lint));
        }
    }

    let clippy_lints = sections
        .get("workspace.lints.clippy")
        .or_else(|| sections.get("lints.clippy"))
        .ok_or_else(|| {
            "Cargo.toml must declare [workspace.lints.clippy] or [lints.clippy]".to_string()
        })?;
    for lint in REQUIRED_CLIPPY_DENY_LINTS {
        if clippy_lints.get(*lint).map(String::as_str) != Some("\"deny\"") {
            return Err(format!("Cargo.toml clippy lints must deny {}", lint));
        }
    }

    Ok(())
}

fn validate_core_manifest_policy(manifest: &str) -> Result<(), String> {
    let sections = parse_toml_sections(manifest);
    let allowed_sections: BTreeSet<&str> =
        ["package", "dependencies", "lints"].into_iter().collect();
    let unexpected: Vec<&str> = sections
        .keys()
        .map(String::as_str)
        .filter(|s| !s.is_empty() && !allowed_sections.contains(s))
        .collect();
    if !unexpected.is_empty() {
        return Err(format!(
            "Unauthorized crates/frontal-core/Cargo.toml section(s): {:?}",
            unexpected
        ));
    }
    let deps: BTreeSet<&str> = sections
        .get("dependencies")
        .map(|m| m.keys().map(String::as_str).collect())
        .unwrap_or_default();
    let allowed: BTreeSet<&str> = ALLOWED_CORE_DEPENDENCIES.iter().copied().collect();
    if deps != allowed {
        return Err(format!(
            "crates/frontal-core/Cargo.toml [dependencies] must be exactly {:?}, observed {:?}",
            allowed, deps
        ));
    }
    let pkg = sections
        .get("package")
        .ok_or_else(|| "crates/frontal-core/Cargo.toml missing [package]".to_string())?;
    if pkg.get("version.workspace").map(String::as_str) != Some("true") {
        return Err(
            "crates/frontal-core/Cargo.toml must inherit version.workspace = true".to_string(),
        );
    }
    let lints = sections
        .get("lints")
        .ok_or_else(|| "crates/frontal-core/Cargo.toml missing [lints]".to_string())?;
    if lints.get("workspace").map(String::as_str) != Some("true") {
        return Err(
            "crates/frontal-core/Cargo.toml must inherit [lints] workspace = true".to_string(),
        );
    }
    Ok(())
}

#[test]
fn test_cargo_dependencies_and_lint_governance() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let manifest = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    if let Err(err) = validate_cargo_manifest_policy(&manifest) {
        panic!("{}", err);
    }
    let core_manifest = fs::read_to_string(root.join("crates/frontal-core/Cargo.toml")).unwrap();
    if let Err(err) = validate_core_manifest_policy(&core_manifest) {
        panic!("{}", err);
    }

    assert!(
        root.join("clippy.toml").is_file(),
        "clippy.toml must exist at repository root"
    );
    assert!(
        root.join("rustfmt.toml").is_file(),
        "rustfmt.toml must exist at repository root"
    );
    assert!(
        root.join("deny.toml").is_file(),
        "deny.toml must exist at repository root"
    );
}

#[test]
fn test_dependencies_parser_blocks_toml_bypasses() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let base = fs::read_to_string(root.join("Cargo.toml")).unwrap();

    for bypass in [
        "\n[target.'cfg(windows)'.dev-dependencies]\nwinapi = \"0.3\"\n",
        "\n[target.'cfg(windows)'.build-dependencies]\ncc = \"1\"\n",
        "\n[dependencies.evil]\nversion = \"1\"\n",
        "\n[target.'cfg(windows)'.dependencies] # comment bypass\nwindows-sys = \"0.59\"\n",
        "\n[package]\ndependencies.sneaky = \"1\"\n",
    ] {
        let candidate = format!("{}{}", base, bypass);
        assert!(
            validate_cargo_manifest_policy(&candidate).is_err(),
            "TOML dependency bypass was not blocked: {}",
            bypass
        );
    }
}
