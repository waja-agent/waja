//! Sidebar ordering uses stable chat IDs and full project paths.
use std::collections::BTreeMap;

use rune::{El, PointerEvent, Tx, el};

use super::{Entry, ListRow, Screen};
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
    pub chats: BTreeMap<String, Vec<String>>,
    pub flat_chats: Vec<String>,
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

    fn accepts(&self, source: &Self) -> bool {
        self.group == source.group && self.key != source.key
    }

    fn drop_at(&self, s: &mut Screen, source: &Self, after: bool) {
        if !self.accepts(source) {
            return;
        }
        // Include filtered-out siblings. A drop only moves the dragged item.
        let mut keys = match &self.group {
            Group::Pins => s.sidebar.order.pins.clone(),
            group => super::all_entries(s, false)
                .into_iter()
                .filter_map(|row| match row {
                    ListRow::Project { path, .. } if *group == Group::Projects => Some(path),
                    ListRow::Chat(entry)
                        if !entry.pinned
                            && (*group == Group::Flat
                                || matches!(group, Group::Folder(path) if *path == entry.path)) =>
                    {
                        entry.id
                    }
                    _ => None,
                })
                .collect(),
        };
        let Some(from) = keys.iter().position(|k| k == &source.key) else {
            return;
        };
        let moved = keys.remove(from);
        let Some(target) = keys.iter().position(|k| k == &self.key) else {
            return;
        };
        let to = target + usize::from(after);
        if from == to {
            return;
        }
        keys.insert(to, moved);
        let order = &mut s.sidebar.order;
        match &self.group {
            Group::Pins => order.pins = keys,
            Group::Projects => order.projects = keys,
            Group::Folder(path) => {
                order.chats.insert(path.clone(), keys);
                order.sort = ChatSort::Manual;
            }
            Group::Flat => {
                order.flat_chats = keys;
                order.sort = ChatSort::Manual;
            }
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

// Position is only a tie-breaker for a drop near the centre of another row.
// Use the latest order and stable identities at drop time, even if a chat updated mid-drag.
#[derive(Clone)]
pub(super) struct Drag {
    item: Item,
    position: usize,
}

pub(super) fn target(mut row: El, s: &Screen, on: &Ground, entries: &[ListRow], n: usize) -> El {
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
        _ => return row,
    };
    if sidebar.drag.as_ref().is_some_and(|d| d.item == dest) {
        row = row.opacity(0.48);
    }
    // Draw the lower edge of an expanded project beneath its last chat.
    if let Some((target, after)) = &sidebar.marker
        && *target == dest
    {
        let next_chat = matches!(entries.get(n + 1), Some(ListRow::Chat(_)));
        if !project_drag || (if *after { !next_chat } else { !child }) {
            let height = if matches!(entries[n], ListRow::Project { .. }) {
                38.
            } else {
                32.
            };
            row = row.child(
                el().key("sidebar-insertion")
                    .absolute(0., if *after { height - 2. } else { 0. })
                    .w_full()
                    .h(2.)
                    .radius(1.)
                    .fill(on.ink)
                    .a11y_hidden(),
            );
        }
    }
    let below = move |drag: &Drag, p: PointerEvent| {
        if child && drag.item.group == Group::Projects {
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
        .on_payload_drop_as(move |s: &mut Screen, drag: &Drag, point, _: &mut Tx| {
            dest.drop_at(s, &drag.item, below(drag, point))
        })
}
