//! The permission rules that hold in the folder for new chats, as `waja` has told them.

use waja_protocol::RuleFile;

use super::Shell;
use super::commands::Question;
use crate::event::Way;

impl Shell {
    /// The files with rules, those that count most first. A later question that fails leaves them.
    pub fn rules(&self) -> Option<&[RuleFile]> {
        self.rules.as_deref()
    }

    pub fn reads_rules(&self) -> bool {
        self.calls.asks(Question::Rules)
    }

    /// Why nothing was told of the rules.
    pub fn no_rules(&self) -> Option<&str> {
        self.failed.why(Question::Rules)
    }

    /// The files are read anew, unless that goes on already.
    pub(super) fn read_rules(&mut self, way: &mut Way) {
        if !self.reads_rules() {
            self.ask(Question::Rules, way);
        }
    }

    /// Another folder has other rules.
    pub(super) fn forget_rules(&mut self) {
        self.rules = None;
        self.calls.forget(Question::Rules);
        self.failed.remove(Question::Rules);
    }
}
