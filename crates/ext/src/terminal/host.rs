//! The PTY belongs to a detached owner, one per saved chat, directory and
//! session number. Only the CLI makes permission decisions. Every call is
//! pinned to the session generation and foreground directory it approved.
use super::*;
use crate::tools::{ipc, receipt::Receipt};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};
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
    sha256_hex(gate::argument(app).as_bytes())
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
    policy: String,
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
        if !self.status.try_exists()? {
            return Ok(None);
        }
        let meta = fs::symlink_metadata(&self.status)?;
        if !meta.is_file() || meta.len() > 32768 {
            return Err(error("Invalid terminal record"));
        }
        Ok(Some(serde_json::from_slice(&fs::read(&self.status)?)?))
    }
    fn live(&self) -> Result<bool> {
        if !self.dir.try_exists()? {
            return Ok(false);
        }
        ipc::check(&self.dir)?;
        Ok(FileLock::try_exclusive(&self.dir)?.is_none())
    }
    async fn connect(&self, app: &App, start: bool) -> Result<UnixStream> {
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
            if !start {
                return Err(error(
                    "Terminal owner stopped. Verify the previous command and reset the session before running new commands.",
                ));
            }
            if !launched {
                waja_util::child::start_terminal_host(app.program(), app.home(), &app.cwd(), &self.key)?;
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
            (s.number == n && s.policy == tag && addr.live().ok()?).then_some(s)
        })
        .collect()
}
pub(super) fn folder(app: &App, n: i64) -> Option<PathBuf> {
    let addr = Address::new(app, &chat::open_id(app)?, n).ok()?;
    match addr.read().ok()? {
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
    if !addr.live()? {
        return Ok(());
    }
    // A command may currently own the socket for minutes. Request shutdown
    // via the generation instead of queuing a second call behind that command.
    waja_util::fs::write_atomic(&addr.dir.join("stop"), s.generation.as_bytes())?;
    timeout(Duration::from_secs(8), async {
        while addr.live()? {
            sleep(Duration::from_millis(30)).await;
        }
        Ok(())
    })
    .await
    .map_err(|_| error("Terminal shutdown timed out"))?
}
async fn send(app: &App, args: Settings, action: Action) -> Result<Option<ToolResult>> {
    let chat = chat::open_id(app).ok_or_else(|| error("No open chat"))?;
    let n = number(&args)?;
    let addr = Address::new(app, &chat, n)?;
    let prior = addr.read()?;
    let reset = flag(&args, "reset");
    let policy = policy(app);
    if prior.as_ref().is_some_and(|s| s.policy != policy) && !reset {
        return Err(error("Use the original permission policy or reset this terminal"));
    }
    let folder = if reset || prior.is_none() {
        Some(app.cwd().canonicalize()?)
    } else {
        prior.as_ref().and_then(|s| s.folder.clone())
    };
    if action == Action::Call
        && let Some(reason) = gate::moved(folder.clone())
    {
        return Ok(Some(ToolResult::blocked(reason)));
    }
    if action == Action::Call && !string(&args, "input").is_empty() && (prior.is_none() || reset) {
        return Err(error("There is no interactive command to answer"));
    }
    let mut stream = addr
        .connect(app, (prior.is_none() || reset) && action == Action::Call)
        .await?;
    let receipt = tools::receipt::current().filter(|r| r.tool == "terminal" && action == Action::Call);
    let request = Request {
        chat,
        policy,
        generation: prior.map(|s| s.generation),
        folder,
        args,
        env: if reset || !addr.status.exists() {
            app.envs()
        } else {
            vec![]
        },
        receipt: receipt.clone(),
        nonce: random_hex(16),
        action,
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

struct Owner {
    addr: Address,
    state: Status,
    unclaimed: Option<Reply>,
    retired: bool,
}
impl Owner {
    fn stopped(&self) -> bool {
        let path = self.addr.dir.join("stop");
        path.is_file() && !path.is_symlink() && fs::read_to_string(path).is_ok_and(|s| s == self.state.generation)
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
            next.folder = sh.folder().or_else(|| Some(app.cwd()));
            if next.job != self.state.job {
                next.since = app.now() - session.since.get().elapsed().as_secs() as i64;
            }
        }
        if self.state != next || !self.addr.status.exists() {
            waja_util::fs::write_atomic(&self.addr.status, &serde_json::to_vec(&next)?)?;
            self.state = next;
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
        if !reset {
            let now = super::folder_local(app, &req.args).map(|p| p.canonicalize().unwrap_or(p));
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
            for (key, _) in app.envs() {
                app.set_env(&key, None)
            }
            for (key, v) in req.env {
                app.set_env(&key, Some(&v))
            }
        }
        if reset {
            self.unclaimed = None;
            self.state.generation = random_hex(16);
            self.state.policy = req.policy;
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
        let work = terminal(app, req.args, true);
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
        let reply = Reply::from(result.unwrap_or_else(|e| ToolResult {
            text: e.to_string(),
            ok: Some(false),
            ..Default::default()
        }));
        if let Some(r) = receipt {
            if r.running(app) {
                save_reply(app, r, &reply)?;
            }
        } else {
            self.unclaimed = Some(reply.clone())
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
        if req.action != Action::Call || !reset && (req.generation.is_some() || addr.status.exists()) {
            return Err(error("Terminal owner stopped. Verify its outcome before resetting."));
        }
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
            folder: Some(app.cwd()),
            generation: random_hex(16),
            policy: req.policy.clone(),
        };
        *owner = Some(Owner {
            addr,
            state,
            unclaimed: None,
            retired: false,
        });
    }
    let current = owner.as_mut().unwrap();
    if current.state.number != n || current.addr.status != status {
        return Err(error("Terminal identity changed"));
    }
    current.publish(app, true)?;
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
pub async fn serve(app: &App, key: &str) -> Result<()> {
    let dir = socket_dir(key)?;
    tools::store::private(&dir)?;
    ipc::check(&dir)?;
    let Some(_lease) = FileLock::try_exclusive(&dir)? else {
        return Ok(());
    };
    let socket = dir.join("host");
    if socket.try_exists()? {
        fs::remove_file(&socket)?
    }
    let listener = UnixListener::bind(&socket)?;
    let mut owner: Option<Owner> = None;
    let mut idle = Instant::now();
    let mut ticks = tokio::time::interval(Duration::from_millis(200));
    let mut killed = false;
    loop {
        tokio::select! {
            _=ticks.tick()=>{
                if let Some(s)=&mut owner{
                    if s.stopped(){killed=true;break}
                    if !s.addr.status.is_file()||idle.elapsed()>Duration::from_secs(1800){break}
                    s.publish(app,true)?;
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
