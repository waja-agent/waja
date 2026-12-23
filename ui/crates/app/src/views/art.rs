//! Decorative vectors for the workspace.
use crate::look::Ground;
use rune::{Color, El, Icon, el, icon};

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

const ACCENTS: [u32; 8] = [
    0x266798, 0x137463, 0x945028, 0x804886, 0x4f568f, 0x387152, 0x385384, 0x823c51,
];

pub fn badge(i: usize, glyph: &'static Icon, size: f32) -> El {
    let color = Color::srgb(ACCENTS[i % ACCENTS.len()]);
    el().size(size, size)
        .center()
        .radius(size * 0.25)
        .gradient(crate::look::toward(color, Color::WHITE, 0.22), color)
        .border(1., Color::WHITE.alpha(0.15))
        .child(icon(glyph, size * 0.6).color(Color::WHITE).a11y_hidden())
}

pub fn bot(size: f32) -> El {
    static BOT: Icon = Icon {
        name: "waja-face",
        view: 24.,
        body: r##"<defs><linearGradient id="g" x2="1" y2="1"><stop stop-color="#fff"/><stop offset="1" stop-color="#a9a9ac"/></linearGradient></defs><rect width="24" height="24" rx="7" fill="url(#g)"/><g fill="#77787a"><circle cx="8.5" cy="12" r="2"/><circle cx="15.5" cy="12" r="2"/></g>"##,
    };
    icon(&BOT, size).a11y_hidden()
}

macro_rules! portrait {
    ($name:literal, $bg:literal, $coat:literal, $fur:literal, $ears:literal, $details:literal) => {
        Icon { name:concat!("waja-", $name),view:64.,body:concat!(
            r##"<circle cx="32" cy="32" r="32" fill=""##,$bg,r##""/><path fill=""##,$coat,r##"" d="M10 55Q32 25 54 55Q32 73 10 55"/><path fill="#fff" opacity=".8" d="M21 43l11 16 11-16Z"/>"##,
            $ears,
            r##"<ellipse cx="32" cy="28" rx="21" ry="18" fill=""##,$fur,r##""/><path fill="#fff" opacity=".86" d="M12 27Q25 21 32 32Q40 21 52 27Q51 44 32 46Q13 44 12 27Z"/>"##,
            $details,
            r##"<g fill="#242439"><ellipse cx="23" cy="28" rx="3" ry="4"/><ellipse cx="41" cy="28" rx="3" ry="4"/><path d="M28 35q4-2 8 0l-4 4z"/></g><g fill="white"><circle cx="24" cy="27" r="1.3"/><circle cx="42" cy="27" r="1.3"/></g>"##
        )}
    };
}
static FACES: [Icon; 6] = [
    portrait!(
        "fox",
        "#a296fc",
        "#56384c",
        "#ff9342",
        r##"<path fill="#cc5424" d="M12 27L8 5L29 16M52 27L56 5L35 16"/>"##,
        r##"<g stroke="#473429" stroke-width="2" fill="none"><circle cx="23" cy="28" r="7"/><circle cx="41" cy="28" r="7"/><path d="M30 28h4"/></g>"##
    ),
    portrait!(
        "bear",
        "#61aff3",
        "#ff7126",
        "#fff7db",
        r##"<g fill="#ffe8bd"><circle cx="15" cy="16" r="10"/><circle cx="49" cy="16" r="10"/></g>"##,
        r##"<g fill="#ffad93"><ellipse cx="18" cy="34" rx="4" ry="2"/><ellipse cx="46" cy="34" rx="4" ry="2"/></g>"##
    ),
    portrait!(
        "owl",
        "#f26165",
        "#24384c",
        "#f6e7d0",
        r##"<path fill="#c39162" d="M11 28L9 7L32 16L55 7L53 28Z"/>"##,
        r##"<g stroke="#a06438" stroke-width="2.5" fill="white"><circle cx="22" cy="28" r="9"/><circle cx="42" cy="28" r="9"/></g>"##
    ),
    portrait!(
        "wolf",
        "#43c0b5",
        "#172c49",
        "#596579",
        r##"<path fill="#424561" d="M12 26L14 3L30 19M52 26L50 3L34 19"/>"##,
        r##"<path fill="#ddd" d="M32 15l-6 16 6 6 6-6z"/>"##
    ),
    portrait!(
        "panda",
        "#6991ee",
        "#35408a",
        "#fff8f0",
        r##"<g fill="#343043"><circle cx="16" cy="15" r="10"/><circle cx="48" cy="15" r="10"/></g>"##,
        r##"<g fill="#494659"><circle cx="22" cy="28" r="7"/><circle cx="42" cy="28" r="7"/></g>"##
    ),
    portrait!(
        "koala",
        "#7fdfc7",
        "#178478",
        "#cecad6",
        r##"<g fill="#b9aeb9" stroke="#fff6ec" stroke-width="3"><circle cx="13" cy="21" r="10"/><circle cx="51" cy="21" r="10"/></g>"##,
        r##"<ellipse cx="32" cy="34" rx="4" ry="5" fill="#463748"/>"##
    ),
];
pub fn face(index: usize, size: f32) -> El {
    icon(&FACES[index % FACES.len()], size).a11y_hidden()
}
