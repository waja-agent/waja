//! Replies that end before the model is done: at a token limit, or with nothing in them. The model
//! is asked to go on, and the turn fails when that does not help.
use serde_json::Value;
use waja_ai::Message;
use waja_util::Error;

/// Unfinished replies in a row; the last one fails the turn.
const LIMIT: u32 = 3;

#[derive(Clone, Copy)]
enum Kind {
    /// It reached the limit; the conversation holds what came of it.
    CutOff,
    /// It reached the limit; nobody was shown it and the conversation does not hold it.
    Discarded,
    /// It has neither text nor a call; the conversation does not hold it.
    Empty,
}

/// The unfinished replies behind each other up to now.
#[derive(Default)]
pub(super) struct Row {
    last: Option<Kind>,
    count: u32,
}

impl Row {
    /// Takes the next reply. `truncated` says that it reached a token limit, `draft` that its text
    /// is not shown before a review.
    pub(super) fn observe(&mut self, answer: &Message, calls: &[Value], truncated: bool, draft: bool) {
        let text = answer.get("content").and_then(Value::as_str).unwrap_or_default();
        let blank = calls.is_empty() && text.trim().is_empty();
        self.last = match (truncated, blank) {
            (true, _) if blank || draft && calls.is_empty() => Some(Kind::Discarded),
            (true, _) => Some(Kind::CutOff),
            (false, true) => Some(Kind::Empty),
            (false, false) => None,
        };
        self.count = if self.last.is_some() { self.count + 1 } else { 0 };
    }

    /// The calls as they run. One that was cut before its arguments came would pass for a call
    /// without any: it gets broken ones, and so the error of every other call that was cut.
    pub(super) fn runnable(&self, calls: &[Value]) -> Vec<Value> {
        let mut calls = calls.to_vec();
        if self.last.is_some()
            && let Some(arguments) = calls
                .last_mut()
                .and_then(|call| call.pointer_mut("/function/arguments"))
            && arguments.as_str().is_none_or(|text| text.trim().is_empty())
        {
            *arguments = "{".into();
        }
        calls
    }

    /// Whether the last reply is left out of the conversation.
    pub(super) fn dropped(&self) -> bool {
        matches!(self.last, Some(Kind::Discarded | Kind::Empty))
    }

    /// What the model is told of the last reply. It goes with the next request only: the user did
    /// not say it.
    pub(super) fn nudge(&self) -> Option<&'static str> {
        self.last.map(|kind| match kind {
            Kind::CutOff => {
                "[system] Your last reply hit the output token limit. Do not apologize, recap or repeat it. Go on where it stopped. If a tool call was cut off, split its work into smaller calls."
            }
            Kind::Discarded => {
                "[system] Your last reply hit the output token limit and was discarded. Give a complete but shorter reply, or split the remaining work into smaller steps."
            }
            Kind::Empty => {
                "[system] Your last reply had no visible text and no tool call. Go on and give a visible reply."
            }
        })
    }

    /// The error of the turn, once the model was asked to go on often enough.
    pub(super) fn failure(&self) -> Option<Error> {
        let kind = self.last.filter(|_| self.count >= LIMIT)?;
        let why = match kind {
            Kind::CutOff | Kind::Discarded => {
                "the last one reached the output limit. Ask for smaller steps, or raise max_tokens in the body of the provider"
            }
            Kind::Empty => "the last one was empty",
        };
        Some(Error::Runtime(format!(
            "The model did not finish {LIMIT} replies in a row: {why}"
        )))
    }
}
