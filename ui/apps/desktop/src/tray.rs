//! The sign of Waja in the menu bar. It opens the window and ends the app, also when there is no island.

use rune::{AppHandle, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec};
use waja_app::Screen;
use waja_app::words;

use crate::overlay;

pub const OPEN: &str = "open";
pub const PANEL: &str = "panel";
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
        TrayEvent::Menu(id) if id == PANEL => app.update(overlay::panel),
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
        TrayItem::action(PANEL, lang.text(words::QUICK_PANEL)),
        TrayItem::Separator,
        TrayItem::action(QUIT, lang.text(words::QUIT)),
    ]
}

/// A 16-point template at Retina resolution. macOS supplies the menu bar colour.
pub fn sign() -> (usize, Vec<u8>) {
    let (side, _, pixels) = rune::image::svg_rgba(waja_app::views::parts::MARK.body.as_bytes(), 32)
        .expect("the embedded Waja mark must be a valid SVG");
    (side as usize, pixels)
}
