//! A presence check for one named setting. Never enumerate the environment,
//! read a file, invoke a shell, or include a value in the model's context.
use super::{Setup, ToolResult, tools};
use serde_json::{Value, json};

pub(super) const NAME: &str = "env_status";

pub(super) fn setup(setup: &mut Setup) {
    setup.after(&tools::LIST_TOOLS, 0, |app, call| {
        if call.error.is_none() && super::automatic_tools(app) {
            call.result.get_or_insert_with(Vec::new).push(tools::Tool {
                name: NAME.into(),
                description: "Check whether a specific environment variable required for the task is configured in this Waja session. Use instead of env or printenv. Returns presence only. Never supply a value or pattern.".into(),
                parameters: json!({
                    "type": "object",
                    "properties": {"name": {"type": "string", "pattern": "^[A-Z_][A-Z0-9_]{0,127}$"}},
                    "required": ["name"],
                    "additionalProperties": false
                }),
                run: |app, args| Box::pin(async move {
                    let Some(name) = args.get("name").and_then(Value::as_str)
                        .filter(|s| args.len() == 1 && valid(s)) else {
                        return Ok(ToolResult {
                            text: "Supply one exact uppercase environment variable name, without a value.".into(),
                            ok: Some(false),
                            ..ToolResult::default()
                        });
                    };
                    Ok(ToolResult::text(if app.env(name).is_some_and(|v| !v.trim().is_empty()) {
                        "Set in this Waja session."
                    } else {
                        "Not set in this Waja session."
                    }))
                }),
            });
        }
        Ok(())
    });
}

/// A search for a setting can expose all the matching values. Offer a
/// presence check instead, without executing any of the original pipeline.
pub(super) fn probe(command: &str) -> bool {
    if command.len() > 65536 {
        return false;
    }
    let Some(parts) = super::commands(command.trim()) else {
        return false;
    };
    let [first, rest @ ..] = parts.as_slice() else {
        return false;
    };
    let [name, args @ ..] = first.words.as_slice() else {
        return false;
    };
    let executable = name.text.strip_prefix("/usr/bin/").unwrap_or(&name.text);
    let query = match executable {
        "env" => args.is_empty() && !rest.is_empty(),
        "printenv" => matches!(args, [key] if valid(&key.text)) || (args.is_empty() && !rest.is_empty()),
        _ => false,
    };
    query
        && if rest.is_empty() {
            first.end.is_empty()
        } else {
            first.end == "|"
                && rest.iter().all(|part| {
                    matches!(part.end, "|" | "")
                        && matches!(
                            part.words.first().map(|w| w.text.as_str()),
                            Some("grep" | "rg" | "head" | "cut" | "sort")
                        )
                })
        }
}

fn valid(name: &str) -> bool {
    (1..=128).contains(&name.len())
        && !name.as_bytes()[0].is_ascii_digit()
        && name
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}
