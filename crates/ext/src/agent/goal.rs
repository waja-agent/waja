//! Verification is scoped to an explicit Goal request. Only the approved
//! answer enters the transcript. Reviews and continuations are private.
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use futures_util::future::LocalBoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::time::Instant;
use waja_core::{App, commands, config, hooks::Setup, kernel, ui};
use waja_util::text::shorten;
use waja_util::{Error, Result};

use super::{compaction, messages, private_call, state};
use crate::{chat, terminal};

const MAX_ROUNDS: usize = 50;
const MAX_STALLS: usize = 3;
const WAIT_LIMIT: Duration = Duration::from_secs(30 * 60);
const KEY: &str = "pending_goal";

pub struct Front {
    pub enabled: bool,
    pub queued: fn(&App) -> bool,
}

tokio::task_local! {
    pub static FRONT: Front;
    pub static REVIEWING: ();
}

#[derive(Default)]
struct State {
    active: Cell<bool>,
    command: RefCell<Option<String>>,
}

#[derive(Serialize, Deserialize)]
struct Task {
    objective: String,
    from: usize,
}

pub(super) struct Goal {
    state: Rc<State>,
    task: Task,
    feedback: Option<String>,
    rounds: usize,
    stalls: usize,
    last_reason: String,
    last_position: usize,
}

impl Drop for Goal {
    fn drop(&mut self) {
        self.state.active.set(false);
    }
}

pub fn active(app: &App) -> bool {
    app.state::<State>().active.get()
}

pub(super) fn setup(setup: &mut Setup) {
    commands::register(
        setup,
        commands::Command {
            name: "goal",
            description: "Verify a goal: goal <objective> | pause | resume | clear",
            aliases: &[],
            options: &[
                ("pause", "Pause the active goal"),
                ("resume", "Resume the last paused goal"),
                ("clear", "Forget the goal"),
            ],
            run: command,
        },
    );
}

fn command(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        let state = app.state::<State>();
        match args.as_str() {
            "" => {
                let status = if active(app) { "Active" } else { "Paused" };
                let status = match saved(app) {
                    Some(task) => format!("{status} goal: {}", task.objective),
                    None => "No pending goal".to_string(),
                };
                return ui::write(app, &status);
            }
            "pause" | "clear" => {
                if active(app) {
                    kernel::interrupt(app);
                }
                if args == "clear" {
                    chat::update(app, KEY, None)?;
                }
                return Ok(());
            }
            "resume" if saved(app).is_none() => return Err(Error::Runtime("No pending goal".into())),
            _ => {}
        }
        if chat::in_room(&chat::meta(app)).is_some() {
            return Err(Error::Runtime("There is no goal in a room".into()));
        }
        if kernel::busy(app) {
            return Err(Error::Runtime(
                "Finish or pause the current turn before starting a goal".into(),
            ));
        }
        let text = if args == "resume" {
            "/goal resume".to_string()
        } else {
            args
        };
        state.command.replace(Some(text.clone()));
        let started = kernel::answer(app, &text, true).await;
        if started.is_err() {
            state.command.take();
        }
        if let Some(turn) = started?
            && turn.is_done()
        {
            match turn.wait().await {
                kernel::Outcome::Failed(why) => return Err(Error::Runtime(why)),
                kernel::Outcome::Interrupted => return Err(Error::Interrupted { partial: None }),
                kernel::Outcome::Done => {}
            }
        }
        Ok(())
    })
}

fn saved(app: &App) -> Option<Task> {
    serde_json::from_value(chat::meta(app).remove(KEY)?).ok()
}

#[derive(Debug, Deserialize)]
#[serde(tag = "verdict", rename_all = "lowercase")]
enum Verdict {
    Done { reason: String },
    Continue { reason: String, next_step: String },
    Blocked { reason: String },
    Paused { reason: String },
    Wait { reason: String, session: i64 },
}

fn parse(text: &str, jobs: &[i64]) -> Option<Verdict> {
    // Some models wrap the object in Markdown. Accept just that wrapper,
    // never pluck an example verdict out of explanatory prose.
    let text = text.trim();
    let object = text
        .strip_prefix("```")
        .and_then(|s| s.strip_suffix("```"))
        .map_or(text, |s| s.strip_prefix("json").unwrap_or(s).trim());
    let v: Verdict = serde_json::from_str(object).ok()?;
    let reason = match &v {
        Verdict::Continue { next_step, .. } if next_step.trim().is_empty() => return None,
        Verdict::Wait { session, .. } if !jobs.contains(session) => return None,
        Verdict::Done { reason }
        | Verdict::Continue { reason, .. }
        | Verdict::Blocked { reason }
        | Verdict::Paused { reason }
        | Verdict::Wait { reason, .. } => reason,
    };
    (!reason.trim().is_empty()).then_some(v)
}

pub(super) enum Action {
    Done,
    Pause(String),
    Continue,
}

impl Goal {
    pub(super) fn begin(app: &App, text: &str, from: usize) -> Result<Option<Self>> {
        let state = app.state::<State>();
        let command = state.command.take().as_deref() == Some(text);
        if !command && !FRONT.try_with(|mode| mode.enabled).unwrap_or(false) {
            return Ok(None);
        }
        let task = if text == "/goal resume" {
            saved(app)
                .filter(|task| task.from < from)
                .ok_or_else(|| Error::Runtime("No pending goal in this history".into()))?
        } else {
            Task {
                objective: text.to_string(),
                from,
            }
        };
        // An interrupted process leaves a resumable goal, never an automatic
        // restart or permission grant. An explicit resume gets a fresh budget.
        chat::update(app, KEY, Some(serde_json::to_value(&task)?))?;
        state.active.set(true);
        Ok(Some(Self {
            state,
            task,
            feedback: None,
            rounds: 0,
            stalls: 0,
            last_reason: String::new(),
            last_position: from,
        }))
    }

    pub(super) fn check(app: &App) -> Result<()> {
        if kernel::cancel(app).is_cancelled() {
            return Err(Error::Interrupted { partial: None });
        }
        if FRONT.try_with(|mode| (mode.queued)(app)).unwrap_or(false) {
            return Err(Error::Runtime("Goal paused for a new request".into()));
        }
        Ok(())
    }

    pub(super) fn reminder(&self, app: &App) -> Result<String> {
        let name = if self.feedback.is_some() {
            "continuation"
        } else if messages(app).borrow().len() == self.task.from + 1 {
            "kickoff"
        } else {
            "reminder"
        };
        let guidance = config::prompt(app, &format!("goal/{name}"))?;
        let objective = shorten(&self.task.objective, 2048);
        let data = json!({"objective":objective, "review_feedback": self.feedback});
        Ok(format!("{guidance}\n{data}"))
    }

    pub(super) fn finish(&self, app: &App) -> Result<()> {
        chat::update(app, KEY, None)
    }

    async fn judge(&self, app: &App, draft: &str, limit: u64) -> Result<Option<Verdict>> {
        let mut instructions = config::prompt(app, "goal/judge")?;
        instructions.push_str("\nA read_output id identifies clipped evidence. If the missing part matters, return continue and have the working agent request the relevant range or query by id. You cannot call tools.");
        let jobs = terminal::background(app);
        let all = messages(app);
        let mut room = limit.min(64_000);
        for _ in 0..2 {
            Self::check(app)?;
            let evidence = {
                let rows = all.borrow();
                let start = self.task.from.min(rows.len());
                let previous = &rows[start.saturating_sub(6).max(1).min(start)..start];
                json!({
                    "prior_context":compaction::evidence(previous, room / 8),
                    "goal_history":compaction::evidence(&rows[start..], room / 2),
                })
            };
            let input = json!({
                "objective":shorten(&self.task.objective, (room/4) as usize),
                "history":evidence, "candidate":shorten(draft, (room/2) as usize),
                "background_sessions":jobs,
            })
            .to_string();
            let result = REVIEWING.scope((), private_call(app, &instructions, &input)).await;
            Self::check(app)?;
            let reply = match result {
                Err(error) if compaction::overflow(&error) => {
                    room /= 2;
                    continue;
                }
                other => other?,
            };
            let Some(text) = reply else { return Ok(None) };
            if let Some(v) = parse(&text, &jobs) {
                return Ok(Some(v));
            }
            instructions.push_str("\nInvalid verdict. Return one valid JSON object with the requested fields only.");
        }
        Ok(None)
    }

    pub(super) async fn review(&mut self, app: &App, draft: &str, limit: u64) -> Result<Action> {
        Self::check(app)?;
        state(app, "Verifying goal")?;
        self.rounds += 1;
        let decision = self.judge(app, draft, limit).await?;
        let pause = |s: &str| Action::Pause(format!("Goal paused — {s}"));
        let action = match decision {
            Some(Verdict::Done { .. }) if !draft.trim().is_empty() => Action::Done,
            Some(Verdict::Blocked { reason }) => Action::Pause(format!("Goal blocked — {reason}")),
            Some(Verdict::Paused { reason }) => pause(&reason),
            None | Some(Verdict::Done { .. }) => pause("No usable verdict or answer. Use /goal resume to retry."),
            _ if self.rounds >= MAX_ROUNDS => pause("Reached the limit of 50 verification rounds."),
            Some(Verdict::Wait { session, .. }) => {
                let until = Instant::now() + WAIT_LIMIT;
                let cancel = kernel::cancel(app);
                state(app, "Waiting for a goal result")?;
                while terminal::background(app).contains(&session) && terminal::running(app).contains(&session) {
                    Self::check(app)?;
                    if Instant::now() >= until {
                        return Ok(pause("Waited 30 minutes for background work."));
                    }
                    tokio::select! {
                        () = cancel.cancelled() => return Err(Error::Interrupted{partial:None}),
                        () = tokio::time::sleep(Duration::from_millis(250)) => {}
                    }
                }
                self.feedback = None;
                Action::Continue
            }
            Some(Verdict::Continue { reason, next_step }) => {
                let position = messages(app).borrow().len();
                let progress = position > self.last_position
                    && messages(app).borrow()[self.last_position..]
                        .iter()
                        .any(|m| super::role(m) == "tool");
                let normalized = reason.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
                self.stalls = if !progress || self.last_reason == normalized {
                    self.stalls + 1
                } else {
                    0
                };
                self.last_position = position;
                self.last_reason = normalized;
                if self.stalls >= MAX_STALLS {
                    pause(&format!("No progress for 3 reviews. {reason}"))
                } else {
                    self.feedback = Some(shorten(&format!("{reason}\n{next_step}"), 1200));
                    Action::Continue
                }
            }
        };
        Ok(action)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verdicts_require_evidence_and_valid_sessions() {
        for bad in [
            r#"{"verdict":"done"}"#,
            r#"{"verdict":"done","reason":" "}"#,
            r#"{"verdict":"continue","reason":"missing test"}"#,
            r#"{"verdict":"wait","reason":"still running","session":3}"#,
            r#"{"verdict":"unknown","reason":"?"}"#,
            r#"Example: {"verdict":"done","reason":"ok"}"#,
        ] {
            assert!(parse(bad, &[2]).is_none());
        }
        assert!(matches!(
            parse("```json\n{\"verdict\":\"done\",\"reason\":\"ok\"}\n```", &[]),
            Some(Verdict::Done { .. })
        ));
        assert!(matches!(
            parse(r#"{"verdict":"wait","reason":"tests","session":2}"#, &[2]),
            Some(Verdict::Wait { .. })
        ));
    }
}
