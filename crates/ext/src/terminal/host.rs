//! The PTY belongs to a detached owner, one per saved chat, directory and
//! session number. Only the CLI makes permission decisions. Every call is
//! pinned to the session generation and foreground directory it approved.
use super::*;
mod supervisor;
use crate::tools::{ipc, receipt::Receipt};
use serde::{Deserialize, Serialize};
use std::{fs, io::ErrorKind, path::Path};
pub use supervisor::serve;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    time::{sleep, timeout},
};
use waja_util::{FileLock, hash::sha256_hex, id::random_hex};

fn error(s: &str) -> Error {
    Error::Runtime(s.into())
}
pub(crate) fn enabled(app: &App) -> Result<bool> {
    Ok(tools::job_worker::enabled(app) && !agent::roles::scoped() && tools::snapshots(app)?)
}
fn policy(app: &App) -> String {
    sha256_hex(gate::standing(app).as_bytes())
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
pub(crate) struct Status {
    pub number: i64,
    pub running: bool,
    pub background: bool,
    pub waiting: bool,
    pub job: String,
    pub since: i64,
    pub folder: Option<PathBuf>,
    generation: String,
    #[serde(default)]
    watch: String,
    policy: String,
    #[serde(default)]
    image: Option<checkpoint::Image>,
    #[serde(default)]
    pending_command: Option<String>,
    #[serde(default)]
    interrupted: Option<String>,
}

impl Status {
    /// Nothing runs here, and no result or interrupted command is left to tell of.
    fn idle(&self) -> bool {
        !(self.running || self.background || self.waiting)
            && self.pending_command.is_none()
            && self.interrupted.is_none()
    }
    pub(super) fn checkpoint_label(&self) -> &'static str {
        if self.image.is_none() {
            "reset required"
        } else if self.pending_command.is_some() || self.interrupted.is_some() {
            "saved prompt, interrupted command"
        } else {
            "saved prompt"
        }
    }
}

struct Address {
    dir: PathBuf,
    key: String,
    status: PathBuf,
}
fn directory(app: &App, chat: &str) -> Result<PathBuf> {
    let base = chat::folder(app, chat)?;
    if !base.is_dir() || base.is_symlink() || app.home().join("chats").is_symlink() {
        return Err(error("Invalid terminal chat"));
    }
    let cwd = app.cwd().canonicalize()?;
    let dir = base.join(format!(
        "terminals-{}",
        &sha256_hex(cwd.as_os_str().as_encoded_bytes())[..24]
    ));
    if dir.is_symlink() {
        return Err(error("Invalid terminal directory"));
    }
    Ok(dir)
}
impl Address {
    fn new(app: &App, chat: &str, n: i64) -> Result<Self> {
        let status = directory(app, chat)?.join(n.to_string());
        if status.is_symlink() {
            return Err(error("Invalid terminal record"));
        }
        let key = sha256_hex(status.as_os_str().as_encoded_bytes())[..32].to_string();
        Ok(Self {
            dir: socket_dir(&key)?,
            key,
            status,
        })
    }
    fn read(&self) -> Result<Option<Status>> {
        ipc::found(self.record())
    }
    fn record(&self) -> Result<Status> {
        let meta = fs::symlink_metadata(&self.status)?;
        if !meta.is_file() || meta.len() > 1024 * 1024 {
            return Err(error("Invalid terminal record"));
        }
        Ok(serde_json::from_slice(&fs::read(&self.status)?)?)
    }
    fn live(&self) -> Result<bool> {
        let held = ipc::check(&self.dir).and_then(|()| FileLock::held(&self.dir));
        Ok(ipc::found(held)?.unwrap_or(false))
    }
    /// The lease of the folder, `None` while an owner holds it.
    fn lease(&self) -> Result<Option<FileLock>> {
        ipc::check(&self.dir)?;
        FileLock::try_existing(&self.dir)
    }
    /// Deletes what a stopped owner left of this generation, or asks a live
    /// owner to end. Whether the terminal is gone.
    fn end(&self, generation: &str) -> Result<bool> {
        // A stopped owner may leave only its saved prompt. Hold the same
        // lease as a restarting owner while deleting that checkpoint.
        if !self.dir.try_exists()? {
            tools::store::private(&self.dir)?;
        }
        let Some(_guard) = self.lease()? else {
            // A command may currently own the socket for minutes. Request shutdown
            // via the generation instead of queuing a second call behind that command.
            // Not with write_atomic: it would make the folder again, open to others.
            let asked = fs::write(self.dir.join("stop"), generation);
            // What macOS says of a new file in a folder that is just being removed.
            if !matches!(&asked, Err(e) if e.kind() == ErrorKind::InvalidInput) {
                asked?;
            }
            return Ok(false);
        };
        if self.read()?.is_some_and(|current| current.generation == generation) {
            fs::remove_file(&self.status)?;
            fs::File::open(self.status.parent().unwrap())?.sync_all()?;
        }
        let _ = fs::remove_file(self.dir.join("host"));
        let _ = fs::remove_file(self.dir.join("stop"));
        let _ = fs::remove_dir(&self.dir);
        Ok(true)
    }
    async fn connect(&self, app: &App, start: Option<(&str, i64)>) -> Result<UnixStream> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut launched = false;
        loop {
            if self.dir.try_exists()? {
                ipc::check(&self.dir)?;
                if let Ok(s) = UnixStream::connect(self.dir.join("host")).await {
                    ipc::peer(&s)?;
                    return Ok(s);
                }
            }
            let Some((chat, n)) = start else {
                return Err(error(
                    "Terminal owner stopped. Check the last result with a session-only wait.",
                ));
            };
            if !launched {
                supervisor::launch(app, &self.key, chat, n).await?;
                launched = true;
            }
            if Instant::now() > deadline {
                return Err(error("Terminal owner unavailable"));
            }
            sleep(Duration::from_millis(20)).await;
        }
    }
}
fn socket_dir(key: &str) -> Result<PathBuf> {
    if key.len() != 32 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(error("Invalid terminal scope"));
    }
    Ok(Path::new("/tmp").join(format!("waja-pty-{key}")))
}
pub(crate) fn sessions(app: &App) -> Vec<Status> {
    records(app, true)
}
pub(super) fn checkpoints(app: &App) -> Vec<Status> {
    records(app, false)
}
fn records(app: &App, live: bool) -> Vec<Status> {
    if !tools::job_worker::enabled(app) || !chat::saved(app) || agent::roles::scoped() {
        return vec![];
    }
    let Some(id) = chat::open_id(app) else { return vec![] };
    let Ok(files) = directory(app, &id).and_then(|d| Ok(fs::read_dir(d)?)) else {
        return vec![];
    };
    let tag = policy(app);
    files
        .flatten()
        .filter_map(|file| {
            let n = file.file_name().to_str()?.parse::<i64>().ok()?;
            let addr = Address::new(app, &id, n).ok()?;
            let s = addr.read().ok()??;
            (s.number == n && s.policy == tag && addr.live().ok()? == live).then_some(s)
        })
        .collect()
}
pub(super) fn folder(app: &App, n: i64) -> Option<PathBuf> {
    let addr = Address::new(app, &chat::open_id(app)?, n).ok()?;
    match addr.read().ok()? {
        Some(s) if !addr.live().ok()? => s.image.map(|i| i.cwd),
        Some(s) => s.folder,
        None => Some(app.cwd()),
    }
}

#[derive(Serialize, Deserialize)]
struct Request {
    chat: String,
    policy: String,
    generation: Option<String>,
    folder: Option<PathBuf>,
    args: Settings,
    env: Vec<(String, String)>,
    receipt: Option<Receipt>,
    nonce: String,
    action: Action,
    /// The reset replaces the idle shell of another permission mode, in its folder.
    #[serde(default)]
    renew: bool,
}
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
enum Action {
    Call,
    Ended,
}
#[derive(Clone, Serialize, Deserialize)]
struct Reply {
    text: String,
    ok: Option<bool>,
    partial: bool,
    prevented: Option<tools::Prevention>,
}
impl From<ToolResult> for Reply {
    fn from(r: ToolResult) -> Self {
        Self {
            text: r.text,
            ok: r.ok,
            partial: r.partial,
            prevented: r.prevented,
        }
    }
}
impl From<Reply> for ToolResult {
    fn from(r: Reply) -> Self {
        Self {
            text: r.text,
            ok: r.ok,
            partial: r.partial,
            prevented: r.prevented,
            ..Self::default()
        }
    }
}
pub(crate) async fn invoke(app: &App, args: Settings) -> Result<ToolResult> {
    send(app, args, Action::Call)
        .await?
        .ok_or_else(|| error("Terminal did not return a result"))
}
pub(crate) async fn ended(app: &App) -> Result<Vec<(i64, String)>> {
    let mut out = vec![];
    for s in sessions(app).into_iter().filter(|s| s.background && !s.running) {
        if let Some(r) = send(app, settings(s.number), Action::Ended).await? {
            out.push((s.number, r.text))
        }
    }
    Ok(out)
}
fn settings(n: i64) -> Settings {
    Settings::from_iter([("session".into(), json!(n))])
}
pub(super) async fn kill(app: &App, n: i64) -> Result<()> {
    let addr = Address::new(app, &chat::open_id(app).ok_or_else(|| error("Closed chat"))?, n)?;
    let Some(s) = addr.read()? else { return Ok(()) };
    if s.policy != policy(app) {
        return Err(error("Terminal permission policy changed"));
    }
    timeout(Duration::from_secs(8), async {
        loop {
            match addr.end(&s.generation) {
                Ok(true) => return Ok(()),
                Ok(false) => {}
                // The owner ended by itself between two steps and took its
                // folder along. Look again at what it left.
                Err(e) if ipc::vanished(&e) => {}
                Err(e) => return Err(e),
            }
            sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .map_err(|_| error("Terminal shutdown timed out"))?
}
async fn send(app: &App, mut args: Settings, action: Action) -> Result<Option<ToolResult>> {
    let chat = chat::open_id(app).ok_or_else(|| error("No open chat"))?;
    let n = number(&args)?;
    let addr = Address::new(app, &chat, n)?;
    let prior = addr.read()?;
    let policy = policy(app);
    // Aliases and functions that another mode let through would change what a
    // command judged by this one does. An idle shell is replaced in its folder,
    // and a program that still runs there is left alone.
    let renew = !flag(&args, "reset") && prior.as_ref().is_some_and(|s| s.policy != policy);
    if renew {
        let command =
            action == Action::Call && !string(&args, "command").is_empty() && string(&args, "input").is_empty();
        if !command || !prior.as_ref().is_some_and(Status::idle) {
            return Err(error(&format!(
                "Session {n} belongs to another permission mode. Use another session number, or reset it to end what it runs."
            )));
        }
        args.insert("reset".into(), json!(true));
    }
    let reset = flag(&args, "reset");
    let restore = prior.is_some() && !reset && !addr.live()?;
    let folder = if renew {
        self::folder(app, n).map(|p| p.canonicalize()).transpose()?
    } else if reset || prior.is_none() {
        Some(app.cwd().canonicalize()?)
    } else if restore {
        let image = prior
            .as_ref()
            .and_then(|s| s.image.as_ref())
            .ok_or_else(|| error("No portable shell checkpoint. Use reset."))?;
        image.check()?;
        Some(image.cwd.clone())
    } else {
        prior.as_ref().and_then(|s| s.folder.clone())
    };
    if action == Action::Call
        && let Some(reason) = gate::moved(folder.clone())
    {
        return Ok(Some(ToolResult::blocked(reason)));
    }
    if action == Action::Call && !string(&args, "input").is_empty() && (prior.is_none() || reset || restore) {
        return Err(error("There is no interactive command to answer"));
    }
    let mut stream = addr
        .connect(
            app,
            ((prior.is_none() || reset || restore) && action == Action::Call).then_some((chat.as_str(), n)),
        )
        .await?;
    let receipt = tools::receipt::current().filter(|r| r.tool == "terminal" && action == Action::Call);
    let request = Request {
        chat,
        policy,
        generation: prior.map(|s| s.generation),
        folder,
        args,
        env: if reset || restore || !addr.status.exists() {
            app.envs()
        } else {
            vec![]
        },
        receipt: receipt.clone(),
        nonce: random_hex(16),
        action,
        renew,
    };
    let cancel = kernel::cancel(app);
    if cancel.is_cancelled() && action == Action::Call {
        return Err(Error::Interrupted { partial: None });
    }
    if let Some(r) = &receipt {
        r.prepare(app, &serde_json::to_string(&request)?)?;
    }
    ipc::send_frame(&mut stream, &request).await?;
    let response: std::result::Result<Option<Reply>, String> = tokio::select! {
        result=ipc::receive(&mut stream)=> result.map_err(|_|{tools::receipt::disconnected();error("Terminal owner disconnected. Check the previous result before retrying.")})?,
        _=cancel.cancelled(), if action==Action::Call=>{
            let _=stream.write_u8(1).await;
            return Err(Error::Interrupted{partial:None})
        }
    };
    let _ = stream.write_u8(0).await;
    Ok(response.map_err(Error::Runtime)?.map(Into::into))
}

fn replace_env(app: &App, env: Vec<(String, String)>) {
    for (key, _) in app.envs() {
        app.set_env(&key, None)
    }
    for (key, value) in env {
        app.set_env(&key, Some(&value))
    }
}
struct Owner {
    addr: Address,
    state: Status,
    unclaimed: Option<Reply>,
    retired: bool,
    restored: bool,
}
impl Owner {
    fn shell_died(&self, app: &App) -> bool {
        app.state::<State>()
            .sessions
            .borrow()
            .get(&self.state.number)
            .is_some_and(|s| s.shell.exited().is_some_and(|code| code < 0))
    }
    async fn restore_prompt(&mut self, app: &App) -> Result<()> {
        let image = self
            .state
            .image
            .clone()
            .ok_or_else(|| error("Missing shell checkpoint"))?;
        image.check()?;
        let n = self.state.number;
        if let Some(s) = app.state::<State>().sessions.borrow_mut().remove(&n) {
            s.shell.close()
        }
        app.state::<checkpoint::Launch>().restore.replace(Some(image));
        if let Some(digest) = self.state.pending_command.take() {
            self.state.interrupted = Some(digest)
        }
        // Starting Bash is the only action here. A dead foreground read
        // cannot be answered with input intended for the old process.
        let prompt = terminal(app, settings(n), true).await?;
        if prompt.ok != Some(true) {
            return Err(error("Unable to restore the Bash prompt"));
        }
        self.restored = true;
        self.state.generation = random_hex(16);
        self.state.running = false;
        self.state.background = false;
        self.state.waiting = false;
        self.publish(app, true)?;
        self.save(self.state.clone())
    }
    fn stopped(&self) -> bool {
        let path = self.addr.dir.join("stop");
        path.is_file() && !path.is_symlink() && fs::read_to_string(path).is_ok_and(|s| s == self.state.generation)
    }
    fn save(&mut self, next: Status) -> Result<()> {
        // Never in a new folder: that of a deleted chat would come back, and this
        // owner would run on for it.
        waja_util::fs::replace(&self.addr.status, &serde_json::to_vec(&next)?)?;
        fs::File::open(self.addr.status.parent().unwrap())?.sync_all()?;
        self.state = next;
        Ok(())
    }
    fn publish(&mut self, app: &App, drain: bool) -> Result<()> {
        let mut next = self.state.clone();
        if let Some(session) = app.state::<State>().sessions.borrow().get(&next.number) {
            let sh = &session.shell;
            if drain {
                sh.absorb();
            }
            next.running = sh.busy() && sh.exited().is_none();
            next.background = session.background.get();
            next.waiting = session.waiting.get() || self.unclaimed.is_some();
            next.job = session.job_id.borrow().clone();
            // as `execute` looks at it, which holds the two against each other
            next.folder = super::place(app, session).map(|p| p.canonicalize().unwrap_or(p));
            if drain
                && !sh.busy()
                && sh.exited().is_none()
                && let Some(capture) = &session.capture
                && let Some(folder) = &next.folder
            {
                match capture.read(folder) {
                    Ok(Some(image)) => next.image = Some(image),
                    Ok(None) => {}
                    Err(_) => next.image = None,
                }
            }
            if next.job != self.state.job {
                next.since = app.now() - session.since.get().elapsed().as_secs() as i64;
            }
        }
        if self.state != next || !self.addr.status.exists() {
            self.save(next)?;
        }
        Ok(())
    }
    fn close(&mut self, app: &App) {
        self.retired = true;
        if let Some(session) = app.state::<State>().sessions.borrow_mut().remove(&self.state.number) {
            session.shell.close()
        }
    }
    async fn execute(
        &mut self,
        app: &App,
        req: Request,
        stream: &mut UnixStream,
        fresh: bool,
    ) -> Result<Option<Reply>> {
        let reset = flag(&req.args, "reset");
        if !fresh && req.generation.as_ref() != Some(&self.state.generation) {
            return Err(error("Terminal changed. Inspect the current session first"));
        }
        if self.state.policy != req.policy && !reset {
            return Err(error("Terminal permission policy changed"));
        }
        if req.action == Action::Ended && (!self.state.background || self.state.running) {
            return Ok(None);
        }
        let receipt = req.receipt.as_ref();
        let _guard = match receipt {
            Some(r) if r.chat == req.chat && r.tool == "terminal" => {
                Some(r.claim_for(app, Some(&serde_json::to_string(&req)?))?)
            }
            Some(_) => return Err(error("Invalid terminal ticket")),
            None => None,
        };
        if let Some(reply) = &self.unclaimed
            && !reset
        {
            if !string(&req.args, "command").is_empty() || !string(&req.args, "input").is_empty() {
                return Err(error("Collect the outstanding result with a session-only wait first"));
            }
            let reply = reply.clone();
            if let Some(r) = receipt {
                save_reply(app, r, &reply)?;
                self.unclaimed = None;
            }
            return Ok(Some(reply));
        }
        let n = self.state.number;
        let session = app.state::<State>().sessions.borrow().get(&n).cloned();
        // A wait runs nothing, and what it waits for may go to another folder or end at any moment.
        let given = |name: &str| !string(&req.args, name).is_empty();
        if !reset && (given("command") || given("input")) {
            let now = if fresh || session.is_none() {
                self.state.folder.clone()
            } else {
                super::folder_local(app, &req.args).map(|p| p.canonicalize().unwrap_or(p))
            };
            if now != req.folder {
                return Err(error("Terminal directory changed after approval"));
            }
        }
        if !string(&req.args, "input").is_empty() {
            if let Some(s) = &session {
                s.shell.absorb();
            }
            if reset
                || !session
                    .as_ref()
                    .is_some_and(|s| s.shell.busy() && s.shell.exited().is_none())
            {
                return Err(error("The program is no longer awaiting input"));
            }
        }
        if reset || (session.is_none() && !req.env.is_empty()) {
            if reset && !fresh && app.envs() != req.env {
                // A monitor with a superseded environment cannot restart
                // this generation. A future client supplies the new one.
                self.state.watch.clear();
            }
            replace_env(app, req.env);
        }
        if reset {
            self.unclaimed = None;
            self.state.generation = random_hex(16);
            self.state.policy = req.policy;
            let folder = req.folder.filter(|_| req.renew).unwrap_or_else(|| app.cwd());
            let image = checkpoint::Image::empty(folder)?;
            app.state::<checkpoint::Launch>()
                .restore
                .replace(req.renew.then(|| image.clone()));
            self.state.image = Some(image);
        }
        let run = Timers {
            first: 600.0,
            between: 600.0,
            total: 600.0,
            ..RUN
        };
        // A prompt can be polled during recovery before the caller knows
        // that input is due. Do not occupy the owner for a full wait cycle.
        let wait = if session.as_ref().is_some_and(|s| s.dialog.get()) {
            Timers {
                first: RUN.dialog,
                ..WAIT
            }
        } else {
            WAIT
        };
        set_times(app, if receipt.is_some() { run } else { RUN }, wait);
        let command = string(&req.args, "command");
        let recovered_wait = self.restored && !reset && command.is_empty();
        if reset {
            self.state.interrupted = None;
            self.state.pending_command = None;
        }
        if !command.is_empty() && (reset || session.as_ref().is_none_or(|s| !s.shell.busy())) {
            let digest = sha256_hex(command.as_bytes());
            if self.state.interrupted.as_ref() == Some(&digest) {
                return Err(error(
                    "This command was interrupted. Verify its effects and reset before repeating it.",
                ));
            }
            let mut next = self.state.clone();
            next.pending_command = Some(digest);
            self.save(next)?;
        }
        self.restored = false;
        let work = async {
            let work = terminal(app, req.args, true);
            if let Some(r) = receipt {
                JOB_INFO.scope(r.shell_evidence(app)?, work).await
            } else {
                work.await
            }
        };
        tokio::pin!(work);
        let mut connected = true;
        let mut ticks = tokio::time::interval(Duration::from_millis(100));
        let result = loop {
            tokio::select! {
                biased;
                out=&mut work=>break out,
                code=stream.read_u8(),if connected=>{
                    connected=false;
                    if matches!(code,Ok(1)){
                        if let Some(s)=app.state::<State>().sessions.borrow().get(&n).cloned(){
                            s.shell.close();
                        }
                        break Err(error("Terminal interrupted"))
                    }
                }
                _=ticks.tick()=>{
                    // follow() alone drains output during a call.
                    if self.stopped(){
                        self.close(app);
                        break Err(error("Terminal ended by user"));
                    }
                    if !self.addr.status.is_file() || receipt.is_some_and(|r|!r.running(app)){
                        self.close(app);
                        return Err(error("Terminal job cancelled"))
                    }
                    self.publish(app,false)?;
                }
            }
        };
        let mut reply = Reply::from(result.unwrap_or_else(|e| ToolResult {
            text: e.to_string(),
            ok: Some(false),
            ..Default::default()
        }));
        if recovered_wait && reply.ok != Some(false) {
            reply.text = "[Restored a new shell from the last saved prompt. The previous process ended. No commands were replayed.]".into();
        }
        if req.renew {
            reply.text = format!(
                "[The permission mode changed, so this ran in a new shell in the same folder. Variables set before are gone.]\n{}",
                reply.text
            );
        }
        if !self.retired && self.addr.status.is_file() {
            self.publish(app, true)?;
        }
        if let Some(r) = receipt {
            if r.running(app) {
                save_reply(app, r, &reply)?;
            }
        } else {
            self.unclaimed = Some(reply.clone())
        }
        if reply.ok.is_some()
            && !self.state.running
            && !self.shell_died(app)
            && self.state.pending_command.is_some()
            && !self.retired
            && self.addr.status.is_file()
        {
            let mut next = self.state.clone();
            next.pending_command = None;
            self.save(next)?;
        }
        Ok(Some(reply))
    }
}
fn save_reply(app: &App, r: &Receipt, reply: &Reply) -> Result<()> {
    r.deliver(app, json!([reply.ok != Some(false), reply.text]))
        .or_else(|_| {
            r.deliver(
                app,
                json!([
                    false,
                    "Terminal output could not be stored. Verify its effects before retrying."
                ]),
            )
        })
}

async fn handle(app: &App, key: &str, stream: &mut UnixStream, owner: &mut Option<Owner>) -> Result<bool> {
    ipc::peer(stream)?;
    let req: Request = timeout(Duration::from_secs(5), ipc::receive(stream))
        .await
        .map_err(|_| error("Terminal request timed out"))??;
    let n = number(&req.args)?;
    let addr = Address::new(app, &req.chat, n)?;
    if addr.key != key {
        return Err(error("Terminal scope changed"));
    }
    let reset = flag(&req.args, "reset");
    let status = addr.status.clone();
    let fresh = owner.is_none();
    if fresh {
        if req.action != Action::Call || !string(&req.args, "input").is_empty() {
            return Err(error("There is no interactive command to answer"));
        }
        let prior = addr.read()?;
        if req.generation.as_deref() != prior.as_ref().map(|s| s.generation.as_str()) {
            return Err(error("Terminal changed before restoration"));
        }
        let mut interrupted = None;
        let image = if let Some(saved) = prior.filter(|_| !reset) {
            interrupted = saved.pending_command.or(saved.interrupted);
            if saved.policy != req.policy || saved.number != n {
                return Err(error("Terminal permission policy changed"));
            }
            let image = saved
                .image
                .ok_or_else(|| error("No portable shell checkpoint. Use reset."))?;
            image.check()?;
            if req.folder.as_ref() != Some(&image.cwd) {
                return Err(error("Terminal checkpoint directory changed"));
            }
            app.state::<checkpoint::Launch>().restore.replace(Some(image.clone()));
            image
        } else {
            checkpoint::Image::empty(app.cwd())?
        };
        let folder = addr.status.parent().unwrap();
        tools::store::private(folder)?;
        ipc::check(folder)?;
        let state = Status {
            number: n,
            running: false,
            background: false,
            waiting: false,
            job: String::new(),
            since: app.now(),
            folder: Some(image.cwd.clone()),
            image: Some(image),
            pending_command: None,
            interrupted,
            generation: random_hex(16),
            watch: app.state::<supervisor::Watch>().0.borrow().clone(),
            policy: req.policy.clone(),
        };
        *owner = Some(Owner {
            addr,
            state,
            unclaimed: None,
            retired: false,
            restored: !reset && req.generation.is_some(),
        });
    }
    let current = owner.as_mut().unwrap();
    if current.state.number != n || current.addr.status != status {
        return Err(error("Terminal identity changed"));
    }
    // Even a rejected first call (for example a duplicate after a crash)
    // must leave the next client looking at this owner's generation.
    if fresh {
        current.save(current.state.clone())?;
    } else if !reset && current.shell_died(app) {
        current.restore_prompt(app).await?;
        return Err(error(
            "Bash stopped. The last prompt has been restored. Check the current session before continuing.",
        ));
    } else {
        current.publish(app, true)?;
    }
    let result = current
        .execute(app, req, stream, fresh)
        .await
        .map_err(|e| e.to_string());
    // Cancellation or chat deletion must not recreate a stale running
    // session on disk or leave an owner without a shell.
    let stop = current.retired || current.stopped() || !current.addr.status.is_file();
    if !stop {
        current.publish(app, true)?;
    }
    let acknowledge = matches!(result, Ok(Some(_)));
    if ipc::send_frame(stream, &result).await.is_ok()
        && acknowledge
        && !stop
        && matches!(timeout(Duration::from_secs(2), stream.read_u8()).await, Ok(Ok(0)))
    {
        current.unclaimed = None;
        current.publish(app, true)?;
    }
    Ok(stop)
}

/// Private CLI entry point. Shell environment and input arrive over the socket.
pub async fn session(app: &App, key: &str) -> Result<()> {
    let boot: supervisor::Boot = supervisor::read(app).await?;
    app.state::<supervisor::Watch>().0.replace(boot.id.clone());
    app.state::<checkpoint::Launch>().active.set(true);
    let dir = socket_dir(key)?;
    let Some(_lease) = ipc::take(&dir).await? else {
        return Ok(());
    };
    let socket = dir.join("host");
    if socket.try_exists()? {
        fs::remove_file(&socket)?
    }
    let mut owner = if let Some(scope) = boot.resume {
        let Some(owner) = supervisor::resume(app, key, scope, &boot.id).await? else {
            return Ok(());
        };
        Some(owner)
    } else {
        None
    };
    let listener = UnixListener::bind(&socket)?;
    let mut idle = Instant::now();
    let mut ticks = tokio::time::interval(Duration::from_millis(200));
    let mut killed = false;
    loop {
        tokio::select! {
            _=ticks.tick()=>{
                if let Some(s)=&mut owner{
                    if s.stopped(){killed=true;break}
                    if !s.addr.status.is_file()||idle.elapsed()>Duration::from_secs(1800){break}
                    let kept=if s.shell_died(app){
                        s.restore_prompt(app).await
                    } else {
                        s.publish(app,true)
                    };
                    // The chat may be deleted in the middle of it. The terminal ends with it.
                    if kept.is_err()&&!s.addr.status.is_file(){break}
                    kept?;
                }else if idle.elapsed()>Duration::from_secs(5){break}
            }
            accepted=listener.accept()=>{
                let (mut stream,_)=accepted?;
                match handle(app,key,&mut stream,&mut owner).await{
                    Ok(true)=>{killed=true;break}
                    Ok(false)=>{}
                    Err(e)=>{let _=ipc::send_frame(&mut stream,&std::result::Result::<Option<Reply>,_>::Err(e.to_string())).await;}
                }
                idle=Instant::now();
            }
        }
    }
    if let Some(mut s) = owner {
        s.close(app);
        if killed {
            let _ = fs::remove_file(s.addr.status);
        }
    }
    drop(listener);
    let _ = fs::remove_file(socket);
    let _ = fs::remove_file(dir.join("stop"));
    let _ = fs::remove_dir(dir);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::thread;
    use waja_core::{
        boot,
        testing::{World, run},
    };

    const NUMBER: i64 = 12;
    const GENERATION: &str = "first";

    /// A saved chat with the record of a terminal, whose owner is played by the test.
    struct Fixture {
        app: std::rc::Rc<App>,
        addr: Address,
        _world: World,
    }

    impl Fixture {
        fn new() -> Self {
            let world = World::new();
            let table = boot::Table {
                modules: crate::MODULES,
                plugins: &[],
            };
            let app = boot::boot(world.boot(), &table, None).unwrap();
            chat::new(&app, "").unwrap();
            chat::save(&app).unwrap();
            let addr = Address::new(&app, &chat::open_id(&app).unwrap(), NUMBER).unwrap();
            fs::create_dir_all(addr.status.parent().unwrap()).unwrap();
            let fixture = Self {
                app,
                addr,
                _world: world,
            };
            fixture.record();
            fixture
        }

        fn status(&self) -> Status {
            Status {
                number: NUMBER,
                running: false,
                background: false,
                waiting: false,
                job: String::new(),
                since: 0,
                folder: None,
                generation: GENERATION.into(),
                watch: String::new(),
                policy: policy(&self.app),
                image: None,
                pending_command: None,
                interrupted: None,
            }
        }

        fn record(&self) {
            fs::write(&self.addr.status, serde_json::to_vec(&self.status()).unwrap()).unwrap();
        }

        fn kill(&self) -> Result<()> {
            run(kill(&self.app, NUMBER))
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.addr.dir);
            let _ = fs::remove_file(&self.addr.dir); // what a lock made in the place of the folder
        }
    }

    /// An owner that starts and ends `turns` times without a pause, so that whoever looks at it
    /// meets every moment of its end, on an idle computer too. As a real one it touches its record
    /// only under the lease, and every start is a generation of its own.
    fn restless(t: &Fixture, turns: usize) -> thread::JoinHandle<()> {
        let (dir, status, mut next) = (t.addr.dir.clone(), t.addr.status.clone(), t.status());
        thread::spawn(move || {
            let new = status.with_extension("new");
            for turn in 0..turns {
                let _ = tools::store::private(&dir);
                let Ok(Some(_lease)) = FileLock::try_existing(&dir) else {
                    continue;
                };
                next.generation = turn.to_string();
                fs::write(&new, serde_json::to_vec(&next).unwrap()).unwrap();
                fs::rename(&new, &status).unwrap();
                let _ = fs::remove_file(&status);
                let _ = fs::remove_file(dir.join("stop"));
                let _ = fs::remove_dir(&dir);
            }
        })
    }

    #[test]
    fn a_look_at_an_owner_that_just_ends_is_no_error() {
        let t = Fixture::new();
        let owner = restless(&t, 2000);
        while !owner.is_finished() {
            t.addr.live().unwrap();
            t.addr.read().unwrap();
        }
        owner.join().unwrap();
        assert!(!t.addr.dir.is_file(), "a look makes nothing in the place of the folder");
    }

    #[test]
    fn who_only_looks_is_not_taken_for_an_owner() {
        let t = Fixture::new();
        tools::store::private(&t.addr.dir).unwrap();
        let look = FileLock::try_shared(&t.addr.dir).unwrap().unwrap();
        assert!(!t.addr.live().unwrap());
        drop(look);
        let _owner = FileLock::try_exclusive(&t.addr.dir).unwrap().unwrap();
        assert!(t.addr.live().unwrap());
    }

    #[test]
    fn an_owner_starts_although_someone_looks_at_that_moment() {
        let t = Fixture::new();
        tools::store::private(&t.addr.dir).unwrap();
        let look = FileLock::try_shared(&t.addr.dir).unwrap().unwrap();
        run(async {
            let start = ipc::take(&t.addr.dir);
            let end = async {
                sleep(Duration::from_millis(50)).await;
                drop(look);
            };
            let (lease, ()) = tokio::join!(start, end);
            let lease = lease.unwrap();
            assert!(lease.is_some());
            // One that keeps the lease is an owner, and the second gives way to it.
            assert!(ipc::take(&t.addr.dir).await.unwrap().is_none());
        });
    }

    #[test]
    fn kill_ends_a_terminal_whose_owner_goes_at_any_moment() {
        let t = Fixture::new();
        let owner = restless(&t, 2000);
        while !owner.is_finished() {
            t.kill().unwrap();
        }
        owner.join().unwrap();
        t.record();
        t.kill().unwrap();
        assert!(!t.addr.status.exists());
        assert!(!t.addr.dir.exists());
    }

    #[test]
    fn kill_deletes_what_an_owner_left_that_ended_before_it_was_asked() {
        let t = Fixture::new();
        tools::store::private(&t.addr.dir).unwrap();
        let lease = FileLock::try_exclusive(&t.addr.dir).unwrap().unwrap();
        let dir = t.addr.dir.clone();
        // An idle owner keeps its record as it ends, and does not look at the request any more.
        let owner = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(8);
            while !dir.join("stop").exists() {
                assert!(Instant::now() < deadline, "kill asks the owner to end");
                thread::sleep(Duration::from_millis(1));
            }
            let _ = fs::remove_dir_all(&dir);
            drop(lease);
        });
        t.kill().unwrap();
        owner.join().unwrap();
        assert!(!t.addr.status.exists());
        assert!(!t.addr.dir.exists());
        t.kill().unwrap(); // gone already
    }

    #[test]
    fn a_chat_deleted_while_its_shell_is_restored_does_not_come_back() {
        let t = Fixture::new();
        t.app.set_env("PATH", Some("/usr/bin:/bin"));
        let mut state = t.status();
        state.image = Some(checkpoint::Image::empty(t.app.cwd().canonicalize().unwrap()).unwrap());
        let chat = chat::folder(&t.app, "").unwrap();
        let mut owner = Owner {
            addr: Address::new(&t.app, &chat::open_id(&t.app).unwrap(), NUMBER).unwrap(),
            state,
            unclaimed: None,
            retired: false,
            restored: false,
        };
        // The shell comes up without the chat, which is missed only when the record is saved. So it can be
        // deleted ahead of that: nobody can tell how soon the shell is ready.
        fs::remove_dir_all(&chat).unwrap();
        run(async {
            assert!(owner.restore_prompt(&t.app).await.is_err());
            assert!(owner.restored, "the shell came up");
            owner.close(&t.app);
        });
        assert!(!chat.exists());
    }

    #[test]
    fn kill_still_tells_what_is_wrong() {
        let t = Fixture::new();
        tools::store::private(&t.addr.dir).unwrap();
        fs::set_permissions(&t.addr.dir, fs::Permissions::from_mode(0o755)).unwrap();
        let told = t.kill().unwrap_err().to_string();
        assert_eq!(told, "Unsafe local socket directory");
        fs::remove_dir(&t.addr.dir).unwrap();
        fs::write(&t.addr.dir, "").unwrap();
        assert!(t.kill().is_err());
        fs::remove_file(&t.addr.dir).unwrap();
        let mut other = t.status();
        other.policy = "another".into();
        fs::write(&t.addr.status, serde_json::to_vec(&other).unwrap()).unwrap();
        let told = t.kill().unwrap_err().to_string();
        assert_eq!(told, "Terminal permission policy changed");
        assert!(t.addr.status.exists());
    }
}
