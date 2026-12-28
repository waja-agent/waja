//! What a room is called, what it is for and how it is drawn, and how its agents work together.

use rune::{El, TextEdit, Tx, col, el, row, text};
use rune_kit::{Menu, MenuItem, Placement, TextArea, TextInput};
use waja_protocol::{Files, NoReply, RoomBrowser, RoomItem, RoomRules};

use super::{AROUND, Change, List, NAME, Place, Sub, Text, Typed, part, wrong};
use crate::look::{self, Ground};
use crate::views::parts::{self, Kind, icons, lines, small, strong};
use crate::views::window::Screen;
use crate::views::{agents, art};

/// How wide the picture of the room is.
const PICTURE: f32 = 72.;
const LOOKS: &str = "room-settings-looks";
const NO_REPLY: &str = "room-no-reply";
const AT_ONCE: &str = "room-at-once";
const HANDOFFS: &str = "room-handoffs";
const BROWSER: &str = "room-browser";

impl Screen {
    fn settings_text<R>(&self, which: Text, room: &RoomItem, show: impl FnOnce(&TextEdit) -> R) -> R {
        let kept = which.of(room);
        let typed = self.room.settings.texts.get(&(room.id.clone(), which));
        let anew = typed.map_or_else(|| Some(Typed::new(kept, false)), |typed| typed.anew(kept));
        show(&anew.as_ref().or(typed).expect("one of the two").edit)
    }

    fn settings_edit(&mut self, which: Text) -> Option<&mut TextEdit> {
        let room = self.shell.room(self.shell.open_room()?)?.item;
        let kept = which.of(room);
        let settings = &mut self.room.settings;
        settings.types_for.clone_from(&room.id);
        let typed = settings.texts.entry((room.id.clone(), which));
        let typed = typed.or_insert_with(|| Typed::new(kept, false));
        if let Some(anew) = typed.anew(kept) {
            *typed = anew;
        }
        Some(&mut typed.edit)
    }

    /// The text is another one by now: what was wrong with it is not told any more.
    fn settings_typed(&mut self, which: Text) {
        let wrong = &mut self.room.settings.wrong;
        wrong.take_if(|(_, place, _)| *place == Place::Text(which));
    }

    /// Gives the room a face or a colour. The other one is there with it.
    fn looks_like(&mut self, face: Option<usize>, color: Option<usize>, tx: &mut Tx) {
        let Some(room) = self.room_here() else { return };
        let room = self.room.settings.will_be(room.item);
        let now = room.rules.look.unwrap_or_default();
        let face = face.unwrap_or_else(|| art::face(&room.id, &now));
        let color = color.unwrap_or_else(|| art::color(&room.id, &now));
        let look = waja_protocol::Look {
            face: art::FACES_OF[face].into(),
            color: art::TINTS[color].0.into(),
        };
        self.changes_open_room(Change::Look(Some(look)), tx);
    }

    fn chooses(&mut self, change: Change, tx: &mut Tx) {
        self.room.settings.list = None;
        self.changes_open_room(change, tx);
    }
}

// ---- how it is drawn ----

/// The picture of a room: the one that the user has chosen, else the faces of those that are in it.
fn picture(s: &Screen, on: &Ground, room: &RoomItem) -> El {
    /// So many have room there.
    const MANY: usize = 4;
    if let Some(look) = &room.rules.look {
        return art::agent(s, &room.id, look, PICTURE);
    }
    let some = &room.agents[..room.agents.len().min(MANY)];
    let size = match some.len() {
        0 | 1 => 44.,
        2 => 32.,
        _ => 26.,
    };
    let face = |id: &String| agents::face(s, Some(id), id, size);
    let all = some.chunks(2).map(|two| row().gap(4.).children(two.iter().map(face)));
    col()
        .size(PICTURE, PICTURE)
        .center()
        .gap(4.)
        .radius(look::radius::CARD)
        .fill(on.said())
        .a11y_hidden()
        .children(all)
}

pub(super) fn looks(s: &Screen, on: &Ground, room: &RoomItem) -> El {
    let lang = on.lang;
    let open = s.room.settings.looks;
    let pencil = el()
        .key(LOOKS)
        .role("button")
        .label(lang.text("เปลี่ยนรูปของห้อง"))
        .help(lang.text("เปลี่ยนรูปของห้อง"))
        .expanded(open)
        .focusable(true)
        .tab_always(true)
        .size(28., 28.)
        .center()
        .radius(14.)
        .fill(on.button)
        .border(2., on.paper)
        .focus_ring(2., 0., on.focus())
        .hover_fill(on.touched(on.button))
        .press_fill(on.pressed(on.button))
        .on_press(|s: &mut Screen| s.room.settings.looks = !s.room.settings.looks)
        .child(rune::icon(&icons::RENAME, 14.).color(on.ink).a11y_hidden());
    // the pencil stands on the edge of the picture
    let picture = el()
        .size(PICTURE + 28., PICTURE + 10.)
        .child(el().absolute(14., 0.).child(picture(s, on, room)))
        .child(el().absolute(PICTURE, PICTURE - 18.).child(pencil));
    let own = room.rules.look.as_ref();
    let of = |one: fn(&str, &waja_protocol::Look) -> usize| own.map(|look| one(&room.id, look));
    let choices = open.then(|| {
        let back = parts::button(on, Kind::Plain, lang.text("ใช้ใบหน้าของสมาชิก"))
            .ghost()
            .small()
            .off(own.is_none())
            .on_press(|s: &mut Screen, tx: &mut Tx| s.changes_open_room(Change::Look(None), tx))
            .build();
        col()
            .items_center()
            .gap(8.)
            .children(art::choices(
                s,
                on,
                (of(art::face), of(art::color)),
                true,
                |s: &mut Screen, face, color, tx: &mut Tx| s.looks_like(face, color, tx),
            ))
            .child(back)
    });
    let why = wrong(on, s.room.settings.wrong(&room.id, Place::Look));
    col()
        .w_full()
        .items_center()
        .gap(12.)
        .child(picture)
        .children(choices)
        .children(why)
}

// ---- its texts ----

fn label(on: &Ground, name: &'static str) -> El {
    strong(on.lang.text(name), on.ink).a11y_hidden()
}

/// A text of one line, with its name above it.
fn one_line(s: &Screen, on: &Ground, room: &RoomItem, which: Text, name: &'static str, hint: &'static str) -> El {
    let lang = on.lang;
    let why = s.room.settings.wrong(&room.id, Place::Text(which));
    let input = s.settings_text(which, room, |edit| {
        TextInput::new(edit)
            .label(lang.text(name))
            .description(why.unwrap_or_default().to_owned())
            .placeholder(lang.text(hint))
            .invalid(why.is_some())
            .width(None)
            .on_edit_opt(move |s: &mut Screen| s.settings_edit(which))
            .on_change(move |s: &mut Screen, _: &mut Tx| s.settings_typed(which))
            .on_submit(move |s: &mut Screen, tx: &mut Tx| s.keeps_text(which, tx))
            .on_blur(move |s: &mut Screen, tx: &mut Tx| s.keeps_text(which, tx))
            .on_focus_change(move |s: &mut Screen, focused, tx: &mut Tx| {
                if !focused {
                    s.keeps_text(which, tx);
                }
            })
    });
    let input = parts::field(on, input).w_full();
    part()
        .child(label(on, name))
        .child(if which == Text::Name { input.key(NAME) } else { input })
        .children(wrong(on, why))
}

pub(super) fn name(s: &Screen, on: &Ground, room: &RoomItem) -> El {
    one_line(s, on, room, Text::Name, "ชื่อห้อง", "")
}

pub(super) fn title(s: &Screen, on: &Ground, room: &RoomItem) -> El {
    one_line(s, on, room, Text::Title, "คำอธิบายห้อง", "ห้องนี้มีไว้ทำอะไร")
}

pub(super) fn instructions(s: &Screen, on: &Ground, room: &RoomItem) -> El {
    const WHICH: Text = Text::Instructions;
    let lang = on.lang;
    let why = s.room.settings.wrong(&room.id, Place::Text(WHICH));
    let hint = lang.text("ทุกตัวในห้องทำตาม เริ่มจากงานถัดไป");
    let area = s.settings_text(WHICH, room, |edit| {
        TextArea::new(edit)
            .label(lang.text("คำสั่งของห้อง"))
            .description(why.unwrap_or(hint).to_owned())
            .placeholder(lang.text("เช่น ตอบเป็นภาษาไทย และบอกที่มาของตัวเลขเสมอ"))
            .invalid(why.is_some())
            .return_inserts_newline(true)
            .width(None)
            .auto_grow(3, 9)
            .scroll_bar_styled(on.bar())
            .on_edit_opt(|s: &mut Screen| s.settings_edit(WHICH))
            .on_change(|s: &mut Screen, _: &mut Tx| s.settings_typed(WHICH))
            .on_blur(|s: &mut Screen, tx: &mut Tx| s.keeps_text(WHICH, tx))
            .on_focus_change(|s: &mut Screen, focused, tx: &mut Tx| {
                if !focused {
                    s.keeps_text(WHICH, tx);
                }
            })
            .build(&on.kit)
            .fill(on.field)
    });
    part()
        .child(label(on, "คำสั่งของห้อง"))
        .child(area.w_full())
        .child(wrong(on, why).unwrap_or_else(|| lines(hint, on.mute).a11y_hidden()))
}

// ---- how the agents work together ----

fn no_reply(way: NoReply) -> &'static str {
    match way {
        NoReply::GoOn => "ไปต่อด้วยสิ่งที่มี",
        NoReply::Retry => "ลองอีกครั้งแล้วรอฉัน",
        NoReply::Wait => "รอฉัน",
    }
}

fn browses(who: RoomBrowser) -> &'static str {
    match who {
        RoomBrowser::Every => "ทุกตัว",
        RoomBrowser::Lead => "เฉพาะตัวหลัก",
        RoomBrowser::None => "ไม่ให้ใช้",
    }
}

/// One thing that is set: what it is at the left, and the control at the right.
pub(super) fn setting(on: &Ground, name: &'static str, control: El) -> El {
    row()
        .w_full()
        .min_h(40.)
        .px(AROUND)
        .gap(12.)
        .items_center()
        .child(strong(on.lang.text(name), on.ink).wrap().grow(1.).w(0.))
        .child(control)
}

pub(super) fn rules(s: &Screen, on: &Ground, room: &RoomItem) -> El {
    let lang = on.lang;
    let usual = RoomRules::default();
    let rules = &room.rules;
    let open = s.room.settings.list;
    let drops = |list: List, key: &'static str, name: &'static str, value: String| {
        let button = parts::drops(
            on,
            key,
            lang.text(name),
            value,
            open == Some(list),
            move |s: &mut Screen| {
                s.room.settings.list = Some(list);
            },
        );
        setting(on, name, button)
    };
    let old = (!s.shell.rooms_follow()).then(|| {
        let why = "ตัวดูแลงานที่เปิดอยู่เป็นรุ่นเก่า ค่าเหล่านี้มีผลหลังเปิด Waja ใหม่";
        lines(lang.text(why), on.wait).px(AROUND)
    });
    // the same rule as in a chat of such an agent
    let only_reads = |id: &String| {
        s.shell
            .agent(id)
            .is_some_and(|agent| agent.settings.files == Files::Read)
    };
    let lacks = s.studio.embedded
        && match rules.browser {
            RoomBrowser::Every => room.agents.iter().any(only_reads),
            RoomBrowser::Lead => room.lead.as_ref().is_some_and(only_reads),
            RoomBrowser::None => false,
        };
    let lacks = lacks.then(|| lines(lang.text("เอเจนต์ที่อ่านอย่างเดียวไม่ได้ใช้เบราว์เซอร์"), on.mute).px(AROUND));
    part()
        .gap(4.)
        .child(drops(
            List::NoReply,
            NO_REPLY,
            "เมื่อเอเจนต์ไม่ตอบ",
            lang.text(no_reply(rules.no_reply)).to_owned(),
        ))
        .child(drops(
            List::AtOnce,
            AT_ONCE,
            "ทำพร้อมกัน",
            lang.or_usual(rules.at_once, usual.at_once),
        ))
        .child(drops(
            List::Handoffs,
            HANDOFFS,
            "ส่งต่องานต่อคำขอ",
            lang.or_usual(rules.handoffs, usual.handoffs),
        ))
        .children(s.studio.embedded.then(|| {
            let who = lang.text(browses(rules.browser)).to_owned();
            drops(List::Browser, BROWSER, "เบราว์เซอร์", who)
        }))
        .children(lacks)
        .children(old)
        .children(wrong(on, s.room.settings.wrong(&room.id, Place::Rules)).map(|why| why.px(AROUND)))
}

/// The list that is open.
pub(in crate::views::room) fn overlay(s: &Screen, on: &Ground, over: &mut Vec<El>) {
    let settings = &s.room.settings;
    let (Some(room), Some(list), true, Sub::All) = (s.room_here(), settings.list, s.sees_settings(), settings.page)
    else {
        return;
    };
    let lang = on.lang;
    let usual = RoomRules::default();
    let rules = settings.will_be(room.item).rules;
    let menu = |key: &'static str, name: &'static str| {
        Menu::new(key)
            .open(true)
            .label(lang.text(name))
            .placement(Placement::BottomEnd)
            .on_close(|s: &mut Screen| s.room.settings.list = None)
    };
    let item = |name: String, is: bool, change: Change| {
        MenuItem::new(name)
            .radio(is)
            .on_select_tx(move |s: &mut Screen, tx: &mut Tx| s.chooses(change.clone(), tx))
    };
    let menu = match list {
        List::NoReply => [NoReply::GoOn, NoReply::Retry, NoReply::Wait].into_iter().fold(
            menu(NO_REPLY, "เมื่อเอเจนต์ไม่ตอบ"),
            |menu, way| {
                let name = lang.text(no_reply(way)).to_owned();
                menu.item(item(name, rules.no_reply == way, Change::NoReply(way)))
            },
        ),
        List::AtOnce => (1..=RoomRules::AT_ONCE).fold(menu(AT_ONCE, "ทำพร้อมกัน"), |menu, many| {
            let name = lang.or_usual(many, usual.at_once);
            menu.item(item(name, rules.at_once == many, Change::AtOnce(many)))
        }),
        List::Handoffs => RoomRules::HANDOFFS.into_iter().fold(
            menu(HANDOFFS, "ส่งต่องานต่อคำขอ"),
            |menu, many| {
                let name = lang.or_usual(many, usual.handoffs);
                menu.item(item(name, rules.handoffs == many, Change::Handoffs(many)))
            },
        ),
        List::Browser => [RoomBrowser::Every, RoomBrowser::Lead, RoomBrowser::None]
            .into_iter()
            .fold(menu(BROWSER, "เบราว์เซอร์"), |menu, who| {
                let name = lang.text(browses(who)).to_owned();
                menu.item(item(name, rules.browser == who, Change::Browser(who)))
            }),
    };
    menu.build_overlay(&on.kit, over);
}

/// A row that leads to a page of its own, with how much there is.
pub(super) fn leads(on: &Ground, key: &'static str, name: &'static str, says: String, page: Sub) -> El {
    row()
        .key(key)
        .role("button")
        .label(on.lang.text(name))
        .description(says.clone())
        .focusable(true)
        .tab_always(true)
        .w_full()
        .h(44.)
        .px(AROUND)
        .gap(10.)
        .items_center()
        .radius(look::radius::CONTROL)
        .focus_ring(2., -2., on.focus())
        .hover(on.hover())
        .press(on.press())
        .on_press(move |s: &mut Screen, tx: &mut Tx| {
            s.room.settings.page = page;
            s.room.settings.wrong = None;
            if tx.by_keys() {
                tx.focus_when_shown("room-settings-back", true);
            }
        })
        .child(strong(on.lang.text(name), on.ink).grow(1.).w(0.).a11y_hidden())
        .child(small(says, on.mute).truncate_fade().shrink().min_w(0.).a11y_hidden())
        .child(rune::icon(&icons::FOLD, 14.).color(on.icon_mute()).a11y_hidden())
}

/// What a page of the settings is about.
pub(super) fn about(on: &Ground, says: &'static str) -> El {
    text(on.lang.text(says))
        .font(look::META)
        .color(on.mute)
        .wrap()
        .w_full()
        .px(AROUND)
}
