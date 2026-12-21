//! Per-request metadata for the stateless 2026-07-28 transport.
use super::{err, oauth};
use serde_json::Value;
use std::collections::BTreeSet;
use waja_util::Result;

pub(super) fn encode(text: &str) -> String {
    if text.trim() == text
        && text.bytes().all(|c| matches!(c, 0x20..=0x7e | b'\t'))
        && !(text.starts_with("=?base64?") && text.ends_with("?="))
    {
        text.to_owned()
    } else {
        format!("=?base64?{}?=", oauth::base64(text.as_bytes(), false))
    }
}

pub(super) fn recognized(v: &Value) -> bool {
    matches!(v["error"]["code"].as_i64(), Some(-32020 | -32021 | -32022 | -32601))
}

// Validate every annotation, including absent optional parameters. A header
// can only be reached by a direct chain of object properties.
pub(super) fn parameters(schema: &Value, args: &Value) -> Result<Vec<(String, String)>> {
    let mut result = vec![];
    let mut seen = BTreeSet::new();
    let mut stack = vec![(schema, args, false, true)];
    while let Some((node, value, property, reachable)) = stack.pop() {
        if let Some(h) = node.get("x-mcp-header") {
            let h = h.as_str().unwrap_or_default();
            if !property
                || !reachable
                || h.is_empty()
                || !h
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
                || !seen.insert(h.to_ascii_lowercase())
                || !matches!(node["type"].as_str(), Some("integer" | "string" | "boolean"))
            {
                return Err(err("Invalid MCP parameter header annotation"));
            }
            if !value.is_null() {
                let v = match value {
                    Value::String(t) => encode(t),
                    Value::Bool(b) => b.to_string(),
                    Value::Number(n) => n
                        .as_i64()
                        .filter(|v| v.unsigned_abs() <= 9_007_199_254_740_991)
                        .ok_or_else(|| err("MCP header integer outside the safe range"))?
                        .to_string(),
                    _ => return Err(err("Invalid MCP parameter header value")),
                };
                result.push((format!("Mcp-Param-{h}"), v));
            }
        }
        if let Some(map) = node.as_object() {
            for (key, child) in map {
                match key.as_str() {
                    "properties" | "patternProperties" | "$defs" | "definitions" | "dependentSchemas"
                    | "dependencies" => {
                        for (name, p) in child.as_object().into_iter().flatten() {
                            stack.push((p, &value[name], true, reachable && key == "properties"));
                        }
                    }
                    "items"
                    | "prefixItems"
                    | "contains"
                    | "additionalItems"
                    | "additionalProperties"
                    | "oneOf"
                    | "allOf"
                    | "anyOf"
                    | "not"
                    | "if"
                    | "then"
                    | "else"
                    | "propertyNames"
                    | "unevaluatedProperties"
                    | "unevaluatedItems"
                    | "contentSchema" => {
                        stack.push((child, &Value::Null, false, false));
                    }
                    _ => {}
                }
            }
        } else if let Some(nodes) = node.as_array() {
            for p in nodes {
                stack.push((p, &Value::Null, false, false))
            }
        }
    }
    Ok(result)
}
