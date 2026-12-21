//! Runtime-owned receipts survive summarization without copying commands,
//! worker assignments or outputs into durable checkpoint metadata.
use crate::{chat, terminal};
use serde::{Deserialize, Serialize};
use std::{cell::RefCell, rc::Rc};
use waja_core::{App, hooks::Setup};
use waja_util::id::random_hex;

const LIMIT: usize = 20;

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Status {
    Running,
    ResultPending,
    Completed,
    Failed,
    Interrupted,
    NoLongerActive,
}

#[derive(Clone, Serialize, Deserialize)]
struct Job {
    id: String,
    status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    session: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    chat_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    role: Option<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Jobs {
    terminals: Vec<Job>,
    workers: Vec<Job>,
}

#[derive(Default)]
struct Registry(RefCell<Vec<Job>>);

pub(super) fn setup(setup: &mut Setup) {
    waja_core::commands::register(
        setup,
        waja_core::commands::Command {
            name: "jobs",
            description: "Show terminal and worker status from the current runtime and checkpoint",
            options: &[(
                "resolve",
                "Record an externally verified result for an interrupted call",
            )],
            aliases: &[],
            run: |app, args| {
                Box::pin(async move {
                    if let Some(input) = args.strip_prefix("resolve ") {
                        return crate::tools::resolve_job(app, input);
                    }
                    let note = super::compaction::jobs(app)
                        .notice()
                        .unwrap_or_else(|| "No background jobs.".to_owned());
                    waja_core::ui::write(app, &note)
                })
            },
        },
    );
    setup.after(&chat::END, 0, |app, _| {
        app.state::<Registry>().0.borrow_mut().clear();
        Ok(())
    });
}

/// A supervisor holds this guard through review and worktree cleanup.
pub struct Worker {
    registry: Rc<Registry>,
    id: String,
}

impl Worker {
    pub fn start(app: &App, role: &str) -> Self {
        let id = random_hex(8);
        let registry = app.state::<Registry>();
        {
            let mut list = registry.0.borrow_mut();
            list.insert(
                0,
                Job {
                    id: id.clone(),
                    role: Some(role.chars().take(80).collect()),
                    session: None,
                    chat_id: None,
                    status: Status::Running,
                },
            );
            list.truncate(LIMIT);
        }
        Self { registry, id }
    }

    fn update(&self, change: impl FnOnce(&mut Job)) {
        if let Some(job) = self.registry.0.borrow_mut().iter_mut().find(|j| j.id == self.id) {
            change(job);
        }
    }

    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    pub fn attach(&self, chat_id: &str) {
        self.update(|job| job.chat_id = Some(chat_id.to_owned()));
    }

    pub fn finish(&self, ok: bool) {
        self.update(|job| job.status = if ok { Status::Completed } else { Status::Failed });
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.update(|job| {
            if job.status == Status::Running {
                job.status = Status::Interrupted
            }
        });
    }
}

impl Jobs {
    pub(super) fn empty(&self) -> bool {
        self.terminals.is_empty() && self.workers.is_empty()
    }

    pub(super) fn current(app: &App, previous: Option<&Self>) -> Self {
        let mut terminals = Vec::new();
        for (number, session) in terminal::sessions(app) {
            if !session.background.get() {
                continue;
            }
            session.shell.absorb();
            let status = if session.shell.busy() && session.shell.exited().is_none() {
                Status::Running
            } else {
                Status::ResultPending
            };
            terminals.push(Job {
                id: session.job_id.borrow().clone(),
                session: Some(number),
                role: None,
                chat_id: None,
                status,
            });
            if terminals.len() == LIMIT {
                break;
            }
        }
        for s in terminal::host::sessions(app).into_iter().filter(|s| s.background) {
            if terminals.len() >= LIMIT {
                break;
            }
            terminals.push(Job {
                id: s.job,
                session: Some(s.number),
                role: None,
                chat_id: None,
                status: if s.running {
                    Status::Running
                } else {
                    Status::ResultPending
                },
            });
        }
        let mut workers = app.state::<Registry>().0.borrow().clone();
        // Job files are authoritative across CLI restarts. Do not mark a
        // collectible continuation inactive just because its worker exited.
        for id in crate::tools::code_jobs(app) {
            if let Some(job) = workers.iter_mut().find(|j| j.id == id) {
                if job.status != Status::Running {
                    job.status = Status::ResultPending
                }
            } else {
                workers.insert(
                    0,
                    Job {
                        id,
                        status: Status::ResultPending,
                        session: None,
                        chat_id: None,
                        role: Some("code_mode".into()),
                    },
                );
            }
        }
        workers.truncate(LIMIT);
        if let Some(old) = previous {
            // Session numbers are reusable. Never revive a shell or worker
            // based on an old summary or a matching terminal number.
            for (live, saved) in [(&mut terminals, &old.terminals), (&mut workers, &old.workers)] {
                for job in saved {
                    if live.len() >= LIMIT {
                        break;
                    }
                    if !live.iter().any(|j| j.id == job.id) && job.status != Status::NoLongerActive {
                        let mut receipt = job.clone();
                        if matches!(receipt.status, Status::Running | Status::ResultPending) {
                            receipt.status = Status::NoLongerActive;
                        }
                        live.push(receipt);
                    }
                }
            }
        }
        Self { terminals, workers }
    }

    pub(super) fn notice(&self) -> Option<String> {
        if self.empty() {
            return None;
        }
        // Keep internal receipt IDs for reconciliation. Once a worker has
        // a chat, the model should see just its one addressable ID.
        let mut view = serde_json::to_value(self).ok()?;
        for worker in view["workers"].as_array_mut()? {
            if worker.get("chat_id").is_some() {
                worker.as_object_mut()?.remove("id");
            }
        }
        Some(format!(
            "[system] Current job status supersedes the summary. Only running jobs remain active. Result-pending terminals report automatically. Use wait with the existing id to resume or collect a result-pending code_mode worker. Never wait for or restart inactive jobs. No longer active does not imply success. Up to 20 per group.\n{}",
            view
        ))
    }
}
