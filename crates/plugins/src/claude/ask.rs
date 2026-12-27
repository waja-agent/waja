//! What Claude Code wants to do, as the tools of Waja are called for it.

use serde_json::{Value, json};
use waja_core::config::Settings;

/// The fields that each tool may have. The first are needed, and are texts.
struct Known {
    name: &'static str,
    needs: &'static [&'static str],
    more: &'static [&'static str],
}

const TOOLS: [Known; 6] = [
    Known {
        name: "Bash",
        needs: &["command"],
        more: &["description", "timeout", "run_in_background"],
    },
    Known {
        name: "Read",
        needs: &["file_path"],
        more: &["offset", "limit", "pages"],
    },
    Known {
        name: "Edit",
        needs: &["file_path", "old_string", "new_string"],
        more: &["replace_all"],
    },
    Known {
        name: "Write",
        needs: &["file_path", "content"],
        more: &[],
    },
    Known {
        name: "Grep",
        needs: &["pattern"],
        more: &[
            "path",
            "glob",
            "type",
            "output_mode",
            "-A",
            "-B",
            "-C",
            "-i",
            "-n",
            "-o",
            "context",
            "head_limit",
            "offset",
            "multiline",
        ],
    },
    Known {
        name: "Glob",
        needs: &["pattern"],
        more: &["path"],
    },
];

/// The tool of Waja and its arguments, or why nobody can judge this, for the model. A field that is not known
/// may change what the tool does.
pub fn translate(tool: &str, input: &Settings) -> Result<(&'static str, Settings), String> {
    let known = TOOLS.iter().find(|known| known.name == tool);
    let known = known.ok_or_else(|| format!("Waja does not know the tool {tool}, so it may not run"))?;
    let given = || input.iter().filter(|(_, value)| !value.is_null());
    let fields = || known.needs.iter().chain(known.more);
    if let Some((field, _)) = given().find(|(field, _)| !fields().any(|known| known == field)) {
        return Err(format!("Waja does not know the field {field} of {tool}. Leave it out"));
    }
    let text = |field: &str| match input.get(field) {
        None | Some(Value::Null) => Ok(""),
        Some(value) => value.as_str().ok_or_else(|| format!("{field} of {tool} is no text")),
    };
    for field in known.needs {
        if !input.get(*field).is_some_and(Value::is_string) {
            return Err(format!("{field} of {tool} is missing"));
        }
    }
    let args = match known.name {
        "Bash" => {
            if !matches!(
                input.get("run_in_background"),
                None | Some(Value::Null | Value::Bool(false))
            ) {
                return Err("Nothing may run in the background here. Wait for the command".into());
            }
            return Ok(("terminal", object(json!({"command": text("command")?}))));
        }
        "Read" => object(json!({"path": path(text("file_path")?)?})),
        "Edit" => object(json!({
            "path": path(text("file_path")?)?,
            "old_text": text("old_string")?,
            "new_text": text("new_string")?,
            "replace_all": input.get("replace_all") == Some(&Value::Bool(true)),
        })),
        "Write" => object(json!({"path": path(text("file_path")?)?, "content": text("content")?})),
        "Grep" => object(json!({
            "pattern": text("pattern")?,
            "path": whole("path", text("path")?)?,
            "include": text("glob")?,
            "type": text("type")?,
        })),
        _ => object(json!({
            "pattern": whole("pattern", text("pattern")?)?,
            "path": whole("path", text("path")?)?,
        })),
    };
    let own = match known.name {
        "Read" => "read",
        "Edit" => "edit",
        "Write" => "write",
        "Grep" => "grep",
        _ => "glob",
    };
    Ok((own, args))
}

fn path(name: &str) -> Result<&str, String> {
    if name.is_empty() {
        return Err("file_path is empty".into());
    }
    whole("file_path", name)
}

/// A path that means the same to Claude Code, which takes the blanks off its ends.
fn whole<'a>(field: &str, name: &'a str) -> Result<&'a str, String> {
    let blank = |c: char| c.is_whitespace() || c == '\u{feff}';
    if name.starts_with(blank) || name.ends_with(blank) || name.contains(char::is_control) {
        return Err(format!(
            "{field} has a blank at an end, or a character that cannot be seen. Leave it out"
        ));
    }
    Ok(name)
}

/// Without what was left empty, as the cards show each of them.
fn object(value: Value) -> Settings {
    let Value::Object(mut args) = value else {
        return Settings::new();
    };
    args.retain(|name, value| {
        !(matches!(name.as_str(), "path" | "include" | "type") && *value == "" || *value == false)
    });
    args
}
