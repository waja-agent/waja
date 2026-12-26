use crate::error::{Error, Result};
use futures_util::StreamExt;
use futures_util::stream::LocalBoxStream;
use rustix::io::Errno;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
use tokio::signal::unix::{SignalKind, signal};

/// Command for `exec`: program, args, cwd, and exactly the given environment (nothing inherited).
fn prepared(program: &Path, args: &[String], env: &[(String, String)], cwd: &Path) -> Command {
    let mut command = Command::new(program);
    command.args(args).current_dir(cwd).env_clear();
    for (key, value) in env {
        command.env(key, value);
    }
    command
}

/// Change to `cwd` and replace this process, with its environment replaced by `env`. `args` are
/// the arguments after the program name: the call supplies `argv[0]`. Returns only on failure.
pub fn exec(program: &Path, args: &[String], env: &[(String, String)], cwd: &Path) -> Error {
    Error::Io(prepared(program, args, env, cwd).exec())
}

/// One item per SIGINT. Must be called inside a tokio runtime.
pub fn interrupts() -> Result<LocalBoxStream<'static, ()>> {
    let sigint = signal(SignalKind::interrupt())?;
    let stream = futures_util::stream::unfold(sigint, |mut sig| async move { sig.recv().await.map(|()| ((), sig)) });
    Ok(stream.boxed_local())
}

/// An item when a SIGTERM or a SIGHUP came, neither of which ends the process any more: it is asked to
/// end and does it itself. Several that come at once may be one item. Must be called inside a tokio runtime.
pub fn endings() -> Result<LocalBoxStream<'static, ()>> {
    let both = (signal(SignalKind::terminate())?, signal(SignalKind::hangup())?);
    let stream = futures_util::stream::unfold(both, |(mut term, mut hup)| async move {
        let told = tokio::select! {
            told = term.recv() => told,
            told = hup.recv() => told,
        };
        told.map(|()| ((), (term, hup)))
    });
    Ok(stream.boxed_local())
}

pub fn stdin_is_tty() -> bool {
    rustix::termios::isatty(rustix::stdio::stdin())
}

pub fn stdout_is_tty() -> bool {
    rustix::termios::isatty(rustix::stdio::stdout())
}

pub fn stderr_is_tty() -> bool {
    rustix::termios::isatty(rustix::stdio::stderr())
}

/// Blocking read of one line from fd 0, byte by byte so nothing past the
/// newline is consumed. The newline is not returned. `None` = EOF with no bytes.
pub fn read_stdin_line() -> std::io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match rustix::io::read(rustix::stdio::stdin(), &mut byte) {
            Ok(0) => return Ok(if line.is_empty() { None } else { Some(line) }),
            Ok(_) if byte[0] == b'\n' => return Ok(Some(line)),
            Ok(_) => line.push(byte[0]),
            Err(Errno::INTR) => continue,
            Err(e) => return Err(e.into()),
        }
    }
}

/// The owner of the private runtime directory and both local socket peers.
pub fn effective_uid() -> u32 {
    rustix::process::geteuid().as_raw()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_environment_is_replaced_not_extended() {
        let env = [("WAJA_T".to_string(), "1".to_string())];
        let out = prepared(Path::new("/usr/bin/env"), &[], &env, Path::new("/"))
            .output()
            .unwrap();
        assert_eq!(String::from_utf8(out.stdout).unwrap(), "WAJA_T=1\n");
    }

    #[tokio::test]
    async fn an_end_that_is_asked_for_is_told_and_does_not_end_the_process() {
        let mut endings = endings().unwrap();
        let me = rustix::process::getpid();
        for signal in [rustix::process::Signal::TERM, rustix::process::Signal::HUP] {
            rustix::process::kill_process(me, signal).unwrap();
            let told = tokio::time::timeout(std::time::Duration::from_secs(5), endings.next()).await;
            assert_eq!(told, Ok(Some(())), "{signal:?}");
        }
    }
}
