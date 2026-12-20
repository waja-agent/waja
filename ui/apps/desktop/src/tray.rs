//! The sign of Waja in the menu bar. It opens the window and ends the app, also when there is no island.

use rune::{AppHandle, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec};
use waja_app::Screen;
use waja_app::words;

use crate::overlay;

pub const OPEN: &str = "open";
pub const QUIT: &str = "quit";

pub fn apply_language(lang: waja_app::language::Language) {
    rune::labels::set_locale(lang.code());
    rune::set_labels(move |label| if lang.english() { None } else { words::of_rune(label) });
}
pub fn show(app: &AppHandle<Screen>, lang: waja_app::language::Language) -> Option<Tray> {
    let (side, pixels) = sign();
    let icon = TrayIcon::rgba(side as u32, side as u32, pixels)
        .point_size(side as f32 / 2.0, side as f32 / 2.0)
        .template(true); // the system gives it the colour of the menu bar
    let spec = TraySpec::new("waja", words::TITLE, icon)
        .tooltip(words::TITLE)
        .menu(local_menu(lang))
        .menu_on_primary_click(true);
    let app = app.clone();
    let does = move |event| match event {
        TrayEvent::Menu(id) if id == OPEN => overlay::window(&app),
        TrayEvent::Menu(id) if id == QUIT => app.request_quit(), // as the menu of the app and the Dock do
        _ => {}
    };
    Tray::new(spec, does).ok()
}

pub fn menu() -> Vec<TrayItem> {
    local_menu(waja_app::language::Language::Thai)
}
pub(crate) fn local_menu(lang: waja_app::language::Language) -> Vec<TrayItem> {
    vec![
        TrayItem::action(OPEN, lang.text(words::OPEN_APP)),
        TrayItem::Separator,
        TrayItem::action(QUIT, lang.text(words::QUIT)),
    ]
}

/// The same sign as `parts::mark` in the window: something said, with the letter cut out of it. How many
/// pixels a side has, two for each point, and their colours.
pub fn sign() -> (usize, Vec<u8>) {
    const SIDE: usize = 36;
    /// How finely an edge is drawn.
    const FINE: usize = 4;
    let letter = letter();
    let mut pixels = Vec::with_capacity(SIDE * SIDE * 4);
    for pixel in 0..SIDE * SIDE {
        let inked = (0..FINE * FINE).filter(|part| {
            let at = |pixel: usize, part: usize| {
                (pixel as f32 + (part as f32 + 0.5) / FINE as f32) * 24.0 / SIDE as f32 // as wide as the drawing
            };
            let (x, y) = (at(pixel % SIDE, part % FINE), at(pixel / SIDE, part / FINE));
            said(x, y) && !letter.iter().any(|(a, b)| (x - a).hypot(y - b) < 1.3)
        });
        pixels.extend([0, 0, 0, (inked.count() * 255 / (FINE * FINE)) as u8]);
    }
    (SIDE, pixels)
}

/// A circle that has a corner at its lower left, with a little room around it.
fn said(x: f32, y: f32) -> bool {
    let (x, y) = (12.0 - x, y - 12.0);
    let corner = (0.0..10.5).contains(&x) && (0.0..10.5).contains(&y);
    x.hypot(y) < 10.5 || (corner && (x < 7.5 || y < 7.5 || (x - 7.5).hypot(y - 7.5) < 3.0))
}

/// Points along the middle of the line of the letter, as `parts::mark` draws it.
fn letter() -> Vec<(f32, f32)> {
    let curves = [
        [(7.4, 9.0), (8.2, 7.1), (9.9, 6.0), (12.0, 6.0)],
        [(12.0, 6.0), (15.1, 6.0), (17.0, 8.4), (17.0, 12.0)],
        [(17.0, 12.0), (17.0, 15.6), (15.1, 18.0), (12.0, 18.0)],
        [(12.0, 18.0), (11.7, 18.0), (11.3, 18.0), (11.0, 18.0)],
    ];
    let points = curves
        .iter()
        .flat_map(|curve| (0..=16).map(move |n| (curve, n as f32 / 16.0)));
    let along = |[a, b, c, d]: [f32; 4], t: f32| {
        let s = 1.0 - t;
        a * s * s * s + 3.0 * b * s * s * t + 3.0 * c * s * t * t + d * t * t * t
    };
    let points = points.map(|(curve, t)| (along(curve.map(|p| p.0), t), along(curve.map(|p| p.1), t)));
    points.collect()
}
