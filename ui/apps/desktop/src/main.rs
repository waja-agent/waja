use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use waja_app::views::window;
use waja_desktop::log::Log;
use waja_desktop::overlay::{self, Files};
use waja_desktop::path::{USUAL, children, path, program};
use waja_desktop::process::{Processes, check};
use waja_desktop::{keep, tray};

/// How long `waja` may take to start for the first time.
const CHECK: Duration = Duration::from_secs(30);
/// How long the shell of the user may take to tell its `PATH`.
const SHELL: Duration = Duration::from_secs(3);
/// What the system calls the app.
const ID: &str = "app.waja.mac";

fn main() {
    // Debug builds accept Rune snapshot arguments.
    if cfg!(debug_assertions) && std::env::args_os().len() > 1 {
        return rune::run(window::spec());
    }
    if !rune::single_instance(ID) {
        return; // the one that runs opens its window now
    }
    let of = |name: &str| std::env::var(name).ok();
    let mut env = children(of);
    if cfg!(target_os = "macos") && of("WAJA_BROWSER_FD").is_some() {
        env.push(("WAJA_APP_BROWSER".into(), "1".into()));
    }
    let home = of("HOME").unwrap_or_default();
    let library = Path::new(&home).join("Library");
    let settings = library.join("Application Support/Waja/settings.json");
    let kept = keep::read(&settings, &format!("{home}/Waja"));
    let named = std::env::var_os("WAJA_PROGRAM").map(PathBuf::from);
    let executable = std::env::current_exe().unwrap_or_default();
    let program = program(&executable, named);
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
    let shell = PathBuf::from(of("SHELL").unwrap_or_else(|| "/bin/zsh".into()));
    let started = handle.clone();
    let updated = std::env::args_os().nth(1).is_some_and(|a| a == "--waja-updated");
    let begins = move || {
        if let Err(why) = check(&program, CHECK) {
            return overlay::unfit(&started, why);
        }
        overlay::stand(&started); // the island is there while the shell of the user is asked
        let mut env = env;
        env.push(("PATH".into(), path(&shell, SHELL).unwrap_or_else(|| USUAL.into())));
        overlay::begin(&started, Arc::new(Processes::new(program, env)));
        if updated {
            overlay::window(&started);
        }
    };
    let start = move || {
        if thread::Builder::new().spawn(begins.clone()).is_err() {
            begins.clone()();
        }
    };
    overlay::start(&handle, Box::new(start));
    app.run();
}
