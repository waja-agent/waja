//! The rooms of an app that has no keeper: `waja --rooms`, a child of the app that runs them as a keeper
//! does, and ends with the app. What the two say goes over its input and output as plain lines. It gets no
//! key and opens no socket, and it sends nothing at a time: that is for the app.

use std::rc::Rc;

use futures_util::StreamExt;
use tokio::sync::mpsc::unbounded_channel;
use tokio::task::spawn_local;
use tokio::time::{Instant, sleep_until, timeout_at};
use waja_core::{App, ui};
use waja_protocol::keeper::decode_to_keeper;
use waja_util::{Result, posix};

use super::boot::Boot;
use super::door::{Event, Events, FAREWELL, Link};
use super::host::{Duty, Host};

/// The number of the one app that there is.
const APP: u64 = 1;

/// Serves the app on the input and output of this process, until the input ends.
pub async fn serve(app: &App) -> Result<()> {
    let boot = Boot::without_key(app).await?;
    let version = boot.version.clone();
    let mut endings = posix::endings()?;
    let (events, mut happens) = unbounded_channel();
    let mut host = Host::new(app, boot, events.clone(), Duty::Rooms);
    host.take(Event::Joined(Link::plain(app, APP), version));
    spawn_local(listen(app.rc(), events));
    while !host.over(Instant::now()) {
        tokio::select! {
            Some(event) = happens.recv() => host.take(event),
            Some(()) = endings.next() => host.end(false),
            () = sleep_until(host.next()) => {}
        }
        host.pass(Instant::now());
    }
    let end = Instant::now() + FAREWELL;
    let _ = timeout_at(end, futures_util::future::join_all(host.farewell())).await;
    Ok(())
}

/// Passes on what the app says. An app that is gone says so with the end of the input.
async fn listen(app: Rc<App>, events: Events) {
    while let Ok(Some(line)) = ui::read_line(&app).await {
        // an app of a later version may say what cannot be read here
        if let Ok(said) = decode_to_keeper(&line) {
            let _ = events.send(Event::Said(APP, said));
        }
    }
    let _ = events.send(Event::Left(APP));
}
