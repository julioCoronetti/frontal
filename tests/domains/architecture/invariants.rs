use super::collect_rs_files;
use super::doc_drift::collect_canonical_markdown_files;
use std::fs;
use std::path::Path;

pub fn scan_rust_source_violations(content: &str) -> Vec<(usize, String)> {
    let mut violations = Vec::new();
    let chars: Vec<char> = content.chars().collect();
    let n = chars.len();
    let mut i = 0;
    let mut line = 1;
    let mut prev_char = ' ';

    while i < n {
        let ch = chars[i];
        if ch == '\n' {
            line += 1;
            i += 1;
            prev_char = '\n';
            continue;
        }

        if ch == '\'' {
            if i + 2 < n && chars[i + 1] != '\\' && chars[i + 2] == '\'' {
                i += 3;
                prev_char = '\'';
                continue;
            } else if i + 3 < n && chars[i + 1] == '\\' && chars[i + 3] == '\'' {
                i += 4;
                prev_char = '\'';
                continue;
            } else if i + 1 < n && chars[i + 1] == '\\' {
                let mut end = i + 2;
                while end < n && end - i <= 10 && chars[end] != '\n' && chars[end] != '\'' {
                    end += 1;
                }
                if end < n && chars[end] == '\'' {
                    i = end + 1;
                    prev_char = '\'';
                    continue;
                }
            }
        }

        let is_ident = prev_char.is_alphanumeric() || prev_char == '_';
        let is_raw_lead =
            ch == 'r' || ((ch == 'b' || ch == 'c') && i + 1 < n && chars[i + 1] == 'r');
        if is_raw_lead && !is_ident {
            let r_idx = if ch == 'r' { i } else { i + 1 };
            let mut h = r_idx + 1;
            while h < n && chars[h] == '#' {
                h += 1;
            }
            if h < n && chars[h] == '"' {
                let hashes = h - (r_idx + 1);
                i = h + 1;
                let mut closing = Vec::with_capacity(1 + hashes);
                closing.push('"');
                closing.resize(1 + hashes, '#');
                while i < n {
                    if chars[i] == '\n' {
                        line += 1;
                    }
                    if chars[i..].starts_with(&closing) {
                        i += closing.len();
                        break;
                    }
                    i += 1;
                }
                prev_char = if hashes > 0 { '#' } else { '"' };
                continue;
            }
        }

        if ch == '"' {
            i += 1;
            while i < n {
                if chars[i] == '\n' {
                    line += 1;
                } else if chars[i] == '\\' {
                    i += 1;
                    if i < n && chars[i] == '\n' {
                        line += 1;
                    }
                } else if chars[i] == '"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            prev_char = '"';
            continue;
        }

        if ch == '/' && i + 1 < n && chars[i + 1] == '/' {
            let start = i;
            while i < n && chars[i] != '\n' {
                i += 1;
            }
            let snippet: String = chars[start..i].iter().collect();
            violations.push((line, format!("Line comment: {}", snippet.trim())));
            prev_char = ' ';
            continue;
        }

        if ch == '/' && i + 1 < n && chars[i + 1] == '*' {
            let start_line = line;
            i += 2;
            let mut depth = 1;
            while i < n && depth > 0 {
                if chars[i] == '\n' {
                    line += 1;
                } else if chars[i..].starts_with(&['/', '*']) {
                    depth += 1;
                    i += 1;
                } else if chars[i..].starts_with(&['*', '/']) {
                    depth -= 1;
                    i += 1;
                }
                i += 1;
            }
            violations.push((start_line, "Block comment: /* ... */".to_string()));
            prev_char = ' ';
            continue;
        }

        if ch == '#' {
            let sample_len = (n - i).min(96);
            let sample: String = chars[i..i + sample_len]
                .iter()
                .filter(|c| !c.is_whitespace())
                .collect();
            if sample.starts_with("#[doc")
                || sample.starts_with("#![doc")
                || (sample.starts_with("#[cfg_attr(")
                    && (sample.contains(",doc=") || sample.contains(",doc(")))
            {
                violations.push((line, format!("Doc attribute violation: {}", sample)));
            } else if sample.starts_with("#[rustfmt::skip")
                || sample.starts_with("#![rustfmt::skip")
                || (sample.starts_with("#[cfg_attr(") && sample.contains("rustfmt::skip"))
            {
                violations.push((line, format!("Formatting suppression: {}", sample)));
            }
        }

        if ch == 'i' && !is_ident {
            let sample_len = (n - i).min(24);
            let sample: String = chars[i..i + sample_len]
                .iter()
                .filter(|c| !c.is_whitespace())
                .collect();
            for mac in ["include!", "include_str!", "include_bytes!"] {
                if let Some(after) = sample.strip_prefix(mac) {
                    if after.starts_with(['(', '[', '{']) {
                        violations.push((line, format!("External include macro: {}", sample)));
                        break;
                    }
                }
            }
        }

        prev_char = ch;
        i += 1;
    }

    violations
}

fn read_line_ceiling_from_constants(root: &Path) -> usize {
    let raw = fs::read_to_string(root.join(".agents/scripts/constants.sh")).unwrap();
    for line in raw.lines() {
        if let Some(val) = line.trim().strip_prefix("LINE_CEILING=") {
            return val.trim().parse::<usize>().unwrap();
        }
    }
    panic!("LINE_CEILING missing in .agents/scripts/constants.sh");
}

pub(super) fn find_hardcoded_semver(content: &str) -> Option<String> {
    let is_trim = |c: char| {
        matches!(
            c,
            '`' | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | ','
                | '.'
                | ':'
                | ';'
                | '"'
                | '\''
                | '*'
                | '_'
                | '~'
        )
    };
    for line in content.lines() {
        for raw_tok in line.split_whitespace() {
            if raw_tok.contains("http://") || raw_tok.contains("https://") {
                continue;
            }
            let mut tok = raw_tok.trim_matches(is_trim);
            if let Some((_, rhs)) = tok.rsplit_once('=') {
                tok = rhs.trim_matches(is_trim);
            }
            let body = tok.strip_prefix('v').unwrap_or(tok);
            let core = body.split(['-', '+']).next().unwrap_or(body);
            let parts: Vec<&str> = core.split('.').collect();
            if parts.len() == 3
                && !parts[0].is_empty()
                && !parts[1].is_empty()
                && !parts[2].is_empty()
                && parts[0].chars().all(|c| c.is_ascii_digit())
                && parts[1].chars().all(|c| c.is_ascii_digit())
                && (parts[2].chars().all(|c| c.is_ascii_digit()) || parts[2] == "x")
            {
                return Some(tok.to_string());
            }
        }
    }
    None
}

#[test]
fn test_ceiling_500_lines_per_file() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let ceiling = read_line_ceiling_from_constants(root);
    assert_eq!(ceiling, 500, "LINE_CEILING in constants.sh must remain 500");
    let targets = collect_rs_files(root);
    assert!(
        targets.len() >= 180,
        "Expected at least 180 Rust source files, found {}",
        targets.len()
    );

    let mut violations = Vec::new();
    for file in targets {
        let content = fs::read_to_string(&file).unwrap();
        let line_count = content.lines().count();
        if line_count > ceiling {
            violations.push(format!("{}: {} lines", file.display(), line_count));
        }
    }

    assert!(
        violations.is_empty(),
        "{}-line ceiling violated in the following files:\n{}",
        ceiling,
        violations.join("\n")
    );
}

#[test]
fn test_zero_comments_in_codebase() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let targets = collect_rs_files(root);
    assert!(
        targets.len() >= 180,
        "Expected at least 180 Rust source files, found {}",
        targets.len()
    );

    let mut violations = Vec::new();
    for file in targets {
        let content = fs::read_to_string(&file).unwrap();
        let file_violations = scan_rust_source_violations(&content);
        for (line, desc) in file_violations {
            violations.push(format!("{}:{}: {}", file.display(), line, desc));
        }
    }

    assert!(
        violations.is_empty(),
        "Zero-comment rule violated in the following files:\n{}",
        violations.join("\n")
    );
}

#[test]
fn test_stateful_scanner_adversarial_matrix() {
    let pos1 = concat!("let c = '", '"', "'; // hidden comment");
    assert!(!scan_rust_source_violations(pos1).is_empty());

    let pos2 = "let r = r#\" \" \"#; // hidden comment";
    assert!(!scan_rust_source_violations(pos2).is_empty());

    let pos3 = "let s = \"hello\nworld\"; // second line comment";
    assert!(!scan_rust_source_violations(pos3).is_empty());

    let pos4 = "/* multi\nline\nblock\ncomment */";
    assert!(!scan_rust_source_violations(pos4).is_empty());

    let pos5 = "#[ doc = \"doc text\" ]";
    assert!(!scan_rust_source_violations(pos5).is_empty());

    let pos6 = "#![doc = \"inner doc text\"]";
    assert!(!scan_rust_source_violations(pos6).is_empty());

    let pos7 = "#[rustfmt::skip]";
    assert!(!scan_rust_source_violations(pos7).is_empty());

    let pos8 = "include!(\"external.rs\");";
    assert!(!scan_rust_source_violations(pos8).is_empty());

    assert!(!scan_rust_source_violations("#[cfg_attr(all(), doc = \"x\")]").is_empty());
    assert!(!scan_rust_source_violations("#[cfg_attr(all(), rustfmt::skip)]").is_empty());
    assert!(!scan_rust_source_violations("include! { \"x.rs\" }").is_empty());
    assert!(!scan_rust_source_violations("include_str ! [\"x.txt\"]").is_empty());

    let neg1 = "let s = \"// not a comment\";";
    assert!(scan_rust_source_violations(neg1).is_empty());

    let neg2 = "let r = r#\" // not a comment \"#;";
    assert!(scan_rust_source_violations(neg2).is_empty());

    let neg3 = "let c = '/';";
    assert!(scan_rust_source_violations(neg3).is_empty());

    let neg4 = "let raw = r#\"{\"event\":\"init\"}\"#;";
    assert!(scan_rust_source_violations(neg4).is_empty());

    assert!(find_hardcoded_semver("**v0.22.0**").is_some());
    assert!(find_hardcoded_semver("_0.22.0_").is_some());
    assert!(find_hardcoded_semver("v0.22.0-rc.1").is_some());
    assert!(find_hardcoded_semver("version=0.22.0").is_some());
    assert!(find_hardcoded_semver("https://example.com/v0.22.0/notes").is_none());
}

#[test]
fn test_documentation_and_metadata_sync() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let version = env!("CARGO_PKG_VERSION");
    let parts: Vec<&str> = version.split('.').collect();
    assert_eq!(
        parts.len(),
        3,
        "Cargo.toml version '{}' must be valid SemVer",
        version
    );
    assert!(
        parts.iter().all(|p| p.parse::<u64>().is_ok()),
        "Cargo.toml version '{}' must contain numeric SemVer components",
        version
    );

    for md_path in collect_canonical_markdown_files(root) {
        let content = fs::read_to_string(&md_path).unwrap();
        if let Some(found) = find_hardcoded_semver(&content) {
            panic!(
                "{} must not hardcode SemVer '{}' (Cargo.toml is the single source of truth)",
                md_path.display(),
                found
            );
        }
    }

    let mut total_tests = 0usize;
    let mut domain_counts = std::collections::HashMap::new();
    let test_domains_dir = root.join("tests").join("domains");
    let rs_files = collect_rs_files(&test_domains_dir);

    for file in rs_files {
        let file_name = file.file_name().unwrap().to_str().unwrap();
        if file_name == "mod.rs" {
            continue;
        }
        let content = fs::read_to_string(&file).unwrap();
        let count = content
            .lines()
            .filter(|l| {
                let t = l.trim();
                t.starts_with("#[test]") || t.starts_with("#[tokio::test")
            })
            .count();

        total_tests += count;
        let parent_name = file
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("");
        let domain_key = if parent_name == "domains" {
            file_name.to_string()
        } else {
            parent_name.to_string()
        };
        *domain_counts.entry(domain_key).or_insert(0) += count;
    }

    assert!(
        domain_counts.len() >= 8,
        "Expected at least 8 test domains under tests/domains, found {}",
        domain_counts.len()
    );
    assert!(
        total_tests >= 360,
        "Expected at least 360 integration tests under tests/domains, found {}",
        total_tests
    );
    for (domain_key, count) in &domain_counts {
        assert!(*count >= 1, "Test domain {} has zero tests", domain_key);
    }
}
