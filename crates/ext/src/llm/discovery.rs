//! Retain only model capabilities, never deployment configuration or credentials.
use super::{Provider, fetch, json};
use serde::Serialize;
use serde_json::Value;
use std::{cell::RefCell, collections::BTreeMap, time::Duration};
use tokio::time::Instant;
use waja_core::{App, config};
use waja_util::{Error, Result, hash::sha256_hex};

#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct Capabilities {
    pub source: &'static str,
    deployments: usize,
    pub window: Option<u64>,
    pub output: Option<u64>,
    pub vision: Option<bool>,
    pub pdf: Option<bool>,
    pub audio: Option<bool>,
    pub video: Option<bool>,
    pub tools: Option<bool>,
    reasoning: Option<bool>,
    efforts: Option<Vec<String>>,
    default_effort: Option<String>,
}

type Models = BTreeMap<String, Capabilities>;
struct Entry {
    key: String,
    expires: Instant,
    models: Models,
}
#[derive(Default)]
struct Cache(RefCell<Option<Entry>>);

fn key(app: &App, p: &Provider) -> String {
    sha256_hex(format!("{:?}", (&p.name, &p.url, &p.headers, config::resolve(app, &p.key))).as_bytes())
}

pub(crate) fn enabled(p: &Provider) -> bool {
    p.name.eq_ignore_ascii_case("litellm")
}

fn parse(list: &Value, info: bool) -> Models {
    let mut grouped: BTreeMap<&str, Vec<&Value>> = BTreeMap::new();
    for item in list["data"].as_array().into_iter().flatten() {
        if info
            && item["model_info"]["mode"]
                .as_str()
                .is_some_and(|mode| !matches!(mode, "chat" | "responses"))
        {
            continue;
        }
        if let Some(id) = item[if info { "model_name" } else { "id" }]
            .as_str()
            .filter(|id| !id.is_empty())
        {
            grouped.entry(id).or_default().push(item);
        }
    }
    grouped
        .into_iter()
        .map(|(id, items)| {
            let field = |i: usize, k: &str| items[i]["model_info"].get(k).or_else(|| items[i].get(k));
            let capability = |k: &str| {
                let flags: Vec<_> = (0..items.len()).filter_map(|i| field(i, k)?.as_bool()).collect();
                (!flags.is_empty()).then(|| flags.len() == items.len() && flags.into_iter().all(|v| v))
            };
            let min = |keys: &[&str]| {
                (0..items.len())
                    .filter_map(|i| keys.iter().find_map(|k| field(i, k)?.as_u64().filter(|n| *n > 0)))
                    .min()
            };
            let levels: Vec<_> = (0..items.len())
                .filter_map(|i| field(i, "reasoning_effort_levels")?.as_array())
                .collect();
            let efforts = levels.first().map(|first| {
                first
                    .iter()
                    .filter(|v| levels.len() == items.len() && **v != "default" && levels.iter().all(|l| l.contains(v)))
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect::<Vec<_>>()
            });
            let default_effort = field(0, "default_reasoning_effort")
                .and_then(Value::as_str)
                .filter(|v| {
                    (1..items.len()).all(|i| field(i, "default_reasoning_effort").and_then(Value::as_str) == Some(*v))
                })
                .filter(|v| efforts.as_ref().is_none_or(|l| l.iter().any(|s| s == v)))
                .map(str::to_owned);
            (
                id.into(),
                Capabilities {
                    deployments: items.len(),
                    source: if info { "model/info" } else { "models" },
                    window: min(&["max_input_tokens", "context_window", "context_length"]),
                    output: min(&["max_output_tokens"]),
                    vision: capability("supports_vision"),
                    pdf: capability("supports_pdf_input"),
                    audio: capability("supports_audio_input"),
                    video: capability("supports_video_input"),
                    tools: capability("supports_function_calling"),
                    reasoning: capability("supports_reasoning"),
                    efforts,
                    default_effort,
                },
            )
        })
        .collect()
}

pub(super) async fn refresh(app: &App, p: &Provider) -> Result<Vec<String>> {
    let path = if p.url.trim_end_matches('/').ends_with("/v1") {
        "/model/info"
    } else {
        "/v1/model/info"
    };
    let mut models = match tokio::time::timeout(Duration::from_secs(3), async {
        let response = fetch(app, p, path, None).await?;
        json(app, p, response).await
    })
    .await
    {
        Ok(Ok(data)) => parse(&data, true),
        Ok(Err(e @ Error::Interrupted { .. })) => return Err(e),
        _ => Models::new(),
    };
    if models.is_empty() {
        let response = fetch(app, p, "/models", None).await?;
        models = parse(&json(app, p, response).await?, false);
    }
    if models.is_empty() {
        return Err(Error::Runtime("LiteLLM listed no chat models".into()));
    }
    let ids = models.keys().cloned().collect();
    *app.state::<super::State>().windows.borrow_mut() = models
        .iter()
        .filter_map(|(id, c)| Some((id.clone(), c.window?)))
        .collect();
    app.state::<Cache>().0.replace(Some(Entry {
        key: key(app, p),
        expires: Instant::now() + Duration::from_secs(300),
        models,
    }));
    Ok(ids)
}

pub(crate) async fn resolve(app: &App, p: &Provider, model: &str) -> Capabilities {
    if !enabled(p) {
        return Capabilities::default();
    }
    let cache = app.state::<Cache>();
    let id = key(app, p);
    let fresh = cache
        .0
        .borrow()
        .as_ref()
        .is_some_and(|e| e.key == id && e.expires > Instant::now());
    if !fresh
        && !matches!(
            tokio::time::timeout(Duration::from_secs(6), super::models(app, p)).await,
            Ok(Ok(_))
        )
    {
        cache.0.replace(Some(Entry {
            key: id,
            expires: Instant::now() + Duration::from_secs(30),
            models: Models::new(),
        }));
    }
    cached(app, p, model)
}

pub(crate) fn cached(app: &App, p: &Provider, model: &str) -> Capabilities {
    if !enabled(p) {
        return Capabilities::default();
    }
    app.state::<Cache>()
        .0
        .borrow()
        .as_ref()
        .filter(|e| e.key == key(app, p))
        .and_then(|e| e.models.get(model))
        .cloned()
        .unwrap_or_default()
}

/// Whether the provider says which models it has, and `model` is none of them.
pub(crate) async fn lacks(app: &App, p: &Provider, model: &str) -> bool {
    resolve(app, p, model).await; // asks again only when what is kept is old
    unlisted(app, p, model)
}

/// As [`lacks`], by what is kept: nothing is asked.
pub(crate) fn unlisted(app: &App, p: &Provider, model: &str) -> bool {
    enabled(p)
        && app
            .state::<Cache>()
            .0
            .borrow()
            .as_ref()
            .is_some_and(|e| e.key == key(app, p) && !e.models.is_empty() && !e.models.contains_key(model))
}

impl Capabilities {
    /// Explicit limits can narrow a gateway's capabilities. Missing metadata
    /// can be supplied per model without enabling a known-unsupported modality.
    pub(crate) fn media_policy(&mut self, provider: &str, model: &str, settings: &config::Settings) {
        let Some(values) = settings.get("model_capabilities") else {
            return;
        };
        let Some(rule) = values.get(format!("{provider}/{model}")).or_else(|| values.get(model)) else {
            return;
        };
        for (key, flag) in [
            ("vision", &mut self.vision),
            ("audio", &mut self.audio),
            ("video", &mut self.video),
            ("pdf", &mut self.pdf),
        ] {
            if let Some(v) = rule[key].as_bool() {
                *flag = Some(v && *flag != Some(false));
            }
        }
    }
    pub(super) fn adapt(&self, p: &mut Provider) {
        if self.reasoning == Some(false)
            || p.body
                .get("reasoning_effort")
                .and_then(Value::as_str)
                .is_some_and(|v| self.efforts.as_ref().is_some_and(|l| !l.iter().any(|s| s == v)))
        {
            p.body.remove("reasoning_effort");
        }
        for name in ["max_tokens", "max_completion_tokens"] {
            if let Some(limit) = self.output
                && p.body.get(name).and_then(Value::as_u64).is_some_and(|n| n > limit)
            {
                p.body.insert(name.into(), limit.into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn shared_alias_intersects_capabilities_and_limits() {
        let models = parse(
            &json!({"data":[
                {"model_name":"x","model_info":{"max_input_tokens":5000,"max_output_tokens":2400,"supports_vision":true,"supports_function_calling":true,"reasoning_effort_levels":["low","high"],"default_reasoning_effort":"low"}},
                {"model_name":"x","model_info":{"max_input_tokens":3000,"max_output_tokens":1200,"supports_function_calling":true,"reasoning_effort_levels":["default","low"],"default_reasoning_effort":"low"}},
                {"model_name":"skip","model_info":{"mode":"embedding"}}
            ]}),
            true,
        );
        assert_eq!(models.len(), 1);
        let c = &models["x"];
        assert_eq!(c.vision, Some(false));
        assert_eq!(c.pdf, None);
        assert_eq!(c.tools, Some(true));
        assert_eq!(c.window, Some(3000));
        assert_eq!(c.output, Some(1200));
        assert_eq!(c.efforts.as_ref().unwrap(), &["low"]);
        assert_eq!(c.default_effort.as_deref(), Some("low"));
    }
}
