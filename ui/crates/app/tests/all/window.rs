use rune::{Env, Runtime};
use waja_app::views::window;
use waja_app::{Screen, words};

fn runtime() -> Runtime<Screen> {
    let mut rt = Runtime::new(Screen::default(), window::window, window::SIZE, Env::new(false, 1.0));
    rt.frame(0.0);
    rt
}

#[test]
fn the_empty_window_is_drawn() {
    let rt = runtime();
    assert!(rt.find("window").is_some(), "the window has its key");
    assert!(rt.find("empty").is_some(), "the empty note is there");
}

#[test]
fn the_empty_window_says_its_words() {
    let json = runtime().accessibility_json().to_string();
    assert!(json.contains(words::EMPTY), "{json}");
}
