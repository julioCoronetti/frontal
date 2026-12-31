use super::boundary_matchers::{
    contains_storage_marker, has_any_mutex_or_rwlock, has_backend_kind_variant,
    has_static_mutex_or_rwlock, has_wildcard_infra_pub_use, strip_cfg_test_items,
};
use super::collect_rs_files;
use super::dag::parse_lib_root_reexports;
use super::lexer::{has_ident, has_path_or_grouped_use, has_super_escape, tokenize_rust_source};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BoundaryRule {
    CoreRusqlite,
    CoreTokioProcess,
    CoreStdProcess,
    CoreTokioFs,
    CoreStdFs,
    CoreLibc,
    CoreInfraRef,
    CoreUiRef,
    CoreHardcodedStoragePath,
    CoreSesPrefixHeuristic,
    InfraUiRef,
    InfraSesPrefixOutsideBackends,
    InfraLibcOutsideUnixProcess,
    InfraOsUnixOutsideUnixProcess,
    InfraOsWindowsOutsideWindowsProcess,
    DirectOsPathEnvOutsidePaths,
    UiRusqlite,
    UiTokioProcess,
    UiStdProcess,
    UiTokioFs,
    UiStdFs,
    UiLibc,
    UiHardcodedDbPath,
    UiHardcodedTranscriptPath,
    UiSesPrefixHeuristic,
    UiStaticMutexOrRwLock,
    UiMutexOrRwLock,
    UiWildcardInfraReexport,
    UiBackendKindVariantBranch,
}

const OS_PATH_ENV_VARS: &[&str] = &[
    "HOME",
    "USERPROFILE",
    "XDG_DATA_HOME",
    "LOCALAPPDATA",
    "APPDATA",
];

fn has_direct_os_path_env_read(tokens: &[super::lexer::CodeToken], literals: &[String]) -> bool {
    let uses_env = has_path_or_grouped_use(tokens, "env", "var")
        || has_path_or_grouped_use(tokens, "env", "var_os");
    uses_env
        && literals
            .iter()
            .any(|lit| OS_PATH_ENV_VARS.contains(&lit.as_str()))
}

fn has_std_os_target(tokens: &[super::lexer::CodeToken], target: &str) -> bool {
    has_path_or_grouped_use(tokens, "os", target)
}

pub fn scan_core_violations(content: &str) -> BTreeSet<BoundaryRule> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let infra_reexports: Vec<String> = parse_lib_root_reexports(root)
        .into_iter()
        .filter_map(|(alias, (layer, _))| if layer == "infra" { Some(alias) } else { None })
        .collect();
    scan_core_violations_with_infra_aliases(content, &infra_reexports)
}

fn scan_core_violations_with_infra_aliases(
    content: &str,
    infra_aliases: &[String],
) -> BTreeSet<BoundaryRule> {
    let parsed = tokenize_rust_source(content);
    let mut found = BTreeSet::new();
    if has_ident(&parsed.tokens, "rusqlite") {
        found.insert(BoundaryRule::CoreRusqlite);
    }
    if has_path_or_grouped_use(&parsed.tokens, "tokio", "process") {
        found.insert(BoundaryRule::CoreTokioProcess);
    }
    if has_path_or_grouped_use(&parsed.tokens, "std", "process") {
        found.insert(BoundaryRule::CoreStdProcess);
    }
    if has_path_or_grouped_use(&parsed.tokens, "tokio", "fs") {
        found.insert(BoundaryRule::CoreTokioFs);
    }
    if has_path_or_grouped_use(&parsed.tokens, "std", "fs") {
        found.insert(BoundaryRule::CoreStdFs);
    }
    if has_ident(&parsed.tokens, "libc") {
        found.insert(BoundaryRule::CoreLibc);
    }
    if has_path_or_grouped_use(&parsed.tokens, "crate", "infra")
        || has_super_escape(&parsed.tokens, "infra")
        || infra_aliases
            .iter()
            .any(|alias| has_path_or_grouped_use(&parsed.tokens, "crate", alias))
    {
        found.insert(BoundaryRule::CoreInfraRef);
    }
    if has_path_or_grouped_use(&parsed.tokens, "crate", "ui")
        || has_super_escape(&parsed.tokens, "ui")
    {
        found.insert(BoundaryRule::CoreUiRef);
    }
    if has_direct_os_path_env_read(&parsed.tokens, &parsed.string_literals) {
        found.insert(BoundaryRule::DirectOsPathEnvOutsidePaths);
    }
    for lit in &parsed.string_literals {
        if contains_storage_marker(lit) || lit.contains("transcript.jsonl") {
            found.insert(BoundaryRule::CoreHardcodedStoragePath);
        }
        if lit.starts_with("ses_") {
            found.insert(BoundaryRule::CoreSesPrefixHeuristic);
        }
    }
    found
}

pub fn scan_infra_violations(content: &str) -> BTreeSet<BoundaryRule> {
    let parsed = tokenize_rust_source(content);
    let mut found = BTreeSet::new();
    if has_path_or_grouped_use(&parsed.tokens, "crate", "ui")
        || has_super_escape(&parsed.tokens, "ui")
    {
        found.insert(BoundaryRule::InfraUiRef);
    }
    found
}

pub fn scan_infra_confinement(rel_path: &str, content: &str) -> BTreeSet<BoundaryRule> {
    let stripped = strip_cfg_test_items(content);
    let parsed = tokenize_rust_source(&stripped);
    let mut found = BTreeSet::new();
    if rel_path != "src/infra/process/unix.rs" {
        if has_ident(&parsed.tokens, "libc") {
            found.insert(BoundaryRule::InfraLibcOutsideUnixProcess);
        }
        if has_std_os_target(&parsed.tokens, "unix") {
            found.insert(BoundaryRule::InfraOsUnixOutsideUnixProcess);
        }
    }
    if rel_path != "src/infra/process/windows.rs" && has_std_os_target(&parsed.tokens, "windows") {
        found.insert(BoundaryRule::InfraOsWindowsOutsideWindowsProcess);
    }
    if rel_path != "src/infra/paths.rs"
        && has_direct_os_path_env_read(&parsed.tokens, &parsed.string_literals)
    {
        found.insert(BoundaryRule::DirectOsPathEnvOutsidePaths);
    }
    found
}

pub fn scan_infra_ses_outside_backends(rel_path: &str, content: &str) -> bool {
    if matches!(
        rel_path,
        "src/infra/backends/opencode.rs"
            | "src/infra/history/migrations.rs"
            | "src/infra/transport/opencode.rs"
    ) || rel_path.starts_with("src/infra/backends/opencode_store/")
    {
        return false;
    }
    let stripped = strip_cfg_test_items(content);
    tokenize_rust_source(&stripped)
        .string_literals
        .iter()
        .any(|lit| lit.starts_with("ses_"))
}

pub fn scan_ui_violations(content: &str) -> BTreeSet<BoundaryRule> {
    let parsed = tokenize_rust_source(content);
    let stripped = strip_cfg_test_items(content);
    let prod_parsed = tokenize_rust_source(&stripped);
    let mut found = BTreeSet::new();
    if has_ident(&parsed.tokens, "rusqlite") {
        found.insert(BoundaryRule::UiRusqlite);
    }
    if has_path_or_grouped_use(&parsed.tokens, "tokio", "process") {
        found.insert(BoundaryRule::UiTokioProcess);
    }
    if has_path_or_grouped_use(&parsed.tokens, "std", "process") {
        found.insert(BoundaryRule::UiStdProcess);
    }
    if has_path_or_grouped_use(&parsed.tokens, "tokio", "fs") {
        found.insert(BoundaryRule::UiTokioFs);
    }
    if has_path_or_grouped_use(&parsed.tokens, "std", "fs") {
        found.insert(BoundaryRule::UiStdFs);
    }
    if has_ident(&parsed.tokens, "libc") {
        found.insert(BoundaryRule::UiLibc);
    }
    if has_static_mutex_or_rwlock(&parsed.tokens) {
        found.insert(BoundaryRule::UiStaticMutexOrRwLock);
    } else if has_any_mutex_or_rwlock(&prod_parsed.tokens) {
        found.insert(BoundaryRule::UiMutexOrRwLock);
    }
    if has_wildcard_infra_pub_use(&parsed.tokens) {
        found.insert(BoundaryRule::UiWildcardInfraReexport);
    }
    if has_backend_kind_variant(&prod_parsed.tokens, &prod_parsed.string_literals) {
        found.insert(BoundaryRule::UiBackendKindVariantBranch);
    }
    if has_direct_os_path_env_read(&prod_parsed.tokens, &prod_parsed.string_literals) {
        found.insert(BoundaryRule::DirectOsPathEnvOutsidePaths);
    }
    for lit in &parsed.string_literals {
        if contains_storage_marker(lit) {
            found.insert(BoundaryRule::UiHardcodedDbPath);
        }
        if lit.contains("transcript.jsonl") {
            found.insert(BoundaryRule::UiHardcodedTranscriptPath);
        }
        if lit.starts_with("ses_") {
            found.insert(BoundaryRule::UiSesPrefixHeuristic);
        }
    }
    found
}

const LEGACY_ALLOWLIST: &[(&str, BoundaryRule)] = &[];

fn scan_layer_dir(
    root: &Path,
    rel_dir: &str,
    scanner: fn(&str) -> BTreeSet<BoundaryRule>,
    observed: &mut BTreeSet<(String, BoundaryRule)>,
) {
    for file in collect_rs_files(&root.join(rel_dir)) {
        let rel = file
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if rel.ends_with("_tests.rs") {
            continue;
        }
        let content = fs::read_to_string(&file).unwrap();
        for rule in scanner(&content) {
            observed.insert((rel.clone(), rule));
        }
        if rel_dir == "src/infra" {
            for rule in scan_infra_confinement(&rel, &content) {
                observed.insert((rel.clone(), rule));
            }
            if scan_infra_ses_outside_backends(&rel, &content) {
                observed.insert((rel, BoundaryRule::InfraSesPrefixOutsideBackends));
            }
        }
    }
}

#[test]
fn test_layer_boundaries() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let allowlist: BTreeSet<(&str, BoundaryRule)> = LEGACY_ALLOWLIST.iter().copied().collect();
    let mut observed: BTreeSet<(String, BoundaryRule)> = BTreeSet::new();

    scan_layer_dir(
        root,
        "crates/frontal-core/src",
        scan_core_violations,
        &mut observed,
    );
    scan_layer_dir(root, "src/infra", scan_infra_violations, &mut observed);
    scan_layer_dir(root, "src/ui", scan_ui_violations, &mut observed);

    let unexpected: Vec<String> = observed
        .iter()
        .filter(|(p, r)| !allowlist.contains(&(p.as_str(), *r)))
        .map(|(p, r)| format!("{}: {:?}", p, r))
        .collect();

    let stale: Vec<String> = allowlist
        .iter()
        .filter(|(p, r)| !observed.contains(&((*p).to_string(), *r)))
        .map(|(p, r)| format!("{}: {:?}", p, r))
        .collect();

    assert!(
        unexpected.is_empty() && stale.is_empty(),
        "Layer boundary ratchet failed.\nUnexpected violations:\n{}\nStale allowlist entries (remove them):\n{}",
        unexpected.join("\n"),
        stale.join("\n")
    );
}
