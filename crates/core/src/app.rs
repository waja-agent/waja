//! The state of one running program: what the process gave it, the module state, the hook registry.

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

use futures_util::future::LocalBoxFuture;
use futures_util::stream::LocalBoxStream;
use waja_util::Result;

use crate::hooks::{Plugin, Registry};

/// Where output goes: stdout or stderr.
pub trait Sink {
    fn write(&self, text: &str);
    fn is_tty(&self) -> bool;
}

/// Where input lines come from.
pub trait Source {
    /// The next line without its line break; `None` at the end of input.
    fn read_line(&self) -> LocalBoxFuture<'_, Result<Option<String>>>;
    fn is_tty(&self) -> bool;
}

/// Everything the process hands the program at start.
pub struct Boot {
    /// `WAJA_HOME` or `~/.waja`, absolute.
    pub home: PathBuf,
    pub user_home: PathBuf,
    pub cwd: PathBuf,
    pub env: BTreeMap<String, String>,
    /// The arguments, without the program name.
    pub argv: Vec<String>,
    pub program: PathBuf,
    pub version: &'static str,
    pub stdin: Rc<dyn Source>,
    pub stdout: Rc<dyn Sink>,
    pub stderr: Rc<dyn Sink>,
    /// Unix seconds.
    pub clock: Rc<dyn Fn() -> i64>,
    pub interrupts: Option<LocalBoxStream<'static, ()>>,
}

pub struct App {
    me: Weak<App>,
    home: PathBuf,
    user_home: PathBuf,
    program: PathBuf,
    version: &'static str,
    started_env: BTreeMap<String, String>,
    clock: Rc<dyn Fn() -> i64>,
    stdin: Rc<dyn Source>,
    cwd: RefCell<PathBuf>,
    argv: RefCell<Vec<String>>,
    env: RefCell<BTreeMap<String, String>>,
    /// The output the app was started with; `set_stdout` never replaces it.
    terminal: Rc<dyn Sink>,
    stdout: RefCell<Rc<dyn Sink>>,
    stderr: RefCell<Rc<dyn Sink>>,
    interrupts: RefCell<Option<LocalBoxStream<'static, ()>>>,
    states: RefCell<HashMap<TypeId, Rc<dyn Any>>>,
    registry: Registry,
}

impl App {
    /// A new program state; its hook registry is open until [`App::seal`].
    pub fn new(boot: Boot) -> Rc<App> {
        Rc::new_cyclic(|me| App {
            me: me.clone(),
            home: boot.home,
            user_home: boot.user_home,
            program: boot.program,
            version: boot.version,
            started_env: boot.env.clone(),
            clock: boot.clock,
            stdin: boot.stdin,
            cwd: RefCell::new(boot.cwd),
            argv: RefCell::new(boot.argv),
            env: RefCell::new(boot.env),
            terminal: boot.stdout.clone(),
            stdout: RefCell::new(boot.stdout),
            stderr: RefCell::new(boot.stderr),
            interrupts: RefCell::new(boot.interrupts),
            states: RefCell::default(),
            registry: Registry::default(),
        })
    }

    pub fn rc(&self) -> Rc<App> {
        self.me.upgrade().expect("an App lives in an Rc")
    }

    /// The state of one module, made on first use. Fields that change use `Cell` or `RefCell`.
    pub fn state<T: Default + 'static>(&self) -> Rc<T> {
        let found = self.states.borrow().get(&TypeId::of::<T>()).cloned();
        let state = match found {
            Some(state) => state,
            None => {
                let made: Rc<dyn Any> = Rc::new(T::default()); // outside the borrow: a default may ask for state
                self.states
                    .borrow_mut()
                    .entry(TypeId::of::<T>())
                    .or_insert(made)
                    .clone()
            }
        };
        state
            .downcast()
            .unwrap_or_else(|_| unreachable!("state is keyed by its type"))
    }

    /// Runs the setup of `plugin`. On `Err` or panic it reports on stderr, adds none of the
    /// plugin's hooks and returns false.
    ///
    /// # Panics
    /// After [`App::seal`].
    pub fn register(&self, plugin: &Plugin) -> bool {
        self.registry.register(self, plugin)
    }

    /// Closes the hook registry: a later `register` panics.
    pub fn seal(&self) {
        self.registry.seal();
    }

    pub(crate) fn registry(&self) -> &Registry {
        &self.registry
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn user_home(&self) -> &Path {
        &self.user_home
    }

    pub fn cwd(&self) -> PathBuf {
        self.cwd.borrow().clone()
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    pub fn version(&self) -> &'static str {
        self.version
    }

    pub fn argv(&self) -> Vec<String> {
        self.argv.borrow().clone()
    }

    /// Unix seconds.
    pub fn now(&self) -> i64 {
        (self.clock)()
    }

    pub fn env(&self, name: &str) -> Option<String> {
        self.env.borrow().get(name).cloned()
    }

    /// The environment as it is now, sorted by name.
    pub fn envs(&self) -> Vec<(String, String)> {
        self.env.borrow().iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    }

    /// The environment the program started with, sorted by name; `set_env` leaves it alone.
    pub fn started_env(&self) -> Vec<(String, String)> {
        self.started_env.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    }

    pub fn stdin(&self) -> Rc<dyn Source> {
        self.stdin.clone()
    }

    pub fn stdout(&self) -> Rc<dyn Sink> {
        self.stdout.borrow().clone()
    }

    /// The output the app was started with, past whatever `set_stdout` put in front of it: for
    /// what is drawn on the screen and is no output, as a prompt.
    pub fn terminal(&self) -> Rc<dyn Sink> {
        self.terminal.clone()
    }

    pub fn stderr(&self) -> Rc<dyn Sink> {
        self.stderr.borrow().clone()
    }

    pub fn set_cwd(&self, cwd: PathBuf) {
        *self.cwd.borrow_mut() = cwd;
    }

    pub fn set_argv(&self, argv: Vec<String>) {
        *self.argv.borrow_mut() = argv;
    }

    /// Sets `name`, or removes it with `None`.
    pub fn set_env(&self, name: &str, value: Option<&str>) {
        let mut env = self.env.borrow_mut();
        match value {
            Some(value) => env.insert(name.to_string(), value.to_string()),
            None => env.remove(name),
        };
    }

    pub fn set_stdout(&self, sink: Rc<dyn Sink>) {
        *self.stdout.borrow_mut() = sink;
    }

    pub fn set_stderr(&self, sink: Rc<dyn Sink>) {
        *self.stderr.borrow_mut() = sink;
    }

    /// The interrupt stream (Ctrl+C); the first caller gets it, later callers get `None`.
    pub fn take_interrupts(&self) -> Option<LocalBoxStream<'static, ()>> {
        self.interrupts.borrow_mut().take()
    }
}
