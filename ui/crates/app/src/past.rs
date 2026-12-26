//! How the list of a chat stands to what `waja` has kept of it: whether the list holds all of that,
//! and whether `waja` has the last messages that the list shows as read.

#[derive(Debug)]
pub(crate) struct Past {
    /// Whether the list holds all that was said.
    known: bool,
    asked: Option<Asked>,
    /// The messages that a turn took last, until the model shows that it has them. `waja` tells of a
    /// turn a moment before it keeps what it begins with.
    unsure: Vec<u64>,
    /// Those of earlier turns where nobody could tell. They are asked for with the next question.
    open: Vec<u64>,
    /// Whether what the user sent goes out without an answer: it has waited for one in vain.
    waited: bool,
}

/// What the answer is for that is still to come.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Asked {
    /// To take the place of the list.
    List,
    /// To tell whether the last messages were kept.
    Last,
}

/// What an answer is good for.
pub(crate) struct Told {
    /// The messages that may not be in it: those of the last turn, and those from before.
    pub unsure: Vec<u64>,
    pub open: Vec<u64>,
    /// Whether it takes the place of the list.
    pub replaces: bool,
}

impl Past {
    /// The one of a chat that begins here, so the list holds all of it, or of one that does not.
    pub fn new(known: bool) -> Past {
        Past {
            known,
            asked: None,
            unsure: vec![],
            open: vec![],
            waited: false,
        }
    }

    /// Gives other numbers to the messages.
    pub fn renumber(&mut self, mut other: impl FnMut(u64) -> u64) {
        for id in self.unsure.iter_mut().chain(&mut self.open) {
            *id = other(*id);
        }
    }

    /// A turn took a message.
    pub fn takes(&mut self, number: u64) {
        self.unsure.push(number);
    }

    /// The messages that the turn took are kept.
    pub fn settles(&mut self) {
        self.unsure.clear();
    }

    pub fn is_unsure(&self) -> bool {
        !self.unsure.is_empty() || !self.open.is_empty()
    }

    /// Somebody else goes on with the chat. An answer that is still to come is from before that.
    pub fn forget(&mut self) {
        self.known = false;
        self.asked = self.asked.and(Some(Asked::Last));
    }

    /// A turn begins, so an answer that is still to come would not fit to the list.
    pub fn goes_on(&mut self) {
        self.asked = None;
        self.open.append(&mut self.unsure);
    }

    /// Whether what `waja` has kept has to be asked for; then that counts as done.
    pub fn asks(&mut self) -> bool {
        let wanted = match self.known {
            false => Asked::List,
            true if self.is_unsure() => Asked::Last,
            true => return false,
        };
        let asks = self.asked != Some(wanted);
        self.asked = Some(wanted);
        asks
    }

    pub fn is_asked(&self) -> bool {
        self.asked.is_some()
    }

    /// The answer came. `None` when it does not count any more.
    pub fn told(&mut self) -> Option<Told> {
        let replaces = self.asked.take()? == Asked::List;
        self.known |= replaces;
        Some(Told {
            unsure: std::mem::take(&mut self.unsure),
            open: std::mem::take(&mut self.open),
            replaces,
        })
    }

    /// The answer did not come. `waited` says that something waits for it.
    pub fn not_told(&mut self, waited: bool) {
        self.asked = None;
        self.waited = waited;
    }

    /// Whether what waits has waited in vain before; then it goes out now.
    pub fn gives_up(&mut self) -> bool {
        std::mem::take(&mut self.waited)
    }
}
