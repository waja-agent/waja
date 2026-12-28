//! The menu of the window and the list of the chats.
//!
//! The look of its rows is adapted from the sidebar of opencode's desktop app (MIT, Copyright (c) 2026
//! Anomaly).

pub(super) mod order;
use order::{ChatSort, Item, SidebarOrder};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::rc::Rc;

use rune::{Color, Current, El, GrowthSpec, Icon, PointerPress, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{MenuEntry, MenuItem, Placement, ScrollBar};
use waja_protocol::{Doing, ThreadItem};

use super::agents;
use super::art;
use super::chat::FIELD;
use super::parts::{self, Kind, icons, line, small, strong};
use super::sure::{self, Place};
use super::window::Screen;
use crate::card;
use crate::chat::{Chat, From, Slot, Trouble};
use crate::look::{self, Ground, Look};
use crate::shell::{Action, Page, RoomView, Stands, ThreadView};
use crate::words;

pub(super) const WIDE: f32 = 240.0;

/// How high a row of the menu is, and what stays free below it. In a narrow window, which may be a
/// phone, a row is higher.
pub(super) const ROW: f32 = 28.0;
const TALL: f32 = 32.0;
const GAP: f32 = 3.0;
/// Above the menu, as above the sheet beside it.
const ABOVE: f32 = 8.0;
/// How large a button at the end of a row is.
const SLOT: f32 = 20.0;

use super::studio::View;

pub fn side(s: &Screen, look: &Look, dark: bool, width: f32) -> El {
    let lang = look.window.lang;
    let on = &look.side;
    // the page of one agent belongs to that of all, and so does that of an app
    let page = s.studio.page.map(|page| match page {
        View::Agent => View::Agents,
        View::App => View::Market,
        page => page,
    });
    let go = |name, icon, view| {
        entry(on, name, icon, 0, page == Some(view), false)
            .on_press(move |s: &mut Screen, tx: &mut Tx| s.visit(view, tx))
    };
    let home = s.shell.page() == Page::Chat && s.studio.page.is_none();
    let fresh = home
        && s.shell
            .shown()
            .and_then(|slot| s.shell.chat(slot))
            .is_none_or(Chat::is_blank);
    let start = entry(
        on,
        if fresh {
            lang.text("เริ่มแชท")
        } else if !home {
            lang.text("สร้างแชทใหม่")
        } else {
            lang.text(words::NEW_CHAT)
        },
        &icons::WRITE,
        0,
        false,
        false,
    )
    .key("new-chat")
    .on_press(move |s: &mut Screen, tx: &mut Tx| {
        if !fresh {
            s.act(
                Action::NewChat {
                    from: From::Window,
                    cwd: None,
                },
                tx,
            );
        }
        tx.focus_when_shown(FIELD, false);
    });
    let collapse = home.then(|| {
        parts::button(on, Kind::Plain, lang.text("ซ่อนแถบซ้าย"))
            .ghost()
            .round(&icons::LEFT_OPEN)
            .on_press(|s: &mut Screen| s.studio.hide_side = true)
            .build()
    });
    let waits = card::pending_count(&s.shell);
    let settings = parts::button(on, Kind::Plain, lang.text(words::SET_UP))
        .ghost()
        .round(&icons::SET_UP)
        .on_press(|s: &mut Screen, tx: &mut Tx| s.act(Action::Page(Page::Setup), tx))
        .build()
        .key(words::SET_UP);
    col()
        .key("side")
        .role("navigation")
        .label(lang.text(words::MENU))
        .w(width)
        .h_full()
        .pt(ABOVE)
        .pl(11.)
        .pr(3.)
        .gap(GAP)
        .fill(on.paper)
        .child(
            row()
                .w_full()
                .h(48.)
                .mb(2. - GAP)
                .items_center()
                .child(el().grow(1.).h_full().window_drag())
                .children(collapse),
        )
        .child(start)
        .child(go(lang.text("เอเจนต์"), &icons::BOT, View::Agents))
        .child(go("Swarm Dashboard", &super::dashboard::ICON, View::Dashboard))
        .child(go("Marketplace", &icons::MARKET, View::Market))
        .child(entry(on, lang.text("รูปลักษณ์"), &icons::PALETTE, 0, false, false).on_press(super::setup::appearance))
        .child(
            entry(
                on,
                lang.text(words::NEEDS_YOU),
                &icons::NEEDS,
                waits,
                s.shell.page() == Page::Needs,
                false,
            )
            .key(words::NEEDS_YOU)
            .on_press(|s: &mut Screen, tx: &mut Tx| s.act(Action::Page(Page::Needs), tx)),
        )
        .child(el().h(20. - 2. * GAP).w_full())
        .child(list(s, on, dark))
        .child(
            row()
                .w_full()
                .items_center()
                .gap(6.)
                .pt(4.)
                .pb(10.)
                .child(super::updates::sidebar(s, on))
                .child(settings),
        )
}

/// Above the page of a narrow window.
pub fn top(s: &Screen, look: &Look) -> El {
    let lang = look.window.lang;
    let on = &look.side;
    row()
        .key("side")
        .role("navigation")
        .label(lang.text(words::MENU))
        .w_full()
        .padding(8.0)
        .gap(4.0)
        .fill(on.paper)
        .children(pages(s, on, true))
}

/// The list of the chats as a page of a narrow window.
pub fn lists(s: &Screen, look: &Look, dark: bool) -> El {
    let lang = look.window.lang;
    let on = &look.window;
    let back = parts::button(on, Kind::Plain, lang.text(words::BACK))
        .small()
        .round(&icons::CLOSE)
        .on_press(|s: &mut Screen| s.lists = false)
        .build();
    let head = row()
        .w_full()
        .padding(12.0)
        .gap(8.0)
        .items_center()
        .child(
            text(lang.text(words::ALL_CHATS))
                .role("heading")
                .font(look::HEAD)
                .color(on.ink)
                .grow(1.0)
                .w(0.0)
                .truncate(),
        )
        .child(new(on, false))
        .child(back);
    col().w_full().h_full().px(4.0).child(head).child(list(s, on, dark))
}

/// Begins a chat for the user to type in.
pub fn new(on: &Ground, round: bool) -> El {
    let lang = on.lang;
    let button = parts::button(on, Kind::Plain, lang.text(words::NEW_CHAT));
    let button = if round {
        button.ghost().round(&icons::NEW)
    } else {
        button.small().icon(&icons::NEW)
    };
    let begin = |s: &mut Screen, tx: &mut Tx| {
        s.lists = false;
        let from = From::Window;
        s.act(Action::NewChat { from, cwd: None }, tx);
        tx.focus_when_shown(FIELD, false); // also when a key brought it here
    };
    button.on_press(begin).build().key("new-chat")
}

// ---- the pages ----

fn pages(s: &Screen, on: &Ground, narrow: bool) -> Vec<El> {
    let lang = on.lang;
    let waits = card::pending_count(&s.shell);
    [
        (Page::Chat, lang.text(words::CHAT), &icons::CHAT),
        (Page::Needs, lang.text(words::NEEDS_YOU), &icons::NEEDS),
        (Page::Setup, lang.text(words::SET_UP), &icons::SET_UP),
    ]
    .into_iter()
    .map(|(page, name, icon)| {
        let count = if page == Page::Needs { waits } else { 0 };
        let is_here = s.shell.page() == page;
        entry(on, name, icon, count, is_here, narrow)
            .key(name)
            .on_press(move |s: &mut Screen, tx: &mut Tx| {
                s.lists = false;
                s.act(Action::Page(page), tx);
            })
    })
    .collect()
}

fn entry(on: &Ground, name: &'static str, icon: &'static Icon, count: usize, is_here: bool, narrow: bool) -> El {
    let lang = on.lang;
    let (ground, ink) = if is_here {
        (on.pressed(on.paper), on.ink)
    } else if narrow {
        (on.paper, on.ink)
    } else {
        (on.paper, on.faint)
    };
    let number = (count > 0).then(|| {
        el().h(20.0)
            .min_w(20.0)
            .px(6.0)
            .radius(10.0)
            .center()
            .fill(on.wait)
            .child(strong(count.to_string(), on.on_wait))
    });
    let says = if count > 0 { lang.needs(count) } else { name.into() };
    let mut entry = row()
        .role("button")
        .label(says)
        .h(if narrow { 44. } else { ROW })
        .px(if narrow { 12.0 } else { 8.0 })
        .gap(8.0)
        .items_center()
        .hover_group()
        .radius(look::radius::CONTROL)
        .fill(ground)
        .focusable(true);
    if !is_here {
        entry = entry.hover_fill(on.touched(ground)).press_fill(on.pressed(ground));
    } else {
        entry = entry.current(Current::Page);
    }
    let name = text(name)
        .font(if is_here && narrow {
            look::strong(look::SMALL)
        } else if narrow {
            look::SMALL
        } else {
            look::NAV
        })
        .color(ink)
        .group_color(on.ink);
    if narrow {
        entry.gap(6.0).child(name).children(number)
    } else {
        entry
            .w_full()
            .child(rune::icon(icon, 16.).color(ink).group_color(on.ink).a11y_hidden())
            .child(name.grow(1.0))
            .children(number)
    }
}

#[derive(Default)]
pub(super) struct Sidebar {
    pub order: SidebarOrder,
    recents_folded: bool,
    drag: Option<order::Drag>,
    pending: Option<order::Placement>,
    marker: Option<(Item, bool)>,
    pub menu: Option<Options>,
    pub hover: Option<String>,
    filter: Option<Does>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Options {
    Main,
    Sort,
    Filter,
}

impl Screen {
    pub(super) fn toggle_pin(&mut self, key: &str) {
        let pins = &mut self.sidebar.order.pins;
        if pins.iter().any(|pin| pin == key) {
            pins.retain(|pin| pin != key);
        } else {
            pins.insert(0, key.to_owned());
        }
        self.sidebar.hover = None;
        self.save_sidebar();
    }

    pub(super) fn save_sidebar(&mut self) {
        if let Some(host) = &mut self.host {
            host.save_sidebar(&self.sidebar.order);
        }
    }
}

const OPTIONS: &str = "project-options";

fn projects(s: &Screen, on: &Ground, high: f32) -> El {
    let lang = on.lang;
    let flat = s.sidebar.order.flat;
    let options = action_button(
        on,
        "project-options".into(),
        lang.text("ตัวเลือกโปรเจกต์").into(),
        &icons::SET_UP,
    )
    .on_press(|s: &mut Screen| s.sidebar.menu = Some(Options::Main));
    row()
        .w_full()
        .items_center()
        .h(high + GAP)
        .pr(2.)
        .pb(GAP)
        .child(
            row()
                .key("group-chats")
                .expanded(!flat)
                .role("button")
                .label(lang.text("โปรเจกต์"))
                .focusable(true)
                .tab_always(true)
                .focus_group_item(false)
                .grow(1.)
                .h(high)
                .pl(8.)
                .gap(4.)
                .items_center()
                .hover_group()
                .radius(look::radius::CONTROL)
                .hover_fill(on.touched(on.paper))
                .on_press(|s: &mut Screen| {
                    s.sidebar.order.flat = !s.sidebar.order.flat;
                    s.sidebar.recents_folded = false;
                    s.save_sidebar();
                })
                .child(line(lang.text("โปรเจกต์"), on.heading()).group_color(on.mute))
                .child(parts::arrow(on, !flat).group_opacity(if flat { 1. } else { 0. }, 1.)),
        )
        .child(
            action_button(on, words::CHAT.into(), lang.text(words::CHAT).into(), &icons::CHAT)
                .on_press(|s: &mut Screen, tx: &mut Tx| s.act(Action::Page(Page::Chat), tx)),
        )
        .child(
            rune_kit::Menu::new(OPTIONS)
                .open(s.sidebar.menu.is_some())
                .trigger(options)
                .build_trigger(&on.kit),
        )
        .child(
            action_button(
                on,
                "new-folder-chat".into(),
                lang.text("แชทในโฟลเดอร์ใหม่").into(),
                &icons::NEW,
            )
            .on_press(move |_: &mut Screen, tx: &mut Tx| {
                super::chat::folder_dialog(lang, tx, |s, path, tx| {
                    s.act(
                        Action::NewChat {
                            from: From::Window,
                            cwd: Some(path),
                        },
                        tx,
                    )
                });
            }),
        )
}

pub(super) fn working(on: &Ground) -> El {
    rune_kit::Spinner::new()
        .size(14.)
        .color(on.icon_mute())
        .build(&on.kit)
        .label(on.lang.text(words::WORKS))
}

fn recents(s: &Screen, on: &Ground, busy: bool, high: f32) -> El {
    let closed = s.sidebar.recents_folded;
    let name = if on.lang.english() {
        "Recents"
    } else {
        "แชทล่าสุด"
    };
    row()
        .key("toggle-recents")
        .role("button")
        .label(name)
        .expanded(!closed)
        .w_full()
        .h(high)
        .mb(GAP)
        .pl(8.)
        .pr(10.)
        .gap(4.)
        .items_center()
        .focusable(true)
        .tab_always(true)
        .focus_group_item(false)
        .radius(6.)
        .hover_group()
        .hover_fill(on.touched(on.paper))
        .on_press(|s: &mut Screen| s.sidebar.recents_folded = !s.sidebar.recents_folded)
        .child(line(name, on.heading()).group_color(on.mute))
        .child(parts::arrow(on, !closed).group_opacity(if closed { 1. } else { 0. }, 1.))
        .child(el().grow(1.))
        .children((closed && busy).then(|| working(on)))
}

fn options(s: &Screen, on: &Ground, open: Options, over: &mut Vec<El>) {
    let lang = on.lang;
    let submenu = |label, icon, which, items: Vec<MenuEntry>| {
        MenuItem::new(lang.text(label))
            .icon(icon)
            .submenu(items, open == which)
            .on_submenu(move |s: &mut Screen, show| {
                if show {
                    s.sidebar.menu = Some(which);
                } else if s.sidebar.menu == Some(which) {
                    s.sidebar.menu = Some(Options::Main);
                }
            })
    };
    let sort = [
        ("ล่าสุดก่อน", ChatSort::Recent),
        (words::NAME, ChatSort::Title),
        ("เรียงเอง", ChatSort::Manual),
    ]
    .into_iter()
    .map(|(label, mode)| {
        MenuEntry::Item(Box::new(
            MenuItem::new(lang.text(label))
                .radio(s.sidebar.order.sort == mode)
                .on_select(move |s: &mut Screen| {
                    s.sidebar.order.sort = mode;
                    s.save_sidebar();
                    s.sidebar.menu = None;
                }),
        ))
    })
    .collect();
    let filter = [
        (words::ALL_CHATS, None),
        (words::WORKS, Some(Does::Works)),
        (words::NEEDS_YOU, Some(Does::Waits)),
        (words::IN_TERMINAL, Some(Does::InTerminal)),
    ]
    .into_iter()
    .map(|(label, filter)| {
        MenuEntry::Item(Box::new(
            MenuItem::new(lang.text(label))
                .radio(s.sidebar.filter == filter)
                .on_select(move |s: &mut Screen| {
                    s.sidebar.filter = filter;
                    s.sidebar.menu = None;
                }),
        ))
    })
    .collect();
    let mut menu = rune_kit::Menu::new(OPTIONS)
        .open(true)
        .label(lang.text("ตัวเลือกโปรเจกต์"))
        .placement(Placement::BottomStart)
        .min_width(208.)
        .on_close(|s: &mut Screen| s.sidebar.menu = None)
        .item(submenu("เรียงแชทตาม", &icons::SORT, Options::Sort, sort))
        .item(submenu("กรองตาม", &icons::FILTER, Options::Filter, filter));
    if !s.sidebar.order.flat {
        let paths: Vec<_> = entries(s)
            .into_iter()
            .filter_map(|r| match r {
                ListRow::Project { path, .. } => Some(path),
                _ => None,
            })
            .collect();
        let collapse = paths.iter().any(|path| !s.folded_projects.contains(path));
        menu = menu.separator().item(
            MenuItem::new(lang.text(if collapse {
                "พับทุกโปรเจกต์"
            } else {
                "ขยายทุกโปรเจกต์"
            }))
            .icon(&icons::COLLAPSE)
            .on_select(move |s: &mut Screen| {
                if collapse {
                    s.folded_projects.extend(paths.iter().cloned());
                } else {
                    s.folded_projects.clear();
                }
                s.sidebar.menu = None;
            }),
        );
    }
    menu.build_overlay(&on.kit, over);
}

// ---- the chats ----

/// A row of the list: a chat that `waja` has kept, or one that only the app has.
enum ListRow {
    Pinned,
    Rooms,
    Room(RoomEntry),
    Thread(ThreadEntry),
    Projects,
    Recents(bool),
    Shortcut { key: String, path: String, target: Target },
    Project { key: String, path: String },
    Chat(Entry),
}

impl ListRow {
    fn key(&self) -> &str {
        match self {
            Self::Pinned => "pinned",
            Self::Rooms => "rooms",
            Self::Room(entry) => &entry.key,
            Self::Thread(entry) => &entry.key,
            Self::Projects => "projects",
            Self::Recents(_) => "recents",
            Self::Shortcut { key, .. } | Self::Project { key, .. } => key,
            Self::Chat(entry) => &entry.key,
        }
    }
}

struct RoomEntry {
    key: String,
    id: String,
    name: String,
    look: Option<waja_protocol::Look>,
    sign: Option<RoomSign>,
    is_shown: bool,
}

/// What goes on in a room, or that somebody wrote there since it was seen.
#[derive(Clone, Copy, PartialEq)]
enum RoomSign {
    Waits,
    Works,
    News,
}

fn room_sign(s: &Screen, room: &RoomView) -> Option<RoomSign> {
    let id = room.item.id.as_str();
    let mut now = room.now.iter().flat_map(|now| &now.agents);
    let asks = |chat: &Chat| chat.room.as_deref() == Some(id) && card::waits(chat);
    let seen = s.sidebar.order.rooms.get(id).copied().unwrap_or_default();
    let waits = now.clone().any(|now| now.doing == Doing::Waits) || !room.silent().is_empty();
    if waits || s.shell.chats().iter().any(asks) {
        Some(RoomSign::Waits)
    } else if now.next().is_some() {
        Some(RoomSign::Works)
    } else {
        (room.item.last > seen).then_some(RoomSign::News)
    }
}

struct ThreadEntry {
    key: String,
    id: String,
    title: String,
    waits: bool,
    state: &'static str,
    is_shown: bool,
}

/// Those of the threads that go on. One that has ended is found by its card.
fn threads<'a>(s: &Screen, all: impl Iterator<Item = &'a ThreadItem>, filter: Option<Does>) -> Vec<ListRow> {
    let lang = s.shell.settings().language;
    let open = s.thread_here().and_then(|slot| s.shell.chat(slot)?.id.as_deref());
    let threads = all.filter_map(|item| s.shell.thread(&item.chat));
    let threads = threads.filter(|thread| match filter {
        None => thread.stands.goes_on(),
        Some(Does::Waits) => thread.stands == Stands::Waits,
        Some(Does::Works) => thread.stands.goes_on() && thread.stands != Stands::Waits,
        Some(Does::InTerminal) => false,
    });
    let entry = |thread: ThreadView| ThreadEntry {
        key: format!("thread-{}", thread.item.chat),
        id: thread.item.chat.clone(),
        title: parts::honest(&thread.item.title),
        waits: thread.stands == Stands::Waits,
        state: super::room::thread::state(lang, thread.stands),
        is_shown: open == Some(thread.item.chat.as_str()),
    };
    threads.map(|thread| ListRow::Thread(entry(thread))).collect()
}

/// The rooms below their head, once `waja` has told of them, each with its threads that go on.
fn rooms(s: &Screen, filter: Option<Does>) -> Vec<ListRow> {
    if !s.shell.knows_rooms() {
        return vec![];
    }
    let shown = s.shell.open_room();
    let all = s.shell.rooms().iter().filter_map(|item| s.shell.room(&item.id));
    let entry = |room: &RoomView| RoomEntry {
        key: format!("room-{}", room.item.id),
        id: room.item.id.clone(),
        name: parts::honest(&room.item.name),
        look: room.item.rules.look.clone(),
        sign: room_sign(s, room),
        is_shown: shown == Some(room.item.id.as_str()),
    };
    let fits = |entry: &RoomEntry| match filter {
        None => true,
        Some(Does::Waits) => entry.sign == Some(RoomSign::Waits),
        Some(Does::Works) => entry.sign == Some(RoomSign::Works),
        Some(Does::InTerminal) => false,
    };
    let mut rows = vec![];
    for room in all {
        rows.extend(Some(entry(&room)).filter(fits).map(ListRow::Room));
        rows.extend(threads(s, room.item.threads.iter(), filter));
    }
    if filter.is_none() || !rows.is_empty() {
        rows.insert(0, ListRow::Rooms);
    }
    rows
}

struct Entry {
    pinned: bool,
    path: String,
    key: String,
    /// What `waja` calls it.
    id: Option<String>,
    slot: Option<Slot>,
    agent: Option<String>,
    title: String,
    does: Option<Does>,
    is_shown: bool,
}

/// What a chat does that is worth a word in the list.
#[derive(Clone, Copy, PartialEq)]
enum Does {
    Waits,
    Works,
    InTerminal,
}

fn does(chat: &Chat) -> Option<Does> {
    if card::waits(chat) {
        Some(Does::Waits)
    } else if chat.works() {
        Some(Does::Works)
    } else {
        (chat.trouble == Some(Trouble::OpenElsewhere)).then_some(Does::InTerminal)
    }
}

/// The chats, the newest first, each with its threads that go on. Those that `waja` does not know yet are
/// newer than all others.
fn entries(s: &Screen) -> Vec<ListRow> {
    let mut rows = vec![];
    for row in all_entries(s, true) {
        let id = match &row {
            ListRow::Chat(entry) => entry.id.clone(),
            _ => None,
        };
        rows.push(row);
        if let Some(id) = id {
            rows.extend(threads(s, s.shell.threads_of_chat(&id), None));
        }
    }
    rows
}

fn all_entries(s: &Screen, filtered: bool) -> Vec<ListRow> {
    let lang = s.shell.settings().language;
    let shown = s
        .shell
        .shown()
        .filter(|_| s.studio.page.is_none() && s.shell.page() == Page::Chat);
    let new = s.shell.unlisted().into_iter().map(|chat| {
        (
            chat.cwd.as_str(),
            Entry {
                pinned: false,
                path: String::new(),
                key: format!("new-{}", chat.slot),
                id: chat.id.clone(),
                slot: Some(chat.slot),
                agent: chat.agent.clone(),
                title: if chat.is_blank() && !chat.compose.files.is_empty() {
                    if lang.english() {
                        format!("Draft · {} files", chat.compose.files.len())
                    } else {
                        format!("ฉบับร่าง · {} ไฟล์", chat.compose.files.len())
                    }
                } else {
                    card::title(lang, chat)
                },
                does: does(chat),
                is_shown: shown == Some(chat.slot),
            },
        )
    });
    let kept = s.shell.list().iter().map(|item| {
        let here = s.shell.chats().iter().find(|chat| chat.id.as_ref() == Some(&item.id));
        let open = item.open.then_some(Does::InTerminal);
        (
            item.cwd.as_str(),
            Entry {
                pinned: false,
                path: String::new(),
                key: format!("chat-{}", item.id),
                id: Some(item.id.clone()),
                slot: None,
                agent: item.agent.clone(),
                title: if item.title.trim().is_empty() {
                    lang.text(words::NEW_CHAT).into()
                } else {
                    item.title.clone()
                },
                does: here.map_or(open, does),
                is_shown: here.is_some_and(|chat| shown == Some(chat.slot)),
            },
        )
    });
    let pins: BTreeMap<_, _> = s
        .sidebar
        .order
        .pins
        .iter()
        .enumerate()
        .map(|(i, k)| (k.as_str(), i))
        .collect();
    let mut pinned = BTreeMap::new();
    let mut groups: Vec<Vec<ListRow>> = Vec::new();
    let mut index = BTreeMap::new();
    for (folder, mut entry) in new.chain(kept) {
        if filtered
            && let Some(filter) = s.sidebar.filter
            && entry.does != Some(filter)
        {
            continue;
        }
        let path = if folder.is_empty() {
            s.shell.settings().folder.as_str()
        } else {
            folder
        };
        entry.path = path.to_owned();
        let folder_key = format!("project-{path}");
        let group_path = if s.sidebar.order.flat { "" } else { path };
        let idx = *index.entry(group_path).or_insert_with(|| {
            let mut group = vec![];
            if !s.sidebar.order.flat {
                group.push(ListRow::Project {
                    key: folder_key.clone(),
                    path: path.to_owned(),
                });
            }
            groups.push(group);
            groups.len() - 1
        });
        if let Some(rank) = pins.get(folder_key.as_str()) {
            pinned.entry(*rank).or_insert_with(|| ListRow::Shortcut {
                key: format!("shortcut-{path}"),
                path: path.to_owned(),
                target: entry.target(),
            });
        }
        if let Some(rank) = entry.id.as_ref().and_then(|id| pins.get(format!("chat-{id}").as_str())) {
            entry.pinned = true;
            pinned.insert(*rank, ListRow::Chat(entry));
        } else if !filtered || s.sidebar.order.flat || !s.folded_projects.contains(path) {
            groups[idx].push(ListRow::Chat(entry));
        }
    }
    // A folder whose last chat moved out is still a destination for a return drag.
    if !filtered || s.sidebar.filter.is_none() {
        let default = &s.shell.settings().folder;
        let empty = &s.sidebar.order.empty_projects;
        let pinned_default = !empty.contains(default) && pins.contains_key(format!("project-{default}").as_str());
        for path in empty.iter().chain(pinned_default.then_some(default)) {
            let key = format!("project-{path}");
            if !s.sidebar.order.flat && !index.contains_key(path.as_str()) {
                groups.push(vec![ListRow::Project {
                    key: key.clone(),
                    path: path.clone(),
                }]);
            }
            if let Some(rank) = pins.get(key.as_str()) {
                pinned.entry(*rank).or_insert_with(|| ListRow::Shortcut {
                    key: format!("shortcut-{path}"),
                    path: path.clone(),
                    target: Target::New(path.clone()),
                });
            }
        }
    }
    let mut rows = Vec::new();
    if !pinned.is_empty() {
        rows.push(ListRow::Pinned);
        rows.extend(pinned.into_values());
    }
    rows.extend(rooms(s, s.sidebar.filter.filter(|_| filtered)));
    rows.push(ListRow::Projects);
    s.sidebar.order.arrange(&mut groups);
    if filtered && s.sidebar.order.flat {
        let busy = groups
            .iter()
            .flatten()
            .any(|row| matches!(row,ListRow::Chat(entry) if entry.does==Some(Does::Works)));
        rows.push(ListRow::Recents(busy));
        if s.sidebar.recents_folded {
            return rows;
        }
    }
    rows.extend(groups.into_iter().flatten());
    rows
}

#[derive(Clone)]
enum Target {
    New(String),
    Show(Slot),
    Pick(String),
}

impl Entry {
    fn target(&self) -> Target {
        match self.slot {
            Some(slot) => Target::Show(slot),
            None => Target::Pick(self.id.clone().expect("saved chat")),
        }
    }
}
impl Target {
    fn open(&self, s: &mut Screen, tx: &mut Tx) {
        s.lists = false;
        let action = match self {
            Self::Show(slot) => Action::Show { slot: *slot },
            Self::New(cwd) => Action::NewProjectChat { cwd: cwd.clone() },
            Self::Pick(id) => Action::Pick { chat: id.clone() },
        };
        s.act(action, tx);
    }
}

/// Recency rank and stable key of the shown chat, to notice a reorder without rebuilding groups.
pub fn shown_row(s: &Screen) -> Option<(usize, String)> {
    let slot = s.shell.shown()?;
    let new = s.shell.unlisted();
    if let Some(n) = new.iter().position(|chat| chat.slot == slot) {
        return Some((n, format!("new-{slot}")));
    }
    let id = s.shell.chat(slot)?.id.as_ref()?;
    let n = s.shell.list().iter().position(|item| item.id == *id)?;
    Some((new.len() + n, format!("chat-{id}")))
}

fn list(s: &Screen, on: &Ground, dark: bool) -> El {
    let lang = on.lang;
    let entries: Rc<[ListRow]> = entries(s).into();
    let shown = entries
        .iter()
        .find(|row| match row {
            ListRow::Chat(entry) => entry.is_shown,
            ListRow::Room(entry) => entry.is_shown,
            _ => false,
        })
        .map(|row| row.key().to_owned());
    let keys = Rc::clone(&entries);
    let surface = on.paper;
    let is_side = surface != s.look.of(dark).window.paper;
    let high = if is_side { ROW } else { TALL };
    let rows = col()
        .key("chats")
        .role("listbox")
        .label(lang.text(words::CHATS))
        .w_full()
        .focus_group()
        .growth(GrowthSpec::default())
        .scroll_anchor_off_top() // at the top what is new is seen at once
        .virtual_rows(
            entries.len(),
            high + GAP,
            move |_: &Screen, n| Cow::Owned(keys[n].key().to_owned()),
            move |s: &Screen, n| {
                let look = s.look.of(dark);
                let on = if is_side { &look.side } else { &look.window };
                let line = match &entries[n] {
                    ListRow::Pinned => row()
                        .h(high)
                        .pl(8.)
                        .items_center()
                        .child(line(lang.text("ปักหมุดไว้"), on.heading())),
                    ListRow::Rooms => rooms_head(on, high),
                    ListRow::Room(entry) => room(s, on, entry, high),
                    ListRow::Thread(entry) => thread(s, on, entry, high),
                    ListRow::Projects => projects(s, on, high),
                    ListRow::Recents(busy) => recents(s, on, *busy, high),
                    ListRow::Shortcut { path, target, .. } => shortcut(s, on, path, target, n, high),
                    ListRow::Project { path, .. } => project(s, on, path, n, high),
                    ListRow::Chat(entry) => chat(s, on, entry, n, high),
                };
                let line = order::target(line, s, on, &entries, n, high).position_in_set(n + 1, entries.len());
                // the first row of a group stands away from the group above it
                let first = n > 0 && matches!(entries[n], ListRow::Project { .. } | ListRow::Projects | ListRow::Rooms);
                let after_head = first && matches!(entries[n - 1], ListRow::Projects);
                let above = if first && !after_head { 18. - GAP } else { 0. };
                col().w_full().pt(above).pb(GAP).child(line)
            },
        )
        .reveal_selected(true)
        .virtual_selected_row(shown.as_deref());
    let note = s
        .shell
        .list_note()
        .map(|why| el().w_full().pb(8.0).child(parts::why(on, "note-list", why, 10.0)));
    let no_rooms = s.shell.no_rooms().map(|why| {
        let why = lang.no_rooms(&parts::honest(lang.text(why)));
        el().w_full().pb(8.0).child(parts::why(on, "note-rooms", &why, 10.0))
    });
    let unread = s.shell.unread().map(|_| {
        el().w_full()
            .pb(8.0)
            .child(parts::why(on, "note-settings", lang.unread_short(), 10.0))
    });
    let scroll = col()
        .key("chats-view")
        .w_full()
        .h_full()
        .pb(10.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(rows)
        .child(order::trailing_space());
    let scroll = el()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        // the rows have buttons at the edge, which the bar would cover
        .child(scroll.scroll_bar_styled(on.bar().scroll_only()));
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .children(note)
        .children(unread)
        .children(no_rooms)
        .child(scroll)
}

pub(super) fn project_name<'a>(s: &Screen, on: &Ground, path: &'a str) -> &'a str {
    if path.is_empty() || path == s.shell.settings().folder {
        on.lang.text("โปรเจกต์เริ่มต้น")
    } else {
        path.trim_end_matches('/')
            .rsplit('/')
            .next()
            .filter(|v| !v.is_empty())
            .unwrap_or(path)
    }
}

fn action_button(on: &Ground, key: String, label: String, icon: &'static Icon) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .tab_always(true)
        .focus_group_item(false)
        .size(SLOT, SLOT)
        .radius(look::radius::SMALL)
        .center()
        .hover(on.hover())
        .press(on.press())
        .child(rune::icon(icon, 14.).color(on.icon_mute()).a11y_hidden())
}

pub(super) fn pin(on: &Ground, key: String, title: &str, pinned: bool) -> El {
    let action = on.lang.text(match (key.starts_with("project-"), pinned) {
        (true, true) => "เลิกปักหมุดโปรเจกต์",
        (true, false) => "ปักหมุดโปรเจกต์",
        (false, true) => "เลิกปักหมุดแชท",
        (false, false) => "ปักหมุดแชท",
    });
    action_button(
        on,
        format!("pin-{key}"),
        format!("{action} · {title}"),
        if pinned { &icons::UNPIN } else { &icons::PIN },
    )
    .on_press(move |s: &mut Screen| s.toggle_pin(&key))
}

fn shortcut(s: &Screen, on: &Ground, path: &str, target: &Target, n: usize, high: f32) -> El {
    let name = project_name(s, on, path);
    let target = target.clone();
    let item = Item::project(path, true);
    head(on, high)
        .child(
            item.source(
                n,
                row()
                    .role("button")
                    .label(name.to_owned())
                    .focusable(true)
                    .tab_always(true)
                    .focus_group_item(false)
                    .grow(1.)
                    .w(0.)
                    .h(high)
                    .radius(look::radius::CONTROL)
                    .px(8.)
                    .items_center()
                    .gap(8.)
                    .child(parts::badge(on, name))
                    .child(
                        line(name.to_owned(), on.heading())
                            .group_color(on.mute)
                            .grow(1.)
                            .w(0.)
                            .truncate_fade(),
                    )
                    .on_press(move |s: &mut Screen, tx: &mut Tx| target.open(s, tx)),
            ),
        )
        .child(pin(on, format!("project-{path}"), name, true).group_opacity(0., 1.))
}

impl Screen {
    /// The menu of the list that is open. It goes with the list, as when the window gets narrow: what
    /// nobody sees covers nothing.
    pub(super) fn list_menu(&self) -> Option<Options> {
        let hidden = if self.narrow.get() {
            !self.lists || !matches!(self.shell.page(), Page::Chat | Page::Room)
        } else {
            self.studio.collapsed(self)
        };
        self.sidebar.menu.filter(|_| !hidden && !self.voice.open)
    }
}

pub(super) fn overlay(s: &Screen, on: &Ground, over: &mut Vec<El>) {
    if let Some(menu) = s.list_menu() {
        options(s, on, menu, over);
    }
}

/// The row of a project with the buttons at its end, which come with the pointer.
fn head(on: &Ground, high: f32) -> El {
    row()
        .w_full()
        .h(high)
        .pr(4.)
        .items_center()
        .radius(look::radius::CONTROL)
        .hover_group()
        .hover(on.hover())
}

fn project(s: &Screen, on: &Ground, path: &str, n: usize, high: f32) -> El {
    let name = project_name(s, on, path);
    let key = format!("project-{path}");
    let pinned = s.sidebar.order.pins.contains(&key);
    let folder = path.to_string();
    let closed = s.folded_projects.contains(path);
    let item = Item::project(path, false);
    let toggle = row()
        .grow(1.)
        .w(0.)
        .h(high)
        .pl(8.)
        .pr(4.)
        .items_center()
        .gap(8.)
        .role("button")
        .label(name.to_owned())
        .expanded(!closed)
        .focusable(true)
        .focus_group_item(false)
        .tab_always(true)
        .radius(look::radius::CONTROL)
        .on_press(move |s: &mut Screen| {
            if !s.folded_projects.remove(&folder) {
                s.folded_projects.insert(folder.clone());
            }
        })
        .child(parts::badge(on, name))
        .child(
            line(name.to_owned(), on.heading())
                .group_color(on.mute)
                .truncate_fade()
                .shrink(),
        )
        .children(closed.then(|| {
            if s.shell.chats().iter().any(|chat| {
                (chat.cwd == path || (chat.cwd.is_empty() && path == s.shell.settings().folder))
                    && does(chat) == Some(Does::Works)
            }) {
                working(on)
            } else {
                parts::arrow(on, false)
            }
        }));
    let cwd = path.to_owned();
    let action = on.lang.text("แชทใหม่ในโปรเจกต์");
    let new_chat = action_button(
        on,
        format!("new-project-chat-{path}"),
        format!("{action} · {name}"),
        &icons::NEW,
    )
    .on_press(move |s: &mut Screen, tx: &mut Tx| {
        s.act(Action::NewProjectChat { cwd: cwd.clone() }, tx);
        tx.focus_when_shown(FIELD, false);
    });
    head(on, high)
        .child(item.source(n, toggle))
        .children((!pinned).then(|| pin(on, key, name, false).group_opacity(0., 1.)))
        .child(new_chat.group_opacity(0., 1.))
}

fn rooms_head(on: &Ground, high: f32) -> El {
    let lang = on.lang;
    let name = line(lang.text("ห้อง"), on.heading()).role("heading");
    row()
        .w_full()
        .h(high)
        .pl(8.)
        .pr(2.)
        .items_center()
        .child(name.grow(1.).w(0.))
        .child(
            action_button(on, "new-room".into(), lang.text("สร้างห้อง").into(), &icons::NEW)
                .on_press(|s: &mut Screen, tx: &mut Tx| s.new_room(tx)),
        )
}

/// A thread that goes on, below its room or its chat. That one is what the page shows, so only the words of
/// an open thread stand out.
fn thread(s: &Screen, on: &Ground, entry: &ThreadEntry, high: f32) -> El {
    let hover = s.sidebar.drag.is_none() && s.sidebar.hover.as_ref() == Some(&entry.key);
    let ink = if entry.is_shown || hover { on.ink } else { on.mute };
    let id = entry.id.clone();
    let (key, mounted) = (entry.key.clone(), entry.key.clone());
    let sign = match entry.waits {
        true => el().size(7., 7.).radius(3.5).fill(on.wait).a11y_hidden(),
        false => working(on).a11y_hidden(),
    };
    row()
        .key(format!("open-thread-{}", entry.id))
        .role("option")
        .label(on.lang.thread_stands(&entry.title, entry.state))
        .focusable(true)
        .w_full()
        .h(high)
        .pl(24.)
        .pr(8.)
        .gap(8.)
        .items_center()
        .radius(look::radius::CONTROL)
        .fill(if hover { on.hover() } else { Color::TRANSPARENT })
        .press(on.press())
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.open_thread(&id, tx))
        .on_hover_change(move |s: &mut Screen, over: bool, _: &mut Tx| {
            if over {
                s.sidebar.hover = Some(key.clone());
            } else if s.sidebar.hover.as_ref() == Some(&key) {
                s.sidebar.hover = None;
            }
        })
        .on_unmount(move |s: &mut Screen, _: &mut Tx| {
            if s.sidebar.hover.as_ref() == Some(&mounted) {
                s.sidebar.hover = None;
            }
        })
        .child(rune::icon(&icons::THREAD, 16.).color(on.icon_mute()).a11y_hidden())
        .child(
            line(entry.title.clone(), ink)
                .truncate_fade()
                .grow(1.)
                .w(0.)
                .a11y_hidden(),
        )
        .child(sign)
}

fn room(s: &Screen, on: &Ground, entry: &RoomEntry, high: f32) -> El {
    let lang = on.lang;
    let hover = s.sidebar.drag.is_none() && s.sidebar.hover.as_ref() == Some(&entry.key);
    let news = entry.sign == Some(RoomSign::News);
    let ink = if entry.is_shown || hover || news {
        on.ink
    } else {
        on.mute
    };
    let dot = |colour: Color| el().size(7., 7.).radius(3.5).fill(colour).a11y_hidden();
    let sign = entry.sign.map(|sign| match sign {
        RoomSign::Waits => (dot(on.wait), lang.text(words::NEEDS_YOU)),
        RoomSign::Works => (working(on).a11y_hidden(), lang.text(words::WORKS)),
        RoomSign::News => (dot(on.selection()), lang.text("มีบรรทัดใหม่")),
    });
    let label = match &sign {
        Some((_, says)) => format!("{} {says}", entry.name),
        None => entry.name.clone(),
    };
    let id = entry.id.clone();
    let (key, mounted) = (entry.key.clone(), entry.key.clone());
    row()
        .key(format!("open-room-{}", entry.id))
        .role("option")
        .label(label)
        .focus_selected(entry.is_shown)
        .focusable(true)
        .w_full()
        .h(high)
        .px(8.)
        .gap(8.)
        .items_center()
        .radius(look::radius::CONTROL)
        .fill(match (entry.is_shown, hover) {
            (true, _) => on.press(),
            (false, true) => on.hover(),
            (false, false) => Color::TRANSPARENT,
        })
        .press(on.press())
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.open_room(&id, tx))
        .on_hover_change(move |s: &mut Screen, over: bool, _: &mut Tx| {
            if over {
                s.sidebar.hover = Some(key.clone());
            } else if s.sidebar.hover.as_ref() == Some(&key) {
                s.sidebar.hover = None;
            }
        })
        .on_unmount(move |s: &mut Screen, _: &mut Tx| {
            if s.sidebar.hover.as_ref() == Some(&mounted) {
                s.sidebar.hover = None;
            }
        })
        .child(match &entry.look {
            Some(look) => art::agent(s, &entry.id, look, 18.).mx(-1.),
            None => rune::icon(&icons::ROOM, 16.).color(on.icon_mute()).a11y_hidden(),
        })
        .child(line(entry.name.clone(), ink).truncate_fade().grow(1.).w(0.))
        .children(sign.map(|(mark, _)| mark))
}

fn chat(s: &Screen, on: &Ground, entry: &Entry, n: usize, high: f32) -> El {
    if let Some(naming) = s.naming.as_ref().filter(|naming| naming.is(&entry.id, Place::List)) {
        return row()
            .w_full()
            .h(high)
            .items_center()
            .child(sure::name_field(on, naming).key("rename-in-place"));
    }
    let hover = s.sidebar.drag.is_none() && s.sidebar.hover.as_ref() == Some(&entry.key);
    let ink = if entry.is_shown || hover { on.ink } else { on.mute };
    let title = line(entry.title.clone(), ink).truncate_fade().w_full();
    let target = entry.target();
    // a thin line leads from the folder down to its chats, below the middle of its icon
    let indent = (!entry.pinned && !s.sidebar.order.flat).then(|| {
        el().absolute(15.5, 0.)
            .w(1.)
            .h(high + GAP)
            .fill(on.border())
            .a11y_hidden()
    });
    let inner = if indent.is_some() { 24. } else { 0. };
    let mut chat = row()
        .role("option")
        .focus_selected(entry.is_shown)
        .grow(1.)
        .w(0.)
        .h(high)
        .pl(inner)
        .items_center()
        .focusable(true)
        .on_press(move |s: &mut Screen, tx: &mut Tx| target.open(s, tx))
        .children(indent)
        .child(
            row()
                .grow(1.)
                .w(0.)
                .h(high)
                .px(8.)
                .items_center()
                .gap(8.)
                .radius(look::radius::CONTROL)
                .fill(match (entry.is_shown, hover) {
                    (true, _) => on.press(),
                    (false, true) => on.hover(),
                    (false, false) => Color::TRANSPARENT,
                })
                .press(on.press())
                .children(match &entry.agent {
                    Some(id) => Some(agents::face(s, Some(id), id, 16.)),
                    None if entry.pinned => Some(rune::icon(&icons::CHAT, 16.).color(on.icon_mute()).a11y_hidden()),
                    None => None,
                })
                .child(title.grow(1.).w(0.))
                .children(entry.does.map(|does| sign(on, does, &entry.title))),
        );
    if entry.is_shown {
        chat = chat
            .on_visible(|s: &mut Screen, seen: bool, tx: &mut Tx| {
                s.row_is_seen = seen;
                tx.live_only();
            })
            .on_unmount(|s: &mut Screen, tx: &mut Tx| {
                s.row_is_seen = false;
                tx.live_only();
            });
    }
    if let Some(id) = entry.id.clone() {
        chat = chat.on_secondary_press(move |s: &mut Screen, at: PointerPress, _: &mut Tx| {
            s.opens_menu(id.clone(), Place::List, Some(at));
        });
    }
    if let Some(source) = Item::chat(entry, s.sidebar.order.flat) {
        chat = source.source(n, chat);
    }
    let key = entry.key.clone();
    let mounted = key.clone();
    let mut line = row()
        .w_full()
        .h(high)
        .items_center()
        .on_hover_change(move |s: &mut Screen, over: bool, _: &mut Tx| {
            if over {
                s.sidebar.hover = Some(key.clone());
            } else if s.sidebar.hover.as_ref() == Some(&key) {
                s.sidebar.hover = None;
            }
        })
        .on_unmount(move |s: &mut Screen, _: &mut Tx| {
            if s.sidebar.hover.as_ref() == Some(&mounted) {
                s.sidebar.hover = None;
            }
        })
        .child(chat);
    if hover && let Some(id) = entry.id.clone() {
        line = line.child(pin(on, format!("chat-{id}"), &entry.title, entry.pinned));
        if !entry.pinned {
            line = line.child(
                action_button(
                    on,
                    format!("delete-chat-{id}"),
                    format!("{} · {}", on.lang.text(words::DELETE), entry.title),
                    &icons::CLOSE,
                )
                .on_press(move |s: &mut Screen, tx: &mut Tx| {
                    s.opens_menu(id.clone(), Place::List, None);
                    s.ask_before_deleting(tx);
                }),
            );
        }
    }
    line
}

/// What a chat does, in a word with its mark. The colour never says it alone.
fn sign(on: &Ground, does: Does, title: &str) -> El {
    let lang = on.lang;
    let dot = |colour: Color| el().size(7.0, 7.0).radius(3.5).fill(colour);
    let (mark, says) = match does {
        Does::Waits => (dot(on.wait), lang.text(words::NEEDS_YOU)),
        Does::Works => return working(on),
        Does::InTerminal => (dot(on.mute), lang.text(words::IN_TERMINAL)),
    };
    let colour = if does == Does::InTerminal {
        look::toward(on.mute, on.ink, 0.4)
    } else {
        on.ink
    };
    let width = |s| rune::text::measure(s, &[], look::SMALL, None).0;
    if width(title) + width(says) > WIDE - 72. {
        let (icon, tint) = match does {
            Does::Waits => (&icons::NEEDS, on.wait),
            Does::Works => (&icons::METER, on.ink),
            Does::InTerminal => (&icons::TERMINAL, on.mute),
        };
        return rune::icon(icon, 15.).color(tint).label(says);
    }
    row().gap(4.).items_center().child(mark).child(small(says, colour))
}
