//! Only the private member transport multiplexes supervisor requests. Neither model text
//! nor a front-end message can initiate a dispatch. The normal tool gate runs first.
use super::*;
use std::collections::BTreeMap;
use tokio::sync::oneshot;

const TAG: &str = "@waja-worker ";
#[derive(Default)]
pub(crate) struct Relay {
    roles: RefCell<Vec<&'static str>>,
    pending: RefCell<BTreeMap<u64, oneshot::Sender<String>>>,
}

impl Relay {
    pub fn init(&self, ids: &str) -> Result<()> {
        let roles = ids
            .chars()
            .map(|c| {
                c.to_digit(10)
                    .and_then(|id| ROLES.get(id as usize))
                    .map(|r| r.0)
                    .ok_or_else(|| Error::Runtime("Invalid member roles".into()))
            })
            .collect::<Result<Vec<_>>>()?;
        self.roles.replace(roles);
        Ok(())
    }

    pub fn roles(&self) -> Vec<&'static str> {
        self.roles.borrow().clone()
    }

    pub fn receive(&self, line: &str) -> Result<bool> {
        if self.roles.borrow().is_empty() {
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
        let tasks = tasks.iter().map(|j| (j.role, &j.task)).collect::<Vec<_>>();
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
