//! The storage half of chats: the folder of a chat, what is recorded, loading and listing.

use std::cell::{Cell, RefCell};
use std::fs::{self, File};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::task::yield_now;
use waja_core::boot::Table;
use waja_core::testing::run;
use waja_core::{App, Setup, Sink, config, ui};
use waja_ext::chat::{self, Event, INPUTS, Listed, Recorder};
use waja_ext::input;
use waja_util::time::local_time;
use waja_util::{Error, Result};

use crate::support::{T, again, start};

fn chat() -> T {
    start(Vec::new(), json!({}), None)
}

fn touch(path: &Path, seconds: u64, millis: u32) {
    let time = UNIX_EPOCH + Duration::new(seconds, millis * 1_000_000);
    File::open(path)
        .and_then(|file| file.set_modified(time))
        .expect("set the modification time");
}

fn event(kind: &str, text: &str) -> Event {
    Event {
        kind: kind.into(),
        text: text.into(),
    }
}

/// A chat on disk with `inputs`, its scrollback last changed at `seconds`.
fn written(app: &App, inputs: &[&str], seconds: u64, millis: u32) -> String {
    let id = chat::identifier();
    let inputs: Vec<String> = inputs.iter().map(ToString::to_string).collect();
    chat::write(app, &chat::fresh(app, &id), &inputs, Some(&[])).expect("write the chat");
    touch(
        &chat::folder(app, &id).unwrap().join("scrollback.jsonl"),
        seconds,
        millis,
    );
    id
}

#[test]
fn saved_chats_are_listed_latest_first_with_their_last_message() {
    let t = chat();
    let first = written(&t.app, &["first", "/help"], 1000, 0);
    let second = written(&t.app, &["/init"], 2000, 0);
    let listed = |id: &str, updated: i64, last: &str| Listed {
        id: id.into(),
        updated,
        last: last.into(),
    };
    assert_eq!(
        chat::chats(&t.app),
        vec![listed(&second, 2000, ""), listed(&first, 1000, "first")]
    );
    fs::write(chat::folder(&t.app, &second).unwrap().join("inputs.json"), "null").expect("damage the history");
    assert_eq!(chat::chats(&t.app), vec![listed(&first, 1000, "first")]);
}

#[test]
fn chats_of_one_second_are_ordered_by_the_full_time_then_by_id() {
    let t = chat();
    let a = written(&t.app, &[], 1000, 0);
    let b = written(&t.app, &[], 1000, 500);
    let c = written(&t.app, &[], 1000, 500);
    let mut same = [b.clone(), c.clone()];
    same.sort();
    let ids: Vec<String> = chat::chats(&t.app).into_iter().map(|chat| chat.id).collect();
    assert_eq!(ids, [same[0].clone(), same[1].clone(), a]);
}

#[test]
fn age_shows_the_two_largest_units() {
    let spans = [
        (42, "42s"),
        (125, "2m 5s"),
        (3 * 3600 + 60, "3h 1m"),
        (6 * 86400 + 5 * 3600, "6d 5h"),
        (16 * 86400, "2w 2d"),
        (45 * 86400, "1mo 2w"),
        (400 * 86400, "1y 1mo"),
    ];
    for (seconds, text) in spans {
        assert_eq!(chat::age(seconds), text);
    }
}

/// A sink that counts its writes.
#[derive(Default)]
struct Counter {
    writes: Cell<usize>,
    text: RefCell<String>,
}

impl Sink for Counter {
    fn write(&self, text: &str) {
        self.writes.set(self.writes.get() + 1);
        self.text.borrow_mut().push_str(text);
    }

    fn is_tty(&self) -> bool {
        false
    }
}

#[test]
fn recorder_passes_text_on_and_records_whole_lines() {
    let t = chat();
    chat::new(&t.app, "").expect("open a chat");
    let inner = Rc::new(Counter::default());
    let recorder = Recorder::new(&t.app, inner.clone(), "out");
    for text in ["one", "\n", "two\nthr"] {
        recorder.write(text);
    }
    let texts: Vec<String> = chat::events(&t.app).into_iter().map(|event| event.text).collect();
    assert_eq!(texts, ["one\n", "two\n"]);
    assert!(chat::events(&t.app).iter().all(|event| event.kind == "out"));
    assert_eq!(inner.writes.get(), 3);
    assert_eq!(*inner.text.borrow(), "one\ntwo\nthr");
    // all the lines of one write are one event, and the rest waits for its line feed
    recorder.write("ee\nfour\nfive");
    let events = chat::events(&t.app);
    assert_eq!(events.last().map(|event| event.text.as_str()), Some("three\nfour\n"));
    assert_eq!(events.len(), 3);
}

#[test]
fn recorder_only_passes_text_on_when_the_app_is_gone() {
    let t = chat();
    let inner = Rc::new(Counter::default());
    let recorder = Recorder::new(&t.app, inner.clone(), "err");
    let T { app, .. } = t;
    drop(app);
    recorder.write("lost\n");
    assert_eq!(*inner.text.borrow(), "lost\n");
}

#[test]
fn chat_is_saved_with_the_first_message_and_loads_again() {
    let t = chat();
    let app = &t.app;
    chat::new(app, "").expect("open a chat");
    chat::record(app, "out", "header\n").expect("record");
    let history: Vec<String> = (0..12).map(|n| n.to_string()).collect();
    input::set_history(app, history);
    let id = chat::meta(app)["id"].as_str().expect("an id").to_string();
    assert_eq!(id.len(), 10);
    assert!(
        !chat::folder(app, "").unwrap().exists(),
        "nothing is on disk before save"
    );
    assert!(!chat::saved(app));
    chat::save(app).expect("save");
    assert!(chat::saved(app));
    // line breaks of other kinds end no record
    let odd = "hello\u{2028}there\u{85}";
    chat::record(app, "in", odd).expect("record");
    chat::record(app, "out", "สวัสดี ชาวโลก\n").expect("record");
    let info: Value =
        serde_json::from_str(&fs::read_to_string(chat::folder(app, "").unwrap().join("meta.json")).unwrap()).unwrap();
    assert_eq!(info["cwd"], app.cwd().to_string_lossy().as_ref());
    assert_eq!(info["id"], id.as_str());
    let created = info["created"].as_str().expect("a time").to_string();
    let when = local_time(app.now());
    assert_eq!(
        created,
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            when.year, when.month, when.day, when.hour, when.minute, when.second
        )
    );
    let events = chat::events(app);
    assert_eq!(events.len(), 3);

    // a new process on the same home
    let table = Table {
        modules: waja_ext::MODULES,
        plugins: &[],
    };
    let t = again(t, &table, &[], Vec::new());
    assert!(chat::events(&t.app).is_empty());
    chat::load(&t.app, &id, false).expect("load");
    assert_eq!(chat::events(&t.app), events);
    assert_eq!(chat::events(&t.app)[1], event("in", odd));
    let expected: Vec<String> = (2..12).map(|n| n.to_string()).collect();
    assert_eq!(input::history(&t.app), expected);
    assert_eq!(chat::meta(&t.app)["created"], created.as_str());
    assert!(chat::saved(&t.app));
}

#[test]
fn only_the_last_inputs_are_kept() {
    let t = chat();
    chat::new(&t.app, "abc").expect("open a chat");
    input::set_history(&t.app, (0..INPUTS + 5).map(|n| n.to_string()).collect());
    chat::save(&t.app).expect("save");
    let text = fs::read_to_string(chat::folder(&t.app, "abc").unwrap().join("inputs.json")).expect("inputs.json");
    let kept: Vec<String> = serde_json::from_str(&text).expect("a list");
    assert_eq!(kept.len(), INPUTS);
    assert_eq!(kept[0], "5");
    assert!(text.starts_with("[\n  \""), "pretty-printed with two spaces: {text}");
}

#[test]
fn record_appends_one_line_once_saved() {
    let t = chat();
    let app = &t.app;
    chat::new(app, "").expect("open a chat");
    chat::record(app, "out", "before\n").expect("record");
    assert!(!chat::folder(app, "").unwrap().exists());
    chat::save(app).expect("save");
    let file = chat::folder(app, "").unwrap().join("scrollback.jsonl");
    let count = || chat::lines(&file).expect("read the scrollback").len();
    assert_eq!(count(), 1);
    chat::record(app, "err", "after\n").expect("record");
    assert_eq!(count(), 2);
    let text = fs::read_to_string(&file).expect("read");
    assert!(text.ends_with("{\"kind\":\"err\",\"text\":\"after\\n\"}\n"), "{text:?}");
    // a second save writes the meta and inputs again, not the scrollback
    chat::save(app).expect("save");
    assert_eq!(count(), 2);
}

#[test]
fn save_needs_an_open_chat_and_writes_nothing_into_the_chats_folder() {
    let t = chat();
    let Err(Error::Runtime(why)) = chat::save(&t.app) else {
        panic!("save without a chat is a runtime error");
    };
    assert_eq!(why, "No chat is open");
    assert!(!t.app.home().join("chats").exists());
    chat::record(&t.app, "out", "x\n").expect("recording without a chat only remembers");
    assert_eq!(chat::events(&t.app).len(), 1);
    assert!(!t.app.home().join("chats").exists());
}

#[test]
fn new_keeps_the_other_keys_and_saves_only_with_a_local_config_layer() {
    let t = chat();
    let app = &t.app;
    chat::update(app, "title", Some(json!("kept"))).expect("update");
    chat::new(app, "abc123").expect("open a chat");
    let meta = chat::meta(app);
    assert_eq!(meta["id"], "abc123");
    assert_eq!(meta["title"], "kept");
    assert!(meta.contains_key("created") && meta.contains_key("cwd"));
    assert!(!chat::folder(app, "abc123").unwrap().exists());
    config::set_local(app, Some(chat::folder(app, "abc123").unwrap()));
    chat::new(app, "abc123").expect("open a chat");
    assert!(chat::saved(app));
    assert!(chat::folder(app, "abc123").unwrap().join("meta.json").is_file());
    // a field is set and removed, and saved while the chat is on disk
    chat::update(app, "title", None).expect("update");
    let text = fs::read_to_string(chat::folder(app, "abc123").unwrap().join("meta.json")).expect("meta.json");
    assert!(!text.contains("title"));
    assert!(matches!(chat::new(app, "../x"), Err(Error::Runtime(_))));
}

#[test]
fn lines_split_only_at_newlines() {
    let t = chat();
    let file = t.world.dir.path().join("rows.jsonl");
    let row = "{\"text\":\"a\u{2028}b\u{85}c\r\"}";
    fs::write(&file, format!("{row}\n\n{row}\n")).expect("write");
    assert_eq!(chat::lines(&file).expect("read"), [row, row]);
    assert_eq!(
        chat::line(&json!({"text": "สวัสดี\u{2028}"})),
        "{\"text\":\"สวัสดี\u{2028}\"}\n"
    );
    assert!(matches!(
        chat::lines(&t.world.dir.path().join("none")),
        Err(Error::Io(_))
    ));
}

#[test]
fn what_is_not_a_chat_is_refused() {
    let t = chat();
    for id in ["../x", "nochat", "", "a/b", "a b"] {
        match chat::load(&t.app, id, false) {
            Err(Error::Lookup(why)) => assert_eq!(why, format!("No chat with the id '{id}'")),
            other => panic!("{id:?}: {other:?}"),
        }
    }
    // a chat folder outside `chats` is never reached by an id with a path in it
    let outside = t.app.home().join("x");
    fs::create_dir_all(&outside).expect("make a folder");
    fs::write(outside.join("meta.json"), "{}").expect("write");
    assert!(matches!(chat::load(&t.app, "../x", true), Err(Error::Lookup(_))));
}

#[test]
fn a_damaged_chat_is_refused_with_its_own_text() {
    let t = chat();
    let id = written(&t.app, &["hi"], 1000, 0);
    let folder = chat::folder(&t.app, &id).unwrap();
    let runtime = |check: bool| match chat::load(&t.app, &id, check) {
        Err(Error::Runtime(why)) => why,
        other => panic!("{other:?}"),
    };
    fs::write(folder.join("meta.json"), "[]").unwrap();
    assert_eq!(runtime(false), format!("Invalid chat {id}"));
    fs::write(folder.join("meta.json"), "{\"id\":\"other\"}").unwrap();
    assert_eq!(runtime(true), format!("Invalid chat {id}"));
    fs::write(folder.join("meta.json"), format!("{{\"id\":\"{id}\"}}")).unwrap();
    for bad in [
        "[]\n",
        "{\"kind\":\"in\"}\n",
        "{\"kind\":\"x\",\"text\":\"t\"}\n",
        "{\"kind\":\"in\",\"text\":1}\n",
    ] {
        fs::write(folder.join("scrollback.jsonl"), bad).unwrap();
        assert_eq!(runtime(false), format!("Invalid scrollback for chat {id}"), "{bad}");
    }
    fs::write(folder.join("scrollback.jsonl"), "").unwrap();
    for bad in ["null", "{}", "[1]"] {
        fs::write(folder.join("inputs.json"), bad).unwrap();
        assert_eq!(runtime(false), format!("Invalid history for chat {id}"), "{bad}");
    }
    // what is no JSON, or is missing, keeps its own error
    fs::write(folder.join("inputs.json"), "[").unwrap();
    assert!(matches!(chat::load(&t.app, &id, false), Err(Error::Json(_))));
    fs::remove_file(folder.join("scrollback.jsonl")).unwrap();
    assert!(matches!(chat::load(&t.app, &id, false), Err(Error::Io(_))));
    fs::write(folder.join("meta.json"), "{").unwrap();
    assert!(matches!(chat::load(&t.app, &id, false), Err(Error::Json(_))));
}

fn watch(setup: &mut Setup) -> Result<()> {
    setup.before(&chat::LOAD, 0, |app, call| {
        app.state::<Loads>()
            .0
            .borrow_mut()
            .push((call.args.id.clone(), call.args.check));
        Ok(())
    });
    Ok(())
}

#[derive(Default)]
struct Loads(RefCell<Vec<(String, bool)>>);

#[test]
fn check_reads_without_changing_the_open_chat() {
    let t = start(Vec::new(), json!({}), Some(watch));
    let app = &t.app;
    let other = written(app, &["saved input"], 1000, 0);
    fs::write(
        chat::folder(app, &other).unwrap().join("scrollback.jsonl"),
        chat::line(&json!({"kind": "out", "text": "saved\n"})),
    )
    .unwrap();
    chat::new(app, "").expect("open a chat");
    chat::record(app, "out", "mine\n").expect("record");
    input::set_history(app, vec!["mine".into()]);
    let (meta, events, history, saved) = (
        chat::meta(app),
        chat::events(app),
        input::history(app),
        chat::saved(app),
    );

    chat::load(app, &other, true).expect("check");
    assert_eq!(chat::meta(app), meta);
    assert_eq!(chat::events(app), events);
    assert_eq!(input::history(app), history);
    assert_eq!(chat::saved(app), saved);
    assert_eq!(app.state::<Loads>().0.borrow().as_slice(), [(other.clone(), true)]);

    chat::load(app, &other, false).expect("load");
    assert_eq!(chat::meta(app)["id"], other.as_str());
    assert_eq!(chat::events(app), [event("out", "saved\n")]);
    assert_eq!(input::history(app), ["saved input"]);
    assert!(chat::saved(app));
    assert_eq!(app.state::<Loads>().0.borrow().len(), 2);
}

#[test]
fn old_leaves_out_the_open_chat_and_a_chat_with_one_recent_file() {
    let t = chat();
    let app = &t.app;
    let now = u64::try_from(app.now()).unwrap();
    let day = 86400;
    let mut ids = Vec::new();
    for days in [40, 20, 10, 0] {
        let id = written(app, &[], now - days * day, 0);
        let folder = chat::folder(app, &id).unwrap();
        fs::create_dir(folder.join("uploads")).unwrap();
        for entry in fs::read_dir(&folder).unwrap() {
            touch(&entry.unwrap().path(), now - days * day, 0);
        }
        touch(&folder, now - days * day, 0);
        ids.push(id);
    }
    // the second chat is old, except for one recent file
    touch(&chat::folder(app, &ids[1]).unwrap().join("uploads"), now - day, 0);
    chat::new(app, "").expect("open a chat");
    chat::save(app).expect("save");
    let open = chat::meta(app)["id"].as_str().unwrap().to_string();
    for entry in fs::read_dir(chat::folder(app, &open).unwrap()).unwrap() {
        touch(&entry.unwrap().path(), 0, 0);
    }
    touch(&chat::folder(app, &open).unwrap(), 0, 0);

    assert_eq!(chat::old(app, 15).unwrap(), [ids[0].clone()]);
    let mut all = vec![ids[0].clone(), ids[2].clone()];
    all.sort();
    assert_eq!(chat::old(app, 5).unwrap(), all, "the open chat is never listed");
    assert!(chat::old(app, 50).unwrap().is_empty());
    assert!(chat::folder(app, &ids[0]).unwrap().exists(), "old only lists");
}

#[test]
fn old_without_any_chats_is_empty() {
    assert!(chat::old(&chat().app, 7).unwrap().is_empty());
}

/// Sets a flag when it is dropped.
struct Dropped(Rc<Cell<bool>>);

impl Drop for Dropped {
    fn drop(&mut self) {
        self.0.set(true);
    }
}

#[test]
fn end_aborts_a_waiting_task_and_not_the_task_that_calls_it() {
    let t = chat();
    let seen = Rc::new(Cell::new(0));
    let waiting = Rc::new(Cell::new(false));
    let survived = Rc::new(Cell::new(false));
    run(async {
        let guard = Dropped(waiting.clone());
        chat::start(
            &t.app,
            Box::pin(async move {
                let _guard = guard;
                std::future::pending::<()>().await;
            }),
        );
        let (app, survived) = (t.app.rc(), survived.clone());
        chat::start(
            &t.app,
            Box::pin(async move {
                chat::end(&app).expect("end");
                yield_now().await;
                yield_now().await;
                survived.set(true);
            }),
        );
        for _ in 0..10 {
            yield_now().await;
        }
        seen.set(1);
    });
    assert_eq!(seen.get(), 1);
    assert!(waiting.get(), "the waiting task was aborted");
    assert!(survived.get(), "the task that called end went on");
}

fn count(setup: &mut Setup) -> Result<()> {
    setup.before(&chat::END, 0, |app, _| {
        app.state::<Ends>().0.set(app.state::<Ends>().0.get() + 1);
        Ok(())
    });
    Ok(())
}

#[derive(Default)]
struct Ends(Cell<u32>);

#[test]
fn end_is_a_point_and_forgets_the_tasks() {
    let t = start(Vec::new(), json!({}), Some(count));
    let done = Rc::new(Cell::new(0));
    run(async {
        for _ in 0..2 {
            let done = done.clone();
            chat::start(&t.app, Box::pin(async move { done.set(done.get() + 1) }));
        }
        for _ in 0..3 {
            yield_now().await;
        }
        let late = Rc::new(Cell::new(false));
        let guard = Dropped(late.clone());
        chat::start(
            &t.app,
            Box::pin(async move {
                let _guard = guard;
                std::future::pending::<()>().await;
            }),
        );
        chat::end(&t.app).expect("end");
        chat::end(&t.app).expect("end again");
        for _ in 0..3 {
            yield_now().await;
        }
        assert!(late.get());
    });
    assert_eq!(done.get(), 2, "finished work is left alone");
    assert_eq!(t.app.state::<Ends>().0.get(), 2);
}

#[test]
fn list_chats_writes_no_saved_chats_on_an_empty_home() {
    let t = chat();
    chat::list_chats(&t.app).expect("list");
    assert_eq!(t.world.out.text(), "No saved chats\n");
}

#[test]
fn list_chats_writes_a_row_per_chat_with_its_age() {
    let t = chat();
    let now = u64::try_from(t.app.now()).unwrap();
    let id = written(
        &t.app,
        &["first line", "/help", "  spaced \t out\n text "],
        now - 3 * 3600 - 60,
        0,
    );
    let late = written(&t.app, &[], now + 100, 0); // from the future: the age is never below zero
    chat::list_chats(&t.app).expect("list");
    let text = t.world.out.text();
    let rows: Vec<&str> = text.lines().collect();
    assert_eq!(rows[0], "id          updated  last message");
    assert_eq!(rows[1], format!("{late}       0s  "));
    assert_eq!(rows[2], format!("{id}    3h 1m  spaced out text"));
    assert_eq!(rows.len(), 3);
}

#[test]
fn list_chats_paints_the_header_and_cuts_rows_where_it_is_laid_out() {
    let t = chat();
    let id = written(&t.app, &["hello"], 1000, 0);
    t.world.out.set_tty(true);
    ui::set_marked(&t.app, true);
    chat::list_chats(&t.app).expect("list");
    let text = t.world.out.text();
    assert!(
        text.starts_with("\x1b[") && text.contains("last message\x1b[0m"),
        "{text:?}"
    );
    assert!(text.contains(&format!("{id}  ")) && text.contains(ui::CUT), "{text:?}");
}

#[test]
fn folder_is_only_ever_a_chat_folder() {
    let t = chat();
    let Err(Error::Runtime(why)) = chat::folder(&t.app, "") else {
        panic!("no chat is open");
    };
    assert_eq!(why, "No chat is open");
    for id in ["../x", "a/b", "a b"] {
        match chat::folder(&t.app, id) {
            Err(Error::Lookup(why)) => assert_eq!(why, format!("No chat with the id '{id}'")),
            other => panic!("{id:?}: {other:?}"),
        }
    }
    assert_eq!(chat::folder(&t.app, "abc").unwrap(), t.app.home().join("chats/abc"));
}

#[test]
fn the_id_of_a_saved_chat_cannot_be_removed_or_replaced() {
    let t = chat();
    let app = &t.app;
    chat::new(app, "").expect("open a chat");
    chat::save(app).expect("save");
    let id = chat::meta(app)["id"].clone();
    for value in [None, Some(json!("other"))] {
        let Err(Error::Runtime(why)) = chat::update(app, "id", value) else {
            panic!("the id stays");
        };
        assert_eq!(why, "The id of a chat cannot be changed");
        assert_eq!(chat::meta(app)["id"], id);
    }
    chat::record(app, "out", "x\n").expect("record");
    assert!(!app.home().join("chats/scrollback.jsonl").exists());
}

#[test]
fn recorder_shows_a_failed_record_once_and_still_passes_text_on() {
    let t = chat();
    let app = &t.app;
    chat::new(app, "").expect("open a chat");
    chat::save(app).expect("save");
    let file = chat::folder(app, "").unwrap().join("scrollback.jsonl");
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap(); // appending to a directory fails
    let inner = Rc::new(Counter::default());
    let recorder = Recorder::new(app, inner.clone(), "out");
    recorder.write("one\n");
    recorder.write("two\n");
    let text = inner.text.borrow().clone();
    assert!(text.starts_with("one\n"), "{text:?}");
    assert_eq!(text.matches("Error: ").count(), 1, "{text:?}");
    assert!(text.ends_with("two\n"), "{text:?}");
    assert_eq!(chat::events(app).len(), 2, "events stay in memory");
    // after a success, a new failure is shown again
    fs::remove_dir(&file).unwrap();
    recorder.write("three\n");
    assert_eq!(inner.text.borrow().matches("Error: ").count(), 1);
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    recorder.write("four\n");
    assert_eq!(inner.text.borrow().matches("Error: ").count(), 2);
}

#[test]
fn what_is_not_a_chat_id_is_not_a_chat_folder() {
    let t = chat();
    let app = &t.app;
    let id = written(app, &["hi"], 1000, 0);
    for name in [".hidden", "not-an-id"] {
        let path = app.home().join("chats").join(name);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("meta.json"), "{}").unwrap();
        fs::write(path.join("inputs.json"), "[]").unwrap();
        fs::write(path.join("scrollback.jsonl"), "").unwrap();
        touch(&path.join("scrollback.jsonl"), 500, 0);
        touch(&path, 500, 0);
    }
    let ids: Vec<String> = chat::chats(app).into_iter().map(|chat| chat.id).collect();
    assert_eq!(ids, std::slice::from_ref(&id));
    assert_eq!(chat::old(app, 1).unwrap(), [id]);
}
