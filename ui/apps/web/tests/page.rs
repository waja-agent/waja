//! The page, run by Rune without a browser: what it shows, and that every chat gets an end.

use rune::{Env, Runtime};
use waja_app::chat::From;
use waja_app::shell::{Action, Event};
use waja_app::{Screen, words};
use waja_web::{BAR, screen, spec};

fn page() -> Runtime<Screen> {
    let mut rt = spec()
        .with_state(screen())
        .headless_runtime((900.0, 700.0), Env::new(false, 1.0));
    wait(&mut rt, 1.5);
    rt
}

fn wait(rt: &mut Runtime<Screen>, seconds: f64) {
    for _ in 0..(seconds * 60.0) as usize {
        rt.frame(1.0 / 60.0);
    }
}

fn texts(rt: &Runtime<Screen>) -> Vec<String> {
    rt.elements().into_iter().filter_map(|e| e.text).collect()
}

fn says(rt: &Runtime<Screen>, text: &str) -> bool {
    texts(rt).iter().any(|all| all.contains(text))
}

fn on(rt: &mut Runtime<Screen>, action: Action) {
    rt.update(|s, tx| s.on(Event::User(action), tx));
    wait(rt, 0.5);
}

#[test]
fn the_bar_says_it_is_a_sample_and_the_window_is_under_it() {
    let rt = page();
    let all = rt.elements();
    let bar = all
        .iter()
        .find(|e| e.text.as_deref() == Some(BAR))
        .expect("the bar is there");
    let title = all.iter().find(|e| e.text.as_deref() == Some(words::TITLE));
    assert!(bar.rect[1] < 40.0, "the bar is at the top: {:?}", bar.rect);
    assert!(title.is_none_or(|title| title.rect[1] >= bar.rect[1]));
    assert!(rt.state.shell.settings().made, "no folder is asked for");
}

#[test]
fn a_chat_plays_the_sample_and_nothing_waits_for_ever() {
    let mut rt = page();
    on(
        &mut rt,
        Action::NewChat {
            from: From::Window,
            cwd: None,
        },
    );
    let text = "ลบโฟลเดอร์ build ให้หน่อย".to_string();
    let slot = rt.state.shell.shown();
    on(&mut rt, Action::Type { slot, text });
    on(&mut rt, Action::Send { from: From::Window });
    wait(&mut rt, 2.0);
    assert!(says(&rt, "ขอดูก่อนนะครับ"), "the answer is played: {:?}", texts(&rt));
    assert!(says(&rt, "rm -rf build"), "the question is shown: {:?}", texts(&rt));
    // the guard of the answers has seen the button stand
    let once = rt.find_by_role("button", words::ALLOW_ONCE).expect("it can be allowed");
    let [x, y, w, h] = once.rect;
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    rt.pointer_up(x + w / 2.0, y + h / 2.0);
    wait(&mut rt, 2.0);
    assert!(says(&rt, "ลบโฟลเดอร์ build แล้วครับ"), "{:?}", texts(&rt));
}

/// Thai looks the same as in the desktop app, whatever the browser has.
#[test]
fn the_page_brings_its_letters_along() {
    assert_eq!(spec().fonts.len(), waja_app::look::FONTS.len());
    assert_eq!(spec().families, waja_app::look::FAMILIES);
}
