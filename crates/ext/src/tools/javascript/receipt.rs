//! A VM snapshot identifies each pending host call. Store the result of each
//! sibling independently before waking the guest, including calls completed
//! by the MCP host after the client exited.
use super::*;
use waja_util::FileLock;
mod verify;

pub(super) struct Context<'a> {
    request: &'a Value,
    tools: &'a [Value],
    servers: &'a [String],
    record: &'a Record,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct Receipt {
    pub(crate) chat: String,
    pub(crate) tool: String,
    job: String,
    key: String,
}
#[derive(serde::Serialize, serde::Deserialize)]
enum Mark {
    Prepared(String),
    Started,
    File(String),
    Answer(Value),
}
tokio::task_local! {
    // A mismatched receipt cannot be replaced by polling again inside
    // the same model turn. A subsequent user turn can check again.
    pub(crate) static REJECTED:std::cell::RefCell<std::collections::BTreeSet<String>>;
    pub(super) static ACTIVE:Receipt;
    pub(crate) static IN_FLIGHT:Rc<std::cell::Cell<bool>>;
    static DISCONNECTED:std::cell::Cell<bool>;
}
/// A server error reply or a local validation failure is conclusive.
/// Only an exchange that started and failed to return can need a lookup.
pub(crate) fn pending(value: bool) {
    let _ = IN_FLIGHT.try_with(|flag| flag.set(value));
}
pub(crate) fn disconnected() {
    let _ = DISCONNECTED.try_with(|flag| flag.set(true));
}
pub(crate) fn current() -> Option<Receipt> {
    ACTIVE.try_with(Clone::clone).ok()
}

impl Receipt {
    pub(super) fn path(&self, app: &App) -> Result<PathBuf> {
        let folder = chat::folder(app, &self.chat)?;
        let dir = folder.join("code-jobs");
        if !jobs::valid(&self.job)
            || self.key.len() != 64
            || !self.key.bytes().all(|c| c.is_ascii_hexdigit())
            || app.home().join("chats").is_symlink()
            || folder.is_symlink()
            || dir.is_symlink()
            || !dir.join(&self.job).is_file()
        {
            return Err(err("Invalid or expired background receipt"));
        }
        let path = dir.join(format!("{}.{}", self.job, self.key));
        if path.is_symlink() {
            return Err(err("Unsafe receipt"));
        }
        Ok(path)
    }
    pub(crate) fn claim(&self, app: &App) -> Result<FileLock> {
        self.claim_for(app, None)
    }
    pub(crate) fn running(&self, app: &App) -> bool {
        self.path(app)
            .and_then(|path| load::<Mark>(&path))
            .is_ok_and(|m| matches!(m, Mark::Started))
    }
    pub(crate) fn prepare(&self, app: &App, request: &str) -> Result<()> {
        persist(&self.path(app)?, &Mark::Prepared(revision(request)))
    }
    pub(crate) fn claim_for(&self, app: &App, request: Option<&str>) -> Result<FileLock> {
        let path = self.path(app)?;
        let lock = path.with_added_extension("lock");
        if lock.is_symlink() {
            return Err(err("Invalid receipt lock"));
        }
        let guard = FileLock::try_exclusive(&lock)?.ok_or_else(|| err("External call already active"))?;
        match (request, load::<Mark>(&path)?) {
            (Some(payload), Mark::Prepared(hash)) if revision(payload) == hash => persist(&path, &Mark::Started)?,
            (None, Mark::Started) => {}
            _ => return Err(err("Unrecognized or already delivered call")),
        }
        Ok(guard)
    }
    // A crash after syncing the result but before replacing Started leaves
    // a complete, independently recoverable answer under the same call key.
    pub(crate) fn deliver(&self, app: &App, value: Value) -> Result<()> {
        let path = self.path(app)?;
        let ready = path.with_added_extension("confirmed");
        if ready.is_symlink() {
            return Err(err("Invalid result journal"));
        }
        persist(&ready, &Mark::Answer(value))?;
        std::fs::rename(&ready, &path)?;
        sync_folder(&path)
    }
    fn promote(path: &Path) -> Result<()> {
        let ready = path.with_added_extension("confirmed");
        if ready.try_exists()? {
            if !matches!(load::<Mark>(&ready)?, Mark::Answer(_)) {
                return Err(err("Invalid result journal"));
            }
            std::fs::rename(&ready, path)?;
            sync_folder(path)?;
        }
        Ok(())
    }
    pub(super) async fn recover(&self, app: &App, ctx: Option<&Context<'_>>) -> Result<Option<Value>> {
        let path = self.path(app)?;
        if !path.try_exists()? {
            return Ok(None);
        }
        let lock = path.with_added_extension("lock");
        let cancel = kernel::cancel(app);
        let deadline = Instant::now() + Duration::from_secs(600);
        let _guard = loop {
            if lock.is_symlink() {
                return Err(err("Unsafe receipt lock"));
            }
            if let Some(guard) = FileLock::try_exclusive(&lock)? {
                break guard;
            }
            if Instant::now() >= deadline {
                return Err(err("External call still active, wait again"));
            }
            tokio::select! {
                _=cancel.cancelled()=>return Err(Error::Interrupted{partial:None}),
                _=tokio::time::sleep(Duration::from_millis(50))=>{}
            }
        };
        Self::promote(&path)?;
        match load(&path)? {
            Mark::Prepared(_) => {
                // No worker consumed this ticket. Revoke it under the same
                // lock used to claim it; a fresh dispatch still needs approval.
                std::fs::remove_file(path)?;
                Ok(None)
            }
            Mark::Answer(v) => Ok(Some(v)),
            Mark::File(id) => Ok(Some(json!([true, crate::tools::snapshot::confirmed(app, &id)?]))),
            Mark::Started => {
                if let Some(ctx) = ctx
                    && let Some(value) = self.confirmed(app, ctx).await?
                {
                    self.deliver(app, value.clone())?;
                    return Ok(Some(value));
                }
                if !self.has_lookup(app) && self.retry_allowed(app, &path)? {
                    return Ok(None);
                }
                Err(err(format!(
                    "Interrupted {} has no confirmed result. Nothing was repeated. Report this pending job and stop. Do not retry this turn. A later request can check again. Only after external verification use /jobs resolve {} {} <verified JSON result> or cancel.",
                    self.tool,
                    self.job,
                    &self.key[..16]
                )))
            }
        }
    }
}

/// Called inside INVOKE after approval, immediately before running the tool.
/// Waiting for permission is safe to resume. Metadata reads do not mutate.
pub(crate) fn starting(app: &App, tool: &str) -> Result<()> {
    if !matches!(
        tool,
        "read" | "glob" | "grep" | "read_output" | "write" | "patch" | "edit"
    ) && let Some(r) = current()
    {
        persist(&r.path(app)?, &Mark::Started)?;
    }
    Ok(())
}
pub(crate) fn file(app: &App, id: &str) -> Result<()> {
    if let Some(r) = current() {
        persist(&r.path(app)?, &Mark::File(id.to_owned()))?
    }
    Ok(())
}
pub(super) async fn call(
    app: &App,
    request: &Value,
    tools: &[Value],
    servers: &[String],
    record: &Record,
    job: Option<&Journal>,
) -> Result<Value> {
    let Some(path) = job.and_then(|j| j.path.as_ref()).filter(|_| request["id"].is_string()) else {
        return Ok(answer(child(app, request, tools, servers, record).await));
    };
    let receipt = Receipt {
        tool: request["tool"].as_str().unwrap_or_default().into(),
        chat: chat::open_id(app).ok_or_else(|| err("Closed chat"))?,
        job: path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string(),
        key: waja_util::hash::sha256_hex(&serde_json::to_vec(request)?),
    };
    let ctx = Context {
        request,
        tools,
        servers,
        record,
    };
    if let Some(value) = receipt.recover(app, Some(&ctx)).await? {
        return Ok(value);
    }
    let mut tracked = request.clone();
    receipt.track(app, &mut tracked)?;
    let future = child(app, &tracked, tools, servers, record);
    let (outcome, disconnected) = DISCONNECTED
        .scope(std::cell::Cell::new(false), async {
            let out = ACTIVE.scope(receipt.clone(), future).await;
            (out, DISCONNECTED.with(std::cell::Cell::get))
        })
        .await;
    if disconnected || (outcome.is_err() && receipt.has_lookup(app) && receipt.running(app)) {
        // Do not overwrite evidence with a local transport error.
        return Err(Error::Interrupted { partial: None });
    }
    if kernel::cancel(app).is_cancelled() || matches!(outcome, Err(Error::Interrupted { .. })) {
        return Err(Error::Interrupted { partial: None });
    }
    let value = answer(outcome);
    receipt.deliver(app, value.clone())?;
    Ok(value)
}
fn answer(outcome: Result<Value>) -> Value {
    match outcome {
        Ok(v) => json!([true, v]),
        Err(e) => json!([false, e.to_string()]),
    }
}
pub(super) fn discard(path: &Path) -> Result<()> {
    std::fs::remove_file(path)?;
    sync_folder(path)?;
    let Some(dir) = path.parent() else { return Ok(()) };
    let prefix = format!("{}.", path.file_name().unwrap_or_default().to_string_lossy());
    for file in std::fs::read_dir(dir)?.flatten() {
        if file.file_name().to_string_lossy().starts_with(&prefix) {
            let _ = std::fs::remove_file(file.path());
        }
    }
    Ok(())
}

// Only safe reads and services whose owner has explicitly configured a
// deduplication window may issue a second request after a lost response.
#[derive(serde::Serialize, serde::Deserialize)]
struct Retry {
    origin: String,
    issued: i64,
    window: Option<i64>,
    retried: bool,
}
fn window(app: &App, origin: &str) -> Result<Option<i64>> {
    let dir = waja_core::paths::personal(app, None);
    let cfg = waja_core::config::read(&dir.join("config.json"))?;
    Ok(cfg
        .get("code_mode")
        .and_then(|s| s["idempotency_seconds"][origin].as_i64())
        .filter(|n| *n > 0))
}
impl Retry {
    fn allowed(&self, app: &App) -> Result<bool> {
        if self.retried {
            return Ok(false);
        }
        let Some(original) = self.window else { return Ok(true) };
        let Some(current) = window(app, &self.origin)? else {
            return Ok(false);
        };
        Ok((0..original.min(current)).contains(&app.now().saturating_sub(self.issued)))
    }
}
impl Receipt {
    fn retry_allowed(&self, app: &App, path: &Path) -> Result<bool> {
        let path = path.with_added_extension("retry");
        if self.tool != "fetch" || !path.try_exists()? {
            return Ok(false);
        }
        load::<Retry>(&path)?.allowed(app)
    }
    pub(super) fn prepare_fetch(&self, app: &App, args: &mut Settings) -> Result<()> {
        let path = self.path(app)?.with_added_extension("retry");
        if path.is_symlink() {
            return Err(err("Invalid retry record"));
        }
        let method = args
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("GET")
            .to_ascii_uppercase();
        let url = args.get("url").and_then(Value::as_str).unwrap_or_default();
        let origin = reqwest::Url::parse(url)
            .map_err(|_| err("Invalid fetch URL"))?
            .origin()
            .ascii_serialization();
        let read = matches!(method.as_str(), "GET" | "HEAD");
        let retry = if path.try_exists()? {
            let mut previous = load::<Retry>(&path)?;
            if previous.origin != origin || previous.window.is_none() != read || !previous.allowed(app)? {
                return Err(err("Recovery policy changed or expired. Check the external operation."));
            }
            previous.retried = true;
            previous
        } else {
            let window = if read {
                None
            } else {
                let Some(lifetime) = window(app, &origin)? else {
                    return Ok(());
                };
                Some(lifetime)
            };
            Retry {
                origin,
                issued: app.now(),
                window,
                retried: false,
            }
        };
        if !read {
            let headers = args
                .entry("headers")
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .ok_or_else(|| err("Expected headers"))?;
            let mut keys = headers
                .iter()
                .filter(|(name, _)| name.eq_ignore_ascii_case("idempotency-key"));
            if let Some((_, provided)) = keys.next() {
                // Ambiguous or empty client keys cannot prove deduplication.
                if keys.next().is_some() || provided.as_str().is_none_or(|s| s.trim().is_empty()) {
                    return Ok(());
                }
            } else {
                let key = self.operation_id();
                headers.insert("Idempotency-Key".into(), json!(key));
            }
        }
        persist(&path, &retry)
    }
    pub(super) fn reconcile(app: &App, id: &str, short: &str, calls: &[Value], value: Value) -> Result<()> {
        if short.len() != 16 || !short.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(err("Expected a call ID from an interrupted wait"));
        }
        let mut matches = vec![];
        for call in calls {
            let key = waja_util::hash::sha256_hex(&serde_json::to_vec(call)?);
            if key.starts_with(short) {
                matches.push((call, key));
            }
        }
        let [(call, key)] = matches.as_slice() else {
            return Err(err("No unique pending call"));
        };
        let tool = call["tool"].as_str().ok_or_else(|| err("Missing tool"))?;
        if !verify::valid_result(tool, &value) {
            return Err(err(match tool {
                "terminal" => "Use a JSON string for the verified shell output",
                "fetch" => "Use the verified HTTP status and body as a JSON object",
                _ => "Use a JSON object for the verified MCP result",
            }));
        }
        let receipt = Self {
            chat: chat::open_id(app).ok_or_else(|| err("No open chat"))?,
            job: id.into(),
            key: key.clone(),
            tool: tool.into(),
        };
        let path = receipt.path(app)?;
        let lock = path.with_added_extension("lock");
        if lock.is_symlink() {
            return Err(err("Unsafe receipt lock"));
        }
        let _guard = FileLock::try_exclusive(&lock)?.ok_or_else(|| err("External call is still active"))?;
        Self::promote(&path)?;
        if !matches!(load::<Mark>(&path)?, Mark::Started) {
            return Err(err("Only an unconfirmed call can be resolved"));
        }
        receipt.deliver(app, json!([true, value]))
    }
}
