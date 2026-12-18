//! `provider` and `model`: choose who serves the model and which one, by name; `models` lists
//! what the provider offers. Dialogs are not ported.

use futures_util::future::LocalBoxFuture;
use serde_json::{Value, json};
use waja_core::commands::{self, Command};
use waja_core::config::{self, Settings};
use waja_core::hooks::{Plugin, Setup};
use waja_core::{App, ui};
use waja_util::{Error, Result};

use crate::statusline::{self, Item};
use crate::{agent, llm};

pub const NO_PROVIDER: &str = "No provider is set. Choose one with: provider <name>";
const BAD_ADDRESS: &str = "The address of a provider starts with http:// or https://";

pub const PLUGIN: Plugin = Plugin { id: "model", setup };

fn setup(setup: &mut Setup) -> Result<()> {
    let all: [(&'static str, &'static str, commands::Handler); 3] = [
        (
            "provider",
            "Choose the provider: provider, or provider <name> [url]",
            provider_command,
        ),
        ("model", "Choose the model: model, or model <id>", model_command),
        ("models", "List the models the provider offers", models_command),
    ];
    for (name, description, run) in all {
        commands::register(
            setup,
            Command {
                name,
                description,
                run,
                aliases: &[],
                options: &[],
            },
        );
    }
    setup.after(&statusline::ITEMS, -4, |app, call| {
        let settings = config::load(app)?;
        let id = settings.get("model").and_then(Value::as_str).unwrap_or_default();
        let model = id.rsplit('/').next().unwrap_or_default();
        let item = Item {
            text: if model.is_empty() {
                String::new()
            } else {
                format!("✻ {model}")
            },
            title: "Model".into(),
            ..Item::default()
        };
        if let Some(items) = call.result.as_mut() {
            items.push(("model".into(), item));
        }
        Ok(())
    });
    Ok(())
}

fn settings(value: Value) -> Settings {
    match value {
        Value::Object(settings) => settings,
        _ => Settings::new(),
    }
}

/// A string of the config, empty when it is missing or not a string.
pub fn configured(app: &App, key: &str) -> Result<String> {
    Ok(config::load(app)?
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string())
}

/// The provider the config names; none when it is missing, empty or unknown.
pub fn chosen(app: &App) -> Result<Option<llm::Provider>> {
    Ok(llm::providers(app)?.remove(&configured(app, "provider")?))
}

/// The provider the config names; without one, the error that says how to choose it.
pub fn provider(app: &App) -> Result<llm::Provider> {
    chosen(app)?.ok_or_else(|| Error::Runtime(NO_PROVIDER.into()))
}

/// Model ids in the order they are listed.
pub fn sorted(mut ids: Vec<String>) -> Vec<String> {
    ids.sort_by_key(|id| id.to_lowercase());
    ids
}

fn provider_command(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        if args.is_empty() {
            let name = configured(app, "provider")?;
            return ui::write(app, if name.is_empty() { "No provider is set" } else { &name });
        }
        agent::idle(app)?;
        let (name, address) = args.split_once(char::is_whitespace).unwrap_or((&args, ""));
        let address = address.trim();
        let known = llm::providers(app)?;
        let Some(provider) = known.get(name) else {
            return Err(Error::Lookup(format!("Unknown provider: {name}")));
        };
        let web = address.starts_with("http://") || address.starts_with("https://");
        if !address.is_empty() && (!web || address.contains(char::is_whitespace)) {
            return Err(Error::Runtime(BAD_ADDRESS.into()));
        }
        if name != configured(app, "provider")? {
            // the model belonged to the other provider
            config::save(app, settings(json!({"provider": name, "model": ""})), true)?;
        }
        config::save(app, settings(json!({"providers": {name: {"key": provider.key}}})), true)?;
        if !address.is_empty() {
            config::save(app, settings(json!({"providers": {name: {"url": address}}})), true)?;
        }
        // the model is told the name only: the address, and who can be reached at it, is not its
        // business (a ruled difference from the original, which repeats the whole command)
        agent::note(
            app,
            &format!("/provider {name}"),
            &format!("Provider changed to {name}"),
        )
    })
}

fn model_command(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        if args.is_empty() {
            let id = configured(app, "model")?;
            return ui::write(app, if id.is_empty() { "No model is set" } else { &id });
        }
        if chosen(app)?.is_none() {
            return Err(Error::Runtime(NO_PROVIDER.into()));
        }
        config::save(app, settings(json!({"model": args})), true)?;
        agent::note(app, &format!("/model {args}"), &format!("Model changed to {args}"))
    })
}

fn models_command(app: &App, _args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        let provider = provider(app)?;
        let ids = sorted(llm::models(app, &provider).await?);
        if ids.is_empty() {
            return ui::write(app, &format!("No models listed by {}", provider.name));
        }
        for id in ids {
            ui::write(app, &id)?;
        }
        Ok(())
    })
}
