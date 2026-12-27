//! Sign in with ChatGPT: the user lets Waja use their plan, and OpenAI gives out a pass for it.
//!
//! What is kept is in `model-auth/chatgpt.json` of the home, for its owner alone. Nothing of it is in the
//! config, an argument, the environment, an error, a log or an answer to a front end. Every process of the
//! home shares it, so whoever renews the pass holds the lock beside it: the one that renews is taken back by
//! OpenAI as soon as it gave out the next.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::net::TcpListener;
use waja_core::{App, kernel};
use waja_ext::signin::{self, Proof};
use waja_util::fs::{create_private_dir, read_optional, set_private, write_atomic};
use waja_util::id::random_hex;
use waja_util::lock::FileLock;
use waja_util::{Error, Result};

const ISSUER: &str = "https://auth.openai.com";
const AUTHORIZE: &str = "https://auth.openai.com/api/accounts/authorize";
const TOKEN: &str = "https://auth.openai.com/api/accounts/oauth/token";
const ABOUT: &str = "https://auth.openai.com/.well-known/openid-configuration";
const RESOURCE: &str = "https://api.openai.com/v1";
/// Whom OpenAI does not know yet: it gives out an id at the first sign-in.
const NEWCOMER: &str = "dynamic_agent_client";
const SCOPE: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
/// The scope that lets the plan be used. The user may leave it out.
const PLAN: &str = "chatgpt.tokens.use.direct";
const PORT: u16 = 1455;
/// How long the user has to sign in.
const PATIENCE: Duration = Duration::from_secs(15 * 60);
/// How long another process may hold the lock.
const HELD: Duration = Duration::from_secs(60);
/// How long it may take to tell OpenAI that a pass is given back.
const GOODBYE: Duration = Duration::from_secs(10);
/// A pass that has fewer seconds left is renewed before it is used.
const SPARE: i64 = 60;
/// How long a renewal that has begun is still waited for once the user stops the turn. It goes on by itself.
const STOPPED: Duration = Duration::from_secs(2);

/// What OpenAI says when a pass cannot be renewed any more.
const GONE: [&str; 6] = [
    "invalid_grant",
    "invalid_refresh_token",
    "token_expired",
    "refresh_token_expired",
    "refresh_token_invalidated",
    "refresh_token_reused",
];

const SIGNED_OUT: &str =
    "You are not signed in to ChatGPT. Sign in in the settings, or with waja account connect chatgpt";
const NOT_UNDERSTOOD: &str = "OpenAI answered the sign-in with something else than expected";

fn error(why: &str) -> Error {
    Error::Runtime(why.into())
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value[key]
        .as_str()
        .filter(|text| !text.is_empty() && !text.chars().any(char::is_control))
}

// ---- what is kept ----

fn folder(app: &App) -> PathBuf {
    app.home().join("model-auth")
}

fn file(app: &App) -> PathBuf {
    folder(app).join("chatgpt.json")
}

/// What is kept; what cannot be read is as good as nothing.
fn kept(app: &App) -> Option<Value> {
    let file = file(app);
    if folder(app).is_symlink() || file.is_symlink() {
        return None;
    }
    let kept: Value = serde_json::from_str(&read_optional(&file).ok()??).ok()?;
    kept.is_object().then_some(kept)
}

fn keep(app: &App, kept: &Value) -> Result<()> {
    let file = file(app);
    if file.is_symlink() {
        return Err(error(
            "The file of the ChatGPT sign-in is a link, so nothing is kept in it",
        ));
    }
    write_atomic(&file, &serde_json::to_vec(kept)?)?;
    set_private(&file)
}

/// The lock of what is kept. It is waited for without holding up the rest of this process, which may have it,
/// and until the user stops the turn.
async fn lock(app: &App) -> Result<FileLock> {
    let folder = folder(app);
    match create_private_dir(&folder) {
        Err(why) if folder.is_symlink() || !folder.is_dir() => return Err(why),
        _ => {}
    }
    let taken = async {
        loop {
            if let Some(lock) = FileLock::try_exclusive(&folder.join("chatgpt.lock"))? {
                return Ok(lock);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let late = || Error::Unavailable("Another Waja has held the ChatGPT sign-in for a minute".into());
    let cancel = kernel::cancel(app);
    tokio::select! {
        taken = tokio::time::timeout(HELD, taken) => taken.map_err(|_| late())?,
        () = cancel.cancelled() => Err(Error::Interrupted { partial: None }),
    }
}

/// What opens the plan, as it is kept now; `None` when the user is not signed in.
pub(crate) fn pass(app: &App) -> Option<String> {
    text(&kept(app)?, "access").map(str::to_owned)
}

// ---- renewing ----

/// Sees to it that the pass lasts for a request, and is not the one that was `refused`.
pub(crate) async fn fresh(app: &App, refused: Option<&str>) -> Result<()> {
    let good = |kept: &Value| {
        let lasts = kept["expires"].as_i64().unwrap_or(0) > app.now() + SPARE;
        lasts && text(kept, "access").is_some_and(|pass| Some(pass) != refused)
    };
    let signed_in = |kept: &Value| text(kept, "access").is_some();
    match kept(app).filter(signed_in) {
        None => return Err(error(SIGNED_OUT)),
        Some(kept) if good(&kept) => return Ok(()),
        Some(_) => {}
    }
    let lock = lock(app).await?;
    // another one may have renewed it, or signed out, while this one waited
    let kept = kept(app).filter(signed_in).ok_or_else(|| error(SIGNED_OUT))?;
    if good(&kept) {
        return Ok(());
    }
    // OpenAI takes the old pass back as it gives out the next, so whoever asked and gives up, as after a time
    // limit, must not take the answer along
    let own = app.rc();
    let renewal = tokio::task::spawn_local(async move {
        let _lock = lock;
        renew(&own, kept).await
    });
    let cancel = kernel::cancel(app);
    let stopped = async {
        cancel.cancelled().await;
        tokio::time::sleep(STOPPED).await;
    };
    tokio::select! {
        done = renewal => done.map_err(|_| error("The ChatGPT sign-in could not be renewed"))?,
        () = stopped => Err(Error::Interrupted { partial: None }),
    }
}

/// Gets the next pass and keeps it. The caller has the lock.
async fn renew(app: &App, mut kept: Value) -> Result<()> {
    let (Some(client), Some(refresh)) = (text(&kept, "client"), text(&kept, "refresh")) else {
        sign_off(app, &mut kept)?;
        return Err(error(SIGNED_OUT));
    };
    let form = [
        ("grant_type", "refresh_token"),
        ("client_id", client),
        ("refresh_token", refresh),
        ("resource", RESOURCE),
    ];
    let (status, answer) = signin::post_form(app, TOKEN, &form).await?;
    if (200..300).contains(&status) {
        take(app, &mut kept, &answer)?;
        return keep(app, &kept);
    }
    if GONE.contains(&code(&answer)) {
        sign_off(app, &mut kept)?;
        return Err(error("Your ChatGPT sign-in has ended. Sign in again"));
    }
    let why = format!("OpenAI did not renew the ChatGPT sign-in: it answered {status}");
    Err(if waja_ai::decode::passing(status) {
        Error::Unavailable(why)
    } else {
        Error::Runtime(why)
    })
}

/// The code of an error, in either of the forms it comes in.
fn code(answer: &Value) -> &str {
    let nested = answer["error"]["code"].as_str();
    nested.or(answer["error"].as_str()).unwrap_or_default()
}

/// Takes the pass of an answer into what is kept, with what renews it.
fn take(app: &App, kept: &mut Value, answer: &Value) -> Result<()> {
    let bearer = answer["token_type"].as_str().unwrap_or("bearer");
    let access = text(answer, "access_token").filter(|_| bearer.eq_ignore_ascii_case("bearer"));
    kept["access"] = access.ok_or_else(|| error(NOT_UNDERSTOOD))?.into();
    if let Some(refresh) = text(answer, "refresh_token") {
        kept["refresh"] = refresh.into();
    }
    let lasts = answer["expires_in"].as_i64().unwrap_or(3600);
    kept["expires"] = app.now().saturating_add(lasts).into();
    Ok(())
}

/// Drops the pass. Who the user is to OpenAI stays, for the next sign-in.
fn sign_off(app: &App, kept: &mut Value) -> Result<()> {
    if let Some(kept) = kept.as_object_mut() {
        for name in ["access", "refresh", "expires"] {
            kept.remove(name);
        }
    }
    keep(app, kept)
}

// ---- signing in and out ----

/// A name for this home that says nothing of it: OpenAI wants one that stays.
fn host() -> String {
    let hex = random_hex(16);
    let variant = ["8", "9", "a", "b"][usize::from(hex.as_bytes()[16]) % 4];
    format!(
        "urn:uuid:{}-{}-4{}-{variant}{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[13..16],
        &hex[17..20],
        &hex[20..]
    )
}

/// Who this Waja is to OpenAI, for a try to sign in: its id, if it has one, and the name of the home. OpenAI may
/// have forgotten the id, and then shows a page that never comes back. So the try after one that led nowhere is
/// that of a newcomer.
async fn begin(app: &App) -> Result<(Option<String>, String)> {
    let _lock = lock(app).await?;
    let mut kept = kept(app).unwrap_or_else(|| json!({}));
    let known = text(&kept, "client").filter(|_| kept["tried"] != true);
    let known = known.map(str::to_owned);
    let host = text(&kept, "host").map_or_else(host, str::to_owned);
    if known.is_some() {
        kept["tried"] = true.into();
        keep(app, &kept)?;
    }
    Ok((known, host))
}

/// The page came back, so OpenAI knows the id.
async fn came_back(app: &App) -> Result<()> {
    let _lock = lock(app).await?;
    let Some(Value::Object(mut kept)) = kept(app) else {
        return Ok(()); // it was signed out
    };
    kept.remove("tried");
    keep(app, &kept.into())
}

/// Lets the user sign in at the page that `visit` is given. Until that is done nothing of what was kept is
/// lost.
pub(crate) async fn connect(app: &App, visit: &dyn Fn(&str) -> Result<()>) -> Result<()> {
    let (known, host) = begin(app).await?;

    let listener = match TcpListener::bind(("127.0.0.1", PORT)).await {
        Ok(listener) => listener,
        Err(_) => TcpListener::bind(("127.0.0.1", 0)).await?,
    };
    let redirect = format!("http://127.0.0.1:{}/auth/callback", listener.local_addr()?.port());
    let Proof { verifier, challenge } = Proof::new();
    let (state, nonce) = (random_hex(24), random_hex(24));
    let mut asks = vec![
        ("client_id", known.as_deref().unwrap_or(NEWCOMER)),
        ("ext_agent_host_id", &host),
        ("response_type", "code"),
        ("redirect_uri", &redirect),
        ("scope", SCOPE),
        ("resource", RESOURCE),
        ("state", &state),
        ("nonce", &nonce),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
    ];
    if known.is_none() {
        asks.push(("agent_name_hint", "Waja"));
    }
    visit(&signin::address(AUTHORIZE, &asks)?)?;

    let cancel = kernel::cancel(app);
    let brought = tokio::select! {
        () = cancel.cancelled() => return Err(Error::Interrupted { partial: None }),
        brought = tokio::time::timeout(PATIENCE, signin::callback(listener, &redirect, &state)) =>
            brought.map_err(|_| error("Nobody signed in to ChatGPT within 15 minutes"))??,
    };
    if known.is_some() {
        came_back(app).await?;
    }
    let code = brought.get("code").filter(|code| !code.is_empty());
    let code = code.ok_or_else(|| error("The ChatGPT sign-in was declined"))?;
    let given = brought.get("client_id").filter(|id| !id.is_empty() && *id != NEWCOMER);
    let client = match (known.as_ref(), given) {
        (Some(known), Some(given)) if known != given => return Err(error(NOT_UNDERSTOOD)),
        (Some(id), _) | (None, Some(id)) => id,
        (None, None) => return Err(error(NOT_UNDERSTOOD)),
    };

    let form = [
        ("grant_type", "authorization_code"),
        ("client_id", client),
        ("code", code),
        ("code_verifier", &verifier),
        ("redirect_uri", &redirect),
        ("resource", RESOURCE),
    ];
    let (status, answer) = signin::post_form(app, TOKEN, &form).await?;
    if !(200..300).contains(&status) {
        return Err(error(&format!(
            "OpenAI did not take the ChatGPT sign-in: it answered {status}"
        )));
    }
    let scopes = text(&answer, "scope").or(brought.get("scope").map(String::as_str));
    if !scopes.unwrap_or_default().split(' ').any(|scope| scope == PLAN) {
        return Err(error(
            "You signed in, but did not allow Waja to use your ChatGPT plan, so nothing was kept",
        ));
    }
    let said = text(&answer, "id_token").and_then(signin::claims);
    let said = said.filter(|said| is_for(said, client, &nonce, app.now()));
    let subject = said.as_ref().and_then(|said| text(said, "sub"));
    let subject = subject.ok_or_else(|| error(NOT_UNDERSTOOD))?;
    let mut now = json!({"host": host, "client": client, "subject": subject});
    take(app, &mut now, &answer)?;
    if text(&now, "refresh").is_none() {
        return Err(error(NOT_UNDERSTOOD));
    }

    let lock = lock(app).await?;
    let before = kept(app).filter(|before| text(before, "access").is_some());
    if before
        .as_ref()
        .is_some_and(|before| text(before, "subject") != Some(subject))
    {
        drop(lock);
        give_back(app, &now).await;
        return Err(error("That is another ChatGPT account. Sign out first to change it"));
    }
    keep(app, &now)?;
    drop(lock);
    // with the same id it is the same right, only renewed
    if let Some(before) = before.filter(|before| text(before, "client") != Some(client)) {
        give_back(app, &before).await;
    }
    Ok(())
}

/// Whether an ID token is of OpenAI, for this client and this sign-in, and has not ended.
fn is_for(said: &Value, client: &str, nonce: &str, now: i64) -> bool {
    let audience = match &said["aud"] {
        Value::Array(all) => all.iter().any(|one| one == client),
        one => one == client,
    };
    let issuer = said["iss"].as_str().unwrap_or_default().trim_end_matches('/');
    audience && issuer == ISSUER && said["nonce"] == nonce && said["exp"].as_i64().unwrap_or(0) > now
}

/// Forgets all that is kept, and tells OpenAI so. That it could not be told changes nothing here: the user can
/// take the rights of Waja back in the settings of ChatGPT too.
pub(crate) async fn disconnect(app: &App) -> Result<()> {
    if !folder(app).exists() {
        return Ok(());
    }
    let _lock = lock(app).await?;
    let before = kept(app);
    match std::fs::remove_file(file(app)) {
        Err(why) if why.kind() != std::io::ErrorKind::NotFound => return Err(why.into()),
        _ => {}
    }
    if let Some(before) = before {
        give_back(app, &before).await;
    }
    Ok(())
}

/// Tells OpenAI that a pass is not used any more, if it can be told soon.
async fn give_back(app: &App, kept: &Value) {
    let _ = tokio::time::timeout(GOODBYE, revoke(app, kept)).await;
}

async fn revoke(app: &App, kept: &Value) -> Option<()> {
    let (client, refresh) = (text(kept, "client")?, text(kept, "refresh")?);
    let (_, about) = signin::get(app, ABOUT).await.ok()?;
    let place = text(&about, "revocation_endpoint").filter(|url| url.starts_with(&format!("{ISSUER}/")))?;
    let form = [
        ("token", refresh),
        ("token_type_hint", "refresh_token"),
        ("client_id", client),
    ];
    signin::post_form(app, place, &form).await.ok().map(drop)
}
