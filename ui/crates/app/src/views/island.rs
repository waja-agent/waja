//! The island over the notch: how each of its states looks, and what it sends when it is touched.
//! It decides nothing. What it shows comes as a [`Shown`], and each touch goes back with the state
//! that was on the screen then.

use std::cell::Cell;
use std::rc::Rc;

use rune::{
    Color, Cx, El, IntoTextStr, Key, KeyEvent, Live, LiveRegion, Mods, PresentedOutcome, ScrollSpec, Spring, TextEdit,
    Transition, Tx, col, el, row, text,
};
use rune_kit::{ScrollBar, TextInput};
use waja_protocol::Allow;

use super::parts::{self, Kind, icons};
use super::question;
use super::still::{self, Knows, Still};
use crate::card::{Act, Again, Card, Mark, Panel, Question, Said, Waits, Working};
use crate::chat::{From, Slot};
use crate::island::{Island, Touch};
use crate::look::{self, Ground};
use crate::shell::{Action, Page};
use crate::words;

/// The room around the island for its shadow.
const SHADOW: f32 = 80.0;
/// The highest the island gets. What lists things scrolls before that.
const HIGHEST: f32 = 640.0;
/// The room left beside it on a narrow screen, on both sides together.
const BESIDE: f32 = 16.0;
/// The highest a list in it gets.
const LIST: f32 = 200.0;

/// How it goes from one size to another. It is over within [`FOLD`] seconds.
const MOTION: Spring = Spring::new(0.4, 0.15);
/// How long the host leaves the room around an island that folds.
pub const FOLD: f64 = 0.7;

/// How many seconds it takes to become the window, and to come back from it.
pub const OPENS: f64 = 0.46;
pub const FOLDS: f64 = 0.3;
/// How many seconds it fades instead under Reduce Motion.
pub const FADES: f64 = 0.15;
/// Crossfade into the first presented frame of the real window.
const CLEARS: f64 = 0.16;
/// How many seconds it waits for that window, and for itself to be seen over one that closes. Neither
/// may come, as while the display sleeps.
const COMES: f64 = 1.0;
const COVERS: f64 = 0.3;

/// How round the corners of a window of the system are, or nearly.
const WINDOW_ROUND: f32 = 12.0;

const ISLAND: &str = "island";
const FIELD: &str = "field";

/// What is on the screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub now: Island,
    pub card: Card,
    /// Whether the buttons of the question take a press.
    pub ready: bool,
    /// Whether the user has called the keyboard to the question.
    pub called: bool,
    /// Whether the question covers the panel. What is typed goes into its field then.
    pub covers: bool,
}

/// The left and the upper edge of something, its width and its height, in points.
pub type Rect = [f32; 4];

/// Start at rest and decelerate into the final frame without overshooting. The same
/// curve drives all four edges and the corner radii.
pub fn grow(from: Rect, to: Rect, t: f32) -> Rect {
    let t = f64::from(t.clamp(0.0, 1.0));
    let left = (1.0 - t).powi(3) * (1.0 + 3.0 * t);
    std::array::from_fn(|n| (f64::from(from[n]) * left + f64::from(to[n]) * (1.0 - left)) as f32)
}

/// The transition surface while the island becomes the window or the window the island.
struct Growth {
    stage: Stage,
    /// When the stage began: at the first frame that shows it.
    since: Option<f64>,
    /// How much of its time is over.
    over: f32,
    island: Rect,
    window: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    /// The island becomes the window.
    Opens,
    /// The shape stands where the window is about to come.
    Waits,
    /// It goes from the window.
    Clears,
    /// It lies over the window, which is to close once that is seen.
    Covers,
    /// The window becomes the island.
    Folds,
}

/// What it sends.
#[derive(Debug)]
pub enum Told {
    /// With what was on the screen.
    Touch(Touch, Island),
    Action(Action),
    /// Whether it has the keyboard now.
    Keys(bool),
    /// The question with this [`Ask::id`](crate::chat::Ask::id) is on the screen.
    Drawn(u64),
    /// The shape is as large as the window, which can come below it now.
    Grown,
    /// The shape lies over the window, which can close now.
    Covered,
    /// The shape is gone.
    Settled,
}

pub type Tell = Box<dyn Fn(Told)>;

/// What the island knows.
pub struct IslandScreen {
    pub now: Island,
    pub card: Card,
    pub ready: bool,
    pub called: bool,
    pub covers: bool,
    pub unavailable: bool,
    /// Follow the main window override, falling back to the system theme.
    pub window_dark: Option<bool>,
    pub steer: Option<Box<dyn Fn(String)>>,
    pub microphone: Option<Box<dyn Fn()>>,
    pub meter: Option<super::voice::Meter>,
    /// What is typed in the panel. Nothing that arrives changes it, but for [`took`](Self::took).
    pub draft: TextEdit,
    /// The width and height of the notch, or of what stands for it.
    pub notch: (f32, f32),
    /// Whether the screen has one. Without it the launcher floats below the menus.
    pub real_notch: bool,
    /// Whether it was told that they type.
    typing: bool,
    /// The buttons that answer, and whether somebody looks where they are drawn.
    still: Still,
    watches: bool,
    /// The clock of the host, if it has one of its own.
    clock: Option<Rc<dyn Fn() -> f64>>,
    /// Whether there is no room yet for what is to be shown, and what that is.
    holds: bool,
    next: Option<Shown>,
    growth: Option<Growth>,
    /// Rune writes here where each frame draws the island.
    drawn: Live<Rect>,
    /// Whether the user wants nothing to move. Only who draws is told.
    reduced: Cell<bool>,
    look: Ground,
    tell: Tell,
}

impl IslandScreen {
    pub fn set_language(&mut self, lang: crate::language::Language) {
        self.look.lang = lang;
    }
    pub fn new(notch: (f32, f32), real_notch: bool, tell: Tell) -> IslandScreen {
        IslandScreen {
            now: Island::Rest,
            card: Card::Rest,
            ready: false,
            called: false,
            covers: false,
            unavailable: false,
            window_dark: None,
            steer: None,
            microphone: None,
            meter: None,
            draft: TextEdit::new(""),
            notch,
            real_notch,
            typing: false,
            still: Still::default(),
            watches: false,
            clock: None,
            holds: false,
            next: None,
            growth: None,
            drawn: Live::new([0.0, 0.0, notch.0, notch.1]),
            reduced: Cell::new(false),
            look: look::theme(true).island, // it is the same in both
            tell,
        }
    }

    /// With the clock of the host, so that both count the same seconds.
    pub fn clock(mut self, clock: Rc<dyn Fn() -> f64>) -> IslandScreen {
        self.clock = Some(clock);
        self
    }

    /// The same for a picture.
    pub fn of_a_picture(mut self) -> IslandScreen {
        self.still = Still::of_a_picture();
        self
    }

    // ---- what the host does with it ----

    /// Keeps what is to be shown until [`release`](Self::release): the window becomes larger first.
    pub fn hold(&mut self) {
        self.holds = true;
    }

    /// There is room now.
    pub fn release(&mut self, tx: &mut Tx) {
        self.holds = false;
        if let Some(next) = self.next.take() {
            self.show(next, tx);
        }
    }

    /// Shows this from now on.
    pub fn show(&mut self, shown: Shown, tx: &mut Tx) {
        let lang = self.look.lang;
        if self.holds {
            self.next = Some(shown);
            return;
        }
        let before = std::mem::replace(&mut self.now, shown.now);
        if shown.called && !self.called {
            tx.announce(lang.text(words::TAB_CHOOSES), LiveRegion::Polite);
        }
        (self.card, self.ready) = (shown.card, shown.ready);
        (self.called, self.covers) = (shown.called, shown.covers);
        tx.animated(); // also when it was not the user who brought it about
        self.watch(tx);
        if before == self.now {
            return;
        }
        if matches!(self.now, Island::Ask { .. } | Island::Say { .. }) {
            tx.announce(name(self.look.lang, &self.card), LiveRegion::Polite);
        }
        self.typing = false;
        match self.now {
            Island::Panel => {
                tx.focus_when_shown(FIELD, false);
                self.tell_typing();
            }
            Island::Ask { ask, .. } => Self::tell_drawn(ask, tx),
            _ => {}
        }
    }

    /// Tells when the question is on the screen. While the display sleeps nothing comes there.
    fn tell_drawn(ask: u64, tx: &mut Tx) {
        tx.after_presented(move |s: &mut IslandScreen, outcome, tx| match outcome {
            PresentedOutcome::Presented(_) => (s.tell)(Told::Drawn(ask)),
            PresentedOutcome::Discarded => Self::tell_drawn(ask, tx),
        });
    }

    /// Looks after each frame where the buttons of the question are drawn, until they stand. Nothing
    /// moves them then before something else is shown.
    fn watch(&mut self, tx: &mut Tx) {
        if self.watches || !matches!(self.now, Island::Ask { .. }) {
            return;
        }
        self.watches = true;
        tx.after_presented(|s: &mut IslandScreen, outcome, tx| {
            s.watches = false;
            if outcome == PresentedOutcome::Discarded || !s.stands(tx) {
                s.watch(tx);
            }
            tx.live_only();
        });
    }

    /// Whether the buttons have stood long enough where they are drawn now.
    fn stands(&mut self, tx: &Tx) -> bool {
        let now = self.now(tx);
        self.still.look(now, now, |_| false); // nothing ever lies over the island
        self.still.rests(now)
    }

    /// The app has taken this text out of the field. What was typed behind it meanwhile stays.
    pub fn took(&mut self, text: &str) {
        if let Some(rest) = self.draft.text.strip_prefix(text).map(str::to_string) {
            self.draft.replace_text(rest.clone());
            if !rest.is_empty() {
                self.act(Action::TypeIsland { text: rest });
            }
            self.tell_typing();
        }
    }

    /// Tells whether the pointer is on it now.
    pub fn look(&mut self, tx: &mut Tx) {
        self.touch(if tx.is_hovered(ISLAND) {
            Touch::Enter
        } else {
            Touch::Leave { really: true }
        });
    }

    /// A button of the mouse went down somewhere on the screen.
    pub fn pressed_somewhere(&mut self, tx: &mut Tx) {
        if !tx.is_hovered(ISLAND) {
            self.touch(Touch::PressOutside);
        }
    }

    /// A button of the mouse was let go somewhere on the screen. The press that this may be can come
    /// later than it is told here.
    pub fn let_go(&mut self, tx: &mut Tx) {
        let buttons: &[&str] = match self.now {
            Island::Ask { .. } if self.ready => &[ONCE, WHOLE_TURN, REFUSE],
            Island::Ask { .. } => &[],
            _ => &[ISLAND], // all of it can be pressed
        };
        let on_button = buttons.iter().any(|key| tx.is_hovered(key));
        self.touch(Touch::LetGo { on_button });
    }

    // ---- growing into the window and back ----

    /// Becomes a window that stands there in this one, which is as large as the screen by now: so
    /// wide.
    pub fn opens(&mut self, window: Rect, screen: f32, tx: &mut Tx) {
        let [.., wide, high] = self.drawn.get();
        let island = size(&self.now, self.notch).unwrap_or((wide, high));
        self.grows(Stage::Opens, island, window, screen, tx);
    }

    /// Comes back from the window that stands there.
    pub fn folds(&mut self, window: Rect, screen: f32, tx: &mut Tx) {
        let island = size(&self.now, self.notch).unwrap_or(self.notch);
        self.grows(Stage::Covers, island, window, screen, tx);
        tx.after_presented(|s: &mut IslandScreen, _, _| s.stage_is_over(Stage::Covers));
    }

    /// The window is on the screen.
    pub fn uncover(&mut self) {
        self.stage_is_over(Stage::Waits);
    }

    /// Where the shape is, and how much of it is seen.
    pub fn grown(&self) -> Option<(Rect, f32)> {
        Some(self.growth.as_ref()?.at(self.reduced.get()))
    }

    fn grows(&mut self, stage: Stage, (wide, high): (f32, f32), window: Rect, screen: f32, tx: &mut Tx) {
        self.growth = Some(Growth {
            stage,
            since: None,
            over: 0.0,
            island: [(screen - wide) / 2.0, 0.0, wide, high], // it hangs in the middle of the upper edge
            window,
        });
        tx.request_poll();
    }

    /// Goes on from this stage, if it is still the one there is.
    fn stage_is_over(&mut self, stage: Stage) {
        let Some(growth) = self.growth.as_mut().filter(|growth| growth.stage == stage) else {
            return;
        };
        (growth.since, growth.over) = (None, 0.0);
        let (next, told) = match stage {
            Stage::Opens => (Some(Stage::Waits), Some(Told::Grown)),
            Stage::Waits => (Some(Stage::Clears), None),
            Stage::Covers => (Some(Stage::Folds), Some(Told::Covered)),
            Stage::Clears | Stage::Folds => (None, Some(Told::Settled)),
        };
        match next {
            Some(next) => growth.stage = next,
            None => self.growth = None,
        }
        if let Some(told) = told {
            (self.tell)(told);
        }
    }

    // ---- what it sends ----

    /// The window of the island has got the keyboard, or lost it.
    pub fn keys(&self, has: bool, tx: &mut Tx) {
        if !has {
            tx.blur(); // no button waits for a key until it comes again
        }
        (self.tell)(Told::Keys(has));
    }

    pub fn touch(&self, touch: Touch) {
        (self.tell)(Told::Touch(touch, self.now));
    }

    fn act(&self, action: Action) {
        (self.tell)(Told::Action(action));
    }

    fn tell_typing(&mut self) {
        let typing = !self.draft.text.trim().is_empty();
        if typing != self.typing {
            self.typing = typing;
            self.touch(Touch::Typing(typing));
        }
    }

    fn typed(&mut self) {
        self.act(Action::TypeIsland {
            text: self.draft.text.clone(),
        });
        self.tell_typing();
    }

    /// They type, and nothing has the keyboard that takes it: it goes into the field, also into the one
    /// that a question has covered.
    fn types(&mut self, what: &str, tx: &mut Tx) {
        if self.draft.text.trim().is_empty() && what.trim().is_empty() {
            return; // no text begins so, but a press on a button does
        }
        self.draft.insert(what);
        self.typed();
        tx.focus_when_shown(FIELD, false);
    }

    fn send(&mut self) {
        if !self.draft.text.trim().is_empty() {
            self.act(Action::Send { from: From::Island });
            self.touch(Touch::Sent);
        }
    }

    /// Whether keys are meant for the question: the user has called the keyboard to it, or had it in the
    /// panel that the question covers. A key that comes otherwise was on its way to something else.
    fn takes_keys(&self) -> bool {
        self.ready && (self.called || self.covers)
    }

    /// The user presses a button of the question: with the pointer, with a screen reader, or with a key
    /// when Tab has brought the ring to that button. Nothing else brings it there.
    fn answer(&mut self, allow: Allow, tx: &mut Tx) {
        let key = match allow {
            Allow::Once => ONCE,
            Allow::Turn => WHOLE_TURN,
            Allow::No => REFUSE,
        };
        if !self.stands(tx) {
            self.watch(tx);
        }
        let meant = self.still.is_meant(key, self.now(tx), tx) && (self.takes_keys() || !tx.by_keys());
        if let (Card::Ask(question), true) = (&self.card, self.ready && meant)
            && question.open
        {
            let (slot, ask) = (question.slot, question.ask);
            self.act(Action::Answer { slot, ask, allow });
        }
    }

    fn open_chat(&mut self, slot: Slot) {
        self.touch(Touch::Escape); // they have seen it
        self.act(Action::Show { slot });
    }
}

impl Growth {
    fn view(&self, on: &Ground, dark: bool, reduced: bool, notch: bool) -> El {
        let ([x, y, w, h], seen) = self.at(reduced);
        let start = if notch { [0., 0., 14., 14.] } else { [14.; 4] };
        let round = if reduced {
            [WINDOW_ROUND; 4]
        } else {
            self.way(start, [WINDOW_ROUND; 4])
        };
        let shape = el()
            .key("grows")
            .absolute(x, y)
            .size(w, h)
            .corners(round)
            .opacity(seen)
            .a11y_hidden()
            .transition(Transition::none());
        if matches!(self.stage, Stage::Covers | Stage::Folds) {
            return shape.fill(on.paper);
        }

        let (paper, ink, light) = look::entrance(dark);
        if reduced {
            return shape.fill(paper);
        }

        // A single wave expands from the mark. Freeze it while the native window
        // draws, then fade the whole surface out together, including the rim.
        let t = if self.stage == Stage::Opens { self.over } else { 1. };
        let reveal = ((t - 0.06) / 0.48).clamp(0., 1.);
        let reveal = reveal * reveal * (3. - 2. * reveal);
        let base = look::toward(on.paper, paper, reveal);
        let size = (30. + 44. * reveal).min(h * 0.52);
        let glow = (size * (1.4 + 2.4 * t)).min(h * 0.65);
        let rim = light.alpha(0.38 * reveal);
        let mut shape = shape
            .radial_gradient(
                [0.5, 0.5],
                glow,
                [
                    (0., look::toward(base, light, 0.36 * reveal)),
                    (0.45, look::toward(base, light, 0.14 * reveal)),
                    (1., base),
                ],
            )
            .border_gradient(1., rim, light.alpha(0.08 * reveal))
            .shadow(10., 32., Color::BLACK.alpha(0.18 * reveal));
        for delay in [0., 0.22] {
            let wave = (t - delay).max(0.);
            let diameter = (size * (1.25 + 3. * wave)).min(h * 0.92);
            shape = shape.child(
                el().absolute((w - diameter) / 2., (h - diameter) / 2.)
                    .size(diameter, diameter)
                    .radius(diameter / 2.)
                    .border(1., light.alpha(0.42 * reveal * (1. - wave)))
                    .transition(Transition::none()),
            );
        }
        shape.child(
            rune::icon(&parts::MARK, size)
                .key("launch-mark")
                .absolute((w - size) / 2., (h - size) / 2.)
                .color(ink)
                .opacity(reveal)
                .transition(Transition::none()),
        )
    }

    fn lasts(&self, reduced: bool) -> f64 {
        match self.stage {
            Stage::Opens | Stage::Folds if reduced => FADES,
            Stage::Opens => OPENS,
            Stage::Waits => COMES,
            Stage::Clears => CLEARS,
            Stage::Covers => COVERS,
            Stage::Folds => FOLDS,
        }
    }

    /// Where it is, and how much of it is seen.
    fn at(&self, reduced: bool) -> (Rect, f32) {
        match self.stage {
            Stage::Opens if reduced => (self.window, self.over),
            Stage::Opens | Stage::Folds if !reduced => (self.way(self.island, self.window), 1.0),
            Stage::Clears | Stage::Folds => (self.window, 1.0 - self.over),
            Stage::Opens | Stage::Waits | Stage::Covers => (self.window, 1.0),
        }
    }

    /// What is like this for the island and like that for the window.
    fn way(&self, island: Rect, window: Rect) -> Rect {
        match self.stage {
            Stage::Opens => grow(island, window, self.over),
            Stage::Folds => grow(window, island, self.over),
            Stage::Waits | Stage::Clears | Stage::Covers => window,
        }
    }
}

/// Rune calls it at the beginning of each frame that the shape asks for. Nothing else needs it.
pub fn poll(s: &mut IslandScreen, _: f64, tx: &mut Tx) -> bool {
    let (reduced, clock) = (s.reduced.get(), s.now(tx));
    let Some(growth) = &mut s.growth else { return false };
    let lasts = growth.lasts(reduced);
    let left = lasts - (clock - *growth.since.get_or_insert(clock));
    growth.over = (1.0 - left / lasts).clamp(0.0, 1.0) as f32;
    let stage = growth.stage;
    if left <= 0.0 {
        s.stage_is_over(stage);
        s.watch(tx); // a question that came meanwhile has its buttons now
    }
    let waits = matches!(stage, Stage::Waits | Stage::Covers) && left > 0.0;
    if s.growth.is_some() {
        tx.wake_at(tx.clock() + if waits { left } else { 0.0 }); // or with the next frame
    }
    !waits
}

/// The keys that nothing in the island has taken. Rune presses a button with the space bar, not with
/// Enter: an Enter that was on its way to the field must not press what comes up there. So Enter
/// answers a question here, and only with the button that has the keyboard.
pub fn on_key(s: &mut IslandScreen, event: &KeyEvent, tx: &mut Tx) -> bool {
    still::stray_key(s, event, tx);
    let asks = matches!(s.now, Island::Ask { .. });
    let panel = s.now == Island::Panel;
    if panel && s.meter.is_some() && matches!(event.key, Key::Text(_)) {
        return true;
    }
    match &event.key {
        Key::Escape => s.touch(Touch::Escape),
        Key::Tab if asks && !s.takes_keys() => s.touch(Touch::Stray), // no button gets the ring by accident
        Key::Text(_) if (panel || s.covers) && event.mods.ctrl => return false, // it is an order, and no text
        Key::Text(what) if panel || s.covers => s.types(what, tx),
        Key::Enter if panel || event.mods != Mods::default() => return false,
        Key::Enter if asks && tx.focused() == Some(ONCE) => s.answer(Allow::Once, tx),
        Key::Enter if asks && tx.focused() == Some(WHOLE_TURN) => s.answer(Allow::Turn, tx),
        Key::Enter if asks && tx.focused() == Some(REFUSE) => s.answer(Allow::No, tx),
        Key::Enter | Key::Text(_) => {
            tx.blur(); // who types does not press
            s.touch(Touch::Stray);
        }
        _ => return false,
    }
    true
}

// ---- its size ----

/// How much wider than the notch a state is.
fn wider(now: &Island) -> f32 {
    match now {
        Island::Rest => 80.0,
        Island::Compact => 104.0,
        Island::Peek => 230.0,
        Island::Act { .. } => 310.0,
        Island::Ask { .. } | Island::Say { .. } => 330.0,
        Island::Panel => 370.0,
    }
}

/// The size of a state that is folded. The others are as high as what they say.
pub fn size(now: &Island, notch: (f32, f32)) -> Option<(f32, f32)> {
    matches!(now, Island::Rest | Island::Compact).then(|| (notch.0 + wider(now), notch.1))
}

/// The room in which every state can be drawn.
pub fn canvas(notch: (f32, f32)) -> (f32, f32) {
    (notch.0 + wider(&Island::Panel) + 2.0 * SHADOW, HIGHEST + SHADOW)
}

// ---- the island ----

/// It hangs in the middle of the upper edge of the window.
pub fn view(s: &IslandScreen, cx: &mut Cx<IslandScreen>) -> El {
    let window = el().w_full().h_full();
    if s.unavailable {
        return window;
    }
    s.reduced.set(cx.is_reduced_motion());
    if let Some(growth) = &s.growth {
        return window.child(growth.view(
            &s.look,
            s.window_dark.unwrap_or(cx.system_dark()),
            s.reduced.get(),
            s.real_notch,
        ));
    }
    let on = &s.look;
    on.begin(cx);
    cx.keyboard_focus_only(); // a click leaves no button behind that a key would press
    cx.no_focus_rescue(); // nor does one that goes away hand it to its neighbour
    let room = cx.window_size().0;
    let folded = size(&s.now, s.notch).is_some();
    let beside = if folded { 0.0 } else { BESIDE };
    let wide = (s.notch.0 + wider(&s.now)).min(room - beside);
    let (round, shadow) = match s.now {
        Island::Rest => (10.0, 0.0),
        Island::Compact => (14.0, 0.0),
        _ => (30.0, 0.35),
    };
    let corners = if s.real_notch {
        [0.0, 0.0, round, round]
    } else {
        [round; 4]
    };
    let high = HIGHEST.min(cx.window_size().1); // a screen may be lower
    let body = Body { s, on, wide, high };
    let mut island = col()
        .key(ISLAND)
        .label(name(s.look.lang, &s.card))
        .absolute((room - wide) / 2.0, 0.0)
        .w(wide)
        .max_h(high)
        .corners(corners)
        .fill(on.paper)
        .shadow(20.0, 60.0, Color::BLACK.alpha(shadow))
        .motion(MOTION)
        .hit()
        .on_hover_change(|s: &mut IslandScreen, over: bool, _: &mut Tx| {
            s.touch(if over {
                Touch::Enter
            } else {
                Touch::Leave { really: false }
            });
        })
        .drawn_rect_into(&s.drawn)
        // the shadow lies outside of what is cut
        .child(col().w_full().max_h(high).clip_corners(corners).child(body.build()));
    island = still::hears::<IslandScreen>(island);
    if !matches!(s.now, Island::Ask { .. }) {
        island = island.on_press(|s: &mut IslandScreen| s.touch(Touch::Press));
    }
    // folded it is one button; else it holds some, and they are found only in a group
    let island = island.role(if folded { "button" } else { "group" });
    still::hears_keys::<IslandScreen>(window.child(island))
}

impl Knows for IslandScreen {
    fn still(&mut self) -> &mut Still {
        &mut self.still
    }

    fn now(&self, tx: &Tx) -> f64 {
        self.clock.as_ref().map_or_else(|| tx.clock(), |clock| clock())
    }
}

/// The state, in the words of a screen reader.
fn name(lang: crate::language::Language, card: &Card) -> String {
    let says = match card {
        Card::Rest => lang.text(words::NOTHING_WORKS).to_string(),
        // a button is called what stands on it
        Card::Compact { says, waits: true } => {
            return format!("{says} {}: {}", words::TITLE, lang.text(words::NEEDS_YOU));
        }
        Card::Compact { says, .. } => return format!("{says} {}: {}", words::TITLE, lang.text(words::WORKS)),
        Card::Peek { works } if works.is_empty() => format!(
            "{} {}",
            lang.text(words::NOTHING_WORKS),
            lang.text(words::CLICK_TO_TYPE)
        ),
        Card::Peek { works } => format!("{} {}", lang.text(words::WORKS), lang.works(works.len())),
        Card::Act(act) => format!(
            "{} {}",
            lang.text(words::WORKS),
            act.lines.last().map_or("", |line| &line.0)
        ),
        // the command and the folder are read where they stand, with what they hide
        Card::Ask(question) => {
            let title = question.title.as_deref().unwrap_or_default();
            format!("{} {} {title}", lang.text(words::NEEDS_YOU), lang.text(question.reason))
        }
        Card::Say(said) => format!("{} {}", said.head, said.text),
        Card::Panel(panel) => {
            let works = lang.works(panel.works.len());
            let says = panel.missing.as_deref().unwrap_or(&works); // what is in the way matters more
            format!("{} {} {says}", lang.text(words::TELL), panel.title)
        }
    };
    format!("{}: {says}", words::TITLE)
}

// ---- what it says ----

fn small(words: impl IntoTextStr, colour: Color) -> El {
    text(words).font(look::SMALL).color(colour)
}

fn strong(words: impl IntoTextStr, colour: Color) -> El {
    text(words).font(look::strong(look::SMALL)).color(colour)
}

struct Body<'a> {
    s: &'a IslandScreen,
    on: &'a Ground,
    wide: f32,
    /// The highest it can be.
    high: f32,
}

/// The room between its edge and what it says.
const SIDE: f32 = 20.0;
const ABOVE: f32 = 10.0;
const BELOW: f32 = 18.0;
/// The room between its edge and a scroll bar.
const BAR: f32 = 4.0;
/// How far a ring goes beyond what has the keyboard.
const RING: f32 = 4.0;

impl Body<'_> {
    /// It is as wide as the island will be, so that nothing in it moves while the island grows.
    fn build(&self) -> El {
        let lang = self.on.lang;
        let on = self.on;
        // each state has a name of its own, so that it fades in over the one before
        let (key, ears, body) = match &self.s.card {
            Card::Rest => {
                let blue = Color::srgb(0x568fff);
                let wave = row()
                    .items_center()
                    .gap(2.)
                    .children([6., 12., 17., 10., 6.].map(|h| el().size(2., h).radius(1.).fill(blue)));
                let logo = rune::icon(&icons::GOAL, 18.).color(blue);
                let row = if self.s.real_notch {
                    self.ears(vec![logo], vec![wave])
                } else {
                    row()
                        .w_full()
                        .h(self.s.notch.1)
                        .px(14.)
                        .gap(8.)
                        .items_center()
                        .child(logo)
                        .child(strong("Waja", on.ink))
                        .child(el().grow(1.))
                        .child(wave)
                };
                ("rest", row, None)
            }
            Card::Compact { says, waits } => {
                let says = if *waits {
                    strong(says, on.wait)
                } else {
                    small(says, on.mute)
                };
                (
                    "compact",
                    self.ears(vec![parts::mark(on, 20.0)], vec![says.truncate()]),
                    None,
                )
            }
            Card::Peek { works } => {
                let says = if works.is_empty() {
                    lang.text(words::NOTHING_WORKS).into()
                } else {
                    lang.works(works.len())
                };
                ("peek", self.named(says), Some(self.peek(works)))
            }
            Card::Act(act) => {
                let says = if act.steps == 0 {
                    act.work.time.clone()
                } else {
                    format!("{} {} · {}", lang.text(words::STEP), act.steps, act.work.time)
                };
                ("act", self.named(says), Some(self.act(act)))
            }
            Card::Ask(question) => {
                // up here nothing moves by it, least of all a button
                let says =
                    (self.s.called && question.open).then(|| small(lang.text(words::TAB_CHOOSES), on.mute).truncate());
                let ears = self.ears(
                    vec![strong(lang.text(words::NEEDS_YOU), on.wait)],
                    says.into_iter().collect(),
                );
                ("ask", ears, Some(self.ask(question)))
            }
            Card::Say(said) => {
                let colour = if said.good {
                    on.good
                } else if said.stopped {
                    on.mute
                } else {
                    on.bad
                };
                let ears = self.ears(vec![strong(said.head, colour)], vec![]);
                ("say", ears, Some(self.say(said)))
            }
            Card::Panel(panel) => {
                let waits = panel.waits.len() + panel.more;
                let says = match (&panel.missing, panel.works.len()) {
                    (_, 0) if waits > 0 => lang.waits(waits),
                    (None, 0) => lang.text(words::READY).into(),
                    (Some(_), 0) => String::new(),
                    (_, works) => lang.works(works),
                };
                ("panel", self.named(says), Some(self.panel(panel)))
            }
        };
        let body = body.map(|body| body.w_full().px(SIDE).pt(ABOVE).pb(BELOW));
        col().key(key).w(self.wide).child(ears).children(body)
    }

    /// The uppermost row: what stands left and right of the notch, and nothing behind it.
    fn ears(&self, left: Vec<El>, right: Vec<El>) -> El {
        let side = ((self.wide - self.s.notch.0) / 2.0).max(0.0);
        let ear = || row().w(side).h_full().gap(6.0).items_center();
        row()
            .w_full()
            .h(self.s.notch.1)
            .child(ear().pl(12.0).pr(4.0).children(left))
            .child(el().w(self.s.notch.0))
            .child(ear().pl(4.0).pr(12.0).justify_end().children(right))
    }

    fn named(&self, says: String) -> El {
        let name = text(words::TITLE).font(look::strong(look::SMALL)).color(self.on.ink);
        self.ears(
            vec![parts::mark(self.on, 20.0), name],
            vec![small(says, self.on.mute).truncate()],
        )
    }

    /// Two buttons that share the width.
    fn pair(&self, buttons: Vec<El>) -> El {
        let buttons = buttons.into_iter().map(|button| button.grow(1.0));
        row().w_full().gap(10.0).children(buttons)
    }

    fn list(&self, key: &str, rows: Vec<El>) -> El {
        col()
            .key(key)
            .w_full()
            .max_h(LIST)
            .gap(10.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .children(rows)
    }

    /// A chat that works, with what it does now. The words give way to `end`.
    fn working(&self, work: &Working, end: Vec<El>) -> El {
        let on = self.on;
        let doing = small(&work.doing, if work.waits { on.wait } else { on.mute });
        let says = col()
            .grow(1.0)
            .w(0.0)
            .child(strong(&work.title, on.ink).truncate())
            .child(if work.stuck {
                doing.max_lines(2)
            } else {
                doing.truncate()
            });
        row()
            .w_full()
            .gap(10.0)
            .items_center()
            .child(parts::mark(on, 32.0))
            .child(says)
            .child(small(&work.time, on.mute))
            .children(end)
    }

    // ---- what there is ----

    fn peek(&self, works: &[Working]) -> El {
        let lang = self.on.lang;
        let rows = works.iter().map(|work| self.working(work, vec![]));
        col()
            .gap(12.0)
            .children((!works.is_empty()).then(|| self.list("works", rows.collect())))
            .child(
                row()
                    .w_full()
                    .items_center()
                    .child(small(lang.text(words::CLICK_TO_TYPE), self.on.mute).truncate())
                    .child(el().grow(1.))
                    .children(self.control()),
            )
    }

    // ---- work ----

    fn act(&self, act: &Act) -> El {
        let lang = self.on.lang;
        let on = self.on;
        let mut lines = col().w_full().gap(8.0);
        for (says, mark) in &act.lines {
            lines = lines.child(self.line(says, *mark));
        }
        let slot = act.work.slot;
        let stop = self.stop(&act.work).icon(&icons::STOP).build();
        // the panel would send it to another chat
        let more = (!act.named).then(|| {
            parts::button(on, Kind::Plain, lang.text(words::TELL_MORE))
                .on_press(|s: &mut IslandScreen| s.touch(Touch::Press))
                .build()
        });
        col()
            .gap(12.0)
            .children(act.named.then(|| small(&act.work.title, on.mute).truncate()))
            .child(lines)
            .child(self.pair([Some(stop), more].into_iter().flatten().collect()))
            .key(format!("act-{slot}"))
    }

    fn line(&self, says: &str, mark: Mark) -> El {
        let lang = self.on.lang;
        let on = self.on;
        let dot = |colour| el().size(8.0, 8.0).radius(4.0).fill(colour);
        let (sign, name, colour) = match mark {
            Mark::Runs => (dot(on.ink), lang.text(words::STEP_RUNS), on.ink),
            Mark::Done => (parts::icon(&icons::DONE, on.good), lang.text(words::STEP_DONE), on.mute),
            Mark::Partial => (
                parts::icon(&icons::PARTIAL, on.partial()),
                lang.text(words::STEP_PARTIAL),
                on.mute,
            ),
            Mark::Skipped => (
                parts::icon(&icons::SKIPPED, on.mute),
                lang.text(words::STEP_SKIPPED),
                on.mute,
            ),
            Mark::Blocked => (
                parts::icon(&icons::BLOCKED, on.blocked()),
                lang.text(words::STEP_BLOCKED),
                on.mute,
            ),
            Mark::Stopped => (
                parts::icon(&icons::STOP, on.mute),
                lang.text(words::STEP_STOPPED),
                on.mute,
            ),
            Mark::Failed => (
                parts::icon(&icons::CLOSE, on.bad),
                lang.text(words::STEP_FAILED),
                on.mute,
            ),
            Mark::Open => (dot(on.mute), lang.text(words::STEP_OPEN), on.mute),
            Mark::Waits => (parts::icon(&icons::AGAIN, on.ink), lang.text(words::STEP_RUNS), on.ink),
        };
        let font = if mark == Mark::Runs {
            look::strong(look::TEXT)
        } else {
            look::TEXT
        };
        let says_it = text(says).font(font).color(colour).grow(1.0).w(0.0);
        row()
            .w_full()
            .gap(10.0)
            .role("listitem")
            .label(format!("{name}: {says}"))
            .child(el().size(look::ICON, look::ICON).mt(2.0).center().child(sign))
            .child(if mark == Mark::Waits {
                says_it.max_lines(3) // the reason matters more than the steps
            } else {
                says_it.truncate()
            })
            .children(match mark {
                Mark::Partial => Some(small(name, on.partial()).a11y_hidden()),
                Mark::Stopped => Some(small(name, on.mute).a11y_hidden()),
                _ => None,
            })
    }

    fn stop(&self, work: &Working) -> parts::Button<'_> {
        let lang = self.on.lang;
        let slot = work.slot;
        parts::button(self.on, Kind::Plain, lang.text(words::STOP))
            .off(!work.stops)
            .on_press(move |s: &mut IslandScreen| s.act(Action::Stop { slot }))
    }

    // ---- a question ----

    fn ask(&self, question: &Question) -> El {
        let on = self.on;
        let ask = question.ask;
        // What there is to read gives way and scrolls, and the answers are always there whole. It is cut
        // a little outside, where the ring of a command ends, and its bar stands beside those of the
        // commands.
        let read = col()
            .key(format!("read-{ask}"))
            .w(self.wide - 2.0 * BAR)
            .mx(BAR - SIDE)
            .px(SIDE - BAR)
            .mt(-RING)
            .pt(RING)
            .min_h(0.0)
            .shrink()
            .scroll(ScrollSpec { stick_bottom: false })
            .scroll_edge_fade(12.0)
            .child(question::says(on, question));
        let bar = on.bar().thumb(on.mute).thumb_hover(on.ink);
        col()
            .max_h(self.high - self.s.notch.1)
            .gap(12.0)
            .child(
                text(on.lang.text(question::head(question)))
                    .font(look::HEAD)
                    .color(on.ink),
            )
            .child(read.scroll_bar_styled(bar.always_visible()))
            .child(self.answers(question))
    }

    fn answers(&self, question: &Question) -> El {
        let lang = self.on.lang;
        let button = |key: &str, kind: Kind, name: &str, allow: Allow| {
            let button = parts::button(self.on, kind, name)
                .off(!question.open)
                .on_press(move |s: &mut IslandScreen, tx: &mut Tx| s.answer(allow, tx))
                .build();
            self.s.still.watch::<IslandScreen>(button, key.into(), None)
        };
        let once = button(ONCE, Kind::Answer, lang.text(words::ALLOW_ONCE), Allow::Once).grow(1.0);
        let refuse = button(REFUSE, Kind::Plain, lang.text(words::REFUSE), Allow::No);
        let answers = row().key(format!("answers-{}", question.ask)).w_full().gap(10.0);
        if question.whole_turn {
            let turn = button(WHOLE_TURN, Kind::Plain, lang.text(words::ALLOW_TURN), Allow::Turn);
            answers.flex_wrap().child(once).child(turn).child(refuse)
        } else {
            answers.child(once.w(0.0)).child(refuse.grow(1.0).w(0.0))
        }
    }

    // ---- an end ----

    fn say(&self, said: &Said) -> El {
        let lang = self.on.lang;
        let on = self.on;
        let slot = said.slot;
        let says = if said.good {
            text(&said.text).font(look::HEAD).max_lines(3)
        } else {
            text(&said.text).font(look::TEXT).max_lines(5)
        };
        let see = |kind| {
            parts::button(on, kind, lang.text(words::SEE_CHAT))
                .on_press(move |s: &mut IslandScreen| s.open_chat(slot))
                .build()
        };
        let buttons = match said.again {
            Some((name, again)) => {
                let on_press = move |s: &mut IslandScreen| {
                    s.act(match again {
                        Again::GoOn => Action::GoOn { slot },
                        Again::Message(id) => Action::SendAgain { slot, id },
                    });
                };
                let again = parts::button(on, Kind::First, name).on_press(on_press).build();
                vec![again, see(Kind::Plain)]
            }
            None if said.good && !said.named => {
                let more = parts::button(on, Kind::Plain, lang.text(words::TYPE_MORE))
                    .on_press(|s: &mut IslandScreen| s.touch(Touch::Press));
                vec![more.build(), see(Kind::First)]
            }
            None => vec![see(Kind::First)],
        };
        col()
            .key(format!("say-{slot}"))
            .gap(12.0)
            .children(said.named.then(|| small(&said.title, on.mute).truncate()))
            .child(says.color(on.ink).w_full())
            .child(self.pair(buttons))
    }

    // ---- the panel ----

    fn control(&self) -> Option<El> {
        let lang = self.on.lang;
        self.s.steer.as_ref()?;
        Some(
            parts::button(self.on, Kind::First, lang.text("ควบคุมหน้าจอ"))
                .small()
                .icon(&icons::GOAL)
                .on_press(|s: &mut IslandScreen| {
                    if let Some(open) = &s.steer {
                        open(s.draft.text.clone());
                        s.touch(Touch::Sent);
                    }
                })
                .build()
                .key("desktop-control"),
        )
    }

    fn panel(&self, panel: &Panel) -> El {
        let lang = self.on.lang;
        let on = self.on;
        if let Some(meter) = &self.s.meter {
            let cancel = parts::button(on, Kind::Plain, lang.text("ยกเลิก"))
                .on_press(|s: &mut IslandScreen| s.touch(Touch::Escape));
            let stop = parts::button(on, Kind::First, lang.text("หยุดและส่ง"))
                .off(meter.finishing)
                .on_press(|s: &mut IslandScreen| {
                    if let Some(f) = &s.microphone {
                        f();
                    }
                });
            return col().w_full().gap(12.0).child(meter.view(on)).child(
                row()
                    .w_full()
                    .justify_end()
                    .gap(8.0)
                    .child(cancel.build())
                    .child(stop.build()),
            );
        }
        let to = col()
            .grow(1.0)
            .w(0.0)
            .child(strong(&panel.title, on.ink).truncate())
            .child(
                row()
                    .w_full()
                    .gap(4.0)
                    .child(small(lang.text(words::IN), on.mute))
                    .child(small(&panel.folder, on.mute).truncate_head().grow(1.0).w(0.0)),
            );
        let new = (!panel.new).then(|| {
            parts::button(on, Kind::Plain, lang.text(words::NEW_CHAT))
                .small()
                .icon(&icons::NEW)
                .on_press(|s: &mut IslandScreen| {
                    s.act(Action::NewChat {
                        from: From::Island,
                        cwd: None,
                    });
                })
                .build()
        });
        let target = row().w_full().gap(10.0).items_center().child(to).children(new);
        let mut body = col().gap(12.0).child(target).child(self.field());
        if panel.queues {
            body = body.child(small(lang.text(words::QUEUES), on.mute));
        }
        if let Some(missing) = &panel.missing {
            let open = parts::button(on, Kind::First, lang.text(words::SET_UP))
                .small()
                .on_press(|s: &mut IslandScreen| s.act(Action::Page(Page::Setup)));
            let says = text(missing)
                .font(look::TEXT)
                .color(on.ink)
                .grow(1.0)
                .w(0.0)
                .max_lines(3);
            body = body.child(row().w_full().gap(10.0).items_center().child(says).child(open.build()));
        }
        let works = panel.works.iter().map(|work| {
            let stop = self.stop(work).round(&icons::STOP).small().build();
            self.working(work, vec![stop]).key(format!("work-{}", work.slot))
        });
        let waits = panel.waits.iter().enumerate().map(|(n, waits)| self.waits(n, waits));
        let more = (panel.more > 0).then(|| small(lang.more(panel.more), on.mute));
        let rows: Vec<El> = works.chain(waits).chain(more).collect();
        if !rows.is_empty() {
            body = body.child(self.list("goes-on", rows));
        }
        let open = parts::button(on, Kind::Plain, lang.text(words::OPEN_APP))
            .icon(&icons::GROW)
            .on_press(|s: &mut IslandScreen| s.act(Action::Page(Page::Chat)));
        let mic = self.s.microphone.as_ref().map(|_| {
            parts::button(on, Kind::Plain, lang.text("พูด"))
                .on_press(|s: &mut IslandScreen| {
                    if let Some(f) = &s.microphone {
                        f();
                    }
                })
                .build()
        });
        body.child(
            row()
                .w_full()
                .justify_end()
                .children(self.control())
                .child(el().grow(1.))
                .children(mic)
                .child(open.build().key("open-app")),
        )
    }

    fn field(&self) -> El {
        let lang = self.on.lang;
        let send = parts::button(self.on, Kind::First, lang.text(words::SEND))
            .round(&icons::SEND)
            .off(self.s.draft.text.trim().is_empty())
            .on_press(IslandScreen::send);
        let input = TextInput::new(&self.s.draft)
            .label(lang.text(words::TELL))
            .placeholder(lang.text(words::TELL_HINT))
            .width(None)
            .trailing(send.build())
            .on_edit(|s: &mut IslandScreen| &mut s.draft)
            .on_change(|s: &mut IslandScreen, _: &mut Tx| s.typed())
            .on_submit(|s: &mut IslandScreen, _: &mut Tx| s.send())
            // the field would take it for itself
            .on_key_preview(|s: &mut IslandScreen, event: &KeyEvent, _: &mut Tx| {
                let folds = event.key == Key::Escape && !s.draft.is_composing();
                if folds {
                    s.touch(Touch::Escape);
                }
                folds
            });
        parts::field(self.on, input).pr(4.0).key(FIELD)
    }

    /// A question that waits. It is answered in the window.
    fn waits(&self, n: usize, waits: &Waits) -> El {
        let lang = self.on.lang;
        let on = self.on;
        let says = col()
            .grow(1.0)
            .w(0.0)
            .child(strong(format!("{} · {}", lang.text(words::NEEDS_YOU), waits.title), on.wait).truncate())
            .child(small(&waits.text, on.mute).truncate());
        row()
            .key(format!("waits-{n}"))
            .role("button")
            .w_full()
            .min_h(44.0)
            .gap(10.0)
            .items_center()
            .radius(look::radius::ROW)
            .focusable(true)
            .tab_always(true)
            .child(
                el().size(32.0, 32.0)
                    .center()
                    .child(parts::icon(&icons::NEEDS, on.wait)),
            )
            .child(says)
            .on_press(|s: &mut IslandScreen| s.act(Action::Page(Page::Needs)))
    }
}

/// The buttons of a question, by which a key finds the one that has the keyboard.
const ONCE: &str = "once";
const WHOLE_TURN: &str = "whole-turn";
const REFUSE: &str = "refuse";
