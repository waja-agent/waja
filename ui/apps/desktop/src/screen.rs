//! Which screen the island is on, and how large its notch is. Rune knows all of it. It is read when
//! the app begins and when the screens change, and never in between.

use rune::{Display, NativeDisplayId};

/// A screen of this computer.
#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    /// The number the system knows it by; 0 for one that is only imagined, as in a test.
    pub display: u32,
    /// Its left and upper edge, its width and height, in points on the desk of all screens.
    pub bounds: [f64; 4],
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

/// The screens as they are now. Only the thread that draws is told of them, and only once the app
/// runs.
pub fn screens() -> Vec<Screen> {
    let screens = rune::displays().into_iter().map(|display| Screen {
        display: match display.native_id() {
            Some(NativeDisplayId::MacOS(number)) => number,
            _ => 0,
        },
        bounds: display.native_bounds(),
        main: display.primary,
        notch: notch(&display),
    });
    screens.collect()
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
