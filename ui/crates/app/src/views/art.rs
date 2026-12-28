//! Decorative pictures for the workspace, and the faces of the agents.
use super::{crew, window::Screen};
use crate::look::{self, Ground};
use rune::{Color, El, FocusGroupMove, Icon, Tx, el, icon, row};
use waja_protocol::Look;

/// The name of the app in squares: `#` is a stroke, `+` what it encloses.
const WORDMARK: [&str; 7] = [
    "............#.....",
    "#.#.#.####....####",
    "#+#+#....#..#....#",
    "#+#+#.####..#.####",
    "#+#+#.#++#..#.#++#",
    "#####.####..#.####",
    "...........##.....",
];

/// The same so high, over the field of a new chat.
pub fn wordmark(on: &Ground, high: f32) -> El {
    let unit = (high / WORDMARK.len() as f32).round().max(4.);
    let (stroke, inside) = on.wordmark();
    let cells = WORDMARK.iter().enumerate().flat_map(|(y, line)| {
        line.char_indices().filter_map(move |(x, cell)| {
            let colour = match cell {
                '#' => stroke,
                '+' => inside,
                _ => return None,
            };
            let cell = el().absolute(x as f32 * unit, y as f32 * unit).size(unit, unit);
            Some(cell.fill(colour))
        })
    });
    el().size(WORDMARK[0].len() as f32 * unit, WORDMARK.len() as f32 * unit)
        .a11y_hidden()
        .children(cells)
}

pub fn bot(size: f32) -> El {
    static BOT: Icon = Icon {
        name: "waja-face",
        view: 24.,
        body: r##"<defs><linearGradient id="g" x2="1" y2="1"><stop stop-color="#fff"/><stop offset="1" stop-color="#a9a9ac"/></linearGradient></defs><rect width="24" height="24" rx="7" fill="url(#g)"/><g fill="#77787a"><circle cx="8.5" cy="12" r="2"/><circle cx="15.5" cy="12" r="2"/></g>"##,
    };
    icon(&BOT, size).a11y_hidden()
}

/// The faces an agent can have, in their order in `heads.webp`. The figures of the office have the same.
pub const FACES_OF: [&str; 4] = ["rabbit", "cat", "bear", "fox"];

/// The colours of the ring round a face.
pub const TINTS: [(&str, u32); 8] = [
    ("brick", 0xc4574f),
    ("orange", 0xd9823b),
    ("leaf", 0x4f9a5b),
    ("teal", 0x2f9c95),
    ("sky", 0x3f8fd0),
    ("blue", 0x4a6fd6),
    ("violet", 0x7d63c9),
    ("slate", 0x6f7a88),
];

/// The names of [`FACES_OF`] and of [`TINTS`].
const FACES: [&str; 4] = ["กระต่าย", "แมว", "หมี", "จิ้งจอก"];
const COLORS: [&str; 8] = ["แดงอิฐ", "ส้ม", "เขียว", "เขียวอมฟ้า", "ฟ้า", "น้ำเงิน", "ม่วง", "เทา"];

/// A number for an id, always the same (FNV-1a).
fn number(id: &str) -> usize {
    let mix = |sum: u32, byte| (sum ^ u32::from(byte)).wrapping_mul(0x0100_0193);
    id.bytes().fold(0x811c_9dc5, mix) as usize
}

/// Which of [`FACES_OF`] an agent has. A word that is not among them leaves the choice to the id.
pub fn face(id: &str, look: &Look) -> usize {
    let known = FACES_OF.iter().position(|face| *face == look.face);
    known.unwrap_or(number(id) % FACES_OF.len())
}

/// Which of [`TINTS`] it has, in the same way.
pub fn color(id: &str, look: &Look) -> usize {
    let known = TINTS.iter().position(|(name, _)| *name == look.color);
    known.unwrap_or(number(id) / FACES_OF.len() % TINTS.len())
}

/// The colour of the ring round its face.
pub fn tint(id: &str, look: &Look) -> Color {
    Color::srgb(TINTS[color(id, look)].1)
}

/// The outer edge of a ring. The lighter colours are lost on white paper without it.
fn edge(tint: Color) -> Color {
    look::over(tint, Color::BLACK, 0.16)
}

/// One of [`TINTS`] as a disc that is so wide.
pub fn disc(color: usize, size: f32) -> El {
    let tint = Color::srgb(TINTS[color].1);
    el().size(size, size)
        .radius(size / 2.)
        .fill(tint)
        .border(1., edge(tint))
        .a11y_hidden()
}

/// The face of an agent in a ring of its colour.
pub fn agent(s: &Screen, id: &str, look: &Look, size: f32) -> El {
    let tint = tint(id, look);
    let ring = ((size * 0.13).round() / 2.).max(1.5);
    el().size(size, size)
        .center()
        .radius(size / 2.)
        .fill(tint)
        .border(1., edge(tint))
        .a11y_hidden()
        .child(crew::face(&s.crew, face(id, look), size - 2. * ring))
}

/// The faces that can be chosen and the colours, with those that are. `choose` gets the one of either that
/// the user has chosen.
pub fn choices(
    s: &Screen,
    on: &Ground,
    (face, color): (Option<usize>, Option<usize>),
    narrow: bool,
    choose: fn(&mut Screen, Option<usize>, Option<usize>, &mut Tx),
) -> [El; 2] {
    let lang = on.lang;
    let radio = |name: &'static str, key: String, checked: bool| {
        el().key(key)
            .role("radio")
            .label(lang.text(name))
            .checked(checked)
            .focusable(true)
            .tab_always(true)
            .center()
    };
    let faces = FACES.iter().enumerate().map(|(n, name)| {
        let is = face == Some(n);
        let ring = if is { on.selection() } else { Color::TRANSPARENT };
        radio(name, format!("face-{n}"), is)
            .size(44., 44.)
            .radius(look::radius::FIELD)
            .border(2., ring)
            .hover_fill(on.touched(on.paper))
            .on_press(move |s: &mut Screen, tx: &mut Tx| choose(s, Some(n), None, tx))
            .child(crew::face(&s.crew, n, 34.))
    });
    let (button, wide) = if narrow { (28., 20.) } else { (32., 24.) };
    let colors = COLORS.iter().enumerate().map(|(n, name)| {
        let is = color == Some(n);
        let ring = if is { on.ink } else { Color::TRANSPARENT };
        radio(name, format!("color-{n}"), is)
            .size(button, button)
            .radius(button / 2.)
            .border(2., ring)
            .hover_fill(on.touched(on.paper))
            .on_press(move |s: &mut Screen, tx: &mut Tx| choose(s, None, Some(n), tx))
            .child(disc(n, wide))
    });
    let group = |name: &'static str| {
        row()
            .role("radiogroup")
            .label(lang.text(name))
            .focus_group()
            .items_center()
    };
    let faces = group("ตัวละคร")
        .gap(4.)
        .on_focus_group_move(move |s: &mut Screen, to: FocusGroupMove, tx: &mut Tx| choose(s, Some(to.index), None, tx))
        .children(faces);
    let colors = group("สี")
        .gap(if narrow { 3. } else { 2. })
        .on_focus_group_move(move |s: &mut Screen, to: FocusGroupMove, tx: &mut Tx| choose(s, None, Some(to.index), tx))
        .children(colors);
    [faces, colors.ml(if narrow { 0. } else { 6. })]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ring_stands_out_from_the_paper_and_from_a_card() {
        for (name, tint) in TINTS {
            let tint = Color::srgb(tint);
            for (dark, seen) in [(false, edge(tint)), (true, tint)] {
                let on = &look::theme(dark).window;
                for ground in [on.paper, look::toward(on.paper, on.field, 0.45)] {
                    let contrast = look::contrast(seen, ground);
                    assert!(contrast >= 3., "{name} has {contrast} on {}", ground.hex());
                }
            }
        }
    }

    #[test]
    fn an_agent_whose_look_is_not_known_has_one_of_its_own() {
        let look = |face: &str, color: &str| Look {
            face: face.into(),
            color: color.into(),
        };
        assert_eq!(face("ann", &look("bear", "sky")), 2);
        assert_eq!(tint("ann", &look("bear", "sky")), Color::srgb(0x3f8fd0));
        let ids: Vec<String> = (0..64).map(|n| format!("agent-{n}")).collect();
        let other = look("owl", "");
        let looks = |id: &String| (face(id, &other), tint(id, &other).hex());
        let all: std::collections::BTreeSet<_> = ids.iter().map(looks).collect();
        assert!(all.len() > 16, "they differ: {}", all.len());
        let ann = (0, Color::srgb(0x7d63c9).hex());
        assert_eq!(looks(&"ann".into()), ann, "the same in every version");
    }
}
