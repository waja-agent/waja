//! The program `waja`: the only place that reads the state of the process. It makes the `Boot`
//! from it, boots, runs the command line, releases what the process holds and exits.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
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
        let (home, user_home) = homes(&env, &cwd)?;
        Ok(Process {
            home,
            user_home,
            cwd,
            argv,
            program: std::env::current_exe()?,
            env,
        })
    }
}

/// Waja's home and the user's, absolute: a relative one is in the working directory `cwd`.
fn homes(env: &BTreeMap<String, String>, cwd: &Path) -> Result<(PathBuf, PathBuf)> {
    let set = |name: &str| env.get(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    let home = match (set("WAJA_HOME"), set("HOME")) {
        (Some(home), _) => home,
        (None, Some(user)) => user.join(".waja"),
        (None, None) => return Err(Error::Runtime("Neither WAJA_HOME nor HOME is set".into())),
    };
    let user_home = set("HOME").unwrap_or_else(|| PathBuf::from("/"));
    Ok((cwd.join(home), cwd.join(user_home)))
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
    if matches!(boot.argv.as_slice(),[arg,_] if arg=="--pty-session") {
        let scope = boot.argv[1].clone();
        return match waja_ext::terminal::host::session(&App::new(boot), &scope).await {
            Ok(()) => 0,
            Err(error) => failed(&error),
        };
    }
    if matches!(boot.argv.as_slice(),[arg,_] if arg=="--terminal-host") {
        let scope = boot.argv[1].clone();
        return match waja_ext::terminal::host::serve(&App::new(boot), &scope).await {
            Ok(()) => 0,
            Err(error) => failed(&error),
        };
    }
    if matches!(boot.argv.as_slice(),[arg,_] if arg=="--keeper") {
        let scope = boot.argv[1].clone();
        return match waja_plugins::keeper::host::serve(&App::new(boot), &scope).await {
            Ok(()) => 0,
            Err(error) => failed(&error),
        };
    }
    if matches!(boot.argv.as_slice(),[arg,_] if arg==waja_plugins::claude::door::ARGUMENT) {
        let folder = std::path::PathBuf::from(&boot.argv[1]);
        return match waja_plugins::claude::door::serve(&App::new(boot), &folder).await {
            Ok(()) => 0,
            Err(error) => failed(&error),
        };
    }
    if boot.argv == ["--keeper-link"] {
        return match waja_plugins::keeper::link::serve(&App::new(boot)).await {
            Ok(()) => 0,
            Err(error) => failed(&error),
        };
    }
    if boot.argv == ["--rooms"] {
        return match waja_plugins::keeper::inside::serve(&App::new(boot)).await {
            Ok(()) => 0,
            Err(error) => failed(&error),
        };
    }
    if boot.argv == ["--mcp-pool-host"] || boot.argv == ["--job-call"] {
        let external = boot.argv == ["--job-call"];
        let app = App::new(boot);
        let transport = match ReqwestTransport::new() {
            Ok(transport) => transport,
            Err(error) => return failed(&Error::Runtime(error.to_string())),
        };
        llm::set_transport(&app, Rc::new(transport));
        let result = if external {
            waja_ext::tools::job_worker::serve(&app).await
        } else {
            waja_ext::tools::pool_host::serve(&app).await
        };
        return match result {
            Ok(()) => 0,
            Err(error) => failed(&error),
        };
    }
    let app = match boot::boot(boot, &TABLE, None) {
        Ok(app) => app,
        Err(error) => return failed(&error),
    };
    waja_ext::tools::job_worker::enable(&app);
    if app.env("WAJA_MCP_POOL").as_deref() != Some("0") {
        waja_ext::tools::pool_host::enable(&app);
    }
    let code = match ReqwestTransport::new() {
        Ok(transport) => {
            llm::set_transport(&app, Rc::new(transport));
            match kernel::run(&app, app.argv()).await {
                Ok(code) => code,
                Err(error) => report(&app, &error),
            }
        }
        Err(error) => report(&app, &Error::Runtime(error.to_string())),
    };
    match commands::shutdown(&app, false) {
        Ok(()) => code,
        Err(error) => {
            report(&app, &error);
            if code == 0 { 1 } else { code }
        }
    }
}

/// How the program ends on `error`: the exit code, and the line it says, if any. An exit has its
/// own code and an interruption 130, both without a word; anything else is said and gives 1.
fn ending(error: &Error) -> (i32, Option<String>) {
    match error {
        Error::Exit(code) => (*code, None),
        Error::Interrupted { .. } => (130, None),
        error => (1, Some(format!("Error: {error}\n"))),
    }
}

/// Ends on `error` before there is an `App`: what it says goes to stderr. Gives the exit code.
fn failed(error: &Error) -> i32 {
    let (code, said) = ending(error);
    if let Some(said) = said {
        StdErr.write(&said);
    }
    code
}

/// Ends on `error` with an `App`: what it says goes through `ui::fail`. Gives the exit code.
fn report(app: &App, error: &Error) -> i32 {
    let (code, said) = ending(error);
    if let Some(said) = said
        && ui::fail(app, error).is_err()
    {
        app.stderr().write(&said); // the way through `ui` failed itself
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_ends_the_program_with_its_code_and_says_only_a_failure() {
        assert_eq!(ending(&Error::Exit(3)), (3, None));
        assert_eq!(ending(&Error::Interrupted { partial: None }), (130, None));
        assert_eq!(
            ending(&Error::Runtime("broken".into())),
            (1, Some("Error: broken\n".to_string()))
        );
    }

    #[test]
    fn relative_homes_are_in_the_working_directory() {
        let cwd = Path::new("/work");
        let env = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
            pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
        };
        let homes = |pairs: &[(&str, &str)]| homes(&env(pairs), cwd).unwrap();
        assert_eq!(
            homes(&[("HOME", "user")]),
            (PathBuf::from("/work/user/.waja"), PathBuf::from("/work/user"))
        );
        assert_eq!(
            homes(&[("HOME", "/u"), ("WAJA_HOME", "w")]),
            (PathBuf::from("/work/w"), PathBuf::from("/u"))
        );
        assert_eq!(
            homes(&[("WAJA_HOME", "/w"), ("HOME", "")]),
            (PathBuf::from("/w"), PathBuf::from("/"))
        );
        let none = super::homes(&env(&[("HOME", "")]), cwd).unwrap_err();
        assert_eq!(none.to_string(), "Neither WAJA_HOME nor HOME is set");
    }
}
