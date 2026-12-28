//! Who works in a room next, and when it is enough. A message of the user, or a question of an agent, is a
//! task of the one that is asked. A task has a turn; when it asked somebody in it, it sleeps until every
//! answer is there and has another one. What it says in the turn that waits for nobody is its answer.
//!
//! Nothing here touches the system: the keeper asks what comes next and says what became of it.

use std::collections::BTreeMap;

use waja_protocol::{LineKind, NoReply, RoomCause};

/// How often an agent asks the same one, for one message of the user.
pub const SAME: usize = 3;
/// How many questions may stand on each other.
pub const DEEP: usize = 3;
/// How many turns a message of the user may have by itself. When something was cut off, one more sums up.
pub const TURNS: usize = 12;

pub type Task = u64;

/// A turn that can begin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Go {
    pub task: Task,
    pub agent: String,
    pub cause: RoomCause,
    /// The lines that wake it.
    pub about: Vec<u64>,
    /// The message of the user that it all began with.
    pub request: u64,
}

/// Why somebody is told something instead of being asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cut {
    /// They wait for the answer of the one that asks.
    Back,
    Same,
    Deep,
    Turns,
    /// Who sums up asks nobody.
    SumUp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Said,
    Failed,
    Stopped,
}

/// What the last words of a turn are on the board.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Says {
    pub kind: LineKind,
    pub to: Vec<String>,
    pub about: Option<u64>,
}

#[derive(Clone, Debug)]
struct Work {
    id: Task,
    agent: String,
    /// The task that asked. `None` is the user.
    asker: Option<(Task, String)>,
    /// The line that asked.
    asked: u64,
    /// The message of the user that it all began with.
    request: u64,
    deep: usize,
    stage: Stage,
    cause: RoomCause,
    /// How many answers are missing.
    waits: usize,
    /// The lines that it has not been told of.
    news: Vec<u64>,
    /// Whether it was tried once more by itself.
    again: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// Since when: the older one goes first.
    Ready(u64),
    Works,
    Sleeps,
    /// It has not answered, and the user is to say what comes of that. With the line that says how it ended.
    Silent(Option<u64>),
}

impl Work {
    /// It is asked anew from here on.
    fn begins(&mut self, since: u64) {
        (self.stage, self.cause) = (Stage::Ready(since), RoomCause::Question);
        self.news = vec![self.asked];
    }
}

/// The tasks of one room.
#[derive(Debug)]
pub struct Talk {
    lead: Option<String>,
    works: Vec<Work>,
    count: u64,
    /// The last message of the user, and what it has had.
    message: u64,
    turns: usize,
    /// How many of them there may be.
    most: usize,
    no_reply: NoReply,
    asked: BTreeMap<(String, String), usize>,
    /// Whether something was cut off that nobody has summed up yet.
    cut: bool,
}

impl Talk {
    pub fn new(lead: Option<String>) -> Talk {
        Talk {
            lead,
            works: Vec::new(),
            count: 0,
            message: 0,
            turns: 0,
            most: TURNS,
            no_reply: NoReply::GoOn,
            asked: BTreeMap::new(),
            cut: false,
        }
    }

    /// What the user has set: how many turns a message may have, and what comes of one that does not answer.
    pub fn rules(&mut self, handoffs: usize, no_reply: NoReply) {
        (self.most, self.no_reply) = (handoffs, no_reply);
        if no_reply == NoReply::GoOn {
            for (task, _) in self.silent() {
                self.answer(task, false);
            }
        }
        self.settle(); // there may be no turn left for those that wait for theirs
    }

    /// Another one answers what calls nobody.
    pub fn leads(&mut self, lead: Option<String>) {
        self.lead = lead;
    }

    fn next(&mut self) -> u64 {
        self.count += 1;
        self.count
    }

    fn find(&self, task: Task) -> Option<&Work> {
        self.works.iter().find(|work| work.id == task)
    }

    fn find_mut(&mut self, task: Task) -> Option<&mut Work> {
        self.works.iter_mut().find(|work| work.id == task)
    }

    fn add(&mut self, agent: &str, asker: Option<(Task, String)>, asked: u64, cause: RoomCause) {
        let above = asker.as_ref().and_then(|(task, _)| self.find(*task));
        let (deep, request) = above.map_or((0, asked), |above| (above.deep + 1, above.request));
        let id = self.next();
        self.works.push(Work {
            id,
            agent: agent.into(),
            asker,
            asked,
            request,
            deep,
            stage: Stage::Ready(id),
            cause,
            waits: 0,
            news: vec![asked],
            again: false,
        });
    }

    /// The user writes to these. The count begins anew; what goes on goes on.
    pub fn user(&mut self, seq: u64, to: &[String]) {
        (self.message, self.turns, self.cut) = (seq, 0, false);
        self.asked.clear();
        self.works
            .retain(|work| work.cause != RoomCause::SumUp || work.stage == Stage::Works);
        for agent in to {
            self.add(agent, None, seq, RoomCause::User);
        }
    }

    /// Whether this task may wake `to`.
    pub fn may_ask(&self, task: Task, to: &str) -> Result<(), Cut> {
        let Some(work) = self.find(task) else {
            return Err(Cut::Turns);
        };
        let times = self.asked.get(&(work.agent.clone(), to.into()));
        if work.cause == RoomCause::SumUp {
            Err(Cut::SumUp)
        } else if work.asker.as_ref().is_some_and(|(_, agent)| agent == to) {
            Err(Cut::Back)
        } else if work.deep >= DEEP {
            Err(Cut::Deep)
        } else if times.is_some_and(|times| *times >= SAME) {
            Err(Cut::Same)
        } else if self.turns >= self.most {
            Err(Cut::Turns)
        } else {
            Ok(())
        }
    }

    /// It has asked, with this line.
    pub fn asked(&mut self, task: Task, to: &str, seq: u64) {
        let Some(work) = self.find_mut(task) else { return };
        work.waits += 1;
        let agent = work.agent.clone();
        *self.asked.entry((agent.clone(), to.into())).or_default() += 1;
        self.add(to, Some((task, agent)), seq, RoomCause::Question);
    }

    /// Something was not done, for this reason. At a limit somebody sums up when all is quiet.
    pub fn cut(&mut self, why: Cut) {
        self.cut |= matches!(why, Cut::Same | Cut::Deep | Cut::Turns);
    }

    /// Whether this task may begin a thread, whose first turn counts among the others.
    pub fn may_thread(&self, task: Task) -> Result<(), Cut> {
        match self.find(task) {
            Some(work) if work.cause == RoomCause::SumUp => Err(Cut::SumUp),
            Some(_) if self.turns < self.most => Ok(()),
            _ => Err(Cut::Turns),
        }
    }

    pub fn threaded(&mut self, _task: Task) {
        self.turns += 1;
    }

    /// The turns that could begin, the oldest first, one for each agent that does not work.
    pub fn ready(&self) -> Vec<Go> {
        let mut ready: Vec<(u64, &Work)> = Vec::new();
        for work in &self.works {
            let Stage::Ready(since) = work.stage else { continue };
            let ends = self.turns >= self.most && work.cause != RoomCause::SumUp;
            if ends || self.works(&work.agent) {
                continue;
            }
            match ready.iter_mut().find(|(_, other)| other.agent == work.agent) {
                Some(first) if since < first.0 => *first = (since, work),
                Some(_) => {}
                None => ready.push((since, work)),
            }
        }
        ready.sort_by_key(|(since, _)| *since);
        let go = |(_, work): (u64, &Work)| Go {
            task: work.id,
            agent: work.agent.clone(),
            cause: work.cause,
            about: work.news.clone(),
            request: work.request,
        };
        ready.into_iter().map(go).collect()
    }

    fn works(&self, agent: &str) -> bool {
        let mut works = self.works.iter();
        works.any(|work| work.agent == agent && work.stage == Stage::Works)
    }

    /// Its turn has begun, and it is told of all that has woken it.
    pub fn began(&mut self, task: Task) {
        let Some(work) = self.find_mut(task) else { return };
        work.stage = Stage::Works;
        work.news.clear();
        if work.cause != RoomCause::SumUp {
            self.turns += 1;
        }
    }

    /// What the last words of its turn are when it ends like this.
    pub fn says(&self, task: Task, end: End) -> Says {
        let Some(work) = self.find(task) else {
            return Says {
                kind: LineKind::Message,
                to: vec![],
                about: None,
            };
        };
        // also for an answer that came while it worked: it has not read it
        if end == End::Said && (work.waits > 0 || !work.news.is_empty()) {
            return Says {
                kind: LineKind::Message,
                to: vec![],
                about: None,
            };
        }
        Says {
            kind: LineKind::Reply,
            to: work.asker.iter().map(|(_, agent)| agent.clone()).collect(),
            about: Some(work.asked),
        }
    }

    /// Its turn has ended, or never came, and this line says so.
    pub fn ended(&mut self, task: Task, end: End, seq: Option<u64>) {
        let Some(at) = self.works.iter().position(|work| work.id == task) else {
            return;
        };
        let since = self.next();
        let work = &mut self.works[at];
        if end == End::Said && work.waits > 0 {
            work.stage = Stage::Sleeps;
        } else if end == End::Said && !work.news.is_empty() {
            (work.stage, work.cause) = (Stage::Ready(since), RoomCause::Replies);
        } else if end == End::Failed && self.is_awaited(at) && self.turns < self.most {
            self.fails(at, since, seq);
        } else {
            let work = self.works.remove(at);
            self.answers(&work, since, seq);
        }
        self.settle();
    }

    /// Whether another agent waits for the answer of this one, and more than its end is to come of it.
    fn is_awaited(&self, at: usize) -> bool {
        let work = &self.works[at];
        let asker = work.asker.as_ref().and_then(|(task, _)| self.find(*task));
        asker.is_some() && self.no_reply != NoReply::GoOn
    }

    /// It has not answered: it is tried once more, or the user is asked.
    fn fails(&mut self, at: usize, since: u64, seq: Option<u64>) {
        let tries = self.no_reply == NoReply::Retry && !self.works[at].again;
        let work = &mut self.works[at];
        // what it had asked itself is answered to nobody any more
        work.id = since;
        work.waits = 0;
        work.stage = Stage::Silent(seq);
        if tries {
            work.again = true;
            work.begins(since);
        }
    }

    /// Those that have not answered another one, which waits until the user says what comes of it.
    pub fn silent(&self) -> Vec<(Task, String)> {
        let silent = self.works.iter().filter(|work| matches!(work.stage, Stage::Silent(_)));
        silent.map(|work| (work.id, work.agent.clone())).collect()
    }

    /// What comes of one that is silent: it is asked `again`, or who has asked goes on without it.
    pub fn answer(&mut self, task: Task, again: bool) {
        let Some(at) = self.works.iter().position(|work| work.id == task) else {
            return;
        };
        let Stage::Silent(seq) = self.works[at].stage else {
            return;
        };
        let since = self.next();
        if again {
            self.works[at].begins(since);
            return;
        }
        let work = self.works.remove(at);
        self.answers(&work, since, seq);
        self.settle();
    }

    /// The one that asked for it gets its answer, and goes on when it was the last one that is missing.
    fn answers(&mut self, work: &Work, since: u64, seq: Option<u64>) {
        let Some((asker, _)) = &work.asker else { return };
        let Some(asker) = self.find_mut(*asker) else { return };
        asker.waits = asker.waits.saturating_sub(1);
        asker.news.extend(seq);
        if asker.waits == 0 && asker.stage == Stage::Sleeps {
            (asker.stage, asker.cause) = (Stage::Ready(since), RoomCause::Replies);
        }
    }

    /// When nobody works any more: what has no turn left is given up, and what was cut off is summed up.
    fn settle(&mut self) {
        // nobody waits for the answer of a silent one whose asker is over
        while let Some(at) = self.works.iter().position(|work| {
            let asker = work.asker.as_ref().and_then(|(task, _)| self.find(*task));
            matches!(work.stage, Stage::Silent(_)) && asker.is_none()
        }) {
            self.works.remove(at);
        }
        if self.works.iter().any(|work| work.stage == Stage::Works) {
            return;
        }
        let sums = |work: &Work| work.cause == RoomCause::SumUp;
        if self.turns >= self.most && self.works.iter().any(|work| !sums(work)) {
            self.works.retain(sums);
            self.cut = true;
        }
        if self.cut
            && self.works.is_empty()
            && let Some(lead) = self.lead.clone()
        {
            self.cut = false;
            self.add(&lead, None, self.message, RoomCause::SumUp);
        }
    }

    /// The tasks of an agent, and whether each has its turn now.
    pub fn of(&self, agent: &str) -> Vec<(Task, bool)> {
        let own = self.works.iter().filter(|work| work.agent == agent);
        own.map(|work| (work.id, work.stage == Stage::Works)).collect()
    }

    /// Nobody is woken any more. Those that work are still to end.
    pub fn stop(&mut self) {
        self.cut = false;
        self.works.retain(|work| work.stage == Stage::Works);
        for work in &mut self.works {
            work.waits = 0;
            work.news.clear();
        }
    }

    /// How many turns the last message of the user has had.
    pub fn turns(&self) -> usize {
        self.turns
    }

    pub fn goes_on(&self) -> bool {
        !self.works.is_empty()
    }

    /// Whether nothing happens until the user does something.
    pub fn rests(&self) -> bool {
        let goes = |work: &Work| matches!(work.stage, Stage::Works | Stage::Ready(_));
        !self.works.iter().any(goes)
    }
}
