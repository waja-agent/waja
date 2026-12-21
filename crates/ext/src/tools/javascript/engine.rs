//! QuickJS stays on its own thread. Even synchronous Bun metadata calls
//! cross the same channel and permission checks as asynchronous tools.
use super::*;
use rquickjs::{CatchResultExt, Context, Runtime};
use std::{cell::Cell, sync::mpsc};
use tokio::sync::{mpsc as events, oneshot};

pub(super) enum Event {
    Calls(Vec<Value>, Option<String>, oneshot::Sender<Vec<Value>>),
    Done(std::result::Result<(Value, String), String>),
}
type Sender = events::UnboundedSender<Event>;

pub(super) struct Engine {
    requests: mpsc::Sender<Value>,
    pub events: events::UnboundedReceiver<Event>,
    stop: waja_util::Cancel,
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop.cancel()
    }
}
impl Engine {
    pub fn new() -> Result<Self> {
        let (requests, rx) = mpsc::channel();
        let (tx, events) = events::unbounded_channel();
        let stop = waja_util::Cancel::new();
        let cancel = stop.clone();
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .name("waja-js".into())
            .spawn(move || {
                let engine = match Interpreter::new(cancel, tx.clone()) {
                    Ok(engine) => engine,
                    Err(e) => {
                        let _ = tx.send(Event::Done(Err(e.to_string())));
                        return;
                    }
                };
                for cell in rx {
                    let res = engine.run(&cell, &tx).map_err(|e| e.to_string());
                    if tx.send(Event::Done(res)).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self { requests, events, stop })
    }
    pub fn start(&self, cell: &Value) -> Result<()> {
        self.requests.send(cell.clone()).map_err(|_| err("Interpreter stopped"))
    }
}

fn request(tx: &Sender, calls: Vec<Value>, state: Option<String>) -> Result<Vec<Value>> {
    let (out, rx) = oneshot::channel();
    tx.send(Event::Calls(calls, state, out)).map_err(|_| err("Cancelled"))?;
    rx.blocking_recv().map_err(|_| err("Cancelled"))
}

struct Interpreter {
    ctx: Context,
    deadline: Rc<Cell<Instant>>,
}

impl Interpreter {
    fn new(cancel: waja_util::Cancel, tx: Sender) -> Result<Self> {
        let rt = Runtime::new().map_err(err)?;
        rt.set_memory_limit(64 * 1024 * 1024);
        rt.set_max_stack_size(5 * 1024 * 1024);
        let deadline = Rc::new(Cell::new(Instant::now() + Duration::from_secs(2)));
        let end = deadline.clone();
        rt.set_interrupt_handler(Some(Box::new(move || {
            Instant::now() > end.get() || cancel.is_cancelled()
        })));
        let ctx = Context::full(&rt).map_err(err)?;
        let budget = deadline.clone();
        ctx.with(|cx| -> Result<()> {
            cx.globals()
                .set("__url", rquickjs::Function::new(cx.clone(), url_parts).map_err(err)?)
                .map_err(err)?;
            let sync = rquickjs::Function::new(cx.clone(), move |s: String| -> String {
                if s.len() > 65536 {
                    return r#"[false,"Synchronous request too large"]"#.into();
                }
                let reply = serde_json::from_str(&s)
                    .ok()
                    .and_then(|call| request(&tx, vec![call], None).ok())
                    .and_then(|mut replies| replies.pop())
                    .unwrap_or_else(|| json!([false, "Interrupted"]));
                budget.set(Instant::now() + Duration::from_secs(2));
                reply.to_string()
            })
            .map_err(err)?;
            cx.globals().set("__wajaSync", sync).map_err(err)?;
            let random =
                rquickjs::Function::new(cx.clone(), |n: usize| waja_util::id::random_hex(n.min(65536))).map_err(err)?;
            cx.globals().set("__random", random).map_err(err)?;
            for script in [
                include_str!("platform.js"),
                include_str!("../../../vendor/codemode/bundle.js"),
                include_str!("bridge.js"),
            ] {
                cx.eval::<(), _>(script).catch(&cx).map_err(err)?;
            }
            Ok(())
        })?;
        Ok(Self { ctx, deadline })
    }
    fn run(&self, cell: &Value, tx: &Sender) -> Result<(Value, String)> {
        self.deadline.set(Instant::now() + Duration::from_secs(2));
        // The complete envelope is data even when loaded from a saved chat.
        self.ctx.with(|cx| -> Result<()> {
            let init: rquickjs::Function = cx.eval("__waja.init").map_err(err)?;
            init.call::<_, ()>((
                cx.json_parse(cell.to_string()).map_err(err)?,
                include_str!("../repl.js"),
            ))
            .catch(&cx)
            .map_err(err)
        })?;
        loop {
            let mut output = self.poll()?;
            if let Some(failure) = output["failure"].as_str() {
                return Err(err(failure));
            }
            let requests = output["requests"].take();
            let requests = requests.as_array().ok_or_else(|| err("Invalid tool queue"))?;
            if output["done"] == true {
                if !requests.is_empty() {
                    return Err(err("await all tool calls before returning"));
                }
                let snapshot = if cell["snapshot"] == true {
                    self.state()?
                } else {
                    String::new()
                };
                return Ok((output, snapshot));
            }
            if requests.is_empty() {
                return Err(err("Unresolved promise"));
            }
            let state = if cell["durable"] == true {
                Some(self.state()?)
            } else {
                None
            };
            let answers = request(tx, requests.clone(), state)?;
            self.deadline.set(Instant::now() + Duration::from_secs(2));
            self.ctx.with(|cx| -> Result<()> {
                let settle: rquickjs::Function = cx.eval("__waja.settle").map_err(err)?;
                settle
                    .call::<_, ()>((cx.json_parse(serde_json::to_string(&answers)?).map_err(err)?,))
                    .catch(&cx)
                    .map_err(err)
            })?;
        }
    }
    fn state(&self) -> Result<String> {
        self.ctx
            .with(|cx| cx.eval::<String, _>("__waja.state()").catch(&cx).map_err(err))
    }
    fn poll(&self) -> Result<Value> {
        let text = self.ctx.with(|cx| {
            cx.drain_jobs().map_err(err)?;
            cx.eval::<(), _>("__waja.checkpoint()").catch(&cx).map_err(err)?;
            cx.drain_jobs().map_err(err)?;
            cx.eval::<String, _>("__waja.poll()").catch(&cx).map_err(err)
        })?;
        if text.len() > 1024 * 1024 {
            return Err(err("response exceeds 1 MiB"));
        }
        Ok(serde_json::from_str(&text)?)
    }
}

/// Only WHATWG URL parsing/serialization crosses the VM boundary here.
/// The fetch tool independently checks allowed origins and permissions.
fn url_parts(request: String) -> Option<String> {
    let [href, base, key, value]: [String; 4] = serde_json::from_str(&request).ok()?;
    let parse = |s: &str| reqwest::Url::parse(s).ok();
    let mut url = if base.is_empty() {
        parse(&href)?
    } else {
        parse(&base)?.join(&href).ok()?
    };
    match key.as_str() {
        "" => {}
        "href" => url = parse(&value)?,
        "protocol" => url.set_scheme(value.trim_end_matches(':')).ok()?,
        "username" => url.set_username(&value).ok()?,
        "password" => url.set_password(Some(&value)).ok()?,
        "hostname" => url.set_host(Some(&value)).ok()?,
        "host" => {
            let host = parse(&format!("{}://{}/", url.scheme(), value))?;
            url.set_host(host.host_str()).ok()?;
            url.set_port(host.port()).ok()?;
        }
        "port" => url
            .set_port(if value.is_empty() {
                None
            } else {
                Some(value.parse().ok()?)
            })
            .ok()?,
        "pathname" => url.set_path(&value),
        "search" => url.set_query((!value.is_empty()).then_some(value.strip_prefix('?').unwrap_or(&value))),
        "hash" => url.set_fragment((!value.is_empty()).then_some(value.strip_prefix('#').unwrap_or(&value))),
        _ => return None,
    }
    let host = url.host_str().unwrap_or_default();
    let port = url.port().map(|v| v.to_string()).unwrap_or_default();
    Some(
        json!({
            "href":url.as_str(),"origin":url.origin().ascii_serialization(),"protocol":format!("{}:",url.scheme()),
            "username":url.username(),"password":url.password().unwrap_or_default(),
            "hostname":host,"host":if port.is_empty(){host.to_owned()}else{format!("{host}:{port}")},
            "port":port,"pathname":url.path(),
            "search":url.query().filter(|s|!s.is_empty()).map(|s|format!("?{s}")).unwrap_or_default(),
            "hash":url.fragment().filter(|s|!s.is_empty()).map(|s|format!("#{s}")).unwrap_or_default()
        })
        .to_string(),
    )
}
