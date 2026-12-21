//! Generate the full-bleed macOS app icon. The system supplies the outer mask.
//! `cargo run -p waja-web --example icon --features tooling -- --snap apps/desktop/icon.png --size 1024x1024 --scale 1`

use rune::{AppSpec, Cx, El, el};
use waja_app::look;
use waja_app::views::parts;

fn view(_: &(), _: &mut Cx<()>) -> El {
    let on = look::theme(false).window;
    el().w_full()
        .h_full()
        .center()
        .fill(on.paper)
        .child(parts::mark(&on, 552.0))
}

fn main() {
    rune::run(AppSpec::new("Waja", (1024.0, 1024.0), || (), view));
}
