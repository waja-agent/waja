//! What a front end does with a provider that the user signs in to: `account connect | disconnect <provider>`.

use futures_util::future::LocalBoxFuture;
use waja_core::{App, ui};
use waja_ext::llm;
use waja_protocol::{Query, encode_query};
use waja_util::{Error, Result};

use crate::chatgpt::{self, sign_in};

const USAGE: &str = "It is account connect | disconnect <provider>";

pub(super) fn command(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        let words: Vec<&str> = args.split_whitespace().collect();
        let (connects, name) = match words.as_slice() {
            ["connect", name] => (true, *name),
            ["disconnect", name] => (false, *name),
            _ => return Err(Error::Runtime(USAGE.into())),
        };
        if name != chatgpt::NAME || !llm::providers(app)?.contains_key(name) {
            return Err(Error::Runtime(format!("{name} is no provider that is signed in to")));
        }
        if connects {
            let visit = |url: &str| ui::write(app, &encode_query(&Query::Visit { url: url.into() }));
            sign_in::connect(app, &visit).await?;
        } else {
            sign_in::disconnect(app).await?;
        }
        ui::write(app, &encode_query(&Query::Ok {}))
    })
}
