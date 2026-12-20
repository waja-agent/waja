//! The questions of [`front`](crate::front): what the gate asks for goes to the front end and waits
//! for its answer. Every question is told as closed once, whatever ended it.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use tokio::sync::oneshot;
use waja_core::hooks::Setup;
use waja_core::{App, kernel};
use waja_ext::gate;
use waja_protocol::{Allow, Ask, FromWaja, Reason};
use waja_util::{Error, Result};

use crate::front::{LAST, serving, tell};

#[derive(Default)]
struct State {
    /// The number of the last question. It outlives the front end: no number is used twice.
    last: Cell<u64>,
    /// The questions that are open, by number, with the way to the call that waits.
    open: RefCell<BTreeMap<u64, oneshot::Sender<Allow>>>,
    /// Whether serving ends: nobody is asked any more.
    over: Cell<bool>,
}

/// Closes its question when the call waits no longer, if nothing else did.
struct Waiting(Rc<App>, u64);

impl Drop for Waiting {
    fn drop(&mut self) {
        close(&self.0, self.1, Allow::No);
    }
}

pub(crate) fn setup(setup: &mut Setup) {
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
