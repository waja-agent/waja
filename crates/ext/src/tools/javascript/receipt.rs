//! A VM snapshot identifies each pending host call. Store the result of each
//! sibling independently before waking the guest, including calls completed
//! by the MCP host after the client exited.
use super::*;
use waja_util::FileLock;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(in crate::tools) struct Receipt {
    chat: String,
    pub(in crate::tools) tool: String,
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
tokio::task_local! {static ACTIVE:Receipt;}
pub(in crate::tools) fn current() -> Option<Receipt> {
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
    pub(in crate::tools) fn claim(&self, app: &App) -> Result<FileLock> {
        self.claim_for(app, None)
    }
    pub(super) fn running(&self, app: &App) -> bool {
        self.path(app)
            .and_then(|path| load::<Mark>(&path))
            .is_ok_and(|m| matches!(m, Mark::Started))
    }
    pub(super) fn prepare(&self, app: &App, request: &str) -> Result<()> {
        persist(&self.path(app)?, &Mark::Prepared(revision(request)))
    }
    pub(super) fn claim_for(&self, app: &App, request: Option<&str>) -> Result<FileLock> {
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
    pub(in crate::tools) fn deliver(&self, app: &App, value: Value) -> Result<()> {
        persist(&self.path(app)?, &Mark::Answer(value))
    }
    pub(super) async fn recover(&self, app: &App) -> Result<Option<Value>> {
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
        match load(&path)? {
            Mark::Prepared(_) => {
                // No worker consumed this ticket. Revoke it under the same
                // lock used to claim it; a fresh dispatch still needs approval.
                std::fs::remove_file(path)?;
                Ok(None)
            }
            Mark::Answer(v) => Ok(Some(v)),
            Mark::File(id) => Ok(Some(json!([true, crate::tools::snapshot::confirmed(app, &id)?]))),
            Mark::Started => Err(err(
                "Interrupted call has no confirmed result. Inspect its outcome before cancelling the job.",
            )),
        }
    }
}

/// Called inside INVOKE after approval, immediately before running the tool.
/// Waiting for permission is safe to resume. Metadata reads do not mutate.
pub(in crate::tools) fn starting(app: &App, tool: &str) -> Result<()> {
    if !matches!(
        tool,
        "read" | "glob" | "grep" | "read_output" | "write" | "patch" | "edit"
    ) && let Some(r) = current()
    {
        persist(&r.path(app)?, &Mark::Started)?;
    }
    Ok(())
}
pub(in crate::tools) fn file(app: &App, id: &str) -> Result<()> {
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
    let future = child(app, request, tools, servers, record);
    let Some(path) = job.and_then(|j| j.path.as_ref()).filter(|_| request["id"].is_string()) else {
        return Ok(answer(future.await));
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
    if let Some(value) = receipt.recover(app).await? {
        return Ok(value);
    }
    let outcome = ACTIVE.scope(receipt.clone(), future).await;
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
    let Some(dir) = path.parent() else { return Ok(()) };
    let prefix = format!("{}.", path.file_name().unwrap_or_default().to_string_lossy());
    for file in std::fs::read_dir(dir)?.flatten() {
        if file.file_name().to_string_lossy().starts_with(&prefix) {
            let _ = std::fs::remove_file(file.path());
        }
    }
    Ok(())
}
