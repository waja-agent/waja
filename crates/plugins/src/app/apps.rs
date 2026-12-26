//! What a front end changes of the apps: `app connect | refresh | disconnect | set`. A key and an address come
//! on the input, never as an argument, and nothing of them is in an error.

use futures_util::future::LocalBoxFuture;
use serde_json::Value;
use waja_core::{App, ui};
use waja_ext::apps::{self, Connect};
use waja_protocol::{AppSet, Query, encode_query};
use waja_util::{Error, Result};

use super::agents::given;

const USAGE: &str = "It is app connect [<id>], app refresh | disconnect <id>, or app set <id>";

pub(super) fn command(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        let words: Vec<&str> = args.split_whitespace().collect();
        let id = match words.as_slice() {
            ["connect"] => connect(app, None).await?,
            ["connect", id] => connect(app, Some(id)).await?,
            ["refresh", id] => {
                apps::refresh(app, id).await?;
                id.to_string()
            }
            ["set", id] => {
                let set = AppSet::read(&given(app).await?).map_err(Error::Runtime)?;
                apps::set(app, id, &set)?;
                id.to_string()
            }
            ["disconnect", id] => {
                apps::disconnect(app, id)?;
                return ui::write(app, &encode_query(&Query::Ok {}));
            }
            // no word is repeated: one of them may be a key
            _ => return Err(Error::Runtime(USAGE.into())),
        };
        let detail = apps::detail(app, &id)?;
        ui::write(app, &encode_query(&Query::App(Box::new(detail))))
    })
}

async fn connect(app: &App, id: Option<&str>) -> Result<String> {
    let input = read(&given(app).await?)?;
    let visit = |url: &str| ui::write(app, &encode_query(&Query::Visit { url: url.into() }));
    apps::connect(app, id, &input, &visit).await
}

fn read(input: &Value) -> Result<Connect> {
    let wrong = || Error::Runtime("To connect an app give an object with the texts key, url and title, or {}".into());
    let mut connect = Connect::default();
    for (name, value) in input.as_object().ok_or_else(wrong)? {
        let text = Some(value.as_str().ok_or_else(wrong)?.to_string());
        match name.as_str() {
            "key" => connect.key = text,
            "url" => connect.url = text,
            "title" => connect.title = text,
            _ => return Err(wrong()),
        }
    }
    Ok(connect)
}
