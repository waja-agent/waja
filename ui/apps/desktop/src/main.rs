use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use waja_app::views::window;
use waja_desktop::log::Log;
use waja_desktop::overlay::{self, Files};
use waja_desktop::path::{USUAL, path, program};
use waja_desktop::process::{Processes, check};
use waja_desktop::{keep, tray};

/// What a program of the app gets of the environment, beside `PATH`. The rest may hold secrets.
const NAMES: [&str; 7] = ["HOME", "USER", "LOGNAME", "SHELL", "TMPDIR", "LANG", "WAJA_HOME"];
/// How long the shell of the user may take to tell its `PATH`.
const SHELL: Duration = Duration::from_secs(3);
/// What the system calls the app.
const ID: &str = "app.waja.mac";

fn main() {
    // the app takes no arguments, so they are for Rune, which draws a picture and opens nothing
    if std::env::args_os().len() > 1 {
        return rune::run(window::spec());
    }
    if !rune::single_instance(ID) {
        return; // the one that runs opens its window now
    }
    let of = |name: &str| std::env::var(name).ok();
    let env = NAMES.iter().filter_map(|name| Some((name.to_string(), of(name)?)));
    let env: Vec<(String, String)> = env.collect();
    let home = of("HOME").unwrap_or_default();
    let library = Path::new(&home).join("Library");
    let settings = library.join("Application Support/Waja/settings.json");
    let kept = keep::read(&settings, &format!("{home}/Waja"));
    let named = std::env::var_os("WAJA_PROGRAM").map(PathBuf::from);
    let program = program(&std::env::current_exe().unwrap_or_default(), named);
    let began = Instant::now();
    let clock = Box::new(move || began.elapsed().as_secs_f64());
    let has_home = !home.is_empty();
    let app = overlay::app(kept.settings, program.display().to_string(), home, clock);

    let handle = app.handle();
    let files = Files {
        settings,
        log: Log::new(library.join("Logs/Waja.log")),
        window: kept.window,
    };
    if has_home {
        overlay::files(&handle, files);
    }
    let _tray = tray::show(&handle); // it goes with this
    let shell = PathBuf::from(of("SHELL").unwrap_or_else(|| "/bin/zsh".into()));
    let begins = move || {
        if check(&program).is_err() {
            return overlay::broken(&handle);
        }
        overlay::stand(&handle); // the island is there while the shell of the user is asked
        let mut env = env;
        env.push(("PATH".into(), path(&shell, SHELL).unwrap_or_else(|| USUAL.into())));
        overlay::begin(&handle, Arc::new(Processes::new(program, env)));
    };
    let again = begins.clone();
    if thread::Builder::new().spawn(begins).is_err() {
        again();
    }
    app.run();
}
