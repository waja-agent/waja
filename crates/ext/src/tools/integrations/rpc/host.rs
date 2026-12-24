//! One optional MCP host per private Waja home and executable. Clients resolve
//! credentials and approve calls. Only a successful, explicit legacy handoff
//! before dispatch may cause a client to perform the request itself.
use super::*;
use crate::tools::ipc::{check, found, peer, receive, send_frame, take};
use crate::tools::javascript::receipt::{self, Receipt};
use std::{cell::Cell, fs, os::unix::fs::MetadataExt, path::PathBuf, time::Instant};
use tokio::net::{UnixListener, UnixStream};
use waja_core::Boot;
use waja_util::{child::start_mcp_host, posix::effective_uid};

#[derive(Default)]
struct Enabled(Cell<bool>);
#[derive(Default)]
pub(super) struct Environment(pub RefCell<Option<Headers>>);

pub fn enable(app: &App) {
    app.state::<Enabled>().0.set(true)
}
pub(in crate::tools::integrations) fn enabled(app: &App) -> bool {
    app.state::<Enabled>().0.get()
}

#[derive(serde::Serialize, serde::Deserialize)]
enum Request {
    Status(String),
    Disconnect(String),
    Invoke(Box<Invocation>),
}
#[derive(serde::Serialize, serde::Deserialize)]
struct Invocation {
    cwd: PathBuf,
    server: String,
    method: String,
    params: Value,
    headers: Headers,
    token: String,
    environment: Headers,
    stamp: String,
    receipt: Option<Receipt>,
}
// An MCP result may itself be null. A separate tag prevents any result
// from being mistaken for permission to retry via a private client.
#[derive(serde::Serialize, serde::Deserialize)]
enum Reply {
    Value(Value),
    Private,
    Error(String),
}

fn directory(app: &App) -> Result<PathBuf> {
    // Keep below Darwin's sockaddr_un limit even with a long WAJA_HOME.
    let binary = fs::metadata(app.program())?;
    let home = app.home().canonicalize()?;
    let owner = fs::metadata(&home)?;
    if owner.uid() != effective_uid() {
        return Err(err("MCP home must belong to the current user"));
    }
    let key = json!([
        home,
        owner.dev(),
        owner.ino(),
        app.program(),
        binary.dev(),
        binary.ino(),
        binary.mtime(),
        binary.mtime_nsec()
    ]);
    Ok(Path::new("/tmp").join(format!("waja-mcp-{}", &sha256_hex(&serde_json::to_vec(&key)?)[..32])))
}
async fn open(app: &App, start: bool) -> Result<Option<UnixStream>> {
    let dir = directory(app)?;
    let socket = dir.join("host");
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut launched = false;
    loop {
        if found(check(&dir))?.is_some() {
            match UnixStream::connect(&socket).await {
                Ok(stream) => {
                    peer(&stream)?;
                    return Ok(Some(stream));
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound
                    ) => {}
                Err(e) => return Err(e.into()),
            }
        }
        if !start {
            return Ok(None);
        }
        if !launched {
            start_mcp_host(app.program(), app.home())?;
            launched = true;
        }
        if Instant::now() > deadline {
            return Err(err(
                "MCP pool unavailable. Set WAJA_MCP_POOL=0 for private connections.",
            ));
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
async fn roundtrip(app: &App, request: Request, start: bool) -> Result<Option<Value>> {
    let Some(mut stream) = open(app, start).await? else {
        return Ok(None);
    };
    send_frame(&mut stream, &request).await?;
    let reply: Reply = receive(&mut stream).await.map_err(|_| {
        receipt::disconnected();
        err("MCP pool connection lost. Check the operation before retrying.")
    })?;
    match reply {
        Reply::Value(v) => Ok(Some(v)),
        Reply::Private => Ok(None),
        Reply::Error(e) => Err(Error::Runtime(e)),
    }
}
pub(super) async fn manage(app: &App, name: &str, disconnect: bool) -> Result<Option<String>> {
    let request = if disconnect {
        Request::Disconnect(name.into())
    } else {
        Request::Status(name.into())
    };
    Ok(roundtrip(app, request, false)
        .await?
        .and_then(|v| v.as_str().map(String::from)))
}
pub(super) async fn forward(
    target: &Destination<'_>,
    method: &str,
    params: &Value,
    stamp: &str,
) -> Result<Option<Value>> {
    let app = target.app;
    let environment = if target.config["type"] == "local" {
        env(app, target.config)?
    } else {
        vec![]
    };
    roundtrip(
        app,
        Request::Invoke(Box::new(Invocation {
            cwd: app.cwd(),
            server: target.server.into(),
            method: method.into(),
            params: params.clone(),
            headers: target.headers.clone(),
            token: target.token.into(),
            environment,
            stamp: stamp.into(),
            receipt: receipt::current().filter(|r| r.tool == "mcp"),
        })),
        true,
    )
    .await
}

#[derive(Default)]
struct Service {
    pool: McpPool,
    // Do not pin connections here. Pool eviction and credentials rotation
    // must be able to release the underlying child and all of its secrets.
    aliases: RefCell<BTreeMap<String, std::collections::BTreeSet<String>>>,
    active: Cell<usize>,
    idle: Cell<Option<Instant>>,
}
impl Service {
    fn manage(&self, name: &str, disconnect: bool) -> Option<Value> {
        let mut aliases = self.aliases.borrow_mut();
        let keys = aliases.get(name)?;
        let mut pool = self.pool.0.borrow_mut();
        if disconnect {
            for key in keys {
                pool.remove(key);
            }
            aliases.remove(name);
            return None;
        }
        keys.iter()
            .filter_map(|k| pool.get(k))
            .find_map(|(_, slot)| match slot.try_lock() {
                Err(_) => Some(json!("busy")),
                Ok(guard) => guard
                    .as_ref()
                    .map(|c| json!(format!("connected {} (shared)", c.version))),
            })
    }
    async fn handle(&self, root: &App, request: Request) -> Result<Option<Value>> {
        let Invocation {
            cwd,
            server,
            method,
            params,
            headers,
            token,
            environment,
            stamp,
            receipt,
        } = match request {
            Request::Status(n) => return Ok(self.manage(&n, false)),
            Request::Disconnect(n) => return Ok(self.manage(&n, true)),
            Request::Invoke(req) => *req,
        };
        let clock = root.rc();
        let app = App::new(Boot {
            home: root.home().into(),
            user_home: root.user_home().into(),
            cwd,
            env: Default::default(),
            argv: vec![],
            program: root.program().into(),
            version: root.version(),
            stdin: root.stdin(),
            stdout: root.stdout(),
            stderr: root.stderr(),
            clock: Rc::new(move || clock.now()),
            interrupts: None,
        });
        llm::set_transport(&app, llm::transport(root)?);
        self.pool.attach(&app);
        app.state::<Environment>().0.replace(Some(environment));
        let cfg = registry(&app)?;
        let s = &cfg["mcp"][&server];
        if !s.is_object()
            || !shareable(s)
            || s["enabled"] == false
            || s["disabled"] == true
            || (method == "tools/call" && !allowed(s, &params["name"]))
            || stamp != pool_key(&app, s, &headers)?
        {
            return Err(err("MCP settings changed before dispatch"));
        }
        self.aliases
            .borrow_mut()
            .entry(server.clone())
            .or_default()
            .insert(stamp);
        let dest = Destination {
            app: &app,
            server: &server,
            config: s,
            headers: &headers,
            token: &token,
        };
        let _claim = receipt.as_ref().map(|r| r.claim(&app)).transpose()?;
        let outstanding = Rc::new(Cell::new(false));
        let reply = receipt::IN_FLIGHT
            .scope(outstanding.clone(), dispatch(dest, &method, params, true))
            .await;
        if let Some(receipt) = receipt {
            match &reply {
                Ok(Some(v)) => receipt.deliver(&app, json!([true, v]))?,
                Err(_) if outstanding.get() && receipt.has_lookup(&app) => {}
                Err(e) => receipt.deliver(&app, json!([false, e.to_string()]))?,
                Ok(None) => {}
            }
        }
        reply
    }
    async fn serve_one(&self, root: &App, mut stream: UnixStream) -> Result<()> {
        peer(&stream)?;
        let request = tokio::time::timeout(Duration::from_secs(5), receive(&mut stream))
            .await
            .map_err(|_| err("MCP client timed out"))??;
        let reply = match self.handle(root, request).await {
            Ok(Some(v)) => Reply::Value(v),
            Ok(None) => Reply::Private,
            Err(e) => Reply::Error(e.to_string()),
        };
        send_frame(&mut stream, &reply).await
    }
    fn expire(&self) {
        let mut pool = self.pool.0.borrow_mut();
        pool.retain(|_, (used, slot)| Rc::strong_count(slot) > 1 || used.elapsed() < Duration::from_secs(1800));
        self.aliases.borrow_mut().retain(|_, keys| {
            keys.retain(|k| pool.contains_key(k));
            !keys.is_empty()
        });
    }
}

/// Called only by the CLI's private child entry point, without loading
/// user plugins, opening a chat or reading the client's process environment.
pub async fn serve(app: &App) -> Result<()> {
    let dir = directory(app)?;
    let Some(_lease) = take(&dir).await? else {
        return Ok(());
    };
    let socket = dir.join("host");
    if socket.try_exists()? {
        fs::remove_file(&socket)?
    }
    let listener = UnixListener::bind(&socket)?;
    let service = Rc::new(Service::default());
    service.idle.set(Some(Instant::now()));
    let mut timer = tokio::time::interval(Duration::from_secs(2));
    loop {
        tokio::select! {
            _=timer.tick()=>{
                service.expire();
                if directory(app).ok().as_ref()!=Some(&dir) || (service.active.get()==0 && service.idle.get().is_some_and(|t|t.elapsed()>Duration::from_secs(1800))){break}
            }
            accepted=listener.accept()=>{
                let (stream,_)=accepted?;
                if service.active.get()>=64{continue}
                service.active.set(service.active.get()+1);
                let s=service.clone();
                let root=app.rc();
                tokio::task::spawn_local(async move {
                    let _=s.serve_one(&root,stream).await;
                    s.active.set(s.active.get()-1);
                    s.idle.set(Some(Instant::now()));
                });
            }
        }
    }
    drop(listener);
    let _ = fs::remove_file(socket);
    let _ = fs::remove_dir(dir);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use waja_core::{
        boot,
        testing::{World, run},
    };
    use waja_util::FileLock;

    /// The folder of the host, removed with the test.
    struct Folder(PathBuf);
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
            let _ = fs::remove_file(&self.0); // what a lock made in its place
        }
    }

    /// A machine whose program is a file, as the folder of the host is named after it.
    fn machine() -> (World, Rc<App>, Folder) {
        let world = World::new();
        let start = world.boot();
        fs::create_dir_all(start.program.parent().unwrap()).unwrap();
        fs::write(&start.program, "").unwrap();
        let table = boot::Table {
            modules: &[],
            plugins: &[],
        };
        let app = boot::boot(start, &table, None).unwrap();
        let dir = Folder(directory(&app).unwrap());
        (world, app, dir)
    }

    /// Hosts that start and end `turns` times without a pause, each under its lease.
    fn restless(dir: &Path, turns: usize) -> thread::JoinHandle<()> {
        let dir = dir.to_path_buf();
        thread::spawn(move || {
            for _ in 0..turns {
                let _ = waja_util::fs::create_private_dir(&dir);
                if let Ok(Some(_lease)) = FileLock::try_existing(&dir) {
                    let _ = fs::remove_file(dir.join("host"));
                    let _ = fs::remove_dir(&dir);
                }
            }
        })
    }

    #[test]
    fn a_client_of_a_host_that_just_ends_is_told_no_error() {
        let (_world, app, dir) = machine();
        let host = restless(&dir.0, 3000);
        run(async {
            while !host.is_finished() {
                assert!(open(&app, false).await.unwrap().is_none());
            }
        });
        host.join().unwrap();
    }

    #[test]
    fn a_host_starts_while_another_one_ends() {
        let (_world, app, dir) = machine();
        let other = restless(&dir.0, 3000);
        run(async {
            while !other.is_finished() {
                // It runs until it is dropped, or gives way to another one.
                if let Ok(ended) = tokio::time::timeout(Duration::from_millis(2), serve(&app)).await {
                    ended.unwrap();
                }
            }
            assert!(!dir.0.is_file(), "a lease makes nothing in the place of the folder");
            tokio::select! {
                ended = serve(&app) => panic!("the host ended: {ended:?}"),
                client = async {
                    loop {
                        if let Some(client) = open(&app, false).await.unwrap() {
                            break client;
                        }
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                } => drop(client),
            }
        });
        other.join().unwrap();
    }
}
