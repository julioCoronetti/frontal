use super::{danger_assessment, DangerAssessment, RiskCategory};

pub fn is_likely_sql(raw: &str) -> bool {
    tokenize_sql(raw).first().is_some_and(|first| {
        matches!(
            first.to_ascii_uppercase().as_str(),
            "SELECT" | "INSERT" | "UPDATE" | "DELETE" | "DROP" | "TRUNCATE" | "ALTER" | "CREATE"
        )
    })
}

pub fn check_sql_statement(raw: &str) -> Option<DangerAssessment> {
    let tokens = tokenize_sql(raw);
    let n = tokens.len();
    if n < 2 {
        return None;
    }
    for i in 0..n {
        let t1 = tokens[i].to_ascii_uppercase();
        if t1 == "DROP" && i + 1 < n {
            let t2 = tokens[i + 1].to_ascii_uppercase();
            if matches!(t2.as_str(), "DATABASE" | "SCHEMA" | "TABLE" | "VIEW") {
                let is_if_exists = tokens
                    .get(i + 2)
                    .is_some_and(|s| s.eq_ignore_ascii_case("IF"))
                    && tokens
                        .get(i + 3)
                        .is_some_and(|s| s.eq_ignore_ascii_case("EXISTS"));
                let target = if is_if_exists {
                    tokens.get(i + 4)
                } else {
                    tokens.get(i + 2)
                }
                .cloned()
                .unwrap_or_else(|| String::from("database entity"));
                return Some(danger_assessment(
                    RiskCategory::DestructiveSql,
                    raw,
                    target,
                    "Permanent drop of database schema or table",
                ));
            }
        }
        if t1 == "TRUNCATE" && i + 1 < n {
            let next = tokens[i + 1].to_ascii_uppercase();
            let target = if next == "TABLE" && i + 2 < n {
                tokens[i + 2].clone()
            } else {
                tokens[i + 1].clone()
            };
            return Some(danger_assessment(
                RiskCategory::DestructiveSql,
                raw,
                target,
                "Truncate operation erases all rows irreversibly",
            ));
        }
    }
    None
}

fn tokenize_sql(raw: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let (mut in_single, mut in_line_comment, mut in_block_comment) = (false, false, false);
    let chars: Vec<char> = raw.chars().collect();
    let mut rem: &[char] = &chars;

    while let Some((&ch, rest)) = rem.split_first() {
        if in_line_comment {
            if ch == '\n' {
                in_line_comment = false;
            }
            rem = rest;
            continue;
        }
        if in_block_comment {
            if ch == '*' && rest.first() == Some(&'/') {
                in_block_comment = false;
                rem = &rest[1..];
            } else {
                rem = rest;
            }
            continue;
        }
        if !in_single && ch == '/' && rest.first() == Some(&'*') {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            in_block_comment = true;
            rem = &rest[1..];
            continue;
        }
        if !in_single && ((ch == '-' && rest.first() == Some(&'-')) || ch == '#') {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            in_line_comment = true;
            rem = if ch == '-' { &rest[1..] } else { rest };
            continue;
        }
        if ch == '\'' {
            in_single = !in_single;
            rem = rest;
            continue;
        }
        if !in_single {
            if ch.is_alphanumeric() || ch == '_' || ch == '.' {
                current.push(ch);
            } else if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
        }
        rem = rest;
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}
