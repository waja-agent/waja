//! Only the private member transport multiplexes supervisor requests. Neither model text
//! nor a front-end message can initiate a dispatch. The normal tool gate runs first.
use super::*;
use std::collections::BTreeMap;
use tokio::sync::oneshot;

const TAG: &str = "@waja-worker ";
#[derive(Default)]
pub(crate) struct Relay {
    hands: RefCell<Vec<Hand>>,
    /// Whether the leader is a Waja from before agents, which knows its members by their names.
    old: std::cell::Cell<bool>,
    pending: RefCell<BTreeMap<u64, oneshot::Sender<String>>>,
}

impl Relay {
    pub fn init(&self, app: &App, team: &str) -> Result<()> {
        if team.is_empty() {
            return Ok(());
        }
        let hands = hands(app);
        let (ids, old) = plan::members(team);
        let found = ids.iter().map(|id| hands.iter().find(|hand| hand.id == *id).cloned());
        let found: Option<Vec<_>> = found.collect();
        self.hands
            .replace(found.ok_or_else(|| Error::Runtime("Invalid member roles".into()))?);
        self.old.set(old);
        Ok(())
    }

    pub fn hands(&self) -> Vec<Hand> {
        self.hands.borrow().clone()
    }

    pub fn receive(&self, line: &str) -> Result<bool> {
        if self.hands.borrow().is_empty() {
            return Ok(false);
        }
        let Some(raw) = line.strip_prefix(TAG) else {
            return Ok(false);
        };
        let (id, text): (u64, String) = serde_json::from_str(raw)?;
        if let Some(reply) = self.pending.borrow_mut().remove(&id) {
            let _ = reply.send(text);
        }
        Ok(true)
    }

    pub(super) async fn request(&self, app: &App, tasks: &[Job]) -> Result<String> {
        let id = tools::step()
            .ok_or_else(|| Error::Runtime("Missing delegation step".into()))?
            .id;
        let (send, receive) = oneshot::channel();
        self.pending.borrow_mut().insert(id, send);
        let old = self.old.get();
        let who = |hand: &Hand| if old { hand.name.clone() } else { hand.id.clone() };
        let tasks = tasks.iter().map(|j| (who(&j.hand), &j.task)).collect::<Vec<_>>();
        app.terminal().write(&format!("{TAG}{}\n", json!([id, tasks])));
        let stop = kernel::cancel(app);
        let result = tokio::select! {
            ()=stop.cancelled()=>Err(Error::Interrupted{partial:None}),
            result=receive=>result.map_err(|_|Error::Runtime("Supervisor disconnected".into())),
        };
        self.pending.borrow_mut().remove(&id);
        result
    }
}

pub(super) fn request(line: &str) -> Option<&str> {
    line.strip_prefix(TAG)
}
pub(super) fn reply(id: u64, text: &str) -> String {
    format!("{TAG}{}", json!([id, text]))
}
