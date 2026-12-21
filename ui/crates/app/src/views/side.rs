//! The menu of the window and the list of the chats.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::rc::Rc;

use rune::{Color, Current, El, GrowthSpec, Icon, PointerPress, ScrollSpec, Tx, col, el, row, text};
use rune_kit::ScrollBar;

use super::chat::FIELD;
use super::parts::{self, Kind, icons, small, strong};
use super::sure::{self, Place};
use super::window::Screen;
use crate::card;
use crate::chat::{Chat, From, Slot, Trouble};
use crate::look::{self, Ground, Look};
use crate::shell::{Action, Page};
use crate::words;

pub(super) const WIDE: f32 = 236.0;

use super::studio::View;

pub fn side(s: &Screen, look: &Look, dark: bool) -> El {
    let lang = look.window.lang;
    let mut panel = look.panel.clone();
    if dark {
        panel.paper = Color::srgb(0x0a0a0a);
    }
    let on = &panel;
    let go = |name, icon, view| {
        entry(on, name, icon, 0, s.studio.page == Some(view), false)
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
        &icons::RENAME,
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
            .small()
            .round(&icons::SPLIT)
            .on_press(|s: &mut Screen| s.studio.hide_side = true)
            .build()
    });
    let projects = row()
        .w_full()
        .items_center()
        .pt(6.)
        .pl(10.)
        .child(
            small(
                lang.text(if s.flat_chats {
                    words::CHATS
                } else {
                    "โปรเจกต์"
                }),
                on.mute,
            )
            .grow(1.),
        )
        .child(
            parts::button(on, Kind::Plain, lang.text(words::CHAT))
                .small()
                .round(&icons::CHAT)
                .on_press(|s: &mut Screen, tx: &mut Tx| s.act(Action::Page(Page::Chat), tx))
                .build()
                .key(words::CHAT),
        )
        .child(
            parts::button(on, Kind::Plain, lang.text("แชทในโฟลเดอร์ใหม่"))
                .small()
                .round(&icons::NEW)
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
                })
                .build(),
        )
        .child(
            parts::button(
                on,
                Kind::Plain,
                lang.text(if s.flat_chats {
                    "รวมแชทตามโปรเจกต์"
                } else {
                    "เรียงแชทตามเวลาล่าสุด"
                }),
            )
            .small()
            .round(&icons::SET_UP)
            .on_press(|s: &mut Screen| s.flat_chats = !s.flat_chats)
            .build()
            .key("group-chats"),
        );
    let waits = card::pending_count(&s.shell);
    let settings = parts::button(on, Kind::Plain, lang.text(words::SET_UP))
        .small()
        .round(&icons::SET_UP)
        .on_press(|s: &mut Screen, tx: &mut Tx| s.act(Action::Page(Page::Setup), tx))
        .build()
        .key(words::SET_UP);
    col()
        .key("side")
        .role("navigation")
        .label(lang.text(words::MENU))
        .w(WIDE)
        .h_full()
        .px(6.)
        .gap(2.)
        .fill(on.paper)
        .child(
            row()
                .w_full()
                .h(48.)
                .items_center()
                .child(el().grow(1.).h_full().window_drag())
                .children(collapse),
        )
        .child(start)
        .child(go(lang.text("เอเจนต์"), &icons::BOT, View::Agents))
        .child(go("Swarm Dashboard", &super::dashboard::ICON, View::Dashboard))
        .child(go(lang.text("เครื่องมือ"), &icons::GRID, View::Abilities))
        .child(go(lang.text("รูปลักษณ์"), &icons::PALETTE, View::Design))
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
        .child(projects)
        .child(list(s, on, dark))
        .child(
            row()
                .w_full()
                .items_center()
                .gap(6.)
                .pb(8.)
                .px(4.)
                .child(parts::mark(on, 28.).a11y_hidden())
                .child(el().grow(1.))
                .child(settings),
        )
}

/// Above the page of a narrow window.
pub fn top(s: &Screen, look: &Look) -> El {
    let lang = look.window.lang;
    let on = &look.panel;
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
    let button = parts::button(on, Kind::Plain, lang.text(words::NEW_CHAT)).small();
    let button = if round {
        button.round(&icons::NEW)
    } else {
        button.icon(&icons::NEW)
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
    } else {
        (on.paper, on.ink)
    };
    let number = (count > 0).then(|| {
        el().h(22.0)
            .min_w(22.0)
            .px(7.0)
            .radius(11.0)
            .center()
            .fill(on.wait)
            .child(strong(count.to_string(), on.on_wait))
    });
    let says = if count > 0 { lang.needs(count) } else { name.into() };
    let mut entry = row()
        .role("button")
        .label(says)
        .h(if narrow { 44. } else { 32. })
        .px(if narrow { 12.0 } else { 10.0 })
        .gap(10.0)
        .items_center()
        .radius(6.)
        .fill(ground)
        .focusable(true);
    if !is_here {
        entry = entry.hover_fill(on.touched(ground)).press_fill(on.pressed(ground));
    } else {
        entry = entry.current(Current::Page);
    }
    let name = text(name)
        .font(if is_here {
            look::strong(look::SMALL)
        } else {
            look::SMALL
        })
        .color(ink);
    if narrow {
        entry.gap(6.0).child(name).children(number)
    } else {
        entry
            .w_full()
            .child(parts::icon(icon, ink))
            .child(name.grow(1.0))
            .children(number)
    }
}

// ---- the chats ----

/// A row of the list: a chat that `waja` has kept, or one that only the app has.
enum ListRow {
    Project { key: String, path: String },
    Chat(Entry),
}

impl ListRow {
    fn key(&self) -> &str {
        match self {
            Self::Project { key, .. } => key,
            Self::Chat(entry) => &entry.key,
        }
    }
}

struct Entry {
    key: String,
    /// What `waja` calls it.
    id: Option<String>,
    slot: Option<Slot>,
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

/// The chats, the newest first. Those that `waja` does not know yet are newer than all others.
fn entries(s: &Screen) -> Vec<ListRow> {
    let lang = s.shell.settings().language;
    let shown = s
        .shell
        .shown()
        .filter(|_| s.studio.page.is_none() && s.shell.page() == Page::Chat);
    let new = s.shell.unlisted().into_iter().map(|chat| {
        (
            chat.cwd.as_str(),
            Entry {
                key: format!("new-{}", chat.slot),
                id: chat.id.clone(),
                slot: Some(chat.slot),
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
                key: format!("chat-{}", item.id),
                id: Some(item.id.clone()),
                slot: None,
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
    let all = new.chain(kept);
    if s.flat_chats {
        return all.map(|(_, entry)| ListRow::Chat(entry)).collect();
    }
    // The first chat encountered determines its project's place in recency order.
    // Keep the full path as identity even when two projects have the same name.
    let mut groups = Vec::new();
    let mut index = BTreeMap::new();
    for (folder, entry) in all {
        let path = if folder.is_empty() {
            s.shell.settings().folder.as_str()
        } else {
            folder
        };
        let idx = *index.entry(path).or_insert_with(|| {
            groups.push(vec![ListRow::Project {
                key: format!("project-{path}"),
                path: path.to_owned(),
            }]);
            groups.len() - 1
        });
        if !s.folded_projects.contains(path) {
            groups[idx].push(ListRow::Chat(entry));
        }
    }
    groups.into_iter().flatten().collect()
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
        .find(|row| matches!(row,ListRow::Chat(entry) if entry.is_shown))
        .map(|row| row.key().to_owned());
    let keys = Rc::clone(&entries);
    let surface = on.paper;
    let is_panel = surface != s.look.of(dark).window.paper;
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
            32.0,
            move |_: &Screen, n| Cow::Owned(keys[n].key().to_owned()),
            move |s: &Screen, n| {
                let look = s.look.of(dark);
                let on = if is_panel { &look.panel } else { &look.window };
                match &entries[n] {
                    ListRow::Project { path, .. } => project(s, on, path),
                    ListRow::Chat(entry) => chat(s, on, entry, surface),
                }
                .position_in_set(n + 1, entries.len())
            },
        )
        .reveal_selected(true)
        .virtual_selected_row(shown.as_deref());
    let note = s
        .shell
        .list_note()
        .map(|why| el().w_full().pb(8.0).child(parts::why(on, "note-list", why, 10.0)));
    let scroll = col()
        .key("chats-view")
        .w_full()
        .h_full()
        .pb(10.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(rows);
    let scroll = el()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(scroll.scroll_bar_styled(on.bar()));
    col().w_full().grow(1.0).min_h(0.0).children(note).child(scroll)
}

fn project(s: &Screen, on: &Ground, path: &str) -> El {
    let default_project = path == s.shell.settings().folder || path.is_empty();
    let name = if default_project {
        on.lang.text("โปรเจกต์เริ่มต้น")
    } else {
        path.trim_end_matches('/')
            .rsplit('/')
            .next()
            .filter(|name| !name.is_empty())
            .unwrap_or(path)
    };
    let letter = if default_project {
        "D".into()
    } else {
        name.chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_default()
    };
    let folder = path.to_string();
    let closed = s.folded_projects.contains(path);
    let toggle = row()
        .grow(1.)
        .w(0.)
        .h(32.)
        .px(4.)
        .items_center()
        .gap(8.)
        .role("button")
        .label(name.to_owned())
        .expanded(!closed)
        .focusable(true)
        .focus_group_item(false)
        .tab_always(true)
        .radius(6.)
        .hover_fill(on.touched(on.paper))
        .help(parts::honest(path))
        .on_press(move |s: &mut Screen| {
            if !s.folded_projects.remove(&folder) {
                s.folded_projects.insert(folder.clone());
            }
        })
        .child(
            el().size(17., 17.)
                .radius(4.)
                .border(1., on.line)
                .fill(on.field)
                .center()
                .a11y_hidden()
                .child(small(letter, on.ink).font(look::strong(look::SMALL)).a11y_hidden()),
        )
        .child(small(name.to_owned(), on.mute).truncate().grow(1.).w(0.))
        .children(closed.then(|| rune::icon(&icons::FOLD, 14.).color(on.mute)));
    let cwd = path.to_owned();
    let action = on.lang.text("แชทใหม่ในโปรเจกต์");
    let new_chat = el()
        .key(format!("new-project-chat-{path}"))
        .role("button")
        .label(format!("{action} · {name}"))
        .help(format!("{action} · {}", parts::honest(path)))
        .focusable(true)
        .tab_always(true)
        .focus_group_item(false)
        .size(32., 32.)
        .radius(6.)
        .center()
        .hover_fill(on.touched(on.paper))
        .press_fill(on.pressed(on.paper))
        .child(rune::icon(&icons::NEW, 16.).color(on.mute).a11y_hidden())
        .on_press(move |s: &mut Screen, tx: &mut Tx| {
            s.act(Action::NewProjectChat { cwd: cwd.clone() }, tx);
            tx.focus_when_shown(FIELD, false);
        });
    row()
        .w_full()
        .h(38.)
        .pt(6.)
        .items_center()
        .child(toggle)
        .child(new_chat)
}

fn chat(s: &Screen, on: &Ground, entry: &Entry, surface: Color) -> El {
    if let Some(naming) = s.naming.as_ref().filter(|naming| naming.is(&entry.id, Place::List)) {
        return el().w_full().child(sure::name_field(on, naming).key("rename-in-place"));
    }
    let ground = if entry.is_shown {
        crate::look::toward(surface, on.ink, 0.15)
    } else {
        surface
    };
    let title = text(&entry.title)
        .font(look::SMALL)
        .color(if entry.is_shown {
            on.ink
        } else {
            look::toward(on.mute, on.ink, 0.15)
        })
        .truncate()
        .help_when_truncated(parts::loose(&entry.title))
        .w_full();
    let (id, slot) = (entry.id.clone(), entry.slot);
    let indent = (!s.flat_chats).then(|| row().w(18.).h(32.).center().child(el().w(1.).h_full().fill(on.line)));
    let mut chat = row()
        .role("option")
        .focus_selected(entry.is_shown)
        .w_full()
        .h(32.)
        .pr(4.)
        .items_center()
        .focusable(true)
        .on_press(move |s: &mut Screen, tx: &mut Tx| {
            s.lists = false;
            let action = match (slot, &id) {
                (Some(slot), _) => Action::Show { slot },
                (None, Some(chat)) => Action::Pick { chat: chat.clone() },
                (None, None) => return,
            };
            s.act(action, tx);
        })
        .children(indent)
        .child(
            row()
                .grow(1.)
                .w(0.)
                .h(28.)
                .px(8.)
                .items_center()
                .gap(5.)
                .radius(6.)
                .fill(ground)
                .hover_fill(on.touched(ground))
                .press_fill(on.pressed(ground))
                .child(title.grow(1.).w(0.))
                .children(entry.does.map(|does| sign(on, does, &entry.title)))
                .children(
                    (entry.is_shown && entry.does.is_none())
                        .then(|| rune::icon(&icons::GRID, 14.).color(on.mute).a11y_hidden()),
                ),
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
    chat
}

/// What a chat does, in a word with its mark. The colour never says it alone.
fn sign(on: &Ground, does: Does, title: &str) -> El {
    let lang = on.lang;
    let dot = |colour: Color| el().size(8.0, 8.0).radius(4.0).fill(colour);
    let (mark, says) = match does {
        Does::Waits => (dot(on.wait), lang.text(words::NEEDS_YOU)),
        Does::Works => (dot(on.ink), lang.text(words::WORKS)),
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
        return rune::icon(icon, 15.).color(tint).label(says).help(says);
    }
    row().gap(4.).items_center().child(mark).child(small(says, colour))
}
