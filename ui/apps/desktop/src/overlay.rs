//! The app on a real screen: the island in an overlay over the notch, and the window that opens from
//! it. Here stands what the desk gives back to be done with the screen, and nothing decides anything.
//!
//! The overlay is as large as the notch while the island rests, so nothing has to follow the
//! pointer. It grows before something is shown and shrinks when that has folded.

use std::any::Any;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use rune::{
    Align, App, AppHandle, AppSpec, DesktopPointerKind, DesktopPointerSubscription, DisplayTarget, KeyPolicy,
    NativeDisplayId, OpenUrlError, OverlayHandle, OverlayInput, OverlayOptions, OverlayPlacement, OverlaySpec,
    ScreenEdge, Tx, WakeKey,
};
use waja_app::Screen;
use waja_app::island::{Island, Touch};
use waja_app::port::Port;
use waja_app::shell::{Event, Settings, Shell};
use waja_app::views::island::{self, IslandScreen, Told};
use waja_app::views::window::{self, Host};

use crate::desk::{Desk, Do, Post};
use crate::screen::{Place, place, screens};

/// The key that opens the panel.
const SHORTCUT: &str = "alt+space";
/// Above the menu bar, where the items at its right end are.
const LEVEL: isize = 25;
/// What stands for the notch on a screen without one.
const NO_NOTCH: (f32, f32) = (180.0, 32.0);
/// The one time the app waits for. A new one takes its place.
const WAKE: WakeKey = WakeKey::new(1);

/// The desk, and the way to the screen.
struct Glass {
    desk: Desk,
    app: AppHandle<Screen>,
    island: OverlayHandle<IslandScreen>,
    clock: Rc<dyn Fn() -> f64>,
    place: Option<Place>,
    /// The width and height of that screen.
    screen: (f32, f32),
    /// What the island shows.
    now: Island,
    /// Whether there is room around the island.
    room: bool,
    /// Whether the overlay is on the screen.
    there: bool,
    /// Clicks anywhere on the screen, while they matter.
    clicks: Option<DesktopPointerSubscription>,
}

/// Tells the time in seconds. It only goes forward.
pub type Clock = Box<dyn Fn() -> f64>;

/// The app, ready to run. `waja` is the full path of the program, and `home` the folder that is
/// written as `~`. The island is there at once; [`begin`] gives it the way to `waja`.
pub fn app(settings: Settings, waja: String, home: String, clock: Clock) -> App<Screen> {
    let spec = AppSpec {
        poll: Some(poll),
        ..window::spec()
    };
    let mut app = App::new(spec)
        .windowless()
        .accessory()
        .tab_visits_controls(true)
        .on_close(|s, _| s.closed())
        .global_shortcut(SHORTCUT, |s, tx| {
            if let Some((shell, glass)) = glass(s) {
                let now = glass.now;
                glass.touch(shell, Touch::Shortcut, &now, tx);
            }
        });
    let handle = app.handle();
    let overlay = OverlaySpec::new("waja-island", NO_NOTCH, island::view)
        .options(OverlayOptions {
            placement: Some(OverlayPlacement::Edge {
                edge: ScreenEdge::Top,
                margin: 0.0,
                align: Align::Center,
                inset: 0.0,
            }),
            keys: KeyPolicy::OnDemand,
            input: OverlayInput::All,
            ..OverlayOptions::default()
        })
        .macos_level(LEVEL)
        .animate_reveal() // it comes back in the middle of a motion when the keyboard has gone
        .on_key(island::on_key)
        .on_focus(|s, has, tx| s.keys(has, tx));
    let clock: Rc<dyn Fn() -> f64> = clock.into();
    let screen = IslandScreen::new(NO_NOTCH, false, tell(&handle)).clock(clock.clone());
    let island = app.overlay(overlay, screen);
    let post: Post = {
        let app = handle.clone();
        Arc::new(move |event| app.update(move |s, tx| s.on(event, tx)))
    };
    let glass = Glass {
        desk: Desk::new(post, home.clone()),
        app: handle.clone(),
        island,
        clock,
        place: None,
        screen: (f32::MAX, f32::MAX),
        now: Island::Rest,
        room: false,
        there: false,
        clicks: None,
    };
    let moves = handle.clone();
    let app = app
        .with_state(Screen::new(Shell::new(settings, waja), home, Some(Box::new(glass))))
        .on_displays(move |_, _| with(&moves, |_, glass, _| glass.stand()));
    // the screens are known as soon as the app runs
    with(&handle, |_, glass, _| glass.stand());
    handle.update(|s, _| shortcut(s));
    app
}

/// Gives the app its way to `waja`.
pub fn begin(app: &AppHandle<Screen>, port: Arc<dyn Port>) {
    with(app, |shell, glass, tx| {
        let now = glass.time();
        let all = glass.desk.begin(port, shell, now);
        glass.does(all, tx);
    });
    app.update(|s, _| shortcut(s));
}

/// What the island sends goes to the desk, in its order.
fn tell(app: &AppHandle<Screen>) -> island::Tell {
    let app = app.clone();
    Box::new(move |told| match told {
        Told::Action(action) => app.update(move |s, tx| s.on(Event::User(action), tx)),
        Told::Touch(touch, current) => {
            with(&app, move |shell, glass, tx| glass.touch(shell, touch, &current, tx));
        }
        Told::Keys(has) => with(&app, move |shell, glass, tx| {
            let now = glass.time();
            let all = glass.desk.keys(shell, has, now);
            glass.does(all, tx);
        }),
        Told::Drawn(ask) => with(&app, move |shell, glass, tx| {
            let now = glass.time();
            let all = glass.desk.drawn(shell, ask, now);
            glass.does(all, tx);
        }),
    })
}

/// Does something on the thread that draws, that the window need not be drawn again for.
fn with(app: &AppHandle<Screen>, f: impl FnOnce(&mut Shell, &mut Glass, &mut Tx) + Send + 'static) {
    app.update_if(move |s, tx| {
        if let Some((shell, glass)) = glass(s) {
            f(shell, glass, tx);
        }
        false
    });
}

fn glass(s: &mut Screen) -> Option<(&mut Shell, &mut Glass)> {
    let host: &mut dyn Any = &mut **s.host.as_mut()?;
    Some((&mut s.shell, host.downcast_mut()?))
}

/// Keeps whether the shortcut works, for the page with the settings. Rune tells an error once.
fn shortcut(s: &mut Screen) {
    let errors = glass(s).map(|(_, glass)| glass.app.take_shortcut_errors());
    match errors.into_iter().flatten().next() {
        Some(error) => s.shortcut = Some(Err(error.to_string())),
        None => drop(s.shortcut.get_or_insert(Ok(()))),
    }
}

/// Rune calls it at the time that was asked for, and when the window is drawn.
fn poll(s: &mut Screen, clock: f64, tx: &mut Tx) -> bool {
    window::poll(s, clock, tx);
    let Some((shell, glass)) = glass(s) else {
        return false;
    };
    let now = glass.time();
    let all = glass.desk.due(shell, now);
    let due = !all.is_empty();
    glass.does(all, tx); // and waits again, also when this was a moment too early
    s.leaves_setup();
    due
}

impl Host for Glass {
    fn on(&mut self, shell: &mut Shell, event: Event, tx: &mut Tx) {
        let now = self.time();
        let all = self.desk.on(shell, event, now);
        self.does(all, tx);
    }
}

impl Glass {
    fn time(&self) -> f64 {
        (self.clock)()
    }

    fn touch(&mut self, shell: &mut Shell, touch: Touch, current: &Island, tx: &mut Tx) {
        let now = self.time();
        let all = self.desk.touch(shell, touch, current, now);
        self.does(all, tx);
    }

    fn does(&mut self, all: Vec<Do>, tx: &mut Tx) {
        for what in all {
            self.does_one(what, tx);
        }
        // the one timer there is, or none
        match self.desk.until() {
            Some(at) => {
                let left = (at - self.time()).clamp(0.0, 86_400.0);
                tx.wake_after_key(WAKE, Duration::from_secs_f64(left + 0.001)); // not a moment too early
            }
            None => tx.cancel_wake(WAKE),
        }
    }

    fn does_one(&mut self, what: Do, tx: &mut Tx) {
        match what {
            Do::Show(shown) => {
                self.now = shown.now;
                self.island.update(move |s, tx| s.show(*shown, tx));
            }
            Do::Room(true) => self.widen(),
            Do::Room(false) => {
                self.room = false;
                self.fit();
            }
            Do::TakeKeys => self.island.request_keys(),
            Do::GiveKeys => self.give_keys(),
            Do::Took(text) => self.island.update(move |s, _| s.took(&text)),
            Do::Look => self.look(),
            Do::Watch(on) => self.clicks = on.then(|| self.watch()).flatten(),
            Do::Copy(text) => tx.copy(text),
            Do::OpenLink(url) => {
                let told = |s: &mut Screen, opened: Result<(), OpenUrlError>, _: &mut Tx| {
                    if opened.is_err() {
                        s.link_not_opened();
                    }
                };
                // Rune may refuse it at once, and then it never tells
                if tx.open_url_then(&url, told).is_err() {
                    self.app.update(|s, _| s.link_not_opened());
                }
            }
            Do::AskToTerminal(slot) => self.app.update(move |s, _| s.ask_to_terminal(slot)),
            Do::Window => self.app.open(),
            Do::Quit => self.app.quit(),
        }
    }

    // ---- where it is, and how large ----

    /// Goes to the screen it belongs on, when that is another one now.
    fn stand(&mut self) {
        let screens = screens();
        let Some(found) = place(&screens).filter(|found| self.place.as_ref() != Some(found)) else {
            return;
        };
        let begins = self.place.is_none();
        let here = screens.iter().find(|screen| screen.display == found.display);
        self.screen = here.map_or((f32::MAX, f32::MAX), |screen| {
            (screen.bounds[2] as f32, screen.bounds[3] as f32)
        });
        self.place = Some(found);
        self.island.set_display(match found.display {
            0 => DisplayTarget::Primary,
            number => DisplayTarget::Native(NativeDisplayId::MacOS(number)),
        });
        let (notch, real) = (self.notch(), found.notch.is_some());
        self.island.update(move |s, _| (s.notch, s.real_notch) = (notch, real));
        if self.room {
            self.island.resize(self.canvas());
        } else {
            self.fit();
        }
        if begins {
            self.island.after_presented(|s, _, tx| s.look(tx)); // the pointer may be there already
        }
    }

    fn notch(&self) -> (f32, f32) {
        let notch = self.place.and_then(|place| place.notch);
        notch.map_or(NO_NOTCH, |(width, height)| (width as f32, height as f32))
    }

    fn canvas(&self) -> (f32, f32) {
        let (width, height) = island::canvas(self.notch());
        (width.min(self.screen.0), height.min(self.screen.1))
    }

    /// Makes room for every state. Only the island itself takes the pointer then. What comes is shown
    /// once the room is there, as the island would jump to it otherwise.
    fn widen(&mut self) {
        self.room = true;
        self.island.resize(self.canvas());
        self.island.set_input(OverlayInput::Regions);
        self.island.update(|s, _| s.hold());
        if !std::mem::replace(&mut self.there, true) {
            self.island.show();
        }
        self.island.after_presented(|s, _, tx| s.release(tx));
    }

    /// Takes the size of the island, which has folded. Without a notch there is nothing to cover.
    fn fit(&mut self) {
        let notch = self.place.and_then(|place| place.notch);
        let there = notch.is_some() || self.now != Island::Rest;
        if let Some(size) = island::size(&self.now, self.notch()) {
            self.island.resize(size);
        }
        self.island.set_input(OverlayInput::All);
        match (std::mem::replace(&mut self.there, there), there) {
            (false, true) => self.island.show(),
            (true, false) => self.island.hide(),
            _ => {}
        }
    }

    // ---- the keyboard and the pointer ----

    /// An overlay of macOS loses the keyboard only when it goes, and it comes again without it.
    fn give_keys(&self) {
        let island = self.island.clone();
        self.island.hide();
        self.island.after_hidden(move |_, _| island.show());
    }

    fn look(&self) {
        self.island.update_if(|s, tx| {
            s.look(tx);
            false
        });
    }

    fn watch(&self) -> Option<DesktopPointerSubscription> {
        let island = self.island.clone();
        let watch = self.app.observe_desktop_pointer(move |event| {
            let tell = match event.kind {
                DesktopPointerKind::Down(_) => IslandScreen::pressed_somewhere,
                DesktopPointerKind::Up(_) => IslandScreen::let_go,
                _ => return,
            };
            island.update_if(move |s, tx| {
                tell(s, tx);
                false
            });
        });
        watch.ok() // without it Escape folds, and the next key gives the keyboard back
    }
}
