//! A session owns one heap. A slice runs until completion or a host await.
//! A suspended snapshot includes *all* active cells and their lexical bindings.
//! Release the interpreter before doing I/O, then resume the current heap,
//! even if other cells have changed it while this caller was waiting.
use super::*;
use std::{cell::RefCell, collections::BTreeSet};
use tokio::sync::Mutex;
use waja_util::FileLock;

#[derive(Default)]
pub(super) struct Repl {
    vm: Mutex<Option<Machine>>,
    active: RefCell<BTreeSet<String>>,
}

struct Machine {
    owner: (Option<String>, String),
    engine: Option<Engine>,
    snapshot: Option<String>,
    revision: Option<String>,
}
// A second CLI may open this chat while a foreground cell awaits a tool.
// Background runs already have durable IDs. Foreground runs stay live only
// while their owner holds a lease, released by the OS even on a hard exit.
struct Foreground {
    path: PathBuf,
    _lock: FileLock,
}
impl Foreground {
    fn hold(app: &App, id: &str) -> Result<Self> {
        let path = store::artifact(app, "repl-active", id)?;
        let lock = FileLock::try_exclusive(&path)?.ok_or_else(|| err("Duplicate foreground cell"))?;
        Ok(Self { path, _lock: lock })
    }
    fn alive(app: &App, id: &str) -> Result<bool> {
        if id.len() != 24 {
            return Ok(false);
        }
        let path = store::artifact(app, "repl-active", id)?;
        if !path.try_exists()? {
            return Ok(false);
        }
        if let Some(_stale) = FileLock::try_exclusive(&path)? {
            let _ = std::fs::remove_file(path);
            return Ok(false);
        }
        Ok(true)
    }
}
impl Drop for Foreground {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

// Serialize the VM slice across processes without blocking Tokio. Release
// before waiting on any asynchronous tool or external worker.
async fn acquire(app: &App, path: &Path) -> Result<FileLock> {
    let cancel = kernel::cancel(app);
    loop {
        if let Some(lock) = FileLock::try_exclusive(path.parent().unwrap())? {
            return Ok(lock);
        }
        tokio::select! {
            _=cancel.cancelled()=>return Err(Error::Interrupted{partial:None}),
            _=tokio::time::sleep(Duration::from_millis(10))=>{}
        }
    }
}

struct Active<'a>(&'a Repl, String);
impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.0.active.borrow_mut().remove(&self.1);
    }
}

fn run_ids(snapshot: &str) -> Result<Vec<String>> {
    #[derive(serde::Deserialize)]
    struct Header {
        session: Session,
    }
    #[derive(serde::Deserialize)]
    struct Session {
        #[serde(rename = "runIds", default)]
        ids: Vec<String>,
    }
    #[derive(serde::Deserialize)]
    struct Snapshot {
        header: Header,
    }
    Ok(serde_json::from_str::<Snapshot>(snapshot)?.header.session.ids)
}

struct Cell<'a> {
    app: &'a App,
    journal: Option<&'a Journal>,
    record: &'a mut Record,
    tools: Vec<Value>,
    servers: Vec<String>,
    remaining: usize,
}
impl Cell<'_> {
    async fn calls(&mut self, calls: Vec<Value>) -> Result<Vec<Value>> {
        self.remaining = self
            .remaining
            .checked_sub(calls.len())
            .ok_or_else(|| err("More than 64 tool calls"))?;
        if let Some(job) = self.journal {
            job.before(self.app, self.record, false)?;
        }
        let answers = futures_util::future::try_join_all(
            calls
                .iter()
                .map(|r| receipt::call(self.app, r, &self.tools, &self.servers, self.record, self.journal)),
        )
        .await?;
        self.record.batches.push((calls, answers.clone()));
        Ok(answers)
    }
    async fn slice(&mut self, engine: &mut Engine, cell: Value) -> Result<(Value, String)> {
        let cancel = kernel::cancel(self.app);
        engine.start(&cell)?;
        loop {
            match tokio::select! {
                _=cancel.cancelled()=>return Err(Error::Interrupted{partial:None}),
                event=engine.events.recv()=>event.ok_or_else(||err("JavaScript worker stopped"))?,
            } {
                Event::Done(out) => return out.map_err(err),
                Event::Metadata(calls, reply) => {
                    let answers = self.calls(calls).await?;
                    reply.send(answers).map_err(|_| err("Interpreter stopped"))?;
                }
            }
        }
    }
}

impl Repl {
    pub(super) fn clear(&self) {
        if let Ok(mut vm) = self.vm.try_lock() {
            *vm = None
        }
        self.active.borrow_mut().clear()
    }
    pub(super) async fn execute(
        &self,
        app: &App,
        record: &mut Record,
        journal: Option<&Journal>,
        persistent: bool,
        validate: impl Fn(&Value) -> Result<()>,
    ) -> Result<Value> {
        let key = workspace(app);
        let owner = (chat::open_id(app), key.clone());
        let path = if persistent && snapshots(app)? {
            Some(store::artifact(app, "repl-vm", &key)?)
        } else {
            None
        };
        let mut reset = record.cell["reset"] == true && record.suspended.is_none();
        let legacy = record.suspended.is_some() && record.cell.get("runId").is_none();
        let run_id = if let Some(id) = record.cell["runId"].as_str() {
            id.to_owned()
        } else if let Some(s) = record.suspended.as_deref() {
            run_ids(s)?
                .into_iter()
                .next()
                .ok_or_else(|| err("Invalid legacy continuation"))?
        } else {
            journal
                .and_then(|j| j.path.as_ref())
                .and_then(|p| p.file_name()?.to_str())
                .map(str::to_owned)
                .unwrap_or_else(|| waja_util::id::random_hex(12))
        };
        if !self.active.borrow_mut().insert(run_id.clone()) {
            return Err(err("Program already active"));
        }
        let _active = Active(self, run_id.clone());
        record.cell["runId"] = json!(run_id);
        let remaining = 64usize.saturating_sub(record.batches.iter().map(|(q, _)| q.len()).sum());
        let mut task = Cell {
            app,
            journal,
            remaining,
            tools: serde_json::from_value(record.cell["catalog"].clone())?,
            servers: serde_json::from_value(record.cell["servers"].clone())?,
            record,
        };
        let mut foreground = None;
        let mut answers = vec![];
        let mut resuming = task.record.suspended.is_some();
        let mut expected = std::mem::take(&mut task.record.waiting);
        loop {
            let mut slot = self.vm.lock().await;
            let lease = match &path {
                Some(p) => Some(acquire(app, p).await?),
                None => None,
            };
            let mut active = jobs::code_jobs(app);
            active.extend(self.active.borrow().iter().cloned());
            let disk = match path.as_deref().map(read_vm).transpose() {
                Ok(s) => s.flatten(),
                Err(_) if reset && active.iter().all(|id| id == &run_id) => None,
                Err(e) => return Err(e),
            };
            let version = disk.as_deref().map(revision);
            if slot
                .as_ref()
                .is_none_or(|vm| vm.owner != owner || vm.revision != version)
            {
                *slot = Some(Machine {
                    owner: owner.clone(),
                    engine: None,
                    snapshot: disk,
                    revision: version.clone(),
                });
            }
            let vm = slot.as_mut().unwrap();
            if let Some(snapshot) = vm.snapshot.as_deref() {
                let ids = match run_ids(snapshot) {
                    Ok(ids) => ids,
                    Err(_) if reset && active.iter().all(|id| id == &run_id) => vec![],
                    Err(e) => return Err(e),
                };
                for id in ids {
                    if !active.contains(&id) && path.is_some() && Foreground::alive(app, &id)? {
                        active.push(id.clone())
                    }
                    if reset && active.contains(&id) {
                        return Err(err("Wait for or cancel active jobs before resetting this REPL"));
                    }
                }
            }
            if reset {
                vm.snapshot = None;
                vm.engine = None;
                if let Some(path) = &path {
                    for file in [
                        path.clone(),
                        store::artifact(app, "repl", &key)?,
                        store::artifact(app, "repl-cells", &key)?,
                    ] {
                        if file.try_exists()? {
                            std::fs::remove_file(file)?
                        }
                    }
                    vm.revision = None;
                }
                reset = false;
            }
            let mut cell = task.record.cell.clone();
            cell["snapshot"] = json!(persistent);
            cell["active"] = json!(active);
            cell["answers"] = json!(answers);
            cell["resuming"] = json!(resuming);
            let mut state = vm.snapshot.as_deref();
            // A crash can occur between journaling the pause and publishing
            // the shared snapshot. Only promote that pause over its own base.
            if resuming
                && answers.is_empty()
                && (path.is_none() || vm.revision == task.record.revision || legacy && state.is_none())
            {
                state = task.record.suspended.as_deref();
            }
            if let Some(s) = state {
                cell["state"] = json!(s);
            } else if path.is_some() {
                let old = store::artifact(app, "repl", &key)?;
                if old.try_exists()? {
                    cell["baseline"] = load(&old)?;
                    waja_core::ui::write(
                        app,
                        "Imported legacy JSON variables. Recreate functions in this interpreter.",
                    )?;
                }
            }
            let mut engine = match vm.engine.take() {
                Some(e) => e,
                None => Engine::new()?,
            };
            let (mut output, snapshot) = task.slice(&mut engine, cell).await?;
            let calls: Vec<Value> = serde_json::from_value(output["requests"].take())?;
            if !expected.is_empty() && expected != calls {
                return Err(err("Suspended calls do not match the journal"));
            }
            expected.clear();
            let done = output["done"] == true;
            if done {
                validate(&output["value"])?
            } else {
                if snapshot.is_empty() {
                    return Err(err("Unable to suspend program"));
                }
                if path.is_some() && journal.is_none() && foreground.is_none() {
                    foreground = Some(Foreground::hold(app, &run_id)?);
                }
                task.record.waiting = calls.clone();
                task.record.suspended = Some(snapshot.clone());
                task.record.revision = vm.revision.clone();
                if let Some(j) = journal {
                    j.before(app, task.record, true)?
                }
            }
            if let Some(path) = &path {
                if let Err(e) = persist(path, &snapshot) {
                    if !done {
                        return Err(e);
                    }
                    drop(lease);
                    drop(slot);
                    waja_core::ui::write(app, "REPL checkpoint unavailable. The previous saved state was kept.")?;
                    return Ok(output);
                }
                vm.revision = Some(revision(&snapshot));
                let _ = std::fs::remove_file(store::artifact(app, "repl", &key)?);
            }
            vm.snapshot = Some(snapshot);
            vm.engine = Some(engine);
            drop(lease);
            drop(slot);
            if done {
                return Ok(output);
            }
            let values = task.calls(calls.clone()).await?;
            answers = calls
                .into_iter()
                .zip(values)
                .map(|(call, value)| json!([call["id"], value]))
                .collect();
            resuming = true;
        }
    }
}
