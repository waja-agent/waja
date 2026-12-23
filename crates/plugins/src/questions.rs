//! The questions of [`front`](crate::front): what the gate asks for goes to the front end and waits
//! for its answer. Every question is told as closed once, whatever ended it.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use serde_json::{Value, json};
use tokio::sync::{Notify, oneshot};
use waja_core::hooks::Setup;
use waja_core::{App, kernel};
use waja_ext::{
    gate,
    tools::{self, Tool, ToolResult},
};
use waja_protocol::{Choice, Selection};

struct Pending {
    id: u64,
    prompt: Choice,
    send: oneshot::Sender<Selection>,
}
use waja_protocol::{Allow, Ask, FromWaja, Reason, Reply};
use waja_util::{Error, Result};

use crate::front::{LAST, serving, tell};

#[derive(Default)]
struct State {
    /// The number of the last question. It outlives the front end: no number is used twice.
    last: Cell<u64>,
    decision: RefCell<Option<Pending>>,
    /// Tells the calls that wait for the user that the question before them is closed.
    closed: Notify,
    /// The questions that are open, by number, with the way to the call that waits.
    open: RefCell<BTreeMap<u64, oneshot::Sender<Allow>>>,
    /// Whether serving ends: nobody is asked any more.
    over: Cell<bool>,
}

pub(crate) fn pending(app: &App) -> bool {
    let state = app.state::<State>();
    state.over.get() || state.decision.borrow().is_some() || !state.open.borrow().is_empty()
}

/// Closes its question when the call waits no longer, if nothing else did.
struct Waiting(Rc<App>, u64);

impl Drop for Waiting {
    fn drop(&mut self) {
        close(&self.0, self.1, Allow::No);
        finish(&self.0, self.1);
    }
}

pub(crate) fn setup(setup: &mut Setup) {
    setup.after(&tools::LIST_TOOLS, 900, |app, call| {
        if terminal_form(app)
            && kernel::in_turn()
            && gate::can_prompt(app)
            && let Some(list) = &mut call.result
            && !list.iter().any(|t| t.name == "ask_user")
        {
            list.push(tool());
        }
        Ok(())
    });
    setup.after(&waja_core::commands::LIST_COMMANDS, 0, |app, call| {
        if terminal_form(app)
            && let Some(list) = &mut call.result
        {
            list.insert(
                "reply".into(),
                waja_core::commands::Command {
                    name: "reply",
                    description: "Reply to a pending choice with numbers, text or skip",
                    aliases: &[],
                    options: &[],
                    run: |app, args| {
                        Box::pin(async move {
                            let id = app
                                .state::<State>()
                                .decision
                                .borrow()
                                .as_ref()
                                .map(|p| p.id)
                                .ok_or_else(|| Error::Runtime("No pending choice".into()))?;
                            choose(app, id, selection(&args))
                        })
                    },
                },
            );
        }
        Ok(())
    });
    setup.after(&tools::TITLE, 0, |_, call| {
        if call.args.0 == "ask_user"
            && let Some(Value::String(q)) = call.args.1.get("question")
        {
            call.result = Some(q.clone());
        }
        Ok(())
    });
    // behind the hooks that answer in the user's place
    setup.before_async(&gate::ASK, LAST, |app, call| {
        Box::pin(async move {
            if serving(app) && call.result.is_none() && call.error.is_none() {
                call.result = Some(ask(app, &call.args).await);
            }
            Ok(())
        })
    });
}

/// Asks the front end and waits for its answer.
async fn ask(app: &App, question: &gate::Question) -> gate::Allow {
    let question = Ask {
        id: 0,
        step: question.step,
        tool: question.tool.clone(),
        args: question.args.clone(),
        cwd: question.cwd.display().to_string(),
        reason: match question.reason {
            gate::Reason::Change => Reason::Change,
            gate::Reason::Secret => Reason::Secret,
            gate::Reason::Critical => Reason::Critical,
            gate::Reason::External => Reason::External,
            gate::Reason::Review => Reason::Review,
            gate::Reason::ProjectScript => Reason::ProjectScript,
            gate::Reason::Input => Reason::Input,
            gate::Reason::Every => Reason::Every,
        },
        member: None,
    };
    match forward(app, question).await {
        Allow::Once => gate::Allow::Once,
        Allow::Turn => gate::Allow::Turn,
        Allow::No => gate::Allow::No,
    }
}

/// Allocate a new parent ID even when two workers both ask question 1.
pub(crate) async fn forward(app: &App, mut question: Ask) -> Allow {
    let state = app.state::<State>();
    if state.over.get() || !serving(app) {
        return Allow::No;
    }
    let id = state.last.get() + 1;
    question.id = id;
    state.last.set(id);
    let (answer, answered) = oneshot::channel();
    state.open.borrow_mut().insert(id, answer);
    let _waiting = Waiting(app.rc(), id);
    tell(app, || FromWaja::Ask(question));
    answered.await.unwrap_or(Allow::No)
}

/// Closes a question: the front end is told first, then the call goes on. Says whether it was open.
fn close(app: &App, id: u64, allow: Allow) -> bool {
    let answer = app.state::<State>().open.borrow_mut().remove(&id);
    let Some(answer) = answer else { return false };
    tell(app, || FromWaja::Asked { id, allow });
    let _ = answer.send(allow); // the call may have been dropped
    true
}

fn close_all(app: &App) {
    let id = app.state::<State>().decision.borrow().as_ref().map(|q| q.id);
    if let Some(id) = id {
        finish(app, id);
    }
    let open: Vec<u64> = app.state::<State>().open.borrow().keys().copied().collect();
    for id in open {
        close(app, id, Allow::No);
    }
}

/// The front end answers a question.
pub(crate) fn answer(app: &App, id: u64, allow: Allow) -> Result<()> {
    if kernel::cancel(app).is_cancelled() {
        close_all(app); // the turn was stopped, though the calls have not heard of it yet
    }
    if !close(app, id, allow) {
        return Err(Error::Runtime(format!("No question {id} is open")));
    }
    Ok(())
}

/// A front end is served from now on: it is asked.
pub(crate) fn begin(app: &App) {
    app.state::<State>().over.set(false);
}

/// Serving ends: the answer to all that is open is no, and to all that is asked from now on.
pub(crate) fn end(app: &App) {
    app.state::<State>().over.set(true);
    close_all(app);
}

fn finish(app: &App, id: u64) -> Option<Pending> {
    let pending = app.state::<State>().decision.borrow_mut().take_if(|q| q.id == id)?;
    app.state::<State>().closed.notify_waiters();
    tell(app, || FromWaja::Chosen { id });
    Some(pending)
}

pub(crate) fn choose(app: &App, id: u64, reply: Selection) -> Result<()> {
    if kernel::cancel(app).is_cancelled() {
        close_all(app);
    }
    let valid = app
        .state::<State>()
        .decision
        .borrow()
        .as_ref()
        .is_some_and(|q| q.id == id && q.prompt.valid(&reply));
    if !valid {
        return Err(Error::Runtime(format!(
            "No matching question or invalid selection for {id}"
        )));
    }
    if let Some(pending) = finish(app, id) {
        let _ = pending.send.send(reply);
    }
    Ok(())
}

/// How the arguments look, for a model that wrote others.
const LOOKS: &str = r#"{"question":"…","multiple":false,"options":[{"label":"…","description":"…","recommended":false},{"label":"…","description":"…","recommended":false}]}"#;

pub(crate) fn tool() -> Tool {
    Tool {
        name: "ask_user".into(),
        description: concat!(
            "Ask only for a choice the user requested or a material decision you cannot infer. ",
            "Choose reasonable defaults for reversible details. Do not repeat a question. Offer 2–9 distinct options with short descriptions in the user's ",
            "language. The UI adds labels for recommended and multiple automatically. ",
            "Set multiple for independent choices. Ask one question alone, then wait for the reply. ",
            "Never request secrets or tool permissions. Answer straightforward requests directly."
        )
        .into(),
        parameters: json!({
            "type":"object","additionalProperties":false,"required":["question","multiple","options"],
            "properties":{
                "question":{"type":"string","maxLength":500},
                "multiple":{"type":"boolean"},
                "options":{"type":"array","minItems":2,"maxItems":9,"items":{
                    "type":"object","additionalProperties":false,
                    "required":["label","description","recommended"],
                    "properties":{"label":{"type":"string","maxLength":128},
                                  "description":{"type":"string","maxLength":400},
                                  "recommended":{"type":"boolean"}}
                }}
            }
        }),
        run: |app, args| Box::pin(decide(app, args)),
    }
}

fn terminal_form(app: &App) -> bool {
    !serving(app) && waja_ext::input::in_session(app) && !waja_ext::chat::meta(app).contains_key("parent_chat")
}
fn selection(args: &str) -> Selection {
    let mut result = Selection::default();
    if args == "skip" {
        result.skip = true;
    } else if let Ok(numbers) = args
        .split(',')
        .map(|n| n.trim().parse::<u64>())
        .collect::<std::result::Result<Vec<_>, _>>()
    {
        result.selected = numbers;
    } else {
        result.text = args.to_owned();
    }
    result
}
async fn decide(app: &App, args: waja_core::config::Settings) -> Result<ToolResult> {
    let prompt =
        Choice::read(&args).map_err(|wrong| Error::Runtime(format!("{wrong}. A question looks like {LOOKS}")))?;
    let state = app.state::<State>();
    let terminal = terminal_form(app);
    let stop = kernel::cancel(app);
    loop {
        if (!terminal && !serving(app)) || state.over.get() || !gate::can_prompt(app) {
            return Err(Error::Runtime("Nobody can be asked now".into()));
        }
        if state.decision.borrow().is_none() {
            break;
        }
        // a model can ask several things in one step, and the user answers them one after the other
        tokio::select! {
            biased;
            () = stop.cancelled() => return Err(Error::Interrupted { partial: None }),
            () = state.closed.notified() => {}
        }
    }
    let id = state.last.get() + 1;
    state.last.set(id);
    let (send, receive) = oneshot::channel();
    state.decision.replace(Some(Pending {
        id,
        prompt: prompt.clone(),
        send,
    }));
    let _waiting = Waiting(app.rc(), id);
    if terminal {
        let mut lines = vec![prompt.question.clone()];
        for (i, option) in prompt.options.iter().enumerate() {
            lines.push(format!("{}. {}  {}", i + 1, option.label, option.description));
        }
        lines.push("Use /reply 1, /reply <text> or /reply skip. Separate multiple choices with commas.".into());
        waja_core::ui::write(app, &lines.join("\n"))?;
    }
    tell(app, || FromWaja::Choice {
        id,
        prompt: prompt.clone(),
    });
    let reply = tokio::select! {
        biased;
        ()=stop.cancelled()=>return Err(Error::Interrupted{partial:None}),
        r=receive=>r.map_err(|_|Error::Interrupted{partial:None})?
    };
    if reply.skip {
        return Ok(ToolResult::text(Reply::Skipped.output()));
    }
    let selected = reply.selected.iter();
    let answered = Reply::Answered {
        selected: selected
            .map(|&i| prompt.options[i as usize - 1].label.clone())
            .collect(),
        text: reply.text.trim().into(),
    };
    Ok(ToolResult::text(answered.output()))
}
