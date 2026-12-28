//! A short-lived worker for a single approved, non-interactive host call.
//! The client sends the request once over stdin. A ticket binds the exact
//! arguments and working directory to a durable call in an existing chat.
use super::*;
use crate::{gate, terminal};
use receipt::Receipt;
use std::cell::Cell;

#[derive(Default)]
struct Enabled(Cell<bool>);
pub(crate) fn enabled(app: &App) -> bool {
    app.state::<Enabled>().0.get()
}
pub fn enable(app: &App) {
    app.state::<Enabled>().0.set(true)
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Request {
    // A revoked ticket cannot be claimed by a delayed worker after a retry.
    nonce: String,
    receipt: Receipt,
    args: Settings,
    cwd: PathBuf,
    env: Vec<(String, String)>,
    started: Vec<(String, String)>,
    user_home: PathBuf,
}

pub(in crate::tools) async fn dispatch(app: &App, name: &str, args: &Settings) -> Result<Option<ToolResult>> {
    let Some(receipt) = receipt::current().filter(|r| r.tool == name && enabled(app)) else {
        return Ok(None);
    };
    match name {
        "terminal" if terminal::standalone(app, args) => {
            if let Some(reason) = gate::moved(Some(app.cwd())) {
                return Ok(Some(ToolResult::blocked(reason)));
            }
        }
        "fetch" => {}
        "websearch" => integrations::admit_elsewhere(app, name, args)?,
        "mcp" if !integrations::stays(app, args)? => integrations::admit_elsewhere(app, name, args)?,
        _ => return Ok(None),
    }
    let request = serde_json::to_string(&Request {
        nonce: waja_util::id::random_hex(16),
        receipt: receipt.clone(),
        args: args.clone(),
        cwd: app.cwd().canonicalize()?,
        env: if name == "fetch" { vec![] } else { app.envs() },
        started: if matches!(name, "mcp" | "websearch") {
            app.started_env()
        } else {
            vec![]
        },
        user_home: app.user_home().into(),
    })?;
    if request.len() > CHECKPOINT_LIMIT {
        return Err(err("Worker request too large"));
    }
    let cancel = kernel::cancel(app);
    if cancel.is_cancelled() {
        return Err(Error::Interrupted { partial: None });
    }
    receipt.prepare(app, &request)?;
    let cwd = app.cwd();
    let status = tokio::select! {
        r=waja_util::child::run_job(app.program(),app.home(),&cwd,request.as_bytes())=>r,
        _=cancel.cancelled()=>{
            receipt.deliver(app,json!([false,"Cancelled"]))?;
            return Err(Error::Interrupted{partial:None})
        }
    };
    if status.is_err() {
        receipt::disconnected();
    }
    let Some(answer) = receipt.recover(app, None).await? else {
        status?;
        return Err(err("Worker exited before claiming the external call"));
    };
    if answer[0] != true {
        return Err(err(answer[1].as_str().unwrap_or("External operation failed")));
    }
    let mut said = answer[1].clone();
    let text = match name {
        "terminal" => said.as_str().unwrap_or_default().to_owned(),
        "mcp" => {
            integrations::told(app, args, &mut said)?;
            said.to_string()
        }
        _ => said.to_string(),
    };
    Ok(Some(ToolResult::text(text)))
}

async fn run(app: &App, tool: &str, args: Settings) -> Result<Value> {
    let output = match tool {
        "terminal" => terminal::job_command(app, args).await?,
        "fetch" => integrations::fetch(app, args).await?,
        "websearch" => integrations::search(app, args).await?,
        "mcp" => integrations::mcp(app, args).await?,
        _ => return Err(err("Unsupported external call")),
    };
    if output.ok != Some(true) {
        return Err(err(output.text));
    }
    if tool == "terminal" {
        Ok(Value::String(output.text))
    } else {
        Ok(serde_json::from_str(&output.text)?)
    }
}

/// Private CLI entry point. There is no socket or command argument accepting
/// shell text, and an already claimed ticket can never start another process.
pub async fn serve(root: &App) -> Result<()> {
    let input = waja_core::ui::read_line(root)
        .await?
        .ok_or_else(|| err("Missing job request"))?;
    if input.len() > CHECKPOINT_LIMIT {
        return Err(err("Worker request too large"));
    }
    let Request {
        nonce: _,
        receipt,
        mut args,
        cwd,
        env,
        started,
        user_home,
    } = serde_json::from_str(&input)?;
    if cwd != root.cwd().canonicalize()? {
        return Err(err("Workspace changed before dispatch"));
    }
    let app = App::new(waja_core::Boot {
        home: root.home().into(),
        user_home,
        cwd,
        env: started.into_iter().collect(),
        argv: vec![],
        program: root.program().into(),
        version: root.version(),
        stdin: root.stdin(),
        stdout: root.stdout(),
        stderr: root.stderr(),
        clock: {
            let app = root.rc();
            Rc::new(move || app.now())
        },
        interrupts: None,
    });
    for (name, _) in app.started_env() {
        app.set_env(&name, None)
    }
    for (name, value) in env {
        app.set_env(&name, Some(&value))
    }
    llm::set_transport(&app, llm::transport(root)?);
    llm::set_web_transport(&app, llm::web_transport(root)?);
    let _guard = receipt.claim_for(&app, Some(&input))?;
    if receipt.tool == "fetch" {
        receipt.prepare_fetch(&app, &mut args)?;
    }
    let outstanding = Rc::new(Cell::new(false));
    let work = async {
        let call = receipt::ACTIVE.scope(receipt.clone(), run(&app, &receipt.tool, args));
        let future = receipt::IN_FLIGHT.scope(outstanding.clone(), call);
        if receipt.tool == "terminal" {
            terminal::JOB_INFO.scope(receipt.shell_evidence(&app)?, future).await
        } else {
            future.await
        }
    };
    tokio::pin!(work);
    let timeout = tokio::time::sleep(Duration::from_secs(600));
    tokio::pin!(timeout);
    let result = loop {
        tokio::select! {
            outcome=&mut work=>break outcome,
            _=&mut timeout=>break Err(err("External call timed out. Check its effects before retrying.")),
            _=tokio::time::sleep(Duration::from_millis(100))=>{
                if !receipt.running(&app){return Ok(())}
            }
        }
    };
    if receipt.running(&app) {
        // Failure to receive a reply is not a negative acknowledgement
        // from the remote service. Leave Started for the independent lookup.
        if result.is_err() && outstanding.get() && receipt.has_lookup(&app) {
            return Err(err("External result unavailable. Check the saved job with wait."));
        }
        let value = match result {
            Ok(v) => json!([true, v]),
            Err(e) => json!([false, e.to_string()]),
        };
        if receipt.deliver(&app, value).is_err() {
            receipt.deliver(
                &app,
                json!([
                    false,
                    "Operation ended but its result cannot be stored. Verify before retrying."
                ]),
            )?;
        }
    }
    Ok(())
}
