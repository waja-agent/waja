//! How many replies one turn may ask the model for: `steps` in the config, of the agent of the chat,
//! or of the role that runs, the last one first. There is no limit unless one is set.
use serde_json::Value;
use waja_core::{App, config};
use waja_util::{Error, Result};

/// The limit that stands under `steps` in these settings.
pub(super) fn limit(found: Option<&Value>) -> Result<Option<u64>> {
    match found {
        None | Some(Value::Null) => Ok(None),
        Some(value) => match value.as_u64().filter(|n| *n > 0) {
            Some(n) => Ok(Some(n)),
            None => Err(Error::Runtime("steps must be a whole number from 1".into())),
        },
    }
}

/// The steps of a turn, counted from its message or the last one that joined it.
pub(super) struct Steps {
    limit: Option<u64>,
    taken: u64,
}

impl Steps {
    pub(super) fn current(app: &App) -> Result<Self> {
        let own = match super::roles::steps() {
            Some(own) => Some(own),
            None => crate::agents::current(app)?.and_then(|agent| agent.settings.steps),
        };
        let limit = match own {
            Some(own) => Some(own),
            None => limit(config::load(app)?.get("steps"))?,
        };
        Ok(Self { limit, taken: 0 })
    }

    fn reached(&self) -> Option<String> {
        let limit = self.limit.filter(|limit| self.taken >= *limit)?;
        let word = if limit == 1 { "step" } else { "steps" };
        Some(format!("The turn reached its limit of {limit} {word}."))
    }

    /// The error of the turn, once it has no step left.
    pub(super) fn spent(&self) -> Option<Error> {
        let reached = self.reached()?;
        Some(Error::Runtime(format!(
            "{reached} Send another message to go on, or raise steps in the config"
        )))
    }

    /// The result of a call that came with the last step.
    pub(super) fn refusal(&self) -> Option<String> {
        Some(format!("Error: {} Nothing ran.", self.reached()?))
    }

    /// What the model is told with the request of its last step. The tools stay in it, as the
    /// provider keeps what it knows of the request only while that begins the same way.
    pub(super) fn nudge(&self, structured: bool) -> Option<&'static str> {
        self.limit.filter(|limit| self.taken + 1 >= *limit)?;
        Some(if structured {
            "[system] This is your last step: only StructuredOutput will run. Call it now with your result."
        } else {
            "[system] This is your last step: tools will not run. Reply with what you did, what is left and what to do next."
        })
    }

    pub(super) fn take(&mut self) {
        self.taken += 1;
    }

    pub(super) fn restart(&mut self) {
        self.taken = 0;
    }
}
