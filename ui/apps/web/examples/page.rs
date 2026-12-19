//! The page as a program, for pictures: `cargo run -p waja-web --example page -- --snap out.png`.

fn main() {
    rune::run(waja_web::spec());
}
