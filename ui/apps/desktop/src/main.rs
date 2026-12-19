use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use waja_app::shell::Settings;
use waja_app::views::window;
use waja_desktop::overlay;
use waja_desktop::path::{USUAL, path, waja};
use waja_desktop::process::Processes;

/// What a program of the app gets of the environment, beside `PATH`. The rest may hold secrets.
const NAMES: [&str; 7] = ["HOME", "USER", "LOGNAME", "SHELL", "TMPDIR", "LANG", "WAJA_HOME"];
/// How long the shell of the user may take to tell its `PATH`.
const SHELL: Duration = Duration::from_secs(3);

fn main() {
    // the app takes no arguments, so they are for Rune, which draws a picture and opens nothing
    if std::env::args_os().len() > 1 {
        return rune::run(window::spec());
    }
    let of = |name: &str| std::env::var(name).ok();
    let env = NAMES.iter().filter_map(|name| Some((name.to_string(), of(name)?)));
    let env: Vec<(String, String)> = env.collect();
    let home = of("HOME").unwrap_or_default();
    let settings = Settings {
        folder: format!("{home}/Waja"),
        every: false,
        made: false,
    };
    let program = waja(&std::env::current_exe().unwrap_or_default());
    let began = Instant::now();
    let clock = Box::new(move || began.elapsed().as_secs_f64());
    let app = overlay::app(settings, program.display().to_string(), home, clock);

    let handle = app.handle();
    let begin = move |path: String| {
        let mut env = env.clone();
        env.push(("PATH".into(), path));
        overlay::begin(&handle, Arc::new(Processes::new(program.clone(), env)));
    };
    // the island is there while the shell of the user is asked
    let shell = PathBuf::from(of("SHELL").unwrap_or_else(|| "/bin/zsh".into()));
    let told = begin.clone();
    let asks = move || told(path(Path::new(&shell), SHELL).unwrap_or_else(|| USUAL.into()));
    if thread::Builder::new().spawn(asks).is_err() {
        begin(USUAL.into());
    }
    app.run();
}
