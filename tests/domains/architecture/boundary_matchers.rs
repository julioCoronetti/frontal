use super::feature_map::extract_enum_variants;
use super::lexer::CodeToken;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

fn scan_stmt_end(tokens: &[CodeToken], start: usize) -> Option<usize> {
    let mut j = start;
    let mut brace_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut paren_depth = 0usize;
    while j < tokens.len() {
        match &tokens[j] {
            CodeToken::Punct('{') => brace_depth += 1,
            CodeToken::Punct('}') => brace_depth = brace_depth.saturating_sub(1),
            CodeToken::Punct('[') => bracket_depth += 1,
            CodeToken::Punct(']') => bracket_depth = bracket_depth.saturating_sub(1),
            CodeToken::Punct('(') => paren_depth += 1,
            CodeToken::Punct(')') => paren_depth = paren_depth.saturating_sub(1),
            CodeToken::Punct(';') if brace_depth == 0 && bracket_depth == 0 && paren_depth == 0 => {
                return Some(j);
            }
            _ => {}
        }
        j += 1;
    }
    None
}

fn collect_lock_type_aliases(tokens: &[CodeToken]) -> BTreeSet<String> {
    let mut alias_defs: Vec<(String, Vec<String>)> = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let is_attr =
            i > 0 && matches!(tokens[i - 1], CodeToken::Punct('#') | CodeToken::Punct('.'));
        if !is_attr
            && i + 3 < tokens.len()
            && matches!(&tokens[i], CodeToken::Ident(id) if id == "type")
        {
            if let CodeToken::Ident(alias_name) = &tokens[i + 1] {
                if let Some(semi) = scan_stmt_end(tokens, i + 2) {
                    let (mut d, mut eq_idx) = ([0usize; 4], None);
                    for k in i + 2..semi {
                        let top = d[0] == 0 && d[2] == 0 && d[3] == 0;
                        match &tokens[k] {
                            CodeToken::Punct('{') => d[0] += 1,
                            CodeToken::Punct('}') => d[0] = d[0].saturating_sub(1),
                            CodeToken::Punct('<') if top => d[1] += 1,
                            CodeToken::Punct('>')
                                if top
                                    && !matches!(
                                        tokens.get(k - 1),
                                        Some(CodeToken::Punct('-'))
                                    ) =>
                            {
                                d[1] = d[1].saturating_sub(1);
                            }
                            CodeToken::Punct('(') => d[2] += 1,
                            CodeToken::Punct(')') => d[2] = d[2].saturating_sub(1),
                            CodeToken::Punct('[') => d[3] += 1,
                            CodeToken::Punct(']') => d[3] = d[3].saturating_sub(1),
                            CodeToken::Punct('=') if top && d[1] == 0 => {
                                eq_idx = Some(k);
                                break;
                            }
                            _ => {}
                        }
                    }
                    if let Some(eq) = eq_idx {
                        let rhs_idents = tokens[eq + 1..semi]
                            .iter()
                            .filter_map(|t| match t {
                                CodeToken::Ident(id) => Some(id.clone()),
                                _ => None,
                            })
                            .collect();
                        alias_defs.push((alias_name.clone(), rhs_idents));
                    }
                }
            }
        } else if !is_attr && matches!(&tokens[i], CodeToken::Ident(id) if id == "use") {
            if let Some(semi) = scan_stmt_end(tokens, i + 1) {
                for k in i + 1..semi.saturating_sub(2) {
                    if let (
                        CodeToken::Ident(src),
                        CodeToken::Ident(as_kw),
                        CodeToken::Ident(alias),
                    ) = (&tokens[k], &tokens[k + 1], &tokens[k + 2])
                    {
                        if as_kw == "as" && alias != "_" {
                            alias_defs.push((alias.clone(), vec![src.clone()]));
                        }
                    }
                }
                i = semi;
            }
        }
        i += 1;
    }

    let mut lock_aliases = BTreeSet::new();
    loop {
        let mut added = false;
        for (name, rhs) in &alias_defs {
            if !lock_aliases.contains(name)
                && rhs
                    .iter()
                    .any(|id| id == "Mutex" || id == "RwLock" || lock_aliases.contains(id))
            {
                lock_aliases.insert(name.clone());
                added = true;
            }
        }
        if !added {
            break;
        }
    }
    lock_aliases
}

pub(super) fn has_static_mutex_or_rwlock(tokens: &[CodeToken]) -> bool {
    let lock_aliases = collect_lock_type_aliases(tokens);
    let mut i = 0;
    while i < tokens.len() {
        let is_non_item = i > 0
            && matches!(
                tokens[i - 1],
                CodeToken::Punct('\'') | CodeToken::Punct('#')
            );
        if !is_non_item && matches!(&tokens[i], CodeToken::Ident(id) if id == "static") {
            let end = scan_stmt_end(tokens, i + 1).unwrap_or(tokens.len());
            if tokens[i + 1..end].iter().any(|t| {
                matches!(
                    t,
                    CodeToken::Ident(id)
                        if id == "Mutex" || id == "RwLock" || lock_aliases.contains(id)
                )
            }) {
                return true;
            }
            i = end;
        }
        i += 1;
    }
    false
}

pub(super) fn has_any_mutex_or_rwlock(tokens: &[CodeToken]) -> bool {
    let lock_aliases = collect_lock_type_aliases(tokens);
    tokens.iter().any(|t| {
        matches!(
            t,
            CodeToken::Ident(id) if id == "Mutex" || id == "RwLock" || lock_aliases.contains(id)
        )
    })
}

fn stmt_has_wildcard_infra_reexport(stmt: &[CodeToken]) -> bool {
    let mut stack: Vec<Vec<String>> = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    for tok in stmt {
        match tok {
            CodeToken::Ident(id) => cur.push(id.clone()),
            CodeToken::DoubleColon => {}
            CodeToken::Punct('{') => {
                stack.push(std::mem::take(&mut cur));
            }
            CodeToken::Punct(',') => cur.clear(),
            CodeToken::Punct('}') => {
                cur = stack.pop().unwrap_or_default();
            }
            CodeToken::Punct('*') => {
                let mut full: Vec<&str> = stack
                    .iter()
                    .flatten()
                    .chain(&cur)
                    .map(String::as_str)
                    .collect();
                full.retain(|s| !s.is_empty());
                let is_crate_infra = full.starts_with(&["crate", "infra"]);
                let is_super_infra = full
                    .iter()
                    .position(|&s| s != "super")
                    .is_some_and(|idx| idx > 0 && full[idx] == "infra");
                if is_crate_infra || is_super_infra {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

pub(super) fn has_wildcard_infra_pub_use(tokens: &[CodeToken]) -> bool {
    let mut i = 0;
    while i + 1 < tokens.len() {
        let is_attr =
            i > 0 && matches!(tokens[i - 1], CodeToken::Punct('#') | CodeToken::Punct('.'));
        if !is_attr && matches!(&tokens[i], CodeToken::Ident(p) if p == "pub") {
            let mut u_idx = i + 1;
            if matches!(tokens.get(u_idx), Some(CodeToken::Punct('('))) {
                let mut paren_depth = 0usize;
                while u_idx < tokens.len() {
                    match tokens[u_idx] {
                        CodeToken::Punct('(') => paren_depth += 1,
                        CodeToken::Punct(')') => {
                            paren_depth = paren_depth.saturating_sub(1);
                            u_idx += 1;
                            if paren_depth == 0 {
                                break;
                            }
                            continue;
                        }
                        _ => {}
                    }
                    u_idx += 1;
                }
            }
            if matches!(tokens.get(u_idx), Some(CodeToken::Ident(u)) if u == "use") {
                let start = u_idx + 1;
                let end = scan_stmt_end(tokens, start).unwrap_or(tokens.len());
                if stmt_has_wildcard_infra_reexport(&tokens[start..end]) {
                    return true;
                }
                i = end;
            }
        }
        i += 1;
    }
    false
}

pub(super) fn contains_storage_marker(lit: &str) -> bool {
    lit.contains("opencode.db")
        || lit.contains("history.db")
        || lit.contains("conversation_summaries.db")
        || lit.contains("antigravity-oauth-token")
}

fn backend_kind_variants() -> &'static BTreeSet<String> {
    static VARIANTS: OnceLock<BTreeSet<String>> = OnceLock::new();
    VARIANTS.get_or_init(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let src = fs::read_to_string(root.join("crates/frontal-core/src/backend.rs")).unwrap();
        extract_enum_variants(&src, "BackendKind")
    })
}

pub(super) fn has_backend_kind_variant(tokens: &[CodeToken], literals: &[String]) -> bool {
    let variants = backend_kind_variants();
    let lower_variants: BTreeSet<String> = variants
        .iter()
        .map(|v| v.to_ascii_lowercase())
        .chain(std::iter::once("open-code".to_string()))
        .collect();
    let has_parse_lit = literals
        .iter()
        .any(|lit| lower_variants.contains(lit.trim().to_ascii_lowercase().as_str()));
    for w in tokens.windows(3) {
        if matches!((&w[0], &w[1]), (CodeToken::Ident(ty), CodeToken::DoubleColon) if ty == "BackendKind")
        {
            match &w[2] {
                CodeToken::Ident(var) if variants.contains(var) => return true,
                CodeToken::Punct('{') | CodeToken::Punct('*') => return true,
                _ => {}
            }
        }
    }
    has_parse_lit
        && tokens.windows(4).any(|w| {
            matches!(
                (&w[0], &w[1], &w[2], &w[3]),
                (
                    CodeToken::Ident(ty),
                    CodeToken::DoubleColon,
                    CodeToken::Ident(fn_name),
                    CodeToken::Punct('(')
                ) if ty == "BackendKind" && fn_name == "parse"
            )
        })
}

fn skip_rust_non_code(bytes: &[u8], i: usize) -> Option<usize> {
    let n = bytes.len();
    if i >= n {
        return None;
    }
    let ch = bytes[i];
    if ch == b'/' && i + 1 < n && bytes[i + 1] == b'/' {
        let mut j = i + 2;
        while j < n && bytes[j] != b'\n' {
            j += 1;
        }
        return Some(j);
    }
    if ch == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
        let mut j = i + 2;
        let mut depth = 1usize;
        while j < n && depth > 0 {
            if j + 1 < n && bytes[j] == b'/' && bytes[j + 1] == b'*' {
                depth += 1;
                j += 2;
            } else if j + 1 < n && bytes[j] == b'*' && bytes[j + 1] == b'/' {
                depth -= 1;
                j += 2;
            } else {
                j += 1;
            }
        }
        return Some(j);
    }
    if ch == b'\'' {
        if i + 2 < n && bytes[i + 1] != b'\\' && bytes[i + 2] == b'\'' {
            return Some(i + 3);
        }
        if i + 1 < n && bytes[i + 1] == b'\\' {
            let mut j = i + 2;
            while j < n && j - i <= 10 && bytes[j] != b'\n' && bytes[j] != b'\'' {
                j += 1;
            }
            if j < n && bytes[j] == b'\'' {
                return Some(j + 1);
            }
        }
    }
    let prev_ident = i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
    let is_raw = !prev_ident
        && (ch == b'r' || ((ch == b'b' || ch == b'c') && i + 1 < n && bytes[i + 1] == b'r'));
    if is_raw {
        let r_idx = if ch == b'r' { i } else { i + 1 };
        let mut h = r_idx + 1;
        while h < n && bytes[h] == b'#' {
            h += 1;
        }
        if h < n && bytes[h] == b'"' {
            let hashes = h - (r_idx + 1);
            let mut j = h + 1;
            while j < n {
                if bytes[j] == b'"'
                    && j + 1 + hashes <= n
                    && bytes[j + 1..j + 1 + hashes].iter().all(|&b| b == b'#')
                {
                    return Some(j + 1 + hashes);
                }
                j += 1;
            }
            return Some(n);
        }
    }
    if ch == b'"' {
        let mut j = i + 1;
        while j < n {
            if bytes[j] == b'\\' {
                j += 2;
                continue;
            }
            if bytes[j] == b'"' {
                return Some(j + 1);
            }
            j += 1;
        }
        return Some(n);
    }
    None
}

fn is_cfg_test_attr(attr_body: &str) -> bool {
    let compact: String = attr_body.chars().filter(|c| !c.is_whitespace()).collect();
    if !compact.starts_with("cfg(") || !compact.ends_with(')') {
        return false;
    }
    let inner = &compact[4..compact.len() - 1];
    if inner == "test" {
        return true;
    }
    if let Some(rest) = inner.strip_prefix("all(").and_then(|s| s.strip_suffix(')')) {
        return rest.split(',').any(|part| part == "test");
    }
    false
}

fn scan_attr_end(bytes: &[u8], open_bracket: usize) -> Option<usize> {
    let mut j = open_bracket + 1;
    let mut depth = 1usize;
    while j < bytes.len() && depth > 0 {
        if let Some(next) = skip_rust_non_code(bytes, j) {
            j = next;
            continue;
        }
        match bytes[j] {
            b'[' => depth += 1,
            b']' => depth -= 1,
            _ => {}
        }
        j += 1;
    }
    if depth == 0 {
        Some(j)
    } else {
        None
    }
}

pub(super) fn strip_cfg_test_items(content: &str) -> String {
    let bytes = content.as_bytes();
    let n = bytes.len();
    let mut out = String::with_capacity(n);
    let mut i = 0usize;

    while i < n {
        if let Some(next) = skip_rust_non_code(bytes, i) {
            out.push_str(&content[i..next]);
            i = next;
            continue;
        }
        if bytes[i] == b'#' {
            let mut j = i + 1;
            while j < n && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < n && bytes[j] == b'[' {
                if let Some(attr_end) = scan_attr_end(bytes, j) {
                    let body = &content[j + 1..attr_end - 1];
                    if is_cfg_test_attr(body) {
                        let mut k = attr_end;
                        loop {
                            while k < n && bytes[k].is_ascii_whitespace() {
                                k += 1;
                            }
                            if k < n && bytes[k] == b'#' {
                                let mut nb = k + 1;
                                while nb < n && bytes[nb].is_ascii_whitespace() {
                                    nb += 1;
                                }
                                if nb < n && bytes[nb] == b'[' {
                                    if let Some(next_end) = scan_attr_end(bytes, nb) {
                                        k = next_end;
                                        continue;
                                    }
                                }
                            }
                            break;
                        }
                        let mut brace_depth = 0usize;
                        let mut saw_brace = false;
                        while k < n {
                            if let Some(next) = skip_rust_non_code(bytes, k) {
                                k = next;
                                continue;
                            }
                            match bytes[k] {
                                b'{' => {
                                    brace_depth += 1;
                                    saw_brace = true;
                                    k += 1;
                                }
                                b'}' => {
                                    brace_depth = brace_depth.saturating_sub(1);
                                    k += 1;
                                    if saw_brace && brace_depth == 0 {
                                        break;
                                    }
                                }
                                b';' if !saw_brace => {
                                    k += 1;
                                    break;
                                }
                                _ => k += 1,
                            }
                        }
                        for &b in &bytes[i..k] {
                            if b == b'\n' {
                                out.push('\n');
                            }
                        }
                        i = k;
                        continue;
                    }
                }
            }
        }
        let ch = content[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}
