//! The program `waja`: the only place that reads the state of the process. It makes the `Boot`
//! from it, boots, runs the command line, releases what the process holds and exits.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

use waja_ai::ReqwestTransport;
use waja_core::boot::{self, Table};
use waja_core::kernel;
use waja_core::ui::{self, StdErr, StdIn, StdOut};
use waja_core::{App, Boot, Sink};
use waja_ext::{commands, llm};
use waja_util::{Error, Result, posix, time};

const TABLE: Table = Table {
    modules: waja_ext::MODULES,
    plugins: waja_plugins::PLUGINS,
};

/// What the program reads of its process, once.
struct Process {
    home: PathBuf,
    user_home: PathBuf,
    cwd: PathBuf,
    env: BTreeMap<String, String>,
    argv: Vec<String>,
    program: PathBuf,
}

impl Process {
    fn read() -> Result<Process> {
        let argv = std::env::args_os()
            .skip(1)
            .map(|arg| {
                arg.into_string()
                    .map_err(|_| Error::Runtime("An argument is not valid UTF-8".into()))
            })
            .collect::<Result<Vec<String>>>()?;
        // a variable whose name or value is not UTF-8 is left out
        let env: BTreeMap<String, String> = std::env::vars_os()
            .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
            .collect();
        let cwd = std::env::current_dir()?;
        let set = |name: &str| env.get(name).filter(|value| !value.is_empty()).map(PathBuf::from);
        let home = match (set("WAJA_HOME"), set("HOME")) {
            (Some(home), _) => home,
            (None, Some(user)) => user.join(".waja"),
            (None, None) => return Err(Error::Runtime("Neither WAJA_HOME nor HOME is set".into())),
        };
        Ok(Process {
            home: cwd.join(home), // a relative home is in the working directory
            user_home: set("HOME").unwrap_or_else(|| PathBuf::from("/")),
            cwd,
            argv,
            program: std::env::current_exe()?,
            env,
        })
    }
}

fn main() {
    let code = launch();
    std::process::exit(code);
}

/// Runs the program and gives its exit code.
fn launch() -> i32 {
    let process = match Process::read() {
        Ok(process) => process,
        Err(error) => return failed(&error),
    };
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => return failed(&Error::Io(error)),
    };
    let code = tokio::task::LocalSet::new().block_on(&runtime, run(process));
    runtime.shutdown_background(); // a read of the input that waits is left behind with the process
    code
}

async fn run(process: Process) -> i32 {
    let interrupts = match posix::interrupts() {
        Ok(interrupts) => interrupts,
        Err(error) => return failed(&error),
    };
    let boot = Boot {
        home: process.home,
        user_home: process.user_home,
        cwd: process.cwd,
        env: process.env,
        argv: process.argv,
        program: process.program,
        version: env!("CARGO_PKG_VERSION"),
        stdin: Rc::new(StdIn::new()),
        stdout: Rc::new(StdOut),
        stderr: Rc::new(StdErr),
        clock: Rc::new(time::now_unix),
        interrupts: Some(interrupts),
    };
    let app = match boot::boot(boot, &TABLE, None) {
        Ok(app) => app,
        Err(error) => return failed(&error),
    };
    let code = match ReqwestTransport::new() {
        Ok(transport) => {
            llm::set_transport(&app, Rc::new(transport));
            match kernel::run(&app, app.argv()).await {
                Ok(code) | Err(Error::Exit(code)) => code,
                Err(Error::Interrupted { .. }) => 130,
                Err(error) => report(&app, &error),
            }
        }
        Err(error) => report(&app, &Error::Runtime(error.to_string())),
    };
    match commands::shutdown(&app, false) {
        Ok(()) => code,
        Err(error) => {
            let failed = report(&app, &error);
            if code == 0 { failed } else { code }
        }
    }
}

/// Says `Error: <error>` on stderr before there is an `App`; gives the exit code 1.
fn failed(error: &Error) -> i32 {
    StdErr.write(&format!("Error: {error}\n"));
    1
}

/// Says `Error: <error>` on the app's stderr; gives the exit code 1.
fn report(app: &App, error: &Error) -> i32 {
    if ui::fail(app, error).is_err() {
        app.stderr().write(&format!("Error: {error}\n")); // the way through `ui` failed itself
    }
    1
}
