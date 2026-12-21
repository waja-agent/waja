//! QuickJS stays on its own thread. Even synchronous Bun metadata calls
//! cross the same channel and permission checks as asynchronous tools.
use super::*;
use rquickjs::{CatchResultExt, Context, Runtime};
use std::{cell::Cell, sync::mpsc};
use tokio::sync::{mpsc as events, oneshot};

pub(super) enum Event {
    Calls(Vec<Value>, oneshot::Sender<Vec<Value>>),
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
        std::thread::Builder::new().name("waja-js".into()).spawn(move || {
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

fn request(tx: &Sender, calls: Vec<Value>) -> Result<Vec<Value>> {
    let (out, rx) = oneshot::channel();
    tx.send(Event::Calls(calls, out)).map_err(|_| err("Cancelled"))?;
    rx.blocking_recv().map_err(|_| err("Cancelled"))
}

struct Interpreter {
    ctx: Context,
    deadline: Rc<Cell<Instant>>,
}

impl Interpreter {
    fn new(cancel: waja_util::Cancel, tx: Sender) -> Result<Self> {
        let rt = Runtime::new().map_err(err)?;
        rt.set_memory_limit(32 * 1024 * 1024);
        rt.set_max_stack_size(512 * 1024);
        let deadline = Rc::new(Cell::new(Instant::now() + Duration::from_secs(2)));
        let end = deadline.clone();
        rt.set_interrupt_handler(Some(Box::new(move || {
            Instant::now() > end.get() || cancel.is_cancelled()
        })));
        let ctx = Context::full(&rt).map_err(err)?;
        let budget = deadline.clone();
        ctx.with(|cx| -> Result<()> {
            let sync = rquickjs::Function::new(cx.clone(), move |s: String| -> String {
                if s.len() > 65536 {
                    return r#"[false,"Synchronous request too large"]"#.into();
                }
                let reply = serde_json::from_str(&s)
                    .ok()
                    .and_then(|call| request(&tx, vec![call]).ok())
                    .and_then(|mut replies| replies.pop())
                    .unwrap_or_else(|| json!([false, "Interrupted"]));
                budget.set(Instant::now() + Duration::from_secs(2));
                reply.to_string()
            })
            .map_err(err)?;
            cx.globals().set("__wajaSync", sync).map_err(err)?;
            cx.eval::<(), _>(include_str!("../repl.js")).catch(&cx).map_err(err)
        })?;
        Ok(Self { ctx, deadline })
    }
    fn run(&self, cell: &Value, tx: &Sender) -> Result<(Value, String)> {
        self.deadline.set(Instant::now() + Duration::from_secs(2));
        // The complete envelope is data even when loaded from a saved chat.
        self.ctx.with(|cx| -> Result<()> {
            let init: rquickjs::Function = cx.eval("__waja.init").map_err(err)?;
            init.call::<_, ()>((cx.json_parse(cell.to_string()).map_err(err)?,))
                .catch(&cx)
                .map_err(err)
        })?;
        self.begin(cell["code"].as_str().ok_or_else(|| err("Missing program"))?)?;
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
                    self.ctx
                        .with(|cx| cx.eval::<String, _>("__waja.snapshot()").catch(&cx).map_err(err))?
                } else {
                    String::new()
                };
                return Ok((output, snapshot));
            }
            if requests.is_empty() {
                return Err(err("Unresolved promise"));
            }
            let answers = request(tx, requests.clone())?;
            self.deadline.set(Instant::now() + Duration::from_secs(2));
            self.ctx.with(|cx| -> Result<()> {
                let settle: rquickjs::Function = cx.eval("__waja.settle").map_err(err)?;
                for (r, pair) in requests.iter().zip(answers) {
                    let id = r["id"].as_u64().ok_or_else(|| err("Invalid id"))?;
                    let value = cx.json_parse(pair[1].to_string()).map_err(err)?;
                    settle
                        .call::<_, ()>((id, pair[0] == true, value))
                        .catch(&cx)
                        .map_err(err)?;
                }
                Ok(())
            })?;
        }
    }
    fn begin(&self, code: &str) -> Result<()> {
        self.ctx.with(|cx| {
            // A script with an explicit return must be parsed as a function body.
            // Retry parsing only on a syntax error, never rerun a failed program.
            match cx.eval_promise(code).catch(&cx) {
                Ok(p) => {
                    cx.globals().set("__wajaProgram", p).map_err(err)?;
                    cx.eval::<(), _>("__waja.track(__wajaProgram,true);delete globalThis.__wajaProgram")
                        .catch(&cx)
                        .map_err(err)
                }
                Err(rquickjs::CaughtError::Exception(e))
                    if e.message().as_deref() == Some("return not in a function") =>
                {
                    cx.eval::<(), _>(format!("__waja.track((async()=>{{\n{code}\n}})(),false)"))
                        .catch(&cx)
                        .map_err(err)
                }
                Err(e) => Err(err(e)),
            }
        })
    }
    fn poll(&self) -> Result<Value> {
        let text = self.ctx.with(|cx| {
            cx.drain_jobs().map_err(err)?;
            cx.eval::<String, _>("__waja.poll()").catch(&cx).map_err(err)
        })?;
        if text.len() > 1024 * 1024 {
            return Err(err("response exceeds 1 MiB"));
        }
        Ok(serde_json::from_str(&text)?)
    }
}
