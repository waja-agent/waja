//! The app as `main` puts it together, with its overlay, its shortcut and its one timer, on a screen
//! that Rune only imagines. Nothing opens. What the real one does with the overlay is not seen here.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use rune::App;
use serde_json::{Value, json};
use waja_app::Screen;
use waja_app::demo::Demo;
use waja_app::port::{Call, Done, Link, Open, Port, Sink};
use waja_app::shell::{Action, Event, Page, Settings};
use waja_app::words;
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

pub const ISLAND: &str = "waja-island";
pub const WINDOW: &str = "main";

/// What is on one of its windows at the end, by key and by text, and what `waja` was told.
struct End {
    /// All that Rune tells of it.
    tree: String,
    keys: Vec<String>,
    words: Vec<String>,
    sent: Vec<ToWaja>,
}

/// The accelerated clock can trigger an idle terminal check after the answer.
/// Require exactly one message and one answer, even if that check already ran.
fn approval(sent: &[ToWaja]) -> Allow {
    let mut events = sent
        .iter()
        .filter(|m| !matches!(m, ToWaja::Command { line, .. } if line == "terminals"));
    let (Some(ToWaja::Message { .. }), Some(ToWaja::Answer { allow, .. }), None) =
        (events.next(), events.next(), events.next())
    else {
        panic!("{sent:?}");
    };
    *allow
}

/// The first three of those.
pub struct Seen {
    pub tree: String,
    pub keys: Vec<String>,
    pub words: Vec<String>,
}

/// Lets the app run through a script. `begins` is what happens as soon as it is there.
fn run(window: &str, begins: Option<Event>, script: &Value, seconds: f64) -> End {
    let settings = Settings {
        language: waja_app::language::Language::Thai,
        folder: "/home/me/Waja".into(),
        compact_at: None,
        efforts: Default::default(),
        background: Default::default(),
        every: false,
        allow_all_full_access: false,
        knows_apps: false,
        permissions: Default::default(),
        made: true,
    };
    // The script takes less time than it says. So the clock runs ahead: what the app waits for has
    // come by the time Rune wakes it up.
    let began = Instant::now();
    let clock = Box::new(move || began.elapsed().as_secs_f64() * 100.0);
    let app = overlay::app(settings.into(), "/waja".into(), "/home/me".into(), clock);
    let sent = Arc::new(Mutex::new(Vec::new()));
    overlay::begin(&app.handle(), Arc::new(Heard(sent.clone())));
    if let Some(event) = begins {
        app.handle().update(|s, tx| s.on(event, tx));
    }
    let Seen { tree, keys, words } = play(window, app, script, seconds);
    End {
        tree,
        keys,
        words,
        sent: sent.lock().unwrap().clone(),
    }
}

/// Lets an app that was put together run through a script, and looks at one of its windows then.
pub fn play(window: &str, app: App<Screen>, script: &Value, seconds: f64) -> Seen {
    let folder = Folder::new();
    let file = |name: &str| folder.file(name).display().to_string();
    std::fs::write(folder.file("script.json"), script.to_string()).unwrap();
    let backdrop = format!("{}/../../shots/empty-light.png", env!("CARGO_MANIFEST_DIR"));
    let args = [
        ["--desktop", &backdrop],
        ["--window", window],
        ["--script", &file("script.json")],
        ["--tree", &file("tree.json")],
        ["--at", &seconds.to_string()],
    ];
    let args = args.into_iter().flatten().map(str::to_string);
    app.args(args).try_run().expect("the script runs to its end");
    let tree: Value = serde_json::from_str(&folder.read("tree.json")).unwrap();
    let all = |what: &str| -> Vec<String> {
        let elements = tree["elements"].as_array().expect("elements").iter();
        elements.filter_map(|e| Some(e[what].as_str()?.to_string())).collect()
    };
    Seen {
        tree: tree.to_string(),
        keys: all("key"),
        words: all("text"),
    }
}

pub fn key(t: f64, name: &str) -> Value {
    json!({ "t": t, "window": ISLAND, "type": "key", "name": name })
}

#[test]
fn the_shortcut_a_text_and_a_click_go_the_whole_way() {
    let mut script = vec![
        json!({ "t": 0.5, "shortcut": "alt+space" }),
        json!({ "t": 1.0, "window": "waja-island", "type": "type", "text": "ลบ build" }),
    ];
    let End { words, sent, .. } = run(ISLAND, None, &json!(script), 2.5);
    assert!(
        words.contains(&"ลบ build".to_string()),
        "the field has the keyboard: {words:?}"
    );
    assert!(sent.is_empty());

    // a second and a third Enter, when the question is there
    script.extend([key(2.0, "Enter"), key(2.1, "Enter"), key(4.0, "Enter")]);
    let End { words, sent, .. } = run(ISLAND, None, &json!(script), 5.0);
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
        let End { words, sent, .. } = run(ISLAND, None, &json!([script.clone(), way].concat()), 6.5);
        assert_eq!(approval(&sent), wanted);
        assert!(!words.contains(&"rm -rf build".to_string()), "it is over: {words:?}");
    }
}

/// The window is the other half of the same app: a text, the question that comes of it, and its answer.
#[test]
fn a_text_and_an_answer_go_the_whole_way_from_the_window() {
    let in_window = |t: f64, what: Value| {
        let mut event = json!({ "t": t, "window": WINDOW });
        let fields = what.as_object().unwrap().clone();
        event.as_object_mut().unwrap().extend(fields);
        event
    };
    let enter = json!({ "type": "key", "name": "Enter" });
    let mut script = vec![
        in_window(1.0, json!({ "type": "tap", "key": "message" })),
        in_window(1.2, json!({ "type": "type", "text": "ลบ build" })),
        in_window(1.5, enter.clone()),
        // these are for the field too, and answer nothing
        in_window(1.6, enter.clone()),
        in_window(3.0, enter),
    ];
    let opens = || Some(Event::User(Action::Page(Page::Chat)));
    let End { keys, words, sent, .. } = run(WINDOW, opens(), &json!(script), 4.0);
    assert!(words.contains(&"rm -rf build".to_string()), "{words:?}");
    assert!(
        matches!(&sent[..], [ToWaja::Message { text, .. }] if text == "ลบ build"),
        "{sent:?}"
    );
    let once = keys
        .iter()
        .find(|key| key.starts_with("once-"))
        .expect("it can be allowed");
    script.push(in_window(4.0, json!({ "type": "tap", "key": once })));
    let End { words, sent, .. } = run(WINDOW, opens(), &json!(script), 6.0);
    assert_eq!(approval(&sent), Allow::Once);
    assert!(
        words.iter().any(|word| word.contains("ลบโฟลเดอร์ build แล้วครับ")),
        "{words:?}"
    );
}

/// Who closes the window over a question and opens it again has not seen it for a while.
#[test]
fn a_question_takes_no_press_as_the_window_opens() {
    let in_window = |t: f64, what: Value| {
        let mut event = json!({ "t": t, "window": WINDOW });
        event.as_object_mut().unwrap().extend(what.as_object().unwrap().clone());
        event
    };
    let script = vec![
        in_window(1.0, json!({ "type": "tap", "key": "message" })),
        in_window(1.2, json!({ "type": "type", "text": "ลบ build" })),
        in_window(1.5, json!({ "type": "key", "name": "Enter" })),
        json!({ "t": 4.0, "window": WINDOW, "close_request": true }),
        json!({ "t": 4.5, "shortcut": "alt+space" }),
        json!({ "t": 5.5, "window": ISLAND, "type": "tap", "key": "open-app" }),
    ];
    let opens = || Some(Event::User(Action::Page(Page::Chat)));
    let end = run(WINDOW, opens(), &json!(script), 6.5);
    let once = end.keys.iter().find(|key| key.starts_with("once-"));
    let once = once.unwrap_or_else(|| panic!("the question is still there: {:?}", end.words));
    // the island becomes the window in the first moment
    for (after, answers) in [(0.3, 0), (0.5, 0), (1.5, 1)] {
        let press = in_window(5.5 + after, json!({ "type": "tap", "key": once }));
        let script = [script.clone(), vec![press]].concat();
        let end = run(WINDOW, opens(), &json!(script), 7.5);
        let found = end
            .sent
            .iter()
            .filter(|sent| matches!(sent, ToWaja::Answer { .. }))
            .count();
        assert_eq!(found, answers, "{after} seconds after it has opened");
    }
}

/// A key that was typed and not sent is gone when the window is, and the app says whether it has its
/// shortcut.
#[test]
fn a_window_that_closes_takes_the_key_along() {
    let in_window = |t: f64, what: Value| {
        let mut event = json!({ "t": t, "window": WINDOW });
        event.as_object_mut().unwrap().extend(what.as_object().unwrap().clone());
        event
    };
    let opens = || Some(Event::User(Action::Page(Page::Setup)));
    let mut script = vec![
        in_window(0.5, json!({ "type": "tap", "key": "step-key-change" })),
        in_window(1.0, json!({ "type": "tap", "key": "key" })),
        in_window(1.2, json!({ "type": "type", "text": "sk-Zq81-tiger" })),
    ];
    let save = |end: &End| {
        let all: Value = serde_json::from_str(&end.tree).unwrap();
        let all = all["elements"].as_array().unwrap().clone();
        all.into_iter()
            .find(|e| e["key"] == "save-key")
            .expect("the field is there")
    };
    let end = run(WINDOW, opens(), &json!(script), 2.0);
    assert_ne!(save(&end)["disabled"], json!(true), "something is typed");
    assert!(!end.tree.contains("tiger"));
    script.push(json!({ "t": 2.0, "window": WINDOW, "close_request": true }));
    script.push(json!({ "t": 3.5, "shortcut": "alt+space" }));
    script.push(json!({ "t": 4.0, "window": ISLAND, "type": "tap", "key": "open-app" }));
    // the island becomes the window first
    script.push(in_window(6.0, json!({ "type": "tap", "key": "ตั้งค่า" })));
    script.push(in_window(6.5, json!({ "type": "tap", "key": "step-key-change" })));
    let end = run(WINDOW, opens(), &json!(script), 7.5);
    assert_eq!(save(&end)["disabled"], json!(true), "{:?}", end.words);
    script.push(in_window(7.5, json!({ "type": "tap", "key": "settings-shortcuts" })));
    let end = run(WINDOW, opens(), &json!(script), 8.0);
    assert!(
        end.words.iter().any(|text| text == words::SHORTCUT_WORKS),
        "{:?}",
        end.words
    );
}
