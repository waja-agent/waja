//! The workers of one turn, as they are kept with a chat.
use serde_json::{Value, json};

use crate::{Object, StepState, number, some, some_number, some_text, text};

const KIND: &str = "team";

/// A worker as it was when its turn ended.
#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    /// The number of its step in that turn.
    pub id: u64,
    /// The worker that sent it out; `None` for one of the leader.
    pub parent: Option<u64>,
    pub depth: u64,
    pub role: String,
    /// The lasting agent that the worker was.
    pub agent: Option<String>,
    pub task: String,
    pub state: StepState,
    pub output: String,
    pub worktree: Option<String>,
    /// In seconds since the team began, if that was kept.
    pub began: Option<f64>,
    pub took: Option<f64>,
    pub did: Vec<Did>,
}

/// Something a worker did, as [`crate::Agent`] tells it while it works.
#[derive(Clone, Debug, PartialEq)]
pub struct Did {
    pub phase: String,
    pub tool: Option<String>,
    /// In seconds since the worker began, if that was kept.
    pub at: Option<f64>,
}

fn seconds(o: &Object, name: &str) -> Result<Option<f64>, String> {
    some(o, name, Value::as_f64, "a number", KIND)
}

impl Member {
    pub fn read(value: &Value) -> Result<Self, String> {
        let o = value.as_object().ok_or("team: a member must be an object")?;
        let did = |value: &Value| {
            let o = value.as_object().ok_or("team: did must hold objects")?;
            Ok::<_, String>(Did {
                phase: text(KIND, o, "phase")?,
                tool: some_text(KIND, o, "tool")?,
                at: seconds(o, "at")?,
            })
        };
        Ok(Self {
            id: number(KIND, o, "id")?,
            parent: some_number(KIND, o, "parent")?,
            depth: number(KIND, o, "depth")?,
            role: text(KIND, o, "role")?,
            agent: some_text(KIND, o, "agent")?,
            task: text(KIND, o, "task")?,
            state: o
                .get("state")
                .and_then(Value::as_str)
                .map_or(StepState::Unknown, StepState::parse),
            output: text(KIND, o, "output")?,
            worktree: some_text(KIND, o, "worktree")?,
            began: seconds(o, "began")?,
            took: seconds(o, "took")?,
            did: match o.get("did").map(Value::as_array) {
                Some(Some(all)) => all.iter().map(did).collect::<Result<_, _>>()?,
                Some(None) => return Err("team: field did must be an array".into()),
                None => vec![],
            },
        })
    }

    pub fn value(&self) -> Value {
        let mut body = json!({"id": self.id});
        if let Some(parent) = self.parent {
            body["parent"] = parent.into();
        }
        body["depth"] = self.depth.into();
        body["role"] = self.role.as_str().into();
        if let Some(agent) = &self.agent {
            body["agent"] = agent.as_str().into();
        }
        body["task"] = self.task.as_str().into();
        if self.state != StepState::Unknown {
            body["state"] = self.state.code().into();
        }
        body["output"] = self.output.as_str().into();
        if let Some(worktree) = &self.worktree {
            body["worktree"] = worktree.as_str().into();
        }
        for (name, seconds) in [("began", self.began), ("took", self.took)] {
            if let Some(seconds) = seconds {
                body[name] = seconds.into();
            }
        }
        if !self.did.is_empty() {
            body["did"] = self.did.iter().map(Did::value).collect();
        }
        body
    }
}

impl Did {
    fn value(&self) -> Value {
        let mut body = json!({"phase": self.phase});
        if let Some(tool) = &self.tool {
            body["tool"] = tool.as_str().into();
        }
        if let Some(at) = self.at {
            body["at"] = at.into();
        }
        body
    }
}
