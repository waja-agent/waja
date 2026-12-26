//! What goes on when the app is gone: what the user is asked when they quit, what they are told of the work
//! that nobody can talk with, and what they set.

use rune::{El, TextEdit, Tx, col, el, row, text};
use rune_kit::{Dialog, TextInput};
use waja_protocol::keeper::KeeperSettings;

use super::parts::{self, Kind, icons, lines};
use super::setup::{Draw, preferences};
use super::still;
use super::sure::Sure;
use super::window::Screen;
use crate::look::{self, Ground};
use crate::port::Tie;
use crate::shell::{Action, Background, Leave};
use crate::words;

// ---- what is asked ----

/// The buttons, by the names that say what they do.
pub(super) const KEEP: &str = "quit-keep";
const STOP: &str = "quit-stop";
const QUIT: &str = "quit-now";
const CLOSE: &str = "close-waja";
const LOST_STOP: &str = "lost-stop";
const LOST_STOP_NOW: &str = "lost-stop-now";

/// A question with more than one way to go on.
pub enum Asks {
    /// To quit, while so many chats work, or something runs in the terminals of others. When neither is so
    /// there are `schedules`, which go on without the app.
    Quit {
        working: usize,
        open: bool,
        schedules: usize,
        /// Whether the answer is to be kept.
        remember: bool,
    },
    /// The system asks whether Waja may notify. Its question would go with the app.
    Notify,
    /// Work goes on that nobody can talk with.
    Lost,
    /// Whether to stop it.
    StopLost,
}

impl Asks {
    /// The buttons that do something.
    pub(super) fn buttons(&self, tie: Tie) -> &'static [&'static str] {
        match self {
            Asks::Quit { schedules: 1.., .. } => &[CLOSE],
            Asks::Quit { .. } if tie == Tie::Kept => &[KEEP, STOP],
            Asks::Quit { .. } | Asks::Notify => &[QUIT],
            Asks::Lost => &[LOST_STOP],
            Asks::StopLost => &[LOST_STOP_NOW],
        }
    }

    /// Whether there is still what it is about.
    pub(super) fn holds(&self, tie: Tie) -> bool {
        match self {
            // without a keeper they do not go on
            Asks::Quit { schedules, .. } => *schedules == 0 || tie == Tie::Kept,
            Asks::Notify => true,
            Asks::Lost | Asks::StopLost => lost(tie).is_some(),
        }
    }
}

/// How much works that nobody can talk with.
fn lost(tie: Tie) -> Option<u64> {
    match tie {
        Tie::Refused { working, .. } if working > 0 => Some(working),
        _ => None,
    }
}

impl Screen {
    /// The shell wants to know whether to quit while so many chats work, or something runs in others. When
    /// neither is so the user is only told that so many schedules go on.
    pub fn ask_to_quit(&mut self, working: usize, open: bool, schedules: usize) {
        if !self.pause_update_for_work() {
            self.sure = Some(Sure::Background(Asks::Quit {
                working,
                open,
                schedules,
                remember: false,
            }));
        }
    }

    /// The user has answered the system, or it does not wait for them.
    pub fn may_notify(&mut self, tx: &mut Tx) {
        if matches!(self.sure, Some(Sure::Background(Asks::Notify))) {
            self.sure = None;
            self.act(Action::QuitKeeping, tx);
        }
    }

    /// Whether the keeper begins when the user logs in, as the system has it, or why that is not known.
    pub fn login_is(&mut self, told: Result<bool, String>) {
        self.set_up.nav.background.login = Some(told);
    }

    /// For a picture: what was typed as the most tokens.
    pub(super) fn types_tokens(&mut self, text: &str) {
        self.set_up.nav.background.tokens = TextEdit::new(text);
    }

    /// Something has happened: the user may have to hear of work that cannot be reached, and the page may be
    /// there now.
    pub(super) fn background_goes_on(&mut self) {
        let is_lost = lost(self.shell.tie()).is_some();
        if !is_lost {
            self.lost_told = false;
            self.sure
                .take_if(|sure| matches!(sure, Sure::Background(Asks::Lost | Asks::StopLost)));
        } else if !self.lost_told && self.sure.is_none() {
            self.lost_told = true;
            self.sure = Some(Sure::Background(Asks::Lost));
        }
        if !preferences::sees_background(self) {
            self.set_up.nav.background = Page::default(); // the system is asked again the next time
        } else if self.shell.tie() == Tie::Kept && !self.set_up.nav.background.asked {
            let set = &self.shell.settings().background.keeper;
            let number = |set: Option<u64>| TextEdit::new(set.map(words::whole).unwrap_or_default());
            self.set_up.nav.background = Page {
                asked: true,
                login: None,
                minutes: number(set.minutes),
                tokens: number(set.tokens),
            };
            self.asks_login(None);
        }
    }

    fn asks_login(&mut self, on: Option<bool>) {
        if let Some(host) = &mut self.host {
            host.login(on);
        }
    }

    /// Does what the button of a question says.
    pub(super) fn answers(&mut self, asks: Asks, key: &str, tx: &mut Tx) {
        match (asks, key) {
            (Asks::Quit { remember, .. }, KEEP) => {
                self.keeps_answer(Leave::Keep, remember, tx);
                self.goes_behind(tx);
            }
            (Asks::Quit { remember, .. }, STOP) => {
                self.keeps_answer(Leave::Stop, remember, tx);
                self.act(Action::Quit, tx);
            }
            (Asks::Quit { .. }, CLOSE) => {
                self.sets_background(|background| background.told = true, tx);
                self.goes_behind(tx);
            }
            (Asks::Quit { .. }, QUIT) => self.act(Action::Quit, tx),
            (Asks::Notify, QUIT) => self.act(Action::QuitKeeping, tx),
            (Asks::Lost, LOST_STOP) => self.sure = Some(Sure::Background(Asks::StopLost)),
            (Asks::StopLost, LOST_STOP_NOW) => self.act(Action::StopAll, tx),
            // it was a button of what stood there before, which has turned into another question meanwhile
            (asks, _) => self.sure = Some(Sure::Background(asks)),
        }
    }

    fn keeps_answer(&mut self, leave: Leave, remember: bool, tx: &mut Tx) {
        if remember {
            self.sets_background(|background| background.leave = leave, tx);
        }
    }

    fn sets_background(&mut self, set: impl FnOnce(&mut Background), tx: &mut Tx) {
        let mut background = self.shell.settings().background.clone();
        set(&mut background);
        self.act(Action::SetBackground(background), tx);
    }

    /// Quits, and the work goes on. The user has to have said by then whether they want to hear of it.
    fn goes_behind(&mut self, tx: &mut Tx) {
        if self.host.as_mut().is_some_and(|host| host.ask_to_notify()) {
            self.sure = Some(Sure::Background(Asks::Notify));
        } else {
            self.act(Action::QuitKeeping, tx);
        }
    }

    /// The user has chosen on the page what becomes of the work.
    pub(super) fn chooses_leave(&mut self, leave: Leave, tx: &mut Tx) {
        self.sets_background(|background| background.leave = leave, tx);
        if leave == Leave::Keep
            && let Some(host) = &mut self.host
        {
            host.ask_to_notify();
        }
    }
}

/// A question about what goes on, with all its ways side by side.
pub(super) fn dialog(s: &Screen, on: &Ground, asks: &Asks, over: &mut Vec<El>) {
    let lang = on.lang;
    let say = |words| Some(lang.text(words).to_string());
    let kept = s.shell.tie() == Tie::Kept;
    let does = |key: &'static str, kind, name: &'static str| {
        let name = if key == QUIT { lang.quit_now() } else { lang.text(name) };
        let button = parts::button(on, kind, name)
            .on_press(move |s: &mut Screen, tx: &mut Tx| s.do_it(key, tx))
            .build();
        s.careful(button, key, None)
    };
    let not = |name: &'static str| {
        parts::button(on, Kind::Plain, lang.text(name))
            .on_press(|s: &mut Screen| s.sure = None)
            .build()
            .key("sure-not")
    };
    let mut remembers = None;
    let (title, says, buttons) = match asks {
        Asks::Quit { schedules: 1.., .. } => (
            lang.text(words::SCHEDULES_GO_ON).to_string(),
            [None, None],
            vec![
                not(words::QUIT_NOT),
                does(CLOSE, Kind::First, words::CLOSE_WAJA).autofocus(),
            ],
        ),
        Asks::Quit {
            working,
            open,
            remember,
            ..
        } => {
            let title = match working {
                0 if kept => lang.text(words::STILL_OPEN).to_string(),
                0 => lang.text(words::OPEN_STOPS).to_string(),
                _ => lang.at_work(*working),
            };
            if kept {
                remembers = Some(remembering(on, *remember));
                let closes = if *open { say(words::STOP_ALL_CLOSES) } else { None };
                let schedules = !s.shell.schedules().is_empty();
                let stands = if schedules {
                    say(words::STOP_ALL_SCHEDULES)
                } else {
                    None
                };
                let buttons = vec![
                    does(KEEP, Kind::First, words::GO_ON_BEHIND).autofocus(),
                    does(STOP, Kind::Danger, words::STOP_ALL),
                    not(words::QUIT_NOT),
                ];
                (title, [closes, stands], buttons)
            } else {
                let works = if *working > 0 { say(words::APP_GONE_STOPS) } else { None };
                let open = if *open && *working > 0 {
                    say(words::OPEN_STOPS)
                } else {
                    None
                };
                let buttons = vec![not(words::QUIT_NOT), does(QUIT, Kind::Danger, words::QUIT_NOW)];
                (title, [works, open], buttons)
            }
        }
        Asks::Notify => (
            lang.text(words::SYSTEM_ASKS_TITLE).to_string(),
            [say(words::SYSTEM_ASKS), None],
            vec![not(words::QUIT_NOT), does(QUIT, Kind::Plain, words::QUIT_NOW)],
        ),
        Asks::Lost => (
            lang.lost(lost(s.shell.tie()).unwrap_or_default()),
            [say(words::LOST_GOES_ON), None],
            vec![
                not(words::WAIT_FOR_END).autofocus(),
                does(LOST_STOP, Kind::Danger, words::STOP_ALL),
            ],
        ),
        Asks::StopLost => (
            lang.text(words::STOP_ALL_ASKS).to_string(),
            [say(words::STOPS_LOST), None],
            vec![
                not(words::CANCEL),
                does(LOST_STOP_NOW, Kind::Danger, words::STOP_ALL_NOW),
            ],
        ),
    };
    let line = |says: String| text(says).font(look::TEXT).color(on.ink).wrap().w_full();
    let body = col()
        .w_full()
        .gap(8.)
        .children(says.into_iter().flatten().map(line))
        .children(remembers)
        .child(
            row()
                .w_full()
                .pt(8.)
                .gap(10.)
                .flex_wrap()
                .justify_end()
                .children(buttons),
        );
    // a dialog keeps its presses and its keys to itself
    let body = still::hears_keys::<Screen>(still::hears::<Screen>(body));
    Dialog::alert("sure", title)
        .open(true)
        .fit()
        .body_padded(true)
        .width(460.)
        .close_button(false)
        .on_close(|s: &mut Screen| s.sure = None)
        .child(body)
        .build(&on.kit, over);
}

/// Whether the answer is to be kept.
fn remembering(on: &Ground, remember: bool) -> El {
    let name = on.lang.text(words::KEEP_ANSWER);
    let tick = rune::icon(&icons::DONE, 14.)
        .color(on.paper)
        .opacity(if remember { 1. } else { 0. })
        .a11y_hidden();
    let mark = el()
        .size(18., 18.)
        .center()
        .radius(4.)
        .border(1., if remember { on.selection() } else { on.edge })
        .fill(if remember { on.selection() } else { on.field })
        .child(tick);
    row()
        .key("quit-remember")
        .role("checkbox")
        .label(name)
        .checked(remember)
        .focusable(true)
        .tab_always(true)
        .focus_ring(2., 2., on.focus())
        .h(32.)
        .pr(8.)
        .gap(8.)
        .items_center()
        .radius(6.)
        .on_press(|s: &mut Screen| {
            if let Some(Sure::Background(Asks::Quit { remember, .. })) = &mut s.sure {
                *remember = !*remember;
            }
        })
        .child(mark)
        .child(text(name).font(look::TEXT).color(on.ink))
}

// ---- what is set ----

/// What is on the page and not in the settings.
#[derive(Debug, Default)]
pub(super) struct Page {
    /// Whether it was filled, and the system was asked, since the page is there.
    asked: bool,
    /// What the system said last.
    login: Option<Result<bool, String>>,
    minutes: TextEdit,
    tokens: TextEdit,
}

#[derive(Clone, Copy)]
enum Most {
    Minutes,
    Tokens,
}

impl Most {
    fn edit(self, page: &Page) -> &TextEdit {
        match self {
            Most::Minutes => &page.minutes,
            Most::Tokens => &page.tokens,
        }
    }

    fn edit_mut(self, page: &mut Page) -> &mut TextEdit {
        match self {
            Most::Minutes => &mut page.minutes,
            Most::Tokens => &mut page.tokens,
        }
    }

    fn of(self, set: &KeeperSettings) -> Option<u64> {
        match self {
            Most::Minutes => set.minutes,
            Most::Tokens => set.tokens,
        }
    }

    fn set(self, set: &mut KeeperSettings, most: Option<u64>) {
        match self {
            Most::Minutes => set.minutes = most,
            Most::Tokens => set.tokens = most,
        }
    }
}

/// A number as a person writes it.
fn number(typed: &str) -> Option<u64> {
    let digits: String = typed.trim().chars().filter(|c| *c != ',').collect();
    let whole = !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit());
    digits.parse().ok().filter(|most| whole && *most > 0)
}

pub(super) fn leave_name(leave: Leave) -> &'static str {
    match leave {
        Leave::Ask => words::ASK_EACH_TIME,
        Leave::Keep => words::GO_ON,
        Leave::Stop => words::STOP_ALL,
    }
}

impl Draw<'_> {
    /// The page, or why there is nothing to set. `leave` opens the choice of what becomes of the work.
    pub(super) fn background(&self, leave: El) -> El {
        let (s, on) = (self.s, self.on);
        let lang = on.lang;
        let why = |words: &'static str| {
            let says = lines(lang.text(words), on.mute).font(look::TEXT);
            self.group("", vec![col().w_full().py(16.).child(says)])
        };
        match s.shell.tie() {
            Tie::Kept => {}
            Tie::Refused { working, .. } => {
                let stop = parts::button(on, Kind::Danger, lang.text(words::STOP_ALL))
                    .small()
                    .on_press(|s: &mut Screen| s.sure = Some(Sure::Background(Asks::StopLost)))
                    .build();
                let says = if working > 0 {
                    lang.lost(working)
                } else {
                    lang.text(words::LOST_WAITS).to_string()
                };
                return self.group("", vec![self.setting(&says, lang.text(words::LOST_GOES_ON), stop)]);
            }
            Tie::Alone if s.shell.was_tied() => return why(words::NO_KEEPER),
            Tie::Alone => return why(words::ONLY_SIGNED),
        }
        let set = &s.shell.settings().background.keeper;
        let quits = self.setting(
            lang.text(words::WHEN_QUITTING),
            &match s.shell.settings().background.leave {
                Leave::Stop => [words::WHEN_QUITTING_MEANS, words::STOP_ALL_SCHEDULES]
                    .map(|says| lang.text(says))
                    .join(" "),
                _ => lang.text(words::WHEN_QUITTING_MEANS).to_owned(),
            },
            leave,
        );
        let awake = set.awake;
        let awake = switch(self, words::STAY_AWAKE, words::STAY_AWAKE_MEANS, awake, move |set| {
            set.awake = !awake
        });
        let ceilings = vec![
            self.ceiling(
                Most::Minutes,
                words::TIME_CEILING,
                words::TIME_CEILING_MEANS,
                words::MINUTES,
            ),
            self.ceiling(
                Most::Tokens,
                words::TOKEN_CEILING,
                words::TOKEN_CEILING_MEANS,
                words::TOKENS,
            ),
        ];
        col()
            .w_full()
            .gap(28.)
            .child(self.group("", vec![quits, self.login(), awake]))
            .child(self.group(lang.text(words::CEILINGS), ceilings))
    }

    /// Whether the keeper begins with the computer. The system knows it, and nobody else.
    fn login(&self) -> El {
        let (on, told) = (self.on, &self.s.set_up.nav.background.login);
        let lang = on.lang;
        let begins = matches!(told, Some(Ok(true)));
        let name = lang.text(words::BEGIN_WITH_COMPUTER);
        let hint = lang.text(words::BEGIN_WITH_COMPUTER_MEANS);
        let button = preferences::switch(on, name, hint, begins);
        let button = if told.is_some() {
            button.on_press(move |s: &mut Screen| s.asks_login(Some(!begins)))
        } else {
            button.disabled(true).opacity(0.5)
        };
        let why = match told {
            Some(Err(why)) if why == "approval" => Some(lang.text(words::ALLOW_IN_SYSTEM)),
            Some(Err(why)) if why.is_empty() => Some(lang.text(words::LOGIN_NOT_KNOWN)),
            Some(Err(why)) => Some(why.as_str()),
            _ => None,
        };
        col()
            .w_full()
            .child(self.setting(name, hint, button))
            .children(why.map(|why| lines(why, on.bad).font(look::TEXT).pb(16.)))
    }

    fn ceiling(&self, most: Most, name: &'static str, means: &'static str, unit: &'static str) -> El {
        let (s, on) = (self.s, self.on);
        let lang = on.lang;
        let has = most.of(&s.shell.settings().background.keeper).is_some();
        let turns = move |s: &mut Screen, tx: &mut Tx| {
            let next = if has { None } else { most.of(&KeeperSettings::default()) };
            *most.edit_mut(&mut s.set_up.nav.background) = TextEdit::new(next.map(words::whole).unwrap_or_default());
            s.sets_background(|background| most.set(&mut background.keeper, next), tx);
        };
        let button = preferences::switch(on, lang.text(name), lang.text(means), has).on_press(turns);
        let field = has.then(|| {
            let edit = most.edit(&s.set_up.nav.background);
            let wrong = number(&edit.text).is_none();
            let input = TextInput::new(edit)
                .label(lang.text(name))
                .description(lang.text(if wrong { words::WRONG_CEILING } else { unit }))
                .invalid(wrong)
                .width(Some(150.))
                .on_edit(move |s: &mut Screen| most.edit_mut(&mut s.set_up.nav.background))
                .on_change(move |s: &mut Screen, tx: &mut Tx| {
                    let typed = number(&most.edit(&s.set_up.nav.background).text);
                    if typed.is_some() {
                        s.sets_background(|background| most.set(&mut background.keeper, typed), tx);
                    }
                });
            let line = row()
                .gap(8.)
                .items_center()
                .child(parts::field(on, input))
                .child(text(lang.text(unit)).font(look::TEXT).color(on.mute));
            let wrong = wrong.then(|| lines(lang.text(words::WRONG_CEILING), on.bad));
            col().w_full().gap(6.).pb(16.).child(line).children(wrong)
        });
        col()
            .w_full()
            .child(self.setting(lang.text(name), lang.text(means), button))
            .children(field)
    }
}

fn switch(
    d: &Draw,
    name: &'static str,
    means: &'static str,
    enabled: bool,
    change: impl Fn(&mut KeeperSettings) + 'static,
) -> El {
    let (name, means) = (d.on.lang.text(name), d.on.lang.text(means));
    let button = preferences::switch(d.on, name, means, enabled)
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.sets_background(|all| change(&mut all.keeper), tx));
    d.setting(name, means, button)
}
