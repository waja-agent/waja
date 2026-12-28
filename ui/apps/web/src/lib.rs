//! The page: the same window as the desktop app, run by Rune in a browser, over [`Demo`] in place of
//! a `waja`. It says so at the top, and nothing of it leaves the page: no program, no file, no key.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rune::{AppSpec, Cx, El, Tx, WakeKey, col, row};
use waja_app::chat::Slot;
use waja_app::demo::Demo;
use waja_app::port::{Incoming, Link, Port};
use waja_app::shell::{Effect, Event, Settings, Shell};
use waja_app::views::parts;
use waja_app::views::window::{self, Host, Screen};

/// What the bar at the top says. It is the page's own, and the desktop app has no use for it.
pub const BAR: &str = "Demo · Not connected to Waja";
/// The folder the page pretends the user has.
const HOME: &str = "/home/demo";
/// The one time the page waits for. A new one takes its place.
const WAKE: WakeKey = WakeKey::new(1);

#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen(start))]
pub fn start() {
    rune::App::new(spec()).font_smoothing(waja_app::look::smoothing()).run();
}

/// The program of the page.
pub fn spec() -> AppSpec<Screen> {
    AppSpec {
        init: screen,
        view,
        poll: Some(poll),
        families: waja_app::look::WEB_FAMILIES,
        ..window::spec() // with its letters, and the keys it hears
    }
}

/// A window that has not begun: the first frame sends [`Event::Started`].
pub fn screen() -> Screen {
    let settings = Settings {
        language: waja_app::language::Language::English,
        folder: format!("{HOME}/Waja"),
        compact_at: None,
        efforts: Default::default(),
        background: Default::default(),
        every: false,
        allow_all_full_access: false,
        knows_apps: false,
        permissions: Default::default(),
        made: true, // there is no folder to make
    };
    let host = Sample::default();
    Screen::new(Shell::new(settings, "waja".into()), HOME.into(), Some(Box::new(host)))
}

/// The window, under a bar that cannot be overlooked.
fn view(s: &Screen, cx: &mut Cx<Screen>) -> El {
    let page = window::window(s, cx);
    let on = &s.look.of(cx.system_dark()).window;
    let bar = row()
        .key("sample")
        .w_full()
        .center()
        .px(16.0)
        .py(8.0)
        .fill(on.wait)
        .child(parts::strong(
            if on.lang.english() {
                BAR
            } else {
                "ตัวอย่าง ยังไม่ต่อกับ Waja"
            },
            on.on_wait,
        ));
    col().w_full().h_full().child(bar).child(page.grow(1.0).min_h(0.0))
}

type Queue = Arc<Mutex<Vec<Event>>>;

fn locked(queue: &Queue) -> MutexGuard<'_, Vec<Event>> {
    queue.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the page does for the shell: a chat plays its script, and what needs a computer is answered
/// at once, so that nothing waits for ever.
struct Sample {
    port: Demo,
    links: BTreeMap<Slot, Box<dyn Link>>,
    /// What came back meanwhile, in its order.
    queue: Queue,
    /// Seconds since the page began.
    now: f64,
    begun: bool,
    /// The chats that are to be asked about before they go to the terminal.
    terminal: Vec<Slot>,
}

impl Default for Sample {
    fn default() -> Sample {
        Sample {
            port: Demo,
            links: BTreeMap::new(),
            queue: Queue::default(),
            now: 0.0,
            begun: false,
            terminal: vec![],
        }
    }
}

impl Host for Sample {
    fn on(&mut self, shell: &mut Shell, event: Event, tx: &mut Tx) {
        let mut next = vec![event];
        while !next.is_empty() {
            for event in next {
                if let Event::Incoming {
                    slot,
                    what: Incoming::Gone { .. },
                } = &event
                {
                    self.links.remove(slot); // the shell may open the next one at once
                }
                for effect in shell.on(event, self.now) {
                    self.carry_out(effect, tx);
                }
            }
            next = std::mem::take(&mut *locked(&self.queue));
        }
        match shell.until() {
            Some(at) => tx.wake_after_key(
                WAKE,
                Duration::from_secs_f64((at - self.now).clamp(0.0, 86_400.0) + 0.001),
            ),
            None => tx.cancel_wake(WAKE),
        }
    }
}

impl Sample {
    fn carry_out(&mut self, effect: Effect, tx: &mut Tx) {
        let queue = Arc::clone(&self.queue);
        match effect {
            Effect::Open { slot, open } => {
                let sink = {
                    let queue = Arc::clone(&queue);
                    Arc::new(move |what| locked(&queue).push(Event::Incoming { slot, what }))
                };
                match self.port.open(open, sink) {
                    Ok(link) => drop(self.links.insert(slot, link)),
                    Err(said) => locked(&queue).push(Event::Incoming {
                        slot,
                        what: Incoming::Gone { said: Some(said) },
                    }),
                }
            }
            Effect::Send { slot, message } => {
                if let Some(link) = self.links.get(&slot) {
                    link.send(&message);
                }
            }
            Effect::Close { slot } => {
                if let Some(link) = self.links.get(&slot) {
                    link.close();
                }
            }
            Effect::Call { call, what, cwd } => {
                let done = move |result| locked(&queue).push(Event::Called { call, result });
                self.port.call(what, &cwd, Box::new(done));
            }
            // the page says that it cannot connect apps, so nobody asks for it
            Effect::ConnectApp { .. } | Effect::StopConnect { .. } => {}
            Effect::MakeFolder { path } => locked(&queue).push(Event::FolderMade { path, result: Ok(()) }),
            Effect::Copy(text) => tx.copy(text),
            Effect::OpenLink(url) => {
                let told = |s: &mut Screen, opened: Result<(), rune::OpenUrlError>, _: &mut Tx| {
                    if opened.is_err() {
                        s.link_not_opened();
                    }
                };
                drop(tx.open_url_then(&url, told));
            }
            Effect::AskToTerminal { slot } => self.terminal.push(slot),
            // nobody keeps settings, there is no other window, and a page does not quit
            Effect::Keep(settings) => {
                let lang = settings.language;
                rune::labels::set_locale(lang.code());
                rune::set_labels(move |label| {
                    if lang.english() {
                        None
                    } else {
                        waja_app::words::of_rune(label)
                    }
                });
            }
            Effect::KeepPlaces(_) | Effect::ShowWindow | Effect::AskQuit { .. } | Effect::Quit => {}
            Effect::Attach { .. } | Effect::HangUp | Effect::StopAll | Effect::SchedulesChanged | Effect::Room(_) => {} // it has no keeper
        }
    }
}

/// Rune calls it at every frame, and at the time the page asked for.
fn poll(s: &mut Screen, now: f64, tx: &mut Tx) -> bool {
    window::poll(s, now, tx); // it looks where the buttons are that answer
    let (begins, slots, due) = {
        let Some(sample) = sample(s) else {
            return false;
        };
        sample.now = now;
        let begins = !std::mem::replace(&mut sample.begun, true);
        (begins, std::mem::take(&mut sample.terminal), shell_due(&s.shell, now))
    };
    if begins {
        s.on(Event::Started, tx);
    } else if due {
        s.on(Event::Tick, tx);
    }
    for slot in &slots {
        s.ask_to_terminal(*slot);
    }
    s.catches_up() || begins || due || !slots.is_empty()
}

fn shell_due(shell: &Shell, now: f64) -> bool {
    shell.until().is_some_and(|at| at <= now)
}

fn sample(s: &mut Screen) -> Option<&mut Sample> {
    let host: &mut dyn std::any::Any = &mut **s.host.as_mut()?;
    host.downcast_mut()
}
