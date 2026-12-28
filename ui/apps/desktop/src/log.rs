//! What happened and when, for who looks for a fault. Each line is a time and a kind, and the kinds are
//! the words that stand here: no text, command, folder, address or key can come into it.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use waja_app::port::{Incoming, RoomNews};
use waja_app::shell::{Action, Event};
use waja_protocol::FromWaja;

/// The most bytes of the file. Before there are more, it begins anew.
const MOST: u64 = 1_000_000;

/// A file that takes it. What cannot be written is lost: the app goes on without it.
pub struct Log {
    path: PathBuf,
    /// Open once there is something to write.
    file: Option<File>,
}

impl Log {
    pub fn new(path: PathBuf) -> Log {
        Log { path, file: None }
    }

    pub fn say(&mut self, kind: &'static str) {
        let line = format!("{} {kind}\n", time(SystemTime::now()));
        if self.file.is_none() {
            let _ = self.path.parent().map(fs::create_dir_all);
            let mut open = OpenOptions::new();
            self.file = open.append(true).create(true).mode(0o600).open(&self.path).ok();
        }
        let Some(file) = &mut self.file else { return };
        let size = file.metadata().map_or(0, |about| about.len());
        if size + line.len() as u64 > MOST {
            let _ = file.set_len(0);
        }
        let _ = file.write_all(line.as_bytes());
    }
}

/// What kind of event it is. `None` for those that come all the time, and for typing: how often and how
/// fast somebody types says something about the text.
pub fn kind(event: &Event) -> Option<&'static str> {
    Some(match event {
        Event::Started => "started",
        Event::Incoming { what, .. } => return incoming(what),
        Event::Visit { .. } => "visit",
        Event::Called { result: Ok(_), .. } => "called",
        Event::Called { result: Err(_), .. } => "called: failed",
        Event::FolderMade { result: Ok(()), .. } => "folder made",
        Event::FolderMade { result: Err(_), .. } => "folder made: failed",
        Event::Tied(_) => "tied",
        Event::NoKeeper => "no keeper",
        Event::Rooms(news) => match news {
            RoomNews::In(_) => "rooms in",
            RoomNews::Now(_) => return None,
            RoomNews::Line { .. } => "room line",
            RoomNews::Closed { .. } => "room closed",
            RoomNews::Changed { .. } => "room changed",
            RoomNews::Refused { .. } => "room refused",
            RoomNews::ThreadBegan { .. } => "thread began",
        },
        Event::User(action) => return user(action),
        Event::Tick => return None,
    })
}

fn incoming(what: &Incoming) -> Option<&'static str> {
    let message = match what {
        Incoming::Message(message) => message,
        Incoming::Sent(_) => return Some("incoming sent"),
        Incoming::Caught { .. } => return Some("incoming caught"),
        Incoming::Moved { .. } => return Some("incoming moved"),
        Incoming::Limit(_) => return Some("incoming limit"),
        Incoming::Gone { .. } => return Some("incoming gone"),
    };
    Some(match message {
        FromWaja::Thinking { .. } | FromWaja::Delta { .. } => return None,
        FromWaja::Session { .. } => "incoming session",
        FromWaja::Turn { .. } => "incoming turn",
        FromWaja::Assistant { .. } => "incoming assistant",
        FromWaja::Step(_) => "incoming step",
        FromWaja::Browser { .. } => "incoming browser",
        FromWaja::Choice { .. } => "incoming choice",
        FromWaja::Chosen { .. } => "incoming chosen",
        FromWaja::Ask(_) => "incoming ask",
        FromWaja::Asked { .. } => "incoming asked",
        FromWaja::Queued { .. } => "incoming queued",
        FromWaja::Read { .. } => "incoming read",
        FromWaja::Usage(_) => "incoming usage",
        FromWaja::Done {} => "incoming done",
        FromWaja::Error { .. } => "incoming error",
        FromWaja::Compaction(_) => "incoming compaction",
        FromWaja::Waiting { .. } => "incoming waiting",
        FromWaja::Reply { .. } => "incoming reply",
        FromWaja::Bad { .. } => "incoming bad",
        FromWaja::Agent(_) => "incoming agent",
        FromWaja::Note { .. } => "incoming note",
        FromWaja::Due { .. } => "incoming due",
        FromWaja::Room { .. } => "incoming room",
        FromWaja::Unknown(_) => "incoming unknown",
    })
}

fn user(action: &Action) -> Option<&'static str> {
    Some(match action {
        Action::Compose { .. } | Action::Type { .. } | Action::TypeIsland { .. } | Action::TypeInRoom { .. } => {
            return None;
        }
        Action::SetEffort { .. } => "set effort",
        Action::Send { .. } | Action::SendVoice { .. } => "send",
        Action::SendAgain { .. } => "send again",
        Action::NewChat { .. } | Action::NewProjectChat { .. } => "new chat",
        Action::Pick { .. } => "pick",
        Action::Show { .. } => "show",
        Action::LoadRooms => "load rooms",
        Action::OpenRoom { .. } => "open room",
        Action::EarlierLines { .. } => "earlier lines",
        Action::SaveRoom { .. } => "save room",
        Action::DeleteRoom { .. } => "delete room",
        Action::SayInRoom { .. } => "say in room",
        Action::StopRoom { .. } => "stop room",
        Action::GoOnRoom { .. } => "go on in room",
        Action::AnswerRoom { .. } => "answer room",
        Action::RenewRoom { .. } => "new conversation in room",
        Action::CompactRoom { .. } => "compact room",
        Action::ClearRoom { .. } => "clear room",
        Action::LoadRoom { .. } => "load room",
        Action::EditRoom { .. } => "edit room",
        Action::BeginThread { .. } => "begin thread",
        Action::OpenThread { .. } => "open thread",
        Action::CloseThread => "close thread",
        Action::SendIn { .. } => "send in thread",
        Action::SetChatFolder { .. } => "set chat folder",
        Action::Renew { .. } => "renew",
        Action::BrowserResult { .. } => "browser result",
        Action::Choose { .. } => "choose",
        Action::Answer { .. } => "answer",
        Action::Stop { .. } => "stop",
        Action::GoOn { .. } => "go on",
        Action::Move { .. } => "move",
        Action::Rename { .. } => "rename",
        Action::Delete { .. } => "delete",
        Action::LoadAgents => "load agents",
        Action::LoadAgent { .. } => "load agent",
        Action::LoadSkills => "load skills",
        Action::SaveAgent { .. } => "save agent",
        Action::OrderAgent { .. } => "change agent",
        Action::Release { .. } => "release chat",
        Action::LoadSchedules => "load schedules",
        Action::LoadApps => "load apps",
        Action::LoadApp { .. } => "load app",
        Action::ConnectApp(_) => "connect app",
        Action::StopConnect { .. } => "stop connecting app",
        Action::SetApp { .. } => "change app",
        Action::DisconnectApp { .. } => "disconnect app",
        Action::ReadQuota => "read quota",
        Action::ReadRules => "read permission rules",
        Action::SignIn { .. } => "sign in",
        Action::StopSignIn => "stop signing in",
        Action::SignOut { .. } => "sign out",
        Action::LetClaude { .. } => "let agents work with Claude Code",
        Action::KnowApps => "know apps",
        Action::LoadLibrary => "load library",
        Action::LookForNews => "look for news",
        Action::CheckPackage(_) => "check package",
        Action::DropCheck => "drop check",
        Action::AddPackage(_) => "add package",
        Action::LoadSkill { .. } => "load skill",
        Action::SaveSkill { .. } => "save skill",
        Action::RemoveSkill { .. } => "remove skill",
        Action::Schedule { .. } => "change schedule",
        Action::LeaveAgent { .. } => "leave agent",
        Action::NewAgentChat { .. } => "new agent chat",
        Action::Look { .. } => "look",
        Action::ToTerminal { .. } => "to terminal",
        Action::ToTerminalNow { .. } => "to terminal now",
        Action::Trust { .. } => "trust",
        Action::SetProvider { .. } => "set provider",
        Action::MoveProvider { .. } => "move provider",
        Action::KeepKey => "keep key",
        Action::SetKey { .. } => "set key",
        Action::CopyText(_) => "copy text",
        Action::LoadModels => "load models",
        Action::LoadRequest { .. } => "load request",
        Action::SetModel { .. } => "set model",
        Action::SetFolder { .. } => "set folder",
        Action::Compact { .. } => "compact context",
        Action::Undo { .. } => "undo or redo changes",
        Action::SetCompactAt(_) => "set auto compaction",
        Action::SetLanguage(_) => "set language",
        Action::SetPermission(_) | Action::ConfirmFullAccess { .. } => "set permissions",
        Action::Title { .. } => "title chat",
        Action::OpenLink { .. } => "open link",
        Action::Page(_) => "page",
        Action::AskQuit => "ask quit",
        Action::QuitToUpdate => "ask quit for an update",
        Action::SetBackground(_) => "set background",
        Action::StopAll => "stop all",
        Action::Quit => "quit",
        Action::QuitKeeping => "quit and keep",
    })
}

/// The time of the world, as `2026-12-18T09:30:00.250Z`.
pub fn time(now: SystemTime) -> String {
    let since = now.duration_since(UNIX_EPOCH).unwrap_or_default();
    let (seconds, millis) = (since.as_secs(), since.subsec_millis());
    let (year, month, day) = date(seconds / 86_400);
    let [hour, minute, second] = [seconds / 3600 % 24, seconds / 60 % 60, seconds % 60];
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

/// The year, the month and the day, so many days after the first one of 1970.
fn date(mut days: u64) -> (u64, u64, u64) {
    let leap = |year: u64| year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let mut year = 1970;
    while days >= 365 + u64::from(leap(year)) {
        days -= 365 + u64::from(leap(year));
        year += 1;
    }
    let mut month = 1;
    for long in [31, 28 + u64::from(leap(year)), 31, 30, 31, 30, 31, 31, 30, 31, 30] {
        if days < long {
            break;
        }
        days -= long;
        month += 1;
    }
    (year, month, days + 1)
}
