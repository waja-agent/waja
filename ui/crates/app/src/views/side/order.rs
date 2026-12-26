//! Sidebar ordering uses stable chat IDs and full project paths.
use std::collections::BTreeMap;

use rune::{El, PointerEvent, Tx, el};

use super::{Action, Entry, ListRow, Screen, small};
use crate::look::Ground;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChatSort {
    #[default]
    Recent,
    Title,
    Manual,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SidebarOrder {
    pub pins: Vec<String>,
    pub projects: Vec<String>,
    pub empty_projects: Vec<String>,
    pub chats: BTreeMap<String, Vec<String>>,
    pub flat_chats: Vec<String>,
    /// How far each room was read: the number of its last line that was seen.
    pub rooms: BTreeMap<String, u64>,
    pub flat: bool,
    pub sort: ChatSort,
}

impl SidebarOrder {
    pub(super) fn arrange(&self, groups: &mut [Vec<ListRow>]) {
        if !self.flat && !self.projects.is_empty() {
            let rank = ranks(&self.projects);
            groups.sort_by_key(|group| match group.first() {
                Some(ListRow::Project { path, .. }) => rank.get(path.as_str()).copied().unwrap_or(usize::MAX),
                _ => usize::MAX,
            });
        }
        for group in groups {
            let (rows, saved) = match group.split_first_mut() {
                Some((ListRow::Project { path, .. }, rest)) => (rest, self.chats.get(path)),
                _ => (group.as_mut_slice(), Some(&self.flat_chats)),
            };
            match self.sort {
                ChatSort::Title => rows.sort_by_cached_key(|r| match r {
                    ListRow::Chat(entry) => Some(entry.title.to_lowercase()),
                    _ => None,
                }),
                ChatSort::Manual if let Some(saved) = saved => {
                    let rank = ranks(saved);
                    // New conversations stay easy to find above the manually sorted ones.
                    rows.sort_by_key(|r| match r {
                        ListRow::Chat(entry) => rank.get(entry.id.as_deref()?).copied(),
                        _ => None,
                    });
                }
                _ => {}
            }
        }
    }
}

fn ranks(keys: &[String]) -> BTreeMap<&str, usize> {
    keys.iter().enumerate().map(|(i, k)| (k.as_str(), i)).collect()
}

#[derive(Clone, PartialEq, Eq)]
enum Group {
    Restore,
    Pins,
    Projects,
    Folder(String),
    Flat,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Item {
    group: Group,
    key: String,
}

impl Item {
    pub(super) fn project(path: &str, pinned: bool) -> Self {
        if pinned {
            Self {
                group: Group::Pins,
                key: format!("project-{path}"),
            }
        } else {
            Self {
                group: Group::Projects,
                key: path.into(),
            }
        }
    }

    pub(super) fn chat(entry: &Entry, flat: bool) -> Option<Self> {
        let id = entry.id.as_ref()?;
        Some(if entry.pinned {
            Self {
                group: Group::Pins,
                key: format!("chat-{id}"),
            }
        } else {
            Self {
                group: if flat {
                    Group::Flat
                } else {
                    Group::Folder(entry.path.clone())
                },
                key: id.clone(),
            }
        })
    }

    fn restore() -> Self {
        Self {
            group: Group::Restore,
            key: String::new(),
        }
    }

    fn accepts(&self, source: &Self) -> bool {
        if self == source {
            return false;
        }
        match self.group {
            Group::Restore => source.group == Group::Pins,
            Group::Pins => true,
            Group::Projects => source.group != Group::Flat,
            Group::Folder(_) => matches!(source.group, Group::Pins | Group::Folder(_)),
            Group::Flat => matches!(source.group, Group::Pins | Group::Flat),
        }
    }

    fn drop_at(&self, s: &mut Screen, source: &Self, after: bool, tx: &mut Tx) {
        if !self.accepts(source) {
            return;
        }
        // A pin is a shortcut. Dragging it back out restores its original project.
        if self.group == Group::Pins {
            let key = match source.group {
                Group::Projects => format!("project-{}", source.key),
                Group::Pins => source.key.clone(),
                _ => format!("chat-{}", source.key),
            };
            let pins = &mut s.sidebar.order.pins;
            if self.key == key {
                return;
            }
            insert_at(pins, key, &self.key, after);
            s.save_sidebar();
            return;
        }
        if source.group == Group::Pins {
            if let Some(id) = source.key.strip_prefix("chat-")
                && let Some(chat) = s.shell.list().iter().find(|c| c.id == id)
            {
                s.folded_projects.remove(&chat.cwd);
            }
            s.sidebar.order.pins.retain(|pin| pin != &source.key);
            s.save_sidebar();
            return;
        }
        if let Group::Folder(from) = &source.group {
            let (folder, anchor) = match &self.group {
                Group::Projects => (&self.key, None),
                Group::Folder(folder) => (folder, Some(self.key.clone())),
                _ => return,
            };
            if folder != from {
                if s.sidebar.pending.is_some() {
                    return;
                }
                s.sidebar.pending = Some(Placement {
                    id: source.key.clone(),
                    from: from.clone(),
                    folder: folder.clone(),
                    anchor,
                    after,
                });
                s.act(
                    Action::Move {
                        chat: source.key.clone(),
                        folder: folder.clone(),
                    },
                    tx,
                );
                return;
            }
            if anchor.is_none() {
                return;
            }
        }
        let mut keys = siblings(s, &self.group);
        if !keys.contains(&source.key) || !keys.contains(&self.key) {
            return;
        }
        insert_at(&mut keys, source.key.clone(), &self.key, after);
        let order = &mut s.sidebar.order;
        match &self.group {
            Group::Projects => order.projects = keys,
            Group::Folder(path) => {
                order.chats.insert(path.clone(), keys);
                order.sort = ChatSort::Manual;
            }
            Group::Flat => {
                order.flat_chats = keys;
                order.sort = ChatSort::Manual;
            }
            _ => return,
        }
        s.save_sidebar();
    }

    pub(super) fn source(self, position: usize, row: El) -> El {
        row.drag_payload(Drag { item: self, position })
            .drag_threshold(5.)
            .on_payload_drag_start(|s: &mut Screen, payload, _| {
                s.sidebar.hover = None;
                s.sidebar.drag = payload.downcast_ref::<Drag>().cloned();
            })
            .on_payload_drag_end(|s: &mut Screen, _, _| {
                s.sidebar.drag = None;
                s.sidebar.marker = None;
            })
    }
}

fn insert_at(keys: &mut Vec<String>, key: String, anchor: &str, after: bool) {
    keys.retain(|k| k != &key);
    let at = keys
        .iter()
        .position(|k| k == anchor)
        .map_or(0, |n| n + usize::from(after));
    keys.insert(at, key);
}

// Include hidden siblings so that filtering never changes their relative order.
fn siblings(s: &Screen, group: &Group) -> Vec<String> {
    super::all_entries(s, false)
        .into_iter()
        .filter_map(|row| match row {
            ListRow::Project { path, .. } if *group == Group::Projects => Some(path),
            ListRow::Chat(entry)
                if !entry.pinned
                    && (*group == Group::Flat || matches!(group, Group::Folder(path) if *path == entry.path)) =>
            {
                entry.id
            }
            _ => None,
        })
        .collect()
}

pub(super) struct Placement {
    id: String,
    from: String,
    folder: String,
    anchor: Option<String>,
    after: bool,
}

impl Screen {
    /// Only apply the drop position once the CLI has saved the new working directory.
    pub(in crate::views) fn finish_move(&mut self) {
        let Some(place) = self.sidebar.pending.take_if(|p| !self.shell.moving(&p.id)) else {
            return;
        };
        let list = self.shell.list();
        if !list.iter().any(|c| c.id == place.id && c.cwd == place.folder) {
            return;
        }
        self.folded_projects.remove(&place.folder);
        let order = &mut self.sidebar.order;
        order.empty_projects.retain(|p| p != &place.folder && p != &place.from);
        if !list.iter().any(|c| c.cwd == place.from) {
            order.empty_projects.push(place.from.clone());
        }
        if let Some(old) = order.chats.get_mut(&place.from) {
            old.retain(|key| key != &place.id);
        }
        if place.anchor.is_some() || order.sort == ChatSort::Manual {
            let mut keys = siblings(self, &Group::Folder(place.folder.clone()));
            insert_at(&mut keys, place.id, place.anchor.as_deref().unwrap_or(""), place.after);
            self.sidebar.order.chats.insert(place.folder, keys);
            self.sidebar.order.sort = ChatSort::Manual;
        }
        self.save_sidebar();
    }
}

// Position is only a tie-breaker for a drop near the centre of another row.
// Use the latest order and stable identities at drop time, even if a chat updated mid-drag.
#[derive(Clone)]
pub(super) struct Drag {
    item: Item,
    position: usize,
}

/// The unused area below the last row also belongs to Projects.
pub(super) fn trailing_space() -> El {
    el().w_full()
        .grow(1.)
        .a11y_hidden()
        .accepts_payload(|_: &Screen, p| p.downcast_ref::<Drag>().is_some_and(|d| d.item.group == Group::Pins))
        .on_payload_drop_as(|s: &mut Screen, drag: &Drag, _, tx: &mut Tx| {
            Item::restore().drop_at(s, &drag.item, false, tx)
        })
}

pub(super) fn target(mut row: El, s: &Screen, on: &Ground, entries: &[ListRow], n: usize, high: f32) -> El {
    let sidebar = &s.sidebar;
    let project_drag = sidebar.drag.as_ref().is_some_and(|d| d.item.group == Group::Projects);
    let child = matches!(entries[n], ListRow::Chat(_));
    let dest = match &entries[n] {
        ListRow::Shortcut { path, .. } => Item::project(path, true),
        ListRow::Project { path, .. } => Item::project(path, false),
        ListRow::Chat(entry) if project_drag && !entry.pinned => Item::project(&entry.path, false),
        ListRow::Chat(entry) => {
            let Some(item) = Item::chat(entry, sidebar.order.flat) else {
                return row;
            };
            item
        }
        ListRow::Recents(_) | ListRow::Rooms | ListRow::Room(_) | ListRow::Thread(_) => return row,
        ListRow::Pinned | ListRow::Projects => {
            // without a pin the head of the projects is where one is put
            let restore = matches!(entries[n], ListRow::Projects) && matches!(entries[0], ListRow::Pinned);
            if let Some(drag) = &sidebar.drag
                && (drag.item.group == Group::Pins) == restore
            {
                let label = if restore {
                    "วางที่นี่เพื่อเลิกปักหมุด"
                } else {
                    "วางที่นี่เพื่อปักหมุด"
                };
                row = rune::row()
                    .w_full()
                    .h(high)
                    .items_center()
                    .pl(8.)
                    .radius(6.)
                    .fill(on.touched(on.paper))
                    .child(small(on.lang.text(label), on.ink));
            }
            if restore {
                Item::restore()
            } else {
                Item {
                    group: Group::Pins,
                    key: String::new(),
                }
            }
        }
    };
    if sidebar.drag.as_ref().is_some_and(|d| d.item == dest) {
        row = row.opacity(0.48);
    }
    // Draw the lower edge of an expanded project beneath its last chat.
    if let Some((target, after)) = &sidebar.marker
        && *target == dest
    {
        let next_chat = matches!(entries.get(n + 1), Some(ListRow::Chat(_)));
        if dest.key.is_empty() || (!project_drag && dest.group == Group::Projects) {
            row = row.radius(6.).fill(on.pressed(on.paper));
        } else if !project_drag || dest.group == Group::Pins || (if *after { !next_chat } else { !child }) {
            row = row.child(
                el().key("sidebar-insertion")
                    .absolute(0., if *after { high - 2. } else { 0. })
                    .w_full()
                    .h(2.)
                    .radius(1.)
                    .fill(on.ink)
                    .a11y_hidden(),
            );
        }
    }
    let project_child = matches!(&entries[n], ListRow::Chat(entry) if !entry.pinned);
    let below = move |drag: &Drag, p: PointerEvent| {
        if project_child && drag.item.group == Group::Projects {
            return true;
        }
        let offset = p.y - p.h / 2.;
        if offset.abs() <= 4. {
            drag.position < n
        } else {
            offset > 0.
        }
    };
    let accept = dest.clone();
    let hover = dest.clone();
    row.accepts_payload(move |_: &Screen, p| p.downcast_ref::<Drag>().is_some_and(|d| accept.accepts(&d.item)))
        .on_payload_hover(move |s: &mut Screen, h, _| {
            if let (Some(point), Some(d)) = (h.point(), h.downcast_ref::<Drag>()) {
                s.sidebar.marker = Some((hover.clone(), below(d, point)));
            } else if s.sidebar.marker.as_ref().is_some_and(|(item, _)| *item == hover) {
                s.sidebar.marker = None;
            }
        })
        .on_payload_drop_as(move |s: &mut Screen, drag: &Drag, point, tx: &mut Tx| {
            dest.drop_at(s, &drag.item, below(drag, point), tx)
        })
}
