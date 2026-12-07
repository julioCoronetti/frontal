use super::lexer::{tokenize_rust_source, CodeToken};
use frontal::ui::commands_registry::COMMANDS;
use serde::Deserialize;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

#[derive(Deserialize)]
struct FeatureMap {
    generated_by: String,
    schema_version: u32,
    dependencies: Vec<String>,
    commands: Vec<CommandEntry>,
    keybindings: Vec<KeybindingEntry>,
    modals: Vec<ModalEntry>,
    backends: Vec<BackendEntry>,
    test_domains: Vec<String>,
}

#[derive(Deserialize)]
struct KeybindingEntry {
    key: String,
    source: String,
}

#[derive(Deserialize)]
struct CommandEntry {
    id: String,
    slash: Option<String>,
    alias: Option<String>,
    shortcut: String,
    in_palette: bool,
    allows_args: bool,
    source: String,
}

#[derive(Deserialize)]
struct ModalEntry {
    variant: String,
    source: String,
}

#[derive(Deserialize)]
struct BackendEntry {
    variant: String,
    adapter: String,
}

fn extract_enum_variants(source: &str, enum_name: &str) -> BTreeSet<String> {
    let tokens = tokenize_rust_source(source).tokens;
    let mut variants = BTreeSet::new();
    let mut i = 0usize;
    while i + 2 < tokens.len() {
        let is_enum = matches!(&tokens[i], CodeToken::Ident(k) if k == "enum")
            && matches!(&tokens[i + 1], CodeToken::Ident(n) if n == enum_name)
            && matches!(&tokens[i + 2], CodeToken::Punct('{'));
        if is_enum {
            let mut depth = 1usize;
            let mut j = i + 3;
            let mut expecting_variant = true;
            while j < tokens.len() && depth > 0 {
                match &tokens[j] {
                    CodeToken::Punct('#') if depth == 1 => {
                        j += 1;
                        if matches!(tokens.get(j), Some(CodeToken::Punct('['))) {
                            let mut attr_depth = 1usize;
                            j += 1;
                            while j < tokens.len() && attr_depth > 0 {
                                match tokens[j] {
                                    CodeToken::Punct('[') => attr_depth += 1,
                                    CodeToken::Punct(']') => attr_depth -= 1,
                                    _ => {}
                                }
                                j += 1;
                            }
                            continue;
                        }
                    }
                    CodeToken::Punct('{') | CodeToken::Punct('(') => {
                        depth += 1;
                        expecting_variant = false;
                    }
                    CodeToken::Punct('}') | CodeToken::Punct(')') => {
                        depth -= 1;
                    }
                    CodeToken::Punct(',') if depth == 1 => {
                        expecting_variant = true;
                    }
                    CodeToken::Ident(v) if depth == 1 && expecting_variant => {
                        variants.insert(v.clone());
                        expecting_variant = false;
                    }
                    _ => {}
                }
                j += 1;
            }
            break;
        }
        i += 1;
    }
    variants
}

#[test]
fn test_canonical_feature_map_completeness() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let raw = fs::read_to_string(root.join(".agents/feature_map.json"))
        .expect("missing .agents/feature_map.json");
    let map: FeatureMap = serde_json::from_str(&raw).expect("invalid .agents/feature_map.json");
    assert_eq!(map.schema_version, 2);
    assert_eq!(map.generated_by, ".agents/scripts/sync_generated.sh");
    assert!(!map.dependencies.is_empty());

    let mapped_cmds: BTreeSet<String> = map.commands.iter().map(|c| c.id.clone()).collect();
    let code_cmds: BTreeSet<String> = COMMANDS.iter().map(|c| c.id.to_string()).collect();
    assert_eq!(
        mapped_cmds, code_cmds,
        "Feature Map commands diverge from CommandRegistry::COMMANDS"
    );

    for cmd in &map.commands {
        let reg = COMMANDS
            .iter()
            .find(|c| c.id == cmd.id)
            .expect("command must exist in COMMANDS");
        assert_eq!(cmd.slash.as_deref(), reg.slash);
        assert_eq!(cmd.alias.as_deref(), reg.alias);
        assert_eq!(cmd.shortcut, reg.shortcut);
        assert_eq!(cmd.in_palette, reg.in_palette);
        assert_eq!(cmd.allows_args, reg.allows_args);
        assert!(root.join(&cmd.source).is_file());
    }

    let mapped_keys: BTreeSet<String> = map.keybindings.iter().map(|k| k.key.clone()).collect();
    assert!(
        !mapped_keys.is_empty(),
        "Feature Map keybindings must not be empty"
    );
    for required in [
        "Alt+1..9",
        "Ctrl+B",
        "Ctrl+C",
        "Ctrl+P",
        "Ctrl+Q",
        "Ctrl+T",
        "Ctrl+W",
        "Esc",
        "Shift+Tab",
        "Tab",
    ] {
        assert!(
            mapped_keys.contains(required),
            "Feature Map keybindings missing required shortcut '{}'",
            required
        );
    }
    for kb in &map.keybindings {
        assert!(root.join(&kb.source).is_file());
    }

    let modal_src = fs::read_to_string(root.join("src/ui/modal/mod.rs")).unwrap();
    let code_modals = extract_enum_variants(&modal_src, "Modal");
    let mapped_modals: BTreeSet<String> = map.modals.iter().map(|m| m.variant.clone()).collect();
    assert_eq!(
        mapped_modals, code_modals,
        "Feature Map modals diverge from enum Modal"
    );
    for modal in &map.modals {
        assert!(root.join(&modal.source).is_file());
    }

    let backend_src = fs::read_to_string(root.join("src/core/backend.rs")).unwrap();
    let code_backends = extract_enum_variants(&backend_src, "BackendKind");
    let mapped_backends: BTreeSet<String> =
        map.backends.iter().map(|b| b.variant.clone()).collect();
    assert_eq!(
        mapped_backends, code_backends,
        "Feature Map backends diverge from enum BackendKind"
    );
    for backend in &map.backends {
        assert!(root.join(&backend.adapter).is_file());
    }

    let domains_dir = root.join("tests/domains");
    let mut disk_domains = BTreeSet::new();
    for entry in fs::read_dir(&domains_dir).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().to_string();
        if name == "mod.rs" {
            continue;
        }
        if entry.path().is_dir() {
            disk_domains.insert(format!("{}/", name));
        } else if name.ends_with(".rs") {
            disk_domains.insert(name);
        }
    }
    let mapped_domains: BTreeSet<String> = map.test_domains.iter().cloned().collect();
    assert_eq!(
        mapped_domains, disk_domains,
        "Feature Map test_domains diverge from tests/domains/"
    );
}
