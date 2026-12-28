//! The office of a team: a drawn room, the workers in it, and what one of them can stand behind. The
//! pictures were rendered from models of our own, and [`crate::floor`] knows who stands where.
use std::cell::{Cell, RefCell};

use rune::{Beat, Color, Curve, Easing, El, Image, ImageCache, PixelsWrap, Sequence, Spring, col, el, row, text};

use super::{Crew, Ground, Pick, Screen, Slot, Worker, doing, glyph, says, tr};
use crate::{
    floor::{Area, Floor, Pose, Seen},
    look,
    swarm::{Doing, Run, Status},
    views::{agents, art, dashboard::accent, parts},
};

/// The drawn picture, in its own points. Every place in it is told in these.
const WIDE: f32 = 2000.;
const HIGH: f32 = 1129.;
/// So much lower than its card it begins, for the names above it.
const TOP: f32 = 12.;
/// In a narrower window it is moved sideways.
const LEAST: f32 = 600.;
/// A figure in its sheet, and what of that takes a press. That begins [`HEAD`] lower, and the feet are in
/// its middle, [`FEET`] below its top. Who sits is drawn so much lower.
const CELL: [f32; 2] = [240., 326.];
const BODY: [f32; 2] = [120., 262.];
const HEAD: f32 = 43.;
const FEET: f32 = 245.;
const SEAT: f32 = 15.;
/// The least that takes a press, in points of the window.
const PRESSED: f32 = 20.;
const POSES: f32 = 14.;
/// The models are a little larger than the picture they were made after.
const SCALE: f32 = 0.887;
/// The size of the picture that holds what stands in front.
const SHEET: [f32; 2] = [1200., 769.];

/// What a worker can stand behind: where it is in the room, where in its sheet, and how near.
const FRONT: [([f32; 4], [f32; 2], i16); 36] = [
    ([1009., 533., 20., 455.], [0., 0.], 998),
    ([907., 599., 88., 149.], [22., 0.], 752),
    ([746., 706., 112., 175.], [112., 0.], 878),
    ([788., 668., 51., 44.], [226., 0.], 715),
    ([708., 720., 45., 72.], [279., 0.], 786),
    ([859., 720., 44., 72.], [326., 0.], 786),
    ([704., 766., 46., 73.], [372., 0.], 836),
    ([857., 766., 45., 73.], [420., 0.], 836),
    ([700., 814., 48., 74.], [467., 0.], 890),
    ([856., 814., 45., 74.], [517., 0.], 890),
    ([766., 886., 53., 55.], [564., 0.], 960),
    ([1109., 742., 90., 77.], [619., 0.], 828),
    ([1127., 704., 51., 44.], [711., 0.], 768),
    ([1194., 735., 43., 60.], [764., 0.], 816),
    ([1070., 735., 46., 70.], [809., 0.], 816),
    ([1130., 814., 52., 54.], [857., 0.], 900),
    ([1185., 777., 53., 74.], [911., 0.], 862),
    ([1069., 777., 54., 73.], [966., 0.], 862),
    ([1283., 742., 91., 76.], [1022., 0.], 828),
    ([1299., 704., 52., 45.], [1115., 0.], 768),
    ([1368., 735., 43., 61.], [0., 457.], 816),
    ([1243., 735., 48., 70.], [45., 457.], 816),
    ([1306., 814., 53., 54.], [95., 457.], 900),
    ([1361., 777., 54., 74.], [150., 457.], 862),
    ([1244., 777., 54., 74.], [206., 457.], 862),
    ([1030., 857., 179., 128.], [262., 457.], 998),
    ([464., 598., 86., 112.], [443., 457.], 722),
    ([95., 694., 118., 137.], [531., 457.], 826),
    ([1518., 657., 83., 92.], [651., 457.], 746),
    ([1750., 640., 98., 179.], [736., 457.], 826),
    ([1854., 700., 113., 122.], [836., 457.], 820),
    ([1836., 803., 71., 102.], [951., 457.], 898),
    ([757., 402., 65., 90.], [1024., 457.], 494),
    ([1242., 398., 72., 94.], [1091., 457.], 494),
    ([1182., 441., 52., 41.], [0., 638.], 491),
    ([1411., 879., 119., 131.], [54., 638.], 1005),
];

/// Above the four corners, and below the two rooms.
const SIGNS: [[f32; 2]; 4] = [[520., 28.], [1600., 28.], [238., 474.], [1786., 470.]];
const REVIEW: [f32; 2] = [806., 1002.];
const CAFE: [f32; 2] = [1330., 1002.];

macro_rules! drawn {
    ($name:literal) => {
        include_bytes!(concat!("../../../assets/office/", $name, ".webp")).as_slice()
    };
}

/// The pictures while the office is shown.
#[derive(Clone)]
struct Held {
    dark: bool,
    room: Image,
    front: Image,
    /// Those that the workers have, in the order of [`art::FACES_OF`].
    figures: [Image; 4],
}

impl Held {
    fn all(&self) -> impl Iterator<Item = &Image> {
        [&self.room, &self.front].into_iter().chain(&self.figures)
    }

    fn is_decoded(&self) -> bool {
        self.all().all(Image::is_ready)
    }
}

/// How long decoded pictures may take to get to the graphics card, in seconds. Without a card they never do.
const LATE: f64 = 1.;

#[derive(Default)]
pub(super) struct Pictures {
    cache: RefCell<Option<ImageCache>>,
    held: RefCell<Option<Held>>,
    /// Whether all of them can be drawn since the office was opened.
    drawable: Cell<bool>,
    /// When they are no longer waited for, once they are decoded.
    until: Cell<Option<f64>>,
    small: RefCell<Option<Image>>,
    heads: RefCell<Option<Image>>,
    waits: bool,
}

impl Pictures {
    pub fn wakes(&mut self, waker: rune::Waker) {
        self.cache = RefCell::new(Some(ImageCache::new(waker)));
    }

    fn load(&self, bytes: &'static [u8]) -> Image {
        let mut cache = self.cache.borrow_mut();
        let cache = cache.get_or_insert_with(|| ImageCache::new(std::sync::Arc::new(|| {})));
        let image = cache.load(bytes);
        if self.waits {
            let _ = image.wait();
        }
        image
    }

    fn held(&self, dark: bool) -> Held {
        if let Some(held) = self.held.borrow().as_ref().filter(|held| held.dark == dark) {
            return held.clone();
        }
        let held = Held {
            dark,
            room: self.load(if dark { drawn!("office-night") } else { drawn!("office") }),
            front: self.load(if dark { drawn!("front-night") } else { drawn!("front") }),
            figures: [drawn!("rabbit"), drawn!("cat"), drawn!("bear"), drawn!("fox")].map(|bytes| self.load(bytes)),
        };
        held.all().for_each(Image::warm);
        *self.held.borrow_mut() = Some(held.clone());
        held
    }

    /// Whether the office can be shown. A large picture goes to the graphics card beside the drawing and
    /// is left out until it is there. The room is the largest, and what stands in it is not shown without it.
    fn whole(&self, held: &Held) -> bool {
        held.is_decoded() && (self.waits || self.drawable.get())
    }

    /// Looks whether the office can be shown now. Gives whether that changed, and when to look again.
    pub fn settle(&self, now: f64) -> (bool, Option<f64>) {
        if self.drawable.get() {
            return (false, None);
        }
        let held = self.held.borrow();
        let Some(held) = held.as_ref().filter(|held| held.is_decoded()) else {
            return (false, Some(now + LATE));
        };
        let until = self.until.get().unwrap_or(now + LATE);
        self.until.set(Some(until));
        let there = now >= until || held.all().all(Image::is_resident);
        self.drawable.set(there);
        (there, (!there).then_some(until))
    }

    /// The room in small, for the settings.
    pub fn small(&self) -> Image {
        self.kept(&self.small, drawn!("thumb"))
    }

    /// The heads of the four figures beside each other, in the same order.
    fn heads(&self) -> Image {
        self.kept(&self.heads, drawn!("heads"))
    }

    /// One that takes so little that it stays.
    fn kept(&self, place: &RefCell<Option<Image>>, bytes: &'static [u8]) -> Image {
        let loaded = place.borrow().clone();
        loaded.unwrap_or_else(|| place.borrow_mut().insert(self.load(bytes)).clone())
    }

    /// Nobody looks at the office any more. Decoded, the pictures are large.
    pub fn release(&self) {
        self.held.take();
        self.drawable.set(false);
        self.until.set(None);
    }

    /// Waits for all of them. A picture of the window is drawn only once.
    pub fn ready(&mut self) {
        self.waits = true;
    }
}

/// One picture of a sheet, `wide` points wide. Who looks to the other side is the same one in a mirror.
fn sprite(sheet: &Image, pose: Pose, mirrored: bool, wide: f32) -> El {
    let (nth, all, high) = (f32::from(pose as u8), POSES * wide, wide * CELL[1] / CELL[0]);
    let (left, wrap) = if mirrored {
        ((nth + 1.) * wide - 2. * all, PixelsWrap::Mirror)
    } else {
        (-nth * wide, PixelsWrap::Extend)
    };
    el().absolute(0., 0.)
        .size(wide, high)
        .pixels_wrap(sheet.pixels(), [left, 0., all, high], wrap)
}

const fn blink(at: f64, seen: f32) -> Beat {
    Beat::new(at).opacity(seen).easing(Easing::LINEAR)
}
/// The two pictures of a walk, one after the other.
static ONE: [Beat; 5] = [
    blink(0., 1.),
    blink(0.19, 1.),
    blink(0.2, 0.),
    blink(0.39, 0.),
    blink(0.4, 1.),
];
static OTHER: [Beat; 5] = [
    blink(0., 0.),
    blink(0.19, 0.),
    blink(0.2, 1.),
    blink(0.39, 1.),
    blink(0.4, 0.),
];
static WAVES: [Beat; 3] = [
    Beat::new(0.).rotate(-0.028),
    Beat::new(0.5).rotate(0.028),
    Beat::new(1.).rotate(-0.028),
];
/// A breath lifts the figure. One that made it larger would have Rune draw every frame.
static BREATH: [Beat; 3] = [Beat::new(0.), Beat::new(1.6).translate(0., -1.2), Beat::new(3.2)];
/// So often in a second what moves by itself is drawn anew.
const CALM: f32 = 15.;

/// How a figure looks, without its place.
fn body(on: &Ground, sheet: &Image, w: &Worker, seen: &Seen, wide: f32) -> El {
    let high = wide * CELL[1] / CELL[0];
    let one = |pose| {
        let picture = sprite(sheet, pose, seen.mirrored, wide);
        // the light of the room, and the paleness of who gave up
        let light = match w.doing {
            Doing::Failed | Doing::Stopped => Some(on.paper.alpha(0.5)),
            _ if on.kit.dark => Some(Color::BLACK.alpha(0.26)),
            _ => None,
        };
        el().absolute(0., 0.)
            .size(wide, high)
            .child(picture)
            .children(light.map(|light| sprite(sheet, pose, seen.mirrored, wide).pixels_tint(light)))
    };
    let body = el().size(wide, high).a11y_hidden();
    if seen.walks {
        let next = if seen.pose == Pose::Away {
            Pose::AwayOn
        } else {
            Pose::WalkOn
        };
        let steps = |beats: &'static [Beat]| Sequence::new(beats).repeating().fps(2. * CALM);
        return body
            .child(one(seen.pose).key("step").sequence(steps(&ONE)))
            .child(one(next).key("next").sequence(steps(&OTHER)));
    }
    let still = one(seen.pose).key("stands").origin(0.5, 0.88);
    body.child(match w.doing {
        Doing::Ask => still.sequence(Sequence::new(&WAVES).repeating().fps(2. * CALM)),
        _ if w.status.running() => {
            // not all of them in one breath
            let breath = Sequence::new(&BREATH).delay((w.id % 8) as f64 * 0.4);
            still.sequence(breath.repeating().fps(CALM))
        }
        _ => still,
    })
}

/// The head of one of the four figures.
pub(in crate::views) fn head(crew: &Crew, figure: usize, size: f32) -> El {
    let left = -(figure as f32) * size;
    el().size(size, size)
        .clip_rounded(size / 2.)
        .a11y_hidden()
        .child(el().size(size, size).pixels_wrap(
            crew.pictures.heads().pixels(),
            [left, 0., 4. * size, size],
            PixelsWrap::Extend,
        ))
}

/// Words on a plate with their middle at `x`, but never cut by the edge of the room.
fn plate(on: &Ground, words: &[(String, Color)], [x, y]: [f32; 2], room: f32, line: Color) -> El {
    let font = look::medium(look::META);
    let wide = 18.
        + 5. * (words.len() - 1) as f32
        + words
            .iter()
            .map(|(word, _)| rune::text::measure(word, &[], font, None).0)
            .sum::<f32>();
    let left = (x - wide / 2.).clamp(4., (room - wide - 4.).max(4.));
    row()
        .absolute(0., 0.)
        .offset(left, y)
        .h(20.)
        .px(8.)
        .gap(5.)
        .items_center()
        .radius(10.)
        .fill(on.sheet())
        .border(1., line)
        .inert()
        .children(
            words
                .iter()
                .map(|(word, ink)| text(word.clone()).font(font).color(*ink)),
        )
}

/// How wide the room is at this height, but never narrower than it can be.
pub(in crate::views) fn wide(high: f32) -> f32 {
    (high * WIDE / HIGH).max(LEAST)
}

/// How high the room is at this width.
pub(in crate::views) fn high(wide: f32) -> f32 {
    (HIGH * wide.max(LEAST) / WIDE).round()
}

/// The room with everyone in it, as wide as its card. The team is `of` a chat, or an example. Those that are not `meant` are pale.
pub(in crate::views) fn office(
    s: &Screen,
    on: &Ground,
    (of, run): (Option<Slot>, &Run),
    picked: Option<u64>,
    meant: impl Fn(&Worker) -> bool,
    pick: Pick,
    wide: f32,
) -> El {
    let (crew, team) = (&s.crew, run.key());
    let nobody = Floor::default();
    let floor = crew.floors.get(&(of, team)).unwrap_or(&nobody);
    let held = crew.pictures.held(on.kit.dark);
    let drawn = crew.pictures.whole(&held);
    let room = wide.max(LEAST);
    let k = room / WIDE;
    let mut inside = vec![
        el().key("room")
            .absolute(0., TOP)
            .size(room, HIGH * k)
            .pixels(held.room.pixels())
            .opacity(if drawn { 1. } else { 0. })
            .a11y_hidden(),
    ];
    inside.extend(
        FRONT
            .iter()
            .filter(|_| drawn)
            .enumerate()
            .map(|(nth, ([x, y, w, h], [left, top], near))| {
                el().key(format!("front-{nth}"))
                    .absolute(x * k, y * k + TOP)
                    .size(w * k, h * k)
                    .pixels_wrap(
                        held.front.pixels(),
                        [-left * k, -top * k, SHEET[0] * k, SHEET[1] * k],
                        PixelsWrap::Extend,
                    )
                    .paint_order(*near)
                    .inert()
                    .a11y_hidden()
            }),
    );
    let mut names = vec![];
    // where those stand that need the user
    let mut asks: Vec<[f32; 2]> = vec![];
    let many = run.workers.iter().filter(|w| w.doing == Doing::Ask).count();
    for w in &run.workers {
        let Some(seen) = floor.seen(w.id) else { continue };
        let (id, one) = (w.id, seen.size * SCALE * k);
        let [x, y] = seen.at.map(|at| at * k);
        // one of many is small, but not too small to be pressed
        let across = (BODY[0] * one).max(PRESSED);
        let chosen = picked == Some(id);
        let goes = Curve::linear(seen.secs);
        let (name, look) = agents::who(s, w.agent.as_deref(), &w.role);
        let sheet = &held.figures[art::face(w.agent.as_deref().unwrap_or(&w.role), &look)];
        let shown = if meant(w) { 1. } else { 0.25 };
        let sits = matches!(seen.pose, Pose::Sit | Pose::SitSide | Pose::SitAway);
        let body = body(on, sheet, w, seen, CELL[0] * one).absolute(0., if sits { SEAT * one } else { 0. });
        let ring = (chosen && drawn).then(|| {
            el().absolute(62. * one, (HEAD + 222.) * one)
                .size(116. * one, 44. * one)
                .radius(22. * one)
                .border(1.5, on.selection())
        });
        // the place tells it already in the meeting room, in the café and with the others
        let tells =
            drawn && !seen.walks && !matches!(w.doing, Doing::Check | Doing::Done | Doing::Partial | Doing::Team);
        let badge = tells.then(|| {
            el().absolute((157. * one).min(CELL[0] * one - 16.), (HEAD + 4.) * one)
                .size(16., 16.)
                .radius(8.)
                .fill(accent(on, w.status))
                .border(1.5, on.paper)
                .center()
                .child(rune::icon(glyph(w.doing), 10.).color(on.paper))
                .a11y_hidden()
        });
        let button = el()
            .absolute((CELL[0] * one - across) / 2., HEAD * one)
            .size(across, BODY[1] * one)
            .role("button")
            .label(says(s, on, w))
            .description(parts::honest(w.duty()))
            .focusable(true)
            .on_press(move |s: &mut Screen| pick.choose(s, team, id));
        inside.push(
            el().key(format!("figure-{id}"))
                .absolute(0., 0.)
                .size(CELL[0] * one, (CELL[1] + SEAT) * one)
                .motion(Spring::NONE)
                .offset(x - CELL[0] / 2. * one, y + TOP - (HEAD + FEET) * one)
                .offset_motion(goes)
                .paint_order(seen.near)
                .child(button.key("press"))
                .children(ring.map(|ring| ring.key("ring").inert()))
                .children(drawn.then(|| body.key("body").opacity(shown).inert()))
                .children(badge.map(|badge| badge.key("badge").opacity(shown).inert())),
        );
        let above = [x, y + TOP - (FEET * one).max(30.) - 18.];
        if w.doing == Doing::Ask && many > 1 {
            asks.push(above);
        } else if chosen || w.doing == Doing::Ask {
            let ink = accent(on, w.status);
            let words = [(name.to_owned(), on.ink), (doing(on, w.doing).to_owned(), ink)];
            names.push(
                plate(on, &words, above, room, ink)
                    .key(format!("name-{id}"))
                    .motion(Spring::NONE)
                    .offset_motion(goes)
                    .paint_order(2100),
            );
        }
    }
    if !asks.is_empty() {
        let middle = asks.iter().map(|at| at[0]).sum::<f32>() / asks.len() as f32;
        let top = asks.iter().map(|at| at[1]).fold(f32::MAX, f32::min);
        let says = if on.lang.english() {
            format!("{many} need your approval")
        } else {
            format!("ให้คุณอนุมัติ {many} ตัว")
        };
        let ink = accent(on, Status::Approval);
        names.push(
            plate(on, &[(says, ink)], [middle, top], room, ink)
                .key("asks")
                .paint_order(2100),
        );
    }
    let inner = el()
        .size(room, high(wide))
        .clip_rounded(0.)
        .role("group")
        .label(tr(on, "The office of the team", "สำนักงานของทีม"))
        .children(inside)
        .children(signs(s, on, floor, run, k))
        .children(names);
    if wide >= LEAST {
        inner
    } else {
        row().w_full().scroll_x().child(inner)
    }
}

/// What a corner is for and how many are done there, and how many are in the two rooms.
fn signs(s: &Screen, on: &Ground, floor: &Floor, run: &Run, k: f32) -> Vec<El> {
    let room = WIDE * k;
    let place = |[x, y]: [f32; 2]| [x * k, y * k + 2.];
    let mut signs = vec![];
    for (corner, at) in SIGNS.into_iter().enumerate() {
        let mine: Vec<&Worker> = run
            .workers
            .iter()
            .filter(|w| floor.corner(&w.role) == Some(corner))
            .collect();
        let mut roles: Vec<&str> = vec![];
        for w in &mine {
            let role = agents::name(s, w);
            if !roles.contains(&role) {
                roles.push(role);
            }
        }
        if roles.is_empty() {
            continue;
        }
        let done = |w: &&&Worker| matches!(w.status, Status::Done | Status::Partial);
        let over = mine.iter().filter(done).count();
        let words = [(roles.join(", "), on.ink), (format!("{over}/{}", mine.len()), on.mute)];
        signs.push(plate(on, &words, place(at), room, on.line).key(format!("corner-{corner}")));
    }
    let checks = if on.kit.dark { 0xc6a6ff } else { 0x6931ab };
    for (area, says, at, ink) in [
        (
            Area::Review,
            tr(on, "Review room", "ห้องตรวจ"),
            REVIEW,
            Color::srgb(checks),
        ),
        (Area::Cafe, tr(on, "Done, on a break", "พักแล้ว งานเสร็จ"), CAFE, on.good),
    ] {
        let many = run.workers.iter().filter(|w| floor.area(w.id) == Some(area)).count();
        let words = [(says.to_owned(), ink), (many.to_string(), on.mute)];
        let key = if area == Area::Review { "review" } else { "café" };
        signs.push(plate(on, &words, place(at), room, on.line).key(key));
    }
    signs.into_iter().map(|sign| sign.paint_order(2000)).collect()
}

/// The room in small, for the choice in the settings.
pub(super) fn small(crew: &Crew, wide: f32, high: f32) -> El {
    col()
        .size(wide, high)
        .pixels_fit(crew.pictures.small().pixels(), rune::SurfaceFit::Fill)
        .a11y_hidden()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_stands_in_the_room_waits_until_the_room_can_be_drawn() {
        let pictures = Pictures::default();
        assert_eq!(pictures.settle(4.), (false, Some(4. + LATE)), "nothing is decoded yet");
        let held = pictures.held(false);
        held.all().for_each(|image| assert!(image.wait().is_ok()));
        // nothing draws in a test, so no picture ever gets to a graphics card
        assert_eq!(pictures.settle(5.), (false, Some(5. + LATE)));
        assert_eq!(pictures.settle(5.5), (false, Some(5. + LATE)));
        assert!(!pictures.whole(&held));
        assert_eq!(pictures.settle(5. + LATE), (true, None));
        assert!(pictures.whole(&held));
        pictures.release();
        assert!(
            !pictures.whole(&held),
            "it is uploaded again when the office is opened again"
        );
    }

    #[test]
    fn a_picture_of_the_window_has_the_room_at_once() {
        let mut pictures = Pictures::default();
        pictures.ready();
        let held = pictures.held(true);
        assert!(pictures.whole(&held));
    }
}
