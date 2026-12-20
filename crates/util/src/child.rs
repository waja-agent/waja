//! A supervised line-oriented subprocess. Never inherit a terminal or a different environment.
use crate::{Error, Result};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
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
