//! One record per completed exchange, including checks and relayed workers.
//! Prompt weights are relative sizes, never additional billed tokens.
use super::{State, tell};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use waja_core::{App, config::Settings};
use waja_ext::llm;
use waja_protocol::{FromWaja, Sample};

pub(crate) struct Member {
    pub id: u64,
    pub parent: Option<u64>,
    pub depth: u64,
    pub role: String,
}
tokio::task_local! {
    pub(crate) static REVIEW: Member;
}

fn weights(messages: &[Settings], catalog: u64) -> BTreeMap<String, u64> {
    let mut parts = BTreeMap::new();
    let mut add = |key: &str, n: u64| {
        if n > 0 {
            *parts.entry(key.to_owned()).or_default() += n
        }
    };
    add("catalog", catalog);
    let mut calls = BTreeMap::new();
    for m in messages {
        let content = m.get("content").unwrap_or(&Value::Null);
        let body = content.as_str().unwrap_or_default();
        match m.get("role").and_then(Value::as_str) {
            Some("system") => {
                let mut rest = body.len();
                for name in ["skills", "context"] {
                    if let Some((_, tail)) = body.split_once(&format!("\n<{name}>\n"))
                        && let Some((part, _)) = tail.split_once(&format!("\n</{name}>"))
                    {
                        let len = part.len().min(rest);
                        add(name, len as u64);
                        rest -= len;
                    }
                }
                add("system", rest as u64);
            }
            Some("tool") => {
                let key = m
                    .get("tool_call_id")
                    .and_then(Value::as_str)
                    .and_then(|id| calls.get(id))
                    .copied()
                    .unwrap_or("tools");
                add(key, body.len() as u64);
            }
            _ => {
                if let Some(parts) = content.as_array() {
                    for part in parts {
                        if let Some(s) = part["text"].as_str() {
                            add("messages", s.len() as u64)
                        } else if part.get("image_url").is_some() {
                            add("media", 4096)
                        }
                    }
                } else {
                    add("messages", body.len() as u64)
                }
                for tool in m.get("tool_calls").and_then(Value::as_array).into_iter().flatten() {
                    let key = match tool["function"]["name"].as_str() {
                        Some("terminal") => "shell",
                        Some("delegate" | "delegate_many") => "team",
                        _ => "tools",
                    };
                    if let Some(id) = tool["id"].as_str() {
                        calls.insert(id, key);
                    }
                    add(
                        key,
                        tool["function"]["arguments"].as_str().map_or(0, |v| v.len() as u64),
                    );
                }
            }
        }
    }
    parts
}

fn assign(s: &mut Sample, member: &Member) {
    s.worker = Some(member.id);
    s.parent = member.parent;
    s.depth = member.depth;
    s.role.clone_from(&member.role);
}

pub(super) fn counted(app: &App, counts: &Settings) {
    let mut usage = counts.clone();
    // Never accept a provider-defined extension as our own telemetry.
    usage.remove("waja");
    if let Some(obs) = llm::take_observation(app) {
        let details = |a: &str, b: &str| counts.get(a)?.get(b)?.as_u64();
        let mut sample = Sample {
            provider: obs.provider,
            model: obs.model,
            effort: obs.effort,
            ms: obs.ms,
            decode_ms: obs.decode_ms,
            input: counts.get("prompt_tokens").and_then(Value::as_u64),
            output: counts.get("completion_tokens").and_then(Value::as_u64),
            cached: details("prompt_tokens_details", "cached_tokens"),
            reasoning: details("completion_tokens_details", "reasoning_tokens"),
            kind: if waja_ext::agent::compaction::SUMMARIZING.try_with(|_| ()).is_ok() {
                "compaction"
            } else if waja_ext::agent::goal::REVIEWING.try_with(|_| ()).is_ok() {
                "review"
            } else if waja_ext::agent::warming::WARMING.try_with(|_| ()).is_ok() {
                "warming"
            } else if llm::APPROVAL.try_with(|_| ()).is_ok() {
                "approval"
            } else {
                "chat"
            }
            .into(),
            parts: weights(&obs.messages.borrow(), obs.catalog),
            tools: obs.tools,
            ..Default::default()
        };
        let _ = REVIEW.try_with(|member| {
            assign(&mut sample, member);
            sample.kind = "review".into();
        });
        record(app, usage, sample);
    } else {
        tell(app, || FromWaja::Usage(usage));
    }
}

pub(crate) fn relay(app: &App, usage: &Settings, member: Member) {
    if let Some(mut sample) = usage.get("waja").and_then(Sample::read) {
        assign(&mut sample, &member);
        // No raw child usage or double counting in legacy clients.
        record(app, Map::new(), sample);
    }
}

fn record(app: &App, mut usage: Settings, sample: Sample) {
    usage.insert("waja".into(), sample.value());
    if let Some(turn) = app.state::<State>().told.borrow_mut().as_mut() {
        turn.samples.push(sample);
    }
    tell(app, || FromWaja::Usage(usage));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn separate_setup_shell_and_messages() {
        let ms = [
            json!({"role":"system","content":"base\n<skills>\nsecret\n</skills>"}),
            json!({"role":"user","content":"ask"}),
            json!({"role":"assistant","tool_calls":[{"id":"1","function":{"name":"terminal","arguments":"pwd"}}]}),
            json!({"role":"tool","tool_call_id":"1","content":"here"}),
        ]
        .map(|v| v.as_object().unwrap().clone());
        let parts = weights(&ms, 90);
        assert_eq!(
            (parts["catalog"], parts["skills"], parts["messages"], parts["shell"]),
            (90, 6, 3, 7)
        );
        assert!(!format!("{parts:?}").contains("secret"));
    }
}
