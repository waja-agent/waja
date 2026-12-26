//! The page of one chat: what it is called, what was said and done, what is to be decided, and the
//! field.
//!
//! The head, the field and the page of a new chat are adapted from opencode's desktop app (MIT,
//! Copyright (c) 2026 Anomaly).

use std::path::PathBuf;

use rune::{Align, El, FileDialogError, FileDialogOptions, ScrollSpec, Tx, col, el, memo, row, text};
use rune_kit::{ScrollBar, TextArea};

use super::choice;
use super::composer;
use super::dock;
use super::parts::{self, Kind, icons, line, lines, small, strong};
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

/// What stays free beside the field and below it.
const BESIDE: f32 = 12.0;

/// How wide the field gets with the room beside it: its box is 720 points wide.
const WRITE: f32 = 720.0 + 2.0 * BESIDE;

/// The same in a new chat, which has nothing but the field.
const BEGIN: f32 = 880.0 + 2.0 * BESIDE;

/// The key of a chat with its head and its field.
pub(super) const PANE: &str = "chat-pane";
/// How much of the height is above the name of the app in a new chat, and how high its head is.
const ABOVE: f32 = 0.25375;
const HEAD: f32 = 48.0;

/// Below this height the conversation needs the room of everything else.
const LOW: f32 = 640.0;
/// How high the field for a message is with one line in it.
pub(super) const LEAST: f32 = 89.0;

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
    let place = place(s, on, chat, size.0);
    let page = col()
        .w_full()
        .h_full()
        .child(head(s, on, chat, (narrow, centered && place.is_some()), size.0, inset))
        .children(super::agents::band(s, on, chat))
        .children(super::studio::roles(s, on, chat, size.0));
    let page = composer::drop_zone(page);
    let write = match chat.and_then(|chat| dock(s, look, chat, size)) {
        // nobody is recorded without seeing it
        Some(dock) if s.voice.meter.is_some() => col().w_full().child(dock).child(field(s, look, chat, size.1, size.0)),
        Some(dock) => dock,
        None => field(s, look, chat, size.1, size.0),
    };
    let note = s.note.as_ref().map(|says| note("note-window", says));
    if centered {
        let name = row()
            .role("heading")
            .label(lang.text(words::EMPTY_ASKS))
            .w_full()
            .justify_center()
            .child(super::art::wordmark(on, (0.8 * (size.0 - 48.).min(720.)) * 42. / 234.));
        let begin = col()
            .w_full()
            .max_w(BEGIN)
            .child(name)
            .child(el().h(32. - 8.))
            .children(foot)
            .children(note)
            .child(write)
            .children(place)
            .children(super::studio::examples(s, on, chat).map(|all| all.mt(20.)));
        let welcome = col()
            .w_full()
            .items_center()
            .px(24. - BESIDE)
            .pt((ABOVE * size.1 - HEAD).max(0.))
            .pb(16.)
            .child(begin);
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

/// What the user has to decide, in the place of the field. It comes before a message.
fn dock(s: &Screen, look: &Look, chat: &Chat, (wide, high): (f32, f32)) -> Option<El> {
    if s.shell.closed(chat.slot).is_some() {
        return None;
    }
    let high = high - HEAD;
    let what = match &chat.choice {
        Some(q) => choice::panel(s, look, chat.slot, q, (wide.min(WRITE) - 2.0 * BESIDE, high)),
        None => dock::of(s, look, chat, high)?,
    };
    Some(dock::stands(what))
}

/// Below the field of a new chat: the project that it works in, and where that is. It can still be
/// another one. The page is so `wide`.
fn place(s: &Screen, on: &Ground, chat: Option<&Chat>, wide: f32) -> Option<El> {
    /// Below this width the page has no room for the folder.
    const FOLDER_FROM: f32 = 560.0;
    let lang = on.lang;
    let slot = chat.map(|chat| chat.slot);
    let folder = folder_of(s, chat);
    let whole = parts::honest(&card::tilde(folder, &s.home));
    chat.is_none_or(Chat::is_blank).then(|| {
        let name = parts::honest(side::project_name(s, on, folder));
        let words = row()
            .items_center()
            .gap(6.)
            .shrink()
            .min_w(0.)
            .child(parts::badge(on, &name))
            .child(line(name.clone(), on.mute).shrink().truncate_fade());
        let choose = composer::trigger(on, false, words)
            .label(format!("{name} · {}", lang.text(words::CHOOSE_FOLDER)))
            .description(whole.clone())
            .help(whole)
            .max_w(320.)
            .pl(6.)
            .on_press(move |_: &mut Screen, tx: &mut Tx| choose_folder(lang, slot, tx));
        let folder = (wide > FOLDER_FROM).then(|| {
            let folder = line(parts::honest(folder), on.faint).truncate_head();
            row().grow(1.).min_w(0.).justify_end().child(folder)
        });
        // it stands 10 points below the field, which has room of its own there
        row()
            .w_full()
            .pl(BESIDE + 8.)
            .pr(BESIDE + 12.)
            .mt(10. - BESIDE)
            .gap(12.)
            .items_center()
            .child(choose)
            .children(folder)
    })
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

/// The project before the title: its badge and its own name. The whole folder is told to a screen reader
/// and stands in the panel of the files.
fn crumb(s: &Screen, on: &Ground, folder: &str) -> El {
    memo("folder", (folder, &s.home, on.mute, &s.shell.settings().folder), || {
        let whole = parts::honest(&card::tilde(folder, &s.home));
        let name = parts::honest(side::project_name(s, on, folder));
        row()
            .role("group")
            .label(whole.clone())
            .help(whole)
            .h(28.)
            .px(6.)
            .gap(8.)
            .items_center()
            .radius(look::radius::CONTROL)
            .hover_group()
            .child(parts::badge(on, &name))
            .child(
                line(name, on.mute)
                    .group_color(on.ink)
                    .shrink()
                    .truncate_fade()
                    .a11y_hidden(),
            )
    })
}

/// `empty` tells that the page has nothing but the field, with the project below it: then nothing of
/// that is told here.
fn head(s: &Screen, on: &Ground, chat: Option<&Chat>, (narrow, empty): (bool, bool), width: f32, inset: f32) -> El {
    let lang = on.lang;
    let id = chat.and_then(|chat| chat.id.clone());
    let naming = s.naming.as_ref().filter(|naming| naming.is(&id, Place::Head));
    let title = match naming {
        Some(naming) => sure::name_field(on, naming).grow(1.0).w(0.0),
        None if empty => row().grow(1.0),
        None => {
            let title = chat.map_or_else(|| lang.text(words::NEW_CHAT).into(), |chat| card::title(lang, chat));
            let title = text(&title)
                .key("title")
                .role("heading")
                .font(if narrow {
                    look::strong(look::TEXT)
                } else {
                    look::medium(look::UI)
                })
                .color(on.ink)
                .truncate_fade();
            let folder = folder_of(s, chat);
            if narrow {
                let folder = folder_line(s, on, folder);
                col().grow(1.0).w(0.0).child(title).child(folder)
            } else {
                let way = (!folder.is_empty()).then(|| {
                    let folder = crumb(s, on, folder);
                    [folder.max_w((width * 0.3).min(240.0)), composer::slash(on, 1.25, 3.16)]
                });
                row()
                    .grow(1.0)
                    .w(0.0)
                    .items_center()
                    .children(way.into_iter().flatten())
                    .child(title.shrink().px(4.))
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
            .round(&icons::LEFT_CLOSED)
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
        title.gap(2.0).children(beside)
    } else {
        title
    };
    // one in which nothing was said is new already
    let new = narrow && chat.is_some_and(|chat| !chat.is_blank()) && naming.is_none();
    row()
        .key("head")
        .w_full()
        .min_h(HEAD)
        .pl(if narrow || s.studio.hide_side { 12.0 } else { 10.0 } + if narrow { 0.0 } else { inset })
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
    let on = &look.write;
    let lang = on.lang;
    let rows = undecided(chat).map(|path| {
        let shown = card::tilde(path, &s.home);
        // neither stands out: to say yes lets the files of the folder run programs
        let button = |on_: bool, name: &'static str, says: String| {
            let key = format!("{name}-{path}");
            let (folder, own) = (path.to_string(), key.clone());
            let button = dock::button(on, dock::Fill::Neutral, name, true).label(says).on_press(
                move |s: &mut Screen, tx: &mut Tx| {
                    if s.is_meant(&own, tx) {
                        let folder = folder.clone();
                        s.act(Action::Trust { folder, on: on_ }, tx);
                        s.back_to_field(tx);
                    }
                },
            );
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
    let card = dock::card(on)
        .role("group")
        .label(lang.text(words::TRUST_ASKS))
        .child(strong(lang.text(words::TRUST_ASKS), on.ink))
        .child(lines(lang.text(words::TRUST_MEANS), on.mute))
        .children(rows);
    on.raised(card)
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
            .children(choose)
            .children(super::studio::examples(s, on, chat).map(|all| all.mt(8.))),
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
pub(super) fn foot(s: &Screen, chat: &Chat, look: &Look, room: f32, note: impl Fn(&'static str, &str) -> El) -> El {
    let lang = look.window.lang;
    let on = &look.window;
    let slot = chat.slot;
    let mut foot = col().key("foot").w_full().gap(6.0);
    if let Some(says) = &chat.note {
        // one line at a time: what the app says has its English, what `waja` says stays as it is
        let says: Vec<&str> = says.lines().map(|line| lang.text(line)).collect();
        foot = foot.child(note("note-chat", &says.join("\n")));
    }
    if chat.copied {
        foot = foot.child(
            across(room)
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
        foot = foot.child(across(room).child(says).child(renew));
    }
    foot.children(
        chat.id
            .as_deref()
            .and_then(|id| super::schedule::strip(s, on, id, room)),
    )
}

fn across(room: f32) -> El {
    row().w_full().px(room).gap(10.0).items_center()
}

fn wide(words: &'static str, on: &Ground) -> El {
    small(words, on.ink).wrap().grow(1.0).w(0.0)
}

// ---- the field ----

/// How many lines of a message are seen at once. In a low window the conversation needs the room.
fn most_lines(high: f32) -> usize {
    (((high - 380.0) / 40.0) as usize).clamp(2, 7)
}

fn field(s: &Screen, look: &Look, chat: Option<&Chat>, high: f32, width: f32) -> El {
    let lang = look.window.lang;
    let on = &look.write;
    let foot = |what: El, status: Option<String>| {
        col()
            .key(dock::PLACE)
            .w_full()
            .px(BESIDE)
            .pt(8.0)
            .pb(BESIDE)
            .gap(4.0)
            .children(status.map(|says| lines(says, on.mute).w_full().px(10.0)))
            .child(what)
    };
    if let Some((chat, closed)) = chat.and_then(|chat| Some((chat, s.shell.closed(chat.slot)?))) {
        return foot(shut(s, &look.panel, chat, closed, width), None);
    }
    let works = chat.is_some_and(Chat::works);
    // that a message waits is told by the hint in the field
    let status = chat.filter(|c| c.works()).and_then(|c| {
        if c.turn_access_pending() {
            Some(lang.text(words::ASKS_UPDATING).into())
        } else {
            super::permissions::mode_notice(s, on)
        }
    });
    let suggestion = s.follow_up_text();
    let hint = if works {
        lang.text(words::MESSAGE_HINT_BUSY)
    } else {
        suggestion.unwrap_or_else(|| lang.text(words::MESSAGE_HINT))
    };
    let (area, empty) = s.typed(|edit| {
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
            area.description(if lang.english() {
                "Tab to accept the suggestion, Escape to dismiss"
            } else {
                "กด Tab เพื่อใช้คำแนะนำ หรือ Esc เพื่อซ่อน"
            })
        } else {
            area
        };
        let mut kit = on.kit.clone();
        kit.metrics.text_area = Some(rune_kit::TextAreaMetrics {
            style: look::BUBBLE,
            padding: EDITOR,
        });
        (area.build(&kit), edit.text.trim().is_empty())
    });
    let empty = empty && s.shell.composer().files.is_empty();
    let stop = chat.filter(|chat| matches!(chat.work, Work::Busy { .. })).map(|chat| {
        let slot = chat.slot;
        parts::plate(on, true, lang.text(words::STOP), &icons::STOP)
            .key("stop-work")
            .on_press(move |s: &mut Screen, tx: &mut Tx| {
                s.act(Action::Stop { slot }, tx);
                s.back_to_field(tx);
            })
    });
    if let Some(meter) = &s.voice.meter {
        let compact = (high < LOW || works) && width >= 510.;
        let recording = super::voice::recording(s, on, meter, compact, width, stop);
        return foot(on.raised(recording), None);
    }
    // there is one button: it stops the work until there is something to send
    let send = match stop {
        Some(stop) if empty => stop,
        _ => parts::plate(on, !empty, lang.text(words::SEND), &icons::SEND).on_press(|s: &mut Screen, tx: &mut Tx| {
            s.send(tx);
            s.back_to_field(tx);
        }),
    };
    let bar = row()
        .w_full()
        .h(44.)
        .px(8.)
        .gap(2.)
        .items_center()
        .child(composer::add(s, on))
        .child(composer::mode(s, on, width < 540.))
        .child(super::picker::button(s, on, width))
        .children(super::picker::effort_button(s, on).filter(|_| width >= 480.))
        .child(super::permissions::button(s, on, width < 640.))
        .child(el().grow(1.))
        .children(s.voice.available.then(|| super::voice::start(s, on).mr(4.)))
        .child(send);
    let above = [composer::tray(s, on), super::voice::inline(s, on)];
    let above = above.iter().any(Option::is_some).then(|| {
        let above = above.into_iter().flatten();
        col().w_full().px(8.).pt(8.).pb(4.).gap(4.).children(above)
    });
    let editor = col()
        .w_full()
        .pl(16. - EDITOR)
        .pr(12. - EDITOR)
        .pt(16. - EDITOR)
        .child(area.key(FIELD).w_full());
    let field = col()
        .w_full()
        .radius(look::radius::ROW)
        .fill(on.paper)
        .children(above)
        .child(editor)
        .child(bar);
    foot(on.raised(field), status)
}

/// What Rune's editor has around its words. The rest of the room is around the editor.
const EDITOR: f32 = 8.0;

/// Where the field would be, why there is none.
fn shut(s: &Screen, on: &Ground, chat: &Chat, closed: Closed, width: f32) -> El {
    /// Below this width the way on stands under the words.
    const BESIDE_FROM: f32 = 560.;
    let (lang, slot) = (on.lang, chat.slot);
    let (icon, says) = match closed {
        Closed::Elsewhere => (&icons::TERMINAL, lang.text(words::OPEN_ELSEWHERE)),
        Closed::ToTerminal => (&icons::TERMINAL, lang.text(words::CLOSES_FOR_TERMINAL)),
        Closed::Moving => (&icons::FOLDER, lang.text("กำลังย้ายแชท")),
        Closed::Deleted => (&icons::DELETE, lang.text(words::IS_DELETED)),
        Closed::AgentGone => (&icons::DELETE, lang.text("เอเจนต์ของแชทนี้ถูกลบแล้ว")),
        Closed::AgentBroken => (&icons::WARNING, lang.text("ไฟล์ของเอเจนต์ของแชทนี้ใช้ไม่ได้")),
    };
    // a chat that `waja` does not know yet has no schedules, and all that was typed for it is here
    let new = chat.id.is_none();
    let may_more = lang.text("Waja อาจทำได้มากกว่าเอเจนต์ตัวเดิม");
    let more = match closed {
        Closed::AgentGone if new => vec![may_more],
        Closed::AgentGone => vec![lang.text("Waja อาจทำได้มากกว่าเอเจนต์ตัวเดิม งานตามเวลาของแชทนี้จะถูกลบ")],
        Closed::AgentBroken => {
            let why = super::agents::of(s, Some(chat)).and_then(|agent| agent.broken.as_deref());
            why.into_iter().chain(new.then_some(may_more)).collect()
        }
        _ => vec![],
    };
    let button = |name| parts::button(on, Kind::Plain, name).small();
    let with_waja = || button(lang.text("คุยต่อกับ Waja"));
    let leaves = |button: parts::Button| {
        let leaves = move |s: &mut Screen, tx: &mut Tx| {
            s.act(Action::LeaveAgent { slot }, tx);
            s.back_to_field(tx);
        };
        button.on_press(leaves).build()
    };
    let goes_on = match (closed, &chat.id) {
        (Closed::Elsewhere, _) => Some(
            button(lang.text(words::LOOK_AGAIN))
                .on_press(move |s: &mut Screen, tx: &mut Tx| s.act(Action::Show { slot }, tx))
                .build(),
        ),
        (Closed::AgentGone, Some(id)) => {
            let id = id.clone();
            let releases = move |s: &mut Screen, tx: &mut Tx| {
                s.act(Action::Release { chat: id.clone() }, tx);
                s.back_to_field(tx);
            };
            Some(with_waja().on_press(releases).build())
        }
        (Closed::AgentGone, None) => Some(leaves(with_waja())),
        (Closed::AgentBroken, _) => chat.agent.as_deref().map(|agent| {
            let repairs = super::agents::edits(on, agent);
            let both = row().gap(8.).items_center();
            both.child(repairs).children(new.then(|| leaves(with_waja().low())))
        }),
        _ => None,
    };
    let (beside, below) = if more.is_empty() || width >= BESIDE_FROM {
        (goes_on, None)
    } else {
        (None, goes_on)
    };
    let says = col()
        .grow(1.0)
        .w(0.0)
        .items_start()
        .child(text(says).font(look::TEXT).color(on.ink).wrap().w_full())
        .children(
            more.into_iter()
                .map(|more| lines(parts::honest(more), on.mute).wrap_anywhere()),
        )
        .children(below.map(|button| button.mt(8.)));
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
        .child(says)
        .children(beside)
}
