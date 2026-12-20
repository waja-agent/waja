//! When a press on an answer counts. A question can come up, move or be uncovered under a finger that
//! was on its way to something else, and the second press of a double click goes to whatever lies there
//! then. So this is the one rule for every place where an answer is given:
//!
//! **A press counts only when its button has stood at the same place, drawn and uncovered, for
//! [`FRESH`] seconds, and nothing else was pressed in that window in as long.** A screen reader finds a
//! button without its place, so for its press only the first half holds.

use std::collections::BTreeMap;

use rune::{El, Key, KeyEvent, Live, PointerButton, PointerEvent, Tx};

use crate::island::FRESH;

/// Where something is drawn: left, top, width and height in points of its window.
pub type Place = [f32; 4];

/// How far a button may move and still stand: an animation comes to its rest in steps that nobody sees.
const SAME: f32 = 1.0;
/// How many seconds it takes until nothing is seen any more of what has covered a button. It fades.
const FADES: f64 = 0.25;

/// The buttons of one window that must not be pressed by accident, and what was pressed there.
#[derive(Default)]
pub struct Still {
    buttons: BTreeMap<String, Button>,
    /// When something was last pressed, and when before that. The last one is the press that a button
    /// asks about.
    last: Option<f64>,
    before: Option<f64>,
    /// Until when something else fades that was there before all of them.
    fades: f64,
    /// Nobody presses anything in a picture.
    picture: bool,
}

struct Button {
    /// Rune writes here where each frame draws it.
    drawn: Live<Place>,
    /// What it scrolls in. Only there it is seen.
    within: Option<Live<Place>>,
    stands: Option<Stands>,
    covered: bool,
    /// What was seen of it at the last look, and whether that was another place than before.
    last: Option<Place>,
    moves: bool,
}

#[derive(Clone, Copy)]
struct Stands {
    /// What can be seen of it.
    place: Place,
    since: f64,
}

/// Who knows the buttons of a window.
pub trait Knows: 'static {
    fn still(&mut self) -> &mut Still;

    /// The time in seconds. It only goes forward.
    fn now(&self, tx: &Tx) -> f64 {
        tx.clock()
    }
}

impl Still {
    /// For a picture. It may show the screen of one program in the window of another, where no handler
    /// would find what it knows.
    pub fn of_a_picture() -> Still {
        Still {
            picture: true,
            ..Still::default()
        }
    }

    /// Takes a look at all buttons. The places are those of the frame that was drawn last, at `drawn`;
    /// `covers` tells which ones something lies over at this moment.
    pub fn look(&mut self, drawn: f64, now: f64, covers: impl Fn(&str) -> bool) {
        for (key, button) in &mut self.buttons {
            let place = button.seen();
            let covered = place.is_some() && covers(key);
            button.stands = place.map(|place| match button.stands {
                // also when it has just been uncovered: that is seen in the next frame
                _ if covered || button.covered => Stands {
                    place,
                    since: now + FADES,
                },
                Some(stands) if same(stands.place, place) && stands.since >= self.fades => stands,
                _ => Stands {
                    place,
                    since: drawn.max(self.fades),
                },
            });
            button.covered = covered;
            button.moves = std::mem::replace(&mut button.last, place) != place;
        }
    }

    /// Whether all buttons are at rest and have stood long enough, so that nobody has to look again
    /// before something else happens.
    pub fn rests(&self, now: f64) -> bool {
        let rests = |button: &Button| !button.moves && button.stands.is_none_or(|stands| now >= stands.since + FRESH);
        self.buttons.values().all(rests)
    }

    /// How many buttons there are.
    pub(super) fn count(&self) -> usize {
        self.buttons.len()
    }

    /// Something else is shown from now on, and what was there before may lie over it as it fades.
    pub fn turns(&mut self, now: f64) {
        self.fades = now + FADES;
    }

    /// Something was pressed, anywhere in the window.
    pub fn pressed(&mut self, at: f64) {
        self.before = self.last.replace(at);
    }

    /// Whether the press that was the last one counts for this button.
    pub fn takes_press(&self, key: &str) -> bool {
        let alone = |last: f64| self.before.is_none_or(|before| last >= before + FRESH);
        self.last.is_some_and(|last| self.stood(key, last) && alone(last))
    }

    /// Whether it counts when a screen reader presses the button now.
    pub fn takes_reader(&self, key: &str, now: f64) -> bool {
        self.stood(key, now)
    }

    /// Whether it has stood long enough at `at`, and has not moved since then either.
    fn stood(&self, key: &str, at: f64) -> bool {
        let stands = self.buttons.get(key).and_then(|button| button.stands);
        stands.is_some_and(|stands| at >= stands.since + FRESH)
    }

    /// Whether the press that `tx` tells of is meant for this button.
    pub fn is_meant(&self, key: &str, now: f64, tx: &Tx) -> bool {
        if tx.press_point().is_some() || tx.by_keys() {
            self.takes_press(key)
        } else {
            self.takes_reader(key, now)
        }
    }

    /// A button that is watched from the moment it comes until it goes. `within` is the place of what it
    /// scrolls in.
    pub fn watch<S: Knows>(&self, button: El, key: String, within: Option<&Live<Place>>) -> El {
        if self.picture {
            return button.key(key);
        }
        let known = self.buttons.get(&key);
        let drawn = known.map_or_else(|| Live::new([0.0; 4]), |known| known.drawn.clone());
        let (comes, goes) = (key.clone(), key.clone());
        let within = within.cloned();
        button
            .key(key)
            .drawn_rect_into(&drawn)
            .on_mount(move |s: &mut S, tx: &mut Tx| {
                s.still().comes(comes.clone(), drawn.clone(), within.clone());
                tx.live_only();
            })
            .on_unmount(move |s: &mut S, tx: &mut Tx| {
                let now = s.now(tx);
                s.still().goes(&goes, now);
                tx.live_only();
            })
    }

    /// There is a button now that was not there, or not seen: whatever had its name before is forgotten.
    pub fn comes(&mut self, key: String, drawn: Live<Place>, within: Option<Live<Place>>) {
        let button = Button {
            drawn,
            within,
            stands: None,
            covered: false,
            last: None,
            moves: false,
        };
        self.buttons.insert(key, button);
    }

    /// The others may come to lie where it fades.
    pub fn goes(&mut self, key: &str, now: f64) {
        // A row evicted outside the scroll viewport cannot fade over another answer.
        // Keep the guard if it was visible at either the last look or unmount.
        if let Some(button) = self.buttons.remove(key)
            && (button.last.is_some() || button.seen().is_some())
        {
            self.turns(now);
        }
    }
}

impl Button {
    /// What can be seen of it, if anything.
    fn seen(&self) -> Option<Place> {
        let [x, y, w, h] = self.drawn.get();
        let Some(within) = &self.within else {
            return (w > 0.0 && h > 0.0).then_some([x, y, w, h]);
        };
        let [a, b, c, d] = within.get();
        let (left, top) = (x.max(a), y.max(b));
        let (right, bottom) = ((x + w).min(a + c), (y + h).min(b + d));
        (right > left && bottom > top).then_some([left, top, right - left, bottom - top])
    }
}

fn same(one: Place, other: Place) -> bool {
    one.iter().zip(other).all(|(one, other)| (one - other).abs() <= SAME)
}

/// Hears every press in the window. It has to lie around everything, and inside whatever takes all
/// presses for itself while it is open: nothing outside of that hears them.
pub fn hears<S: Knows>(all: El) -> El {
    all.on_any_press(|s: &mut S, _: PointerButton, _: PointerEvent, tx: &mut Tx| heard(s, tx))
}

/// The same for the keys that press, while something has the keyboard. It lies around everything.
pub fn hears_keys<S: Knows>(all: El) -> El {
    all.on_key_preview(|s: &mut S, event: &KeyEvent, tx: &mut Tx| {
        key(s, event, tx);
        false // it goes on to whom it is for
    })
}

/// And while nothing has the keyboard, for the program of the window to call with the keys that nobody
/// has taken.
pub fn stray_key<S: Knows>(s: &mut S, event: &KeyEvent, tx: &mut Tx) {
    if tx.focused().is_none() {
        key(s, event, tx);
    }
}

fn key<S: Knows>(s: &mut S, event: &KeyEvent, tx: &mut Tx) {
    let presses = event.key == Key::Enter || event.key == Key::Text(" ".into());
    if presses && !tx.key_repeat() {
        heard(s, tx);
    }
}

fn heard<S: Knows>(s: &mut S, tx: &mut Tx) {
    // a press may have waited while the window was drawn
    let waited = tx.input_time().map_or(0.0, |at| at.elapsed().as_secs_f64());
    let now = s.now(tx);
    s.still().pressed(now - waited);
}
