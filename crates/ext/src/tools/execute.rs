//! Code Mode is a small ordered data-flow program, with no ambient host APIs.
//! Each child goes through the same RUN and INVOKE hooks as a top-level call.
use std::collections::HashSet;

use super::{ToolResult, run_recorded};
use serde::Deserialize;
use serde_json::{Value, json};
use waja_core::{App, config::Settings, kernel};
use waja_protocol::StepState;
use waja_util::{Error, Result};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Program {
    steps: Vec<Step>,
    #[serde(rename = "return")]
    returns: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    #[serde(rename = "as")]
    name: String,
    tool: String,
    args: Settings,
}

fn invalid() -> Error {
    Error::Runtime(
        "Invalid execute program. Use 1-8 distinct named steps and only backward references in non-terminal arguments."
            .into(),
    )
}

fn reference(v: &Value) -> Option<&str> {
    v.as_object().filter(|m| m.len() == 1)?.get("$ref")?.as_str()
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
        ) || step.name.is_empty()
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
    if program
        .returns
        .as_ref()
        .is_some_and(|keys| keys.is_empty() || keys.iter().any(|k| !names.contains(k.as_str())))
    {
        return Err(invalid());
    }
    let mut results = Settings::new();
    for mut step in program.steps {
        if kernel::cancel(app).is_cancelled() {
            return Err(Error::Interrupted { partial: None });
        }
        for arg in step.args.values_mut() {
            if let Some(name) = reference(arg) {
                *arg = results[name].clone();
            }
        }
        let call = json!({"function":{"name":step.tool,"arguments":serde_json::to_string(&step.args)?}});
        let (result, outcome) = run_recorded(app, call).await;
        results.insert(step.name, result?.into());
        if outcome != StepState::Ok {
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
    }
    if let Some(keys) = program.returns {
        results.retain(|key, _| keys.contains(key));
    }
    Ok(ToolResult::text(Value::Object(results).to_string()))
}
