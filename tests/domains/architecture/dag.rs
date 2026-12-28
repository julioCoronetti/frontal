use super::boundary_matchers::strip_cfg_test_items;
use super::collect_rs_files;
use super::lexer::{tokenize_rust_source, CodeToken};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::Path;

fn submodule_name(rel_path: &str, layer_prefix: &str) -> Option<String> {
    let rest = rel_path.strip_prefix(layer_prefix)?;
    if rest == "mod.rs" {
        return None;
    }
    let first = rest.split('/').next()?;
    Some(first.trim_end_matches(".rs").to_string())
}

fn super_hops_to_layer(rel_path: &str, layer_prefix: &str) -> usize {
    let Some(rest) = rel_path.strip_prefix(layer_prefix) else {
        return 1;
    };
    let slashes = rest.matches('/').count();
    let is_mod_rs = rest == "mod.rs" || rest.ends_with("/mod.rs");
    if is_mod_rs {
        slashes
    } else {
        slashes + 1
    }
}

pub(super) fn parse_lib_root_reexports(root: &Path) -> BTreeMap<String, (String, String)> {
    let lib_src = fs::read_to_string(root.join("src/lib.rs")).unwrap();
    let tokens = tokenize_rust_source(&strip_cfg_test_items(&lib_src)).tokens;
    let mut map = BTreeMap::new();
    let mut i = 0usize;
    while i + 6 < tokens.len() {
        let is_pub_use = matches!(&tokens[i], CodeToken::Ident(p) if p == "pub")
            && matches!(&tokens[i + 1], CodeToken::Ident(u) if u == "use")
            && matches!(&tokens[i + 2], CodeToken::Ident(c) if c == "crate")
            && matches!(tokens.get(i + 3), Some(CodeToken::DoubleColon));
        if is_pub_use {
            if let (
                Some(CodeToken::Ident(layer)),
                Some(CodeToken::DoubleColon),
                Some(CodeToken::Ident(submod)),
            ) = (tokens.get(i + 4), tokens.get(i + 5), tokens.get(i + 6))
            {
                let alias = if matches!(tokens.get(i + 7), Some(CodeToken::Ident(a)) if a == "as") {
                    match tokens.get(i + 8) {
                        Some(CodeToken::Ident(name)) => name.clone(),
                        _ => submod.clone(),
                    }
                } else {
                    submod.clone()
                };
                map.insert(alias, (layer.clone(), submod.clone()));
            }
        }
        i += 1;
    }
    map
}

fn collect_group_targets(
    tokens: &[CodeToken],
    open_brace_idx: usize,
    resolve: impl Fn(&str) -> Option<String>,
    deps: &mut BTreeSet<String>,
) {
    let mut depth = 1usize;
    let mut j = open_brace_idx + 1;
    let mut at_start = true;
    while j < tokens.len() && depth > 0 {
        match &tokens[j] {
            CodeToken::Punct('{') => {
                depth += 1;
                at_start = false;
            }
            CodeToken::Punct('}') => {
                depth -= 1;
                at_start = false;
            }
            CodeToken::Punct(',') if depth == 1 => at_start = true,
            CodeToken::Ident(target) if depth == 1 && at_start => {
                if let Some(resolved) = resolve(target) {
                    deps.insert(resolved);
                }
                at_start = false;
            }
            _ if depth == 1 => at_start = false,
            _ => {}
        }
        j += 1;
    }
}

pub(super) fn extract_layer_edges(
    tokens: &[CodeToken],
    layer: &str,
    known_nodes: &BTreeSet<String>,
    root_reexports: &BTreeMap<String, (String, String)>,
    hops_to_layer: usize,
) -> BTreeSet<String> {
    let mut deps = BTreeSet::new();
    let resolve_direct = |name: &str| {
        if known_nodes.contains(name) {
            Some(name.to_string())
        } else {
            None
        }
    };
    let resolve_reexport = |name: &str| {
        root_reexports.get(name).and_then(|(l, target)| {
            if l == layer && known_nodes.contains(target) {
                Some(target.clone())
            } else {
                None
            }
        })
    };

    let mut i = 0usize;
    while i + 2 < tokens.len() {
        if matches!(&tokens[i], CodeToken::Ident(a) if a == "crate")
            && matches!(tokens.get(i + 1), Some(CodeToken::DoubleColon))
        {
            match tokens.get(i + 2) {
                Some(CodeToken::Ident(b)) if b == layer => {
                    if matches!(tokens.get(i + 3), Some(CodeToken::DoubleColon)) {
                        match tokens.get(i + 4) {
                            Some(CodeToken::Ident(target)) => {
                                if let Some(t) = resolve_direct(target) {
                                    deps.insert(t);
                                }
                            }
                            Some(CodeToken::Punct('{')) => {
                                collect_group_targets(tokens, i + 4, resolve_direct, &mut deps);
                            }
                            _ => {}
                        }
                    }
                }
                Some(CodeToken::Ident(alias)) => {
                    if let Some(t) = resolve_reexport(alias) {
                        deps.insert(t);
                    }
                }
                Some(CodeToken::Punct('{')) => {
                    collect_group_targets(tokens, i + 2, resolve_reexport, &mut deps);
                }
                _ => {}
            }
        }

        if hops_to_layer > 0
            && matches!(&tokens[i], CodeToken::Ident(s) if s == "super")
            && (i == 0 || !matches!(tokens.get(i - 1), Some(CodeToken::DoubleColon)))
        {
            let mut k = i;
            let mut count = 0usize;
            while matches!(tokens.get(k), Some(CodeToken::Ident(s)) if s == "super")
                && matches!(tokens.get(k + 1), Some(CodeToken::DoubleColon))
            {
                count += 1;
                k += 2;
            }
            if count == hops_to_layer {
                match tokens.get(k) {
                    Some(CodeToken::Ident(target)) => {
                        if let Some(t) = resolve_direct(target) {
                            deps.insert(t);
                        }
                    }
                    Some(CodeToken::Punct('{')) => {
                        collect_group_targets(tokens, k, resolve_direct, &mut deps);
                    }
                    _ => {}
                }
            }
        }
        i += 1;
    }
    deps
}

pub fn find_cycle_nodes(graph: &BTreeMap<String, BTreeSet<String>>) -> Vec<String> {
    let mut in_degree: BTreeMap<String, usize> = BTreeMap::new();
    for node in graph.keys() {
        in_degree.entry(node.clone()).or_insert(0);
    }
    for targets in graph.values() {
        for t in targets {
            *in_degree.entry(t.clone()).or_insert(0) += 1;
        }
    }

    let mut queue: VecDeque<String> = in_degree
        .iter()
        .filter(|(_, &deg)| deg == 0)
        .map(|(n, _)| n.clone())
        .collect();
    let mut visited = 0usize;

    while let Some(node) = queue.pop_front() {
        visited += 1;
        if let Some(targets) = graph.get(&node) {
            for t in targets {
                if let Some(deg) = in_degree.get_mut(t) {
                    *deg = deg.saturating_sub(1);
                    if *deg == 0 {
                        queue.push_back(t.clone());
                    }
                }
            }
        }
    }

    if visited == in_degree.len() {
        return Vec::new();
    }

    in_degree
        .into_iter()
        .filter(|(_, deg)| *deg > 0)
        .map(|(n, _)| n)
        .collect()
}

const KNOWN_INTRA_LAYER_BACK_EDGES: &[(&str, &str, &str)] = &[];

fn check_layer_dag(root: &Path, layer: &str, root_reexports: &BTreeMap<String, (String, String)>) {
    let layer_dir = if layer == "core" {
        root.join("crates/frontal-core/src")
    } else {
        root.join("src").join(layer)
    };
    let layer_prefix = format!("src/{}/", layer);
    let files = collect_rs_files(&layer_dir);

    let mut nodes: BTreeSet<String> = BTreeSet::new();
    let mut parsed_files: Vec<(String, usize, String)> = Vec::new();

    for file in files {
        let rel = file
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if rel.ends_with("_tests.rs") {
            continue;
        }
        if let Some(sub) = submodule_name(&rel, &layer_prefix) {
            nodes.insert(sub.clone());
            let hops = super_hops_to_layer(&rel, &layer_prefix);
            let content = fs::read_to_string(&file).unwrap();
            parsed_files.push((sub, hops, content));
        }
    }

    let mut graph: BTreeMap<String, BTreeSet<String>> =
        nodes.iter().map(|n| (n.clone(), BTreeSet::new())).collect();

    for (src_mod, hops, content) in parsed_files {
        let stripped = strip_cfg_test_items(&content);
        let tokens = tokenize_rust_source(&stripped).tokens;
        for target in extract_layer_edges(&tokens, layer, &nodes, root_reexports, hops) {
            if target != src_mod {
                graph.entry(src_mod.clone()).or_default().insert(target);
            }
        }
    }

    for &(edge_layer, src, dst) in KNOWN_INTRA_LAYER_BACK_EDGES {
        if edge_layer != layer {
            continue;
        }
        let removed = graph
            .get_mut(src)
            .map(|targets| targets.remove(dst))
            .unwrap_or(false);
        assert!(
            removed,
            "Stale KNOWN_INTRA_LAYER_BACK_EDGES entry ({} -> {} in src/{}/): remove it to tighten DAG ratchet",
            src, dst, layer
        );
    }

    let cycle_nodes = find_cycle_nodes(&graph);
    assert!(
        cycle_nodes.is_empty(),
        "Intra-layer cycle detected in src/{}/ among modules: {:?}\nEdges: {:?}",
        layer,
        cycle_nodes,
        cycle_nodes
            .iter()
            .map(|n| (n, graph.get(n)))
            .collect::<Vec<_>>()
    );
}

#[test]
fn test_intra_layer_module_dag_acyclic() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let reexports = parse_lib_root_reexports(root);
    check_layer_dag(root, "core", &reexports);
    check_layer_dag(root, "infra", &reexports);
    check_layer_dag(root, "ui", &reexports);
}

#[test]
fn test_kahn_dag_detector_catches_cycles_and_reexports() {
    let mut acyclic = BTreeMap::new();
    acyclic.insert("a".to_string(), BTreeSet::from(["b".to_string()]));
    acyclic.insert("b".to_string(), BTreeSet::from(["c".to_string()]));
    acyclic.insert("c".to_string(), BTreeSet::new());
    assert!(find_cycle_nodes(&acyclic).is_empty());

    let mut cyclic = BTreeMap::new();
    cyclic.insert("a".to_string(), BTreeSet::from(["b".to_string()]));
    cyclic.insert("b".to_string(), BTreeSet::from(["a".to_string()]));
    assert_eq!(
        find_cycle_nodes(&cyclic),
        vec!["a".to_string(), "b".to_string()]
    );

    let nodes = BTreeSet::from(["engine".to_string(), "transport".to_string()]);
    let reexports = BTreeMap::from([
        (
            "engine".to_string(),
            ("infra".to_string(), "engine".to_string()),
        ),
        (
            "transport".to_string(),
            ("infra".to_string(), "transport".to_string()),
        ),
    ]);
    let reexp_toks = tokenize_rust_source("use crate::transport::EngineError;").tokens;
    assert!(extract_layer_edges(&reexp_toks, "infra", &nodes, &reexports, 1).contains("transport"));

    let super_toks = tokenize_rust_source("use super::super::engine::AcpEngine;").tokens;
    assert!(extract_layer_edges(&super_toks, "infra", &nodes, &reexports, 2).contains("engine"));
}
