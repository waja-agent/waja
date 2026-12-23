//! How long the model thought before each reply of a turn. It is kept beside the chat and not in its
//! messages, as those are what the model gets.

use std::time::Duration;

use serde_json::{Map, Value, json};
use tokio::time::Instant;

struct Thought {
    /// Which message of the chat its reply will be, counted from one.
    at: usize,
    began: Instant,
    /// Not known while it goes on.
    took: Option<Duration>,
    /// Whether its reply is over. When the next one takes the same place, this one was dropped.
    whole: bool,
}

/// The thoughts of one turn, in their order.
#[derive(Default)]
pub(super) struct Thoughts(Vec<Thought>);

impl Thoughts {
    /// A piece of a thought came, for the reply that will be the message `at`.
    pub fn piece(&mut self, at: usize, now: Instant) {
        if let Some(last) = self.0.last_mut().filter(|last| last.at == at && !last.whole) {
            last.took = None;
            return;
        }
        self.0.retain(|thought| thought.at != at);
        self.0.push(Thought {
            at,
            began: now,
            took: None,
            whole: false,
        });
    }

    /// Something else of the reply came.
    pub fn over(&mut self, now: Instant) {
        if let Some(last) = self.0.last_mut().filter(|last| !last.whole) {
            last.took.get_or_insert(now - last.began);
        }
    }

    /// The reply is there.
    pub fn whole(&mut self, now: Instant) {
        self.over(now);
        if let Some(last) = self.0.last_mut() {
            last.whole = true;
        }
    }

    /// The reply broke off and is asked for again.
    pub fn void(&mut self) {
        self.0.pop_if(|last| !last.whole);
    }

    /// Puts them among the `times` of a chat. Whether there was one to be put there.
    pub fn keep(&self, messages: &[Map<String, Value>], times: &mut Value) -> bool {
        let mut any = false;
        for thought in &self.0 {
            let text = thought.at.checked_sub(1).and_then(|at| text(messages.get(at)?));
            if let (Some(text), Some(took)) = (text, thought.took) {
                times[thought.at.to_string()]["thought"] = json!({"ms": took.as_millis() as u64, "of": mark(text)});
                any = true;
            }
        }
        any
    }
}

/// What the model thought before this message, where the provider told it.
pub(crate) fn text(message: &Map<String, Value>) -> Option<&str> {
    let text = message.get("_extras")?.get("llm.reasoning")?.as_str()?;
    (!text.is_empty()).then_some(text)
}

/// How many seconds the thought before the message `at` took, if that is known of this very thought.
pub(crate) fn took(times: Option<&Value>, at: usize, text: &str) -> Option<f64> {
    let kept = &times?.get(at.to_string())?["thought"];
    let same = kept["of"] == mark(text);
    kept["ms"].as_u64().filter(|_| same).map(|ms| ms as f64 / 1000.0)
}

/// Tells a thought from another one that came into its place. A chat has many, so it is short.
fn mark(text: &str) -> String {
    let mut mark = waja_util::hash::sha256_hex(text.as_bytes());
    mark.truncate(12);
    mark
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thoughtful(text: &str) -> Map<String, Value> {
        let message = json!({"role": "assistant", "content": "", "_extras": {"llm.reasoning": text}});
        message.as_object().unwrap().clone()
    }

    fn kept(thoughts: &Thoughts, messages: &[Map<String, Value>]) -> Vec<Option<f64>> {
        let mut times = json!({});
        thoughts.keep(messages, &mut times);
        let took = |(n, message)| took(Some(&times), n + 1, text(message).unwrap_or_default());
        messages.iter().enumerate().map(took).collect()
    }

    #[test]
    fn a_thought_takes_until_something_else_comes() {
        let start = Instant::now();
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let mut thoughts = Thoughts::default();
        thoughts.piece(1, at(0));
        thoughts.piece(1, at(2));
        thoughts.over(at(3));
        thoughts.over(at(4));
        thoughts.whole(at(5));
        // a reply without a thought in between
        thoughts.over(at(6));
        thoughts.whole(at(7));
        thoughts.piece(3, at(10));
        thoughts.whole(at(17));
        let messages = [thoughtful("one"), Map::new(), thoughtful("two")];
        assert_eq!(kept(&thoughts, &messages), [Some(3.0), None, Some(7.0)]);
    }

    #[test]
    fn a_thought_that_goes_on_after_some_words_is_one() {
        let start = Instant::now();
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let mut thoughts = Thoughts::default();
        thoughts.piece(1, at(0));
        thoughts.over(at(1));
        thoughts.piece(1, at(2));
        thoughts.whole(at(4));
        assert_eq!(kept(&thoughts, &[thoughtful("one")]), [Some(4.0)]);
    }

    #[test]
    fn a_reply_that_was_dropped_leaves_no_time_behind() {
        let start = Instant::now();
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        // it broke off, or it was no answer that is kept
        for ends in [
            (|thoughts: &mut Thoughts, _| thoughts.void()) as fn(&mut Thoughts, Instant),
            Thoughts::whole,
        ] {
            let mut thoughts = Thoughts::default();
            thoughts.piece(1, at(0));
            ends(&mut thoughts, at(8));
            thoughts.piece(1, at(20));
            thoughts.whole(at(22));
            assert_eq!(kept(&thoughts, &[thoughtful("again")]), [Some(2.0)]);
        }
    }

    #[test]
    fn another_thought_in_its_place_took_a_time_that_is_not_known() {
        let mut thoughts = Thoughts::default();
        thoughts.piece(1, Instant::now());
        thoughts.whole(Instant::now());
        let mut times = json!({"1": {"ms": 5}});
        assert!(thoughts.keep(&[thoughtful("one")], &mut times));
        assert_eq!(times["1"]["ms"], 5, "what was known stays");
        assert!(took(Some(&times), 1, "one").is_some());
        assert_eq!(took(Some(&times), 1, "two"), None);
        assert_eq!(took(Some(&times), 2, "one"), None);
        assert_eq!(took(None, 1, "one"), None);
        assert!(!thoughts.keep(&[Map::new()], &mut times), "its message has none");
        assert!(!thoughts.keep(&[], &mut times));
    }
}
