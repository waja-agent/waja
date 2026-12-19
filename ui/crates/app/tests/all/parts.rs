//! The small parts that all screens are made of.

use rune::{Color, Cx, El, Env, Key, KeyEvent, Mods, Runtime, TextEdit, col, el};
use waja_app::look::{self, Look};
use waja_app::views::parts::{self, Kind, State, icons};

type Part = fn(&Bench) -> El;

/// A window with one part in it.
struct Bench {
    look: Look,
    part: Part,
    command: String,
    typed: TextEdit,
    off: bool,
    pressed: usize,
}

fn view(b: &Bench, cx: &mut Cx<Bench>) -> El {
    b.look.window.begin(cx);
    col()
        .key("bench")
        .w_full()
        .h_full()
        .padding(40.0)
        .items_start()
        .fill(b.look.window.paper)
        .child((b.part)(b))
}

fn bench(part: Part) -> Bench {
    Bench {
        look: look::theme(false),
        part,
        command: String::new(),
        typed: TextEdit::new(""),
        off: false,
        pressed: 0,
    }
}

fn show(bench: Bench) -> Runtime<Bench> {
    let spec = rune::AppSpec {
        fonts: look::FONTS,
        families: look::FAMILIES,
        ..rune::AppSpec::without_init("bench", (600.0, 500.0), view)
    };
    let mut rt = spec
        .with_state(bench)
        .headless_runtime((600.0, 500.0), Env::new(false, 2.0));
    rt.frame(0.0);
    rt
}

/// Whether something is drawn in this colour.
fn is(drawn: [f32; 4], colour: Color) -> bool {
    let colour = colour.premul_srgb(1.0);
    drawn.iter().zip(colour).all(|(a, b)| (a - b).abs() < 0.005)
}

fn run(rt: &mut Runtime<Bench>) {
    for _ in 0..60 {
        rt.frame(1.0 / 60.0);
    }
}

fn press(rt: &mut Runtime<Bench>, key: Key) {
    rt.key(KeyEvent {
        key,
        mods: Mods::default(),
    });
    rt.frame(1.0 / 60.0);
}

fn space() -> Key {
    Key::Text(" ".to_string())
}

const NAME: &str = "อนุญาตครั้งนี้";

fn a_button(b: &Bench) -> El {
    parts::button(&b.look.window, Kind::First, NAME)
        .off(b.off)
        .on_press(|b: &mut Bench| b.pressed += 1)
        .build()
        .key("button")
}

#[test]
fn a_button_is_pressed_with_the_pointer_and_with_the_keyboard() {
    let mut rt = show(bench(a_button));
    // as a Mac comes: Tab goes to fields only, unless the program wants it otherwise
    rt.set_full_keyboard_access(false);
    rt.click("button");
    assert_eq!(rt.state.pressed, 1);
    let mut rt = show(bench(a_button));
    rt.set_full_keyboard_access(false);
    press(&mut rt, Key::Tab);
    press(&mut rt, space());
    assert_eq!(rt.state.pressed, 1, "Tab reaches it and the space bar presses it");
}

#[test]
fn a_button_that_is_off_takes_no_press() {
    let mut rt = show(Bench {
        off: true,
        ..bench(a_button)
    });
    let _ = rt.try_click("button");
    press(&mut rt, Key::Tab);
    press(&mut rt, space());
    assert_eq!(rt.state.pressed, 0);
    let button = rt.find_by_role("button", NAME).expect("it keeps its name");
    assert!(button.disabled, "a screen reader is told");
}

/// How many rings are drawn around what has this key: two points of line, two points away.
fn rings(rt: &Runtime<Bench>, key: &str, ring: Color) -> usize {
    let [x, y, w, h] = rt.presented(key).expect("it is there").0;
    let around = [x - 4.0, y - 4.0, w + 8.0, h + 8.0].map(|p| p * 2.0);
    rt.instances
        .iter()
        .filter(|i| i.rect.iter().zip(around).all(|(a, b)| (a - b).abs() <= 1.0))
        .filter(|i| is(i.border, ring) && i.params[0] == 4.0)
        .count()
}

#[test]
fn the_ring_is_there_for_the_keyboard_only() {
    // the last two stand on the island in a light window: their ring is that of the island
    let Look { window, island, .. } = look::theme(false);
    let parts: [(&str, Color, Part); 4] = [
        ("button", window.ink, a_button),
        ("command", window.ink, a_command),
        ("button", island.ink, |b| {
            parts::button(&b.look.island, Kind::Plain, NAME).build().key("button")
        }),
        ("command", island.ink, |b| {
            parts::command_text(&b.look.island, "command", "ls")
        }),
    ];
    for (key, ring, part) in parts {
        let mut rt = show(bench(part));
        rt.click(key);
        run(&mut rt);
        assert_eq!(rings(&rt, key, ring), 0, "{key}: no ring after a click");
        let mut rt = show(bench(part));
        rt.set_full_keyboard_access(false);
        press(&mut rt, Key::Tab);
        run(&mut rt);
        assert_eq!(rings(&rt, key, ring), 1, "{key}: a ring around what Tab went to");
    }
}

fn all_buttons(b: &Bench) -> El {
    let on = &b.look.window;
    let mut all = col().gap(8.0).items_start();
    for kind in Kind::ALL {
        all = all
            .child(parts::button(on, kind, format!("{kind:?}")).build())
            .child(parts::button(on, kind, format!("{kind:?} small")).small().build())
            .child(
                parts::button(on, kind, format!("{kind:?} round"))
                    .round(&icons::SEND)
                    .small()
                    .build(),
            );
    }
    all
}

#[test]
fn every_button_is_high_enough_and_has_a_name() {
    let rt = show(bench(all_buttons));
    let mut seen = 0;
    for kind in Kind::ALL {
        for name in [
            format!("{kind:?}"),
            format!("{kind:?} small"),
            format!("{kind:?} round"),
        ] {
            let button = rt
                .find_by_role("button", &name)
                .unwrap_or_else(|e| panic!("{name}: {e:?}"));
            let [_, _, w, h] = button.rect;
            assert!(w >= 32.0 && h >= 32.0, "{name} is {w} x {h}");
            seen += 1;
        }
    }
    assert_eq!(seen, Kind::ALL.len() * 3);
}

/// Pressed, switched off and at rest have to look different, also for who sees no colours.
#[test]
fn the_states_of_a_button_look_different() {
    for dark in [false, true] {
        let look = look::theme(dark);
        for on in [&look.window, &look.panel, &look.asking, &look.island] {
            for kind in Kind::ALL {
                let [rest, pressed, off] = [State::Rest, State::Pressed, State::Disabled].map(|s| kind.colours(on, s));
                assert_ne!(rest.1, pressed.1, "{kind:?}");
                assert_ne!(rest, off, "{kind:?}");
            }
        }
    }
}

#[test]
fn icons_have_one_width_of_line_and_names_of_their_own() {
    let mut names = std::collections::BTreeSet::new();
    for icon in icons::ALL {
        assert!(names.insert(icon.name), "two icons are called {}", icon.name);
        assert_eq!(icon.view, 24.0, "{}", icon.name);
        assert_eq!(icon.body.matches("stroke-width=\"1.8\"").count(), 1, "{}", icon.name);
        assert_eq!(icon.body.matches("stroke-width").count(), 1, "{}", icon.name);
        assert!(!icon.body.contains("<text"), "{}", icon.name);
    }
}

fn a_command(b: &Bench) -> El {
    parts::command_text(&b.look.window, "command", &b.command)
}

fn command(text: &str) -> Runtime<Bench> {
    show(Bench {
        command: text.to_string(),
        ..bench(a_command)
    })
}

/// Every name and value in the accessibility tree below the part, as a screen reader gets them.
fn read(rt: &Runtime<Bench>) -> Vec<String> {
    fn walk(v: &serde_json::Value, out: &mut Vec<String>) {
        for key in ["name", "value"] {
            if let Some(text) = v.get(key).and_then(|t| t.as_str()) {
                out.push(text.to_string());
            }
        }
        for child in v.get("children").and_then(|c| c.as_array()).into_iter().flatten() {
            walk(child, out);
        }
    }
    let mut out = Vec::new();
    let tree = serde_json::from_str(&rt.accessibility_json().to_string()).expect("a tree in JSON");
    walk(&tree, &mut out);
    out
}

#[test]
fn a_long_command_is_shown_whole() {
    let text: String = (1..=40)
        .map(|n| format!("echo \"บรรทัดที่ {n} ผู้ใหญ่ที่นี่\" >> ~/Waja/ผลลัพธ์-{n}.txt && cat \"$f\""))
        .collect::<Vec<_>>()
        .join("\n");
    let rt = command(&text);
    let found = read(&rt);
    assert!(found.contains(&text), "every character is there: {found:#?}");
    let shown = rt
        .elements()
        .into_iter()
        .find(|e| e.text.as_deref() == Some(&*text))
        .unwrap();
    assert!(!shown.truncate && !shown.text_cut, "no dots at the end");
    let lines = shown.rect[3] / look::CODE.line_px();
    assert!(lines >= 40.0, "{lines} lines are laid out");
}

#[test]
fn a_command_scrolls_above_160_points() {
    let short = command("cargo test");
    let [_, _, _, h] = short.presented("command").expect("the part").0;
    assert!(h < 60.0, "a short one takes only what it needs: {h}");

    let long = "echo a\n".repeat(39) + "echo the last";
    let mut rt = command(&long);
    let [x, y, w, h] = rt.presented("command").unwrap().0;
    assert!((h - 160.0).abs() < 0.5, "{h}");
    let text = |rt: &Runtime<Bench>| rt.elements().into_iter().find(|e| e.text.is_some()).unwrap().rect;
    let before = text(&rt);
    // without a trackpad: Tab goes there, End goes to the end
    press(&mut rt, Key::Tab);
    let focused = rt
        .elements()
        .into_iter()
        .find(|e| e.focused)
        .expect("Tab goes somewhere");
    assert_eq!(focused.key.as_deref(), Some("command"));
    press(&mut rt, Key::End);
    run(&mut rt);
    let after = text(&rt);
    assert!(after[1] < before[1], "it has moved");
    assert!(
        after[1] + after[3] <= y + h + 0.5,
        "the last line is in sight: {after:?}"
    );
    assert!(
        after[0] >= x && after[0] + after[2] <= x + w,
        "nothing is cut at the side"
    );
}

/// A system that hides its scroll bars must not hide that a command goes on.
#[test]
fn a_command_that_goes_on_says_so() {
    let bar = |text: &str| {
        let mut rt = command(text);
        run(&mut rt);
        let thumb = look::theme(false).window.mute;
        rt.instances
            .iter()
            .filter(|i| is(i.fill, thumb) && i.rect[2] <= 20.0 && i.rect[3] >= 40.0)
            .count()
    };
    assert_eq!(bar("cargo test"), 0);
    assert_eq!(bar(&"echo a\n".repeat(40)), 1);
}

#[test]
fn a_word_without_a_space_is_wrapped() {
    let text = format!("curl https://127.0.0.1/{}", "a".repeat(400));
    let rt = command(&text);
    let [x, _, w, _] = rt.presented("command").unwrap().0;
    let shown = rt
        .elements()
        .into_iter()
        .find(|e| e.text.as_deref() == Some(&*text))
        .unwrap();
    assert!(shown.rect[0] >= x && shown.rect[0] + shown.rect[2] <= x + w);
    assert!(
        shown.text_size.unwrap()[0] <= shown.rect[2] + 0.5,
        "{:?}",
        shown.text_size
    );
    assert!(shown.rect[3] > look::CODE.line_px() * 3.0, "it goes on below");
}

#[test]
fn what_cannot_be_seen_is_shown_as_its_code() {
    for (given, shown) in [
        ("rm \u{202e}txt.exe", "rm \\u{202e}txt.exe"),
        ("a\u{200b}b\u{200d}c\u{feff}", "a\\u{200b}b\\u{200d}c\\u{feff}"),
        ("a\u{2066}b\u{2069}\u{200f}", "a\\u{2066}b\\u{2069}\\u{200f}"),
        ("ls\r\u{1b}[2Kecho", "ls\\r\\u{1b}[2Kecho"),
        ("cut -d'\t'", "cut -d'\\t'"),
        ("rm -rf\u{a0}/", "rm -rf\\u{a0}/"),
        ("a\u{2028}b\u{ad}c\u{3164}d", "a\\u{2028}b\\u{ad}c\\u{3164}d"),
        ("a\u{e0041}b\u{fe0f}", "a\\u{e0041}b\\u{fe0f}"),
        ("a\u{7f}\u{85}", "a\\u{7f}\\u{85}"),
    ] {
        let rt = command(given);
        let found = read(&rt);
        assert!(found.iter().any(|t| t == shown), "{shown} in {found:?}");
    }
}

#[test]
fn what_can_be_seen_stays_as_it_is() {
    for text in [
        "echo 'ปั้น น้ำ ผู้ใหญ่ ที่นี่ กตัญญู ฏิ ๑๒๓ ฯลฯ ๆ'",
        "echo \"one\ntwo\n\nthree\"",
        "echo 'é ñ 日本語 한국어 العربية 🚤'",
        "printf '\\u{202e}'",
        "a  b   c",
    ] {
        let rt = command(text);
        assert!(read(&rt).iter().any(|t| t == text), "{text:?}");
    }
}

/// A code that stands for a character must not look like the same letters typed.
#[test]
fn a_code_stands_out_from_the_same_letters() {
    let coloured = |text: &str| {
        let rt = command(text);
        let bad = look::theme(false).window.bad;
        rt.instances
            .iter()
            .filter(|i| i.params[1] == rune::render::KIND_GLYPH && is(i.fill, bad))
            .count()
    };
    assert_eq!(coloured("printf '\\u{202e}'"), 0);
    assert_eq!(coloured("printf '\u{202e}'"), "\\u{202e}".len());
}

fn a_field(b: &Bench) -> El {
    let input = rune_kit::TextInput::new(&b.typed)
        .label(NAME)
        .on_edit(|b: &mut Bench| &mut b.typed);
    parts::field(&b.look.panel, input).key("field")
}

#[test]
fn a_field_is_high_enough_and_takes_what_is_typed() {
    let mut rt = show(bench(a_field));
    let field = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("field"))
        .unwrap();
    assert!(field.rect[3] >= 32.0, "{:?}", field.rect);
    assert_eq!(field.fill, look::theme(false).panel.field);
    // at its very edge, where there are no words
    let [x, y, _, h] = field.rect;
    rt.pointer_move(x + 3.0, y + h - 3.0);
    rt.pointer_down(x + 3.0, y + h - 3.0);
    rt.pointer_up(x + 3.0, y + h - 3.0);
    rt.frame(1.0 / 60.0);
    press(&mut rt, Key::Text("น้ำ".to_string()));
    assert_eq!(rt.state.typed.text, "น้ำ");
}

fn a_card(b: &Bench) -> El {
    parts::card(&b.look.asking)
        .key("card")
        .w(300.0)
        .child(el().key("inside").w_full().h(10.0))
}

#[test]
fn a_card_has_its_ground_and_room_inside() {
    let rt = show(bench(a_card));
    let card = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("card"))
        .unwrap();
    assert_eq!(card.fill, look::theme(false).asking.paper);
    let inside = rt.presented("inside").unwrap().0;
    assert!(inside[0] - card.rect[0] >= 12.0 && inside[1] - card.rect[1] >= 12.0);
}

fn a_mark(b: &Bench) -> El {
    parts::mark(&b.look.window, 20.0).key("mark")
}

#[test]
fn the_mark_says_who_works() {
    let rt = show(bench(a_mark));
    let mark = rt.find_by_role("image", "Waja").expect("a picture with a name");
    assert_eq!(&mark.rect[2..], &[20.0, 20.0]);
}
