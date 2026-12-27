use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use waja_app::port::Port;
use waja_app::views::window;
use waja_desktop::keeper::{self, Keeper};
use waja_desktop::log::Log;
use waja_desktop::native::Native;
use waja_desktop::overlay::{self, Files};
use waja_desktop::path::{USUAL, asked, children, program};
use waja_desktop::process::{Processes, check};
use waja_desktop::{keep, tray};

/// How long `waja` may take to start for the first time.
const CHECK: Duration = Duration::from_secs(30);
/// How long the shell of the user may take to tell its `PATH`.
const SHELL: Duration = Duration::from_secs(3);
/// What the system calls the app.
const ID: &str = "app.waja.mac";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--notify") => return notify(&args[1..]),
        Some("--start-keeper") => return start_keeper(),
        Some("--login") => return login(),
        _ => {}
    }
    // Debug builds accept Rune snapshot arguments.
    if cfg!(debug_assertions) && std::env::args_os().len() > 1 {
        return rune::run(window::spec());
    }
    if !rune::single_instance(ID) {
        return; // the one that runs opens its window now
    }
    let mut env = children(of);
    if cfg!(target_os = "macos") && of("WAJA_BROWSER_FD").is_some() {
        env.push(("WAJA_APP_BROWSER".into(), "1".into()));
    }
    let home = of("HOME").unwrap_or_default();
    let library = Path::new(&home).join("Library");
    let settings = settings();
    let kept = keep::open(&settings, &format!("{home}/Waja"));
    let (executable, program) = programs();
    let began = Instant::now();
    let clock = Box::new(move || began.elapsed().as_secs_f64());
    let has_home = !home.is_empty();
    let helper = if cfg!(debug_assertions) && executable.with_file_name("waja-speech").is_file() {
        executable.with_file_name("waja-speech")
    } else {
        executable
            .ancestors()
            .nth(2)
            .unwrap_or(Path::new(""))
            .join("Helpers/waja-speech")
    };
    let language = kept.settings.language;
    tray::apply_language(language);
    let app = overlay::with_speech(
        kept,
        program.display().to_string(),
        home,
        clock,
        library.join("Application Support/Waja"),
        helper,
    )
    .args([]);

    let handle = app.handle();
    let log = Log::new(library.join("Logs/Waja.log"));
    if has_home {
        overlay::files(&handle, Files { settings, log });
    }
    overlay::enable_tray(&handle);
    handle.update(|s, tx| s.enable_updates(tx));
    let started = handle.clone();
    let begins = move || {
        if let Err(why) = check(&program, CHECK) {
            return overlay::unfit(&started, why);
        }
        overlay::launch(&started); // show the window while the login shell supplies PATH
        let native = thread::Builder::new().spawn(Native::take); // which reads the whole bundle
        let mut env = env;
        env.extend(from_shell());
        let processes = Processes::new(program, env);
        let port: Arc<dyn Port> = match native.ok().and_then(|native| native.join().ok()?) {
            Some(native) => Arc::new(Keeper::new(processes, native, executable, Default::default())),
            None => Arc::new(Keeper::without(processes, Default::default())),
        };
        overlay::begin(&started, port);
    };
    let start = move || {
        if thread::Builder::new().spawn(begins.clone()).is_err() {
            begins.clone()();
        }
    };
    overlay::start(&handle, Box::new(start));
    app.run();
}

fn of(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// The file with the settings of the app.
fn settings() -> PathBuf {
    Path::new(&of("HOME").unwrap_or_default()).join("Library/Application Support/Waja/settings.json")
}

/// The program of the app and its `waja`.
fn programs() -> (PathBuf, PathBuf) {
    let named = std::env::var_os("WAJA_PROGRAM").map(PathBuf::from);
    let executable = std::env::current_exe().unwrap_or_default();
    let program = program(&executable, named);
    (executable, program)
}

/// The `PATH` of the user, and where they keep the settings of the programs that `waja` asks. An app that was not
/// started in a terminal does not know it.
fn from_shell() -> Vec<(String, String)> {
    let shell = PathBuf::from(of("SHELL").unwrap_or_else(|| "/bin/zsh".into()));
    asked(&shell, SHELL).unwrap_or_else(|| vec![("PATH".into(), USUAL.into())])
}

// ---- without a window ----

/// The keeper has something to tell while the app is closed: `waiting=<n>` and `done=<n>`.
fn notify(args: &[String]) {
    let count = |name: &str| {
        let mut values = args.iter().filter_map(|arg| arg.strip_prefix(name)?.strip_prefix('='));
        values.next().and_then(|value| value.parse().ok()).unwrap_or(0)
    };
    let language = keep::read(&settings(), "").settings.language;
    if let Some(text) = keeper::note(language, count("waiting"), count("done"))
        && let Some(native) = Native::take()
    {
        native.notify(&text);
    }
}

/// The user has logged in: the keeper begins, for what is to be done at a time.
fn start_keeper() {
    let Some(native) = Native::take() else { return };
    let mut env = children(of);
    env.extend(from_shell());
    let (executable, program) = programs();
    let set = keep::read(&settings(), "").settings.background.keeper;
    Keeper::new(Processes::new(program, env), native, executable, set).start();
}

/// macOS starts this one itself when the user logs in. What it would start never hears that the user logs out
/// again, so the system opens the app in the usual way for that.
fn login() {
    let (executable, _) = programs();
    if let Some(bundle) = executable.ancestors().nth(3) {
        let mut open = Command::new("/usr/bin/open");
        let open = open
            .args(["-n", "-g", "-a"])
            .arg(bundle)
            .args(["--args", "--start-keeper"]);
        let _ = open.status();
    }
}
