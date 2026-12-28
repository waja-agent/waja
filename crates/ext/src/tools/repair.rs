//! Canonicalize only unambiguous model mistakes, before titles or permission prompts.
use super::{Error, Result, Settings, Tool, Value};

pub(super) fn find<'a>(tools: &'a [Tool], name: &str) -> Result<&'a Tool> {
    let lookup = |name: &str| tools.iter().find(|t| t.name == name);
    if let Some(tool) = lookup(name) {
        return Ok(tool);
    }
    let lower = name.to_ascii_lowercase();
    let canonical = match lower.as_str() {
        "bash" | "shell" | "run_command" => "terminal",
        "read_file" => "read",
        "edit_file" => "edit",
        "write_file" => "write",
        "apply_patch" => "patch",
        _ => &lower,
    };
    lookup(canonical).ok_or_else(|| super::unknown(name, tools))
}

fn alias(tool: &str, key: &str) -> &'static str {
    match (tool, key) {
        ("terminal", "cmd" | "script") => "command",
        ("read" | "edit" | "write", "filePath" | "file_path" | "filename") => "path",
        ("edit", "oldString" | "old_string") => "old_text",
        ("edit", "newString" | "new_string") => "new_text",
        ("edit", "replaceAll") => "replace_all",
        ("patch", "patchText" | "patch_text" | "input") => "patch",
        _ => "",
    }
}

/// The `timeout` that the shells of other agents take, which count it in milliseconds, as `wait_seconds`.
fn stay(timeout: &Value, longest: i64) -> Result<Value> {
    let given = match timeout {
        Value::String(text) => text.trim().parse().ok(),
        other => other.as_i64(),
    };
    let given = given
        .filter(|n| *n > 0)
        .ok_or_else(|| Error::Runtime("Expected a number of milliseconds for terminal.timeout. Nothing ran.".into()))?;
    let seconds = if given > longest {
        given.div_euclid(1000).max(1)
    } else {
        given
    };
    Ok(seconds.min(longest).into())
}

/// The address that `open` of the browser was given as its `target`, moved to `text`. Done here, before
/// the permission rules look at the call: they judge the address in `text`.
fn address(args: &mut Settings) -> bool {
    let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or_default();
    let target = text("target");
    if text("action") != "open" || !text("text").is_empty() || !target.starts_with("http") {
        return false;
    }
    let target = target.to_owned();
    args.insert("text".into(), target.into());
    args.insert("target".into(), 0.into());
    true
}

pub(super) fn arguments(tool: &Tool, raw: &Value) -> Result<(Settings, bool)> {
    let mut parsed = match raw {
        Value::Null => Value::Object(Settings::new()),
        Value::String(s) if s.is_empty() => Value::Object(Settings::new()),
        Value::String(s) => serde_json::from_str(s)?,
        Value::Object(_) => raw.clone(),
        _ => return Err(Error::Runtime("The arguments are not a JSON string".into())),
    };
    let mut changed = raw.is_object();
    if let Some(s) = parsed.as_str() {
        parsed = serde_json::from_str(s)?;
        changed = true;
    }
    let Value::Object(args) = parsed else {
        return Err(Error::Runtime("The arguments are not a JSON object".into()));
    };
    // Existing extensions own their validation. Provider-only required fields
    // (such as progress on delegate) can legitimately be absent at runtime.
    let native = super::builtin(tool);
    if !native && tool.name != "terminal" {
        let mut input = Value::Object(args);
        changed |= nested(&mut input, &tool.parameters);
        let Value::Object(mut args) = input else {
            return Err(Error::Runtime("Expected an argument object".into()));
        };
        if tool.name == "browser" {
            changed |= address(&mut args);
        }
        return Ok((args, changed));
    }
    let properties = &tool.parameters["properties"];
    let mut output = Settings::new();
    for (mut key, mut value) in args {
        let canonical = alias(&tool.name, &key);
        if !canonical.is_empty() && properties.get(canonical).is_some() && properties.get(&key).is_none() {
            key = canonical.to_owned();
            changed = true;
        }
        if tool.name == "terminal"
            && matches!(key.as_str(), "timeout" | "timeout_ms")
            && let Some(longest) = properties["wait_seconds"]["maximum"].as_i64()
        {
            value = stay(&value, longest)?;
            key = "wait_seconds".into();
            changed = true;
        }
        let spec = &properties[&key];
        if spec.is_null()
            && (tool.parameters["additionalProperties"] == false || tool.name == "terminal" && key != "progress")
        {
            return Err(Error::Runtime(format!(
                "Unsupported argument '{key}' for {}. Nothing ran.",
                tool.name
            )));
        }
        changed |= descend(&mut value, spec, &tool.parameters, 0);
        if let Some(kind) = spec["type"].as_str() {
            let valid = match kind {
                "string" => value.is_string(),
                "integer" => value.is_i64(),
                "boolean" => value.is_boolean(),
                "array" => value.is_array(),
                "object" => value.is_object(),
                _ => true,
            };
            if !valid
                && tool.name == "terminal"
                && key == "session"
                && let Some(text) = value.as_str()
            {
                return Err(Error::Runtime(format!("Invalid session number '{text}'")));
            }
            if !valid
                || spec["minimum"]
                    .as_i64()
                    .is_some_and(|min| value.as_i64().is_none_or(|v| v < min))
            {
                return Err(Error::Runtime(format!("Expected {kind} for {}.{key}", tool.name)));
            }
        }
        if output.insert(key.clone(), value).is_some() {
            return Err(Error::Runtime(format!("Conflicting arguments for {key}")));
        }
    }
    // Some gateways repeat the turn id in both optional fields. Only
    // normalize identical values for a read-only preview, never a restore.
    if native
        && tool.name == "revert"
        && output.get("preview") == Some(&Value::Bool(true))
        && output.contains_key("turn_id")
        && output.get("id") == output.get("turn_id")
    {
        output.remove("id");
        changed = true;
    }
    if native && let Some(required) = tool.parameters["required"].as_array() {
        // a front end asks the model for these, and nothing is to fail for want of words to the user
        let told = |key: &&str| matches!(*key, "description" | "progress") || (tool.name == "todo" && *key == "title");
        for key in required.iter().filter_map(Value::as_str).filter(|key| !told(key)) {
            if !output.contains_key(key) {
                return Err(Error::Runtime(format!("Missing argument {key}")));
            }
        }
    }
    if tool.name == "terminal"
        && output
            .get("command")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty())
        && output
            .get("input")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty())
    {
        return Err(Error::Runtime(
            "Send either command or input, not both. Nothing ran.".into(),
        ));
    }
    Ok((output, changed))
}

/// Repair only a single, determinate type. Validation remains the caller's
/// responsibility. Never resolve external references or guess a union branch.
pub(crate) fn nested(value: &mut Value, rule: &Value) -> bool {
    descend(value, rule, rule, 0)
}
fn descend(v: &mut Value, spec: &Value, root: &Value, depth: u8) -> bool {
    if depth > 6 || v.is_null() {
        return false;
    }
    if let Some(r) = spec["$ref"].as_str() {
        return r
            .strip_prefix('#')
            .filter(|p| p.starts_with('/'))
            .and_then(|p| root.pointer(p))
            .is_some_and(|s| descend(v, s, root, depth + 1));
    }
    if spec.get("allOf").is_some() {
        return false;
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(branches) = spec[key].as_array() {
            let mut choices = branches.iter().filter(|b| b["type"] != "null");
            let Some(one) = choices.next() else { return false };
            return choices.next().is_none() && descend(v, one, root, depth + 1);
        }
    }
    let kind = if let Some(types) = spec["type"].as_array() {
        let mut choices = types.iter().filter(|t| **t != "null");
        let first = choices.next().and_then(Value::as_str);
        if choices.next().is_some() {
            return false;
        }
        first
    } else {
        spec["type"].as_str()
    };
    let mut changed = false;
    if let Some(s) = v.as_str() {
        let parsed = match kind {
            Some("boolean") => s.trim().to_ascii_lowercase().parse::<bool>().ok().map(Value::Bool),
            Some("integer" | "number" | "object" | "array") => {
                serde_json::from_str::<Value>(s.trim()).ok().filter(|p| match kind {
                    Some("integer") => p.is_i64() || p.is_u64(),
                    Some("number") => p.is_number(),
                    Some("array") => p.is_array(),
                    _ => p.is_object(),
                })
            }
            _ => None,
        };
        if let Some(parsed) = parsed {
            *v = parsed;
            changed = true;
        }
    }
    match v {
        Value::Object(map) => {
            for (k, child) in map {
                let rule = spec["properties"].get(k).or_else(|| {
                    spec.get("additionalProperties")
                        .filter(|v| v.is_object() && spec.get("patternProperties").is_none())
                });
                if let Some(rule) = rule {
                    changed |= descend(child, rule, root, depth + 1);
                }
            }
        }
        Value::Array(items) => {
            for (i, child) in items.iter_mut().enumerate() {
                let rule = spec["prefixItems"].get(i).or_else(|| {
                    if spec["items"].is_array() {
                        spec["items"].get(i).or_else(|| spec.get("additionalItems"))
                    } else {
                        spec.get("items")
                    }
                });
                if let Some(rule) = rule {
                    changed |= descend(child, rule, root, depth + 1);
                }
            }
        }
        _ => (),
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn nested_arrays_local_refs_and_maps() {
        let schema = json!({"$defs":{"line":{"type":"array","prefixItems":[{"type":"integer"},{"type":"boolean"}]}},
            "type":"object","additionalProperties":{"$ref":"#/$defs/line"}});
        let mut v = json!({"a":"[\"1\",\"false\"]","b":["2","TRUE"]});
        assert!(nested(&mut v, &schema));
        assert_eq!(v, json!({"a":[1,false],"b":[2,true]}));
        assert!(!nested(&mut v, &schema));
        crate::tools::schema::check(&schema, Some(&v)).unwrap();
    }
    #[test]
    fn ambiguous_or_recursive_rules_do_not_guess() {
        for rule in [
            json!({"oneOf":[{"type":"integer"},{"type":"boolean"}]}),
            json!({"$defs":{"v":{"$ref":"#/$defs/v"}},"$ref":"#/$defs/v"}),
            json!({"type":["string","integer"]}),
        ] {
            let mut v = json!("1");
            assert!(!nested(&mut v, &rule));
            assert_eq!(v, "1");
        }
    }
}
