//! The icon of the app: the mark of Waja on a plain ground, as the program draws it.
//! `cargo run -p waja-web --example icon -- --snap icon.png --size 1024x1024 --scale 1`

use rune::{AppSpec, Cx, El, col, el};
use waja_app::look;
use waja_app::views::parts;

/// The plate is this much of the picture, so that the margin around it is as large as the one of the
/// icons the system makes.
const PLATE: f32 = 824.0;

fn view(_: &(), _: &mut Cx<()>) -> El {
    let on = look::theme(false).window;
    let plate = col()
        .size(PLATE, PLATE)
        .center()
        .radius(PLATE * 0.225)
        .fill(on.field)
        .child(parts::mark(&on, 460.0));
    el().w_full().h_full().center().child(plate)
}

fn main() {
    rune::run(AppSpec::new("Waja", (1024.0, 1024.0), || (), view));
}
