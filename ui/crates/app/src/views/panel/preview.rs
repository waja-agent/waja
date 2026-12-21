//! Only an explicit request in the foreground chat can initiate navigation.
//! Never follow links in terminal output, history, or streaming fragments.
use super::{Screen, Tab, valid};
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
    (web || site.is_some()).then(|| Intent::WaitForSite(site.map(str::to_owned)))
}

impl Screen {
    pub(in crate::views) fn preview(&mut self, url: &str) -> bool {
        if !self.studio.embedded || !valid(url) {
            return false;
        }
        self.studio.panes.request = None;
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
