//! A model that goes in circles: the same calls bring the same results again and again. It is told so, and
//! the turn ends when that does not help.
use serde_json::Value;
use std::collections::BTreeSet;
use waja_ai::Message;
use waja_util::{Error, hash::sha256_hex};

/// Steps in a row that brought nothing new, before the model is told of it.
const TOLD: u32 = 3;
/// The same, before the turn ends.
const LIMIT: u32 = 6;
/// A shorter thought says too little to know it again, as "Reading files" does.
const THOUGHT: usize = 100;

/// What the calls of a turn brought, and how many steps up to now brought nothing new.
#[derive(Default)]
pub(super) struct Repeats {
    seen: BTreeSet<String>,
    row: u32,
}

/// Whether a call only waits for work that goes on. It may bring the same many times.
fn waits(name: &str, arguments: &str, result: &str) -> bool {
    if name == "wait" || result.contains("[Still running") {
        return true;
    }
    let given: Value = serde_json::from_str(arguments).unwrap_or_default();
    let none = |key: &str| given[key].as_str().is_none_or(str::is_empty);
    name == "terminal" && none("command") && none("input")
}

impl Repeats {
    /// Takes a step: the calls of an answer and the result of each. A call is known when it was made before and
    /// brought the same, or when the same thought led to the same result by another call.
    pub(super) fn observe(&mut self, answer: &Message, calls: &[Value], results: &[String]) {
        let thought = answer
            .get("_extras")
            .and_then(|extras| extras["llm.reasoning"].as_str())
            .filter(|thought| thought.chars().count() >= THOUGHT);
        let (mut counted, mut new) = (false, false);
        for (call, result) in calls.iter().zip(results) {
            let text = |key: &str| call["function"][key].as_str().unwrap_or_default();
            let (name, arguments) = (text("name"), text("arguments"));
            if waits(name, arguments, result) {
                continue;
            }
            counted = true;
            let mut first = |by: &str, what: &str| {
                let key = Value::from(vec![by, what, name, result]).to_string();
                self.seen.insert(sha256_hex(key.as_bytes()))
            };
            let call = first("call", arguments);
            let thought = thought.is_none_or(|thought| first("thought", thought));
            new |= call && thought;
        }
        if counted {
            self.row = if new { 0 } else { self.row + 1 };
        }
    }

    /// What the model is told with the next request only: the user did not say it.
    pub(super) fn nudge(&self) -> Option<&'static str> {
        (self.row >= TOLD).then_some(
            "[system] Your last steps gave you nothing new: the same calls or thoughts led to the same results. Do not make them again. What you look for is not there or not to be had this way. Take another tool or source, or leave it out, go on with the rest of the task and say what is missing.",
        )
    }

    /// The error of the turn, once the model was told often enough.
    pub(super) fn failure(&self) -> Option<Error> {
        (self.row >= LIMIT).then(|| {
            Error::Runtime(format!(
                "The model went in circles: its last {LIMIT} steps brought nothing new, so the turn was ended. \
                 Say what it should do in another way, or send another message to go on"
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Takes one step of `calls`, each a tool, its arguments and its result, and tells the length of the row.
    fn step(repeats: &mut Repeats, thought: &str, calls: &[(&str, Value, &str)]) -> u32 {
        let made: Vec<Value> = calls
            .iter()
            .map(|(name, arguments, _)| json!({"function":{"name":name,"arguments":arguments.to_string()}}))
            .collect();
        let results: Vec<String> = calls.iter().map(|(.., result)| (*result).to_owned()).collect();
        let answer = json!({"_extras":{"llm.reasoning":thought}});
        repeats.observe(answer.as_object().unwrap(), &made, &results);
        repeats.row
    }

    #[test]
    fn a_step_counts_only_when_none_of_its_calls_brought_anything_new() {
        let mut repeats = Repeats::default();
        let a = ("grep", json!({"pattern":"a"}), "none");
        let b = ("read", json!({"path":"b"}), "text");
        assert_eq!(step(&mut repeats, "", std::slice::from_ref(&a)), 0);
        assert_eq!(step(&mut repeats, "", std::slice::from_ref(&a)), 1);
        assert_eq!(step(&mut repeats, "", &[a.clone(), b.clone()]), 0, "b is new");
        assert_eq!(step(&mut repeats, "", &[a.clone(), b]), 1);
        // the same call with another result is how a test that passes at last looks
        assert_eq!(step(&mut repeats, "", &[("grep", json!({"pattern":"a"}), "found")]), 0);
        assert!(repeats.nudge().is_none() && repeats.failure().is_none());
    }

    #[test]
    fn the_same_thought_with_the_same_result_counts_whatever_the_call() {
        let long = "The number may be behind a button or in another view of the page, so I look for it there once more, as before.";
        let look = |at: u32| ("terminal", json!({"command":format!("look {at}")}), "[]");
        let mut repeats = Repeats::default();
        let rows: Vec<u32> = (0..4).map(|at| step(&mut repeats, long, &[look(at)])).collect();
        assert_eq!(rows, [0, 1, 2, 3]);
        let mut repeats = Repeats::default();
        let rows: Vec<u32> = (0..4).map(|at| step(&mut repeats, "Looking", &[look(at)])).collect();
        assert_eq!(
            rows,
            [0, 0, 0, 0],
            "a short thought does not tell one search from another"
        );
    }

    #[test]
    fn to_wait_is_not_to_go_in_circles() {
        let mut repeats = Repeats::default();
        let build = ("terminal", json!({"command":"make"}), "ok");
        step(&mut repeats, "", std::slice::from_ref(&build));
        step(&mut repeats, "", std::slice::from_ref(&build));
        for _ in 0..9 {
            for wait in [
                ("wait", json!({"id":"1"}), "running"),
                ("terminal", json!({"session":0,"wait_seconds":540}), "..."),
                (
                    "execute",
                    json!({"code":"x"}),
                    "[Still running after 540s. Same session]",
                ),
            ] {
                assert_eq!(step(&mut repeats, "", &[wait]), 1, "it neither counts nor begins anew");
            }
        }
        // an answer to a program is more than a wait
        let no = ("terminal", json!({"session":0,"input":"n"}), "again?");
        step(&mut repeats, "", std::slice::from_ref(&no));
        assert_eq!(step(&mut repeats, "", &[no]), 1);
    }
}
