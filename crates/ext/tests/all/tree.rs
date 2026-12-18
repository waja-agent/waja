//! Files and folders under the user's home, for the tests of what a project folder brings.

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;

use waja_core::{App, Setup};
use waja_ext::{commands, header};
use waja_util::Result;

/// Writes `text` to `relative` under the user's home, making the folders; the full path.
pub(crate) fn write(app: &App, relative: &str, text: &str) -> PathBuf {
    write_bytes(app, relative, text.as_bytes())
}

pub(crate) fn write_bytes(app: &App, relative: &str, bytes: &[u8]) -> PathBuf {
    let file = app.user_home().join(relative);
    fs::create_dir_all(file.parent().expect("a file has a folder")).expect("make the folders");
    fs::write(&file, bytes).expect("write the file");
    file
}

/// Makes `relative` under the user's home and moves the app's working directory there.
pub(crate) fn go(app: &App, relative: &str) -> PathBuf {
    let folder = app.user_home().join(relative);
    fs::create_dir_all(&folder).expect("make the folder");
    app.set_cwd(folder.clone());
    folder
}

/// The restarts a test saw, each as `<argv> <resume>`.
#[derive(Default)]
struct Restarts(RefCell<Vec<String>>);

/// A restart is noted and goes no further: no test may reach `posix::exec`.
pub(crate) fn restart_noted(setup: &mut Setup) -> Result<()> {
    setup.before(&commands::RESTART, 0, |app, call| {
        let seen = format!("{:?} {}", call.args.argv, call.args.resume);
        app.state::<Restarts>().0.borrow_mut().push(seen);
        call.result = Some(());
        Ok(())
    });
    Ok(())
}

pub(crate) fn restarts(app: &App) -> Vec<String> {
    app.state::<Restarts>().0.borrow().clone()
}

/// What the header of a session writes, line by line, as it is now.
pub(crate) fn header_lines(app: &App) -> Vec<String> {
    let mut lines = vec![format!("Waja {}\n", header::version(app))];
    for (key, value) in header::rows(app).expect("the rows") {
        lines.push(format!("{key:<8} {value}\n"));
    }
    lines
}
