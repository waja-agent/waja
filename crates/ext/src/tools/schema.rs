//! Bounded JSON Schema subset. Unknown constraints fail before the program runs.
use serde_json::Value;
use waja_util::{Error, Result};
fn invalid() -> Error {
    Error::Runtime("Invalid or unsupported result schema".into())
}

pub(super) fn check(schema: &Value, value: Option<&Value>) -> Result<()> {
    if schema.to_string().len() > 16384 {
        return Err(invalid());
    }
    visit(schema, value, 0)
}
fn visit(schema: &Value, value: Option<&Value>, depth: usize) -> Result<()> {
    if depth > 12 {
        return Err(invalid());
    }
    let fields = schema.as_object().ok_or_else(invalid)?;
    for (key, rule) in fields {
        let ok = match key.as_str() {
            "title" | "description" if rule.is_string() => true,
            "type" => {
                let kind = rule.as_str().ok_or_else(invalid)?;
                if !matches!(
                    kind,
                    "object" | "array" | "number" | "integer" | "string" | "boolean" | "null"
                ) {
                    return Err(invalid());
                }
                value.is_none_or(|v| match kind {
                    "object" => v.is_object(),
                    "array" => v.is_array(),
                    "integer" => v.is_u64() || v.is_i64(),
                    "number" => v.is_number(),
                    "boolean" => v.is_boolean(),
                    "string" => v.is_string(),
                    _ => v.is_null(),
                })
            }
            "properties" => {
                for (name, sub) in rule.as_object().ok_or_else(invalid)? {
                    visit(sub, value.and_then(|v| v.get(name)), depth + 1)?;
                }
                true
            }
            "required" => {
                let names = rule.as_array().ok_or_else(invalid)?;
                if names.iter().any(|n| !n.is_string()) {
                    return Err(invalid());
                }
                value
                    .and_then(Value::as_object)
                    .is_none_or(|obj| names.iter().all(|n| obj.contains_key(n.as_str().unwrap())))
            }
            "additionalProperties" if rule.is_boolean() => {
                rule == true
                    || value
                        .and_then(Value::as_object)
                        .is_none_or(|obj| obj.keys().all(|k| schema["properties"].get(k).is_some()))
            }
            "enum" if rule.as_array().is_some_and(|a| !a.is_empty()) => {
                value.is_none_or(|v| rule.as_array().unwrap().contains(v))
            }
            "const" => value.is_none_or(|v| v == rule),
            "items" => {
                if let Some(items) = value.and_then(Value::as_array) {
                    for item in items {
                        visit(rule, Some(item), depth + 1)?
                    }
                } else {
                    visit(rule, None, depth + 1)?
                }
                true
            }
            "minimum" | "maximum" => {
                let bound = rule.as_f64().ok_or_else(invalid)?;
                value
                    .and_then(Value::as_f64)
                    .is_none_or(|n| if key == "minimum" { n >= bound } else { n <= bound })
            }
            "minItems" | "maxItems" | "minLength" | "maxLength" => {
                let bound = rule.as_u64().ok_or_else(invalid)?;
                let len = if key.ends_with("Items") {
                    value.and_then(Value::as_array).map(Vec::len)
                } else {
                    value.and_then(Value::as_str).map(|s| s.chars().count())
                };
                len.is_none_or(|n| {
                    if key.starts_with("min") {
                        n as u64 >= bound
                    } else {
                        n as u64 <= bound
                    }
                })
            }
            _ => return Err(invalid()),
        };
        if !ok {
            return Err(Error::Runtime(format!("Result violates schema constraint {key}")));
        }
    }
    Ok(())
}
