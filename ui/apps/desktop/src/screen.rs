//! Which screen the island is on, how large its notch is, and where the window goes. Rune knows all of
//! it. It is read when the app begins, when the screens change and when the window opens.

use rune::{Display, NativeDisplayId};

/// The left and the upper edge of something on the desk of all screens, its width and its height, in
/// points.
pub type Frame = [f64; 4];

/// The window at first, and the smallest it can be. Above it stands the bar of the system.
pub const WINDOW: (f32, f32) = (1140.0, 780.0);
pub const SMALLEST: (f32, f32) = (720.0, 480.0);
const BAR: f64 = 32.0;
/// How much of its bar has to be on a screen, so that somebody can take hold of it.
const HOLD: f64 = 80.0;

/// A screen of this computer.
#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    /// The number the system knows it by; 0 for one that is only imagined, as in a test.
    pub display: u32,
    /// Its left and upper edge, its width and height, in points on the desk of all screens.
    pub bounds: Frame,
    /// What of it the menu bar and the Dock leave free.
    pub work: Frame,
    pub main: bool,
    /// The width and height of its notch, if it has one.
    pub notch: Option<(f64, f64)>,
}

/// Where the island is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub display: u32,
    /// The middle of the screen, in points on the desk of all screens.
    pub center_x: f64,
    pub notch: Option<(f64, f64)>,
}

/// The screen with a notch, else the main one. `None` when there is no screen at all.
pub fn place(screens: &[Screen]) -> Option<Place> {
    let notch = screens.iter().find(|screen| screen.notch.is_some());
    let main = || screens.iter().find(|screen| screen.main);
    let screen = notch.or_else(main).or_else(|| screens.first())?;
    let [x, _, width, _] = screen.bounds;
    Some(Place {
        display: screen.display,
        center_x: x + width / 2.0,
        notch: screen.notch,
    })
}

/// Where the window opens: where it was, if somebody can take hold of it there. Else it is in the middle
/// of the screen of the island, as large as it was.
pub fn frame(kept: Option<Frame>, screens: &[Screen], at: &Place) -> Frame {
    // A window can straddle two screens. Size it for the one holding more of
    // its title bar, independently of the order in which displays are listed.
    let here = kept.and_then(|[x, y, width, _]| {
        screens
            .iter()
            .filter_map(|screen| {
                let [left, top, wide, high] = screen.work;
                let seen = (x + width).min(left + wide) - x.max(left);
                (seen >= HOLD && (top..=top + high - BAR).contains(&y)).then_some((seen, screen))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, screen)| screen)
    });
    let island = || screens.iter().find(|screen| screen.display == at.display);
    let first = (f64::from(WINDOW.0), f64::from(WINDOW.1));
    let (width, height) = kept.map_or(first, |[.., width, height]| (width, height));
    let Some([left, top, wide, high]) = here.or_else(island).map(|screen| screen.work) else {
        return kept.unwrap_or([0.0, 0.0, width, height]);
    };
    let width = width.min(wide).max(SMALLEST.0.into());
    let height = height.min(high).max(f64::from(SMALLEST.1) + BAR);
    match kept.filter(|_| here.is_some()) {
        Some([x, y, ..]) => [x, y, width, height],
        None => [
            left + ((wide - width) / 2.0).round(),
            top + ((high - height) / 2.0).round(),
            width,
            height,
        ],
    }
}

/// The screens as they are now. Only the thread that draws is told of them, and only once the app
/// runs.
pub fn screens() -> Vec<Screen> {
    let screens = rune::displays().into_iter().map(|display| Screen {
        display: match display.native_id() {
            Some(NativeDisplayId::MacOS(number)) => number,
            _ => 0,
        },
        // only a real screen knows the first in points
        bounds: match display.native_id() {
            Some(_) => display.native_bounds(),
            None => points(&display, (display.position, display.size)),
        },
        work: points(&display, display.work_area()),
        main: display.primary,
        notch: notch(&display),
    });
    screens.collect()
}

/// What Rune counts in the pixels of the screen.
fn points(display: &Display, ((x, y), (width, height)): ((i32, i32), (u32, u32))) -> Frame {
    [x.into(), y.into(), width.into(), height.into()].map(|side: f64| side / display.scale)
}

fn notch(display: &Display) -> Option<(f64, f64)> {
    let [top, ..] = display.safe_area();
    between(
        top,
        display.auxiliary_top_left_area(),
        display.auxiliary_top_right_area(),
    )
}

/// The notch lies between what is free on its left and on its right, each `[x, y, width, height]`,
/// and covers as much of the height as the system keeps clear at the top.
pub fn between(top: f32, left: Option<[f64; 4]>, right: Option<[f64; 4]>) -> Option<(f64, f64)> {
    let ([left, _, free, _], [right, ..]) = (left?, right?);
    let width = right - (left + free);
    (top > 0.0 && width > 0.0).then_some((width, f64::from(top)))
}
