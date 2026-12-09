use std::collections::HashMap;

use serde_json::Value;

use crate::core::gzip::{decode_base64, inflate_gzip};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelCatalog {
    limits: HashMap<String, u64>,
}

impl ModelCatalog {
    pub fn parse_catalog(raw: &str) -> Option<Self> {
        Self::parse_catalog_detailed(raw).ok()
    }

    pub fn parse_catalog_detailed(raw: &str) -> Result<Self, String> {
        let root: Value =
            serde_json::from_str(raw).map_err(|err| format!("catalog json parse error: {err}"))?;
        let payload = extract_catalog_payload(&root)?;
        let mut limits = HashMap::new();
        collect_limits(&payload, &mut limits);
        if limits.is_empty() {
            return Err(String::from(
                "catalog contained no valid model context limits",
            ));
        }
        Ok(Self { limits })
    }

    pub fn get(&self, model_key: &str) -> Option<u64> {
        self.limits.get(model_key).copied()
    }

    pub fn is_empty(&self) -> bool {
        self.limits.is_empty()
    }

    pub fn merge(&mut self, other: Self) {
        for (key, value) in other.limits {
            self.limits.entry(key).or_insert(value);
        }
    }
}

fn extract_catalog_payload(root: &Value) -> Result<Value, String> {
    if let Some(base) = root.get("base") {
        return decode_base_field(base);
    }
    if let Some(body) = root.get("body") {
        return match body {
            Value::String(text) => serde_json::from_str(text)
                .map_err(|err| format!("catalog body json parse error: {err}")),
            Value::Object(_) | Value::Array(_) => Ok(body.clone()),
            _ => Err(String::from("catalog body field has unsupported type")),
        };
    }
    if root.is_object() || root.is_array() {
        return Ok(root.clone());
    }
    Err(String::from("unsupported catalog root format"))
}

fn decode_base_field(base: &Value) -> Result<Value, String> {
    match base {
        Value::String(text) => {
            if let Ok(parsed) = serde_json::from_str::<Value>(text) {
                if parsed.is_array() || parsed.is_object() {
                    return Ok(parsed);
                }
            }
            let compressed = decode_base64(text)?;
            let decompressed = inflate_gzip(&compressed)?;
            serde_json::from_slice(&decompressed)
                .map_err(|err| format!("catalog v5 decompressed json error: {err}"))
        }
        Value::Array(_) | Value::Object(_) => Ok(base.clone()),
        _ => Err(String::from("catalog base field has unsupported type")),
    }
}

fn collect_limits(payload: &Value, limits: &mut HashMap<String, u64>) {
    match payload {
        Value::Object(providers) => {
            for (provider_id, provider) in providers {
                collect_provider_models(provider_id, provider, limits);
            }
        }
        Value::Array(entries) => {
            for entry in entries {
                let provider_id = entry
                    .get("info")
                    .and_then(|info| info.get("id"))
                    .and_then(Value::as_str)
                    .or_else(|| entry.get("id").and_then(Value::as_str))
                    .unwrap_or("");
                collect_provider_models(provider_id, entry, limits);
            }
        }
        _ => {}
    }
}

fn collect_provider_models(
    default_provider_id: &str,
    provider: &Value,
    limits: &mut HashMap<String, u64>,
) {
    let Some(models) = provider.get("models") else {
        return;
    };
    match models {
        Value::Object(map) => {
            for (model_id, model) in map {
                insert_model_limit(default_provider_id, model_id, model, limits);
            }
        }
        Value::Array(list) => {
            for model in list {
                let provider_id = model
                    .get("providerID")
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty())
                    .unwrap_or(default_provider_id);
                let primary_id = model.get("id").and_then(Value::as_str).unwrap_or("");
                let secondary_id = model.get("modelID").and_then(Value::as_str).unwrap_or("");
                if !primary_id.is_empty() {
                    insert_model_limit(provider_id, primary_id, model, limits);
                }
                if !secondary_id.is_empty() && secondary_id != primary_id {
                    insert_model_limit(provider_id, secondary_id, model, limits);
                }
            }
        }
        _ => {}
    }
}

fn insert_model_limit(
    provider_id: &str,
    model_id: &str,
    model: &Value,
    limits: &mut HashMap<String, u64>,
) {
    let Some(context) = model
        .get("limit")
        .and_then(|limit| limit.get("context"))
        .and_then(Value::as_u64)
        .filter(|context| *context > 0)
    else {
        return;
    };
    if !provider_id.is_empty() {
        limits.insert(format!("{provider_id}/{model_id}").to_lowercase(), context);
    }
    limits.entry(model_id.to_lowercase()).or_insert(context);
}
