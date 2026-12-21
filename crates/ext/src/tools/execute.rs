//! Code Mode is a small ordered data-flow program, with no ambient host APIs.
//! Each child goes through the same RUN and INVOKE hooks as a top-level call.
use std::collections::HashSet;

use super::{ToolResult, run_recorded};
use serde::Deserialize;
use serde_json::{Value, json};
use waja_core::{App, config::Settings, kernel};
use waja_protocol::StepState;
use waja_util::{Error, Result};

tokio::task_local! {
    /// Describe the current child to Auto alongside the actual resolved arguments.
    /// This is context for classification only, never a grant.
    pub(crate) static EXECUTE_STEP: Value;
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Program {
    steps: Vec<Step>,
    #[serde(rename = "return")]
    returns: Option<Vec<String>>,
    output: Option<Settings>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    #[serde(rename = "as")]
    name: String,
    tool: String,
    args: Settings,
    #[serde(default)]
    format: Format,
}

#[derive(Default, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Format {
    #[default]
    Text,
    Json,
    Lines,
}

fn invalid() -> Error {
    Error::Runtime(
        "Invalid execute program. Use 1-8 distinct named steps and only backward references in non-terminal arguments."
            .into(),
    )
}

fn reference(v: &Value) -> Option<&str> {
    let map = v.as_object()?;
    if map.keys().any(|k| !matches!(k.as_str(), "$ref" | "path" | "type"))
        || map.get("path").is_some_and(|p| {
            p.as_array()
                .is_none_or(|a| a.len() > 16 || a.iter().any(|v| !v.is_string() && !v.is_u64()))
        })
        || map.get("type").is_some_and(|t| {
            !matches!(
                t.as_str(),
                Some("string" | "number" | "integer" | "boolean" | "array" | "object" | "null")
            )
        })
    {
        return None;
    }
    map.get("$ref")?.as_str()
}

fn resolve(spec: &Value, results: &Settings) -> Result<Value> {
    let name = reference(spec).ok_or_else(invalid)?;
    let mut result = results.get(name).ok_or_else(invalid)?;
    if let Some(path) = spec["path"].as_array() {
        for key in path {
            result = if let Some(index) = key.as_u64() {
                result.get(index as usize)
            } else {
                result.get(key.as_str().ok_or_else(invalid)?)
            }
            .ok_or_else(|| Error::Runtime(format!("No such path in step {name}")))?;
        }
    }
    let valid = match spec["type"].as_str() {
        Some("integer") => result.is_i64() || result.is_u64(),
        Some("number") => result.is_number(),
        Some("boolean") => result.is_boolean(),
        Some("string") => result.is_string(),
        Some("array") => result.is_array(),
        Some("object") => result.is_object(),
        Some("null") => result.is_null(),
        _ => true,
    };
    if !valid {
        return Err(Error::Runtime(format!(
            "Step {name} did not return the expected {}",
            spec["type"]
        )));
    }
    Ok(result.clone())
}

pub(super) async fn run(app: &App, args: Settings) -> Result<ToolResult> {
    let program: Program = serde_json::from_value(Value::Object(args))?;
    if !(1..=8).contains(&program.steps.len()) {
        return Err(invalid());
    }
    let mut names = HashSet::new();
    for step in &program.steps {
        if !matches!(
            step.tool.as_str(),
            "read" | "grep" | "glob" | "edit" | "write" | "patch" | "read_output" | "terminal"
        ) || (step.format == Format::Json
            && (step.tool != "read" || step.args.get("format").is_some_and(|v| v != "json")))
            || (step.format == Format::Lines && !matches!(step.tool.as_str(), "glob" | "grep"))
            || step.name.is_empty()
            || step.name.len() > 64
            || !step.name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            || step.args.values().any(|v| {
                v.is_object() && (step.tool == "terminal" || reference(v).is_none_or(|key| !names.contains(key)))
            })
            || !names.insert(step.name.as_str())
        {
            return Err(invalid());
        }
    }
    if program.returns.as_ref().is_some_and(|keys| {
        (keys.is_empty() && program.output.is_none())
            || keys
                .iter()
                .any(|k| !names.contains(k.as_str()) && !program.output.as_ref().is_some_and(|o| o.contains_key(k)))
    }) {
        return Err(Error::Runtime(
            "return must name existing steps or output fields. Omit return when using output alone.".into(),
        ));
    }
    if let Some(output) = &program.output
        && (output.is_empty()
            || output.len() > 32
            || output
                .values()
                .any(|spec| reference(spec).is_none_or(|k| !names.contains(k))))
    {
        return Err(Error::Runtime(r#"Use output like {"field":{"$ref":"stepName","path":["key",0],"type":"integer"}}. Reference an existing step."#.into()));
    }
    let mut results = Settings::new();
    let mut sources = Settings::new();
    for mut step in program.steps {
        if kernel::cancel(app).is_cancelled() {
            return Err(Error::Interrupted { partial: None });
        }
        let mut references = Settings::new();
        for (key, arg) in &mut step.args {
            if arg.is_object() {
                if let Some(source) = reference(arg).and_then(|name| sources.get(name)) {
                    references.insert(key.clone(), json!({"source":source,"selection":arg}));
                }
                *arg = resolve(arg, &results)?;
            }
        }
        if step.format == Format::Json {
            step.args.insert("format".into(), json!("json"));
            sources.insert(step.name.clone(), json!({"tool":"read","path":step.args.get("path")}));
        }
        let call = json!({"function":{"name":step.tool,"arguments":serde_json::to_string(&step.args)?}});
        let context = json!({"name":step.name,"resolved_arguments":references});
        let (result, outcome) = EXECUTE_STEP.scope(context, run_recorded(app, call)).await;
        let text = result?;
        if outcome != StepState::Ok {
            results.insert(step.name, text.into());
            let text = format!("Stopped at {} ({outcome:?})\n{}", step.tool, Value::Object(results));
            return match outcome {
                StepState::Blocked => Ok(ToolResult::blocked(text)),
                StepState::Skipped => Ok(ToolResult::skipped(text)),
                StepState::Stopped => Err(Error::Interrupted {
                    partial: Some(text.into()),
                }),
                _ => Ok(ToolResult {
                    text,
                    ok: Some(false),
                    partial: true,
                    ..ToolResult::default()
                }),
            };
        }
        let value = match step.format {
            Format::Text => Value::String(text),
            Format::Json => serde_json::from_str(&text)
                .map_err(|_| Error::Runtime(format!("Expected complete JSON from {}", step.name)))?,
            Format::Lines if text == "No matches" => json!([]),
            Format::Lines if text.starts_with("[read_output ") || text.contains("[Search limit reached") => {
                return Err(Error::Runtime("Narrow the search before using lines".into()));
            }
            Format::Lines => json!(text.lines().collect::<Vec<_>>()),
        };
        let name = step.name;
        results.insert(name.clone(), value);
        // Validate projections at their source before any later side effects.
        if let Some(output) = &program.output {
            for spec in output.values().filter(|v| reference(v) == Some(&name)) {
                resolve(spec, &results)?;
            }
        }
    }
    if let Some(mut output) = program.output {
        for spec in output.values_mut() {
            *spec = resolve(spec, &results)?;
        }
        results.retain(|key, _| program.returns.as_ref().is_some_and(|keys| keys.contains(key)));
        results.extend(output);
    } else if let Some(keys) = program.returns {
        results.retain(|key, _| keys.contains(key));
    }
    Ok(ToolResult::text(Value::Object(results).to_string()))
}
