//! The page of one chat: what it is called, what was said and done, what is to be decided, and the
//! field.

use std::path::PathBuf;

use rune::{Align, El, FileDialogError, FileDialogOptions, ScrollSpec, Tx, col, el, memo, row, text};
use rune_kit::{ScrollBar, TextArea};

use super::parts::{self, Kind, icons, lines, small, strong};
use super::side;
use super::sure::{self, Place};
use super::talk;
use super::window::Screen;
use crate::card;
use crate::chat::{Chat, From, Slot, Work};
use crate::look::{self, Ground, Look};
use crate::shell::{Action, Closed};
use crate::words;

/// The field for a message.
pub const FIELD: &str = "message";

/// Below this height the conversation needs the room of everything else.
const LOW: f32 = 640.0;

/// The conversation of a chat.
pub fn log(slot: Slot) -> String {
    format!("log-{slot}")
}

pub fn page(s: &Screen, look: &Look, dark: bool, size: (f32, f32), narrow: bool) -> El {
    let on = &look.window;
    let chat = s.shell.shown().and_then(|slot| s.shell.chat(slot));
    let room = talk::margin(size.0);
    let empty = chat.is_none_or(|chat| chat.items.is_empty() && !chat.works());
    let centered = !narrow
        && empty
        && size.1 >= 560.
        && chat.is_none_or(|c| {
            !c.is_being_read() && card::failed(c).is_none() && !asks_for_trust(c) && s.shell.closed(c.slot).is_none()
        });
    let talk = match chat {
        _ if centered => el(),
        Some(chat) if chat.is_being_read() => in_the_middle(small(words::IS_READ, on.mute)),
        Some(chat) if !empty || card::failed(chat).is_some() => talk::talk(s, chat, on, dark, size),
        _ => nothing_yet(s, look, chat, room),
    };
    // a long note scrolls, and earlier where there is less room
    let note = |key, says: &str| parts::why(on, key, says, room).max_h(if size.1 < LOW { 44.0 } else { 84.0 });
    let foot = chat.map(|chat| foot(s, chat, look, room, note));
    let page = col()
        .w_full()
        .h_full()
        .children((empty && !s.studio.plain && !narrow).then(|| super::art::wallpaper(on, size, empty)))
        .child(head(s, on, chat, narrow))
        .children(super::studio::roles(s, on, chat, size.0));
    let write = field(s, look, chat, size.1, size.0);
    let note = s.note.as_ref().map(|says| note("note-window", says));
    if centered {
        let intro = col()
            .w_full()
            .max_w(704.)
            .px(16.)
            .gap(6.)
            .child(text(words::EMPTY_ASKS).role("heading").font(look::TITLE).color(on.ink))
            .child(
                small(
                    if s.voice.available {
                        "พิมพ์งานที่อยากทำ หรือพูดภาษาไทยแล้วตรวจข้อความก่อนส่ง"
                    } else {
                        "เริ่มด้วยคำถาม เลือกโปรเจกต์ หรือเลือกบทบาทให้ Waja"
                    },
                    on.mute,
                )
                .w_full()
                .wrap(),
            )
            .child(options(on, chat, size.0));
        let welcome = col()
            .w_full()
            .min_h_frac(1.)
            .items_center()
            .justify_center()
            .gap(6.)
            .py(16.)
            .child(intro)
            .children(foot)
            .children(note)
            .child(write.max_w(704.));
        return page.child(
            col()
                .key("nothing")
                .w_full()
                .grow(1.)
                .min_h(0.)
                .scroll(ScrollSpec::default())
                .drawn_rect_into(&s.view)
                .child(welcome)
                .scroll_bar_styled(on.bar()),
        );
    }
    page.child(col().key("talk").w_full().grow(1.).min_h(0.).child(talk))
        .children(foot)
        .children(note)
        .child(row().w_full().justify_center().child(write.max_w(800.)))
}

fn options(on: &Ground, chat: Option<&Chat>, width: f32) -> El {
    let slot = chat.map(|c| c.slot);
    let mut bar = row().w_full().items_center().gap(8.).pt(6.);
    if width >= 510. {
        bar = bar.child(
            parts::button(on, Kind::Plain, "เขียนโค้ด")
                .small()
                .icon(&icons::TERMINAL)
                .on_press(|s: &mut Screen, tx: &mut Tx| s.insert("ช่วยเขียนโค้ดสำหรับ ", tx))
                .build(),
        );
    }
    bar.children(chat.is_none_or(Chat::is_blank).then(|| {
        parts::button(on, Kind::Plain, words::CHOOSE_FOLDER)
            .small()
            .icon(&icons::FOLDER)
            .on_press(move |_: &mut Screen, tx: &mut Tx| choose_folder(slot, tx))
            .build()
    }))
    .child(
        parts::button(on, Kind::Plain, "เลือกเอเจนต์")
            .small()
            .icon(&icons::BOT)
            .on_press(|s: &mut Screen, tx: &mut Tx| s.visit(super::studio::View::Agents, tx))
            .build(),
    )
}

fn in_the_middle(what: El) -> El {
    col().w_full().h_full().center().padding(16.0).child(what)
}

// ---- above ----

/// The folder where the next message would work.
fn folder_of<'a>(s: &'a Screen, chat: Option<&'a Chat>) -> &'a str {
    chat.map_or(&s.shell.settings().folder, |chat| &chat.cwd)
}

/// A folder in one line. Its end tells it from others, so that stays.
fn folder_line(s: &Screen, on: &Ground, folder: &str) -> El {
    let colour = on.mute;
    memo("folder", (folder, &s.home, colour), || {
        let folder = parts::honest(&card::tilde(folder, &s.home));
        small(&folder, colour)
            .truncate_head()
            .help_when_truncated(parts::loose(&folder))
    })
}

fn head(s: &Screen, on: &Ground, chat: Option<&Chat>, narrow: bool) -> El {
    let id = chat.and_then(|chat| chat.id.clone());
    let naming = s.naming.as_ref().filter(|naming| naming.is(&id, Place::Head));
    let title = match naming {
        Some(naming) => sure::name_field(on, naming).grow(1.0).w(0.0),
        None => {
            let title = chat.map_or_else(|| words::NEW_CHAT.into(), card::title);
            col()
                .grow(1.0)
                .w(0.0)
                .child(
                    text(&title)
                        .key("title")
                        .role("heading")
                        .font(look::strong(look::TEXT))
                        .color(on.ink)
                        .truncate_middle()
                        .help_when_truncated(parts::loose(&title)),
                )
                .child(folder_line(s, on, folder_of(s, chat)))
        }
    };
    let lists = narrow.then(|| {
        parts::button(on, Kind::Plain, words::ALL_CHATS)
            .small()
            .round(&icons::LIST)
            .on_press(|s: &mut Screen| s.lists = true)
            .build()
    });
    let mark = (!narrow && s.studio.hide_side).then(|| {
        parts::button(on, Kind::Plain, "แสดงแถบซ้าย")
            .small()
            .round(&icons::SPLIT)
            .on_press(|s: &mut Screen| s.studio.hide_side = false)
            .build()
    });
    let goes = chat.is_some_and(|chat| s.shell.is_being_deleted(chat.slot));
    let menu = id.filter(|_| !goes && naming.is_none());
    // one in which nothing was said is new already
    let new = narrow && chat.is_some_and(|chat| !chat.is_blank()) && naming.is_none();
    row()
        .key("head")
        .w_full()
        .px(if narrow { 12.0 } else { 20.0 })
        .py(12.0)
        .gap(if narrow { 8.0 } else { 12.0 })
        .items_center()
        .window_drag_only()
        .children(lists)
        .children(mark)
        .child(title)
        .children(new.then(|| side::new(on, narrow)))
        .children(
            (narrow
                || chat.is_some_and(|c| !c.swarm.workers.is_empty())
                || s.shell.draft(s.shell.shown()).starts_with("@ทีม "))
            .then(|| {
                let active = chat.map_or(0, |c| c.swarm.workers.iter().filter(|w| w.active()).count());
                let button = parts::button(
                    on,
                    Kind::Plain,
                    if active == 0 {
                        "ดูการทำงานของทีม".to_owned()
                    } else {
                        format!("Swarm · {active}")
                    },
                )
                .small();
                let button = if narrow || active == 0 {
                    button.round(&super::dashboard::ICON)
                } else {
                    button.icon(&super::dashboard::ICON)
                };
                button
                    .on_press(|s: &mut Screen, tx: &mut Tx| s.visit(super::studio::View::Dashboard, tx))
                    .build()
            }),
        )
        .children(menu.map(|id| sure::menu_button(on, &id)))
        .children((!narrow).then(|| {
            parts::button(on, Kind::Plain, "ไฟล์และเบราว์เซอร์")
                .small()
                .round(&icons::SPLIT)
                .on_press(|s: &mut Screen| {
                    s.studio.panel = if s.studio.panel.is_none() {
                        Some(super::panel::Tab::Files)
                    } else {
                        None
                    }
                })
                .build()
        }))
}

// ---- the files of a project ----

fn undecided(chat: &Chat) -> impl Iterator<Item = &str> {
    let open = chat.folders.iter().filter(|folder| folder.trust.is_none());
    open.map(|folder| folder.path.as_str())
}

pub fn asks_for_trust(chat: &Chat) -> bool {
    undecided(chat).next().is_some()
}

/// The project folders that nobody has decided on, each for itself. They stand in the conversation, where
/// a question does, so they take no room from it and move nothing that is read.
pub fn trust(s: &Screen, look: &Look, chat: &Chat) -> El {
    let on = &look.panel;
    let rows = undecided(chat).map(|path| {
        let shown = card::tilde(path, &s.home);
        // neither stands out: to say yes lets the files of the folder run programs
        let button = |on_: bool, name: &'static str, says: String| {
            let key = format!("{name}-{path}");
            let (folder, own) = (path.to_string(), key.clone());
            let button = parts::button(on, Kind::Plain, name)
                .small()
                .on_press(move |s: &mut Screen, tx: &mut Tx| {
                    if s.is_meant(&own, tx) {
                        let folder = folder.clone();
                        s.act(Action::Trust { folder, on: on_ }, tx);
                        s.back_to_field(tx);
                    }
                })
                .build()
                .label(says);
            s.careful(button, &key, Some(&s.view))
        };
        row()
            .key(format!("trust-{path}"))
            .w_full()
            .gap(8.0)
            .items_center()
            .child(
                el().grow(1.0)
                    .w(0.0)
                    .child(parts::folder_text(on, &format!("trusts-{path}"), &shown)),
            )
            .child(button(true, words::TRUST, words::trust(&shown)))
            .child(button(false, words::DISTRUST, words::distrust(&shown)))
    });
    parts::card(on)
        .role("group")
        .label(words::TRUST_ASKS)
        .w_full()
        .max_w(talk::QUESTION)
        .gap(10.0)
        .child(strong(words::TRUST_ASKS, on.ink))
        .child(lines(words::TRUST_MEANS, on.ink))
        .children(rows)
}

// ---- a chat in which nothing was said ----

fn nothing_yet(s: &Screen, look: &Look, chat: Option<&Chat>, room: f32) -> El {
    let on = &look.window;
    let slot = chat.map(|chat| chat.slot);
    let choose = chat.is_none_or(Chat::is_blank).then(|| {
        parts::button(on, Kind::Plain, words::CHOOSE_FOLDER)
            .small()
            .icon(&icons::FOLDER)
            .on_press(move |_: &mut Screen, tx: &mut Tx| choose_folder(slot, tx))
            .build()
    });
    let folder = card::tilde(folder_of(s, chat), &s.home);
    let folder = memo("works-in", (&folder, on.mute), || {
        lines(format!("{} {}", words::IN, parts::honest(&folder)), on.mute)
            .wrap_anywhere()
            .align(Align::Center)
    });
    let trust = chat.filter(|chat| asks_for_trust(chat)).map(|chat| {
        let card = trust(s, look, chat);
        row().w_full().px(room).pt(22.0).justify_center().child(card)
    });
    let nothing = in_the_middle(
        col()
            .w_full()
            .max_w(440.0)
            .gap(12.0)
            .items_center()
            .child(parts::mark(on, 44.0).a11y_hidden())
            .child(
                text(words::EMPTY_ASKS)
                    .role("heading")
                    .font(look::HEAD)
                    .color(on.ink)
                    .align(Align::Center),
            )
            .child(folder)
            .children(choose),
    );
    let all = col().w_full().min_h_frac(1.0).children(trust).child(nothing.grow(1.0));
    col()
        .key("nothing")
        .w_full()
        .h_full()
        .scroll(ScrollSpec { stick_bottom: false })
        .drawn_rect_into(&s.view)
        .child(all)
        .scroll_bar_styled(on.bar())
}

/// Lets the user choose the folder of a chat in which nothing was said, or of one that is not there yet.
fn choose_folder(slot: Option<Slot>, tx: &mut Tx) {
    folder_dialog(tx, move |s: &mut Screen, path, tx| {
        // the dialog may have been open while the first message went out
        let begun = |slot| s.shell.chat(slot).is_none_or(|chat| !chat.is_blank());
        if slot.or(s.shell.shown()).is_some_and(begun) {
            s.note = Some(words::FOLDER_TOO_LATE.into());
            return;
        }
        let action = match slot {
            Some(slot) => Action::SetChatFolder { slot, path },
            None => Action::NewChat {
                from: From::Window,
                cwd: Some(path),
            },
        };
        s.act(action, tx);
        tx.focus_when_shown(FIELD, false);
    });
}

/// Opens the dialog of the system for a folder, and does something with the one that is chosen.
pub(super) fn folder_dialog(tx: &mut Tx, then: impl FnOnce(&mut Screen, String, &mut Tx) + 'static) {
    let options = FileDialogOptions {
        title: words::CHOOSE_FOLDER.into(),
        ..FileDialogOptions::default()
    };
    tx.open_folder(
        options,
        move |s: &mut Screen, chosen: Result<Option<PathBuf>, FileDialogError>, tx: &mut Tx| match chosen {
            Ok(Some(path)) => then(s, path.to_string_lossy().into_owned(), tx),
            Ok(None) => {} // they thought better of it
            Err(why) => s.note = Some(why.to_string()),
        },
    );
}

// ---- between the conversation and the field ----

/// What goes on, and what there is to be told of the chat as a whole.
fn foot(s: &Screen, chat: &Chat, look: &Look, room: f32, note: impl Fn(&'static str, &str) -> El) -> El {
    let on = &look.window;
    let slot = chat.slot;
    let mut foot = col().key("foot").w_full().gap(6.0);
    if let Some(says) = &chat.note {
        foot = foot.child(note("note-chat", says));
    }
    if chat.copied {
        foot = foot.child(
            line(room)
                .child(parts::icon(&icons::DONE, on.good))
                .child(wide(words::COPIED, on)),
        );
    }
    if chat.has_old_settings() && !chat.works() {
        let key = format!("renew-{slot}");
        let own = key.clone();
        let renew = parts::button(on, Kind::Plain, words::RENEW)
            .small()
            .on_press(move |s: &mut Screen, tx: &mut Tx| {
                if s.is_meant(&own, tx) {
                    s.act(Action::Renew { slot }, tx);
                    s.back_to_field(tx);
                }
            })
            .build();
        let renew = s.careful(renew, &key, None); // it ends what runs there
        let says = col()
            .grow(1.0)
            .w(0.0)
            .child(lines(words::OLD_SETTINGS, on.ink))
            .child(lines(words::RENEW_ENDS, on.mute));
        foot = foot.child(line(room).child(says).child(renew));
    }
    foot
}

fn line(room: f32) -> El {
    row().w_full().px(room).gap(10.0).items_center()
}

fn wide(words: &'static str, on: &Ground) -> El {
    small(words, on.ink).wrap().grow(1.0).w(0.0)
}

// ---- the field ----

/// How many lines of a message are seen at once. In a low window the conversation needs the room.
fn most_lines(high: f32) -> usize {
    (((high - 380.0) / 40.0) as usize).clamp(2, 8)
}

fn field(s: &Screen, look: &Look, chat: Option<&Chat>, high: f32, width: f32) -> El {
    let on = &look.window;
    let foot = |what: El, below: Option<&'static str>| {
        col()
            .key("write")
            .w_full()
            .px(16.0)
            .pt(10.0)
            .pb(10.0)
            .gap(4.0)
            .child(what)
            .child(
                el().w_full()
                    .min_h(21.0)
                    .px(18.0)
                    .children(below.map(|says| lines(says, on.mute))),
            )
    };
    if let Some((chat, closed)) = chat.and_then(|chat| Some((chat, s.shell.closed(chat.slot)?))) {
        return foot(shut(&look.panel, chat.slot, closed), None);
    }
    let works = chat.is_some_and(Chat::works);
    let hint = if works {
        words::MESSAGE_HINT_BUSY
    } else {
        words::MESSAGE_HINT
    };
    let (area, focused, empty) = s.typed(|edit| {
        let area = TextArea::new(edit)
            .label(words::MESSAGE)
            .placeholder(hint)
            .width(None)
            .plain()
            .auto_grow(1, most_lines(high))
            .scroll_bar_styled(on.bar())
            .on_edit(Screen::edit)
            .on_change(Screen::has_typed)
            .on_submit(Screen::send)
            .build(&on.kit);
        (area, edit.focused, edit.text.trim().is_empty())
    });
    let stop = chat.filter(|chat| matches!(chat.work, Work::Busy { .. })).map(|chat| {
        let slot = chat.slot;
        el().key("stop-work")
            .role("button")
            .label(words::STOP)
            .focusable(true)
            .tab_always(true)
            .size(32., 32.)
            .center()
            .radius(7.)
            .fill(on.ink)
            .hover_fill(look::toward(on.ink, on.paper, 0.14))
            .press_fill(look::toward(on.ink, on.paper, 0.22))
            .child(el().size(11., 11.).radius(1.).fill(on.paper))
            .on_press(move |s: &mut Screen, tx: &mut Tx| {
                s.act(Action::Stop { slot }, tx);
                s.back_to_field(tx);
            })
    });
    let send = (!empty || stop.is_none()).then(|| {
        parts::button(on, Kind::First, words::SEND)
            .small()
            .round(&icons::SEND)
            .off(empty)
            .on_press(|s: &mut Screen, tx: &mut Tx| {
                s.send(tx);
                s.back_to_field(tx);
            })
            .build()
            .radius(7.)
    });
    if high < LOW {
        let field = row()
            .w_full()
            .min_h(52.)
            .pl(10.)
            .pr(4.)
            .py(4.)
            .gap(8.)
            .items_end()
            .radius(11.)
            .fill(on.paper)
            .border(1., if focused { on.mute } else { on.edge })
            .child(area.key(FIELD).grow(1.).w(0.))
            .children(s.voice.available.then(|| super::voice::start(s, on)))
            .children(send)
            .children(stop);
        return foot(field, Some(if works { words::QUEUES } else { words::SEND_KEYS }));
    }
    let model = s
        .shell
        .setup()
        .map(|v| v.model.as_str())
        .filter(|m| !m.is_empty())
        .unwrap_or(words::MODEL);
    let models = row()
        .role("button")
        .label(format!("{model} · {}", words::CHANGE_MODEL))
        .focusable(true)
        .h(34.)
        .min_w(45.)
        .max_w((width - 320.).clamp(64., 192.))
        .px(6.)
        .gap(4.)
        .radius(8.)
        .items_center()
        .hover_fill(on.touched(on.field))
        .on_press(|s: &mut Screen, tx: &mut Tx| {
            s.act(Action::Page(crate::shell::Page::Setup), tx);
            s.unfold(Some(crate::shell::Step::Model), tx);
        })
        .child(
            small(model, on.ink)
                .truncate_middle()
                .help_when_truncated(parts::loose(model)),
        )
        .child(rune::icon(&icons::UNFOLDED, 14.).color(on.mute));
    let bar = row()
        .w_full()
        .gap(6.)
        .items_center()
        .child(
            parts::button(on, Kind::Plain, "เพิ่มเครื่องมือ")
                .small()
                .round(&icons::NEW)
                .on_press(|s: &mut Screen, tx: &mut Tx| s.visit(super::studio::View::Abilities, tx))
                .build()
                .fill(on.paper),
        )
        .children((width >= 410.).then(|| {
            let team = s.shell.draft(s.shell.shown()).starts_with("@ทีม ");
            row()
                .role("button")
                .label(if team {
                    "ทีมสำหรับข้อความนี้"
                } else {
                    "เอเจนต์สำหรับข้อความนี้"
                })
                .focusable(true)
                .tab_always(true)
                .h(34.)
                .px(6.)
                .gap(5.)
                .items_center()
                .radius(7.)
                .hover_fill(on.touched(on.paper))
                .on_press(|s: &mut Screen, tx: &mut Tx| s.visit(super::studio::View::Agents, tx))
                .child(small(if team { "ทีม" } else { "เอเจนต์" }, on.mute))
                .child(rune::icon(&icons::UNFOLDED, 14.).color(on.mute))
        }))
        .child(models)
        .child(el().grow(1.))
        .children(s.voice.available.then(|| super::voice::start(s, on)))
        .children(send)
        .children(stop);
    let field = col()
        .w_full()
        .px(10.)
        .py(7.)
        .gap(5.)
        .radius(11.)
        .fill(on.paper)
        .border(1., if focused { on.mute } else { on.edge })
        .child(area.key(FIELD).w_full())
        .child(bar);
    foot(field, Some(if works { words::QUEUES } else { words::SEND_KEYS }))
}

/// Where the field would be, why there is none.
fn shut(on: &Ground, slot: Slot, closed: Closed) -> El {
    let (icon, says) = match closed {
        Closed::Elsewhere => (&icons::TERMINAL, words::OPEN_ELSEWHERE),
        Closed::ToTerminal => (&icons::TERMINAL, words::CLOSES_FOR_TERMINAL),
        Closed::Deleted => (&icons::DELETE, words::IS_DELETED),
    };
    let again = (closed == Closed::Elsewhere).then(|| {
        parts::button(on, Kind::Plain, words::LOOK_AGAIN)
            .small()
            .on_press(move |s: &mut Screen, tx: &mut Tx| s.act(Action::Show { slot }, tx))
            .build()
    });
    row()
        .key("shut")
        .w_full()
        .min_h(52.0)
        .px(16.0)
        .py(8.0)
        .gap(10.0)
        .items_center()
        .radius(26.0)
        .fill(on.paper)
        .child(parts::icon(icon, on.mute))
        .child(text(says).font(look::TEXT).color(on.ink).wrap().grow(1.0).w(0.0))
        .children(again)
}
