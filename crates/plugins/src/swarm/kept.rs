//! What the members of a team did, kept with the chat of their leader: one line for each turn that sent
//! some out. The conversation has only their reports, and those only for the leader.
use super::{Hand, KEPT, LEADS, Work, hands, plan};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;
use waja_core::{App, config::Settings};
use waja_ext::{agent, chat, tools};
use waja_protocol::{Did, Item, Member, StepState};
use waja_util::{Result, fs::append_line, hash::sha256_hex, text::shorten};

const TEAMS: &str = "teams.jsonl";
/// So many of the things that a member did last are kept.
const DID: usize = 64;

/// The members that one turn sent out, in the order in which they began.
pub(super) struct Members {
    began: Instant,
    /// The reply whose call sent out the first of them. Without one they went out with the message of the
    /// user, which is in the conversation only once they are back.
    call: Cell<Option<usize>>,
    all: RefCell<Vec<Member>>,
}

impl Default for Members {
    fn default() -> Self {
        Self {
            began: Instant::now(),
            call: Cell::default(),
            all: RefCell::default(),
        }
    }
}

fn since(began: Instant) -> f64 {
    (began.elapsed().as_secs_f64() * 1000.).round() / 1000.
}

impl Members {
    pub fn did(&self, app: &App, work: &Work<'_>, phase: &str, tool: Option<&str>, tree: Option<&Path>) {
        let mut all = self.all.borrow_mut();
        if phase == "start" {
            if all.is_empty() && tools::step().is_some() {
                self.call.set(agent::messages(app).borrow().len().checked_sub(1));
            }
            all.push(Member {
                id: work.step,
                parent: work.parent_step,
                depth: work.depth as u64,
                role: work.hand.name.clone(),
                agent: Some(work.hand.id.clone()),
                task: work.task.into(),
                state: StepState::Unknown,
                output: String::new(),
                worktree: None,
                began: Some(since(self.began)),
                took: None,
                did: vec![],
            });
            return;
        }
        let Some(member) = all.iter_mut().find(|member| member.id == work.step) else {
            return;
        };
        if let Some(tree) = tree {
            member.worktree = Some(tree.display().to_string());
        }
        if member
            .did
            .last()
            .is_some_and(|last| last.phase == phase && last.tool.as_deref() == tool)
        {
            return;
        }
        if member.did.len() == DID {
            member.did.remove(0);
        }
        let at = since(self.began) - member.began.unwrap_or_default();
        member.did.push(Did {
            phase: phase.into(),
            tool: tool.map(Into::into),
            at: Some((at * 1000.).round() / 1000.),
        });
    }

    pub fn ended(&self, step: &tools::StepState, report: &str) {
        let mut all = self.all.borrow_mut();
        if let Some(member) = all.iter_mut().find(|member| member.id == step.id) {
            member.state = step.outcome();
            member.output = report.into();
            member.took = step.took.get().map(|took| took.as_millis() as f64 / 1000.);
        }
    }

    /// Adds the line of this turn, once the turn is over and all of it is in the conversation.
    pub fn save(&self, app: &App, limit: usize) -> Result<()> {
        let mut members = self.all.take();
        if members.is_empty() || !chat::saved(app) {
            return Ok(());
        }
        let messages = agent::messages(app);
        let messages = messages.borrow();
        let header = chat::meta(app);
        let header = header.get(KEPT).and_then(Value::as_str).unwrap_or_default();
        let sent = |message: &Settings| said(message).is_some_and(|text| text.starts_with(header));
        let at = self.call.get().or_else(|| messages.iter().rposition(sent));
        let Some((at, row)) = at.and_then(|at| Some((at, messages.get(at)?))) else {
            return Ok(());
        };
        // as much as the first long outputs of a script may take, for all of them
        let room = 5 * tools::LIMIT / members.len();
        for member in &mut members {
            member.task = shorten(&member.task, room);
            member.output = shorten(&member.output, room);
        }
        let members: Vec<Value> = members.iter().map(Member::value).collect();
        let line = json!({"version":1, "at":at, "hash":hash(row)?, "limit":limit, "members":members});
        append_line(&chat::folder(app, "")?.join(TEAMS), &line.to_string())
    }
}

fn hash(row: &Settings) -> Result<String> {
    Ok(sha256_hex(&serde_json::to_vec(row)?))
}

/// What the user typed, if it is a message of theirs.
fn said(message: &Settings) -> Option<&str> {
    let content = message.get("content").filter(|_| message["role"] == "user")?;
    content.as_str().or_else(|| content[0]["text"].as_str())
}

/// Puts the teams of a chat among its items, each behind what sent out the first of its members.
pub(crate) struct Teams {
    /// By the message or the reply that sent them out.
    kept: BTreeMap<usize, Vec<Item>>,
    /// Those of the reply whose calls are told now.
    due: Vec<Item>,
    /// Whether the team of this turn was kept.
    known: bool,
    /// Where the team of this turn is that only its reports tell of.
    told: Option<usize>,
    /// Who the header of such a team may name.
    hands: Vec<Hand>,
}

impl Teams {
    pub fn read(app: &App, file: &Path, all: &[Settings]) -> Self {
        let mut kept: BTreeMap<usize, Vec<Item>> = BTreeMap::new();
        let log = std::fs::read_to_string(file.with_file_name(TEAMS)).unwrap_or_default();
        for line in log.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()) {
            let at = line["at"].as_u64().and_then(|at| usize::try_from(at).ok());
            let Some((at, row)) = at.and_then(|at| Some((at, all.get(at)?))) else {
                continue;
            };
            let members = line["members"].as_array().into_iter().flatten();
            let members: Vec<Member> = members.filter_map(|member| Member::read(member).ok()).collect();
            if members.is_empty() || !hash(row).is_ok_and(|hash| line["hash"] == hash) {
                continue;
            }
            let limit = line["limit"].as_u64();
            kept.entry(at).or_default().push(Item::Team { limit, members });
        }
        Self {
            kept,
            due: vec![],
            known: false,
            told: None,
            hands: hands(app),
        }
    }

    /// The message of the user at this place was told.
    pub fn message(&mut self, at: usize, message: &Settings, items: &mut Vec<Item>) {
        let mut sent = self.kept.remove(&at).unwrap_or_default();
        (self.known, self.told) = (!sent.is_empty(), None);
        items.append(&mut sent);
        let reported = with_message(message, &self.hands);
        self.add(|| reported, items);
    }

    /// The calls of the reply at this place are told next.
    pub fn reply(&mut self, at: usize) {
        self.due = self.kept.remove(&at).unwrap_or_default();
        self.known |= !self.due.is_empty();
    }

    /// This call of the reply was told.
    pub fn call(&mut self, function: &Value, output: &str, items: &mut Vec<Item>) {
        if matches!(function["name"].as_str(), Some("delegate" | "delegate_many")) {
            items.append(&mut self.due);
            self.add(|| called(function, output), items);
        }
    }

    /// All calls of the reply were told, so it was a script that sent out the team.
    pub fn calls_end(&mut self, items: &mut Vec<Item>) {
        items.append(&mut self.due);
    }

    fn add(&mut self, reported: impl FnOnce() -> Vec<Member>, items: &mut Vec<Item>) {
        let mut more = if self.known { vec![] } else { reported() };
        if more.is_empty() {
            return;
        }
        if let Some(Item::Team { members, .. }) = self.told.and_then(|at| items.get_mut(at)) {
            members.append(&mut more);
        } else {
            self.told = Some(items.len());
            items.push(Item::Team {
                limit: None,
                members: more,
            });
        }
    }
}

/// The members of a chat from before teams were kept, as far as the reports to their leader tell.
fn told(output: &str, job: impl Fn(usize) -> Option<(String, Option<String>, String)>) -> Vec<Member> {
    let output: Value = serde_json::from_str(output).unwrap_or_default();
    let reports = output["reports"].as_array().into_iter().flatten().enumerate();
    let member = |(n, report): (usize, &Value)| {
        let (role, agent, task) = job(n)?;
        let did = |phase: &str| Did {
            phase: phase.into(),
            tool: None,
            at: None,
        };
        let corrections = report["corrections"].as_u64().unwrap_or_default().min(2) as usize;
        let mut done = vec![did("correcting"); corrections];
        done.extend(
            report["verification"]
                .as_str()
                .filter(|outcome| *outcome != "unverified")
                .map(did),
        );
        Some(Member {
            id: report["step"].as_u64()?,
            parent: None,
            depth: 1,
            role,
            agent,
            task,
            state: match report["ok"].as_bool() {
                Some(true) => StepState::Ok,
                Some(false) => StepState::Failed,
                None => StepState::Unknown,
            },
            output: report["report"].as_str().unwrap_or_default().into(),
            worktree: None,
            began: None,
            took: None,
            did: done,
        })
    };
    reports.filter_map(member).collect()
}

/// The members that this call sent out.
fn called(function: &Value, output: &str) -> Vec<Member> {
    let args = function["arguments"].as_str().unwrap_or_default();
    let args: Value = serde_json::from_str(args).unwrap_or_default();
    told(output, |n| {
        let job = args.get("tasks").map_or(&args, |tasks| &tasks[n]);
        Some((job["agent"].as_str()?.into(), None, job["task"].as_str()?.into()))
    })
}

/// The members that went out with this message of the user.
fn with_message(message: &Settings, hands: &[Hand]) -> Vec<Member> {
    let Some(plan) = said(message).and_then(|text| plan::past(text, hands)) else {
        return vec![];
    };
    let parts = message["content"].as_array().into_iter().flatten();
    let mut texts = parts.filter_map(|part| part["text"].as_str());
    let reports = texts
        .find(|text| text.starts_with(LEADS))
        .and_then(|text| text.lines().last());
    told(reports.unwrap_or_default(), |n| {
        let role = plan.roles.get(n)?;
        // one that is not there keeps what the header says of it, and no id
        let there = hands.iter().any(|hand| hand.id == role.id);
        Some((role.name.clone(), there.then(|| role.id.clone()), plan.task.into()))
    })
}
