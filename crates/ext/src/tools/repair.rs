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
        let spec = &properties[&key];
        if spec.is_null()
            && (tool.parameters["additionalProperties"] == false || tool.name == "terminal" && key != "progress")
        {
            return Err(Error::Runtime(format!(
                "Unsupported argument '{key}' for {}. Nothing ran.",
                tool.name
            )));
        }
        if let Some(kind) = spec["type"].as_str() {
            if kind == "boolean"
                && let Some(s) = value.as_str()
                && let Ok(flag) = s.trim().to_ascii_lowercase().parse::<bool>()
            {
                value = flag.into();
                changed = true;
            }
            if matches!(kind, "integer" | "array" | "object")
                && let Some(s) = value.as_str()
                && let Ok(v) = serde_json::from_str(s.trim())
            {
                value = v;
                changed = true;
            }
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
        for key in required.iter().filter_map(Value::as_str) {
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
