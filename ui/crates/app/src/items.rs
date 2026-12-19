//! What was said and done in one chat, as a list in the order of the screen.

use std::ops::Deref;

use waja_protocol::{self as protocol, StepState};

use crate::event::Way;

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    User {
        id: u64,
        text: String,
        state: Sent,
    },
    /// What the model said; not `whole` while it comes, or when it broke off.
    Assistant {
        text: String,
        whole: bool,
    },
    /// A step with the number its program gave it; 0 for one from before the app had the chat. How
    /// that one ended is [`StepState::Unknown`], as for one whose program ended first.
    Step {
        id: u64,
        tool: String,
        text: String,
        state: StepState,
        output: String,
    },
}

/// What became of a message of the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sent {
    /// It waits for the model.
    Queued,
    Read,
    /// It never got to the model, and can be sent again.
    Lost,
}

/// The list. It is read as a slice.
#[derive(Debug, Default)]
pub struct Items {
    all: Vec<Item>,
    reply: Reply,
}

/// How far the last [`Item::Assistant`] has come, while that still matters.
#[derive(Debug, Default, PartialEq)]
enum Reply {
    /// It is over.
    #[default]
    None,
    /// Nobody has counted it yet: when the provider breaks off, it is void.
    Loose,
    /// It was counted and stays; its whole text follows.
    Counted,
}

impl Deref for Items {
    type Target = [Item];

    fn deref(&self) -> &[Item] {
        &self.all
    }
}

impl Items {
    // ---- the user ----

    pub(crate) fn say(&mut self, id: u64, text: String) {
        let state = Sent::Queued;
        self.all.push(Item::User { id, text, state });
    }

    pub(crate) fn mark(&mut self, numbers: impl IntoIterator<Item = u64>, sent: Sent) {
        for number in numbers {
            for item in &mut self.all {
                if let Item::User { id, state, .. } = item
                    && *id == number
                {
                    *state = sent;
                }
            }
        }
    }

    /// Takes a lost message out of the list, for it to be sent again.
    pub(crate) fn take_lost(&mut self, number: u64) -> Option<String> {
        let lost = |item: &Item| matches!(item, Item::User { id, state: Sent::Lost, .. } if *id == number);
        let at = self.all.iter().position(lost)?;
        match self.all.remove(at) {
            Item::User { text, .. } => Some(text),
            _ => None,
        }
    }

    // ---- the model ----

    /// The place of what it said last. A message of the user may stand behind it.
    fn last_said(&self) -> Option<usize> {
        self.all.iter().rposition(|item| matches!(item, Item::Assistant { .. }))
    }

    /// What it says now, while that is not whole.
    fn coming(&mut self) -> Option<(&mut String, &mut bool)> {
        let at = self.last_said().filter(|_| self.reply != Reply::None)?;
        match self.all.get_mut(at) {
            Some(Item::Assistant { text, whole }) if !*whole => Some((text, whole)),
            _ => None,
        }
    }

    /// A piece of a reply came.
    pub(crate) fn piece(&mut self, more: &str) {
        let same = self.reply == Reply::Loose;
        match self.coming() {
            Some((text, _)) if same => text.push_str(more),
            _ => {
                let text = more.to_string();
                self.all.push(Item::Assistant { text, whole: false });
            }
        }
        self.reply = Reply::Loose;
    }

    /// The whole text of a reply came, with pieces before it or without.
    pub(crate) fn whole(&mut self, all: String) {
        if let Some((text, whole)) = self.coming() {
            (*text, *whole) = (all, true);
        } else {
            self.all.push(Item::Assistant { text: all, whole: true });
        }
        if self.reply == Reply::Counted {
            self.reply = Reply::None;
        }
    }

    /// The provider counted the reply, so it is one.
    pub(crate) fn count(&mut self) {
        if self.reply == Reply::Loose {
            self.reply = Reply::Counted;
        }
    }

    /// The reply broke off, and comes again from its start.
    pub(crate) fn take_back(&mut self) {
        if self.reply == Reply::Loose
            && let Some(at) = self.last_said()
        {
            self.all.remove(at);
        }
        self.reply = Reply::None;
    }

    // ---- its steps ----

    /// Takes in how a step stands. True when it begins one. A step is known by its number only while
    /// it runs, and none runs beyond its turn, so it cannot be taken for one of another program.
    pub(crate) fn step(&mut self, step: protocol::Step) -> bool {
        self.reply = Reply::None;
        let this =
            |item: &&mut Item| matches!(item, Item::Step { id, state: StepState::Running, .. } if *id == step.id);
        match (step.state, self.all.iter_mut().rev().find(this)) {
            (StepState::Unknown, _) | (StepState::Running, Some(_)) => {}
            (StepState::Running, None) => {
                self.all.push(Item::Step {
                    id: step.id,
                    tool: step.tool.unwrap_or_default(),
                    text: step.text.unwrap_or_default(),
                    state: StepState::Running,
                    output: String::new(),
                });
                return true;
            }
            (ended, Some(Item::Step { state, output, .. })) => {
                *state = ended;
                *output = step.output.unwrap_or_default();
            }
            _ => {} // the end of nothing
        }
        false
    }

    /// The text of the latest step that runs.
    pub(crate) fn running(&self) -> Option<&str> {
        self.all.iter().rev().find_map(|item| match item {
            Item::Step {
                text,
                state: StepState::Running,
                ..
            } => Some(text.as_str()),
            _ => None,
        })
    }

    /// No turn runs any more: nothing more is said, and how a step ended that still runs here is not
    /// known.
    pub(crate) fn rest(&mut self) {
        self.reply = Reply::None;
        for item in &mut self.all {
            if let Item::Step { state, .. } = item
                && *state == StepState::Running
            {
                *state = StepState::Unknown;
            }
        }
    }

    // ---- what was said before ----

    /// Puts what `waja` has kept ahead of the list.
    pub(crate) fn put_before(&mut self, told: Vec<protocol::Item>, way: &mut Way) {
        let here = std::mem::take(&mut self.all);
        self.all = told.into_iter().map(|item| kept(item, way)).collect();
        self.all.extend(here);
    }

    /// Takes what `waja` has kept in place of the list. It knows nothing of the lost messages, so
    /// they stay, at the end.
    pub(crate) fn replace(&mut self, told: Vec<protocol::Item>, way: &mut Way) {
        self.all
            .retain(|item| matches!(item, Item::User { state: Sent::Lost, .. }));
        self.put_before(told, way);
    }
}

fn kept(item: protocol::Item, way: &mut Way) -> Item {
    match item {
        protocol::Item::User { text } => Item::User {
            id: way.number(),
            text,
            state: Sent::Read,
        },
        protocol::Item::Assistant { text } => Item::Assistant { text, whole: true },
        protocol::Item::Step { tool, text, output } => Item::Step {
            id: 0,
            tool,
            text,
            state: StepState::Unknown,
            output,
        },
    }
}
