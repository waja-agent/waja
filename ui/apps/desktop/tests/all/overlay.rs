//! The app as `main` puts it together, with its overlay, its shortcut and its one timer, on a screen
//! that Rune only imagines. Nothing opens. What the real one does with the overlay is not seen here.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde_json::{Value, json};
use waja_app::demo::Demo;
use waja_app::port::{Call, Done, Link, Open, Port, Sink};
use waja_app::shell::Settings;
use waja_desktop::overlay;
use waja_protocol::{Allow, ToWaja};

use crate::Folder;

/// The demo, and what it was sent.
struct Heard(Arc<Mutex<Vec<ToWaja>>>);

struct HeardLink(Box<dyn Link>, Arc<Mutex<Vec<ToWaja>>>);

impl Port for Heard {
    fn open(&self, open: Open, sink: Sink) -> Result<Box<dyn Link>, String> {
        Ok(Box::new(HeardLink(Demo.open(open, sink)?, self.0.clone())))
    }

    fn call(&self, call: Call, cwd: &str, done: Done) {
        Demo.call(call, cwd, done);
    }
}

impl Link for HeardLink {
    fn send(&self, message: &ToWaja) {
        self.1.lock().unwrap().push(message.clone());
        self.0.send(message);
    }

    fn close(&self) {
        self.0.close();
    }
}

/// Lets the app run through a script, and gives the words on its island at the end and what `waja`
/// was told.
fn run(script: &Value, seconds: f64) -> (Vec<String>, Vec<ToWaja>) {
    let folder = Folder::new();
    let file = |name: &str| folder.file(name).display().to_string();
    std::fs::write(folder.file("script.json"), script.to_string()).unwrap();
    let settings = Settings {
        folder: "/home/me/Waja".into(),
        every: false,
    };
    // The script takes less time than it says. So the clock runs ahead: what the app waits for has
    // come by the time Rune wakes it up.
    let began = Instant::now();
    let clock = Box::new(move || began.elapsed().as_secs_f64() * 100.0);
    let app = overlay::app(settings, "/waja".into(), "/home/me".into(), clock);
    let sent = Arc::new(Mutex::new(Vec::new()));
    overlay::begin(&app.handle(), Arc::new(Heard(sent.clone())));
    let backdrop = format!("{}/../../shots/empty-light.png", env!("CARGO_MANIFEST_DIR"));
    let args = [
        ["--desktop", &backdrop],
        ["--window", "waja-island"],
        ["--script", &file("script.json")],
        ["--tree", &file("tree.json")],
        ["--at", &seconds.to_string()],
    ];
    let args = args.into_iter().flatten().map(str::to_string);
    app.args(args).try_run().expect("the script runs to its end");
    let tree: Value = serde_json::from_str(&folder.read("tree.json")).unwrap();
    let elements = tree["elements"].as_array().expect("elements").iter();
    let words = elements.filter_map(|e| Some(e["text"].as_str()?.to_string())).collect();
    let sent = sent.lock().unwrap().clone();
    (words, sent)
}

fn key(t: f64, name: &str) -> Value {
    json!({ "t": t, "window": "waja-island", "type": "key", "name": name })
}

#[test]
fn the_shortcut_a_text_and_a_click_go_the_whole_way() {
    let mut script = vec![
        json!({ "t": 0.5, "shortcut": "alt+space" }),
        json!({ "t": 1.0, "window": "waja-island", "type": "type", "text": "ลบ build" }),
    ];
    let (words, sent) = run(&json!(script), 2.5);
    assert!(
        words.contains(&"ลบ build".to_string()),
        "the field has the keyboard: {words:?}"
    );
    assert!(sent.is_empty());

    // a second and a third Enter, when the question is there
    script.extend([key(2.0, "Enter"), key(2.1, "Enter"), key(4.0, "Enter")]);
    let (words, sent) = run(&json!(script), 5.0);
    assert!(words.contains(&"rm -rf build".to_string()), "{words:?}");
    let [ToWaja::Message { text, .. }] = &sent[..] else {
        panic!("only the message: {sent:?}")
    };
    assert_eq!(text, "ลบ build");

    // with the mouse, or with the shortcut and Tab: to the command, to the first button and to the second
    let tap = vec![json!({ "t": 5.0, "window": "waja-island", "type": "tap", "key": "once" })];
    let mut keys = vec![json!({ "t": 5.0, "shortcut": "alt+space" })];
    keys.extend([key(5.1, "Tab"), key(5.2, "Tab"), key(5.3, "Tab"), key(5.4, "Enter")]);
    for (way, wanted) in [(tap, Allow::Once), (keys, Allow::Turn)] {
        let (words, sent) = run(&json!([script.clone(), way].concat()), 6.5);
        let Some(ToWaja::Answer { allow, .. }) = sent.last() else {
            panic!("{sent:?}")
        };
        assert_eq!(*allow, wanted);
        assert!(!words.contains(&"rm -rf build".to_string()), "it is over: {words:?}");
    }
}
