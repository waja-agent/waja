//! The small parts that all screens are made of.

use rune::{Color, Cx, El, Env, Key, KeyEvent, Mods, Runtime, TextEdit, col, el};
use waja_app::look::{self, Ground, Look};
use waja_app::views::parts::{self, Kind, State, file_icons, icons};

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

const NAME: &str = "อนุญาตครั้งเดียว";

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
    let [own, black] = [&window, &island].map(|on| on.kit.c.border_focus);
    let parts: [(&str, Color, Part); 4] = [
        ("button", own, a_button),
        ("command", own, a_command),
        ("button", black, |b| {
            parts::button(&b.look.island, Kind::Plain, NAME).build().key("button")
        }),
        ("command", black, |b| {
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
            assert!(w >= 28.0 && h >= 28.0, "{name} is {w} x {h}");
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
        for on in [&look.window, &look.panel, &look.write, &look.island] {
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
        assert!([16.0, 20.0, 24.0].contains(&icon.view), "{}", icon.name);
        // ours are drawn on 24 with a line as wide as those of opencode, which are drawn on 16 and 20
        if icon.view == 24.0 {
            assert_eq!(icon.body.matches("stroke-width=\"1.5\"").count(), 1, "{}", icon.name);
            assert_eq!(icon.body.matches("stroke-width").count(), 1, "{}", icon.name);
        }
        assert!(!icon.body.contains("<text"), "{}", icon.name);
    }
}

#[test]
fn a_file_has_the_badge_of_its_name_or_of_its_end() {
    let of = |path| file_icons::of(path).name;
    assert_eq!(of("src/main.rs"), of("Cargo.toml"));
    assert_eq!(of("docker/Dockerfile"), of("web.dockerfile"));
    assert_eq!(of("types/index.d.ts"), of("INDEX.D.TS"));
    assert_ne!(of("types/index.d.ts"), of("index.ts"));
    assert_ne!(of("README.md"), of("plan.md"));
    // a folder says nothing about the file in it
    assert_eq!(of("site.rs/notes"), of("notes"));
    assert_eq!(of("notes"), of("ธันวา.ไม่รู้จัก"));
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

/// What no font can be trusted to draw: for private use, not given to any character, marks of
/// other programs, and a picture of "something was here".
#[test]
fn what_may_draw_nothing_is_shown_as_its_code_too() {
    let mut given = String::new();
    let mut shown = String::new();
    for c in [
        '\u{e000}',
        '\u{f8ff}',
        '\u{f0000}',
        '\u{ffffd}',
        '\u{100000}',
        '\u{10fffd}',
        '\u{378}',
        '\u{fffe}',
        '\u{1fbff}',
        '\u{600}',
        '\u{605}',
        '\u{6dd}',
        '\u{70f}',
        '\u{890}',
        '\u{891}',
        '\u{8e2}',
        '\u{110bd}',
        '\u{110cd}',
        '\u{fffc}',
        '\u{fffd}',
        '\u{2001}',
        '\u{202f}',
        '\u{3000}',
        '\u{2d7f}',
        '\u{1107f}',
        '\u{16fe4}',
        '\u{1d159}',
        // the colour of a skin, a ring around a letter, a line over two
        '\u{1f3fd}',
        '\u{20dd}',
        '\u{35e}',
    ] {
        given.extend(['a', c]);
        shown.push('a');
        shown.extend(c.escape_default());
    }
    let found = read(&command(&given));
    assert!(found.contains(&shown), "{shown}\nin {found:?}");
}

/// Letters that came to Unicode lately, or are used by few: where no font has them they would be a
/// gap, and `rm?-rf` would read `rm -rf`. On Linux all of them would be the same box. Which ones that
/// are depends on the computer.
#[test]
fn a_letter_that_no_font_has_is_shown_as_its_code() {
    let letters = [
        '\u{1c80}',
        '\u{10940}',
        '\u{16d40}',
        '\u{16ea0}',
        '\u{1e5d0}',
        '\u{11db0}',
    ];
    for c in letters {
        assert!(c.is_alphanumeric(), "{c:?}");
        let found = read(&command(&format!("rm{c}-rf")));
        let _fonts = rune::text::with_fonts(look::FONTS, look::FAMILIES);
        let size = |c: char| rune::text::ink(&c.to_string(), look::CODE).map(|ink| [ink.bounds[2], ink.bounds[3]]);
        let shown = match size(c) {
            // the last code of Unicode is never a letter, so what looks like it is the box
            Some(drawn) if Some(drawn) != size('\u{10ffff}') => c.to_string(),
            _ => c.escape_default().to_string(),
        };
        assert!(found.contains(&format!("rm{shown}-rf")), "{found:?}");
    }
}

/// Which Thai font there is depends on the computer, and the ink of a vowel can be as large as the box
/// that stands for a letter no font has.
#[test]
fn thai_is_shown_as_it_is_written() {
    let _fonts = rune::text::with_fonts(look::FONTS, look::FAMILIES);
    let letters: Vec<char> = ('ก'..='๛').filter(|c| c.is_alphanumeric()).collect();
    for a in ['ก', 'จ', 'น', 'ร', 'อ', 'า', 'เ'] {
        for b in &letters {
            let text = format!("{a}{b}");
            assert_eq!(waja_app::views::parts::honest(&text), text);
        }
    }
    let words = waja_app::words::THINKS;
    assert_eq!(waja_app::views::parts::honest(words), words);
}

/// Vowels of India are letters and no marks for Unicode, but they take no room behind a Latin letter
/// and can vanish there. Sara am takes none either.
#[test]
fn letters_that_take_no_room_do_not_pile_up_either() {
    let am: String = std::iter::once('a').chain(std::iter::repeat_n('\u{e33}', 20)).collect();
    let found = read(&command(&am));
    let shown = found.iter().find(|t| t.starts_with('a')).expect("the command");
    assert!(shown.matches('\u{e33}').count() <= 3, "{shown}");
    assert!(shown.ends_with("\\u{e33}"), "{shown}");
    let found = read(&command("a\u{93e}a"));
    assert!(found.iter().any(|t| t == "a\\u{93e}a"), "{found:?}");
    // A font may draw a box for them instead, and then it is the same one for all.
    for c in ['\u{903}', '\u{940}', '\u{9be}', '\u{ac0}', '\u{bbe}'] {
        for before in ['a', 'ก'] {
            let found = read(&command(&format!("{before}{c}")));
            let shown = format!("{before}{}", c.escape_default());
            assert!(found.contains(&shown), "{found:?}");
        }
    }
    let found = read(&command("\u{915}\u{93e}"));
    assert!(found.iter().any(|t| t == "\u{915}\u{93e}"), "{found:?}");
}

/// Each of those that Unicode lets a program leave out, all in one command.
#[test]
fn nothing_that_may_be_left_out_is_left_out() {
    let ignorable = [
        0xad..=0xad,
        0x34f..=0x34f,
        0x61c..=0x61c,
        0x115f..=0x1160,
        0x17b4..=0x17b5,
        0x180b..=0x180f,
        0x200b..=0x200f,
        0x202a..=0x202e,
        0x2060..=0x206f,
        0x2800..=0x2800,
        0x3164..=0x3164,
        0xfe00..=0xfe0f,
        0xfeff..=0xfeff,
        0xffa0..=0xffa0,
        0xfff0..=0xfffb,
        0x13430..=0x1345f,
        0x1bca0..=0x1bca3,
        0x1d173..=0x1d17a,
        0xe0000..=0xe0fff,
    ];
    let (mut given, mut shown) = (String::new(), String::new());
    for c in ignorable.into_iter().flatten().filter_map(char::from_u32) {
        given.extend(['a', c]);
        shown.push('a');
        shown.extend(c.escape_default());
    }
    assert!(read(&command(&given)).contains(&shown));
}

/// Marks take no room of their own, so many of them can cover the line above or below.
#[test]
fn marks_do_not_pile_up() {
    for (base, mark) in [('a', '\u{301}'), ('ก', '\u{e49}'), ('ก', '\u{e34}')] {
        let given: String = std::iter::once(base).chain(std::iter::repeat_n(mark, 60)).collect();
        let code = mark.escape_default().to_string();
        let shown = format!("{base}{mark}{mark}{mark}{}", code.repeat(57));
        let found = read(&command(&given));
        assert!(found.contains(&shown), "{found:?}");
    }
    // the next letter begins anew
    let text = "a\u{301}\u{302}\u{303}b\u{301}\u{302}\u{303}";
    assert!(read(&command(text)).iter().any(|t| t == text));
}

/// A mark with no letter before it stands on nothing, or on what is not its own.
#[test]
fn a_mark_without_a_letter_is_shown_as_its_code() {
    for (given, shown) in [
        ("\u{301}a", "\\u{301}a"),
        ("a \u{e49}", "a \\u{e49}"),
        ("a\n\u{301}", "a\n\\u{301}"),
        ("a\u{200b}\u{301}", "a\\u{200b}\\u{301}"),
    ] {
        let found = read(&command(given));
        assert!(found.iter().any(|t| t == shown), "{shown} in {found:?}");
    }
}

#[test]
fn what_can_be_seen_stays_as_it_is() {
    for text in [
        "ที่ น้ำ ปั๊ม ปิ่น ผู้ใหญ่ ฤๅษี ฿ ๏ ฯ ๚ ๛",
        // sara am as one character and as two, with the tone mark in either place
        "น\u{e49}\u{e33} น\u{e49}\u{e4d}\u{e32} น\u{e4d}\u{e49}\u{e32}",
        "résumé re\u{301}sume\u{301} Đà Nẵng ça Łódź ß",
        "“one” ‘two’ – — … • « » ¿ ¡ § © ° ± × ÷ € ¢ £ ¥ ₿ ™ №",
        "← → ↑ ⇒ ≤ ≥ ≠ ∞ √ ⌘ ⌥ ⏎ ─ │ ┌ ┘ █ ■ ● ★ ✓ ✗",
        "漢字、。「仮名」 カタカナ・ー ひらがな 한국어",
        "😀 🚤 👍 🇹🇭 ⭐",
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

/// Another command in the same place is another text, also when nothing else has changed.
/// To look at a character takes time, on the thread that draws, and the command is written by a
/// model: it must not be able to hold up the question that it stands in.
#[test]
fn a_command_of_many_characters_is_not_measured_for_ever() {
    let letters: Vec<char> = ('\u{4e00}'..).take(5000).collect();
    let text: String = letters.iter().collect();
    assert_eq!(parts::measured(&text), 400, "each one takes its time");
    let read = read(&command(&text));
    let coded = |letters: &[char]| -> String { letters.iter().map(|c| c.escape_unicode().to_string()).collect() };
    let first: String = letters[..400].iter().collect();
    // what a screen reader gets is what stands there
    assert!(read.contains(&(first + &coded(&letters[400..]))));
    // one that was measured before is shown also behind the others
    let text = text + "一丁";
    assert_eq!(parts::measured(&text), 400);
    assert!(self::read(&command(&text)).iter().any(|read| read.ends_with("一丁")));
}

#[test]
fn what_becomes_a_code_anyway_is_not_measured() {
    // a private character, one that Unicode has not assigned, one that is blank, and tags
    let text: String = ('\u{e000}'..)
        .take(3000)
        .chain(['\u{378}', '\u{3164}', '\u{e0041}'])
        .collect();
    assert_eq!(parts::measured(&text), 0);
    assert_eq!(parts::measured("rm -rf ~/Waja"), 0);
}

#[test]
fn a_long_thai_command_stays_whole() {
    let all: String = ('ก'..='ฮ').chain('ะ'..='ฺ').chain('เ'..='๎').chain('๐'..='๙').collect();
    let line = "echo \"ผู้ใหญ่ที่นี่กตัญญู น้ำท่วมทุ่ง ฐานะ ฌาน ฝั่ง ฟื้น ฎีกา ๑๒๓\" >> ~/Waja/ผลลัพธ์.txt\n";
    let text = line.repeat(400);
    assert!(parts::measured(&text) < 100, "{}", parts::measured(&text));
    assert!(parts::measured(&all) < 100, "{}", parts::measured(&all));
    assert!(read(&command(&text)).contains(&text));
}

#[test]
fn a_new_command_takes_the_place_of_the_old_one() {
    let mut rt = command("ls");
    rt.state.command = "rm a\u{200b}".to_string();
    rt.update(|_, _| {});
    rt.frame(1.0 / 60.0);
    let found = read(&rt);
    assert!(found.iter().any(|t| t == "rm a\\u{200b}"), "{found:?}");
    assert!(!found.iter().any(|t| t == "ls"), "{found:?}");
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

fn a_field_on(b: &Bench, on: &Ground) -> El {
    let input = rune_kit::TextInput::new(&b.typed)
        .label(NAME)
        .on_edit(|b: &mut Bench| &mut b.typed);
    parts::card(on).child(parts::field(on, input).key("field"))
}

fn a_field(b: &Bench) -> El {
    let input = rune_kit::TextInput::new(&b.typed)
        .label(NAME)
        .on_edit(|b: &mut Bench| &mut b.typed);
    parts::field(&b.look.panel, input).key("field")
}

/// Where a field is has to be seen before anything is in it, on each ground in both themes.
#[test]
fn a_field_has_an_edge_on_every_ground() {
    let parts: [(&str, Part); 4] = [
        ("window", |b| a_field_on(b, &b.look.window)),
        ("panel", |b| a_field_on(b, &b.look.panel)),
        ("write", |b| a_field_on(b, &b.look.write)),
        ("island", |b| a_field_on(b, &b.look.island)),
    ];
    for dark in [false, true] {
        for (name, part) in parts {
            let rt = show(Bench {
                look: look::theme(dark),
                ..bench(part)
            });
            let fields = crate::look::painted_fields(&rt);
            assert_eq!(fields.len(), 1, "{name}");
            let worst = fields[0].contrast();
            assert!(worst >= 3.0, "{name}, dark {dark}: {worst:.2}");
        }
    }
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
    parts::card(&b.look.panel)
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
    assert_eq!(card.fill, look::theme(false).panel.paper);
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
