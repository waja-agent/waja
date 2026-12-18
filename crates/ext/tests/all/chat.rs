//! The storage half of chats: the folder of a chat, what is recorded, loading and listing.

use std::cell::{Cell, RefCell};
use std::fs::{self, File};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, UNIX_EPOCH};

use futures_util::future::LocalBoxFuture;
use serde_json::{Value, json};
use tokio::task::yield_now;
use tokio::time::timeout;
use waja_core::boot::{self, Table};
use waja_core::commands::{Command, Handler};
use waja_core::testing::run;
use waja_core::{App, Setup, Sink, config, kernel, paths, ui};
use waja_ext::chat::{self, Event, INPUTS, Listed, Recorder};
use waja_ext::{commands, input, session};
use waja_util::time::local_time;
use waja_util::{Error, FileLock, Result};

use crate::support::{T, again, beside, lock_comes_free, run_paused, start, start_with};
use crate::tree::header_lines;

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
fn a_folder_whose_meta_is_of_another_chat_is_not_listed() {
    let t = chat();
    let (app, chats) = (&t.app, t.app.home().join("chats"));
    let (one, two) = (written(app, &["one"], 1000, 0), written(app, &["two"], 2000, 0));
    fs::rename(chats.join(&two), chats.join("moved")).unwrap();
    for folder in [chats.join(&one), chats.join("moved")] {
        for entry in fs::read_dir(&folder).unwrap() {
            touch(&entry.unwrap().path(), 1000, 0);
        }
        touch(&folder, 1000, 0);
    }
    let ids: Vec<String> = chat::chats(app).into_iter().map(|chat| chat.id).collect();
    assert_eq!(ids, [one]);
    assert!(chat::load(app, "moved", true).is_err(), "nor is it opened");
    assert!(
        chat::old(app, 15).unwrap().contains(&"moved".to_string()),
        "`cleanup` finds it"
    );
}

/// A chat on disk with a file in each of two folders, to be cleaned up.
fn with_folders(app: &App, id: &str) -> PathBuf {
    chat::write(app, &chat::fresh(app, id), &[], Some(&[])).unwrap();
    let folder = chat::folder(app, id).unwrap();
    for name in ["skills", "uploads"] {
        fs::create_dir(folder.join(name)).unwrap();
        fs::write(folder.join(name).join("file"), "x").unwrap();
    }
    aged(app, &folder);
    folder
}

/// The folder and its entries were last changed 40 days ago.
fn aged(app: &App, folder: &Path) {
    let old = u64::try_from(app.now()).unwrap() - 40 * 86400;
    for entry in fs::read_dir(folder).unwrap() {
        touch(&entry.unwrap().path(), old, 0);
    }
    touch(folder, old, 0);
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// Whether modes of files are ignored here, as for root: there is nothing that cannot be removed.
fn ignores_modes(t: &T) -> bool {
    let probe = t.world.dir.path().join("probe");
    fs::create_dir(&probe).unwrap();
    set_mode(&probe, 0o500);
    fs::write(probe.join("x"), "").is_ok()
}

/// What `cleanup 15` writes, and its error, if it ends with one.
fn cleaned(t: &T) -> (String, Option<String>) {
    let done = commands::cleanup(&t.app, 15).map_err(|error| error.to_string());
    (t.world.out.take(), done.err())
}

/// The paths in a folder, sorted.
fn held_in(folder: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        if entry.file_type().unwrap().is_dir() {
            found.extend(held_in(&entry.path()).into_iter().map(|path| format!("{name}/{path}")));
        }
        found.push(name);
    }
    found.sort();
    found
}

#[test]
fn cleanup_goes_on_past_a_folder_that_cannot_be_removed() {
    let t = chat();
    if ignores_modes(&t) {
        return;
    }
    let app = &t.app;
    let folders = ["a", "b", "c"].map(|id| with_folders(app, id));
    set_mode(&folders[1].join("uploads"), 0o500);
    let (said, why) = cleaned(&t);
    let left = chat_folders(app);
    let [left] = &left[..] else { panic!("{left:?}") };
    assert!(!folders.contains(left), "it was moved away first");
    let told = format!(
        "{} could not be removed: Permission denied (os error 13)",
        left.display()
    );
    assert_eq!((said.as_str(), why), ("Chats deleted: 2\n", Some(told)));
    assert_eq!(held_in(left), ["uploads", "uploads/file"], "what can go is gone");
    assert_eq!(chat::chats(app), [], "and the rest is no chat");
    set_mode(&left.join("uploads"), 0o700);
    aged(app, left);
    assert_eq!(cleaned(&t), ("Chats deleted: 1\n".into(), None));
    assert_eq!(chat_folders(app), [] as [PathBuf; 0]);
}

#[test]
fn cleanup_takes_a_chat_away_whole_or_leaves_it() {
    let t = chat();
    if ignores_modes(&t) {
        return;
    }
    let (app, chats) = (&t.app, t.app.home().join("chats"));
    // it cannot be moved away: it stays as it is
    let folder = with_folders(app, "one");
    let whole = held_in(&folder);
    set_mode(&chats, 0o500);
    let (said, why) = cleaned(&t);
    set_mode(&chats, 0o700);
    let told = format!(
        "{} could not be removed: Permission denied (os error 13)",
        folder.display()
    );
    assert_eq!((said.as_str(), why), ("Chats deleted: 0\n", Some(told)));
    assert_eq!(held_in(&folder), whole);
    chat::load(app, "one", true).expect("it opens as before");
    // it can be moved, and nothing that stands in it directly can go, as its `meta.json`
    set_mode(&folder, 0o500);
    let (said, why) = cleaned(&t);
    let left = chat_folders(app);
    let [left] = &left[..] else { panic!("{left:?}") };
    set_mode(left, 0o700);
    assert_eq!(said, "Chats deleted: 0\n");
    assert!(why.unwrap().starts_with(&format!("{} could not be ", left.display())));
    assert!(left.join("meta.json").is_file() && !left.join("skills/file").exists());
    assert_eq!(chat::chats(app), [], "a chat that lost something is not listed");
    let id = left.file_name().unwrap().to_str().unwrap();
    for id in ["one", id] {
        assert!(chat::load(app, id, true).is_err(), "nor opened: {id}");
    }
}

#[test]
fn cleanup_names_a_folder_that_cannot_be_read_and_goes_on() {
    let t = chat();
    if ignores_modes(&t) {
        return;
    }
    let app = &t.app;
    let folders = ["a", "b", "c", "d"].map(|id| with_folders(app, id));
    set_mode(&folders[1], 0o000);
    set_mode(&folders[3].join("uploads"), 0o500);
    assert_eq!(chat::old(app, 15).unwrap(), ["a", "c", "d"]);
    let (said, why) = cleaned(&t);
    set_mode(&folders[1], 0o700);
    let left: Vec<PathBuf> = chat_folders(app).into_iter().filter(|f| *f != folders[1]).collect();
    let [left] = &left[..] else { panic!("{left:?}") };
    let told = format!(
        "{} could not be removed: Permission denied (os error 13); {} could not be read: Permission denied (os error 13)",
        left.display(),
        folders[1].display()
    );
    assert_eq!((said.as_str(), why), ("Chats deleted: 2\n", Some(told)));
    assert_eq!(held_in(&folders[1]).len(), 7, "nothing of it is gone");
    set_mode(&left.join("uploads"), 0o700);
}

#[test]
fn a_chat_with_a_path_longer_than_the_system_allows_is_removed() {
    let t = chat();
    let app = &t.app;
    let folder = with_folders(app, "deep");
    // each round puts what there is into one more folder, so no path that is used is long
    let (deep, outer, name) = (folder.join("deep"), folder.join("outer"), "n".repeat(200));
    fs::create_dir(&deep).unwrap();
    for _ in 0..25 {
        fs::create_dir(&outer).unwrap();
        fs::rename(&deep, outer.join(&name)).unwrap();
        fs::rename(&outer, &deep).unwrap();
    }
    let bottom = (0..25).fold(deep, |path, _| path.join(&name));
    assert!(fs::symlink_metadata(bottom).is_err(), "no path reaches the last one");
    aged(app, &folder);
    assert_eq!(cleaned(&t), ("Chats deleted: 1\n".into(), None));
    assert_eq!(chat_folders(app), [] as [PathBuf; 0]);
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

/// A chat on disk with no inputs, these bytes as its `scrollback.jsonl`; its id and that file.
fn with_scrollback(app: &App, text: &str) -> (String, PathBuf) {
    let id = written(app, &[], 1000, 0);
    let file = chat::folder(app, &id).unwrap().join("scrollback.jsonl");
    fs::write(&file, text).unwrap();
    (id, file)
}

#[test]
fn a_torn_last_line_of_the_scrollback_is_dropped_on_resume() {
    let t = chat();
    let whole = chat::line(&json!({"kind": "out", "text": "one\n"}));
    let (id, file) = with_scrollback(&t.app, &format!("{whole}{{\"kind\":\"out\",\"te"));
    chat::load(&t.app, &id, false).unwrap();
    assert_eq!(chat::events(&t.app), [event("out", "one\n")]);
    assert_eq!(fs::read_to_string(&file).unwrap(), whole);
    // the next line recorded is a whole line of its own
    chat::record(&t.app, "err", "two\n").unwrap();
    let two = chat::line(&json!({"kind": "err", "text": "two\n"}));
    assert_eq!(fs::read_to_string(&file).unwrap(), format!("{whole}{two}"));
}

#[test]
fn a_whole_last_line_of_the_scrollback_without_a_line_feed_stays() {
    let t = chat();
    let one = chat::line(&json!({"kind": "out", "text": "one\n"}));
    let two = chat::line(&json!({"kind": "out", "text": "two\n"}));
    let (id, file) = with_scrollback(&t.app, &format!("{one}{}", two.trim_end_matches('\n')));
    chat::load(&t.app, &id, false).unwrap();
    assert_eq!(chat::events(&t.app), [event("out", "one\n"), event("out", "two\n")]);
    chat::record(&t.app, "out", "three\n").unwrap();
    let three = chat::line(&json!({"kind": "out", "text": "three\n"}));
    assert_eq!(fs::read_to_string(&file).unwrap(), format!("{one}{two}{three}"));
}

#[test]
fn a_torn_last_line_of_the_scrollback_is_no_error_for_check_and_nothing_changes() {
    let t = chat();
    let before = format!(
        "{}{{\"kind\":\"out\",\"te",
        chat::line(&json!({"kind": "out", "text": "one\n"}))
    );
    let (id, file) = with_scrollback(&t.app, &before);
    chat::load(&t.app, &id, true).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
    assert!(chat::events(&t.app).is_empty());
}

#[test]
fn a_broken_line_inside_the_scrollback_refuses_the_chat_and_names_the_file() {
    let t = chat();
    let whole = chat::line(&json!({"kind": "out", "text": "one\n"}));
    for text in [
        format!("{{\"kind\":\"out\",\"te\n{whole}"),
        format!("{whole}{{\"kind\":\"out\",\"te\n"), // a torn line that ends in a line feed
    ] {
        let (id, file) = with_scrollback(&t.app, &text);
        for check in [true, false] {
            match chat::load(&t.app, &id, check) {
                Err(Error::Runtime(why)) => {
                    assert!(why.contains(&file.display().to_string()), "{why}");
                    assert!(why.starts_with(&format!("Invalid scrollback for chat {id}: ")), "{why}");
                }
                other => panic!("{text:?}: {other:?}"),
            }
        }
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
    }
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

// The life cycle: launch, switching chats through a restart, recording a session.

const LIMIT: Duration = Duration::from_secs(5);
const TABLE: Table = Table {
    modules: waja_ext::MODULES,
    plugins: &[],
};

/// The arguments of every restart, in order.
#[derive(Default)]
struct Restarts(RefCell<Vec<Vec<String>>>);

pub(crate) fn restarts(app: &App) -> Vec<Vec<String>> {
    app.state::<Restarts>().0.borrow().clone()
}

fn model(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move {
        if args.is_empty() {
            let settings = config::load(app)?;
            return ui::write(app, settings["model"].as_str().unwrap_or_default());
        }
        config::save(app, settings(json!({ "model": args })), true)
    })
}

fn verbosity(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move { config::save(app, settings(json!({ "verbosity": args })), true) })
}

fn title(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move { chat::update(app, "title", Some(json!(args))) })
}

fn ping(app: &App, args: String) -> LocalBoxFuture<'_, Result<()>> {
    Box::pin(async move { ui::write(app, &format!("pong {args}")) })
}

/// A restart is noted and shuts the app down, as the real one does before it replaces the
/// process; it never reaches exec. The commands the original's tests use, and a turn that
/// answers at once.
pub(crate) fn life(setup: &mut Setup) -> Result<()> {
    setup.before(&commands::RESTART, 1000, |app, call| {
        app.state::<Restarts>().0.borrow_mut().push(call.args.argv.clone());
        commands::shutdown(app, true)?;
        call.result = Some(());
        Ok(())
    });
    setup.before_async(&kernel::MESSAGE, 0, |app, call| {
        Box::pin(async move { ui::write(app, &format!("reply {}", call.args)) })
    });
    let all: [(&'static str, Handler); 4] = [
        ("model", model),
        ("verbosity", verbosity),
        ("title", title),
        ("ping", ping),
    ];
    for (name, run) in all {
        waja_core::commands::register(
            setup,
            Command {
                name,
                description: "A test command",
                run,
                aliases: &[],
                options: &[],
            },
        );
    }
    Ok(())
}

fn settings(value: Value) -> config::Settings {
    let Value::Object(settings) = value else {
        unreachable!("an object")
    };
    settings
}

fn living() -> T {
    start(Vec::new(), json!({}), Some(life))
}

/// Waja as the next process on the world of `t`, with `argv` and these input lines, run to its
/// end; its exit code.
fn process(t: T, argv: &[String], lines: &[&str]) -> (T, i32) {
    t.world.input.reopen();
    for line in lines {
        t.world.input.push(line);
    }
    t.world.input.close();
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let t = again(t, &TABLE, &argv, Vec::new());
    let code = run(async { timeout(LIMIT, kernel::run(&t.app, t.app.argv())).await.unwrap() });
    (t, code.expect("waja runs"))
}

fn strings(argv: &[&str]) -> Vec<String> {
    argv.iter().map(ToString::to_string).collect()
}

fn chat_folders(app: &App) -> Vec<PathBuf> {
    let mut found: Vec<_> = fs::read_dir(app.home().join("chats"))
        .map(|entries| entries.map(|entry| entry.unwrap().path()).collect())
        .unwrap_or_default();
    found.sort();
    found
}

fn json_file(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).expect("read")).expect("JSON")
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).expect("metadata").permissions().mode() & 0o777
}

fn lock_free(app: &App, id: &str) -> bool {
    FileLock::try_exclusive(&app.home().join("locks").join(format!("{id}.lock")))
        .unwrap()
        .is_some()
}

#[test]
fn launch_settings() {
    let t = living();
    let file = paths::personal(&t.app, None).join("config.json");
    let boot_error = |argv: &[&str]| {
        let mut boot = t.world.boot();
        boot.argv = strings(argv);
        match boot::boot(boot, &TABLE, None) {
            Err(error) => error.to_string(),
            Ok(_) => panic!("booted with {argv:?}"),
        }
    };
    for bad in ["[]", "{"] {
        assert!(boot_error(&["--isolated", &format!("--config={bad}")]).contains("--config"));
    }
    assert!(boot_error(&["--session=parent", "--isolated", "model"]).contains("running session"));
    let private = r#"--config={"model":"private"}"#;
    let (t, code) = process(t, &strings(&["--isolated", private, "resume", "missing"]), &[]);
    assert_eq!(code, 1);
    assert!(t.world.err.take().contains("No chat"));
    assert!(!t.app.home().join("chats").exists());
    assert!(
        !t.app.home().join("locks/missing.lock").exists(),
        "no lock for a chat that does not exist"
    );
    let temporary = r#"--config={"model":"temporary"}"#;
    let before = json_file(&file);
    let (t, _) = process(t, &strings(&[temporary, "model"]), &[]);
    assert_eq!(t.world.out.take(), "temporary\n");
    let (t, _) = process(t, &strings(&[temporary, "verbosity", "minimal"]), &[]);
    let mut expected = before.clone();
    expected["verbosity"] = json!("minimal");
    assert_eq!(json_file(&file), expected, "launch values are not saved");
    let normal = fs::read_to_string(&file).unwrap();
    let values = json!({"model": "private", "providers": {"test": {"key": "private"}}});
    let (t, code) = process(t, &strings(&["--isolated", &format!("--config={values}"), "new"]), &[]);
    assert_eq!(code, 0);
    let [folder] = chat_folders(&t.app).try_into().expect("one chat");
    let local = folder.join("config.json");
    assert_eq!(json_file(&local), values);
    let id = folder.file_name().unwrap().to_string_lossy().into_owned();
    t.world.out.take();
    let (t, _) = process(t, &strings(&["resume", &id, "model"]), &[]);
    assert_eq!(t.world.out.take(), "private\n");
    let (t, _) = process(t, &strings(&["resume", &id, "model", "changed"]), &[]);
    let mut changed = values.clone();
    changed["model"] = json!("changed");
    assert_eq!(json_file(&local), changed);
    assert_eq!(fs::read_to_string(&file).unwrap(), normal);
    assert_eq!(t.world.err.text(), "");
}

#[test]
fn new_and_clear_clone_only_the_isolated_layer() {
    let t = living();
    let isolated = r#"--config={"provider":"test","model":"private"}"#;
    let (t, _) = process(t, &strings(&["--isolated", isolated]), &["/model changed"]);
    let [folder] = chat_folders(&t.app).try_into().expect("one chat");
    let id = folder.file_name().unwrap().to_string_lossy().into_owned();
    let local = folder.join("config.json");
    fs::write(folder.join(".env"), "TEST_CHAT_ONLY=enabled\n").unwrap();
    fs::write(
        folder.join("messages.jsonl"),
        "{\"role\":\"user\",\"content\":\"original\"}\n",
    )
    .unwrap();
    let (t, _) = process(t, &strings(&["resume", &id]), &["/title Original", "/new"]);
    let second = restarts(&t.app);
    let (t, _) = process(t, &second[0], &["/title Second", "/clear"]);
    let third = restarts(&t.app);
    let (t, _) = process(t, &third[0], &["/title Third"]);
    let mut titled = std::collections::BTreeMap::new();
    for found in chat_folders(&t.app) {
        let meta = json_file(&found.join("meta.json"));
        titled.insert(meta["title"].as_str().unwrap().to_string(), found);
    }
    assert_eq!(titled.keys().collect::<Vec<_>>(), ["Original", "Second", "Third"]);
    assert_eq!(titled["Original"], folder);
    for name in ["Second", "Third"] {
        let new = &titled[name];
        let id = new.file_name().unwrap().to_string_lossy().into_owned();
        let argv = if name == "Second" { &second[0] } else { &third[0] };
        assert_eq!(*argv, strings(&["resume", &id]), "{name}");
        assert_eq!(
            config::read(&new.join("config.json")).unwrap(),
            config::read(&local).unwrap()
        );
        let variables = config::variables(new).unwrap();
        assert_eq!(
            variables.into_iter().collect::<Vec<_>>(),
            [("TEST_CHAT_ONLY".to_string(), "enabled".to_string())]
        );
        assert_eq!(mode(&new.join(".env")), 0o600);
        assert_eq!(mode(new), 0o700);
        assert!(!new.join("messages.jsonl").exists());
    }
    let third_id = titled["Third"].file_name().unwrap().to_string_lossy().into_owned();
    let (t, _) = process(t, &strings(&["resume", &third_id, "model", "other"]), &[]);
    let (t, _) = process(t, &[], &[&format!("/resume {id} model")]);
    let switch = restarts(&t.app);
    assert_eq!(switch, [strings(&["resume", &id, "model"])]);
    t.world.out.take();
    let (t, _) = process(t, &switch[0], &["/model"]);
    assert_eq!(t.world.out.text(), "changed\nchanged\n");
    assert!(!paths::personal(&t.app, None).join(".env").exists());
    assert_eq!(t.world.err.text(), "");
}

#[test]
fn clone_leaves_nothing_behind_when_it_fails() {
    let t = living();
    let source = t.app.home().join("chats/source");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join(".env"), "A=b\n").unwrap();
    assert!(chat::clone(&t.app, &source).is_err(), "config.json is needed");
    assert_eq!(chat_folders(&t.app), std::slice::from_ref(&source));
    fs::write(source.join("config.json"), "{}").unwrap();
    let id = chat::clone(&t.app, &source).unwrap();
    let new = chat::folder(&t.app, &id).unwrap();
    let mut names: Vec<String> = fs::read_dir(&new)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [".env", "config.json", "inputs.json", "meta.json", "scrollback.jsonl"]
    );
    assert_eq!(json_file(&new.join("meta.json"))["id"], id.as_str());
}

#[test]
fn layer_is_a_chat_of_its_own_when_isolated_or_configured() {
    let t = living();
    assert_eq!(chat::layer(&t.app, "abc"), None);
    assert_eq!(chat::layer(&t.app, "../x"), None);
    let folder = t.app.home().join("chats/abc");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("config.json"), "{}").unwrap();
    assert_eq!(chat::layer(&t.app, "abc"), Some(folder));
    let t = start_with(&TABLE, &["--isolated"], Vec::new(), json!({}), None);
    assert!(chat::isolated(&t.app));
    assert_eq!(chat::layer(&t.app, "new"), Some(t.app.home().join("chats/new")));
}

#[test]
fn resume_claims_the_chat_before_reading_history() {
    let t = living();
    chat::write(&t.app, &chat::fresh(&t.app, "shared"), &[], Some(&[])).unwrap();
    chat::load(&t.app, "shared", false).unwrap();
    let scrollback = chat::folder(&t.app, "shared").unwrap().join("scrollback.jsonl");
    fs::write(&scrollback, "{").unwrap();
    let other = beside(&t, &TABLE, &["resume", "shared"]);
    t.world.input.close();
    let code = run(async { timeout(LIMIT, kernel::run(&other, other.argv())).await.unwrap() });
    assert_eq!(code.unwrap(), 1);
    assert_eq!(
        t.world.err.take(),
        "Error: The chat shared is open in another session\n",
        "claimed before the files are read"
    );
    chat::end(&t.app).unwrap();
    fs::write(&scrollback, "").unwrap();
    let code = run(async { timeout(LIMIT, kernel::run(&other, other.argv())).await.unwrap() });
    assert_eq!(code.unwrap(), 0);
    assert_eq!(chat::meta(&other)["id"], "shared");
    assert_eq!(t.world.err.text(), "");
}

#[test]
fn refused_switch_leaves_the_running_chat_alone() {
    let t = living();
    let app = &t.app;
    chat::new(app, "").unwrap();
    chat::write(app, &chat::fresh(app, "target"), &[], Some(&[])).unwrap();
    let target = chat::folder(app, "target").unwrap();
    let current = chat::folder(app, "").unwrap();
    chat::record(app, "out", "here\n").unwrap();
    assert!(matches!(chat::change(app, "missing", ""), Err(Error::Lookup(_))));
    let other = beside(&t, &TABLE, &[]);
    chat::load(&other, "target", false).unwrap();
    match chat::change(app, "target", "") {
        Err(Error::Runtime(why)) => assert_eq!(why, "The chat target is open in another session"),
        Err(error) => panic!("another error: {error}"),
        Ok(()) => panic!("switched to a chat another session holds"),
    }
    chat::end(&other).unwrap();
    fs::write(target.join("config.json"), "{}").unwrap();
    let bad = [
        ("inputs.json", "[1]"),
        ("scrollback.jsonl", "{}"),
        ("meta.json", "{}"),
        (".env", "BAD=\0"),
        ("config.json", "[]"),
    ];
    for (name, text) in bad {
        let file = target.join(name);
        let original = fs::read_to_string(&file).unwrap_or_default();
        fs::write(&file, text).unwrap();
        assert!(chat::change(app, "target", "title wrong").is_err(), "{name}");
        fs::write(&file, original).unwrap();
    }
    assert!(restarts(app).is_empty());
    assert_eq!(chat::folder(app, "").unwrap(), current);
    assert!(!chat::saved(app));
    assert_eq!(chat::events(app), [event("out", "here\n")]);
    // no first command was set: the session starts without running one
    run(async { timeout(LIMIT, kernel::start(app)).await.unwrap().unwrap() });
    assert_eq!((t.world.out.text(), t.world.err.text()), (String::new(), String::new()));
    // the files as they are again: the switch goes ahead
    chat::change(app, "target", "title right").unwrap();
    assert_eq!(restarts(app), [strings(&["resume", "target", "title right"])]);
}

#[test]
fn chat_work_ends_on_clear_reload_and_exit() {
    for action in ["clear", "reload", "exit"] {
        let t = living();
        let app = &t.app;
        chat::new(app, "").unwrap();
        chat::save(app).unwrap();
        let id = chat::meta(app)["id"].as_str().unwrap().to_string();
        let aborted = Rc::new(Cell::new(false));
        run(async {
            timeout(LIMIT, kernel::start(app)).await.unwrap().unwrap();
            assert!(!lock_free(app, &id), "{action}");
            assert_eq!(app.env("WAJA_SESSION").as_deref(), Some(id.as_str()));
            let guard = Dropped(aborted.clone());
            chat::start(
                app,
                Box::pin(async move {
                    let _guard = guard;
                    std::future::pending::<()>().await;
                }),
            );
            yield_now().await;
            if action == "exit" {
                commands::shutdown(app, false).unwrap();
            } else {
                waja_core::commands::run(app, action).await.unwrap();
            }
            yield_now().await;
        });
        assert!(aborted.get(), "{action}");
        assert!(lock_comes_free(app, &id), "{action}");
        assert_eq!(app.env("WAJA_SESSION"), None, "{action}");
        let expected = match action {
            "clear" => vec![Vec::new()],
            "reload" => vec![strings(&["resume", &id])],
            _ => Vec::new(),
        };
        assert_eq!(restarts(app), expected, "{action}");
    }
}

#[test]
fn a_reload_of_an_isolated_chat_stays_isolated() {
    let t = start_with(&TABLE, &["--isolated"], Vec::new(), json!({}), Some(life));
    let code = run(async { timeout(LIMIT, kernel::run(&t.app, strings(&["reload"]))).await.unwrap() });
    assert_eq!(code.unwrap(), 0);
    let id = chat::meta(&t.app)["id"].as_str().unwrap().to_string();
    assert!(chat::saved(&t.app), "an isolated chat is opened and saved at once");
    assert_eq!(restarts(&t.app), [strings(&["--isolated", "resume", &id])]);
}

#[test]
fn the_life_cycle_commands_are_described() {
    let t = living();
    let described = |name: &str| {
        let found = waja_core::commands::find(&t.app, name).unwrap().expect(name);
        (found.name, found.description)
    };
    assert_eq!(
        described("redraw"),
        ("redraw", "Clear the screen and draw the chat again")
    );
    assert_eq!(described("clear"), ("clear", "Clear the screen and start a new chat"));
    assert_eq!(described("new"), ("clear", "Clear the screen and start a new chat"));
    assert_eq!(
        described("resume"),
        (
            "resume",
            "Continue a saved chat: resume, or resume <id> [command to run in it]"
        )
    );
    run(async { waja_core::commands::run(&t.app, "resume").await.unwrap() });
    assert_eq!(t.world.out.text(), "No saved chats\n");
}

#[test]
fn resuming_replays_the_scrollback_plainly() {
    let t = start_with(&TABLE, &["resume", "old"], Vec::new(), json!({}), None);
    let events = [event("in", "hi"), event("out", "hello\n")];
    chat::write(&t.app, &chat::fresh(&t.app, "old"), &strings(&["hi"]), Some(&events)).unwrap();
    let file = chat::folder(&t.app, "old").unwrap().join("scrollback.jsonl");
    let lines = chat::lines(&file).unwrap();
    t.world.input.set_tty(true);
    t.world.out.set_tty(true);
    t.world.input.close();
    let code = run(async { timeout(LIMIT, kernel::run(&t.app, t.app.argv())).await.unwrap() });
    assert_eq!(code.unwrap(), 0);
    let header = header_events(&t.app);
    let shown: String = header_lines(&t.app).concat();
    assert_eq!(
        t.world.out.text(),
        format!("> hi\nhello\n{shown}{}", input::PROMPT_TEXT)
    );
    let expected: Vec<Event> = events.iter().cloned().chain(header).collect();
    assert_eq!(
        chat::events(&t.app),
        expected,
        "what was replayed is not recorded twice"
    );
    let written: Vec<String> = lines.iter().cloned().chain(as_lines(&expected[2..])).collect();
    assert_eq!(chat::lines(&file).unwrap(), written);
}

/// A terminal session in which a message and a command were entered, the chat saved.
fn recorded() -> T {
    recorded_with(recorded_life)
}

/// `life`, with turns that never reach the agent: the original's tests mock `agent.work`.
fn recorded_life(setup: &mut Setup) -> Result<()> {
    life(setup)?;
    crate::agent::without_model(setup)
}

fn recorded_with(extra: fn(&mut Setup) -> Result<()>) -> T {
    let t = start(Vec::new(), json!({}), Some(extra));
    t.world.input.set_tty(true);
    t.world.out.set_tty(true);
    let app = &t.app;
    run(async {
        timeout(LIMIT, kernel::start(app)).await.unwrap().unwrap();
        t.world.input.push("hi");
        let line = timeout(LIMIT, ui::read(app)).await.unwrap().unwrap().unwrap();
        kernel::answer(app, &line, false).await.unwrap();
        timeout(LIMIT, kernel::turn(app).unwrap().wait()).await.unwrap();
        t.world.input.push("/ping x");
        let line = timeout(LIMIT, ui::read(app)).await.unwrap().unwrap().unwrap();
        kernel::attempt(app, &line).await.unwrap();
    });
    t
}

/// The header of the session, then what was entered and written.
fn recorded_events(app: &App) -> Vec<Event> {
    let mut events = header_events(app);
    events.extend([
        event("in", "hi"),
        event("out", "reply hi\n"),
        event("in", "/ping x"),
        event("out", "pong x\n"),
    ]);
    events
}

fn header_events(app: &App) -> Vec<Event> {
    header_lines(app).iter().map(|text| event("out", text)).collect()
}

fn as_lines(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .map(|event| json!({"kind": event.kind, "text": event.text}).to_string())
        .collect()
}

fn scrollback(app: &App) -> Vec<String> {
    chat::lines(&chat::folder(app, "").unwrap().join("scrollback.jsonl")).unwrap()
}

#[test]
fn a_terminal_session_records_what_was_entered_and_written() {
    let t = recorded();
    assert!(chat::saved(&t.app), "saved with the first message");
    assert_eq!(chat::events(&t.app), recorded_events(&t.app));
    assert_eq!(scrollback(&t.app), as_lines(&recorded_events(&t.app)));
    assert_eq!(input::history(&t.app), ["hi", "/ping x"]);
}

/// A turn that answers once the next prompt is open: after a pause, with `> quoted` for a
/// message `quote` (a markdown quote), else with `reply <message>`.
fn slow_turns(setup: &mut Setup) -> Result<()> {
    setup.before_async(&kernel::MESSAGE, 0, |app, call| {
        Box::pin(async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let reply = if call.args == "quote" {
                "> quoted".to_string()
            } else {
                format!("reply {}", call.args)
            };
            ui::write(app, &reply)
        })
    });
    crate::agent::without_model(setup)
}

#[test]
fn an_answer_written_while_the_next_prompt_is_open_is_recorded_without_it() {
    let t = start(Vec::new(), json!({}), Some(slow_turns));
    t.world.input.set_tty(true);
    t.world.out.set_tty(true);
    let app = &t.app;
    run_paused(async {
        kernel::start(app).await.unwrap();
        let mut reading = {
            let app = app.clone();
            tokio::task::spawn_local(async move { ui::read(&app).await })
        };
        for message in ["hi", "quote"] {
            t.world.input.push(message);
            let line = reading.await.unwrap().unwrap().unwrap();
            kernel::answer(app, &line, false).await.unwrap();
            let next = app.clone();
            reading = tokio::task::spawn_local(async move { ui::read(&next).await }); // the prompt is open
            yield_now().await;
            assert!(kernel::busy(app), "the turn still answers");
            timeout(LIMIT, kernel::turn(app).unwrap().wait()).await.unwrap();
        }
        t.world.input.close();
        assert_eq!(reading.await.unwrap().unwrap(), None);
    });
    let mut events = header_events(app);
    events.extend([
        event("in", "hi"),
        event("out", "reply hi\n"),
        event("in", "quote"),
        event("out", "> quoted\n"),
    ]);
    assert_eq!(chat::events(app), events);
    assert_eq!(scrollback(app), as_lines(&events));
    assert_eq!(
        t.world.out.text(),
        format!("{}> > reply hi\n> > quoted\n", header_lines(app).concat()),
        "the screen still shows the prompts"
    );
}

#[test]
fn redraw_draws_the_chat_again_and_records_nothing() {
    let t = recorded();
    let lines = scrollback(&t.app);
    t.world.out.take();
    run(async { waja_core::commands::run(&t.app, "/redraw").await.unwrap() });
    assert_eq!(
        t.world.out.text(),
        format!(
            "\x1b[2J\x1b[3J\x1b[H{}> hi\nreply hi\n> /ping x\npong x\n",
            header_lines(&t.app).concat()
        )
    );
    assert_eq!(chat::events(&t.app), recorded_events(&t.app));
    assert_eq!(scrollback(&t.app), lines);
}

#[test]
fn a_clear_adds_nothing_to_the_next_recorded_line() {
    let t = recorded();
    ui::clear(&t.app).unwrap();
    ui::write(&t.app, "after").unwrap();
    assert_eq!(chat::events(&t.app).last(), Some(&event("out", "after\n")));
    assert_eq!(chat::events(&t.app).len(), recorded_events(&t.app).len() + 1);
}

#[test]
fn farewell_says_how_to_resume_and_is_not_recorded() {
    let t = recorded();
    let id = chat::meta(&t.app)["id"].as_str().unwrap().to_string();
    t.world.out.take();
    commands::shutdown(&t.app, false).unwrap();
    assert_eq!(
        t.world.out.text(),
        format!(
            "To resume the conversation run:\n\x1b[1m{} resume {id}\x1b[0m\n",
            paths::command(&t.app)
        )
    );
    assert_eq!(chat::events(&t.app), recorded_events(&t.app));

    // none on a reload, and none where the output is not recorded
    let t = recorded();
    t.world.out.take();
    commands::shutdown(&t.app, true).unwrap();
    assert_eq!(t.world.out.text(), "");
    let t = living();
    chat::new(&t.app, "").unwrap();
    chat::save(&t.app).unwrap();
    commands::shutdown(&t.app, false).unwrap();
    assert_eq!(t.world.out.text(), "");
}

#[test]
fn the_output_is_recorded_once_however_often_a_session_starts() {
    let t = recorded();
    run(async { timeout(LIMIT, kernel::start(&t.app)).await.unwrap().unwrap() });
    let before = chat::events(&t.app).len();
    ui::write(&t.app, "once").unwrap();
    assert_eq!(chat::events(&t.app).len(), before + 1);
}

#[test]
fn cleanup_deletes_old_chats_but_not_one_open_elsewhere() {
    let t = living();
    let app = &t.app;
    let now = u64::try_from(app.now()).unwrap();
    let old = now - 40 * 86400;
    let mut ids = Vec::new();
    for _ in 0..2 {
        let id = written(app, &[], old, 0);
        let folder = chat::folder(app, &id).unwrap();
        fs::create_dir(folder.join("uploads")).unwrap();
        fs::write(folder.join("uploads/file"), "x").unwrap();
        for entry in fs::read_dir(&folder).unwrap() {
            touch(&entry.unwrap().path(), old, 0);
        }
        touch(&folder, old, 0);
        ids.push(id);
    }
    let other = beside(&t, &TABLE, &[]);
    session::claim(&other, &ids[1], false).unwrap();
    session::claim(app, &ids[0], true).unwrap(); // a lock file that nobody holds
    commands::cleanup(app, 15).unwrap();
    assert_eq!(t.world.out.text(), "Chats deleted: 1\n");
    assert!(!chat::folder(app, &ids[0]).unwrap().exists());
    assert!(chat::folder(app, &ids[1]).unwrap().exists());
}

#[test]
fn recording_goes_on_after_a_clear_that_failed() {
    fn failing_clear(setup: &mut Setup) -> Result<()> {
        recorded_life(setup)?;
        setup.before(&ui::CLEAR, 0, |_, _| Err(Error::Runtime("no screen".into())));
        Ok(())
    }
    let t = recorded_with(failing_clear);
    assert!(ui::clear(&t.app).is_err());
    ui::write(&t.app, "after").unwrap();
    assert_eq!(chat::events(&t.app).last(), Some(&event("out", "after\n")));
}

#[test]
fn a_chat_that_does_not_exist_gets_no_lock_file() {
    let t = living();
    let app = &t.app;
    assert!(matches!(chat::change(app, "missing", ""), Err(Error::Lookup(_))));
    match run(async { waja_core::commands::run(app, "resume missing").await }) {
        Err(Error::Lookup(why)) => assert_eq!(why, "No chat with the id 'missing'"),
        Err(other) => panic!("another error: {other}"),
        Ok(()) => panic!("resumed a missing chat"),
    }
    assert!(!app.home().join("locks").exists(), "no lock and no locks folder");
    assert!(restarts(app).is_empty());
}

#[test]
fn a_claimed_chat_has_a_private_lock() {
    let t = living();
    chat::write(&t.app, &chat::fresh(&t.app, "mine"), &[], Some(&[])).unwrap();
    chat::load(&t.app, "mine", false).unwrap();
    let locks = t.app.home().join("locks");
    assert_eq!(mode(&locks), 0o700);
    assert_eq!(mode(&locks.join("mine.lock")), 0o600);
    // a locks folder that exists keeps its mode
    let t = living();
    let locks = t.app.home().join("locks");
    fs::create_dir_all(&locks).unwrap();
    fs::set_permissions(&locks, fs::Permissions::from_mode(0o755)).unwrap();
    session::claim(&t.app, "other", false).unwrap();
    assert_eq!(mode(&locks), 0o755);
    assert_eq!(mode(&locks.join("other.lock")), 0o600);
}
