//! Gemini as a provider, over the Gemini API of Google.
//!
//! It brings the provider `gemini` and serves any provider with `"api": "gemini"`: the key goes in
//! `x-goog-api-key`, and the models come from `GET /models?pageSize=1000`.

use std::collections::BTreeMap;

use futures_util::future::LocalBoxFuture;
use serde_json::{Value, json};
use waja_ai::Message;
use waja_ai::gemini::Gemini;
use waja_core::hooks::{Call, Plugin, Setup};
use waja_core::{App, config};
use waja_ext::llm::{self, Exchange, Provider};
use waja_util::{Error, Result};

pub const PLUGIN: Plugin = Plugin {
    id: "waja/gemini",
    setup,
};

const API: &str = "gemini";

fn setup(setup: &mut Setup) -> Result<()> {
    let preset = json!({
        "title": "Google Gemini",
        "description": "Gemini models, Google AI Studio API",
        "url": "https://generativelanguage.googleapis.com/v1beta",
        "api": API,
    });
    if let Value::Object(preset) = preset {
        llm::add_preset(setup.app(), API, preset);
    }
    llm::add_api(setup.app(), API, generate);
    // Google takes the key in a header of its own
    setup.before(&llm::AUTH, 0, |app, call| {
        if call.args.api == API && call.result.is_none() {
            let key = config::resolve(app, &call.args.key);
            let mut headers = BTreeMap::new();
            if !key.is_empty() {
                headers.insert("x-goog-api-key".to_string(), key);
            }
            call.result = Some(headers);
        }
        Ok(())
    });
    setup.before_async(&llm::MODELS, 0, models);
    Ok(())
}

/// The models of one page of `GET /models?pageSize=1000` that can generate content, sorted.
fn models<'a>(app: &'a App, call: &'a mut Call<'_, Provider, Vec<String>>) -> LocalBoxFuture<'a, Result<()>> {
    Box::pin(async move {
        if call.args.api != API || call.result.is_some() {
            return Ok(());
        }
        let provider = call.args.clone();
        let response = llm::fetch(app, &provider, "/models?pageSize=1000", None).await?;
        let list = llm::json(app, &provider, response).await?;
        let Some(found) = list.get("models").and_then(Value::as_array) else {
            return Err(Error::Runtime(format!("{} listed no models", provider.name)));
        };
        let writes = |model: &&Value| {
            let methods = model.get("supportedGenerationMethods").and_then(Value::as_array);
            methods.is_some_and(|methods| methods.iter().any(|method| method == "generateContent"))
        };
        let mut ids: Vec<String> = found
            .iter()
            .filter(writes)
            .filter_map(|model| {
                let name = model.get("name")?.as_str()?;
                Some(name.strip_prefix("models/").unwrap_or(name).to_string())
            })
            .collect();
        ids.sort();
        call.result = Some(ids);
        Ok(())
    })
}

/// The reply of the Gemini API. What the model signs is sent back as it came, which a call of a
/// tool needs.
fn generate(app: &App, exchange: Exchange) -> LocalBoxFuture<'_, Result<Message>> {
    Box::pin(async move { llm::stream(app, &exchange, &Gemini, None).await })
}
