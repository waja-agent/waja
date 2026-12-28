//! The colours, the type and the pictures of every state.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};

use rune::color::Color;
use rune::{A11yAuditOptions, ElementInfo, Env, Runtime, TextStyle};
use waja_app::look::{self, Ground, Look};
use waja_app::views::parts::{Kind, State};
use waja_app::views::window;
use waja_app::{SCENES, Screen};

/// The contrast of WCAG 2 between two colours without transparency.
fn contrast(a: Color, b: Color) -> f32 {
    assert!(a.a >= 1.0 && b.a >= 1.0, "a colour one can look through: {a:?} {b:?}");
    // `Color` holds linear light, which is what the formula wants.
    let light = |c: Color| 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// What is seen where `top` lies over `below`.
fn over(below: Color, top: Color) -> Color {
    use rune::theme::{srgb_decode, srgb_encode};
    let mix = |a: f32, b: f32| srgb_decode(srgb_encode(a) * (1.0 - top.a) + srgb_encode(b) * top.a);
    Color {
        r: mix(below.r, top.r),
        g: mix(below.g, top.g),
        b: mix(below.b, top.b),
        a: 1.0,
    }
}

/// The contrast of the weakest words: hints in a field and headings of a list, as in opencode's desktop app.
const FAINTEST: f32 = 3.3;

fn grounds(look: &Look) -> [(&'static str, &Ground); 4] {
    [
        ("window", &look.window),
        ("panel", &look.panel),
        ("write", &look.write),
        ("island", &look.island),
    ]
}

fn each_ground(mut f: impl FnMut(&str, &Ground)) {
    for dark in [false, true] {
        let look = look::theme(dark);
        for (name, ground) in grounds(&look) {
            f(&format!("{name}, {}", if dark { "dark" } else { "light" }), ground);
        }
    }
}

#[test]
fn the_contrast_is_the_one_of_wcag() {
    assert!((contrast(Color::BLACK, Color::WHITE) - 21.0).abs() < 0.001);
    // the example everybody knows: the lightest grey that passes on white
    let grey = contrast(Color::srgb(0x767676), Color::WHITE);
    assert!((4.5..4.6).contains(&grey), "{grey}");
}

#[test]
fn words_can_be_read_on_their_ground() {
    let mut short = Vec::new();
    each_ground(|name, on| {
        let mut pair = |what: String, words: Color, ground: Color| {
            let found = contrast(words, ground);
            // the red of opencode stands on a lighter ground while it is touched
            let touched = what == "Danger button, Hover" || what == "Danger button, Pressed";
            if found < if touched { 3.5 } else { 4.5 } {
                short.push(format!("{what} on {name}: {found:.2}"));
            }
        };
        for (what, words) in [("ink", on.ink), ("mute", on.mute), ("voice", on.voice), ("bad", on.bad)] {
            pair(what.to_string(), words, on.paper);
            pair(format!("{what} in a field"), words, on.field);
        }
        for kind in Kind::ALL {
            for state in [State::Rest, State::Hover, State::Pressed, State::Focus, State::Disabled] {
                let (words, ground) = kind.colours(on, state);
                pair(format!("{kind:?} button, {state:?}"), words, ground);
            }
        }
        pair("the number of what waits".into(), on.on_wait, on.wait);
    });
    // "1 รอ" stands on the island in the colour of waiting itself
    let island = look::theme(false).island;
    let found = contrast(island.wait, island.paper);
    if found < 4.5 {
        short.push(format!("wait on the island: {found:.2}"));
    }
    assert!(short.is_empty(), "cannot be read: {short:#?}");
}

#[test]
fn rings_and_lines_that_say_something_can_be_seen() {
    each_ground(|name, on| {
        for ground in [on.paper, on.field] {
            // the blue of opencode
            let ring = contrast(on.kit.c.border_focus, ground);
            assert!(ring >= 2.4, "the focus ring on {name}: {ring:.2}");
        }
        // a message in the queue has a dashed line around it, a question a line around "no"
        let dash = contrast(on.mute, on.paper);
        assert!(dash >= 3.0, "the dashed line on {name}: {dash:.2}");
        let thumb = contrast(on.mute, on.field);
        assert!(thumb >= 3.0, "the scroll bar of a command on {name}: {thumb:.2}");
    });
}

/// These have the colours of opencode's desktop app, which are weaker than what WCAG asks of words. Each
/// comes with an icon or stands beside words that are stronger.
#[test]
fn the_quietest_words_are_no_weaker_than_in_opencode() {
    each_ground(|name, on| {
        for (what, words, least) in [("good", on.good, 3.9), ("faint", on.faint, FAINTEST)] {
            for ground in [on.paper, on.field] {
                let found = contrast(words, ground);
                assert!(found >= least, "{what} on {name}: {found:.2}");
            }
        }
    });
}

/// Softer is calmer: the edge of a field is no stronger than it has to be.
#[test]
fn the_edge_of_a_field_is_as_soft_as_it_may_be() {
    each_ground(|name, on| {
        let found = contrast(on.edge, on.paper).min(contrast(on.edge, on.field));
        assert!((3.0..3.2).contains(&found), "{name}: {found:.2}");
    });
}

#[test]
fn the_island_is_black_and_the_same_in_both() {
    let (light, dark) = (look::theme(false).island, look::theme(true).island);
    assert_eq!(light.paper, Color::BLACK);
    let colours = |g: &Ground| {
        [
            g.paper, g.ink, g.mute, g.field, g.line, g.voice, g.wait, g.on_wait, g.good, g.bad, g.button,
        ]
    };
    assert_eq!(colours(&light), colours(&dark));
    assert_eq!(light.kit.c.text_base, dark.kit.c.text_base);
    assert!(
        light.kit.dark && dark.kit.dark,
        "parts of Rune are drawn for a dark ground too"
    );
}

#[test]
fn what_rune_draws_itself_has_our_colours() {
    each_ground(|name, on| {
        let c = &on.kit.c;
        for (what, found, ours) in [
            ("the page", c.bg_base, on.paper),
            ("words", c.text_base, on.ink),
            ("quiet words", c.text_muted, on.mute),
            ("a field", c.layer_01, on.field),
            ("lines", c.border_base, on.line),
            ("success", c.success.fg, on.good),
            ("failure", c.danger.fg, on.bad),
        ] {
            assert_eq!(found, ours, "{what} on {name}");
        }
        // but for the green of opencode
        let mut short = on.kit.text_short_of_floor();
        short.retain(|short| short.color != on.good);
        assert!(short.is_empty(), "{name}: {short:?}");
    });
}

#[test]
fn no_size_of_type_is_below_11() {
    let mut sizes = BTreeSet::new();
    for (name, style) in look::SIZES.iter().chain(look::LINES) {
        assert!(style.size >= 11.0, "{name}: {}", style.size);
        sizes.insert(style.size.to_bits());
    }
    assert!(sizes.len() <= 6, "few sizes");
    for (name, style) in look::SIZES {
        assert!(style.size >= 13.0, "{name} is read in many lines: {}", style.size);
    }
    let ty = look::theme(false).window.kit.ty;
    for style in [
        ty.ui,
        ty.ui_medium,
        ty.ui_compact,
        ty.small,
        ty.small_medium,
        ty.body,
        ty.body_medium,
        ty.text_small,
        ty.text_small_medium,
        ty.text_xsmall,
        ty.text_xsmall_medium,
        ty.mono,
    ] {
        assert!(style.size >= 12.0, "a size of Rune's parts: {style:?}");
    }
}

/// The highest and the lowest ink of `text`, from the top of its line.
fn ink(text: &str, style: TextStyle) -> (f32, f32) {
    let [_, y, _, h] = rune::text::ink(text, style).expect("it draws something").bounds;
    (y, y + h)
}

/// Two lines one above the other: what hangs below the first (ญู, ผู้, ฏิ) stays clear of what
/// stands above the second (ปั้น, ที่), and the first line of a box is not cut at its top.
#[test]
fn thai_marks_have_room_above_and_below() {
    let _fonts = rune::text::with_fonts(look::FONTS, look::FAMILIES);
    for (name, style) in look::SIZES {
        // code is never strong, but for the codes of what cannot be seen
        let strong = (*name != "code").then(|| look::strong(*style));
        for style in [Some(*style), strong].into_iter().flatten() {
            let mut top = f32::MAX;
            let mut bottom = f32::MIN;
            for word in ["ปั้น", "น้ำ", "ผู้ใหญ่", "ที่นี่", "กตัญญู", "ฏิ", "ฝั่ง", "ฟื้น", "ฎุ"]
            {
                let (above, below) = ink(word, style);
                top = top.min(above);
                bottom = bottom.max(below);
            }
            let line = style.line_px();
            assert!(top >= -0.5, "{name}: {top:.1} above the line");
            // the lines of opencode are a little lower than what Thai would like
            assert!(bottom <= line + 0.5, "{name}: {bottom:.1} of {line}");
            let clear = line - (bottom - top);
            assert!(clear >= -0.5, "{name}: {clear:.1} between two lines");
        }
    }
}

#[test]
fn code_has_one_width_and_thai_behind_it() {
    let _fonts = rune::text::with_fonts(look::FONTS, look::FAMILIES);
    let wide = |text: &str, style: TextStyle| rune::text::measure(text, &[], style, None).0;
    let (thin, broad) = (wide("iiiiiiii", look::CODE), wide("MMMMMMMM", look::CODE));
    assert!((thin - broad).abs() < 0.01, "{thin} and {broad}");
    let thai = "ที่นี่กตัญญู";
    let ours = TextStyle {
        family: rune::tok::Family::Sans,
        ..look::CODE
    };
    let (in_code, in_text) = (wide(thai, look::CODE), wide(thai, ours));
    assert!(
        (in_code - in_text).abs() < 0.01,
        "Thai in code comes from another font: {in_code} and {in_text}"
    );
}

/// On a Mac, Rune would make letters heavier than opencode's desktop app has them.
#[test]
fn letters_are_as_light_as_in_opencode() {
    assert_ne!(look::smoothing(), rune::FontSmoothing::On);
    let _ = window::spec();
    assert!(rune::text::pretty_wrap(), "no short word stands alone in the last line");
    let faces = look::FACES.iter().map(|face| (face.family, face.weight, face.range));
    let code = |weight: f32| {
        let mut faces = faces.clone().filter(|(family, ..)| *family == look::FAMILIES.1);
        faces
            .find(|(_, _, (from, to))| (*from..=*to).contains(&weight))
            .map(|(_, face, _)| face)
    };
    assert_eq!(code(look::CODE.weight), Some(400.0), "drawn as the font has it");
    assert_eq!(code(look::strong(look::CODE).weight), Some(700.0));
}

/// Code in an answer has the colours of what its words are, as in opencode's desktop app.
#[test]
fn code_of_the_common_languages_has_colours() {
    for language in [
        "rust",
        "python",
        "javascript",
        "typescript",
        "json",
        "sql",
        "go",
        "html",
        "css",
        "yaml",
    ] {
        assert!(rune_kit::syntax::known(language), "{language}");
    }
}

fn runtime(scene: fn(&mut Screen), dark: bool, size: (f32, f32)) -> Runtime<Screen> {
    let mut screen = Screen::default();
    scene(&mut screen);
    let mut rt = window::spec()
        .with_state(screen)
        .headless_runtime(size, Env::new(dark, 2.0));
    rt.frame(0.0);
    rt
}

/// Looks at each of them, several at the same time: one after another the scenes take minutes. One that fails
/// ends the test, behind what it said.
pub fn side_by_side<T: Sync>(all: &[T], look: impl Fn(&T) + Sync) {
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 8));
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some(one) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
                    look(one);
                }
            });
        }
    });
}

fn each_picture(mut f: impl FnMut(&str, Runtime<Screen>)) {
    for (name, scene) in SCENES {
        let size = window::picture_size(name);
        for dark in [false, true] {
            let name = format!("{name}-{}", if dark { "dark" } else { "light" });
            f(&name, runtime(*scene, dark, size));
        }
    }
}

#[test]
fn every_scene_builds_in_both_themes() {
    let mut grounds = Vec::new();
    each_picture(|name, rt| {
        let window = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("window"))
            .unwrap_or_else(|| panic!("{name} has no window"));
        let (width, height) = rt.viewport();
        assert_eq!(window.rect, [0.0, 0.0, width, height], "{name}");
        grounds.push((name.to_string(), window.fill));
        assert!(rt.elements().iter().any(|e| e.text.is_some()), "{name} says nothing");
    });
    let of = |dark: &str| -> BTreeSet<String> {
        grounds
            .iter()
            .filter(|(name, _)| name.ends_with(dark))
            .map(|(_, fill)| fill.hex())
            .collect()
    };
    assert_eq!(of("light"), BTreeSet::from([look::theme(false).window.paper.hex()]));
    assert_eq!(of("dark"), BTreeSet::from([look::theme(true).window.paper.hex()]));
}

/// A text field as it is painted.
#[derive(Debug)]
pub struct Field {
    path: String,
    focused: bool,
    /// The line around it, or `None` if nothing is drawn there.
    edge: Option<Color>,
    /// What is inside of the line and what is outside.
    beside: [Color; 2],
}

impl Field {
    fn composer(&self) -> bool {
        let written = ["/message/", "/choice-input/"];
        let in_chat = self.path.contains("/write/") && written.iter().any(|key| self.path.contains(key));
        in_chat || self.path.contains("/room-message/") || self.path.contains("/thread-message/")
    }

    /// Of the line against the worse of its two sides.
    pub fn contrast(&self) -> f32 {
        let edge = self.edge.unwrap_or_else(|| panic!("{} has no edge", self.path));
        self.beside
            .map(|side| contrast(edge, side))
            .into_iter()
            .fold(f32::MAX, f32::min)
    }
}

/// Every field in the last frame. The line is read from what is drawn, at two pixels a point: the
/// first one around the words that closes a box.
pub fn painted_fields<S: 'static>(rt: &Runtime<S>) -> Vec<Field> {
    let all = rt.elements();
    let around = |path: &str| -> Vec<&ElementInfo> {
        let mut found: Vec<_> = all
            .iter()
            .filter(|o| path.starts_with(&format!("{}/", o.path)))
            .collect();
        found.reverse();
        found
    };
    let line = |e: &ElementInfo| {
        let box_ = e.rect.map(|p| p * 2.0);
        rt.instances.iter().find_map(|i| {
            let near = |a: f32, b: f32, by: f32| (a - b).abs() <= by;
            let there = near(i.rect[0], box_[0], 5.0)
                && near(i.rect[1], box_[1], 5.0)
                && near(i.rect[2], box_[2], 10.0)
                && near(i.rect[3], box_[3], 10.0);
            let drawn = if i.params[1] == rune::render::KIND_INSET {
                i.fill
            } else {
                i.border
            };
            let [r, g, b, a] = drawn;
            (there && i.params[0] > 0.0 && a > 0.99).then(|| Color {
                r: rune::theme::srgb_decode(r),
                g: rune::theme::srgb_decode(g),
                b: rune::theme::srgb_decode(b),
                a: 1.0,
            })
        })
    };
    // Rune's box around the words has the same role as the words in it: the inner one is taken.
    // One that is scrolled out of sight has no line: what is found there is that of a box around it.
    let seen = |e: &&ElementInfo| e.visible[2] > 0.0 && e.visible[3] > 0.0;
    let boxes = || all.iter().filter(|e| e.role == "textbox").filter(seen);
    boxes()
        .filter(|e| !boxes().any(|o| o.path.starts_with(&format!("{}/", e.path))))
        .map(|input| {
            let outer = around(&input.path);
            let fill = |e: &&ElementInfo| e.effective_fill.filter(|f| f.a >= 1.0);
            let mut grounds = outer.iter().filter_map(fill);
            let (inside, outside) = (grounds.next().unwrap(), grounds.next().unwrap());
            Field {
                path: input.path.clone(),
                focused: input.focused,
                edge: outer.iter().find_map(|e| line(e)),
                beside: [inside, outside],
            }
        })
        .collect()
}

/// What is really drawn, scene by scene: the sizes and the colours that a list could forget.
#[test]
fn every_scene_can_be_read_and_pressed() {
    // "input" is the line of words in one of Rune's fields; what is pressed is the field around it,
    // which has a test of its own.
    // What is pressed is as large as in opencode's desktop app: 28 in a row of controls, 20 for a mark at
    // the end of a line in a list, where the whole line can be pressed too.
    // The card of a request gets the keyboard from the field, but no Tab leads to it and no key presses it.
    // The words are measured below, against the ones of opencode.
    let options = A11yAuditOptions::all()
        .min_target_size(20.0)
        .with_contrast(false)
        .allow_key("input")
        .allow_key("permission-card");
    let both: Vec<_> = SCENES
        .iter()
        .flat_map(|scene| [(scene, false), (scene, true)])
        .collect();
    side_by_side(&both, |((name, scene), dark)| {
        let rt = runtime(*scene, *dark, window::picture_size(name));
        let name = format!("{name}-{}", if *dark { "dark" } else { "light" });
        let issues = rt.a11y_audit_with(&options);
        assert!(issues.is_empty(), "{name}: {issues:#?}");
        let all = rt.elements();
        let (width, height) = rt.viewport();
        for e in &all {
            let path = &e.path;
            let within = |o: &ElementInfo| path.starts_with(&format!("{}/", o.path));
            // the audit leaves out the words on a button, as a screen reader gets its name
            // and the stroke between two names is a mark, no word
            if let (Some(words), Some(_)) = (e.text_color, e.text.as_ref().filter(|text| *text != "/")) {
                // a ground one can look through lies over the one below it
                let ground = all
                    .iter()
                    .filter(|o| within(o))
                    .filter_map(|o| o.effective_fill.filter(|f| f.a > 0.0))
                    .reduce(over)
                    .unwrap_or_else(|| panic!("{name}: {path} stands on nothing"));
                let found = contrast(over(ground, words), ground);
                // while one part of the context is picked out the others step back, as in opencode's app
                let steps_back =
                    name.starts_with("window-context-part") && path.contains("/share-") && !path.contains("-shell");
                let least = if steps_back { 1.5 } else { FAINTEST };
                assert!(found >= least, "{name}: {path} {:?}: {found:.2}", e.text);
            }
            if let Some(style) = &e.text_style {
                // the number on a little key is as small as in opencode's app, and no screen reader tells it
                let least = if path.contains("/number/") { 10.0 } else { 11.0 };
                assert!(style.size >= least, "{name}: {path} has {} points", style.size);
            }
            // these are there to show how a text ends that is too long
            // a card in the graph has one line of its task, which the details tell whole
            // and the page of an agent has the first line of its instructions, which the form tells whole
            // and a skill in the marketplace has one line of what it is for, which its own page tells whole
            let skill = ["/open-skill-", "/#!look-at-"].iter().any(|key| path.contains(key));
            let too_long = name.contains("-title")
                || path.contains("/swarm-node-")
                || path.contains("/row-Instructions/")
                || skill && path.ends_with("/#1/#1");
            assert!(!e.text_cut || too_long, "{name}: {path} is cut");
            let [x, y, w, h] = e.rect;
            let inside = x >= 0.0 && y >= 0.0 && x + w <= width + 0.5 && y + h <= height + 0.5;
            let scrolled = all.iter().any(|o| o.clips && within(o));
            assert!(inside || scrolled, "{name}: {path} is outside: {:?}", e.rect);
        }
        // a message is written on the sheet itself, whose edge is a shadow
        for field in painted_fields(&rt).iter().filter(|field| !field.composer()) {
            let found = field.contrast();
            // the least is the blue around the one that has the keyboard
            let least = if field.focused || name.starts_with("parts") {
                2.4
            } else {
                3.0
            };
            assert!(found >= least, "{name}: the edge of {field:?}: {found:.2}");
        }
        assert!(
            rt.overflow_warnings().is_empty(),
            "{name}: {:?}",
            rt.overflow_warnings()
        );
    });
}

#[test]
fn the_field_of_a_message_looks_the_same_while_it_is_written_in() {
    let scene = SCENES.iter().find(|(name, _)| *name == "empty").unwrap().1;
    for dark in [false, true] {
        let mut rt = runtime(scene, dark, (1280., 800.));
        let composer = |rt: &Runtime<Screen>| painted_fields(rt).into_iter().find(Field::composer).unwrap();
        let rest = composer(&rt);
        assert!(!rest.focused && rest.edge.is_none(), "{rest:?}");
        rt.click("message");
        rt.frame(0.5);
        let active = composer(&rt);
        assert!(active.focused && active.edge.is_none(), "{active:?}");
        assert_eq!(active.beside, rest.beside);
    }
}

#[test]
fn a_scene_is_the_same_every_time() {
    side_by_side(SCENES, |(name, scene)| {
        let size = window::picture_size(name);
        let once = || {
            let mut rt = runtime(*scene, true, size);
            // The same frame must be reproducible, including active loaders.
            rt.frame(0.5);
            rt.frame(2.0);
            (rt.accessibility_json().to_string(), format!("{:?}", rt.instances))
        };
        assert_eq!(once(), once(), "{name}");
        let mut first = runtime(*scene, true, size);
        // A modal can hide the sidebar from accessibility while it still paints.
        let shell = &first.state.shell;
        let compacts = |id: &str| shell.room(id).is_some_and(|room| room.compacts().is_some());
        let compacts = shell.rooms().iter().any(|item| compacts(&item.id));
        if compacts || shell.chats().iter().any(|chat| chat.works()) {
            if *name == "window-works" {
                assert_ne!(
                    format!("{:?}", first.instances),
                    once().1,
                    "the busy indicator should turn"
                );
            }
            // Only active chats and a room that compacts animate. Reduce Motion must freeze them too.
            first.set_system_reduced_motion(true);
            first.frame(0.);
        }
        let still = format!("{:?}", first.instances);
        first.frame(0.5);
        first.frame(2.);
        assert_eq!(still, format!("{:?}", first.instances), "{name} moves");
    });
}

/// `ui/scripts/shots.sh` draws them; whoever adds a scene adds its pictures.
#[test]
fn every_scene_has_its_pictures() {
    let dir = format!("{}/../../shots", env!("CARGO_MANIFEST_DIR"));
    let found: BTreeSet<String> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read {dir}: {e}"))
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".png"))
        .collect();
    let wanted: BTreeSet<String> = SCENES
        .iter()
        .flat_map(|(name, _)| [format!("{name}-light.png"), format!("{name}-dark.png")])
        .collect();
    assert_eq!(found, wanted, "run ui/scripts/shots.sh");
}
