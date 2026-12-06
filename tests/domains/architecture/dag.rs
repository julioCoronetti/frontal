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

fn extract_layer_edges(
    tokens: &[CodeToken],
    layer: &str,
    known_nodes: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut deps = BTreeSet::new();
    let mut i = 0usize;
    while i + 3 < tokens.len() {
        let is_crate_layer = matches!(&tokens[i], CodeToken::Ident(a) if a == "crate")
            && matches!(tokens.get(i + 1), Some(CodeToken::DoubleColon))
            && matches!(&tokens[i + 2], CodeToken::Ident(b) if b == layer)
            && matches!(tokens.get(i + 3), Some(CodeToken::DoubleColon));
        if is_crate_layer {
            match tokens.get(i + 4) {
                Some(CodeToken::Ident(target)) if known_nodes.contains(target) => {
                    deps.insert(target.clone());
                }
                Some(CodeToken::Punct('{')) => {
                    let mut depth = 1usize;
                    let mut j = i + 5;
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
                                if known_nodes.contains(target) {
                                    deps.insert(target.clone());
                                }
                                at_start = false;
                            }
                            _ if depth == 1 => at_start = false,
                            _ => {}
                        }
                        j += 1;
                    }
                }
                _ => {}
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

const KNOWN_INTRA_LAYER_BACK_EDGES: &[(&str, &str, &str)] = &[
    ("infra", "history", "backends"),
    ("infra", "session", "backends"),
];

fn check_layer_dag(root: &Path, layer: &str) {
    let layer_dir = root.join("src").join(layer);
    let layer_prefix = format!("src/{}/", layer);
    let files = collect_rs_files(&layer_dir);

    let mut nodes: BTreeSet<String> = BTreeSet::new();
    let mut parsed_files: Vec<(String, String)> = Vec::new();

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
            let content = fs::read_to_string(&file).unwrap();
            parsed_files.push((sub, content));
        }
    }

    let mut graph: BTreeMap<String, BTreeSet<String>> =
        nodes.iter().map(|n| (n.clone(), BTreeSet::new())).collect();

    for (src_mod, content) in parsed_files {
        let stripped = strip_cfg_test_items(&content);
        let tokens = tokenize_rust_source(&stripped).tokens;
        for target in extract_layer_edges(&tokens, layer, &nodes) {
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
    check_layer_dag(root, "core");
    check_layer_dag(root, "infra");
    check_layer_dag(root, "ui");
}

#[test]
fn test_kahn_dag_detector_catches_cycles() {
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
}
