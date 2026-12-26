//! Durable jobs resume at a completed tool boundary. Never repeat an
//! interrupted external operation whose outcome could not be recorded.
use super::*;
use crate::{agents, gate};
use waja_util::lock::FileLock;
#[derive(Default)]
struct Jobs(std::cell::RefCell<std::collections::BTreeMap<String, Rc<Job>>>);
struct Job {
    disk: Option<PathBuf>,
    _lease: Option<waja_util::lock::FileLock>,
    done: tokio::sync::Notify,
    result: std::cell::RefCell<Option<Result<ToolResult>>>,
    stop: waja_util::Cancel,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Saved {
    workspace: String,
    chat: Option<String>,
    policy: String,
    task: String,
    turn: String,
    args: Settings,
    full: bool,
    prior: Option<Record>,
    in_flight: bool,
    result: Option<std::result::Result<String, String>>,
}

pub(super) struct Journal {
    pub(super) path: Option<PathBuf>,
    initial: Saved,
    /// The turn of this process that began it, see [`gate::JobTask`].
    begun: Option<u64>,
    pub full: bool,
    pub prior: Option<Record>,
}
impl Journal {
    async fn execute(&self, app: &App, args: Settings) -> Result<ToolResult> {
        gate::JOB_TASK
            .scope(
                gate::JobTask {
                    task: self.initial.task.clone(),
                    turn: self.begun,
                },
                crate::tools::FILE_TURN.scope(self.initial.turn.clone(), program(app, args, Some(self))),
            )
            .await
    }
    pub fn before(&self, app: &App, record: &Record, checkpoint: bool) -> Result<()> {
        if self.initial.chat != chat::open_id(app)
            || self.initial.workspace != workspace(app)
            || self.initial.policy != agents::policy(app)?
            || gate::planning(app)
        {
            return Err(err("Workspace or policy changed during job"));
        }
        // A synchronous metadata read has no suspension point. Keep the
        // previous continuation until the next async host boundary.
        if let Some(path) = &self.path
            && checkpoint
        {
            let mut data = serde_json::to_value(&self.initial)?;
            data["prior"] = serde_json::to_value(record)?;
            persist(path, &data)?;
        }
        Ok(())
    }
}

pub(super) fn clear(app: &App) {
    app.state::<Jobs>().0.borrow_mut().clear();
}
fn directory(app: &App) -> Result<PathBuf> {
    store::directory(app, "code-jobs")
}
pub(super) fn valid(id: &str) -> bool {
    id.len() == 16 && id.bytes().all(|c| c.is_ascii_hexdigit())
}
fn disk_jobs(app: &App) -> Vec<String> {
    if !snapshots(app).unwrap_or(false) {
        return vec![];
    }
    let Ok(dir) = directory(app).and_then(|p| Ok(std::fs::read_dir(p)?)) else {
        return vec![];
    };
    dir.flatten()
        .filter_map(|f| f.file_name().into_string().ok())
        .filter(|id| valid(id))
        .take(8)
        .collect()
}
pub(crate) fn code_jobs(app: &App) -> Vec<String> {
    if agent::roles::scoped() {
        return vec![];
    }
    let mut ids = disk_jobs(app);
    ids.extend(app.state::<Jobs>().0.borrow().keys().cloned());
    ids.sort();
    ids.dedup();
    ids
}
fn lease(path: &Path) -> Result<FileLock> {
    let lock = path.with_extension("lock");
    if path.is_symlink() || lock.is_symlink() {
        return Err(err("Invalid job path"));
    }
    FileLock::try_exclusive(&lock)?.ok_or_else(|| err("Code Mode job already active"))
}
async fn collect(app: &App, id: &str, job: Rc<Job>) -> Result<ToolResult> {
    let cancel = kernel::cancel(app);
    loop {
        let notified = job.done.notified();
        if let Some(result) = job.result.borrow_mut().take() {
            app.state::<Jobs>().0.borrow_mut().remove(id);
            if let Some(path) = &job.disk
                && !matches!(result, Err(Error::Interrupted { .. }))
                && path.try_exists()?
            {
                receipt::discard(path)?;
            }
            return result;
        }
        if !app.state::<Jobs>().0.borrow().contains_key(id) {
            return Err(err("Job already collected"));
        }
        tokio::select! {
            _=cancel.cancelled()=>return Err(Error::Interrupted{partial:None}),
            _=notified=>{}
        }
    }
}

pub(in crate::tools) async fn wait(app: &App, args: Settings) -> Result<ToolResult> {
    let id = super::super::required(&args, "id")?;
    if !valid(id) {
        return Err(err("Unknown Code Mode job"));
    }
    if agent::roles::scoped() || gate::planning(app) {
        return Err(err("Return to Build in the original session to collect this job"));
    }
    let cancel = args.get("cancel") == Some(&Value::Bool(true));
    let entry = app.state::<Jobs>().0.borrow().get(id).cloned();
    if let Some(entry) = entry {
        if cancel {
            entry.stop.cancel()
        }
        let result = collect(app, id, entry).await;
        // A detached owner may have exited while the client is still here.
        // Consult the same evidence as a restarted client before reporting.
        if !matches!(result, Err(Error::Interrupted { .. }))
            || cancel
            || kernel::cancel(app).is_cancelled()
            || !disk_jobs(app).iter().any(|item| item == id)
        {
            return result;
        }
    }
    if !disk_jobs(app).iter().any(|item| item == id) {
        return Err(err("Unknown Code Mode job"));
    }
    let path = directory(app)?.join(id);
    let _lease = lease(&path)?;
    let saved: Saved = load(&path)?;
    let elsewhere = || err("Resume from the original workspace and permission policy");
    if saved.chat != chat::open_id(app) || saved.workspace != workspace(app) || gate::planning(app) {
        return Err(elsewhere());
    }
    // cancelling runs nothing, so it needs not the rights that the script had
    if cancel {
        receipt::discard(&path)?;
        return Ok(ToolResult::text("Cancelled"));
    }
    if saved.policy != agents::policy(app)? {
        return Err(elsewhere());
    }
    if let Some(done) = saved.result {
        receipt::discard(&path)?;
        return done.map(ToolResult::text).map_err(err);
    }
    if saved.in_flight || saved.prior.as_ref().is_some_and(|r| r.suspended.is_none()) {
        return Err(err(
            "An interrupted tool may have changed state. Check its outcome and cancel this job.",
        ));
    }
    if saved.full && !full(app)? {
        return Err(err("Full Code Mode is disabled"));
    }
    let args = saved.args.clone();
    let journal = Journal {
        path: Some(path.clone()),
        full: saved.full,
        prior: saved.prior.clone(),
        initial: saved,
        begun: None,
    };
    let done = journal.execute(app, args).await;
    if done.is_ok() {
        receipt::discard(&path)?;
    }
    done
}
fn full(app: &App) -> Result<bool> {
    Ok(waja_core::config::load(app)?
        .get("code_mode")
        .is_some_and(|c| c["full"] == true && c["background_read_only"] != true))
}
pub(in crate::tools) async fn run(app: &App, mut args: Settings) -> Result<ToolResult> {
    let background = args.remove("background") == Some(Value::Bool(true));
    let wait = args.remove("timeout").and_then(|t| t.as_u64());
    if !background && wait.is_none() {
        return program(app, args, None).await;
    }
    if agent::roles::scoped() || app.state::<Jobs>().0.borrow().len() >= 8 || disk_jobs(app).len() >= 8 {
        return Err(err(
            "Use foreground code for scoped roles or collect outstanding jobs first",
        ));
    }
    let worker = agent::jobs::Worker::start(app, "code_mode");
    let id = worker.id().to_owned();
    let disk = if snapshots(app)? {
        Some(directory(app)?.join(&id))
    } else {
        None
    };
    let lock = disk.as_deref().map(lease).transpose()?;
    let full = full(app)?;
    let initial = Saved {
        workspace: workspace(app),
        chat: chat::open_id(app),
        policy: agents::policy(app)?,
        task: gate::task(app),
        turn: crate::tools::FILE_TURN
            .try_with(Clone::clone)
            .unwrap_or_else(|_| waja_util::id::random_hex(12)),
        args: args.clone(),
        full,
        prior: None,
        in_flight: false,
        result: None,
    };
    if let Some(path) = &disk {
        persist(path, &initial)?
    }
    let journal = Journal {
        path: disk.clone(),
        initial,
        begun: Some(gate::turn(app)),
        full,
        prior: None,
    };
    let job = Rc::new(Job {
        disk,
        _lease: lock,
        result: Default::default(),
        stop: waja_util::Cancel::new(),
        done: tokio::sync::Notify::new(),
    });
    app.state::<Jobs>().0.borrow_mut().insert(id.clone(), job.clone());
    let owned = app.rc();
    let task = job.clone();
    chat::start(
        app,
        Box::pin(async move {
            let result = tokio::select! {
                biased;
                _=task.stop.cancelled()=>Err(err("Cancelled")),
                r=journal.execute(&owned,args)=>r
            };
            if let Some(path) = &task.disk
                && !matches!(result, Err(Error::Interrupted { .. }))
            {
                let mut saved = journal.initial;
                saved.result = Some(result.as_ref().map(|v| v.text.clone()).map_err(ToString::to_string));
                if persist(path, &saved).is_err() {
                    let _ = receipt::discard(path);
                }
            }
            worker.finish(result.is_ok());
            *task.result.borrow_mut() = Some(result);
            task.done.notify_waiters();
        }),
    );
    if !background
        && let Some(ms) = wait
        && let Ok(done) = tokio::time::timeout(Duration::from_millis(ms.min(600000)), collect(app, &id, job)).await
    {
        return done;
    }
    Ok(ToolResult::text(
        json!({"id":id,"status":"running","message":"Use wait with id to collect this result."}).to_string(),
    ))
}

/// A local user can supply a result already verified out of band. This is
/// deliberately a slash command, never a tool or a model-supplied wait flag.
pub(crate) fn resolve(app: &App, args: &str) -> Result<()> {
    let mut parts = args.trim().splitn(3, ' ');
    let id = parts.next().unwrap_or_default();
    let key = parts.next().unwrap_or_default();
    let value = parts.next().unwrap_or_default();
    if !valid(id) || key.is_empty() || value.is_empty() || value.len() > 1024 * 1024 {
        return Err(err("Usage: /jobs resolve <job> <call> <verified JSON result>"));
    }
    if agent::roles::scoped() || gate::planning(app) || !disk_jobs(app).iter().any(|s| s == id) {
        return Err(err("Resolve an interrupted job in its original Build chat"));
    }
    let path = directory(app)?.join(id);
    let _lease = lease(&path)?;
    let saved: Saved = load(&path)?;
    if saved.chat != chat::open_id(app)
        || saved.policy != agents::policy(app)?
        || saved.workspace != workspace(app)
        || saved.result.is_some()
    {
        return Err(err("Use the original workspace and permissions for an unfinished job"));
    }
    let prior = saved.prior.ok_or_else(|| err("No pending calls"))?;
    receipt::Receipt::reconcile(app, id, key, &prior.waiting, serde_json::from_str(value)?)?;
    waja_core::ui::write(
        app,
        &format!("Verified result recorded. Use wait for job {id} to resume."),
    )
}
