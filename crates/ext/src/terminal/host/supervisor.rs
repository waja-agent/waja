//! The monitor never owns the PTY. Its loss cannot hang up a running
//! program. If the session process dies, only a verified prompt is restored.
//! No command or input is retained in the restart message.
use super::*;
use waja_util::child::terminal_service;

#[derive(Serialize, Deserialize)]
pub(super) struct Scope {
    chat: String,
    number: i64,
    policy: String,
    env: Vec<(String, String)>,
}
#[derive(Serialize, Deserialize)]
pub(super) struct Boot {
    pub id: String,
    pub resume: Option<Scope>,
}
#[derive(Default)]
pub(super) struct Watch(pub RefCell<String>);

pub(super) async fn read<T: serde::de::DeserializeOwned>(app: &App) -> Result<T> {
    let data = ui::read_line(app)
        .await?
        .ok_or_else(|| error("Missing private PTY bootstrap"))?;
    if data.len() > 4 * 1024 * 1024 {
        return Err(error("Oversized terminal bootstrap"));
    }
    Ok(serde_json::from_str(&data)?)
}
pub(super) async fn launch(app: &App, key: &str, chat: &str, number: i64) -> Result<()> {
    let scope = Scope {
        chat: chat.to_owned(),
        number,
        policy: policy(app),
        env: app.envs(),
    };
    let mut child = terminal_service(
        app.program(),
        app.home(),
        &app.cwd(),
        "--terminal-host",
        key,
        &serde_json::to_vec(&scope)?,
    )
    .await?;
    tokio::task::spawn_local(async move {
        let _ = child.wait().await;
    });
    Ok(())
}

pub async fn serve(app: &App, key: &str) -> Result<()> {
    let scope: Scope = read(app).await?;
    let addr = Address::new(app, &scope.chat, scope.number)?;
    if addr.key != key {
        return Err(error("Invalid terminal scope"));
    }
    let id = random_hex(16);
    // Stop on normal shutdown, cancellation, takeover or a crash loop.
    let mut failures = 0;
    loop {
        let started = Instant::now();
        let payload = serde_json::to_vec(&json!({"id":id,"resume":if failures==0{None}else{Some(&scope)}}))?;
        let mut session =
            terminal_service(app.program(), app.home(), &app.cwd(), "--pty-session", key, &payload).await?;
        if session.wait().await?.success() {
            return Ok(());
        }
        if started.elapsed() > Duration::from_secs(60) {
            failures = 0
        }
        failures += 1;
        if failures > 3 || addr.live()? || addr.dir.join("stop").exists() {
            return Ok(());
        }
        let Some(saved) = addr.read()? else { return Ok(()) };
        if saved.watch != id || saved.policy != scope.policy || saved.image.is_none() {
            return Ok(());
        }
        sleep(Duration::from_millis(50 * failures)).await;
    }
}

pub(super) async fn resume(app: &App, key: &str, scope: Scope, id: &str) -> Result<Option<Owner>> {
    let addr = Address::new(app, &scope.chat, scope.number)?;
    if addr.key != key || addr.dir.join("stop").exists() {
        return Ok(None);
    }
    let Some(state) = addr.read()? else { return Ok(None) };
    if state.watch != id || state.policy != scope.policy || state.number != scope.number {
        return Ok(None);
    }
    let mut owner = Owner {
        addr,
        state,
        unclaimed: None,
        retired: false,
        restored: false,
    };
    replace_env(app, scope.env);
    owner.restore_prompt(app).await?;
    Ok(Some(owner))
}
