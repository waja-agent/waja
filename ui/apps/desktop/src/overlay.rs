//! The app on a real screen: the island in an overlay over the notch, and the window that opens from
//! it. Here stands what the desk gives back to be done with the screen, and nothing decides anything.
//!
//! The overlay is hidden at rest. It grows before something is shown and shrinks when that has
//! folded. During window transitions it spans the screen and takes no pointer.

use std::any::Any;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use crate::voice::{self, Audio};
use rune::{
    Align, App, AppHandle, AppSpec, CloseResponse, DesktopPointerKind, DesktopPointerSubscription, DisplayTarget,
    KeyPolicy, NativeDisplayId, OpenUrlError, OverlayHandle, OverlayInput, OverlayOptions, OverlayPlacement,
    OverlaySpec, QuitResponse, ScreenEdge, Tx, WakeKey, WindowPlacement,
};
use waja_app::Screen;
use waja_app::island::{Island, Touch};
use waja_app::port::Port;
use waja_app::shell::{Action, Event, Shell};
use waja_app::views::island::{self, IslandScreen, Rect, Told};
use waja_app::views::unfit::Unfit;
use waja_app::views::voice::{Control, Voice};
use waja_app::views::window::{self, Host};
use waja_app::words;

use crate::desk::{Desk, Do, Post};
use crate::keep::{self, Kept};
use crate::log::Log;
use crate::screen::{Frame, Place, SMALLEST, WINDOW, frame, place, screens};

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
    pair_port: Option<Arc<dyn Port>>,
    pairing: Option<pairing::Service>,
    awake: Option<pairing::ChildGuard>,
    images: rune::ImageCache,
    names: files::Index,
    browser: Option<std::fs::File>,
    tray: Option<rune::Tray>,
    audio: Option<Audio>,
    desk: Desk,
    app: AppHandle<Screen>,
    island: OverlayHandle<IslandScreen>,
    clock: Rc<dyn Fn() -> f64>,
    /// Whether it is known that the app can be used. There is no island before that.
    good: bool,
    place: Option<Place>,
    /// Where that screen is, and how large.
    screen: Frame,
    /// What the island shows.
    now: Island,
    /// Whether there is room around the island.
    room: bool,
    /// Whether the overlay is on the screen.
    there: bool,
    /// Clicks anywhere on the screen, while they matter.
    clicks: Option<DesktopPointerSubscription>,
    away: Away,
    way: Way,
    full_screen: bool,
    /// Where the window is or was last, and what else is kept.
    kept: Kept,
    /// The file for that, and what stands there. `None` where nothing is kept.
    file: Option<(PathBuf, Kept)>,
    start: Option<Start>,
}

/// The moment in which the overlay is hidden, so that it loses the keyboard. Nobody hears it when it asks
/// for it again meanwhile, so it asks once it is back.
#[derive(Default)]
pub struct Away {
    is: bool,
    wants_keys: bool,
}

impl Away {
    pub fn goes(&mut self) {
        (self.is, self.wants_keys) = (true, false);
    }

    /// The keyboard is wanted. Gives whether to ask for it now.
    pub fn wants_keys(&mut self) -> bool {
        self.wants_keys = self.is;
        !self.is
    }

    /// It is there again. Gives whether to ask for the keyboard now.
    pub fn is_back(&mut self) -> bool {
        self.is = false;
        std::mem::take(&mut self.wants_keys)
    }
}

/// What the island and the window have to do with each other now.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    Apart,
    /// The island becomes the window.
    Opens,
    /// The window becomes the island; `again` when it is wanted again by now.
    Folds {
        again: bool,
    },
}

/// Where the app keeps something.
pub struct Files {
    pub settings: PathBuf,
    pub log: Log,
}

/// Finds out whether the app can be used, and then calls [`stand`] and [`begin`], or [`unfit`]. It does so
/// on a thread of its own.
pub type Start = Box<dyn Fn() + Send>;

/// A screen that is not known. It is as large as any.
const NO_SCREEN: Frame = [0.0, 0.0, f64::MAX, f64::MAX];

/// Tells the time in seconds. It only goes forward.
pub type Clock = Box<dyn Fn() -> f64>;

/// The app, ready to run. `waja` is the full path of the program, and `home` the folder that is
/// written as `~`. The island is there after [`stand`], and [`begin`] gives it the way to `waja`.
pub fn app(kept: Kept, waja: String, home: String, clock: Clock) -> App<Screen> {
    build(kept, waja, home, clock, None)
}

pub fn with_speech(
    kept: Kept,
    waja: String,
    home: String,
    clock: Clock,
    root: PathBuf,
    helper: PathBuf,
) -> App<Screen> {
    build(kept, waja, home, clock, Some(Audio::new(root, helper)))
}

fn build(kept: Kept, waja: String, home: String, clock: Clock, audio: Option<Audio>) -> App<Screen> {
    let spec = AppSpec {
        size: WINDOW,
        min_size: Some(SMALLEST),
        poll: Some(poll),
        ..window::spec()
    };
    let app = App::new(spec).font_smoothing(waja_app::look::smoothing());
    #[cfg(target_os = "macos")]
    let app = app
        .standard_menus()
        .titlebar(rune::Titlebar::new(48.0).traffic_lights(20.0, 25.0));
    let mut app = app
        .windowless()
        .accessory()
        .tab_visits_controls(true)
        .on_close_request(|s, _| {
            if s.voice.active() {
                s.control(Control::Cancel);
            }
            if s.asks_to_close() {
                return CloseResponse::Defer; // it closes once the user has said so
            }
            if glass(s).is_some_and(|(_, glass)| glass.folds()) {
                CloseResponse::Defer // it closes below the shape
            } else {
                CloseResponse::Close
            }
        })
        .on_close(|s, _| {
            s.closed();
            if let Some((_, glass)) = glass(s) {
                glass.closed();
            }
        })
        .on_placement(|s, placement, _| {
            if let Some((_, glass)) = glass(s) {
                glass.moved(&placement);
            }
            false
        })
        .on_reopen(|s, _, tx| {
            wanted(s, tx);
            true
        })
        // the menu of the app, Cmd+Q, the Dock and the menu bar; who turns the computer off has said so
        .on_quit_request_with_reason(|s, reason, tx| {
            if reason.is_session_end() {
                if let Some((_, glass)) = glass(s) {
                    glass.desk.end();
                }
                return QuitResponse::Quit;
            }
            // the page that says why the app did not start draws no question, and nothing runs behind it
            let quit = if s.unfit.is_some() {
                Action::Quit
            } else {
                Action::AskQuit
            };
            s.on(Event::User(quit), tx);
            QuitResponse::Defer // it quits when its programs have ended
        })
        .on_quit(|s, _| {
            if let Some((_, glass)) = glass(s) {
                glass.pairing = None;
                glass.awake = None;
                glass.keep();
            }
            s.commit_update();
        });
    if audio.is_none() {
        app = app.global_shortcut(SHORTCUT, panel);
    }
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
            input: OverlayInput::None,
            ..OverlayOptions::default()
        })
        .macos_level(LEVEL)
        .animate_reveal() // it comes back in the middle of a motion when the keyboard has gone
        .on_key(island::on_key)
        .poll(island::poll)
        .on_focus(|s, has, tx| s.keys(has, tx));
    let clock: Rc<dyn Fn() -> f64> = clock.into();
    let mut screen = IslandScreen::new(NO_NOTCH, false, tell(&handle)).clock(clock.clone());
    screen.set_language(kept.settings.language);
    if audio.is_some() {
        let handle = handle.clone();
        screen.microphone = Some(Box::new(move || handle.update(|s, tx| listen(s, tx, false))));
    }
    if let Some(path) = std::env::current_exe()
        .ok()
        .and_then(|p| {
            p.parent()?
                .parent()
                .map(|d| d.join("Helpers/Waja Control.app/Contents/MacOS/waja-control"))
        })
        .filter(|p| p.is_file())
    {
        let controller = Rc::new(std::cell::RefCell::new(Controller { path, child: None }));

        screen.steer = Some(Box::new(move |draft| controller.borrow_mut().show(&draft)));
        app = app.global_shortcut("ctrl+alt+d", |s, _| {
            if let Some((_, g)) = glass(s)
                && g.good
            {
                g.island.update(|s, _| {
                    if let Some(show) = &s.steer {
                        show(String::new());
                    }
                });
            }
        });
    }
    let island = app.overlay(overlay, screen);
    let post: Post = {
        let app = handle.clone();
        Arc::new(move |event| app.update(move |s, tx| s.on(event, tx)))
    };
    // Browser.m owns both ends. Duplicate the private writer once at startup.
    // Only the descriptor number (never a URL) travels in the process environment.
    let browser = std::env::var("WAJA_BROWSER_FD")
        .ok()
        .filter(|_| {
            cfg!(target_os = "macos")
                && std::env::current_exe()
                    .ok()
                    .and_then(|p| p.parent()?.parent().map(|d| d.join("Frameworks/WajaBrowser.dylib")))
                    .is_some_and(|p| p.is_file())
        })
        .and_then(|n| n.parse::<u32>().ok())
        .and_then(|fd| {
            std::fs::OpenOptions::new()
                .write(true)
                .open(format!("/dev/fd/{fd}"))
                .ok()
        });
    let embedded = browser.is_some();
    if embedded
        && let Some(fd) = std::env::var("WAJA_BROWSER_REPLY_FD")
            .ok()
            .and_then(|n| n.parse::<u32>().ok())
        && let Ok(pipe) = std::fs::File::open(format!("/dev/fd/{fd}"))
    {
        let screen = handle.clone();
        std::thread::spawn(move || {
            use std::io::{BufRead, BufReader};
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                if let Ok((ticket, ok, text)) = serde_json::from_str::<(u64, bool, String)>(&line) {
                    screen.update(move |s, tx| s.browser_reply(ticket, ok, text, tx));
                }
            }
        });
    }
    let wake = handle.clone();
    let glass = Glass {
        pair_port: None,
        pairing: None,
        awake: None,
        names: files::Index::default(),
        images: rune::ImageCache::new(Arc::new(move || {
            wake.update(|_, _| {});
        })),
        browser,
        tray: None,
        audio,
        desk: Desk::new(post, home.clone()),
        app: handle.clone(),
        island,
        clock,
        good: false,
        place: None,
        screen: NO_SCREEN,
        now: Island::Rest,
        room: false,
        there: false,
        clicks: None,
        away: Away::default(),
        way: Way::Apart,
        full_screen: false,
        kept: kept.clone(),
        file: None,
        start: None,
    };
    let shell = Shell::new(kept.settings, waja)
        .with_places(kept.places)
        .with_unread(kept.unread);
    let moves = handle.clone();
    let app = app
        .with_state(
            Screen::new(shell, home, Some(Box::new(glass)))
                .with_sidebar(kept.sidebar)
                .with_team(kept.team)
                .desktop(cfg!(target_os = "macos"))
                .with_browser(embedded),
        )
        .on_displays(move |_, _| with(&moves, |_, glass, _| glass.stand()));
    handle.update(|s, _| shortcut(s));
    app
}

/// The app keeps its settings and the place of its window from now on, and writes down what happens.
pub fn files(app: &AppHandle<Screen>, files: Files) {
    with(app, move |_, glass, _| {
        glass.file = Some((files.settings, glass.kept.clone()));
        glass.desk.log(files.log);
    });
}

/// The files of the app belong together, so the island comes.
pub fn stand(app: &AppHandle<Screen>) {
    app.update_if(|s, _| {
        if !s.voice.available
            && let Some(host) = s.host.as_deref_mut()
            && let Some(g) = (host as &mut dyn Any).downcast_mut::<Glass>()
            && let Some(audio) = &mut g.audio
        {
            audio.setup(&g.app, &mut s.voice);
        }
        s.unfit.take().is_some()
    });
    with(app, |shell, glass, _| {
        glass.good = !shell.ends();
        glass.island.update(|s, _| s.unavailable = false);
        glass.stand();
    });
}

/// The app cannot be used. The window says why, and there is no island.
pub fn unfit(app: &AppHandle<Screen>, why: Unfit) {
    app.update(|s, tx| {
        if let Some((_, glass)) = glass(s) {
            glass.island.update(|s, _| s.unavailable = true);
            glass.desk.note("unfit");
            glass.window(tx);
        }
        s.unfit = Some(why);
    });
}

/// Starts what the app needs, now and whenever the user wants to try it again.
pub fn start(app: &AppHandle<Screen>, start: Start) {
    with(app, |_, glass, _| {
        start();
        glass.start = Some(start);
    });
}

/// Start the entrance as soon as the bundle is verified, even before setup answers.
pub fn launch(app: &AppHandle<Screen>) {
    stand(app);
    window(app);
}

/// Opens the window, or brings it to the front.
pub fn window(app: &AppHandle<Screen>) {
    app.update(wanted);
}

pub(crate) fn panel(s: &mut Screen, tx: &mut Tx) {
    if let Some((shell, glass)) = glass(s)
        && glass.good
    {
        let now = glass.now;
        glass.touch(shell, Touch::Shortcut, &now, tx);
    }
}

fn wanted(s: &mut Screen, tx: &mut Tx) {
    if let Some((shell, glass)) = glass(s) {
        let now = glass.time();
        let all = glass.desk.window(shell, now);
        glass.does(all, tx);
    }
}

/// Gives the app its way to `waja`.
pub fn begin(app: &AppHandle<Screen>, port: Arc<dyn Port>) {
    stand(app);
    with(app, |shell, glass, tx| {
        let now = glass.time();
        glass.pair_port = Some(port.clone());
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
            app.update(move |s, tx| {
                if matches!(touch, Touch::Escape | Touch::PressOutside) && current == Island::Panel && s.voice.active()
                {
                    s.control(Control::Cancel);
                    s.voice.open = false;
                }
                if let Some((shell, g)) = glass(s) {
                    g.touch(shell, touch, &current, tx);
                }
            });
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
        Told::Grown => with(&app, |_, glass, tx| glass.grown(tx)),
        Told::Covered => with(&app, |_, glass, _| glass.app.close()),
        Told::Settled => with(&app, |_, glass, tx| glass.settled(tx)),
    })
}

/// Install the menu bar icon on the UI thread so the menu can follow the selected language.
pub fn enable_tray(app: &AppHandle<Screen>) {
    with(app, |_, g, _| {
        g.tray = crate::tray::show(&g.app, g.kept.settings.language);
    });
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
    let elapsed_changed = window::poll(s, clock, tx);
    let Some((shell, glass)) = glass(s) else {
        return false;
    };
    let now = glass.time();
    let all = glass.desk.due(shell, now);
    let due = !all.is_empty();
    glass.does(all, tx); // and waits again, also when this was a moment too early
    s.catches_up() || due || elapsed_changed
}

pub(crate) fn listen(s: &mut Screen, tx: &mut Tx, hold: bool) {
    if s.shell.ends() || s.unfit.is_some() {
        return;
    }
    if s.voice.active() {
        s.control(Control::Finish);
        return;
    }
    s.control(if hold { Control::Hold } else { Control::Listen });
    if s.voice.active()
        && let Some((_, g)) = glass(s)
    {
        g.island.update(|island, _| island.meter = Some(Default::default()));
    }
    if s.voice.active()
        && let Some((shell, g)) = glass(s)
        && !g.app.is_visible()
        && !matches!(g.now, Island::Ask { .. })
    {
        if g.now != Island::Panel {
            let now = g.now;
            g.touch(shell, Touch::Shortcut, &now, tx);
        }
    } else {
        wanted(s, tx);
    }
}

pub(crate) fn heard(app: &AppHandle<Screen>, generation: u64, event: serde_json::Value) {
    app.update(move |s, tx| {
        if generation != s.voice.generation || !s.voice.active() {
            return;
        }
        let finished = voice::update(&mut s.voice, generation, event);
        let meter = s.voice.meter.clone();
        if let Some((_, g)) = glass(s) {
            g.island.update(move |island, _| island.meter = meter);
        }
        if finished {
            s.finish_voice(tx);
            if s.voice.open {
                wanted(s, tx);
            }
        }
    });
}

impl Glass {
    fn browser_message(&mut self, message: &str) {
        use std::io::Write;
        if let Some(pipe) = &mut self.browser {
            let _ = pipe.write_all(format!("{message}\n").as_bytes());
        }
    }
}

mod files;
mod media;
mod pairing;
mod updates;
impl Host for Glass {
    fn connects_apps(&self) -> bool {
        true
    }
    fn pair(&mut self, action: window::PairAction, generation: u64, folder: &str) -> bool {
        match action {
            window::PairAction::Start | window::PairAction::Remote => {
                self.pairing = None;
                self.pairing = self.pair_port.as_ref().and_then(|port| {
                    pairing::Service::start(
                        self.app.clone(),
                        generation,
                        matches!(action, window::PairAction::Remote),
                        port.clone(),
                        folder.to_owned(),
                    )
                });
                self.pairing.is_some()
            }
            window::PairAction::Accept => self.pairing.as_ref().is_some_and(pairing::Service::accept),
            window::PairAction::Stop => {
                self.pairing = None;
                true
            }
        }
    }
    fn login(&mut self, on: Option<bool>) {
        let app = self.app.clone();
        if let Some(port) = &self.pair_port {
            port.login(on, Box::new(move |told| app.update(move |s, _| s.login_is(told))));
        }
    }
    fn ask_to_notify(&mut self) -> bool {
        let app = self.app.clone();
        let answered = Box::new(move || app.update(|s, tx| s.may_notify(tx)));
        self.pair_port.as_ref().is_some_and(|port| port.ask_to_notify(answered))
    }
    fn keep_awake(&mut self, awake: bool) -> bool {
        self.awake = awake.then(pairing::keep_awake).flatten();
        self.awake.is_some() == awake
    }
    fn bookmarks(&mut self, source: &str, thai: bool) {
        self.browser_message(&format!("bookmarks {} {source}", if thai { "th" } else { "en" }));
    }
    fn install_release(&mut self, release: &waja_app::views::updates::Release) -> bool {
        updates::install(self.app.clone(), release)
    }
    fn check_release(&mut self) -> bool {
        updates::check(self.app.clone())
    }
    fn hover_link(&mut self, url: Option<&str>) {
        self.browser_message(&format!("hover {}", url.unwrap_or_default()));
    }
    fn document(&self, path: &str, root: &str) -> bool {
        media::file(path, Some(root), false).is_some()
    }
    fn file(&self, path: &str) -> Option<String> {
        std::fs::canonicalize(path).ok()?.into_os_string().into_string().ok()
    }
    fn named(&self, root: &str, name: &str) -> Vec<String> {
        let app = self.app.clone();
        self.names.named(root, name, move || app.update(|s, _| s.files_known()))
    }
    fn read_file(&self, path: &str) -> bool {
        let (app, path) = (self.app.clone(), path.to_owned());
        if std::path::Path::new(&path).is_dir() {
            return false;
        }
        let reads = move || {
            let text = files::text(path.as_ref());
            app.update(move |s, tx| s.file_read(&path, text, tx));
        };
        std::thread::Builder::new().spawn(reads).is_ok()
    }
    fn reveal(&self, path: &str) -> bool {
        self.file(path).is_some_and(|path| media::reveal(path.into()))
    }
    fn thumbnail(&self, path: &str, root: Option<&str>) -> Option<rune::Image> {
        let path = media::file(path, root, true)?;
        Some(self.images.file_scaled(path, 460., 2.))
    }
    fn save_image(&self, path: &str, root: Option<&str>, dest: &std::path::Path) -> bool {
        media::save_image(path, root, dest).is_ok()
    }
    fn save_text(&self, text: &str, dest: &std::path::Path) -> bool {
        std::fs::write(dest, text).is_ok()
    }
    fn image_preview(&self, path: &str, root: Option<&str>) -> Option<rune::Image> {
        let path = media::file(path, root, true)?;
        Some(self.images.file_scaled(path, 1200., 2.))
    }
    fn follow_up(&mut self, slot: waja_app::chat::Slot, number: u64, cwd: &str, user: &str, answer: &str) -> bool {
        let Some(port) = &self.pair_port else { return false };
        let app = self.app.clone();
        port.follow_up(
            cwd,
            user,
            answer,
            Box::new(move |result| {
                let suggestion = result
                    .ok()
                    .and_then(|line| serde_json::from_str::<serde_json::Value>(&line).ok())
                    .and_then(|value| value["suggestion"].as_str().map(str::to_owned));
                app.update(move |s, _| s.follow_up_received(slot, number, suggestion));
            }),
        )
    }
    fn title(&mut self, slot: waja_app::chat::Slot, cwd: &str, user: &str) {
        let Some(port) = &self.pair_port else { return };
        let app = self.app.clone();
        port.title(
            cwd,
            user,
            Box::new(move |result| {
                let title = result
                    .ok()
                    .and_then(|line| serde_json::from_str::<serde_json::Value>(&line).ok())
                    .and_then(|value| value["title"].as_str().map(str::to_owned));
                if let Some(title) = title {
                    app.update(move |s, tx| s.title_received(slot, title, tx));
                }
            }),
        );
    }
    fn draft_agent(&mut self, number: u64, cwd: &str, name: &str, job: &str) -> bool {
        let Some(port) = &self.pair_port else { return false };
        let app = self.app.clone();
        port.draft_agent(
            cwd,
            name,
            job,
            Box::new(move |result| {
                let draft = result.and_then(|line| {
                    let answer: Option<serde_json::Value> = serde_json::from_str(&line).ok();
                    let draft = answer.and_then(|answer| answer["instructions"].as_str().map(str::to_owned));
                    draft.ok_or_else(|| words::WAJA_NOT_UNDERSTOOD.into())
                });
                app.update(move |s, tx| s.agent_drafted(number, draft, tx));
            }),
        )
    }
    fn close_window(&mut self) -> bool {
        self.folds()
    }
    fn preview_file(&self, path: &str, root: Option<&str>) {
        if let Some(path) = media::file(path, root, false) {
            media::preview(path);
        }
    }
    fn appearance(&self) -> Option<bool> {
        self.kept.dark
    }
    fn entrance_theme(&mut self, dark: Option<bool>) {
        self.kept.dark = dark;
        self.keep();
        self.island.update(move |s, _| s.window_dark = dark);
    }
    fn browser_theme(&mut self, dark: Option<bool>) {
        self.browser_message(match dark {
            Some(true) => "dark",
            Some(false) => "light",
            None => "system",
        });
    }

    fn browser_command(&mut self, ticket: u64, message: &waja_protocol::FromWaja) -> bool {
        use std::io::Write;
        let encoded = waja_protocol::encode_from(message);
        self.browser
            .as_mut()
            .is_some_and(|pipe| writeln!(pipe, "[{ticket},{encoded}]").is_ok())
    }

    fn cancel_browser(&mut self, ticket: u64) {
        self.browser_message(&format!("[{ticket},null]"));
    }

    fn navigate(&mut self, url: &str) {
        self.browser_message(url);
    }

    fn save_sidebar(&mut self, order: &window::SidebarOrder) {
        self.kept.sidebar.clone_from(order);
        self.keep();
    }

    fn save_team(&mut self, view: window::TeamView) {
        self.kept.team = view;
        self.keep();
    }

    fn visible_time(&self) -> Option<f64> {
        self.app.is_visible().then(|| self.time())
    }
    fn voice(&mut self, v: &mut Voice, action: Control) {
        if let Some(audio) = &mut self.audio {
            audio.control(&self.app, v, action);
        }
        if matches!(action, Control::Cancel) {
            self.island.update(|island, _| island.meter = None);
        }
    }

    fn read_back(&mut self, text: &str, rate: f32) {
        if let Some(audio) = &mut self.audio {
            audio.read(text, rate);
        }
    }

    fn on(&mut self, shell: &mut Shell, event: Event, tx: &mut Tx) {
        let now = self.time();
        let all = self.desk.on(shell, event, now);
        self.does(all, tx);
    }

    fn tries_again(&mut self) {
        if let Some(start) = &self.start {
            start();
        }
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
        if all.contains(&Do::Window) {
            self.window(tx); // before the island folds, so that it grows as it is now
        }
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
            Do::TakeKeys => {
                if self.away.wants_keys() {
                    self.island.request_keys();
                }
            }
            Do::GiveKeys if self.way == Way::Opens => {} // the window takes it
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
            Do::AskToQuit {
                working,
                open,
                schedules,
            } => self.app.update(move |s, _| s.ask_to_quit(working, open, schedules)),
            Do::Window => {} // done before the others
            Do::Keep(settings) => {
                let language = settings.language;
                if language != self.kept.settings.language {
                    self.island.update(move |s, _| s.set_language(language));
                    crate::tray::apply_language(language);
                    if let Some(tray) = &self.tray {
                        tray.set_menu(crate::tray::local_menu(language));
                    }
                    let _ = self.app.set_menu([]);
                }
                self.kept.settings = settings;
                self.keep();
            }
            Do::KeepPlaces(places) => {
                self.kept.places = places;
                self.keep();
            }
            Do::Leave => {
                self.good = false;
                self.there = false;
                self.island.hide();
                self.app.hide();
                self.app.set_dock_icon(false);
            }
            Do::Quit => self.app.quit(),
        }
    }

    // ---- where it is, and how large ----

    /// Goes to the screen it belongs on, when that is another one now.
    fn stand(&mut self) {
        if !self.good {
            return;
        }
        let screens = screens();
        let Some(found) = place(&screens).filter(|found| self.place.as_ref() != Some(found)) else {
            return;
        };
        let begins = self.place.is_none();
        let here = screens.iter().find(|screen| screen.display == found.display);
        self.place = Some(found);
        let margin = if found.notch.is_some() {
            0.0
        } else {
            here.map_or(32., |s| (s.work[1] - s.bounds[1]).max(0.) as f32 + 6.)
        };
        self.screen = here.map_or(NO_SCREEN, |screen| screen.bounds);
        // The transition uses overlay-local coordinates, including on a Mac with no notch.
        self.screen[1] += f64::from(margin);
        self.screen[3] -= f64::from(margin);
        self.island.set_placement(Some(OverlayPlacement::Edge {
            edge: ScreenEdge::Top,
            margin,
            align: Align::Center,
            inset: 0.0,
        }));
        self.island.set_display(match found.display {
            0 => DisplayTarget::Primary,
            number => DisplayTarget::Native(NativeDisplayId::MacOS(number)),
        });
        let (notch, real) = (self.notch(), found.notch.is_some());
        self.island.update(move |s, _| (s.notch, s.real_notch) = (notch, real));
        self.takes_room();
        if begins && self.there {
            self.island.after_presented(|s, _, tx| s.look(tx)); // the pointer may be there already
        }
    }

    fn notch(&self) -> (f32, f32) {
        let notch = self.place.and_then(|place| place.notch);
        notch.map_or(NO_NOTCH, |(width, height)| (width as f32, height as f32))
    }

    fn canvas(&self) -> (f32, f32) {
        let (width, height) = island::canvas(self.notch());
        (width.min(self.screen[2] as f32), height.min(self.screen[3] as f32))
    }

    /// Is as large as it has to be now.
    fn takes_room(&mut self) {
        match (self.way, self.room) {
            (Way::Apart, true) => {
                self.island.resize(self.canvas());
                self.island.set_input(OverlayInput::Regions);
            }
            (Way::Apart, false) => self.fit(),
            _ => {} // it is as large as the screen, for a moment
        }
    }

    /// Makes room for every state. Only the island itself takes the pointer then. What comes is shown
    /// once the room is there, as the island would jump to it otherwise.
    fn widen(&mut self) {
        self.room = true;
        if self.way != Way::Apart {
            return;
        }
        self.takes_room();
        self.island.update(|s, _| s.hold());
        if !std::mem::replace(&mut self.there, true) {
            self.island.show();
        }
        self.island.after_presented(|s, _, tx| s.release(tx));
    }

    /// Leave the menu bar entirely to the system once the island folds away.
    fn fit(&mut self) {
        if self.way != Way::Apart {
            return;
        }
        if self.now == Island::Rest {
            self.island.set_input(OverlayInput::None);
            if std::mem::take(&mut self.there) {
                self.island.hide();
            }
            return;
        }
        if let Some(size) = island::size(&self.now, self.notch()) {
            self.island.resize(size);
        }
        self.island.set_input(OverlayInput::All);
        if !std::mem::replace(&mut self.there, true) {
            self.island.show();
        }
    }

    // ---- the window ----

    /// The window is wanted. One that is open comes to the front; else the island becomes it.
    fn window(&mut self, tx: &mut Tx) {
        match self.way {
            Way::Opens => {} // Setup and Dock reopen can both request the same entrance.
            Way::Folds { .. } => self.way = Way::Folds { again: true },
            Way::Apart if self.app.is_visible() => self.app.open(),
            Way::Apart => {
                let screens = screens();
                if let Some(at) = self.place.or_else(|| place(&screens)) {
                    self.kept.window = Some(frame(self.kept.window, &screens, &at));
                }
                match self.in_view() {
                    Some(window) => {
                        self.way = Way::Opens;
                        self.covers_screen(move |s, screen, tx| s.opens(window, screen, tx));
                    }
                    None => self.open(tx),
                }
            }
        }
    }

    /// Opens it where it belongs, with its icon in the Dock.
    fn open(&self, tx: &mut Tx) {
        if let Some(frame) = self.kept.window {
            // Restore once in global logical points. Rune reapplies a persistent
            // display placement on scale changes, undoing a drag across monitors.
            tx.instant();
            tx.set_window_frame(frame.map(|side| side as f32));
        }
        self.app.set_dock_icon(true);
        self.app.open();
    }

    /// Where the window is on the screen of the island. `None` when its middle is on another one, or when
    /// there is no island: then it comes and goes without the shape.
    fn in_view(&self) -> Option<Rect> {
        let there = self.good && self.place.is_some() && self.island.failure().is_none();
        let [left, top, wide, high] = self.screen;
        let [x, y, width, height] = self.kept.window.filter(|_| there)?;
        let (x, y) = (x - left, y - top);
        let middle = (x + width / 2.0, y + height / 2.0);
        let inside = (0.0..wide).contains(&middle.0) && (0.0..high).contains(&middle.1);
        inside.then(|| [x, y, width, height].map(|side| side as f32))
    }

    /// Makes the overlay as large as the screen, and lets the island do something there.
    fn covers_screen(&mut self, then: impl FnOnce(&mut IslandScreen, f32, &mut Tx) + Send + 'static) {
        let [.., wide, high] = self.screen.map(|side| side as f32);
        self.island.update(|s, _| s.hold());
        self.island.resize((wide, high));
        self.island.set_input(OverlayInput::None);
        if !std::mem::replace(&mut self.there, true) {
            self.island.show();
        }
        self.island.after_presented(move |s, _, tx| {
            then(s, wide, tx);
            s.release(tx);
        });
    }

    /// The shape is as large as the window, which comes below it. It goes when that is seen.
    fn grown(&mut self, tx: &mut Tx) {
        if !self.good {
            return; // the app ends
        }
        let island = self.island.clone();
        self.open(tx);
        tx.after_presented(move |_: &mut Screen, _, _| island.update(|s, _| s.uncover()));
    }

    /// Whether the window becomes the island, and so closes in a moment. Else it closes as any other, as
    /// it does when they press again.
    fn folds(&mut self) -> bool {
        let apart = self.way == Way::Apart && !self.full_screen;
        let window = self.in_view().filter(|_| apart);
        if let Some(window) = window {
            self.way = Way::Folds { again: false };
            self.covers_screen(move |s, screen, tx| s.folds(window, screen, tx));
        }
        window.is_some()
    }

    /// The shape is gone.
    fn settled(&mut self, tx: &mut Tx) {
        let way = std::mem::replace(&mut self.way, Way::Apart);
        if !self.good {
            return; // the app ends
        }
        self.takes_room();
        if self.there {
            self.island.after_presented(|s, _, tx| s.look(tx)); // the pointer did not count meanwhile
        }
        self.keep();
        if way == (Way::Folds { again: true }) {
            self.window(tx);
        }
    }

    fn closed(&mut self) {
        self.app.set_dock_icon(false);
        self.full_screen = false;
        if self.way == Way::Apart {
            self.keep();
        }
    }

    fn moved(&mut self, window: &WindowPlacement) {
        self.full_screen = window.full_screen;
        if window.full_screen || window.minimized {
            return;
        }
        let (x, y) = window.logical_position();
        let (width, height) = window.logical_content_size();
        let bar = f64::from(window.content_position.1 - window.position.1) / window.scale;
        self.kept.window = Some([x, y, width.into(), f64::from(height) + bar]);
    }

    /// Writes down what is new of what is kept.
    fn keep(&mut self) {
        if let Some((path, there)) = &mut self.file
            && *there != self.kept
        {
            match keep::write(path, &self.kept) {
                Ok(()) => *there = self.kept.clone(),
                Err(_) => self.desk.note("settings: not kept"),
            }
        }
    }

    // ---- the keyboard and the pointer ----

    /// An overlay of macOS loses the keyboard only when it goes, and it comes again without it.
    fn give_keys(&mut self) {
        self.away.goes();
        let app = self.app.clone();
        self.island.hide();
        self.island
            .after_hidden(move |_, _| with(&app, |_, glass, _| glass.is_back()));
    }

    /// The overlay was hidden and has no keyboard any more.
    fn is_back(&mut self) {
        if self.there {
            self.island.show();
        }
        if self.away.is_back() {
            self.island.request_keys();
        }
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

// The child owns an accessory panel. The pipe carries drafts only, never approval or execution.
// Closing the pipe also closes the panel, including on an unexpected parent exit.
struct Controller {
    path: PathBuf,
    child: Option<std::process::Child>,
}

impl Controller {
    fn show(&mut self, draft: &str) {
        use std::io::Write;
        use std::process::{Command, Stdio};
        if self.child.as_mut().is_some_and(|c| !matches!(c.try_wait(), Ok(None))) {
            self.child = None;
        }
        if self.child.is_none() {
            let mut command = Command::new(&self.path);
            command
                .env_clear()
                .envs(crate::path::children(|name| std::env::var(name).ok()))
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            self.child = crate::process::start(&mut command).ok();
        }
        if let Some(input) = self.child.as_mut().and_then(|c| c.stdin.as_mut()) {
            let draft = draft.chars().take(2048).collect::<String>();
            let _ = writeln!(input, "{}", serde_json::json!({"draft":draft}));
        }
    }
}
