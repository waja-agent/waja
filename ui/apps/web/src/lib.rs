//! The page: the same window as the desktop app, run by Rune in a browser.

#[cfg_attr(target_arch = "wasm32", wasm_bindgen::prelude::wasm_bindgen(start))]
pub fn start() {
    rune::run(waja_app::views::window::spec());
}
