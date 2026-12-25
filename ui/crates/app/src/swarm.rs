//! One supervisor stream per chat. Step IDs are local to the program. Never infer
//! relationships from a role, a model's response or the order of completions.
use waja_protocol::{Agent, Member, Step, StepState};

#[derive(Default, Debug)]
pub(crate) struct Run {
    pub workers: Vec<Worker>,
    pub limit: u64,
    /// Its turn is not the last one any more: who is sent out next belongs to another team.
    pub over: bool,
    /// It is from before the times of a team were kept.
    pub untimed: bool,
}

#[derive(Debug)]
pub(crate) struct Worker {
    pub id: u64,
    pub parent: Option<u64>,
    pub depth: u64,
    pub role: String,
    /// The lasting agent that it is.
    #[cfg_attr(not(test), expect(dead_code, reason = "its face is not drawn yet"))]
    pub agent: Option<String>,
    pub task: String,
    pub tree: Option<String>,
    pub history: Vec<Past>,
    pub status: Status,
    pub doing: Doing,
    pub report: String,
    pub review: Option<Review>,
    pub corrections: usize,
    pub took: Option<f64>,
    began: f64,
    /// The number of its step in the list of the chat. Its `id` is one of its program only.
    item: Option<u64>,
}

/// Something a worker did, in seconds since it began.
#[derive(Debug)]
pub(crate) struct Past {
    pub at: f64,
    pub doing: Doing,
    pub text: String,
}

/// What a worker does, closer than its [`Status`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Doing {
    Prepare,
    Think,
    Tool,
    Write,
    Check,
    Fix,
    Ask,
    /// It gave work to others and waits for them.
    Team,
    /// It waits for its turn, or to try again.
    Queue,
    Done,
    Partial,
    Failed,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    Active,
    Checking,
    Correcting,
    Waiting,
    Approval,
    Done,
    Partial,
    Failed,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Review {
    Passed,
    Rejected,
    Unknown,
}

impl Doing {
    /// Whether it takes time.
    pub fn goes_on(self) -> bool {
        !matches!(self, Self::Done | Self::Partial | Self::Failed | Self::Stopped)
    }

    pub fn status(self) -> Status {
        match self {
            Self::Prepare | Self::Think | Self::Tool | Self::Write => Status::Active,
            Self::Check => Status::Checking,
            Self::Fix => Status::Correcting,
            Self::Ask => Status::Approval,
            Self::Team | Self::Queue => Status::Waiting,
            Self::Done => Status::Done,
            Self::Partial => Status::Partial,
            Self::Failed => Status::Failed,
            Self::Stopped => Status::Stopped,
        }
    }
}

impl Status {
    pub fn running(self) -> bool {
        matches!(self, Self::Active | Self::Checking | Self::Correcting)
    }
}

/// Whether this says nothing but whose task it is, what stands in brackets aside.
fn only_names(text: &str, role: &str) -> bool {
    let mut depth = 0_usize;
    let mut left = String::new();
    for c in text.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => left.push(c),
            _ => {}
        }
    }
    let left = left.replace(role, " ").to_lowercase();
    let mut words = left.split(|c: char| c.is_whitespace() || c.is_ascii_punctuation());
    words.all(|word| {
        [
            "",
            "งาน",
            "งานของ",
            "งานสำหรับ",
            "สำหรับ",
            "บทบาท",
            "task",
            "for",
            "role",
            "the",
        ]
        .contains(&word)
    })
}

impl Worker {
    pub fn verification(&self) -> Option<&'static str> {
        match self.review {
            Some(Review::Passed) if self.corrections > 0 => Some("แก้แล้ว"),
            Some(Review::Passed) => Some("ผ่าน"),
            Some(Review::Rejected) => Some("ไม่ผ่าน"),
            Some(Review::Unknown) => Some("ตรวจไม่ได้"),
            None => None,
        }
    }

    pub fn active(&self) -> bool {
        self.status.running() || matches!(self.status, Status::Approval | Status::Waiting)
    }

    /// How many seconds it has worked by `now`, or did until it was done.
    pub fn lasted(&self, now: Option<f64>) -> f64 {
        let told = self.history.last().map_or(0., |past| past.at);
        let now = now.filter(|_| self.active()).map_or(0., |now| now - self.began);
        told.max(now)
    }

    /// What it is to do, in the paragraph of its task that tells it. A leader may put a heading ahead of that
    /// which only names the role, and the role is shown beside it.
    pub fn duty(&self) -> &str {
        let mut left = self.task.trim();
        while let Some((line, more)) = left.split_once('\n')
            && only_names(line, &self.role)
        {
            left = more.trim_start();
        }
        left.split("\n\n").next().unwrap_or(left)
    }

    pub fn activity(&self) -> &str {
        self.history.last().map_or("", |past| &past.text)
    }

    fn record(&mut self, now: f64, status: Status, doing: Doing, text: String) {
        self.status = status;
        self.doing = doing;
        if self.activity() != text {
            if self.history.len() == 32 {
                self.history.remove(0);
            }
            let at = (now - self.began).max(0.);
            self.history.push(Past { at, doing, text });
        }
    }
}

impl Run {
    /// A team as it was kept with its chat, once its steps are in the list with these numbers.
    pub fn kept(limit: Option<u64>, members: Vec<Member>, items: &[u64]) -> Run {
        let mut run = Run {
            untimed: members.iter().all(|member| member.began.is_none()),
            ..Run::default()
        };
        for (member, item) in members.into_iter().zip(items) {
            let began = member.began.unwrap_or_default();
            let event = |phase: &str| Agent {
                id: member.id,
                parent: member.parent,
                depth: member.depth,
                limit: limit.unwrap_or(1),
                phase: phase.into(),
                role: None,
                agent: None,
                task: None,
                tool: None,
                worktree: None,
            };
            let start = Agent {
                role: Some(member.role.clone()),
                agent: member.agent.clone(),
                task: Some(member.task.clone()),
                ..event("start")
            };
            run.update(start, began);
            let mut last = 0.;
            for did in &member.did {
                last = did.at.unwrap_or(last);
                let tool = did.tool.clone();
                run.update(
                    Agent {
                        tool,
                        ..event(&did.phase)
                    },
                    began + last,
                );
            }
            let step = Step {
                id: member.id,
                state: member.state,
                tool: None,
                text: None,
                took: member.took,
                parent: None,
                again: false,
                diff: None,
                turn: None,
                about: None,
                plan: None,
                output: Some(member.output),
            };
            run.finish(&step, began + member.took.unwrap_or(last));
            run.placed(member.id, *item);
            if let Some(worker) = run.workers.iter_mut().find(|w| w.id == member.id) {
                worker.tree = member.worktree;
            }
        }
        run.limit = limit.unwrap_or_default();
        run.over = true;
        run
    }

    /// The step of a worker is in the list of the chat with this number.
    pub fn placed(&mut self, id: u64, item: u64) {
        if let Some(worker) = self.workers.iter_mut().find(|w| w.id == id) {
            worker.item.get_or_insert(item);
        }
    }

    /// What it is known by in its chat: the number of the step of its first worker.
    pub fn key(&self) -> u64 {
        self.workers.first().and_then(|w| w.item).unwrap_or(u64::MAX)
    }

    /// The numbers of the steps that its workers are.
    pub fn items(&self) -> impl Iterator<Item = u64> {
        self.workers.iter().filter_map(|w| w.item)
    }

    pub fn find(&self, id: u64) -> Option<&Worker> {
        self.workers.iter().find(|w| w.id == id)
    }

    fn began(&self) -> f64 {
        self.workers.iter().map(|w| w.began).fold(f64::MAX, f64::min)
    }

    /// How many seconds after the first one a worker began.
    pub fn since(&self, w: &Worker) -> f64 {
        w.began - self.began()
    }

    /// How many seconds the team has worked by `now`, or did until all were done.
    pub fn lasted(&self, now: Option<f64>) -> f64 {
        let ends = self.workers.iter().map(|w| self.since(w) + w.lasted(now));
        ends.fold(0., f64::max)
    }

    pub fn update(&mut self, e: Agent, now: f64) {
        if !(1..=5).contains(&e.depth) || !(1..=32).contains(&e.limit) {
            return;
        }
        if e.phase == "start" {
            if self.workers.len() >= 128 || self.find(e.id).is_some() {
                return;
            }
            let expected = match e.parent {
                Some(id) => match self.find(id) {
                    Some(p) => p.depth + 1,
                    None => return,
                },
                None => 1,
            };
            if e.depth != expected {
                return;
            }
            let (Some(role), Some(task)) = (e.role, e.task) else {
                return;
            };
            self.workers.push(Worker {
                id: e.id,
                parent: e.parent,
                depth: e.depth,
                role,
                agent: e.agent,
                task,
                tree: None,
                history: Vec::new(),
                status: Status::Active,
                doing: Doing::Prepare,
                report: String::new(),
                review: None,
                corrections: 0,
                took: None,
                began: now,
                item: None,
            });
        }
        let Some(w) = self
            .workers
            .iter_mut()
            .find(|w| w.id == e.id && w.active() && w.depth == e.depth && w.parent == e.parent)
        else {
            return;
        };
        self.limit = e.limit;
        let (status, doing, label) = match e.phase.as_str() {
            "start" => (Status::Active, Doing::Prepare, "กำลังเตรียมงาน"),
            "checkout" => {
                w.tree = e.worktree;
                (Status::Active, Doing::Prepare, "ทำสำเนาทำงานแล้ว")
            }
            "model" => (Status::Active, Doing::Think, "กำลังประมวลผล"),
            "writing" => (Status::Active, Doing::Write, "กำลังตอบ"),
            "tool" => (Status::Active, Doing::Tool, "ใช้เครื่องมือ"),
            "approval" => (Status::Approval, Doing::Ask, "รออนุมัติ"),
            "children" => (Status::Waiting, Doing::Team, "รอผลจากลูกทีม"),
            "resume" => (Status::Waiting, Doing::Queue, "รอคิวทำงานต่อ"),
            "retry" => (Status::Waiting, Doing::Queue, "รอเชื่อมต่อ API อีกครั้ง"),
            "checking_local" => (Status::Checking, Doing::Check, "กำลังตรวจผลคำนวณ"),
            "checking" => (Status::Checking, Doing::Check, "กำลังตรวจคำตอบด้วยโมเดล"),
            "correcting" => {
                if w.status != Status::Correcting {
                    w.corrections += 1;
                }
                let text = format!("กำลังแก้คำตอบครั้งที่ {}", w.corrections);
                w.record(now, Status::Correcting, Doing::Fix, text);
                return;
            }
            // what is left to do takes no time, so it is still where its answer was reviewed
            "verified" => {
                w.review = Some(Review::Passed);
                (Status::Checking, Doing::Check, "ผ่านการตรวจคำตอบ")
            }
            "rejected" => {
                w.review = Some(Review::Rejected);
                (Status::Checking, Doing::Check, "คำตอบยังไม่ผ่านหลังแก้ไข")
            }
            "review_error" => {
                w.review = Some(Review::Unknown);
                (Status::Checking, Doing::Check, "ตรวจยืนยันคำตอบไม่ได้")
            }
            "cleanup" => (w.status, w.doing, "ตรวจสำเนาทำงาน"),
            _ => return,
        };
        let detail = match e.tool {
            Some(tool) if matches!(e.phase.as_str(), "tool" | "approval") => format!("{label} · {tool}"),
            _ => label.into(),
        };
        w.record(now, status, doing, detail);
    }

    pub fn finish(&mut self, step: &Step, now: f64) {
        if step.state == StepState::Running {
            return;
        }
        if let Some(w) = self.workers.iter_mut().find(|w| w.id == step.id && w.active()) {
            w.took = step.took;
            w.report = step.output.clone().unwrap_or_default();
            let (status, doing, label) = match step.state {
                StepState::Ok => (Status::Done, Doing::Done, "เสร็จแล้ว"),
                StepState::Partial => (Status::Partial, Doing::Partial, crate::words::STEP_PARTIAL),
                StepState::Failed => (Status::Failed, Doing::Failed, crate::words::STEP_FAILED),
                _ => (Status::Stopped, Doing::Stopped, crate::words::STEP_STOPPED),
            };
            w.record(now, status, doing, label.into());
        }
    }

    pub fn stop(&mut self, now: f64) {
        for w in self.workers.iter_mut().filter(|w| w.active()) {
            w.record(now, Status::Stopped, Doing::Stopped, crate::words::STEP_STOPPED.into());
        }
    }

    pub fn branch(&self) -> Vec<&Worker> {
        fn append<'a>(workers: &'a [Worker], parent: Option<u64>, out: &mut Vec<&'a Worker>) {
            for worker in workers.iter().filter(|w| w.parent == parent) {
                out.push(worker);
                append(workers, Some(worker.id), out);
            }
        }
        let mut out = Vec::with_capacity(self.workers.len());
        append(&self.workers, None, &mut out);
        out
    }
}

#[cfg(test)]
mod tests {
    use waja_protocol::{Member, StepState};

    use super::Run;

    #[test]
    fn a_restored_team_knows_which_agent_each_worker_was() {
        let member = Member {
            id: 1,
            parent: None,
            depth: 1,
            role: "Ann".into(),
            agent: Some("x1y2z3".into()),
            task: "Look".into(),
            state: StepState::Ok,
            output: String::new(),
            worktree: None,
            began: None,
            took: None,
            did: vec![],
        };
        let run = Run::kept(None, vec![member], &[7]);
        assert_eq!(run.workers[0].agent.as_deref(), Some("x1y2z3"));
    }
}
