//! A `waja` that is not there. It plays what the program would say, for tests, pictures and the web
//! page, which cannot start a program: no thread, no file, no time.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

use waja_protocol::{Allow, FromWaja, Step, StepState, ToWaja, decode_from};

use crate::port::{Call, Done, Incoming, Link, Open, Port, Sink};

const EXAMPLES: &str = include_str!("../../../../protocol/examples/from_waja.jsonl");
const ANSWERS: &str = include_str!("../../../../protocol/examples/query.jsonl");

/// What a new chat says. It is content, as what a model writes is, not a word of the screens.
const SAMPLE: &str = r#"{"session":{"id":"d3m0000001","protocol":2,"features":["approve","queue"]}}
{"turn":{"why":"message"}}
{"delta":{"text":"ขอดูก่อนนะครับ "}}
{"delta":{"text":"ว่าในโฟลเดอร์มีอะไรบ้าง"}}
{"usage":{"prompt_tokens":812,"completion_tokens":34,"total_tokens":846}}
{"assistant":{"text":"ขอดูก่อนนะครับ ว่าในโฟลเดอร์มีอะไรบ้าง"}}
{"step":{"id":1,"state":"running","tool":"terminal","text":"ls"}}
{"step":{"id":1,"state":"ok","took":0.11,"output":"README.md\tbuild\tsrc"}}
{"usage":{"prompt_tokens":871,"completion_tokens":21,"total_tokens":892}}
{"step":{"id":2,"state":"running","tool":"terminal","text":"rm -rf build"}}
{"ask":{"id":1,"step":2,"tool":"terminal","args":{"command":"rm -rf build"},"cwd":"/work/app","reason":"change"}}
{"asked":{"id":1,"allow":"once"}}
{"step":{"id":2,"state":"ok","took":0.06,"output":"[no output]"}}
{"delta":{"text":"ลบโฟลเดอร์ build แล้วครับ "}}
{"delta":{"text":"ไฟล์อื่นยังอยู่ครบ"}}
{"usage":{"prompt_tokens":930,"completion_tokens":18,"total_tokens":948}}
{"assistant":{"text":"ลบโฟลเดอร์ build แล้วครับ ไฟล์อื่นยังอยู่ครบ"}}
{"done":{}}"#;

/// A new chat plays a short conversation, again for every message. A saved one plays the examples of
/// the protocol, with both of their sessions.
pub struct Demo;

impl Port for Demo {
    fn open(&self, open: Open, sink: Sink) -> Result<Box<dyn Link>, String> {
        let script = if open.chat.is_some() { EXAMPLES } else { SAMPLE };
        let mut left = lines(script);
        let session = left.pop_front();
        let chat = Chat {
            sink,
            script,
            left: RefCell::new(left),
            asking: Cell::new(None),
            queued: RefCell::default(),
            closed: Cell::new(false),
        };
        if let Some(session) = session {
            chat.tell(session);
        }
        Ok(Box::new(chat))
    }

    fn call(&self, call: Call, _cwd: &str, done: Done) {
        let call = match call {
            Call::Rules { .. } => Call::Query {
                what: "permissions".into(),
            },
            call => call,
        };
        done(match call {
            Call::Query { what } => {
                let kind = format!("{{\"{}\":", what.split(' ').next().unwrap_or_default());
                let answer = ANSWERS.lines().find(|line| line.starts_with(&kind));
                answer
                    .map(str::to_string)
                    .ok_or_else(|| format!("Unknown question {what}"))
            }
            Call::Provider { name, .. } => Ok(format!("Provider changed to {name}")),
            Call::Model { id } => Ok(format!("Model changed to {id}")),
            _ => Ok(r#"{"ok":{}}"#.to_string()),
        });
    }
}

fn lines(script: &str) -> VecDeque<FromWaja> {
    script.lines().filter_map(|line| decode_from(line).ok()).collect()
}

/// The number of a question, and of the step it belongs to.
type Asking = (u64, Option<u64>);

struct Chat {
    sink: Sink,
    script: &'static str,
    left: RefCell<VecDeque<FromWaja>>,
    /// The question that is open: nothing but its answer, or a stop, goes past it.
    asking: Cell<Option<Asking>>,
    /// The messages that were sent meanwhile. They are read once the step that asks is over.
    queued: RefCell<Vec<u64>>,
    closed: Cell<bool>,
}

impl Chat {
    /// The sink may send or close at once, so nothing is borrowed here.
    fn tell(&self, message: FromWaja) {
        if self.closed.get() {
            return; // nothing comes behind the end
        }
        let over = matches!(&message, FromWaja::Step(step) if step.state != StepState::Running);
        (self.sink)(Incoming::Message(message));
        let read = if over { self.queued.take() } else { vec![] };
        for id in read {
            self.tell(FromWaja::Read { id }); // which looks again whether the chat is closed
        }
    }

    fn next(&self) -> Option<FromWaja> {
        self.left.borrow_mut().pop_front()
    }

    /// Plays up to the next question or the end of the turn. The answer to the last question is the
    /// one that was given.
    fn play(&self, given: Option<Allow>) {
        if self.left.borrow().is_empty() {
            *self.left.borrow_mut() = lines(self.script).into_iter().skip(1).collect(); // the session stays
        }
        while let Some(mut line) = self.next() {
            if let (FromWaja::Asked { allow, .. }, Some(given)) = (&mut line, given) {
                *allow = given;
            }
            if let FromWaja::Ask(ask) = &line {
                self.asking.set(Some((ask.id, ask.step)));
            }
            let stops = matches!(line, FromWaja::Ask(_) | FromWaja::Done {} | FromWaja::Error { .. });
            self.tell(line);
            if stops {
                return;
            }
        }
    }

    /// Whether the script itself goes on with a refusal of the question.
    fn refuses(&self) -> bool {
        let left = self.left.borrow();
        let asked = left.iter().find_map(|line| match line {
            FromWaja::Asked { allow, .. } => Some(*allow),
            _ => None,
        });
        asked == Some(Allow::No)
    }

    /// Both denial and Stop dismiss the question, but only Stop interrupts the turn.
    fn refuse(&self, (id, step): Asking, stopped: bool) {
        self.asking.set(None);
        while let Some(line) = self.next() {
            if matches!(line, FromWaja::Done {} | FromWaja::Error { .. }) {
                break;
            }
        }
        self.tell(FromWaja::Asked { id, allow: Allow::No });
        if let Some(id) = step {
            let (state, output) = if stopped {
                (StepState::Stopped, "[Interrupted by the user]")
            } else {
                (StepState::Blocked, "The user did not allow this")
            };
            self.tell(FromWaja::Step(Step {
                id,
                state,
                tool: None,
                text: None,
                took: None,
                output: Some(output.into()),
                parent: None,
                again: false,
                diff: None,
                turn: None,
                about: None,
                plan: None,
            }));
        }
        self.tell(if stopped {
            FromWaja::Error {
                text: "Interrupted".into(),
            }
        } else {
            FromWaja::Done {}
        });
    }
}

impl Link for Chat {
    fn send(&self, message: &ToWaja) {
        if self.closed.get() {
            return;
        }
        let bad = |id, text: &str| {
            let text = text.to_string();
            self.tell(FromWaja::Bad { id, text });
        };
        match (message, self.asking.get()) {
            (ToWaja::Message { .. } | ToWaja::Continue {}, None) => self.play(None),
            (ToWaja::Message { id, .. }, Some(_)) => {
                self.queued.borrow_mut().push(*id);
                self.tell(FromWaja::Queued { id: *id });
            }
            (ToWaja::Compact { .. }, _) => bad(None, "Context compaction requires a connected model."),
            (ToWaja::Due {}, _) => self.tell(FromWaja::Due { sent: false }),
            (ToWaja::Room(_) | ToWaja::RoomResult { .. }, _) => bad(None, "This chat is in no room"),
            (ToWaja::Continue {}, Some(_)) => bad(None, "A message is being answered"),
            (ToWaja::Answer { id, allow }, Some(asking)) if *id == asking.0 => {
                if *allow == Allow::No && !self.refuses() {
                    self.refuse(asking, false);
                } else {
                    self.asking.set(None);
                    self.play(Some(*allow));
                }
            }
            (
                ToWaja::TurnAccess { id, .. }
                | ToWaja::BrowserResult { id, .. }
                | ToWaja::Choose { id, .. }
                | ToWaja::Answer { id, .. },
                _,
            ) => bad(Some(*id), &format!("No question {id} is open")),
            (ToWaja::Command { id, line }, asking) => {
                let stop = line == "stop";
                let output = if stop { "" } else { "No running terminals\n" };
                self.tell(FromWaja::Reply {
                    id: *id,
                    output: output.into(),
                    code: 0,
                });
                if let Some(asking) = asking.filter(|_| stop) {
                    self.refuse(asking, true);
                }
            }
        }
    }

    fn close(&self) {
        if !self.closed.replace(true) {
            (self.sink)(Incoming::Gone { said: None });
        }
    }
}

impl Drop for Chat {
    fn drop(&mut self) {
        self.close();
    }
}
