//! Inspect the projected request locally, before provider-specific encoding.
//! Keep sizes and source labels only. Never cache raw content or credentials.
use super::{compaction::Budget, profile, structured};
use crate::{chat, llm, tools};
use serde_json::{Value, json};
use std::cell::RefCell;
use waja_core::{App, assets, commands, config, hooks::Setup, ui};
use waja_util::{Error, Result};

#[derive(Default)]
struct Last(RefCell<Option<Value>>);

pub(super) fn setup(setup: &mut Setup) {
    commands::register(
        setup,
        commands::Command {
            name: "prompt-inspect",
            description: "Inspect prompt sources, token estimates, capabilities and tool visibility",
            options: &[
                ("last", "Inspect the last request in this process"),
                ("text", "Show matching built-in prompt text, masking custom sections"),
            ],
            aliases: &[],
            run: |app, args| {
                Box::pin(async move {
                    let mut value = match args.trim() {
                        "last" | "last text" => app
                            .state::<Last>()
                            .0
                            .borrow()
                            .clone()
                            .ok_or_else(|| Error::Runtime("No request captured in this chat process".into()))?,
                        "" | "text" => {
                            let mut schemas = tools::schemas(app)?;
                            let budget = Budget::new(app, &mut schemas).await;
                            let mut guidance = budget.guidance(app, &schemas)?;
                            if let Some(format) = structured::Format::current(app)? {
                                format.prepare(&mut schemas, &mut guidance);
                            }
                            let (prompt, omitted) = budget.project(app, &schemas, &guidance, None, true);
                            report(app, &budget, &prompt, &schemas, omitted, "preview")?
                        }
                        _ => return Err(Error::Runtime("Usage: /prompt-inspect [last] [text]".into())),
                    };
                    if args.trim().ends_with("text") {
                        return ui::write(app, &safe_text(&value));
                    }
                    if let Some(report) = value.as_object_mut() {
                        report.remove("matched_templates");
                    }
                    ui::write(app, &serde_json::to_string_pretty(&value)?)
                })
            },
        },
    );
    // Preserve existing custom /inspect prompts. The long form always works.
    setup.after(&commands::LIST_COMMANDS, 21, |_, call| {
        if let Some(list) = call.result.as_mut()
            && !list.contains_key("inspect")
            && let Some(c) = list.get_mut("prompt-inspect")
        {
            c.aliases = &["inspect"];
        }
        Ok(())
    });
    setup.after(&chat::END, 0, |app, _| {
        app.state::<Last>().0.take();
        Ok(())
    });
}

pub(super) fn remember(app: &App, budget: &Budget, prompt: &llm::Messages, schemas: &[Value], omitted: usize) {
    let record = report(app, budget, prompt, schemas, omitted, "last").ok();
    app.state::<Last>().0.replace(record);
}

fn report(
    app: &App,
    b: &Budget,
    prompt: &llm::Messages,
    schemas: &[Value],
    omitted: usize,
    kind: &str,
) -> Result<Value> {
    let (p, model) = llm::current(app)?;
    let settings = config::load(app)?;
    let profile = profile::selected_name(app, &p.name, &model)?;
    let snapshots = tools::snapshots(app)?;
    let names = tools::integrations::namespaces(app, true)?;
    let direct = tools::integrations::namespaces(app, false)?;
    let rows = prompt.borrow();
    let system = rows
        .first()
        .and_then(|r| r.get("content"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let sources = parts(system, !system.starts_with(assets::SYSTEM.trim()));
    let templates: Vec<_> = assets::FILES
        .iter()
        .filter_map(|(file, text)| {
            let selected = *file == "prompts/system.md"
                || profile.as_ref().is_some_and(|name| {
                    *file == format!("prompts/models/{name}.md")
                        || (name == "meta-ember" && *file == "prompts/models/meta.md")
                });
            (selected && !text.trim().is_empty() && system.contains(text.trim())).then_some(*file)
        })
        .collect();
    let tools: Vec<_> = schemas
        .iter()
        .map(|v| {
            json!({
                "name": v["function"]["name"],
                "estimated_tokens": v.to_string().len().div_ceil(3)
            })
        })
        .collect();
    let conversation = rows.iter().skip(1).map(super::compaction::size).sum::<u64>();
    let tool_tokens = schemas.iter().map(|t| t.to_string().len().div_ceil(3)).sum::<usize>();
    let updates = rows
        .iter()
        .filter(|r| {
            r.get("content")
                .and_then(Value::as_str)
                .is_some_and(|s| s.starts_with("[Waja system update] Code Mode"))
        })
        .count();
    let text_mode = b.caps.tools == Some(false) || settings.get("tools").is_some_and(|v| v == "text");
    let hidden_by_mode = match (&b.snapshot, settings.get("code_mode")) {
        (Some(_), _) => {
            "direct calls limited to execute, pending wait, todo, the team, questions and excluded MCP namespaces"
        }
        (None, Some(cfg)) if cfg["full"] == true => "execute unavailable under current policy or role",
        _ => "disabled",
    };
    Ok(json!({
        "view":kind,
        "provider":p.name,
        "model":model,
        "profile":profile,
        "capabilities":b.caps,
        "context_window":b.limit(),
        "system_sources":sources,
        "matched_templates":templates,
        "estimated_tokens":{
            "system":system.len().div_ceil(3),
            "conversation":conversation,
            "tools":tool_tokens
        },
        "direct_tools":tools,
        "hidden_by_model_policy":b.hidden,
        "tool_transport":if text_mode {"text"}else{"native or runtime fallback"},
        "code_mode":{
            "full":b.snapshot.is_some(),
            "policy":hidden_by_mode,
            "repl":settings.get("code_mode").is_none_or(|v|v["repl"]!=false),
            "snapshots_active":snapshots,
            "saved_chat":chat::saved(app),
            "tools":b.snapshot.as_ref().map(|s|s.tools.keys().collect::<Vec<_>>())
        },
        "mcp":{"script_enabled":names,"direct_only":direct},
        "omitted_attachments":omitted,
        "catalog_updates":updates,
        "summary_draft":super::compaction::background_status(app),
        "background_compaction":settings.get("background_compaction")==Some(&Value::Bool(true))
    }))
}

// Only display exact matches from the shipped asset bundle. Arbitrary template
// overrides, dynamic instructions and conversation text never enter this view.
fn safe_text(report: &Value) -> String {
    let mut out = String::from("Matching built-in prompt text (dynamic and private sections hidden)");
    for name in report["matched_templates"].as_array().into_iter().flatten() {
        if let Some((path, text)) = assets::FILES.iter().find(|(p, _)| name == *p) {
            out.push_str(&format!("\n\n[{path}]\n{}", text.trim()));
        }
    }
    out
}

fn parts(system: &str, custom: bool) -> Vec<Value> {
    let mut out = vec![];
    let mut source = if custom {
        "custom system"
    } else {
        "assets/prompts/system.md"
    };
    let mut start = 0;
    for (offset, _) in system.match_indices("\n\n<") {
        let Some((name, _)) = system[offset + 3..].split_once(">\n") else {
            continue;
        };
        if name.len() > 64 || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
            continue;
        }
        out.push(json!({"source":source,"estimated_tokens":(offset-start).div_ceil(3)}));
        start = offset;
        source = name;
    }
    out.push(json!({"source":source,"estimated_tokens":(system.len()-start).div_ceil(3)}));
    out
}
