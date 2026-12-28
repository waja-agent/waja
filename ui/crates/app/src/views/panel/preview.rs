//! Only an explicit request in the foreground chat can initiate navigation.
//! Never follow links in terminal output, history, or streaming fragments.
//! In a room nothing opens by itself, and an agent may open what the user asked for only.
use super::{Owner, Screen, Tab, valid};
use crate::views::room::settings::For;
use crate::{
    chat::{From, Slot},
    items::{Item, Sent},
};
use waja_protocol::{FromWaja, Mode, Why};

pub(super) struct Request {
    slot: Slot,
    start: usize,
    site: Option<String>,
}

fn addresses(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_whitespace() || "<>`'\"()".contains(c))
        .map(|part| part.trim_end_matches(['.', ',', ';', '!', '。']))
        .filter(|part| !part.is_empty())
}

fn local(url: &str) -> bool {
    let Some((_, rest)) = url.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    ["localhost", "127.0.0.1", "[::1]"].iter().any(|host| {
        authority
            .strip_prefix(host)
            .is_some_and(|port| port.is_empty() || port.starts_with(':'))
    })
}

fn requested_address(text: &str, web: bool) -> Option<String> {
    addresses(text).find_map(|part| {
        if valid(part) {
            return Some(part.into());
        }
        let host = part.split('/').next()?;
        let scheme = if host.starts_with("localhost:")
            || host.starts_with("127.0.0.1:")
            || host.starts_with("[::1]:")
            || host == "localhost"
        {
            "http"
        } else if host.contains('.')
            && host
                .split('.')
                .all(|label| !label.is_empty() && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
            && (web
                || matches!(
                    host.rsplit('.').next()?,
                    "com" | "org" | "co" | "net" | "dev" | "app" | "io" | "ai" | "th" | "gov" | "edu"
                ))
            && !matches!(
                host.rsplit('.').next()?,
                "html" | "css" | "js" | "md" | "json" | "txt" | "py" | "rs"
            )
        {
            "https"
        } else {
            return None;
        };
        let url = format!("{scheme}://{part}");
        valid(&url).then_some(url)
    })
}

enum Intent {
    Open(String),
    WaitForSite(Option<String>),
}

const GOOGLE_HOME: &str = "https://www.google.com/";

fn intent(text: &str) -> Option<Intent> {
    let original = text.split("\n📎 ").next()?.trim();
    // Thai instructions can be joined directly to the URL.
    let original = original.replace("เปิดเว็บ", "เปิดเว็บ ").replace("เปิดhttp", "เปิด http");
    let original = original.as_str();
    let text = original.to_ascii_lowercase();
    if [
        "don't",
        "do not",
        "without opening",
        "อย่า",
        "ห้าม",
        "ไม่ต้องเปิด",
        "ไม่ต้องรัน",
        "ไม่เปิด",
        "external browser",
        "เบราว์เซอร์ภายนอก",
    ]
    .iter()
    .any(|w| text.contains(w))
    {
        return None;
    }
    if text.contains("://") && !addresses(original).any(valid) {
        return None;
    }
    let words = |word: &str| text.split_ascii_whitespace().any(|w| w == word);
    let web = [
        "เว็บ",
        "เว็ป",
        "เว็บไซต์",
        "web",
        "site",
        "localhost",
        "server",
        "dev server",
        "เซิร์ฟเวอร์",
        "npm run dev",
        "pnpm dev",
        "http://",
        "https://",
        "preview",
    ]
    .iter()
    .any(|w| text.contains(w));
    let run = words("run")
        || words("start")
        || words("serve")
        || words("preview")
        || text.contains("รัน")
        || text.contains("พรีวิว");
    if run && web {
        return Some(Intent::WaitForSite(None));
    }
    let open = words("open") || words("visit") || text.contains("go to ") || text.contains("เปิด");
    if !open {
        return None;
    }
    if let Some(url) = requested_address(original, web) {
        // Use the original spelling for case-sensitive paths and query parameters.
        return Some(Intent::Open(url));
    }
    // For a site requested by name, only accept the matching host, never
    // arbitrary model-supplied domains or lookalikes such as name.com.evil.
    let site = text.split_ascii_whitespace().find(|part| {
        part.len() >= 3
            && part.bytes().all(|c| c.is_ascii_alphanumeric())
            && !matches!(
                *part,
                "open"
                    | "visit"
                    | "the"
                    | "website"
                    | "site"
                    | "web"
                    | "please"
                    | "browser"
                    | "waja"
                    | "app"
                    | "local"
                    | "server"
            )
    });
    // A search needs a live page before the first model reply. Do not wait
    // for a final answer containing a link, or accept a model-supplied query.
    if site == Some("google") || words("กูเกิล") || words("กูเกิ้ล") {
        return Some(Intent::Open(GOOGLE_HOME.into()));
    }
    (web || site.is_some()).then(|| Intent::WaitForSite(site.map(str::to_owned)))
}

/// Whether the user asked for this address: they wrote it, or asked for Google.
fn asked_for(user: &str, url: &str) -> bool {
    let url = url.trim_end_matches('/');
    let is_named = requested_address(user, true).is_some_and(|asked| asked.trim_end_matches('/') == url);
    let is_google = matches!(url, "https://www.google.com" | "https://google.com");
    is_named || (is_google && matches!(intent(user), Some(Intent::Open(home)) if home == GOOGLE_HOME))
}

impl Screen {
    fn send_browser_result(&mut self, slot: Slot, id: u64, ok: bool, text: String, tx: &mut rune::Tx) {
        use crate::shell::{Action, Event};
        if let Some(host) = &mut self.host {
            host.on(
                &mut self.shell,
                Event::User(Action::BrowserResult { slot, id, ok, text }),
                tx,
            );
        }
    }

    pub fn browser_reply(&mut self, ticket: u64, ok: bool, text: String, tx: &mut rune::Tx) {
        // Ticket zero is reserved for the native toolbar, never an agent request.
        if ticket == 0 {
            if ok
                && self.shell.page() == crate::shell::Page::Setup
                && !self.shell.leads()
                && let Some(url) = text.strip_prefix("bookmark ").filter(|url| valid(url))
            {
                self.act(crate::shell::Action::Page(crate::shell::Page::Chat), tx);
                self.preview(url);
                return;
            }
            if !ok || !(super::in_chat(self) || super::in_room(self)) || self.voice.open || self.lists {
                return;
            }
            if let Some(url) = text.strip_prefix("open ").filter(|url| valid(url)) {
                self.preview(url);
            } else if self.studio.panel == Some(Tab::Browser) {
                match text.as_str() {
                    "fold" => self.fold_panel(),
                    "expand" => self.studio.panes.full = !self.studio.panes.full,
                    "files" if super::in_room(self) => self.opens_room_settings(For::Folders, tx),
                    "files" => self.select_panel(Tab::Files),
                    _ => {
                        if let Some(url) = text.strip_prefix("ask ").filter(|url| valid(url)) {
                            self.studio.panes.full = false;
                            let prompt = if self.shell.settings().language.english() {
                                "About this page"
                            } else {
                                "เกี่ยวกับหน้าเว็บนี้"
                            };
                            self.insert(&format!("{prompt} {url} "), tx);
                        }
                    }
                }
            }
            return;
        }
        if let Some((n, slot, id)) = self.studio.panes.active
            && n == ticket
        {
            self.studio.panes.active = None;
            self.send_browser_result(slot, id, ok, text, tx);
        }
    }

    pub(in crate::views) fn cancel_control(&mut self, slot: Option<Slot>) {
        if let Some((ticket, owner, _)) = self.studio.panes.active
            && slot.is_none_or(|s| s == owner)
            && let Some(host) = &mut self.host
        {
            host.cancel_browser(ticket);
        }
    }

    pub(in crate::views) fn browser_command(&mut self, slot: Slot, command: FromWaja, tx: &mut rune::Tx) {
        let FromWaja::Browser {
            id,
            ref action,
            ref text,
            ..
        } = command
        else {
            return;
        };
        let foreground = self.studio.embedded
            && self.shell.shown() == Some(slot)
            && super::in_chat(self)
            && !self.lists
            && !self.voice.open
            && self.shell.chat(slot).is_some_and(|c| c.from == From::Window);
        if self.studio.panes.active.is_some() {
            self.send_browser_result(slot, id, false, "Another browser action is in progress.".into(), tx);
            return;
        }
        if self.shell.chat(slot).is_some_and(|chat| chat.room.is_some()) {
            if let Err(why) = self.browser_in_room(slot, &command) {
                self.send_browser_result(slot, id, false, why.into(), tx);
            }
            return;
        }
        if foreground && action == "open" {
            let requested = self
                .shell
                .chat(slot)
                .and_then(|c| {
                    c.items.iter().rev().find_map(|i| match i {
                        Item::User {
                            text,
                            state: Sent::Read,
                            ..
                        } => Some(text),
                        _ => None,
                    })
                })
                .is_some_and(|user| asked_for(user, text));
            let local_run = local(text)
                && self
                    .studio
                    .panes
                    .request
                    .as_ref()
                    .is_some_and(|r| r.slot == slot && r.site.is_none());
            if !(requested || local_run) || !self.preview(text) {
                self.send_browser_result(
                    slot,
                    id,
                    false,
                    "Open only a URL supplied by the user or a requested local preview.".into(),
                    tx,
                );
                return;
            }
        }
        let panes = &self.studio.panes;
        let is_open =
            self.studio.panel == Some(Tab::Browser) && panes.owner == Some(Owner::Chat(slot)) && !panes.foreign;
        if !(foreground && is_open && self.asks_host(slot, id, &command)) {
            self.send_browser_result(
                slot,
                id,
                false,
                "Browser unavailable. Use the visible Browser of this chat only. Do not retry a closed pane.".into(),
                tx,
            );
        }
    }

    /// Whether the page was told what to do. Its answer comes with the ticket.
    fn asks_host(&mut self, slot: Slot, id: u64, command: &FromWaja) -> bool {
        let panes = &mut self.studio.panes;
        panes.sequence += 1;
        let is_told = self
            .host
            .as_mut()
            .is_some_and(|host| host.browser_command(panes.sequence, command));
        if is_told {
            panes.active = Some((panes.sequence, slot, id));
        }
        is_told
    }

    /// An agent uses the page beside its room, which has to be in the window. What it may open is judged by the
    /// words of the user that its turn began with, whoever asked it. The page is one for all: the numbers that
    /// one agent has read mean something else once another one has been there.
    fn browser_in_room(&mut self, slot: Slot, command: &FromWaja) -> Result<(), &'static str> {
        const AWAY: &str =
            "Browser unavailable. The user has to have this room and its browser in the window. Do not retry.";
        let FromWaja::Browser {
            id,
            action,
            text,
            request,
            ..
        } = command
        else {
            return Err(AWAY);
        };
        let chat = self.shell.chat(slot).ok_or(AWAY)?;
        let is_here = super::in_room(self) && self.shell.open_room() == chat.room.as_deref() && !chat.thread;
        if !self.studio.embedded || !is_here || self.lists || self.voice.open {
            return Err(AWAY);
        }
        let held = self.studio.panes.held.filter(|_| self.has_browser_here());
        let another = held.filter(|held| *held != slot);
        if another
            .and_then(|held| self.shell.chat(held))
            .is_some_and(|chat| chat.works())
        {
            return Err("Another agent of the room uses the browser until its turn ends. Go on without it and say so.");
        }
        if action == "open" {
            let user = request.as_deref().unwrap_or_default();
            let runs = local(text) && matches!(intent(user), Some(Intent::WaitForSite(None)));
            if !(asked_for(user, text) || runs) || !self.preview(text) {
                return Err("Open only a URL in the message of the user or a requested local preview.");
            }
        } else if self.panel_here() != Some(Tab::Browser) {
            return Err(AWAY);
        } else if self.studio.panes.foreign {
            return Err(
                "The page was opened for another chat. Open a URL in the message of the user, or ask them for it.",
            );
        } else if held != Some(slot) && action != "read" {
            return Err("The page may be another one since you read it. Read it again.");
        }
        if !self.asks_host(slot, *id, command) {
            return Err(AWAY);
        }
        self.studio.panes.held = Some(slot);
        Ok(())
    }

    pub(in crate::views) fn preview(&mut self, url: &str) -> bool {
        if !self.studio.embedded || !valid(url) {
            return false;
        }
        self.studio.panes.request = None;
        let here = self.owner_here();
        self.studio.panes.belongs_to(here);
        self.studio.panes.foreign = false;
        self.studio.panes.held = None; // whoever has read the page before has read another one
        self.select_panel(Tab::Browser);
        if let Some(host) = &mut self.host {
            host.navigate(url);
        }
        true
    }

    pub(in crate::views) fn preview_event(&mut self, slot: Slot, msg: &FromWaja) {
        if !self.studio.embedded
            || self.shell.shown() != Some(slot)
            || !super::in_chat(self)
            || self.lists
            || self.voice.open
        {
            return;
        }
        let Some(chat) = self.shell.chat(slot).filter(|c| c.from == From::Window) else {
            return;
        };
        match msg {
            FromWaja::Turn {
                why: Why::Message | Why::Queue,
                ..
            }
            | FromWaja::Read { .. } => {
                self.studio.panes.request = None;
                let Some((text, mode)) = chat.items.iter().rev().find_map(|item| match item {
                    Item::User {
                        id,
                        text,
                        state: Sent::Read,
                        compose,
                    } if !matches!(msg, FromWaja::Read {id: n} if n != id) => Some((text, compose.mode)),
                    _ => None,
                }) else {
                    return;
                };
                if mode == Mode::Plan {
                    return;
                }
                match intent(text) {
                    Some(Intent::Open(url)) => {
                        self.preview(&url);
                    }
                    Some(Intent::WaitForSite(site)) => {
                        self.studio.panes.request = Some(Request {
                            slot,
                            start: chat.items.len(),
                            site,
                        })
                    }
                    None => {}
                }
            }
            FromWaja::Done {} => {
                let Some(request) = self.studio.panes.request.take().filter(|r| r.slot == slot) else {
                    return;
                };
                if let Some(Item::Assistant { text, whole: true }) =
                    chat.items.get(request.start..).and_then(|items| items.last())
                {
                    let target = addresses(text)
                        .find(|url| {
                            valid(url)
                                && (local(url)
                                    || request.site.as_deref().is_some_and(|name| {
                                        let Some(rest) = url.strip_prefix("https://") else {
                                            return false;
                                        };
                                        let host = rest.split('/').next().unwrap_or_default();
                                        let host = host.strip_prefix("www.").unwrap_or(host);
                                        host.split_once('.').is_some_and(|(label, suffix)| {
                                            label.eq_ignore_ascii_case(name)
                                                && matches!(suffix, "com" | "org" | "net" | "dev" | "io" | "co.th")
                                        })
                                    }))
                        })
                        .map(str::to_owned);
                    if let Some(url) = target {
                        self.preview(&url);
                    }
                }
            }
            FromWaja::Error { .. } | FromWaja::Turn { .. } => self.studio.panes.request = None,
            _ => {}
        }
    }
}
