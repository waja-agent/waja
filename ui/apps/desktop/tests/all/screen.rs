//! Which screen the island is on.

use waja_desktop::screen::{Place, Screen, between, place};

const NOTCH: Option<(f64, f64)> = Some((179.0, 32.0));

fn screen(display: u32, main: bool, notch: Option<(f64, f64)>) -> Screen {
    Screen {
        display,
        bounds: [f64::from(display) * 2000.0, 0.0, 1470.0, 956.0],
        work: [f64::from(display) * 2000.0, 33.0, 1470.0, 860.0],
        main,
        notch,
    }
}

#[test]
fn the_notch_wins_over_the_main_screen() {
    let (outer, built_in) = (screen(7, true, None), screen(1, false, NOTCH));
    for screens in [[outer.clone(), built_in.clone()], [built_in, outer]] {
        let place = place(&screens).expect("there are screens");
        assert_eq!((place.display, place.notch), (1, NOTCH));
        assert_eq!(place.center_x, 2735.0);
    }
}

#[test]
fn without_a_notch_the_main_screen_is_used() {
    let screens = [screen(3, false, None), screen(7, true, None)];
    let found = place(&screens).expect("there are screens");
    assert_eq!((found.display, found.notch), (7, None));
    assert_eq!(found.center_x, 14735.0);
    // nobody says which one is the main one
    let found = place(&[screen(3, false, None)]).expect("there is a screen");
    assert_eq!(found.display, 3);
}

#[test]
fn a_lost_screen_moves_the_island() {
    let (outer, built_in) = (screen(7, true, None), screen(1, false, NOTCH));
    assert_eq!(place(&[outer.clone(), built_in.clone()]).map(|p| p.display), Some(1));
    // the lid is closed
    let left = place(&[outer]).expect("the other one is left");
    assert_eq!((left.display, left.notch), (7, None));
    // or the cable is pulled
    let left = place(&[Screen { main: true, ..built_in }]);
    assert_eq!(left.map(|p| (p.display, p.notch)), Some((1, NOTCH)));
    assert_eq!(place(&[]), None::<Place>, "there is none, as while a Mac wakes up");
}

/// The room beside the notch and the height of what it covers say how large it is.
#[test]
fn the_notch_is_what_is_left_between_two_areas() {
    let (left, right) = ([0.0, 0.0, 645.5, 32.0], [824.5, 0.0, 645.5, 32.0]);
    assert_eq!(between(32.0, Some(left), Some(right)), NOTCH);
    // another Mac, left of which stands another screen
    let (left, right) = ([-1728.0, 0.0, 764.0, 38.0], [-764.0, 0.0, 764.0, 38.0]);
    assert_eq!(between(38.0, Some(left), Some(right)), Some((200.0, 38.0)));
    for (top, left, right) in [
        (0.0, Some(left), Some(right)),
        (38.0, None, Some(right)),
        (38.0, Some(left), None),
        (0.0, None, None),
        (38.0, Some(right), Some(left)),
    ] {
        assert_eq!(between(top, left, right), None);
    }
}
