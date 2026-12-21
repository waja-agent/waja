//! A supervised line-oriented subprocess. Never inherit a terminal or a different environment.
use crate::{Error, Result};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdout, Command};

pub struct Pipe {
    child: Child,
    lines: Lines<BufReader<ChildStdout>>,
}

impl Pipe {
    pub fn spawn(program: &Path, cwd: &Path, env: Vec<(String, String)>, args: &[String]) -> Result<Self> {
        let mut child = Command::new(program)
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .envs(env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let lines = BufReader::new(child.stdout.take().expect("piped stdout")).lines();
        Ok(Self { child, lines })
    }

    pub async fn write(&mut self, line: String) -> Result<()> {
        let input = self.child.stdin.as_mut().expect("piped stdin");
        input.write_all(line.as_bytes()).await?;
        input.write_all(b"\n").await?;
        Ok(())
    }

    /// For dedicated JSON-RPC pipes. Discard the pipe after an incomplete or oversized frame.
    pub async fn frame(&mut self, limit: usize) -> Result<String> {
        let mut text = String::new();
        self.lines.get_mut().take(limit as u64 + 1).read_line(&mut text).await?;
        if text.len() > limit || !text.ends_with('\n') {
            return Err(Error::Runtime("Invalid or incomplete subprocess frame".into()));
        }
        Ok(text)
    }

    pub async fn read(&mut self) -> Result<String> {
        self.lines
            .next_line()
            .await?
            .ok_or_else(|| Error::Runtime("Worker exited without completing its task".into()))
    }

    /// EOF interrupts the peer's active turn. Give it time to shut its own tools down.
    pub async fn close(mut self) -> Result<()> {
        drop(self.child.stdin.take());
        if tokio::time::timeout(Duration::from_secs(3), self.child.wait())
            .await
            .is_err()
        {
            self.child.kill().await?;
        }
        Ok(())
    }
}

/// Start a home-scoped service independently of this terminal and its signals.
/// Reap it if this client outlives it. No client credentials are inherited.
pub fn start_mcp_host(program: &Path, home: &Path) -> Result<()> {
    start_service(program, home, home, &["--mcp-pool-host"])
}

/// A monitor and the PTY process have separate lifetimes. Send bootstrap
/// information through a private pipe, never environment or argv.
pub async fn terminal_service(
    program: &Path,
    home: &Path,
    cwd: &Path,
    role: &str,
    scope: &str,
    data: &[u8],
) -> Result<Child> {
    let mut child = Command::new(program)
        .args([role, scope])
        .current_dir(cwd)
        .process_group(0)
        .env_clear()
        .env("WAJA_HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(false)
        .spawn()?;
    let mut input = child.stdin.take().expect("piped input");
    input.write_all(data).await?;
    input.write_all(b"\n").await?;
    Ok(child)
}

fn start_service(program: &Path, home: &Path, cwd: &Path, args: &[&str]) -> Result<()> {
    let mut child = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .process_group(0)
        .env_clear()
        .env("WAJA_HOME", home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    tokio::task::spawn_local(async move {
        let _ = child.wait().await;
    });
    Ok(())
}

/// The request is delivered over an inherited pipe, never argv or a file.
/// Closing the CLI does not signal the worker. Its lifetime is bounded by
/// its job receipt, and an explicit cancellation removes that receipt.
pub async fn run_job(program: &Path, home: &Path, cwd: &Path, request: &[u8]) -> Result<()> {
    let mut child = Command::new(program)
        .arg("--job-call")
        .process_group(0)
        .current_dir(cwd)
        .env_clear()
        .env("WAJA_HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().expect("piped input");
    let reaper = tokio::task::spawn_local(async move { child.wait().await });
    input.write_all(request).await?;
    drop(input);
    let status = reaper
        .await
        .map_err(|_| Error::Runtime("Job worker stopped".into()))??;
    if !status.success() {
        return Err(Error::Runtime("Job worker stopped before delivering a result".into()));
    }
    Ok(())
}
