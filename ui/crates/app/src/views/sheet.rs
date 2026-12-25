//! One sheet with every part in every state, every size of type and every colour with its name: to
//! be looked at as a whole when one of them changes.

use rune::{Color, El, TextEdit, col, el, row, text};
use rune_kit::{Markdown, TextInput};

use super::dock::{self, Fill};
use super::parts::{self, Button, Kind, State, icons};
use crate::look::{self, Ground, Look, radius};
use crate::words::sheet as say;

/// More lines than a command shows at once, with a character that nobody sees.
const LONG: &str = "cd ~/Waja && rm report\u{202e}fdp.sh\nfor f in *.csv; do\n  grep -v '^#' \"$f\" >> \"รวม ยอดขาย.csv\"\ndone\nmv \"รวม ยอดขาย.csv\" ~/Documents/\nls -la ~/Documents | tail -n 3\necho \"เสร็จแล้ว\"\n";
const SHORT: &str = "mkdir -p ~/Waja/ยอดขาย";

pub fn view(look: &Look) -> El {
    let on = &look.window;
    let left = col()
        .w(392.0)
        .h_full()
        .gap(12.0)
        .child(sizes(on))
        .child(colours(look))
        .child(a_card(&look.panel));
    let window = row().w_full().gap(32.0).child(states(on)).child(others(on));
    let island = row()
        .w_full()
        .padding(16.0)
        .gap(32.0)
        .radius(radius::CARD)
        .fill(look.island.paper)
        .child(states(&look.island))
        .child(
            col()
                .grow(1.0)
                .w(0.0)
                .gap(8.0)
                .child(small(say::LONG, look.island.mute))
                .child(parts::command_text(&look.island, "long", LONG))
                .child(
                    row()
                        .gap(16.0)
                        .child(says(say::WAITS, look.island.wait))
                        .child(says(say::DONE, look.island.good))
                        .child(says(say::FAILED, look.island.bad)),
                ),
        );
    let chat = row()
        .w_full()
        .gap(24.0)
        .items_start()
        .child(question(&look.write))
        .child(
            col()
                .grow(1.0)
                .w(0.0)
                .gap(16.0)
                .child(Markdown::new(say::MESSAGE).key("message").render(&on.markdown))
                .child(typing(on)),
        );
    row()
        .w_full()
        .h_full()
        .padding(24.0)
        .gap(32.0)
        .child(left)
        .child(col().grow(1.0).w(0.0).gap(14.0).child(window).child(island).child(chat))
}

fn small(words: &str, colour: Color) -> El {
    text(words).font(look::SMALL).color(colour)
}

/// A word in a colour that means something: the colour never says it alone.
fn says(words: &str, colour: Color) -> El {
    text(words).font(look::strong(look::SMALL)).color(colour)
}

/// Every size, with the letters that need the most room.
fn sizes(on: &Ground) -> El {
    let mut all = col().w_full().gap(1.0).child(small(say::TYPE, on.mute));
    for (name, style) in look::SIZES {
        all = all.child(
            row()
                .gap(12.0)
                .items_baseline()
                .child(small(&format!("{name} {}", style.size), on.mute).w(64.0))
                .child(text(say::THAI).font(*style).color(on.ink)),
        );
    }
    all
}

fn colours(look: &Look) -> El {
    let pair = |a: El, b: El| row().w_full().gap(12.0).child(a).child(b);
    col()
        .w_full()
        .gap(12.0)
        .child(pair(
            swatches(&look.window, say::WINDOW),
            swatches(&look.panel, say::PANEL),
        ))
        .child(pair(
            swatches(&look.write, say::ASKING),
            swatches(&look.island, say::ISLAND),
        ))
}

/// The colours of one ground, on it.
fn swatches(on: &Ground, name: &str) -> El {
    let all = [
        ("paper", on.paper),
        ("ink", on.ink),
        ("mute", on.mute),
        ("field", on.field),
        ("line", on.line),
        ("edge", on.edge),
        ("voice", on.voice),
        ("wait", on.wait),
        ("good", on.good),
        ("bad", on.bad),
    ];
    let mut columns = row().w_full();
    for some in all.chunks(5) {
        let mut column = col().grow(1.0).w(0.0).gap(4.0);
        for (name, colour) in some {
            column = column.child(
                row()
                    .gap(8.0)
                    .items_center()
                    .child(el().size(16.0, 16.0).radius(5.0).fill(*colour).border(1.0, on.line))
                    .child(small(name, on.mute)),
            );
        }
        columns = columns.child(column);
    }
    parts::card(on)
        .border(1.0, on.line)
        .gap(8.0)
        .grow(1.0)
        .w(0.0)
        .child(text(name).font(look::strong(look::SMALL)).color(on.ink))
        .child(columns)
}

/// A card with words of three sizes and a field.
fn a_card(on: &Ground) -> El {
    let input = TextInput::new(&TextEdit::new(""))
        .label(say::FIELD)
        .placeholder(say::HINT);
    parts::card(on)
        .w_full()
        .child(
            col()
                .gap(2.0)
                .child(text(say::CARD).font(look::HEAD).color(on.ink))
                .child(small(say::EXPLAINED, on.mute)),
        )
        .child(parts::field(on, input).key("field").w_full())
}

/// A field with the keyboard in it.
fn typing(on: &Ground) -> El {
    let input = TextInput::new(&TextEdit::new(say::THAI))
        .label(say::TYPED)
        .state(State::Focus);
    parts::field(on, input).key("typing").w_full()
}

/// Every kind of button in every state.
fn states(on: &Ground) -> El {
    let mut all = row().gap(12.0);
    for (state, says) in [
        (State::Rest, say::REST),
        (State::Hover, say::OVER),
        (State::Pressed, say::PRESSED),
        (State::Focus, say::FOCUS),
        (State::Disabled, say::OFF),
    ] {
        let mut column = col().gap(12.0).items_start().child(small(says, on.mute));
        for (kind, words) in [
            (Kind::First, say::FIRST),
            (Kind::Answer, say::ANSWER),
            (Kind::Plain, say::PLAIN),
            (Kind::Danger, say::DANGER),
        ] {
            column = column.child(parts::button(on, kind, words).state(state).build());
        }
        all = all.child(column);
    }
    all
}

/// The small and the round buttons, the icons and the sign.
fn others(on: &Ground) -> El {
    let line = |all: Vec<El>| row().gap(12.0).items_center().children(all);
    let round = |kind, name: &str, icon| parts::button(on, kind, name).round(icon);
    let mut drawn = row().w_full().gap(3.0).flex_wrap();
    for icon in icons::ALL {
        drawn = drawn.child(parts::icon(icon, on.ink));
    }
    col()
        .grow(1.0)
        .w(0.0)
        .gap(12.0)
        .child(small(say::OTHERS, on.mute))
        .child(line(vec![
            parts::button(on, Kind::First, say::NEW)
                .small()
                .icon(&icons::NEW)
                .build(),
            parts::button(on, Kind::Plain, say::AGAIN)
                .small()
                .icon(&icons::AGAIN)
                .build(),
        ]))
        .child(line(
            [
                round(Kind::First, say::FIRST, &icons::SEND),
                round(Kind::Plain, say::PLAIN, &icons::STOP),
                round(Kind::Plain, say::MORE, &icons::MORE).small(),
                round(Kind::Plain, say::CLOSE, &icons::CLOSE).small().off(true),
            ]
            .map(Button::build)
            .into_iter()
            .chain([44.0, 32.0, 20.0].map(|size| parts::mark(on, size)))
            .collect(),
        ))
        .child(drawn)
}

/// The buttons of what stands in the place of the field, on its ground.
fn question(on: &Ground) -> El {
    let card = col()
        .w(400.0)
        .padding(12.0)
        .gap(10.0)
        .radius(radius::ROW)
        .fill(on.paper)
        .child(small(say::WHY, on.mute))
        .child(parts::told(on, "short".into(), SHORT, true));
    let buttons = |live| {
        row()
            .gap(8.0)
            .child(dock::button(on, Fill::Neutral, say::REFUSE, live))
            .child(dock::button(on, Fill::Submit, say::ALLOW, live))
    };
    on.raised(card.child(row().gap(8.0).child(buttons(true)).child(buttons(false))))
}
