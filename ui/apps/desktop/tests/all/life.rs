//! From the start of the app to its end: what it keeps, how it grows into its window and back, how it
//! ends, and what it writes down about that.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use rune::{AppSpec, Env, Runtime};
use serde_json::{Value, json};
use waja_app::chat::From;
use waja_app::port::{Incoming, Secret};
use waja_app::shell::{Action, Background, Event, Leave, Page, Settings, Shell};
use waja_app::views::island::{self, FADES, FOLDS, IslandScreen, OPENS, Rect, grow};
use waja_app::views::island_scenes;
use waja_app::views::unfit::Unfit;
use waja_app::views::window::TeamView;
use waja_app::{look, words};
use waja_desktop::desk::{Desk, Do};
use waja_desktop::keep::{self, Kept};
use waja_desktop::log::{self, Log};
use waja_desktop::overlay::{self, Away, Files};
use waja_desktop::path::program;
use waja_desktop::process::{Processes, check};
use waja_desktop::screen::{Place, Screen, frame};
use waja_desktop::tray;
use waja_protocol::PermissionMode;
use waja_protocol::decode_from;
use waja_protocol::keeper::KeeperSettings;

use crate::overlay::{ISLAND, Seen, WINDOW, key, play};
use crate::{Folder, alive, pairs};

// ---- growing ----

const NOTCH: Rect = [645.0, 0.0, 179.0, 32.0];
const FRAME: Rect = [165.0, 100.0, 1140.0, 780.0];

#[test]
fn growing_starts_at_the_island_and_ends_at_the_window() {
    let (width, height) = (1470.0, 956.0);
    for (from, to) in [(NOTCH, FRAME), (FRAME, NOTCH), ([0.1, 0.2, 0.3, 0.7], FRAME)] {
        assert_eq!(grow(from, to, 0.0), from);
        assert_eq!(grow(from, to, 1.0), to);
        assert_eq!((grow(from, to, -1.0), grow(from, to, 7.0)), (from, to), "never beyond");
        let mut before = from;
        for step in 1..=100 {
            let now = grow(from, to, step as f32 / 100.0);
            let [x, y, w, h] = now;
            assert!(x >= -0.01 && y >= -0.01, "{now:?}");
            assert!(x + w <= width + 0.01 && y + h <= height + 0.01, "{now:?}");
            // each edge goes one way
            for n in 0..4 {
                assert!((now[n] - before[n]) * (to[n] - from[n]) >= 0.0, "{before:?} {now:?}");
            }
            before = now;
        }
    }
}

/// The island in a window of the size of the screen, as it is while it grows.
struct Shape {
    island: Runtime<IslandScreen>,
    told: Arc<Mutex<Vec<String>>>,
}

impl Shape {
    fn new(still: bool) -> Shape {
        let told = Arc::new(Mutex::new(vec![]));
        let tell = told.clone();
        let screen = IslandScreen::new(
            (179.0, 32.0),
            true,
            Box::new(move |what| {
                tell.lock().unwrap().push(format!("{what:?}"));
            }),
        );
        let spec = AppSpec {
            fonts: look::FONTS,
            families: look::FAMILIES,
            poll: Some(island::poll),
            ..AppSpec::without_init("island", (1470.0, 956.0), island::view)
        };
        let mut island = spec
            .with_state(screen)
            .headless_runtime((1470.0, 956.0), Env::new(false, 2.0));
        island.set_system_reduced_motion(still);
        island.frame(0.0);
        Shape { island, told }
    }

    fn told(&self) -> Vec<String> {
        std::mem::take(&mut self.told.lock().unwrap())
    }

    /// Draws a frame and brings it to the screen.
    fn presents(&mut self, seconds: f64) {
        self.island.frame(seconds);
        let screen = self.island.core_mut();
        for id in screen.take_after_presented() {
            screen.answer_after_presented(id, rune::PresentedOutcome::Presented(None));
        }
        self.island.frame(0.0);
    }

    /// Where the shape is, if there is one, and how much of it is seen.
    fn at(&self) -> Option<(Rect, f32)> {
        self.island.state.grown()
    }
}

#[test]
fn the_shape_grows_to_the_window_and_goes_when_that_has_come() {
    let mut s = Shape::new(false);
    assert_eq!(s.at(), None);
    s.island.update(|s, tx| s.opens(FRAME, 1470.0, tx));
    s.island.frame(0.0);
    let Some((start, seen)) = s.at() else {
        panic!("it grows")
    };
    assert_eq!((start, seen), (NOTCH_IN_THE_MIDDLE, 1.0));
    s.island.frame(OPENS / 2.0);
    let Some((half, _)) = s.at() else { panic!("it grows") };
    assert!(
        half[2] > start[2] && half[2] < FRAME[2] && half[3] < FRAME[3],
        "{half:?}"
    );
    let mark = s
        .island
        .elements()
        .into_iter()
        .find(|el| el.key.as_deref() == Some("launch-mark"))
        .expect("Waja mark");
    for i in 0..2 {
        let centre = |rect: Rect| rect[i] + rect[i + 2] / 2.;
        assert!((centre(mark.rect) - centre(half)).abs() <= 1.);
    }
    assert!(s.told().is_empty(), "the window does not come before it is there");
    s.island.frame(OPENS / 2.0 + 0.01);
    assert_eq!(s.at(), Some((FRAME, 1.0)));
    assert_eq!(s.told(), ["Grown"]);
    s.island.frame(0.2);
    assert_eq!(s.at(), Some((FRAME, 1.0)), "it stays until the window is seen");
    s.island.update(|s, _| s.uncover());
    s.island.frame(0.01);
    s.island.frame(0.06);
    let Some((at, seen)) = s.at() else { panic!("it fades") };
    assert!(at == FRAME && seen > 0.0 && seen < 1.0, "{at:?} {seen}");
    s.island.frame(0.5);
    s.island.frame(0.01);
    assert_eq!(s.at(), None);
    assert_eq!(s.told(), ["Settled"]);
}

const NOTCH_IN_THE_MIDDLE: Rect = [645.5, 0.0, 179.0, 32.0];

/// A window that does not come must not leave a black shape over the whole screen.
#[test]
fn the_shape_goes_also_when_no_window_comes() {
    let mut s = Shape::new(false);
    s.island.update(|s, tx| s.opens(FRAME, 1470.0, tx));
    for _ in 0..40 {
        s.island.frame(0.1);
    }
    assert_eq!(s.at(), None);
    assert_eq!(s.told(), ["Grown", "Settled"]);
}

#[test]
fn the_shape_covers_the_window_before_it_folds() {
    let mut s = Shape::new(false);
    s.island.update(|s, tx| s.folds(FRAME, 1470.0, tx));
    s.island.frame(0.0);
    assert_eq!(s.at(), Some((FRAME, 1.0)));
    assert!(s.told().is_empty(), "the window stays until the shape is over it");
    s.presents(0.0);
    assert_eq!(s.told(), ["Covered"]);
    s.island.frame(FOLDS / 2.0);
    let Some((half, _)) = s.at() else { panic!("it folds") };
    assert!(half[2] < FRAME[2] && half[2] > 179.0, "{half:?}");
    s.island.frame(FOLDS);
    s.island.frame(0.01);
    assert_eq!(s.at(), None);
    assert_eq!(s.told(), ["Settled"]);
}

/// While the display sleeps nothing comes to the screen, and the window closes all the same.
#[test]
fn a_shape_that_nobody_sees_still_closes_the_window() {
    let mut s = Shape::new(false);
    s.island.update(|s, tx| s.folds(FRAME, 1470.0, tx));
    for _ in 0..20 {
        s.island.frame(0.1);
    }
    assert_eq!(s.told(), ["Covered", "Settled"]);
    assert_eq!(s.at(), None);
}

/// Its buttons are there only when the shape is gone, and the first press on one counts.
#[test]
fn a_question_that_came_meanwhile_is_answered_by_the_first_press() {
    let mut s = Shape::new(false);
    s.island.update(|s, tx| s.opens(FRAME, 1470.0, tx));
    s.presents(0.1);
    s.island.update(|s, tx| s.show(island_scenes::ask_short(), tx));
    while s.at().is_some() {
        s.presents(0.05);
    }
    for _ in 0..40 {
        s.presents(0.05);
    }
    s.told();
    let button = s.island.find_by_role("button", words::ALLOW_ONCE).expect("it is there");
    let [x, y, w, h] = button.rect;
    s.island.pointer_move(x + w / 2.0, y + h / 2.0);
    s.island.pointer_down(x + w / 2.0, y + h / 2.0);
    s.island.pointer_up(x + w / 2.0, y + h / 2.0);
    s.presents(0.05);
    let told = s.told();
    assert!(told.iter().any(|told| told.contains("Answer")), "{told:?}");
}

#[test]
fn with_reduce_motion_nothing_moves_and_it_fades() {
    let mut s = Shape::new(true);
    s.island.update(|s, tx| s.opens(FRAME, 1470.0, tx));
    s.island.frame(0.0);
    assert_eq!(s.at(), Some((FRAME, 0.0)));
    assert!(
        !s.island
            .elements()
            .iter()
            .any(|el| el.key.as_deref() == Some("launch-mark"))
    );
    s.island.frame(FADES / 2.0);
    let Some((at, seen)) = s.at() else {
        panic!("it fades in")
    };
    assert!(at == FRAME && seen > 0.2 && seen < 0.8, "{at:?} {seen}");
    s.island.frame(FADES / 2.0 + 0.01);
    assert_eq!(s.told(), ["Grown"]);
    let mut s = Shape::new(true);
    s.island.update(|s, tx| s.folds(FRAME, 1470.0, tx));
    s.island.frame(0.0);
    s.island.frame(0.31);
    s.told();
    s.island.frame(0.0);
    s.island.frame(FADES / 2.0);
    let Some((at, seen)) = s.at() else {
        panic!("it fades out")
    };
    assert!(at == FRAME && seen > 0.2 && seen < 0.8, "{at:?} {seen}");
}

// ---- where the window is ----

fn screen(display: u32, x: f64, main: bool) -> Screen {
    Screen {
        display,
        bounds: [x, 0.0, 1470.0, 956.0],
        work: [x, 33.0, 1470.0, 860.0],
        main,
        notch: None,
    }
}

#[test]
fn the_first_window_fills_the_work_area_and_then_remembers_its_frame() {
    let screens = [screen(1, 0.0, true), screen(2, 1470.0, false)];
    let at = Place {
        display: 1,
        center_x: 735.0,
        notch: None,
    };
    assert_eq!(frame(None, &screens, &at), screens[0].work);
    for kept in [[40.0, 60.0, 900.0, 600.0], [1600.0, 100.0, 1140.0, 780.0]] {
        assert_eq!(frame(Some(kept), &screens, &at), kept, "also on the other screen");
    }
    // the other screen is gone: its size stays
    let [x, y, w, h] = frame(Some([1600.0, 100.0, 900.0, 600.0]), &screens[..1], &at);
    assert_eq!((w, h), (900.0, 600.0));
    assert!(x >= 0.0 && x + w <= 1470.0 && y >= 33.0 && y + h <= 893.0);
    // a bar that nobody can take hold of
    let [_, y, ..] = frame(Some([40.0, 940.0, 900.0, 600.0]), &screens, &at);
    assert!((33.0..893.0).contains(&y));
    // neither too small nor larger than the screen
    let [.., w, h] = frame(Some([40.0, 60.0, 10.0, 10.0]), &screens, &at);
    assert!(w >= 720.0 && h >= 480.0);
    let [.., w, h] = frame(Some([0.0, 33.0, 9000.0, 9000.0]), &screens, &at);
    assert_eq!((w, h), (1470.0, 860.0));
}

// ---- the settings ----

fn kept(folder: &str) -> Kept {
    Kept {
        dark: None,
        sidebar: Default::default(),
        team: Default::default(),
        settings: Settings {
            language: waja_app::language::Language::Thai,
            folder: folder.into(),
            compact_at: None,
            efforts: Default::default(),
            background: Default::default(),
            every: true,
            allow_all_full_access: false,
            knows_apps: false,
            permissions: Default::default(),
            made: true,
        },
        places: [("custom".to_string(), "https://old.example".to_string())].into(),
        window: Some([40.0, 60.5, 900.0, 600.0]),
        unread: None,
    }
}

fn defaults() -> Kept {
    let settings = Settings {
        language: waja_app::language::Language::English,
        folder: "/home/me/Waja".into(),
        compact_at: None,
        efforts: Default::default(),
        background: Default::default(),
        every: false,
        allow_all_full_access: false,
        knows_apps: false,
        permissions: Default::default(),
        made: false,
    };
    settings.into()
}

#[test]
fn settings_come_back_as_they_were_kept() {
    let folder = Folder::new();
    let work = folder.file("งาน ของฉัน");
    std::fs::create_dir(&work).unwrap();
    let path = folder.file("Application Support/Waja/settings.json");
    let mut kept = kept(work.to_str().unwrap());
    assert_eq!(keep::read(&path, "/home/me/Waja").dark, None);
    for theme in [Some(false), Some(true), None] {
        kept.dark = theme;
        keep::write(&path, &kept).unwrap();
        assert_eq!(keep::read(&path, "/home/me/Waja").dark, theme);
    }
    for view in TeamView::ALL {
        kept.team = view;
        keep::write(&path, &kept).unwrap();
        assert_eq!(keep::read(&path, "/home/me/Waja").team, view);
    }
    kept.settings.compact_at = Some(72);
    kept.settings.knows_apps = true;
    kept.settings.efforts = [("litellm/agilis-1".to_string(), "high".to_string())].into();
    kept.settings.background = Background {
        leave: Leave::Keep,
        told: true,
        keeper: KeeperSettings {
            minutes: None,
            tokens: Some(2_500),
            awake: false,
        },
    };
    kept.sidebar.pins = vec!["chat-abc".into(), "project-/work/รายงาน".into()];
    kept.sidebar.projects = vec!["/work/Alpha".into(), "/other/Alpha".into()];
    kept.sidebar
        .chats
        .insert("/work/Alpha".into(), vec!["b".into(), "a".into()]);
    kept.sidebar.flat_chats = vec!["a".into(), "c".into(), "b".into()];
    kept.sidebar.rooms.insert("r1".into(), 7);
    kept.sidebar.flat = true;
    kept.sidebar.sort = waja_app::views::window::ChatSort::Manual;
    keep::write(&path, &kept).unwrap();
    assert_eq!(keep::read(&path, "/home/me/Waja"), kept);
    let mode = |path: &PathBuf| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&path), 0o600, "only for the user");
    // again, over the first one, and nothing is left beside it
    let other = Kept { window: None, ..kept };
    keep::write(&path, &other).unwrap();
    assert_eq!(keep::read(&path, "/home/me/Waja"), other);
    let names = std::fs::read_dir(path.parent().unwrap()).unwrap();
    assert_eq!(names.count(), 1);
    assert_eq!(mode(&path), 0o600);
}

#[test]
fn an_older_settings_file_asks() {
    let folder = Folder::new();
    let path = folder.file("settings.json");
    let read = |text: &str| {
        std::fs::write(&path, text).unwrap();
        keep::read(&path, "/home/me/Waja").settings.background
    };
    let first = Background::default();
    assert_eq!((first.leave, first.told), (Leave::Ask, false));
    assert_eq!(
        (first.keeper.minutes, first.keeper.tokens, first.keeper.awake),
        (Some(60), Some(1_000_000), true)
    );
    assert_eq!(read(r#"{"folder":"/x","language":"th"}"#), first);
    // no ceiling is what the user has to have chosen
    for wrong in ["0", "-1", "1.5", "\"60\"", "{}"] {
        let read = read(&format!(
            r#"{{"background":{{"leave":7,"minutes":{wrong},"tokens":{wrong}}}}}"#
        ));
        assert_eq!(read, first, "{wrong}");
    }
    let none = read(r#"{"background":{"leave":"stop","minutes":null}}"#);
    assert_eq!((none.leave, none.keeper.minutes), (Leave::Stop, None));
    assert_eq!(none.keeper.tokens, Some(1_000_000));
}

#[test]
fn compact_threshold_accepts_only_whole_percentages() {
    let folder = Folder::new();
    let path = folder.file("settings.json");
    for (value, expected) in [
        ("0", None),
        ("1", Some(1)),
        ("100", Some(100)),
        ("101", None),
        ("1.5", None),
        ("null", None),
    ] {
        std::fs::write(&path, format!(r#"{{"compactAt":{value}}}"#)).unwrap();
        assert_eq!(keep::read(&path, "/home/me/Waja").settings.compact_at, expected);
    }
}

#[test]
fn only_efforts_that_can_be_chosen_are_read() {
    let folder = Folder::new();
    let path = folder.file("settings.json");
    let text = r#"{"efforts":{"litellm/agilis-1":"high","x/a":"huge","x/b":3,"x/c":null}}"#;
    std::fs::write(&path, text).unwrap();
    let read = keep::read(&path, "/home/me/Waja").settings.efforts;
    assert_eq!(read, [("litellm/agilis-1".to_string(), "high".to_string())].into());
    std::fs::write(&path, r#"{"efforts":["high"]}"#).unwrap();
    assert!(keep::read(&path, "/home/me/Waja").settings.efforts.is_empty());
}

#[test]
fn broken_settings_are_defaults() {
    let folder = Folder::new();
    let path = folder.file("settings.json");
    assert_eq!(keep::read(&path, "/home/me/Waja"), defaults(), "there is none yet");
    for text in [
        "",
        "{",
        "[]",
        "7",
        "null",
        "\u{0}",
        r#"{"folder":"/x""#,
        r#"{"folder":7,"every":"yes","made":1}"#,
    ] {
        std::fs::write(&path, text).unwrap();
        assert_eq!(keep::read(&path, "/home/me/Waja"), defaults(), "{text:?}");
        assert_eq!(folder.read("settings.json"), text, "it is left as it is");
    }
    std::fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
    assert_eq!(keep::read(&path, "/home/me/Waja"), defaults());
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert_eq!(keep::read(&path, "/home/me/Waja"), defaults());
}

/// One comma too many, as anybody writes it once.
const TYPO: &str = r#"{
  "defaultMode": "default",
  "permissions": {
    "deny": ["Bash(rm *)", "Read(~/private/**)"],
  }
}"#;

/// What stands in the file of the settings as an app that begins finds it, and moves its window.
fn moves_a_window(path: &std::path::Path) -> Kept {
    let mut kept = keep::open(path, "/test");
    kept.window = Some([1., 2., 800., 600.]);
    let _ = keep::write(path, &kept);
    kept
}

#[test]
fn settings_that_cannot_be_read_have_every_step_asked_and_are_not_lost() {
    for text in [TYPO, "[]", "{", r#"{"permissions": ["Bash(rm *)"]}"#, "\u{feff}{}"] {
        let folder = Folder::new();
        let path = folder.file("settings.json");
        std::fs::write(&path, text).unwrap();
        let kept = moves_a_window(&path);
        let (mode, aside) = (PermissionMode::Manual, "settings-unread.json");
        assert_eq!(
            (kept.settings.every, kept.settings.permissions.mode),
            (true, mode),
            "{text}"
        );
        assert_eq!(folder.read(aside), text);
        let unread = kept.unread.unwrap();
        assert!(unread.file.ends_with(aside) && !unread.stays, "{unread:?}");
        // the next start still asks for every step, and still tells of it
        let again = moves_a_window(&path);
        assert_eq!(
            (again.settings.every, again.settings.permissions.mode),
            (true, mode),
            "{text}"
        );
        assert_eq!(again.unread, Some(unread));
        std::fs::remove_file(folder.file(aside)).unwrap();
        assert_eq!(keep::open(&path, "/test").unread, None);
        // another one does not take the place of the first
        std::fs::write(folder.file(aside), "the first").unwrap();
        std::fs::write(&path, text).unwrap();
        assert!(
            keep::open(&path, "/test")
                .unread
                .unwrap()
                .file
                .ends_with("settings-unread-2.json")
        );
        assert_eq!(folder.read(aside), "the first");
    }
}

#[test]
fn rules_that_are_not_understood_are_still_there_after_the_app_wrote() {
    let odd = json!({"action": "shell", "resource": "rm *", "effect": "denny"});
    for lists in [
        json!({"deny": "Bash(rm *)"}),
        json!({"ask": ["Bash(rm *)", 5]}),
        json!({"rules": [odd]}),
    ] {
        let folder = Folder::new();
        let path = folder.file("settings.json");
        let text = json!({"defaultMode": "acceptEdits", "permissions": lists}).to_string();
        std::fs::write(&path, &text).unwrap();
        let kept = moves_a_window(&path);
        assert_eq!(folder.read("settings-unread.json"), text);
        // all else counts, and what cannot be read denies
        let permissions = &kept.settings.permissions;
        assert_eq!(
            (kept.settings.every, permissions.mode),
            (false, PermissionMode::AcceptEdits)
        );
        assert!(
            permissions.deny.contains(&"*".into()) || !permissions.rules.is_empty(),
            "{permissions:?}"
        );
        moves_a_window(&path);
        assert!(!folder.file("settings-unread-2.json").exists(), "it is laid aside once");
    }
}

#[test]
fn settings_that_can_be_read_are_not_laid_aside() {
    let folder = Folder::new();
    let path = folder.file("settings.json");
    assert_eq!(keep::open(&path, "/home/me/Waja"), defaults(), "there is none yet");
    let rule = json!({"action": "shell", "resource": "rm *", "effect": "deny"});
    for text in [
        String::new(),
        " \n".into(),
        r#"{"folder":7,"every":"yes","made":1}"#.into(),
        json!({"permissions": {"ask": [], "deny": ["Bash(rm *)", "no rule at all"], "rules": [rule], "more": 1}})
            .to_string(),
    ] {
        std::fs::write(&path, &text).unwrap();
        assert_eq!(keep::open(&path, "/test"), keep::read(&path, "/test"), "{text}");
        assert_eq!(folder.read("settings.json"), text);
        assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 1, "{text}");
    }
}

#[test]
fn settings_that_can_neither_be_read_nor_copied_are_not_written_over() {
    let folder = Folder::new();
    let path = folder.file("settings.json");
    std::fs::create_dir(&path).unwrap();
    let kept = moves_a_window(&path);
    let unread = kept.unread.clone().unwrap();
    assert!(kept.settings.every && unread.stays && unread.file.ends_with("settings.json"));
    assert!(path.is_dir() && keep::write(&path, &kept).is_err());
    assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 1);
}

#[test]
fn what_is_not_known_in_the_settings_does_no_harm() {
    let folder = Folder::new();
    let path = folder.file("settings.json");
    let work = folder.0.display();
    let text =
        |window: &str| format!(r#"{{"folder":"{work}","made":true,"every":true,"voice":{{"a":1}},"window":{window}}}"#);
    let read = |window: &str| {
        std::fs::write(&path, text(window)).unwrap();
        keep::read(&path, "/home/me/Waja")
    };
    let good = read(r#"{"x":1,"y":2,"width":900,"height":600,"more":true}"#);
    assert_eq!(good.settings.folder, work.to_string());
    assert!(good.settings.made && good.settings.every);
    assert_eq!(good.window, Some([1.0, 2.0, 900.0, 600.0]));
    for window in ["7", r#"{"x":1}"#, r#"{"x":1,"y":2,"width":"a","height":3}"#, "null"] {
        let kept = read(window);
        assert_eq!((kept.window, kept.settings.made), (None, true), "{window}");
    }
}

/// It may be on a disk that is not there any more. The user is asked again, and it is made again.
#[test]
fn a_folder_that_is_gone_is_confirmed_again() {
    let folder = Folder::new();
    let path = folder.file("settings.json");
    let gone = folder.file("gone").display().to_string();
    keep::write(&path, &kept(&gone)).unwrap();
    let read = keep::read(&path, "/home/me/Waja").settings;
    assert_eq!((read.folder, read.made, read.every), (gone, false, true));
}

// ---- the program waja ----

#[test]
fn another_version_of_waja_is_not_used() {
    let folder = Folder::new();
    let old = folder.script("old", "echo 'waja pipe 1'");
    assert_eq!(check(&old, crate::LIMIT), Err(Unfit::Files), "and not tried again");
    assert_eq!(check(&folder.file("missing"), crate::LIMIT), Err(Unfit::Files));
    let good = folder.script("good", "echo 'waja pipe 2'");
    assert_eq!(check(&good, crate::LIMIT), Ok(()));
    // the window says so, and there is no island, whatever is pressed
    let script = json!([
        { "t": 1.0, "shortcut": "alt+space" },
        { "t": 2.0, "window": WINDOW, "type": "key", "name": "a" },
    ]);
    let broken = |window: &str| {
        let app = overlay::app(defaults(), "/waja".into(), "/home/me".into(), clock());
        overlay::unfit(&app.handle(), Unfit::Files);
        play(window, app, &script, 3.0)
    };
    let lang = defaults().settings.language;
    let seen = broken(WINDOW);
    assert!(
        seen.words.contains(&lang.text(words::WAJA_BROKEN).to_string()),
        "{:?}",
        seen.words
    );
    assert!(
        !seen.keys.contains(&"message".to_string()),
        "nothing can be sent: {:?}",
        seen.keys
    );
    let seen = broken(ISLAND);
    assert!(
        !seen.words.contains(&lang.text(words::TELL_HINT).to_string()),
        "{:?}",
        seen.words
    );
    assert!(!seen.keys.contains(&"island".to_string()), "{:?}", seen.keys);
}

/// It may work the next time, so it can be tried again in the window, and then the island is there.
#[test]
fn an_app_that_did_not_start_is_started_again() {
    let app = overlay::app(defaults(), "/waja".into(), "/home/me".into(), clock());
    let (handle, tries) = (app.handle(), Arc::new(AtomicUsize::new(0)));
    let count = tries.clone();
    let start = move || match count.fetch_add(1, Ordering::SeqCst) {
        0 => overlay::unfit(&handle, Unfit::Start("too many open files".into())),
        _ => overlay::begin(&handle, Arc::new(waja_app::demo::Demo)),
    };
    overlay::start(&app.handle(), Box::new(start));
    let script = json!([
        { "t": 2.0, "window": WINDOW, "type": "tap", "key": "try-again" },
        { "t": 3.0, "shortcut": "alt+space" },
    ]);
    let seen = play(ISLAND, app, &script, 4.0);
    assert_eq!(tries.load(Ordering::SeqCst), 2);
    assert!(seen.keys.contains(&"island".to_string()), "{:?}", seen.keys);
}

/// Only who makes the app can name another program.
#[test]
fn a_named_program_is_for_debug_builds() {
    let folder = Folder::new();
    let app = folder.file("Waja.app/Contents/MacOS/Waja");
    let bundled = folder.file("Waja.app/Contents/Helpers/waja");
    assert_eq!(program(&app, None), bundled);
    let named = folder.file("mine/waja");
    let taken = program(&app, Some(named.clone()));
    assert_eq!(taken, if cfg!(debug_assertions) { named } else { bundled });
}

// ---- the end ----

/// The desk with programs that really run.
struct Real {
    shell: Shell,
    desk: Desk,
    events: mpsc::Receiver<Event>,
    began: Instant,
}

impl Real {
    fn new(program: PathBuf, folder: &Folder) -> Real {
        let (sent, events) = mpsc::channel();
        let settings = Settings {
            language: waja_app::language::Language::Thai,
            folder: folder.0.display().to_string(),
            compact_at: None,
            efforts: Default::default(),
            background: Default::default(),
            every: false,
            allow_all_full_access: false,
            knows_apps: false,
            permissions: Default::default(),
            made: true,
        };
        let mut real = Real {
            shell: Shell::new(settings, "/waja".into()),
            desk: Desk::new(Arc::new(move |event| drop(sent.send(event))), String::new()),
            events,
            began: Instant::now(),
        };
        let env = pairs(&[("PATH", "/usr/bin:/bin")]);
        let now = real.now();
        real.desk
            .begin(Arc::new(Processes::new(program, env)), &mut real.shell, now);
        real
    }

    fn now(&self) -> f64 {
        self.began.elapsed().as_secs_f64()
    }

    fn act(&mut self, action: Action) -> Vec<Do> {
        let now = self.now();
        self.desk.on(&mut self.shell, Event::User(action), now)
    }

    /// Lives as the app does, until `done`, and gives what was to be done.
    fn until(&mut self, mut done: impl FnMut(&Shell, &[Do]) -> bool) -> Vec<Do> {
        let mut all = vec![];
        while !done(&self.shell, &all) {
            assert!(self.began.elapsed() < crate::LIMIT, "it takes too long");
            if let Ok(event) = self.events.recv_timeout(Duration::from_millis(10)) {
                let now = self.now();
                all.extend(self.desk.on(&mut self.shell, event, now));
            }
            let now = self.now();
            all.extend(self.desk.due(&mut self.shell, now));
        }
        all
    }
}

/// Answers the questions of the app at its start, and is a chat that works.
const CHAT: &str = r#"
case "$1" in
query)
    case "$2" in
    setup) echo '{"setup":{"provider":"ollama","model":"m","url":"","key":"not_needed","ready":true}}' ;;
    chats) echo '{"chats":[]}' ;;
    esac
    exit ;;
esac
read -r line
echo '{"turn":{"why":"message"}}'
"#;

#[test]
fn quitting_ends_every_program_within_four_seconds() {
    let folder = Folder::new();
    // the second chat does not listen: neither to the end of its input nor to a signal it can refuse
    let chat = format!(
        r#"{CHAT}
if mkdir "$here/second" 2>/dev/null; then echo $$ > "$here/deaf"; trap '' TERM HUP INT; while :; do sleep 0.2; done; fi
while read -r line; do :; done"#
    );
    let waja = folder.script("waja", &chat);
    let mut real = Real::new(waja, &folder);
    real.until(|shell, _| shell.setup().is_some());
    for text in ["one", "two", "three"] {
        real.act(Action::NewChat {
            from: From::Window,
            cwd: None,
        });
        let slot = real.shell.shown();
        real.act(Action::Type {
            slot,
            text: text.into(),
        });
        real.act(Action::Send { from: From::Window });
    }
    let working = |shell: &Shell| shell.chats().iter().filter(|chat| chat.turn.is_some()).count();
    real.until(|shell, _| working(shell) == 3);
    let asked = real.act(Action::AskQuit);
    assert!(
        asked.contains(&Do::AskToQuit {
            working: 3,
            open: false,
            schedules: 0,
        }) && asked.contains(&Do::Window),
        "{asked:?}"
    );
    assert!(!asked.contains(&Do::Quit));
    let pids = folder.pids();
    let start = Instant::now();
    let mut all = real.act(Action::Quit);
    assert!(all.contains(&Do::Leave), "nothing is seen of it any more: {all:?}");
    all.extend(real.until(|_, all| all.contains(&Do::Quit)));
    let took = start.elapsed();
    assert!(took < Duration::from_secs(4), "{took:?}");
    let deaf = folder.read("deaf");
    assert!(pids.contains(&deaf.trim().to_string()));
    for pid in pids {
        assert!(!alive(&pid), "{pid} is gone");
    }
}

// ---- the log ----

#[test]
fn the_log_holds_kinds_and_times_only() {
    let folder = Folder::new();
    let path = folder.file("Logs/Waja.log");
    let settings = Settings {
        language: waja_app::language::Language::Thai,
        folder: "/home/ความลับ".into(),
        compact_at: None,
        efforts: Default::default(),
        background: Default::default(),
        every: false,
        allow_all_full_access: false,
        knows_apps: false,
        permissions: Default::default(),
        made: true,
    };
    let mut shell = Shell::new(settings, "/waja".into());
    let mut desk = Desk::new(Arc::new(|_| {}), "/home/ความลับ".into());
    desk.log(Log::new(path.clone()));
    let secret = "ความลับ";
    let user = [
        Action::TypeIsland { text: secret.into() },
        Action::Send { from: From::Island },
        Action::Type {
            slot: None,
            text: secret.into(),
        },
        Action::SetKey {
            provider: "litellm".into(),
            key: Secret::new("sk-Zq81-tiger".into()),
        },
        Action::SetProvider {
            name: "custom".into(),
            url: "http://tiger.example".into(),
        },
        Action::MoveProvider {
            name: "custom".into(),
            url: "http://tiger.example".into(),
            key: Some(Secret::new("sk-Zq82-tiger".into())),
        },
        Action::Rename {
            chat: "a1".into(),
            title: secret.into(),
        },
        Action::Trust {
            folder: "/home/ความลับ".into(),
            on: true,
        },
        Action::OpenLink {
            url: "https://tiger.example/".into(),
        },
        Action::Page(Page::Chat),
    ];
    let mut now = 0.0;
    for action in user {
        now += 1.0;
        desk.on(&mut shell, Event::User(action), now);
    }
    let ask = r#"{"ask":{"id":4,"step":1,"tool":"terminal","args":{"command":"rm ความลับ"},"cwd":"/w/tiger","reason":"change"}}"#;
    let lines = [
        r#"{"session":{"id":"tiger","protocol":2,"features":[]}}"#,
        r#"{"turn":{"why":"message"}}"#,
        ask,
        r#"{"assistant":{"text":"ความลับ"}}"#,
        r#"{"done":{}}"#,
    ];
    for line in lines {
        let what = Incoming::Message(decode_from(line).expect(line));
        desk.on(&mut shell, Event::Incoming { slot: 1, what }, now);
    }
    let gone = Incoming::Gone {
        said: Some(secret.into()),
    };
    desk.on(&mut shell, Event::Incoming { slot: 1, what: gone }, now);
    let result = Err(secret.to_string());
    desk.on(&mut shell, Event::Called { call: 1, result }, now);
    let text = folder.read("Logs/Waja.log");
    for word in ["ความลับ", "tiger", "rm", "/home", "/w", "a1", "litellm", "custom"] {
        assert!(!text.contains(word), "{word} in {text}");
    }
    for kind in ["send", "set key", "incoming ask", "incoming gone", "called: failed"] {
        assert!(text.lines().any(|line| line.ends_with(kind)), "{kind} in {text}");
    }
    let form = |line: &str| {
        let (time, kind) = line.split_at(24);
        time.ends_with('Z')
            && time.chars().all(|c| c.is_ascii_digit() || "-:.TZ".contains(c))
            && kind.chars().all(|c| c.is_ascii_lowercase() || " :".contains(c))
    };
    assert!(text.lines().all(form), "{text}");
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}

#[test]
fn the_time_is_told_in_the_usual_way() {
    for (seconds, told) in [
        (0, "1970-01-01T00:00:00.000Z"),
        (951_782_399, "2000-02-28T23:59:59.000Z"),
        (951_782_400, "2000-02-29T00:00:00.000Z"),
        (1_798_761_599, "2026-12-31T23:59:59.000Z"),
        (1_798_761_600, "2027-01-01T00:00:00.000Z"),
    ] {
        assert_eq!(log::time(UNIX_EPOCH + Duration::from_secs(seconds)), told);
    }
}

#[test]
fn the_log_begins_anew_before_it_is_too_large() {
    let folder = Folder::new();
    let path = folder.file("Waja.log");
    std::fs::write(&path, "x".repeat(1_000_000 - 40)).unwrap();
    let mut log = Log::new(path.clone());
    let size = || std::fs::metadata(&path).unwrap().len();
    log.say("started");
    assert!(size() > 999_900, "there was room for one line: {}", size());
    log.say("started");
    assert!(size() < 100, "{}", size());
    // one that nobody can write stops nothing
    Log::new(folder.file("Waja.log/below/a/file")).say("started");
}

// ---- the whole app ----

/// As in `overlay.rs`, it runs ahead of the script.
fn clock() -> overlay::Clock {
    let began = Instant::now();
    Box::new(move || began.elapsed().as_secs_f64() * 100.0)
}

/// The app with the demo, as it keeps its files in `folder`.
fn app(folder: &Folder, window: Option<[f64; 4]>) -> rune::App<waja_app::Screen> {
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
    let kept = Kept {
        window,
        ..settings.into()
    };
    app_with_settings(folder, kept)
}

fn app_with_settings(folder: &Folder, kept: Kept) -> rune::App<waja_app::Screen> {
    let app = overlay::app(kept, "/waja".into(), "/home/me".into(), clock());
    let files = Files {
        settings: folder.file("settings.json"),
        log: Log::new(folder.file("Waja.log")),
    };
    overlay::files(&app.handle(), files);
    overlay::begin(&app.handle(), Arc::new(waja_app::demo::Demo));
    app
}

/// Whether a window is seen, and where it is.
fn window(seen: &Seen, key: &str) -> (bool, Value) {
    let tree: Value = serde_json::from_str(&seen.tree).unwrap();
    let all = tree["windows"].as_array().unwrap().clone();
    let one = all.into_iter().find(|window| window["key"] == key).expect(key);
    (one["visible"] == true, one["frame"].clone())
}

#[test]
fn launching_opens_the_main_window_even_before_the_shell_is_ready() {
    for saved in [None, Some([50.0, 60.0, 920.0, 640.0])] {
        let mut kept = defaults();
        kept.window = saved;
        kept.settings.made = saved.is_some();
        let app = overlay::app(kept, "/waja".into(), "/home/me".into(), clock());
        overlay::launch(&app.handle());
        let seen = play(WINDOW, app, &json!([]), 2.0);
        let (visible, frame) = window(&seen, WINDOW);
        assert!(visible);
        if let Some(saved) = saved {
            assert_eq!(frame, json!(saved));
        }
    }
}

#[test]
fn the_window_opens_from_the_island_and_closes_into_it() {
    let folder = Folder::new();
    let place = [100.0, 50.0, 900.0, 600.0];
    let script = json!([
        { "t": 1.0, "shortcut": "alt+space" },
        { "t": 2.0, "window": ISLAND, "type": "tap", "key": "open-app" },
        { "t": 5.0, "window": WINDOW, "close_request": true },
        { "t": 7.0, "window": WINDOW, "reopen": true },
    ]);
    let at = |seconds: f64| play(ISLAND, app(&folder, Some(place)), &script, seconds);
    assert!(!window(&at(0.9), ISLAND).0);
    let before = at(1.9);
    assert!(window(&before, ISLAND).0);
    assert!(!window(&before, WINDOW).0);
    for seconds in [4.5, 9.0] {
        let open = at(seconds);
        assert_eq!(
            window(&open, WINDOW),
            (true, json!(place)),
            "where it was the last time"
        );
        assert!(!open.keys.contains(&"grows".to_string()), "and the shape is gone");
        assert!(!window(&open, ISLAND).0, "the idle overlay is hidden");
    }
    let closed = at(6.5);
    assert!(!window(&closed, WINDOW).0);
    assert!(!window(&closed, ISLAND).0);
    assert!(!closed.keys.contains(&"grows".to_string()));
}

#[test]
fn reopening_uses_the_screen_with_most_of_the_title_bar_in_global_points() {
    let built_in = screen(1, 0., true);
    let external = Screen {
        display: 2,
        bounds: [1470., 0., 1920., 1080.],
        work: [1470., 30., 1920., 1050.],
        main: false,
        notch: None,
    };
    let island = Place {
        display: 1,
        center_x: 735.,
        notch: None,
    };
    let spanning = [1350., 60., 1580., 940.];
    for screens in [
        [built_in.clone(), external.clone()],
        [external.clone(), built_in.clone()],
    ] {
        assert_eq!(frame(Some(spanning), &screens, &island), spanning);
    }
    let upper_left = Screen {
        bounds: [-1920., -1080., 1920., 1080.],
        work: [-1920., -1050., 1920., 1050.],
        ..external
    };
    let saved = [-1760., -980., 1530., 900.];
    assert_eq!(frame(Some(saved), &[built_in.clone(), upper_left], &island), saved);
    assert_eq!(frame(Some(saved), &[built_in], &island), [0., 33., 1470., 860.]);
}

/// What was set and where the window was is there the next time.
#[test]
fn the_app_keeps_what_is_new_and_nothing_else() {
    let folder = Folder::new();
    let script = json!([
        { "t": 1.0, "shortcut": "alt+space" },
        { "t": 2.0, "window": ISLAND, "type": "tap", "key": "open-app" },
        { "t": 5.0, "window": WINDOW, "close_request": true },
    ]);
    play(ISLAND, app(&folder, None), &json!([]), 1.0);
    assert!(!folder.file("settings.json").exists(), "nothing is new");
    play(ISLAND, app(&folder, None), &script, 6.5);
    let kept: Value = serde_json::from_str(&folder.read("settings.json")).unwrap();
    let names: Vec<&String> = kept.as_object().unwrap().keys().collect();
    assert_eq!(
        names,
        [
            "language",
            "folder",
            "every",
            "made",
            "defaultMode",
            "permissions",
            "window"
        ]
    );
    assert_eq!(kept["defaultMode"], "auto");
    assert_eq!(kept["permissions"], json!({}));
    assert_eq!(kept["language"], "th");
    assert!(kept["window"]["width"].as_f64().unwrap() >= 720.0, "{kept}");
    assert!(folder.read("Waja.log").lines().any(|line| line.ends_with(" page")));
}

/// Cmd+Q, the menus and the Dock all ask the app in this way.
#[test]
fn quitting_with_work_asks_in_the_window() {
    let folder = Folder::new();
    let works = [
        json!({ "t": 1.0, "shortcut": "alt+space" }),
        json!({ "t": 1.5, "window": ISLAND, "type": "type", "text": "ลบ build" }),
        key(2.0, "Enter"),
        json!({ "t": 4.0, "window": WINDOW, "quit_request": true }),
    ];
    let asks = words::at_work(1);
    let seen = |more: &[Value], at: f64| play(WINDOW, app(&folder, None), &json!([&works[..], more].concat()), at);
    let asked = seen(&[], 7.0);
    assert!(window(&asked, WINDOW).0, "the window comes with the question");
    assert!(asked.words.contains(&asks), "{:?}", asked.words);
    let tap = |t: f64, key: &str| json!({ "t": t, "window": WINDOW, "type": "tap", "key": key });
    let stays = seen(&[tap(7.0, "sure-not")], 8.5);
    assert!(!stays.words.contains(&asks), "{:?}", stays.words);
    assert!(window(&stays, WINDOW).0);
    let goes = seen(&[tap(7.0, "quit-now")], 7.5);
    assert!(
        !window(&goes, WINDOW).0 && !window(&goes, ISLAND).0,
        "nothing of it is seen"
    );
}

/// A message may have been sent while the app was still trying to start. The page that says why it did
/// not draws no question, and nothing runs behind it.
#[test]
fn an_app_that_could_not_start_quits_without_a_question() {
    let folder = Folder::new();
    let quits = json!([{ "t": 4.0, "window": WINDOW, "quit_request": true }]);
    let seen = |at: f64| {
        let app = app(&folder, None);
        app.handle().update(|s, tx| {
            let text = "ลบ build".into();
            s.on(Event::User(Action::TypeIsland { text }), tx);
            s.on(Event::User(Action::Send { from: From::Island }), tx);
        });
        overlay::unfit(&app.handle(), Unfit::Files);
        play(WINDOW, app, &quits, at)
    };
    assert!(window(&seen(3.5), WINDOW).0, "the page is there");
    assert!(!window(&seen(8.5), WINDOW).0, "and goes");
}

/// The panel may close and open again faster than the overlay goes and comes to lose the keyboard.
#[test]
fn a_keyboard_that_is_wanted_while_the_overlay_is_hidden_is_asked_for_again() {
    let mut away = Away::default();
    assert!(away.wants_keys(), "it is there and can ask");
    away.goes();
    assert!(!away.is_back(), "nobody wants it");
    away.goes();
    assert!(!away.wants_keys(), "nobody would hear it");
    assert!(away.is_back());
    assert!(away.wants_keys());
    assert!(!away.is_back(), "it was asked for");
    // it is given back once more before the overlay has come
    away.goes();
    away.wants_keys();
    away.goes();
    assert!(!away.is_back());
}

// ---- the menu bar ----

#[test]
fn the_tray_opens_the_window_and_quick_panel_and_quits() {
    let items: Vec<(String, String)> = tray::menu()
        .into_iter()
        .filter_map(|item| match item {
            rune::TrayItem::Action { id, label, .. } => Some((id, label)),
            _ => None,
        })
        .collect();
    let ids: Vec<&str> = items.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, [tray::OPEN, tray::PANEL, tray::QUIT]);
    assert_eq!(items[1].1, words::QUICK_PANEL);
    assert_eq!(items[2].1, words::QUIT);
    // the sign: something is drawn, with room around it, and the letter is left free
    let (side, pixels) = tray::sign();
    let solid = |x: usize, y: usize| pixels[(y * side + x) * 4 + 3] > 200;
    assert_eq!(pixels.len(), side * side * 4);
    assert!(solid(side / 8, side / 2) && !solid(0, 0) && !solid(side / 2, side / 4));
    assert!(
        solid(side / 7, side * 6 / 7) && !solid(side * 6 / 7, side * 6 / 7),
        "it hangs to the left"
    );
}

#[test]
fn language_defaults_to_english_and_round_trips_without_losing_settings() {
    use waja_app::language::Language;
    let folder = Folder::new();
    let path = folder.file("language.json");
    for json in [r#"{"every":true}"#, r#"{"every":true,"language":"unknown"}"#] {
        std::fs::write(&path, json).unwrap();
        let mut prefs = keep::read(&path, "/test");
        assert_eq!(prefs.settings.language, Language::English);
        for lang in [Language::Thai, Language::English] {
            prefs.settings.language = lang;
            keep::write(&path, &prefs).unwrap();
            let read = keep::read(&path, "/test");
            assert!(read.settings.every);
            assert_eq!(read, prefs);
        }
    }
}

#[test]
fn changing_desktop_language_updates_the_edit_menu() {
    use waja_app::language::Language;
    for language in [Language::English, Language::Thai, Language::English] {
        tray::apply_language(language);
        for label in [
            rune::Label::Cut,
            rune::Label::Copy,
            rune::Label::Paste,
            rune::Label::SelectAll,
        ] {
            let actual = rune::labels::label(label);
            assert_eq!(actual.is_ascii(), language.english(), "{actual}");
        }
    }
}

#[test]
fn permission_settings_persist_with_admin_restrictions() {
    use waja_protocol::PermissionMode;
    let folder = Folder::new();
    let path = folder.file("permissions.json");
    assert_eq!(
        keep::read(&path, "/test").settings.permissions.mode,
        PermissionMode::Auto
    );
    std::fs::write(&path,r#"{"defaultMode":"auto","permissions":{"disableAutoMode":"disable","disableBypassPermissionsMode":"disable","denyInsteadOfPrompting":true,"additionalDirectories":["/extra"]}}"#).unwrap();
    let prefs = keep::read(&path, "/test");
    assert_eq!(prefs.settings.permissions.mode, PermissionMode::Manual);
    assert!(!prefs.settings.permissions.enabled(PermissionMode::Bypass));
    keep::write(&path, &prefs).unwrap();
    assert_eq!(keep::read(&path, "/test"), prefs);
}

#[test]
fn rules_that_the_user_wrote_stay_in_the_settings_file() {
    let folder = Folder::new();
    let path = folder.file("permissions.json");
    let lists = json!({
        "ask": ["Bash(git push *)"],
        "deny": ["Bash(rm *)", "Read(.env)"],
        "rules": [{"action": "read", "resource": "secrets/**", "effect": "deny"}],
    });
    let own = |saved: &Value| ["ask", "deny", "rules"].map(|name| saved["permissions"][name].clone());
    std::fs::write(&path, json!({"defaultMode": "auto", "permissions": lists}).to_string()).unwrap();
    // as the app does it when anything is changed in its settings
    let mut prefs = keep::read(&path, "/test");
    prefs.settings.permissions.mode = waja_protocol::PermissionMode::Manual;
    keep::write(&path, &prefs).unwrap();
    let saved: Value = serde_json::from_str(&folder.read("permissions.json")).unwrap();
    assert_eq!(saved["defaultMode"], "default");
    assert_eq!(own(&saved), own(&json!({"permissions": lists})));
    assert_eq!(keep::read(&path, "/test"), prefs);
}

#[test]
fn what_an_earlier_version_kept_becomes_one_of_the_four_modes() {
    use waja_protocol::PermissionMode::{AcceptEdits, Auto, Bypass, Manual};
    let folder = Folder::new();
    let path = folder.file("permissions.json");
    let all = json!({"allowAllCommands": true});
    for (kept, mode, grant) in [
        (json!({}), Auto, false),
        (json!({"defaultMode": "acceptEdits"}), AcceptEdits, false),
        (json!({"defaultMode": "plan"}), Manual, false),
        (json!({"defaultMode": "dontAsk"}), Manual, false),
        (json!({"defaultMode": "auto", "withoutPrompts": true}), Auto, false),
        // everything was allowed in Auto too
        (json!({"defaultMode": "auto", "permissions": all}), Bypass, true),
        (
            json!({"defaultMode": "auto", "permissions": all, "withoutPrompts": true}),
            Auto,
            false,
        ),
        // Full access that still asked covers more now, so the user has to agree anew
        (json!({"defaultMode": "bypassPermissions"}), Auto, false),
        (
            json!({"defaultMode": "bypassPermissions", "allowAllFullAccess": true}),
            Bypass,
            true,
        ),
        (
            json!({"defaultMode": "bypassPermissions", "allowAllFullAccess": true, "withoutPrompts": true}),
            Bypass,
            true,
        ),
    ] {
        std::fs::write(&path, kept.to_string()).unwrap();
        let prefs = keep::read(&path, "/test");
        assert_eq!(prefs.settings.permissions.mode, mode, "{kept}");
        assert_eq!(prefs.settings.all_for(Bypass), grant, "{kept}");
        assert!(!prefs.settings.permissions.allow_all_commands, "{kept}");
        assert!(!prefs.settings.permissions.deny_prompts, "{kept}");
        keep::write(&path, &prefs).unwrap();
        assert_eq!(keep::read(&path, "/test"), prefs, "{kept}");
        let saved: Value = serde_json::from_str(&folder.read("permissions.json")).unwrap();
        assert!(saved.get("withoutPrompts").is_none(), "{kept}");
    }
}

#[test]
fn full_access_only_survives_restarts_and_mode_changes_without_a_shared_grant() {
    use waja_app::shell::Effect;
    use waja_protocol::PermissionMode::{Auto, Bypass};
    let folder = Folder::new();
    let path = folder.file("permissions.json");
    let mut prefs = keep::read(&path, "/test");
    for mode in [Bypass, Auto, Bypass] {
        let mut shell = Shell::new(prefs.settings, "waja".into());
        let effects = shell.on(Event::User(Action::SetPermission(mode)), 0.);
        let [Effect::Keep(settings)] = effects.as_slice() else {
            panic!("mode change did not save settings")
        };
        prefs.settings = settings.clone();
        keep::write(&path, &prefs).unwrap();
        let saved: Value = serde_json::from_str(&folder.read("permissions.json")).unwrap();
        assert_eq!(saved["allowAllFullAccess"], true);
        assert!(saved["permissions"].get("allowAllCommands").is_none());
        prefs = keep::read(&path, "/test");
        assert_eq!(prefs.settings.permissions.mode, mode);
        assert!(prefs.settings.allow_all_full_access);
        assert!(!prefs.settings.permissions.allow_all_commands);
    }
}

#[test]
fn full_access_only_requires_explicit_consent_and_respects_restrictions() {
    let folder = Folder::new();
    let path = folder.file("permissions.json");
    for mut input in [
        json!({"allowAllFullAccess": "true"}),
        json!({"allowAllFullAccess": 1}),
        json!({"every": true}),
        json!({"permissions": {"disableBypassPermissionsMode": "disable"}}),
        json!({"permissions": {"alwaysAsk": true}}),
        json!({"permissions": {"denyInsteadOfPrompting": true}}),
        json!({"permissions": {"rules": [{"action":"shell","resource":"*","effect":"deny"}]}}),
    ] {
        if input.get("allowAllFullAccess").is_none() {
            input["allowAllFullAccess"] = json!(true);
            input["permissions"]["allowAllCommands"] = json!(true);
        }
        std::fs::write(&path, input.to_string()).unwrap();
        let prefs = keep::read(&path, "/test");
        assert!(!prefs.settings.allow_all_full_access, "{input}");
        assert!(!prefs.settings.permissions.allow_all_commands, "{input}");
        keep::write(&path, &prefs).unwrap();
        let saved: Value = serde_json::from_str(&folder.read("permissions.json")).unwrap();
        assert!(saved.get("allowAllFullAccess").is_none());
    }

    let mixed = json!({"allowAllFullAccess": true, "permissions": {"allowAllCommands": true}});
    std::fs::write(&path, mixed.to_string()).unwrap();
    let prefs = keep::read(&path, "/test");
    assert!(prefs.settings.allow_all_full_access);
    assert!(!prefs.settings.permissions.allow_all_commands);
}

#[test]
fn sidebar_pin_survives_an_app_restart_and_can_be_removed() {
    let folder = Folder::new();
    let settings = folder.file("settings.json");
    let toggle = json!([
        {"t": 1.0, "shortcut":"alt+space"},
        {"t": 2.0, "window":ISLAND, "type":"tap", "key":"open-app"},
        {"t": 4.0, "window":WINDOW, "type":"tap", "key":"pin-project-/work/app"},
    ]);
    let pinned = play(WINDOW, app(&folder, None), &toggle, 5.);
    assert!(pinned.words.contains(&"ปักหมุดไว้".into()), "{:?}", pinned.keys);
    let saved = keep::read(&settings, "/home/me/Waja");
    assert_eq!(saved.sidebar.pins, ["project-/work/app"]);
    let reopened = play(WINDOW, app_with_settings(&folder, saved), &toggle, 3.8);
    assert!(reopened.words.contains(&"ปักหมุดไว้".into()));
    let removed = play(
        WINDOW,
        app_with_settings(&folder, keep::read(&settings, "/home/me/Waja")),
        &toggle,
        5.,
    );
    assert!(!removed.words.contains(&"ปักหมุดไว้".into()));
    assert!(keep::read(&settings, "/home/me/Waja").sidebar.pins.is_empty());
}

#[test]
fn sidebar_drag_saves_the_project_order_and_restores_it_on_launch() {
    let folder = Folder::new();
    let script = json!([
        {"t":1.0,"shortcut":"alt+space"},
        {"t":2.0,"window":ISLAND,"type":"tap","key":"open-app"},
        {"t":4.0,"window":WINDOW,"type":"drag","key":"project-/work/app","dy":80.0}
    ]);
    let moved = play(WINDOW, app(&folder, None), &script, 5.);
    let saved = keep::read(&folder.file("settings.json"), "/home/me/Waja");
    assert_eq!(saved.sidebar.projects, ["/work", "/work/app"], "{:?}", moved.keys);
    let reopened = play(WINDOW, app_with_settings(&folder, saved), &script, 3.5);
    let place = |id: &str| reopened.keys.iter().position(|k| k == id).expect(id);
    assert!(place("project-/work") < place("project-/work/app"));
    assert!(place("chat-p0q8w7e6rt") < place("chat-k3j9x0a1bc"));
}

#[test]
fn sidebar_drag_restores_flat_chats_and_mixed_pins_separately() {
    for pinned in [false, true] {
        let folder = Folder::new();
        let mut kept = defaults();
        kept.sidebar.flat = !pinned;
        let first = if pinned {
            kept.sidebar.pins = vec!["project-/work/app".into(), "chat-p0q8w7e6rt".into()];
            "shortcut-/work/app"
        } else {
            "chat-k3j9x0a1bc"
        };
        let script = json!([
            {"t":1.0,"shortcut":"alt+space"},
            {"t":2.0,"window":ISLAND,"type":"tap","key":"open-app"},
            {"t":4.0,"window":WINDOW,"type":"drag","key":first,"dy":36.0}
        ]);
        play(WINDOW, app_with_settings(&folder, kept), &script, 5.);
        let saved = keep::read(&folder.file("settings.json"), "/home/me/Waja");
        if pinned {
            assert_eq!(saved.sidebar.pins, ["chat-p0q8w7e6rt", "project-/work/app"]);
            assert!(saved.sidebar.projects.is_empty());
        } else {
            assert_eq!(saved.sidebar.flat_chats, ["p0q8w7e6rt", "k3j9x0a1bc"]);
            assert!(saved.sidebar.flat && saved.sidebar.chats.is_empty());
        }
        let reopened = play(WINDOW, app_with_settings(&folder, saved), &script, 3.5);
        let place = |id: &str| reopened.keys.iter().position(|k| k == id).expect(id);
        assert!(place("chat-p0q8w7e6rt") < place(first));
    }
}

#[test]
fn sidebar_drag_in_and_out_of_pinned_survives_a_restart() {
    let folder = Folder::new();
    let path = folder.file("settings.json");
    let drag = |key: &str, dy: f64| {
        json!([
            {"t":1.0,"shortcut":"alt+space"},
            {"t":2.0,"window":ISLAND,"type":"tap","key":"open-app"},
            {"t":4.0,"window":WINDOW,"type":"drag","key":key,"dy":dy}
        ])
    };
    let mut settings = defaults();
    settings.sidebar.empty_projects.push("/old/place".into());
    let script = drag("chat-k3j9x0a1bc", -72.);
    play(WINDOW, app_with_settings(&folder, settings), &script, 5.);
    let saved = keep::read(&path, "/home/me/Waja");
    assert_eq!(saved.sidebar.pins, ["chat-k3j9x0a1bc"]);
    assert_eq!(saved.sidebar.empty_projects, ["/old/place"]);
    let again = drag("chat-k3j9x0a1bc", 36.);
    let reopened = play(WINDOW, app_with_settings(&folder, saved.clone()), &again, 3.5);
    assert!(reopened.words.contains(&"Pinned".into()));
    assert!(reopened.keys.contains(&"project-/old/place".into()));
    play(WINDOW, app_with_settings(&folder, saved), &again, 5.);
    assert!(keep::read(&path, "/home/me/Waja").sidebar.pins.is_empty());
}
