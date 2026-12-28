//! QuickJS stays on its own thread. Even synchronous Bun metadata calls
//! cross the same channel and permission checks as asynchronous tools.
use super::*;
use rquickjs::{CatchResultExt, Context, Runtime};
use std::{cell::Cell, sync::mpsc};
use tokio::sync::{mpsc as events, oneshot};
use waja_util::time::thread_time;

pub(super) enum Event {
    Metadata(Vec<Value>, oneshot::Sender<Vec<Value>>),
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
                    let res = engine.run(&cell).map_err(|e| e.to_string());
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
    tx.send(Event::Metadata(calls, out)).map_err(|_| err("Cancelled"))?;
    rx.blocking_recv().map_err(|_| err("Cancelled"))
}

/// How long a program may compute in one stretch. That is the time of its thread and not that of the
/// clock, or a busy computer would stop programs that do no harm. A program cannot wait by itself: its
/// timers ask Waja, and the time in which it waits for an answer of Waja is not its own.
const STRETCH: Duration = Duration::from_secs(2);

struct Interpreter {
    ctx: Context,
    /// The time of the thread at which the stretch is over.
    deadline: Rc<Cell<Duration>>,
}

impl Interpreter {
    fn new(cancel: waja_util::Cancel, tx: Sender) -> Result<Self> {
        let rt = Runtime::new().map_err(err)?;
        rt.set_memory_limit(64 * 1024 * 1024);
        rt.set_max_stack_size(5 * 1024 * 1024);
        let deadline = Rc::new(Cell::new(thread_time() + STRETCH));
        let end = deadline.clone();
        rt.set_interrupt_handler(Some(Box::new(move || {
            thread_time() > end.get() || cancel.is_cancelled()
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
                let call: Option<Value> = serde_json::from_str(&s).ok();
                let search = call.as_ref().is_some_and(session::is_search);
                let reply = call
                    .and_then(|call| request(&tx, vec![call]).ok())
                    .and_then(|mut replies| replies.pop())
                    .unwrap_or_else(|| json!([false, "Interrupted"]));
                // a call begins a new stretch; searches are not counted as calls are, so they do not
                if !search {
                    budget.set(thread_time() + STRETCH);
                }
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
    fn run(&self, cell: &Value) -> Result<(Value, String)> {
        self.deadline.set(thread_time() + STRETCH);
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
        let output = self.poll()?;
        if let Some(failure) = output["failure"].as_str() {
            return Err(err(failure));
        }
        let requests = output["requests"].as_array().ok_or_else(|| err("Invalid tool queue"))?;
        // a limit that was not reached is of no use once the program is over
        if output["done"] == true && !requests.iter().all(session::is_sleep) {
            return Err(err("Await all tool calls before returning"));
        }
        if output["done"] != true && requests.is_empty() {
            return Err(err("Unresolved promise"));
        }
        Ok((output, self.state()?))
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `code` in an interpreter of its own. There a `URL` holds the thread for longer than a
    /// program may compute, as a computer does that has other work.
    fn run(code: &str) -> Result<Value> {
        let (tx, _events) = events::unbounded_channel();
        let engine = Interpreter::new(waja_util::Cancel::new(), tx)?;
        engine.ctx.with(|cx| {
            let slow = |request: String| {
                std::thread::sleep(Duration::from_millis(2200));
                url_parts(request)
            };
            let slow = rquickjs::Function::new(cx.clone(), slow).unwrap();
            cx.globals().set("__url", slow).unwrap();
        });
        let cell = json!({"id":"chat","runId":"run","catalog":[],"servers":[],"inputs":{},"code":code,
            "reset":false,"snapshot":false,"active":[],"answers":[],"resuming":false});
        Ok(engine.run(&cell)?.0["value"].take())
    }

    #[test]
    fn a_program_is_not_stopped_for_the_time_that_others_had_the_computer() {
        let code = "const path = new URL('https://a.test/b').pathname; let n = 0; for (let i = 0; i < 1000; i++) n++; path + n";
        assert_eq!(run(code).unwrap(), "/b1000");
    }

    #[test]
    fn a_program_that_computes_on_and_on_is_stopped() {
        let begun = Instant::now();
        assert!(run("for (;;) {}").is_err());
        assert!(begun.elapsed() >= Duration::from_secs(2));
        // Nor can it wait by itself, where the limit would never come: to wait it asks Waja.
        let told = run("Atomics").unwrap_err().to_string();
        assert!(told.contains("Unknown identifier"), "{told}");
    }
}
