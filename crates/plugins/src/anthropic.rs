//! Claude as a provider, over the Messages API of Anthropic.
//!
//! It brings the provider `anthropic` and serves any provider with `"api": "anthropic"`: the key
//! goes in `x-api-key`, the models come from `GET /models`, and the most tokens of a reply from
//! `GET /models/{model}`, once per provider and model.

use std::cell::RefCell;
use std::collections::BTreeMap;

use futures_util::StreamExt;
use futures_util::future::LocalBoxFuture;
use serde_json::{Value, json};
use waja_ai::anthropic::{Anthropic, KEPT};
use waja_ai::{HttpResponse, Message};
use waja_core::hooks::{Call, Plugin, Setup};
use waja_core::{App, config, kernel};
use waja_ext::llm::{self, Exchange, Messages, Provider};
use waja_util::{Error, Result};

pub const PLUGIN: Plugin = Plugin {
    id: "waja/anthropic",
    setup,
};

const API: &str = "anthropic";

/// What the API said when it turned down the thinking that went back with a conversation.
const REFUSED: [&str; 2] = ["`thinking` block", "`redacted_thinking` block"];

#[derive(Default)]
struct State {
    /// The most tokens a reply can have, by provider name and model.
    limits: RefCell<BTreeMap<(String, String), u64>>,
}

fn setup(setup: &mut Setup) -> Result<()> {
    let preset = json!({
        "title": "Anthropic API",
        "description": "Claude models, pay-as-you-go API",
        "url": "https://api.anthropic.com/v1",
        "api": API,
        "headers": {"anthropic-version": "2026-10-21"},
    });
    if let Value::Object(preset) = preset {
        llm::add_preset(setup.app(), API, preset);
    }
    llm::add_api(setup.app(), API, claude);
    setup.before(&llm::AUTH, 0, |app, call| {
        if call.args.api == API && call.result.is_none() {
            let key = config::resolve(app, &call.args.key);
            let mut headers = BTreeMap::new();
            if !key.is_empty() {
                headers.insert("x-api-key".to_string(), key);
            }
            call.result = Some(headers);
        }
        Ok(())
    });
    setup.before_async(&llm::MODELS, 0, models);
    Ok(())
}

/// The body of a response, parsed.
async fn json_of(app: &App, response: HttpResponse) -> Result<Value> {
    let cancel = kernel::cancel(app);
    let mut body = response.body;
    let mut bytes = Vec::new();
    loop {
        tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(Error::Interrupted { partial: None }),
            next = body.next() => match next {
                Some(chunk) => bytes.extend_from_slice(&chunk?),
                None => break,
            },
        }
    }
    Ok(serde_json::from_slice(&bytes)?)
}

/// The model ids of one page of `GET /models?limit=1000`, sorted.
fn models<'a>(app: &'a App, call: &'a mut Call<'_, Provider, Vec<String>>) -> LocalBoxFuture<'a, Result<()>> {
    Box::pin(async move {
        if call.args.api != API || call.result.is_some() {
            return Ok(());
        }
        let provider = call.args.clone();
        let response = llm::fetch(app, &provider, "/models?limit=1000", None).await?;
        let list = json_of(app, response).await?;
        let Some(data) = list.get("data").and_then(Value::as_array) else {
            return Err(Error::Runtime(format!("{} listed no models", provider.name)));
        };
        let mut ids: Vec<String> = data
            .iter()
            .filter_map(|model| model.get("id")?.as_str().map(str::to_string))
            .collect();
        ids.sort();
        call.result = Some(ids);
        Ok(())
    })
}

/// A count of tokens: a positive whole number.
fn whole(value: &Value) -> Option<u64> {
    let number = value.as_u64().or_else(|| {
        let float = value.as_f64()?;
        (float.fract() == 0.0 && (0.0..1e15).contains(&float)).then_some(float as u64)
    });
    number.filter(|number| *number > 0)
}

/// The most tokens a reply of the model can have; `None` when the body of the provider names it.
async fn limit(app: &App, exchange: &Exchange) -> Result<Option<u64>> {
    let (provider, model) = (&exchange.provider, &exchange.model);
    if let Some(own) = provider.body.get("max_tokens") {
        if whole(own).is_none() {
            return Err(Error::Runtime(format!(
                "{}: max_tokens in the body of the provider is not a positive whole number",
                provider.name
            )));
        }
        return Ok(None);
    }
    let key = (provider.name.clone(), model.clone());
    let state = app.state::<State>();
    let known = state.limits.borrow().get(&key).copied();
    if known.is_some() {
        return Ok(known);
    }
    let response = llm::fetch(app, provider, &format!("/models/{model}"), None).await?;
    let found = json_of(app, response).await?;
    let Some(found) = found.get("max_tokens").and_then(whole) else {
        return Err(Error::Runtime(format!(
            "{}: the API names no max_tokens for {model}; set max_tokens in the body of the provider",
            provider.name
        )));
    };
    state.limits.borrow_mut().insert(key, found);
    Ok(Some(found))
}

async fn ask(app: &App, exchange: &Exchange) -> Result<Message> {
    let max_tokens = limit(app, exchange).await?;
    llm::stream(app, exchange, &Anthropic, max_tokens).await
}

/// Whether any message of the conversation holds content the model thought for.
fn carries_kept(messages: &Messages) -> bool {
    messages
        .borrow()
        .iter()
        .any(|message| message.get("_extras").is_some_and(|extras| extras.get(KEPT).is_some()))
}

/// Removes the kept content from the conversation, for good.
fn drop_kept(messages: &Messages) {
    for message in messages.borrow_mut().iter_mut() {
        let Some(Value::Object(extras)) = message.get_mut("_extras") else {
            continue;
        };
        if extras.remove(KEPT).is_some() && extras.is_empty() {
            message.remove("_extras");
        }
    }
}

/// The reply of the Messages API. The thinking of the model is sent back as it came, and holds
/// only for the conversation it came from: once the API turns it down, as after a compaction,
/// the conversation goes on without it.
fn claude(app: &App, exchange: Exchange) -> LocalBoxFuture<'_, Result<Message>> {
    Box::pin(async move {
        let sent_kept = carries_kept(&exchange.messages);
        match ask(app, &exchange).await {
            Err(Error::Runtime(why)) if sent_kept && REFUSED.iter().any(|text| why.contains(text)) => {
                drop_kept(&exchange.messages);
                ask(app, &exchange).await
            }
            done => done,
        }
    })
}
