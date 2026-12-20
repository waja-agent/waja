//! One supervisor stream per chat. Step IDs are local to the program. Never infer
//! relationships from a role, a model's response or the order of completions.
use waja_protocol::{Agent, Step, StepState};

#[derive(Default, Debug)]
pub(crate) struct Run {
    pub workers: Vec<Worker>,
    pub limit: u64,
}

#[derive(Debug)]
pub(crate) struct Worker {
    pub id: u64,
    pub parent: Option<u64>,
    pub depth: u64,
    pub role: String,
    pub task: String,
    pub tree: Option<String>,
    pub history: Vec<(f64, String)>,
    pub status: Status,
    pub report: String,
    pub took: Option<f64>,
    began: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    Active,
    Waiting,
    Approval,
    Done,
    Failed,
    Stopped,
}

impl Worker {
    pub fn active(&self) -> bool {
        matches!(self.status, Status::Active | Status::Approval | Status::Waiting)
    }

    pub fn activity(&self) -> &str {
        self.history.last().map_or("", |(_, text)| text)
    }

    fn record(&mut self, now: f64, status: Status, text: String) {
        self.status = status;
        if self.activity() != text {
            if self.history.len() == 32 {
                self.history.remove(0);
            }
            self.history.push(((now - self.began).max(0.), text));
        }
    }
}

impl Run {
    pub fn find(&self, id: u64) -> Option<&Worker> {
        self.workers.iter().find(|w| w.id == id)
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
                task,
                tree: None,
                history: Vec::new(),
                status: Status::Active,
                report: String::new(),
                took: None,
                began: now,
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
        let (status, label) = match e.phase.as_str() {
            "start" => (Status::Active, "กำลังเตรียมงาน"),
            "checkout" => {
                w.tree = e.worktree;
                (Status::Active, "แยก Git Worktree แล้ว")
            }
            "model" => (Status::Active, "กำลังประมวลผล"),
            "writing" => (Status::Active, "กำลังตอบ"),
            "tool" => (Status::Active, "ใช้เครื่องมือ"),
            "approval" => (Status::Approval, "รออนุมัติ"),
            "children" => (Status::Waiting, "รอผลจากลูกทีม"),
            "resume" => (Status::Waiting, "รอคิวทำงานต่อ"),
            "retry" => (Status::Waiting, "รอเชื่อมต่อ API อีกครั้ง"),
            "cleanup" => (Status::Active, "ตรวจ Git Worktree"),
            _ => return,
        };
        let detail = match e.tool {
            Some(tool) if matches!(e.phase.as_str(), "tool" | "approval") => format!("{label} · {tool}"),
            _ => label.into(),
        };
        w.record(now, status, detail);
    }

    pub fn finish(&mut self, step: &Step, now: f64, stopping: bool) {
        if step.state == StepState::Running {
            return;
        }
        if let Some(w) = self.workers.iter_mut().find(|w| w.id == step.id && w.active()) {
            w.took = step.took;
            w.report = step.output.clone().unwrap_or_default();
            let (status, label) = match step.state {
                StepState::Ok => (Status::Done, "เสร็จแล้ว"),
                StepState::Failed if !stopping => (Status::Failed, "ไม่สำเร็จ"),
                _ => (Status::Stopped, "หยุดแล้ว"),
            };
            w.record(now, status, label.into());
        }
    }

    pub fn stop(&mut self, now: f64) {
        for w in self.workers.iter_mut().filter(|w| w.active()) {
            w.record(now, Status::Stopped, "หยุดแล้ว".into());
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
