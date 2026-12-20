//! Decorative vectors for the workspace. The wallpaper shares one rasterized tile.
use crate::look::Ground;
use rune::{Color, El, Icon, el, icon};

static TILE: Icon = Icon {
    name: "waja-sky",
    view: 240.0,
    body: r#"<g fill="none" stroke="currentColor" stroke-linejoin="round" stroke-linecap="round" stroke-width="1.1">
    <path d="M19 38l24-16-8 23-6-8 14-15-18 13zM75 18l2 6 6 2-6 2-2 6-2-6-6-2 6-2zM130 7a10 10 0 1 0 12 15q-14 2-12-15ZM186 51l9-15-1 10 6-2-10 16 1-10z"/>
    <g transform="rotate(-32 106 75)"><circle cx="106" cy="75" r="10"/><ellipse cx="106" cy="75" rx="18" ry="4"/></g>
    <path d="M13 93q2-6 7-1t7-1M53 61l13 12m-13 1 12-13m-6-2v18M154 70l5 2 4-4-1 6 4 3-5 1-3 5-1-6-5-2zM208 107q-7-5 0-9 3-10 12-5 10-1 8 8 0 6-20 6zM50 127l10-6 10 5-9 6-11-5v11l11 5 9-6v-11m-9 6v11M100 121l5-7m2 10 6-7M138 142q10-4 14-16 1 12 11 15-12 3-13 15-2-10-12-14z"/>
    <path d="M12 182l12-12m-12 0 12 12m-6-15v18M73 183q-9-1-7-9t10-5q12-1 9 8t-8 6l-5 5zM202 153l-6 11m11-9-6 11m-6-10 13 4m-15 1 13 4M177 208q5 3 10 0t10 0l-4 14q-6-2-10 0t-10 0zm10 0-4 14M34 221l13-5-7 9v-6M102 211l18 10m-12-6 12 6-4-8"/>
    <circle cx="124" cy="181" r="4"/><circle cx="215" cy="23" r="3"/><circle cx="173" cy="105" r="2"/><circle cx="36" cy="86" r="2"/><circle cx="91" cy="44" r="1"/><circle cx="27" cy="119" r="2"/><circle cx="157" cy="196" r="2"/><circle cx="227" cy="195" r="1.5"/></g>"#,
};

pub fn wallpaper(on: &Ground, size: (f32, f32), empty: bool) -> El {
    let columns = (size.0 / 240.).round().max(1.);
    let tile = size.0 / columns;
    let color = if on.kit.dark {
        Color::srgb(0x58b8c5)
    } else {
        Color::srgb(0x396672)
    };
    let layer = el()
        .absolute(0., 0.)
        .w_full()
        .h_full()
        .a11y_hidden()
        .clip_fade(0., size.1 * 0.4, 0., size.1 * 0.4);
    layer.children((0..(size.1 / tile).ceil() as usize).flat_map(|y| {
        (0..columns as usize).map(move |x| {
            icon(&TILE, tile)
                .absolute(x as f32 * tile, y as f32 * tile)
                .color(color.alpha(if empty { 0.16 } else { 0.08 }))
        })
    }))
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
