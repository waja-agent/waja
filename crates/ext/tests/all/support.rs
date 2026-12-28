//! Apps for tests: a temporary world, Waja booted on it, and a model that answers from a script.
//! Shared with the tests of `plugins` and `cli` through `#[path]`.

use std::future::Future;
use std::path::PathBuf;
use std::rc::Rc;

use serde_json::{Value, json};
use waja_ai::Transport;
use waja_ai_replay::{CassetteTransport, Reply, script};
use waja_core::boot::{self, Table};
use waja_core::hooks::Setup;
use waja_core::testing::World;
use waja_core::{App, config};
use waja_ext::{commands, llm};
use waja_util::{FileLock, Result};

/// The address of the scripted model.
pub const URL: &str = "http://model.test/v1/chat/completions";

pub struct T {
    pub world: World,
    pub app: Rc<App>,
    pub model: Rc<CassetteTransport>,
    /// The setup of the test plugin, applied again by [`again`].
    pub extra: Option<fn(&mut Setup) -> Result<()>>,
}

/// Waja with every module, the provider `test` and the model `m`, answering with `replies`.
/// `config` is merged over that config.
pub fn start(replies: Vec<Reply>, config: Value, extra: Option<fn(&mut Setup) -> Result<()>>) -> T {
    let table = Table {
        modules: waja_ext::MODULES,
        plugins: &[],
    };
    start_with(&table, &[], replies, config, extra)
}

/// As [`start`], with the modules and plugins of `table` and the arguments `argv`.
pub fn start_with(
    table: &Table,
    argv: &[&str],
    replies: Vec<Reply>,
    config: Value,
    extra: Option<fn(&mut Setup) -> Result<()>>,
) -> T {
    let world = World::new();
    let mut settings = json!({
        "provider": "test",
        "model": "m",
        "providers": {"test": {"url": "http://model.test/v1", "key": "k"}},
    });
    let (Value::Object(base), Value::Object(more)) = (&mut settings, config) else {
        panic!("the test config is a JSON object");
    };
    config::merge(base, more);
    let folder = world.boot().home;
    std::fs::create_dir_all(&folder).expect("make the global config root");
    let text = serde_json::to_string_pretty(&settings).expect("a JSON value serializes");
    std::fs::write(folder.join("config.json"), text).expect("write the test config");
    let (app, model) = launch(&world, table, argv, replies, extra, None);
    T {
        world,
        app,
        model,
        extra,
    }
}

/// A new app on the same world, as a new process: the same home, cwd, buffers and `extra` setup,
/// a fresh model. The old app shuts down first, as a process that ended would.
pub fn again(t: T, table: &Table, argv: &[&str], replies: Vec<Reply>) -> T {
    let T { world, app, extra, .. } = t;
    commands::shutdown(&app, false).expect("the old app shuts down");
    drop(app);
    let (app, model) = launch(&world, table, argv, replies, extra, None);
    T {
        world,
        app,
        model,
        extra,
    }
}

/// As [`again`], with the working directory `cwd`.
pub fn again_in(t: T, table: &Table, cwd: PathBuf) -> T {
    let T { world, app, extra, .. } = t;
    commands::shutdown(&app, false).expect("the old app shuts down");
    drop(app);
    let (app, model) = launch(&world, table, &[], Vec::new(), extra, Some(cwd));
    T {
        world,
        app,
        model,
        extra,
    }
}

/// A second app on the same world while the first one lives, as a second process on the same
/// home: the same directories, buffers and `extra` setup, a fresh model.
pub fn beside(t: &T, table: &Table, argv: &[&str]) -> Rc<App> {
    launch(&t.world, table, argv, Vec::new(), t.extra, None).0
}

fn launch(
    world: &World,
    table: &Table,
    argv: &[&str],
    replies: Vec<Reply>,
    extra: Option<fn(&mut Setup) -> Result<()>>,
    cwd: Option<PathBuf>,
) -> (Rc<App>, Rc<CassetteTransport>) {
    let mut boot = world.boot();
    if let Some(cwd) = cwd {
        boot.cwd = cwd;
    }
    boot.argv = argv.iter().map(|arg| arg.to_string()).collect();
    let app = boot::boot(boot, table, extra).expect("boot");
    let model = Rc::new(CassetteTransport::new(script("POST", URL, replies)));
    llm::set_transport(&app, model.clone() as Rc<dyn Transport>);
    // no test reaches the web
    llm::set_web_transport(&app, Rc::new(CassetteTransport::new(script("GET", "", Vec::new()))));
    (app, model)
}

/// Gives the home of `t` the agent `id` with these settings, as a user would by hand.
pub fn agent(t: &T, id: &str, settings: Value) {
    let folder = t.app.home().join("agents").join(id);
    std::fs::create_dir_all(&folder).expect("make the folder of the agent");
    std::fs::write(folder.join("agent.json"), settings.to_string()).expect("write the agent");
}

/// Whether nobody holds the lock of the chat `id`.
pub fn lock_free(app: &App, id: &str) -> bool {
    let file = app.home().join("locks").join(format!("{id}.lock"));
    FileLock::try_exclusive(&file).expect("look at the lock").is_some()
}

/// As `testing::run`, on a clock that stands still and moves on by itself when every task waits.
pub fn run_paused<F: Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .expect("build a tokio runtime");
    tokio::task::LocalSet::new().block_on(&runtime, future)
}
