use std::env;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags};

use crate::model_catalog::ModelCatalog;

const CATALOG_KEY_PATTERN: &str = "models-dev:%:catalog";

pub fn default_path() -> Option<PathBuf> {
    if let Ok(data_home) = env::var("XDG_DATA_HOME") {
        let candidate = PathBuf::from(data_home)
            .join("opencode")
            .join("opencode.db");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    env::var("HOME")
        .ok()
        .map(|home| PathBuf::from(home).join(".local/share/opencode/opencode.db"))
}

pub fn load_default() -> ModelCatalog {
    load_default_detailed().unwrap_or_default()
}

pub fn load_default_detailed() -> Result<ModelCatalog, String> {
    let path = default_path()
        .ok_or_else(|| String::from("opencode model catalog path could not be resolved"))?;
    load_from_path_detailed(&path)
}

pub fn load_from_path(path: &Path) -> Option<ModelCatalog> {
    load_from_path_detailed(path).ok()
}

pub fn spawn_catalog_loader(
    loader: fn() -> Result<ModelCatalog, String>,
    tx: tokio::sync::mpsc::Sender<Result<ModelCatalog, String>>,
) {
    tokio::spawn(async move {
        let mut last_result = Err(String::from("catalog load failed"));
        for attempt in 0..3 {
            let result = tokio::task::spawn_blocking(loader)
                .await
                .unwrap_or_else(|err| Err(format!("catalog task failed: {err}")));
            if let Ok(ref catalog) = result {
                if !catalog.is_empty() {
                    let _ = tx.send(result).await;
                    return;
                }
            }
            last_result = result;
            if attempt < 2 {
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
        }
        let _ = tx.send(last_result).await;
    });
}

pub fn load_from_path_detailed(path: &Path) -> Result<ModelCatalog, String> {
    if !path.is_file() {
        return Err(format!(
            "opencode catalog db not found at {}",
            path.display()
        ));
    }
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|err| format!("failed to open opencode catalog db: {err}"))?;
    connection
        .busy_timeout(Duration::from_millis(2_000))
        .map_err(|err| format!("failed to configure sqlite busy_timeout: {err}"))?;

    let mut stmt = connection
        .prepare("SELECT key, value FROM kv WHERE key LIKE ?1")
        .map_err(|err| format!("failed to query opencode kv table: {err}"))?;
    let rows = stmt
        .query_map([CATALOG_KEY_PATTERN], |row| {
            let key: String = row.get(0)?;
            let value: Value = row.get(1)?;
            Ok((key, value))
        })
        .map_err(|err| format!("failed to read opencode catalog rows: {err}"))?;

    let mut candidates: Vec<(u64, String, Value)> = Vec::new();
    for row in rows {
        let (key, value) = row.map_err(|err| format!("failed to decode catalog row: {err}"))?;
        let version = parse_catalog_key_version(&key);
        candidates.push((version, key, value));
    }
    if candidates.is_empty() {
        return Err(String::from(
            "no models-dev:*:catalog key found in opencode kv table",
        ));
    }

    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));

    let mut last_err = String::from("opencode catalog parsing failed");
    for (_, key, value) in candidates {
        let raw = match value {
            Value::Text(text) => text,
            Value::Blob(bytes) => match String::from_utf8(bytes) {
                Ok(text) => text,
                Err(err) => {
                    last_err = format!("{key}: invalid utf-8 catalog blob: {err}");
                    continue;
                }
            },
            _ => {
                last_err = format!("{key}: unsupported sqlite value type");
                continue;
            }
        };
        match ModelCatalog::parse_catalog_detailed(&raw) {
            Ok(catalog) => return Ok(catalog),
            Err(err) => {
                last_err = format!("{key}: {err}");
            }
        }
    }
    Err(last_err)
}

fn parse_catalog_key_version(key: &str) -> u64 {
    key.strip_prefix("models-dev:v")
        .and_then(|rest| rest.strip_suffix(":catalog"))
        .and_then(|digits| digits.parse::<u64>().ok())
        .unwrap_or(0)
}
