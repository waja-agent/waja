//! The page of one chat: what it is called, what was said and done, what is to be decided, and the
//! field.

use std::path::PathBuf;

use rune::{Align, El, FileDialogError, FileDialogOptions, ScrollSpec, Tx, col, el, memo, row, text};
use rune_kit::{ScrollBar, TextArea};

use super::composer;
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

/// How wide the field gets with the room beside it, so that its box is a little wider than the words of
/// the conversation on both sides.
const WRITE: f32 = talk::ANSWER + 48.0;

/// Below this height the conversation needs the room of everything else.
const LOW: f32 = 640.0;

/// The conversation of a chat.
pub fn log(slot: Slot) -> String {
    format!("log-{slot}")
}

/// `touch` tells that no pointer can rest on anything, as on a phone.
/// `inset` is what the buttons of the window take of its head.
pub fn page(s: &Screen, look: &Look, dark: bool, size: (f32, f32), (narrow, touch): (bool, bool), inset: f32) -> El {
    let lang = look.window.lang;
    let on = &look.window;
    let chat = s.shell.shown().and_then(|slot| s.shell.chat(slot));
    let room = talk::margin(size.0);
    let empty = chat.is_none_or(|chat| chat.items.is_empty() && !chat.works());
    let centered = !narrow
        && empty
        && size.1 >= 560.
        && chat.is_none_or(|c| {
            !c.is_being_read()
                && card::failed(lang, c).is_none()
                && !asks_for_trust(c)
                && s.shell.closed(c.slot).is_none()
        });
    let talk = match chat {
        _ if centered => el(),
        Some(chat) if chat.is_being_read() => in_the_middle(small(lang.text(words::IS_READ), on.mute)),
        Some(chat) if !empty || card::failed(lang, chat).is_some() => talk::talk(s, chat, on, dark, size, touch),
        _ => nothing_yet(s, look, chat, room),
    };
    // a long note scrolls, and earlier where there is less room
    let note = |key, says: &str| parts::why(on, key, says, room).max_h(if size.1 < LOW { 44.0 } else { 84.0 });
    let foot = chat.map(|chat| foot(s, chat, look, room, note));
    let page = col()
        .w_full()
        .h_full()
        .children((empty && !s.studio.plain && !narrow).then(|| super::art::wallpaper(on, size, empty)))
        .child(head(s, on, chat, narrow, size.0, inset))
        .children(super::studio::roles(s, on, chat, size.0));
    let page = composer::drop_zone(page);
    let write = if let Some((c, q)) = chat.and_then(|c| Some((c, c.choice.as_ref()?))) {
        super::choice::panel(s, on, c.slot, q, size.1)
    } else {
        field(s, look, chat, size.1, size.0)
    };
    let note = s.note.as_ref().map(|says| note("note-window", says));
    if centered {
        let intro = col()
            .w_full()
            .max_w(WRITE)
            .px(16.)
            .gap(6.)
            .child(
                text(lang.text(words::EMPTY_ASKS))
                    .role("heading")
                    .font(look::TITLE)
                    .color(on.ink),
            )
            .child(
                small(
                    if s.voice.available {
                        lang.text("พิมพ์งานที่อยากทำ หรือกดไมค์แล้วพูด จบแล้วส่งอัตโนมัติ")
                    } else {
                        lang.text("เริ่มด้วยคำถาม เลือกโปรเจกต์ หรือเลือกบทบาทให้ Waja")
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
            .child(write.max_w(WRITE));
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
        .child(row().w_full().justify_center().child(write.max_w(WRITE)))
}

fn options(on: &Ground, chat: Option<&Chat>, width: f32) -> El {
    let lang = on.lang;
    let slot = chat.map(|c| c.slot);
    let mut bar = row().w_full().items_center().gap(8.).pt(6.);
    if width >= 510. {
        bar = bar.child(
            parts::button(on, Kind::Plain, lang.text("เขียนโค้ด"))
                .small()
                .icon(&icons::TERMINAL)
                .on_press(move |s: &mut Screen, tx: &mut Tx| s.insert(lang.text("ช่วยเขียนโค้ดสำหรับ "), tx))
                .build(),
        );
    }
    bar.children(chat.is_none_or(Chat::is_blank).then(|| {
        parts::button(on, Kind::Plain, lang.text(words::CHOOSE_FOLDER))
            .small()
            .icon(&icons::FOLDER)
            .on_press(move |_: &mut Screen, tx: &mut Tx| choose_folder(lang, slot, tx))
            .build()
    }))
    .child(
        parts::button(on, Kind::Plain, lang.text("เลือกเอเจนต์"))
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
        small(folder, colour).truncate_head()
    })
}

/// The folder before the title, by its own name. The whole of it is told to a screen reader, stands in
/// the panel of the files, and is shown here as long as another one can be chosen.
fn crumb(s: &Screen, on: &Ground, folder: &str, blank: bool) -> El {
    memo("folder", (folder, &s.home, on.mute, blank), || {
        let whole = parts::honest(&card::tilde(folder, &s.home));
        let name = whole.rsplit('/').find(|name| !name.is_empty() && !blank);
        let name = small(name.unwrap_or(&whole).to_string(), on.mute).truncate_head();
        row().role("group").label(whole.clone()).child(name.a11y_hidden())
    })
}

fn head(s: &Screen, on: &Ground, chat: Option<&Chat>, narrow: bool, width: f32, inset: f32) -> El {
    let lang = on.lang;
    let id = chat.and_then(|chat| chat.id.clone());
    let naming = s.naming.as_ref().filter(|naming| naming.is(&id, Place::Head));
    let title = match naming {
        Some(naming) => sure::name_field(on, naming).grow(1.0).w(0.0),
        None => {
            let title = chat.map_or_else(|| lang.text(words::NEW_CHAT).into(), |chat| card::title(lang, chat));
            let title = text(&title)
                .key("title")
                .role("heading")
                .font(if narrow {
                    look::strong(look::TEXT)
                } else {
                    look::medium(look::SMALL)
                })
                .color(on.ink)
                .truncate_middle();
            let folder = folder_of(s, chat);
            if narrow {
                let folder = folder_line(s, on, folder);
                col().grow(1.0).w(0.0).child(title).child(folder)
            } else {
                let way = (!folder.is_empty()).then(|| {
                    let folder = crumb(s, on, folder, chat.is_none_or(Chat::is_blank));
                    [
                        folder.max_w((width * 0.3).min(240.0)),
                        small("/", on.mute).a11y_hidden(),
                    ]
                });
                row()
                    .grow(1.0)
                    .w(0.0)
                    .items_center()
                    .gap(6.0)
                    .children(way.into_iter().flatten())
                    .child(title.shrink())
            }
        }
    };
    let lists = narrow.then(|| {
        parts::button(on, Kind::Plain, lang.text(words::ALL_CHATS))
            .ghost()
            .round(&icons::LIST)
            .on_press(|s: &mut Screen| s.lists = true)
            .build()
    });
    let mark = (!narrow && s.studio.hide_side).then(|| {
        parts::button(on, Kind::Plain, lang.text("แสดงแถบซ้าย"))
            .ghost()
            .round(&icons::SPLIT)
            .on_press(|s: &mut Screen| s.studio.hide_side = false)
            .build()
    });
    let goes = chat.is_some_and(|chat| s.shell.is_being_deleted(chat.slot));
    let menu = id
        .filter(|_| !goes && naming.is_none())
        .map(|id| sure::menu_button(on, &id));
    // beside the title where there is room, and at the edge where the thumb is
    let (beside, menu) = if narrow { (None, menu) } else { (menu, None) };
    let title = if beside.is_some() {
        title.gap(6.0).children(beside)
    } else {
        title
    };
    // one in which nothing was said is new already
    let new = narrow && chat.is_some_and(|chat| !chat.is_blank()) && naming.is_none();
    row()
        .key("head")
        .w_full()
        .min_h(48.0)
        .pl(if narrow { 12.0 } else { 16.0 + inset })
        .pr(if narrow { 12.0 } else { 10.0 })
        .py(if narrow { 8.0 } else { 4.0 })
        .gap(if narrow { 4.0 } else { 8.0 })
        .items_center()
        .window_drag_only()
        .children(lists)
        .children(mark)
        .child(title)
        .children(new.then(|| side::new(on, true)))
        .children(
            (narrow
                || chat.is_some_and(|c| !c.swarm.workers.is_empty())
                || super::studio::team_header(s.shell.draft(s.shell.shown())).is_some())
            .then(|| {
                let active = chat.map_or(0, |c| c.swarm.workers.iter().filter(|w| w.active()).count());
                let button = parts::button(
                    on,
                    Kind::Plain,
                    if active == 0 {
                        lang.text("ดูการทำงานของทีม").to_owned()
                    } else {
                        format!("Swarm · {active}")
                    },
                )
                .ghost();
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
        .children(
            chat.filter(|_| naming.is_none())
                .and_then(|chat| super::context::indicator(s, on, chat, narrow)),
        )
        .children(menu)
        .children((!narrow || width >= 600.).then(|| {
            parts::button(on, Kind::Plain, lang.text("ไฟล์และเบราว์เซอร์"))
                .ghost()
                .round(&icons::SPLIT)
                .on_press(|s: &mut Screen| s.toggle_panel())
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
    let lang = look.window.lang;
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
            .child(button(true, lang.text(words::TRUST), lang.trust(&shown)))
            .child(button(false, lang.text(words::DISTRUST), lang.distrust(&shown)))
    });
    parts::card(on)
        .role("group")
        .label(lang.text(words::TRUST_ASKS))
        .w_full()
        .max_w(talk::QUESTION)
        .gap(10.0)
        .child(strong(lang.text(words::TRUST_ASKS), on.ink))
        .child(lines(lang.text(words::TRUST_MEANS), on.ink))
        .children(rows)
}

// ---- a chat in which nothing was said ----

fn nothing_yet(s: &Screen, look: &Look, chat: Option<&Chat>, room: f32) -> El {
    let lang = look.window.lang;
    let on = &look.window;
    let slot = chat.map(|chat| chat.slot);
    let choose = chat.is_none_or(Chat::is_blank).then(|| {
        parts::button(on, Kind::Plain, lang.text(words::CHOOSE_FOLDER))
            .small()
            .icon(&icons::FOLDER)
            .on_press(move |_: &mut Screen, tx: &mut Tx| choose_folder(lang, slot, tx))
            .build()
    });
    let folder = card::tilde(folder_of(s, chat), &s.home);
    let folder = memo("works-in", (&folder, on.mute, lang), || {
        lines(format!("{} {}", lang.text(words::IN), parts::honest(&folder)), on.mute)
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
                text(lang.text(words::EMPTY_ASKS))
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
fn choose_folder(lang: crate::language::Language, slot: Option<Slot>, tx: &mut Tx) {
    folder_dialog(lang, tx, move |s: &mut Screen, path, tx| {
        // the dialog may have been open while the first message went out
        let begun = |slot| s.shell.chat(slot).is_none_or(|chat| !chat.is_blank());
        if slot.or(s.shell.shown()).is_some_and(begun) {
            s.note = Some(lang.text(words::FOLDER_TOO_LATE).into());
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
pub(super) fn folder_dialog(
    lang: crate::language::Language,
    tx: &mut Tx,
    then: impl FnOnce(&mut Screen, String, &mut Tx) + 'static,
) {
    let options = FileDialogOptions {
        title: lang.text(words::CHOOSE_FOLDER).into(),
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
    let lang = look.window.lang;
    let on = &look.window;
    let slot = chat.slot;
    let mut foot = col().key("foot").w_full().gap(6.0);
    if let Some(says) = &chat.note {
        foot = foot.child(note("note-chat", lang.text(says)));
    }
    if chat.copied {
        foot = foot.child(
            line(room)
                .child(parts::icon(&icons::DONE, on.good))
                .child(wide(lang.text(words::COPIED), on)),
        );
    }
    if chat.has_old_settings() && !chat.works() {
        let key = format!("renew-{slot}");
        let own = key.clone();
        let renew = parts::button(on, Kind::Plain, lang.text(words::RENEW))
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
            .child(lines(lang.text(words::OLD_SETTINGS), on.ink))
            .child(lines(lang.text(words::RENEW_ENDS), on.mute));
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
    let lang = look.window.lang;
    let on = &look.write;
    let foot = |what: El, status: Option<String>| {
        col()
            .key("write")
            .w_full()
            .px(12.0)
            .pt(8.0)
            .pb(12.0)
            .gap(4.0)
            .children(status.map(|says| lines(says, on.mute).w_full().px(10.0)))
            .child(what)
    };
    if let Some((chat, closed)) = chat.and_then(|chat| Some((chat, s.shell.closed(chat.slot)?))) {
        return foot(shut(&look.panel, chat.slot, closed), None);
    }
    let works = chat.is_some_and(Chat::works);
    let status = chat.filter(|c| c.works()).map(|c| {
        if c.turn_access_pending() {
            lang.text(words::ASKS_UPDATING).into()
        } else {
            super::permissions::mode_notice(s, on).unwrap_or_else(|| lang.text(words::QUEUES).into())
        }
    });
    let suggestion = s.follow_up_text();
    let hint = if works {
        lang.text(words::MESSAGE_HINT_BUSY)
    } else {
        suggestion.unwrap_or_else(|| lang.text(words::MESSAGE_HINT))
    };
    let (area, focused, empty) = s.typed(|edit| {
        let area = TextArea::new(edit)
            .label(lang.text(words::MESSAGE))
            .placeholder(hint)
            .width(None)
            .plain()
            .auto_grow(1, most_lines(high))
            .scroll_bar_styled(on.bar())
            .on_edit(Screen::edit)
            .on_change(Screen::has_typed)
            .on_submit(Screen::send)
            .on_key_preview(Screen::follow_up_key);
        // The suggestion wraps inside the editor and stays out of its value until Tab.
        let area = if suggestion.is_some() {
            let mut kit = on.kit.clone();
            kit.c.text_faint = look::toward(on.paper, on.mute, if kit.dark { 0.58 } else { 0.36 });
            area.description(if lang.english() {
                "Tab to accept the suggestion, Escape to dismiss"
            } else {
                "กด Tab เพื่อใช้คำแนะนำ หรือ Esc เพื่อซ่อน"
            })
            .build(&kit)
        } else {
            let mut kit = on.kit.clone();
            kit.c.text_faint = on.faint;
            area.build(&kit)
        };
        (area, edit.focused, edit.text.trim().is_empty())
    });
    let empty = empty && s.shell.composer().files.is_empty();
    let edge = if focused {
        look::toward(on.line, on.edge, 0.28)
    } else {
        on.line
    };
    let frame = on.raised(
        col()
            .w_full()
            .radius(look::radius::ROW)
            .fill(on.paper)
            .border(0.5, edge),
    );
    let stop = chat.filter(|chat| matches!(chat.work, Work::Busy { .. })).map(|chat| {
        let slot = chat.slot;
        let glyph = el().size(10., 10.).radius(1.5).fill(on.paper);
        parts::plate(on, true, lang.text(words::STOP), glyph)
            .key("stop-work")
            .on_press(move |s: &mut Screen, tx: &mut Tx| {
                s.act(Action::Stop { slot }, tx);
                s.back_to_field(tx);
            })
    });
    if let Some(meter) = &s.voice.meter {
        let compact = (high < LOW || works) && width >= 510.;
        let field = col()
            .w_full()
            .gap(4.)
            .children(composer::menu(s, on, high))
            .child(super::voice::recording(s, on, meter, compact, width, stop));
        return foot(field, None);
    }
    let send = (!empty || stop.is_none()).then(|| {
        let glyph = rune::icon(&icons::SEND, 16.);
        parts::plate(on, !empty, lang.text(words::SEND), glyph).on_press(|s: &mut Screen, tx: &mut Tx| {
            s.send(tx);
            s.back_to_field(tx);
        })
    });
    if high < LOW && width >= 520. {
        let field = row()
            .key("compact-controls")
            .w_full()
            .min_h(52.)
            .gap(8.)
            .items_end()
            .child(composer::add(s, on))
            .child(composer::mode(s, on, true))
            .child(super::permissions::button(s, on, true))
            .child(super::picker::button(s, on, width.min(420.)))
            .child(area.key(FIELD).grow(1.).w(0.))
            .children(s.voice.available.then(|| super::voice::start(s, on)))
            .children(send)
            .children(stop);
        let field = frame
            .gap(4.)
            .px(7.)
            .py(4.)
            .children(composer::menu(s, on, high))
            .children(composer::tray(s, on))
            .children(super::voice::inline(s, on))
            .child(field);
        return foot(field, status);
    }
    // The mic, Send and Stop can all be present beside the pickers.
    let tight = width < 400. && s.voice.available && send.is_some() && stop.is_some();
    let bar = row()
        .w_full()
        .h(44.)
        .px(if tight { 6. } else { 8. })
        .gap(2.)
        .items_center()
        .child(composer::add(s, on))
        .child(composer::mode(s, on, width < 540.))
        .child(super::permissions::button(s, on, width < 640.))
        .child(super::picker::button(s, on, width))
        .child(el().grow(1.))
        .children(s.voice.available.then(|| super::voice::start(s, on)))
        .children(send)
        .children(stop);
    let above = [
        composer::menu(s, on, high),
        composer::tray(s, on),
        super::voice::inline(s, on),
    ];
    let above = above.iter().any(Option::is_some).then(|| {
        let above = above.into_iter().flatten();
        col().w_full().px(8.).pt(8.).gap(4.).children(above)
    });
    let field = frame
        .children(above)
        .child(col().w_full().pl(6.).pr(2.).pt(6.).child(area.key(FIELD).w_full()))
        .child(bar);
    foot(field, status)
}

/// Where the field would be, why there is none.
fn shut(on: &Ground, slot: Slot, closed: Closed) -> El {
    let lang = on.lang;
    let (icon, says) = match closed {
        Closed::Elsewhere => (&icons::TERMINAL, lang.text(words::OPEN_ELSEWHERE)),
        Closed::ToTerminal => (&icons::TERMINAL, lang.text(words::CLOSES_FOR_TERMINAL)),
        Closed::Moving => (&icons::FOLDER, lang.text("กำลังย้ายแชท")),
        Closed::Deleted => (&icons::DELETE, lang.text(words::IS_DELETED)),
    };
    let again = (closed == Closed::Elsewhere).then(|| {
        parts::button(on, Kind::Plain, lang.text(words::LOOK_AGAIN))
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
        .radius(look::radius::ROW)
        .fill(on.paper)
        .child(parts::icon(icon, on.mute))
        .child(text(says).font(look::TEXT).color(on.ink).wrap().grow(1.0).w(0.0))
        .children(again)
}
