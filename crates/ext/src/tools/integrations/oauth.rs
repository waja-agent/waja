//! User-initiated authorization code flow. Credentials never enter model arguments.
use super::*;
use reqwest::Url;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use waja_util::{
    fs::{read_optional, set_private, write_atomic},
    hash::sha256_hex,
    id::random_hex,
};

pub(super) fn base64(input: &[u8], urlsafe: bool) -> String {
    let table = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for block in input.chunks(3) {
        let n = u32::from_be_bytes([0, block[0], *block.get(1).unwrap_or(&0), *block.get(2).unwrap_or(&0)]);
        for i in 0..4 {
            if i > block.len() {
                if !urlsafe {
                    out.push('=')
                }
                continue;
            }
            out.push(table[((n >> (18 - i * 6)) & 63) as usize] as char)
        }
    }
    if urlsafe {
        out.replace('+', "-").replace('/', "_")
    } else {
        out
    }
}
fn place(app: &App, name: &str, s: &Value) -> Result<PathBuf> {
    let digest = sha256_hex(serde_json::to_string(&(name, &s["url"], &s["oauth"]))?.as_bytes());
    Ok(app.home().join("mcp-auth").join(digest))
}
fn file(app: &App, name: &str, s: &Value) -> Result<PathBuf> {
    store::private(&app.home().join("mcp-auth"))?;
    let path = place(app, name, s)?;
    if path.is_symlink() {
        return Err(err("Invalid MCP token file"));
    }
    Ok(path)
}
/// What is there to open a server with.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Pass {
    None,
    /// It opens the server, or can be changed for one that does.
    Good,
    /// It opened the server once.
    Gone,
}

/// Looks at what is kept for a server, and whether that is a key of the user. It writes nothing.
pub(crate) fn kept(app: &App, name: &str, s: &Value) -> Result<(Pass, bool)> {
    let path = place(app, name, s)?;
    if path.is_symlink() {
        return Ok((Pass::Gone, false));
    }
    let Some(text) = read_optional(&path)? else {
        return Ok((Pass::None, false));
    };
    let saved: Value = serde_json::from_str(&text).unwrap_or_default();
    let lasts = saved["expires"].as_i64().unwrap_or(0) > app.now() + 30;
    let good = field(&saved, "refresh_token").is_ok() || field(&saved, "access_token").is_ok() && lasts;
    Ok((if good { Pass::Good } else { Pass::Gone }, saved["key"] == true))
}

/// Keeps a key that the user made with the maker of a server, as a sign-in that lasts.
pub(crate) fn keep_key(app: &App, name: &str, s: &Value, key: &str) -> Result<()> {
    keep(
        app,
        name,
        s,
        &json!({"key": true, "access_token": key, "expires": i64::MAX}),
    )
}

/// Notes that what is kept opens nothing any more, and drops it.
pub(crate) fn expire(app: &App, name: &str, s: &Value) -> Result<()> {
    let (_, key) = kept(app, name, s)?;
    keep(app, name, s, &json!({"key": key}))
}

fn keep(app: &App, name: &str, s: &Value, saved: &Value) -> Result<()> {
    let path = file(app, name, s)?;
    write_atomic(&path, &serde_json::to_vec(saved)?)?;
    set_private(&path)
}

/// What is kept for a server as it is, for [`put_back`].
pub(crate) fn whole(app: &App, name: &str, s: &Value) -> Result<Option<String>> {
    read_optional(&place(app, name, s)?)
}

pub(crate) fn put_back(app: &App, name: &str, s: &Value, before: Option<String>) -> Result<()> {
    match before {
        None => logout(app, name, s),
        Some(text) => {
            let path = file(app, name, s)?;
            write_atomic(&path, text.as_bytes())?;
            set_private(&path)
        }
    }
}

pub(crate) fn logout(app: &App, name: &str, s: &Value) -> Result<()> {
    let path = file(app, name, s)?;
    if path.exists() {
        std::fs::remove_file(path)?
    }
    Ok(())
}
fn url(v: &str) -> Result<Url> {
    if !endpoint(v) {
        return Err(err("Invalid OAuth endpoint"));
    }
    Url::parse(v).map_err(|_| err("Invalid OAuth endpoint"))
}
fn field<'a>(item: &'a Value, k: &str) -> Result<&'a str> {
    item[k]
        .as_str()
        .filter(|v| !v.is_empty() && !v.chars().any(char::is_control))
        .ok_or_else(|| err(&format!("Missing OAuth {k}")))
}
async fn get(app: &App, uri: &str) -> Result<Value> {
    rpc::http_json(
        app,
        HttpRequest {
            url: url(uri)?.to_string(),
            method: "GET",
            headers: vec![("Accept".into(), "application/json".into())],
            body: None,
            timeout: WAIT,
        },
    )
    .await
}
/// Whether a server has answered that there is nothing to read at an address.
fn is_no_page(error: &Error) -> bool {
    matches!(error, Error::Json(_)) || error.to_string().contains("HTTP 4")
}
async fn metadata(app: &App, s: &Value) -> Result<Value> {
    let target = url(field(s, "url")?)?;
    let opts = &s["oauth"];
    let explicit = opts["auth_server_metadata_url"].as_str();
    let doc = if let Some(uri) = explicit {
        get(app, uri).await?
    } else {
        let origin = target.origin().ascii_serialization();
        let path = target.path().trim_end_matches('/');
        let resource = match get(app, &format!("{origin}/.well-known/oauth-protected-resource{path}")).await {
            Ok(data) => Some(data),
            Err(_) if !path.is_empty() => get(app, &format!("{origin}/.well-known/oauth-protected-resource"))
                .await
                .ok(),
            _ => None,
        };
        if let Some(actual) = resource.as_ref().and_then(|v| v["resource"].as_str())
            && actual.trim_end_matches('/') != target.as_str().trim_end_matches('/')
        {
            return Err(err("OAuth metadata resource mismatch"));
        }
        let auth = resource
            .as_ref()
            .and_then(|v| v["authorization_servers"][0].as_str())
            .unwrap_or(&origin);
        let issuer = url(auth)?;
        if target.scheme() == "https" && issuer.scheme() != "https" {
            return Err(err("Invalid authorization server"));
        }
        let base = issuer.origin().ascii_serialization();
        let suffix = issuer.path().trim_end_matches('/');
        let doc = match get(app, &format!("{base}/.well-known/oauth-authorization-server{suffix}")).await {
            Ok(v) => v,
            Err(_) => get(app, &format!("{base}{suffix}/.well-known/openid-configuration"))
                .await
                .map_err(|error| if is_no_page(&error) { err(NO_SIGN_IN) } else { error })?,
        };
        if field(&doc, "issuer")?.trim_end_matches('/') != auth.trim_end_matches('/') {
            return Err(err("OAuth issuer mismatch"));
        }
        doc
    };
    for k in ["authorization_endpoint", "token_endpoint"] {
        let dest = url(field(&doc, k)?)?;
        if target.scheme() == "https" && dest.scheme() != "https" {
            return Err(err("OAuth requires HTTPS"));
        }
        if opts.get("client_secret").is_some() && explicit.is_none() && dest.origin() != target.origin() {
            return Err(err(
                "Pin auth_server_metadata_url for a confidential client using another origin",
            ));
        }
    }
    if let Some(methods) = doc["code_challenge_methods_supported"].as_array()
        && !methods.contains(&json!("S256"))
    {
        return Err(err("Server does not support S256 PKCE"));
    }
    Ok(doc)
}

async fn exchange(
    app: &App,
    s: &Value,
    path: &std::path::Path,
    mut saved: Value,
    grant: &[(&str, &str)],
) -> Result<String> {
    let mut pairs = vec![
        ("client_id", field(&saved, "client_id")?),
        ("resource", field(s, "url")?),
    ];
    pairs.extend_from_slice(grant);
    let secret = s["oauth"]["client_secret"].as_str().map(|k| config::resolve(app, k));
    if let Some(value) = &secret {
        pairs.push(("client_secret", value))
    }
    let mut form = Url::parse("https://localhost/").map_err(|_| err("OAuth form"))?;
    form.query_pairs_mut().extend_pairs(pairs);
    let token = rpc::http_json(
        app,
        HttpRequest {
            method: "POST",
            url: url(field(&saved, "token_endpoint")?)?.to_string(),
            headers: vec![("Content-Type".into(), "application/x-www-form-urlencoded".into())],
            body: Some(form.query().unwrap_or_default().as_bytes().to_vec()),
            timeout: WAIT,
        },
    )
    .await?;
    let access = field(&token, "access_token")?.to_owned();
    if token["token_type"]
        .as_str()
        .is_some_and(|t| !t.eq_ignore_ascii_case("bearer"))
    {
        return Err(err("Expected OAuth bearer token"));
    }
    saved["access_token"] = json!(access);
    if token["refresh_token"].is_string() {
        saved["refresh_token"] = token["refresh_token"].clone()
    }
    saved["expires"] = json!(app.now().saturating_add(token["expires_in"].as_i64().unwrap_or(3600)));
    write_atomic(path, &serde_json::to_vec(&saved)?)?;
    set_private(path)?;
    Ok(access)
}
pub(super) async fn access(app: &App, name: &str, s: &Value) -> Result<String> {
    if !app.home().join("mcp-auth").exists() {
        return Ok(String::new());
    }
    let path = file(app, name, s)?;
    let Some(text) = read_optional(&path)? else {
        return Ok(String::new());
    };
    let saved: Value = serde_json::from_str(&text)?;
    if saved["expires"].as_i64().unwrap_or(0) > app.now() + 30 {
        return Ok(field(&saved, "access_token")?.into());
    }
    renewed(app, s, &path, saved).await
}

/// Changes what is kept for a server for something newer, before it ends by itself.
pub(crate) async fn renew(app: &App, name: &str, s: &Value) -> Result<()> {
    let path = file(app, name, s)?;
    let text = read_optional(&path)?.ok_or_else(|| err(UNAUTHORIZED))?;
    renewed(app, s, &path, serde_json::from_str(&text)?).await.map(drop)
}

async fn renewed(app: &App, s: &Value, path: &std::path::Path, saved: Value) -> Result<String> {
    let refresh = field(&saved, "refresh_token").map_err(|_| err(EXPIRED))?.to_owned();
    let grant = [("grant_type", "refresh_token"), ("refresh_token", refresh.as_str())];
    exchange(app, s, path, saved, &grant).await.map_err(|error| {
        // so is a grant refused that the maker or the user took back
        let refused = ["HTTP 400", "HTTP 403"]
            .iter()
            .any(|code| error.to_string().ends_with(code));
        if refused || needs_sign_in(&error) {
            err(EXPIRED)
        } else {
            error
        }
    })
}

async fn callback(listener: TcpListener, redirect: &Url, state: &str) -> Result<String> {
    loop {
        let (mut socket, _) = listener.accept().await?;
        let mut buf = Vec::new();
        let read = async {
            // all of it: a socket closed with something unread is reset, and the browser shows no page
            let mut part = [0; 1024];
            while buf.len() < 65536 && !buf.windows(4).any(|end| end == b"\r\n\r\n") {
                match socket.read(&mut part).await? {
                    0 => break,
                    n => buf.extend_from_slice(&part[..n]),
                }
            }
            Result::Ok(())
        };
        if !matches!(tokio::time::timeout(Duration::from_secs(3), read).await, Ok(Ok(()))) {
            continue;
        }
        let request = String::from_utf8_lossy(&buf);
        let line = request.lines().next().unwrap_or_default();
        let target = line
            .strip_prefix("GET ")
            .and_then(|v| v.split_whitespace().next())
            .and_then(|v| redirect.join(v).ok());
        if let Some(target) = target
            && target.origin() == redirect.origin()
            && target.path() == redirect.path()
        {
            let query = target.query_pairs().collect::<BTreeMap<_, _>>();
            if query.get("state").is_some_and(|v| v == state) {
                let code = query
                    .get("code")
                    .ok_or_else(|| err("OAuth authorization declined"))?
                    .to_string();
                let _=socket.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: text/plain\r\nCache-Control: no-store\r\n\r\nWaja received the code. You can close this tab.").await;
                return Ok(code);
            }
        }
        let _ = socket
            .write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n")
            .await;
    }
}

/// Lets the user sign in at the page that `visit` is given.
pub(crate) async fn login(app: &App, name: &str, s: &Value, visit: &dyn Fn(&str) -> Result<()>) -> Result<()> {
    let opts = &s["oauth"];
    if s["type"] == "local" || opts == false {
        return Err(err("OAuth is disabled for this service"));
    }
    let doc = metadata(app, s).await?;
    let fixed = opts["redirect_uri"].as_str().map(url).transpose()?;
    let port = if let Some(uri) = &fixed {
        if uri.scheme() != "http" || !matches!(uri.host_str(), Some("127.0.0.1" | "localhost")) || uri.query().is_some()
        {
            return Err(err("Expected HTTP loopback callback"));
        }
        uri.port().ok_or_else(|| err("Specify a callback port"))?
    } else {
        u16::try_from(opts["callback_port"].as_u64().unwrap_or(0)).map_err(|_| err("Bad callback port"))?
    };
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    let redirect = fixed.unwrap_or(url(&format!(
        "http://127.0.0.1:{}/mcp/callback",
        listener.local_addr()?.port()
    ))?);
    let client = if let Some(id) = opts["client_id"].as_str() {
        id.to_owned()
    } else {
        // who knows no newcomers has a client that is made by hand
        let uri = url(field(&doc, "registration_endpoint").map_err(|_| err(NO_SIGN_IN))?)?;
        if uri.origin() != url(field(&doc, "issuer")?)?.origin() {
            return Err(err("Unexpected registration origin"));
        }
        let res=rpc::http_json(app,HttpRequest{
            method:"POST",url:uri.to_string(),headers:vec![("Content-Type".into(),"application/json".into())],
            body:Some(json!({"client_name":"Waja","redirect_uris":[redirect.as_str()],"grant_types":["authorization_code","refresh_token"],"response_types":["code"],"token_endpoint_auth_method":"none"}).to_string().into_bytes()),timeout:WAIT
        }).await?;
        field(&res, "client_id")?.to_owned()
    };
    let verifier = random_hex(32);
    let challenge = base64(&Sha256::digest(verifier.as_bytes()), true);
    let state = random_hex(24);
    let mut auth = url(field(&doc, "authorization_endpoint")?)?;
    auth.query_pairs_mut().extend_pairs([
        ("client_id", client.as_str()),
        ("response_type", "code"),
        ("state", state.as_str()),
        ("code_challenge", challenge.as_str()),
        ("code_challenge_method", "S256"),
        ("redirect_uri", redirect.as_str()),
        ("resource", field(s, "url")?),
    ]);
    if let Some(scope) = opts["scope"].as_str() {
        auth.query_pairs_mut().append_pair("scope", scope);
    }
    visit(auth.as_str())?;
    let cancel = kernel::cancel(app);
    let code = tokio::select! {
        _=cancel.cancelled()=>return Err(Error::Interrupted{partial:None}),
        r=tokio::time::timeout(Duration::from_secs(180),callback(listener,&redirect,&state))=>r.map_err(|_|err("OAuth callback timed out"))??
    };
    let data = json!({"client_id":client,"token_endpoint":doc["token_endpoint"]});
    exchange(
        app,
        s,
        &file(app, name, s)?,
        data,
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("code_verifier", &verifier),
            ("redirect_uri", redirect.as_str()),
        ],
    )
    .await?;
    Ok(())
}
