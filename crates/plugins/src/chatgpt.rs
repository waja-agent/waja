//! The models of a ChatGPT plan as a provider, over the Responses API of OpenAI.
//!
//! It brings the provider `chatgpt`, which the user signs in to ([`sign_in`]), and serves any provider with
//! `"api": "responses"`. The pass of the user goes to OpenAI alone: a config that gives `chatgpt` another
//! address gets none.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};

use futures_util::future::LocalBoxFuture;
use serde_json::{Value, json};
use waja_ai::responses::{KEPT, Responses};
use waja_ai::{HttpResponse, Message};
use waja_core::App;
use waja_core::hooks::{Call, Plugin, Setup};
use waja_ext::llm::{self, Exchange, Fetch, Messages, Provider};
use waja_util::{Error, Result};

pub(crate) mod sign_in;

pub const PLUGIN: Plugin = Plugin {
    id: "waja/chatgpt",
    setup,
};

const API: &str = "responses";
pub(crate) const NAME: &str = "chatgpt";
const BASE: &str = "https://api.openai.com/v1";

/// What the API says when the plan allows no more for now. Another try does not help until it is reset.
const SPENT: &str = "subscription_sharing_usage_limit_exceeded";
const SPENT_SAYS: &str =
    "The limit of your ChatGPT plan is reached. See when it is reset at https://chatgpt.com/settings/usage";
/// What it says when the plan may not be used outside of ChatGPT.
const BARRED: &str = "subscription_sharing_user_not_eligible";
const BARRED_SAYS: &str = "Your ChatGPT plan cannot be used in other programs (subscription_sharing_user_not_eligible)";

/// The pass that went with the last request. When it is refused another process may have kept a newer one.
#[derive(Default)]
struct Sent(RefCell<Option<String>>);

/// What the models reasoned and the API does not take back any more, as after a change of the account. Each step
/// of a turn gets a new copy of the conversation, in which it stands again.
#[derive(Default)]
struct Refused(RefCell<HashSet<String>>);

fn setup(setup: &mut Setup) -> Result<()> {
    let preset = json!({
        "title": "ChatGPT",
        "description": "The models of your ChatGPT plan",
        "url": BASE,
        "api": API,
        "key": "",
        "sign_in": true,
    });
    if let Value::Object(preset) = preset {
        llm::add_preset(setup.app(), NAME, preset);
    }
    llm::add_api(setup.app(), API, responses);
    setup.before(&llm::AUTH, 0, |app, call| {
        if signed_in_to(&call.args) && call.result.is_none() {
            let pass = sign_in::pass(app);
            app.state::<Sent>().0.replace(pass.clone());
            let pass = pass.map(|pass| ("Authorization".to_string(), format!("Bearer {pass}")));
            call.result = Some(BTreeMap::from_iter(pass));
        }
        Ok(())
    });
    setup.before_async(&llm::FETCH, 0, ready);
    setup.before_async(&llm::MODELS, 0, models);
    Ok(())
}

/// Whether the pass of the user goes with a request to this provider.
fn signed_in_to(provider: &Provider) -> bool {
    provider.name == NAME && provider.sign_in && provider.url.trim_end_matches('/') == BASE
}

/// Before each request: a pass that has not ended.
fn ready<'a>(app: &'a App, call: &'a mut Call<'_, Fetch, Option<HttpResponse>>) -> LocalBoxFuture<'a, Result<()>> {
    Box::pin(async move {
        if signed_in_to(&call.args.provider) && call.result.is_none() {
            sign_in::fresh(app, None).await?;
        }
        Ok(())
    })
}

/// The models of the plan that OpenAI shows to choose from, sorted.
fn models<'a>(app: &'a App, call: &'a mut Call<'_, Provider, Vec<String>>) -> LocalBoxFuture<'a, Result<()>> {
    Box::pin(async move {
        if !signed_in_to(&call.args) || call.result.is_some() {
            return Ok(());
        }
        let provider = call.args.clone();
        let mut response = llm::fetch(app, &provider, "/models", None).await;
        if response.is_err() && llm::last_status(app) == Some(401) {
            renew(app).await?;
            response = llm::fetch(app, &provider, "/models", None).await;
        }
        let list = llm::json(app, &provider, response.map_err(explained)?).await?;
        let Some(models) = list.get("models").and_then(Value::as_array) else {
            return Err(Error::Runtime(format!("{} listed no models", provider.name)));
        };
        llm::learn_windows(app, models, "slug");
        let mut ids: Vec<String> = models
            .iter()
            .filter(|model| model["visibility"] == "list")
            .filter_map(|model| model["slug"].as_str().map(str::to_string))
            .collect();
        ids.sort();
        call.result = Some(ids);
        Ok(())
    })
}

/// Whether what the model reasoned goes back with this conversation.
fn sends_kept(exchange: &Exchange) -> bool {
    exchange.messages.borrow().iter().any(|message| {
        let kept = message.get("_extras").and_then(|extras| extras.get(KEPT));
        kept.is_some_and(|kept| kept["provider"] == exchange.provider.name && kept["model"] == exchange.model)
    })
}

/// Removes what `goes` of it from the conversation in memory, for this process; the saved chat still holds it.
fn drop_kept(messages: &Messages, mut goes: impl FnMut(String) -> bool) {
    for message in messages.borrow_mut().iter_mut() {
        let Some(Value::Object(extras)) = message.get_mut("_extras") else {
            continue;
        };
        if extras.get(KEPT).is_some_and(|kept| goes(kept["items"].to_string())) {
            extras.remove(KEPT);
            if extras.is_empty() {
                message.remove("_extras");
            }
        }
    }
}

/// What an error of the plan means for the user, in place of its code.
fn explained(error: Error) -> Error {
    match error {
        Error::Runtime(why) | Error::Unavailable(why) if why.contains(SPENT) => Error::Runtime(SPENT_SAYS.into()),
        Error::Runtime(why) if why.contains(BARRED) => Error::Runtime(BARRED_SAYS.into()),
        error => error,
    }
}

/// Another pass in place of the one that was refused before its time.
async fn renew(app: &App) -> Result<()> {
    let sent = app.state::<Sent>().0.borrow().clone();
    sign_in::fresh(app, sent.as_deref()).await
}

/// The reply of the Responses API. A pass that is refused before its time is renewed once. What the model
/// reasoned holds only for the conversation it came from: once the API turns that down the conversation goes
/// on without it.
fn responses(app: &App, exchange: Exchange) -> LocalBoxFuture<'_, Result<Message>> {
    Box::pin(async move {
        let own = signed_in_to(&exchange.provider);
        let refused = |done: &Result<Message>, status| {
            matches!(done, Err(Error::Runtime(_))) && llm::last_status(app) == Some(status)
        };
        let known = app.state::<Refused>();
        drop_kept(&exchange.messages, |kept| known.0.borrow().contains(&kept));
        let mut done = llm::stream(app, &exchange, &Responses, None).await;
        if own && refused(&done, 401) {
            renew(app).await?;
            done = llm::stream(app, &exchange, &Responses, None).await;
        }
        if refused(&done, 400) && sends_kept(&exchange) {
            let mut dropped = HashSet::new();
            drop_kept(&exchange.messages, |kept| {
                dropped.insert(kept);
                true
            });
            done = llm::stream(app, &exchange, &Responses, None).await;
            // a request that is wrong without it too was refused for another reason
            if !refused(&done, 400) {
                known.0.borrow_mut().extend(dropped);
            }
        }
        if own { done.map_err(explained) } else { done }
    })
}
