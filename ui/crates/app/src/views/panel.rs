//! Explicit file references and the browser. Nothing is read just by opening this pane.
use super::{
    chat,
    parts::{self, Kind, icons, lines, small, strong},
    side,
    window::Screen,
};
use crate::{
    card, link,
    look::{Ground, Look},
};
use rune::{El, FileDialogOptions, ScrollSpec, TextEdit, Tx, col, el, row};
use rune_kit::{ScrollBar, TextInput};

#[derive(Copy, Clone, PartialEq)]
pub enum Tab {
    Files,
    Browser,
    Context,
    /// The settings of the room.
    Room,
}

mod preview;
pub mod viewer;

/// Between the sheets of the window. It can be dragged, and shows itself with the pointer only.
const HANDLE: f32 = 8.;
/// Between a sheet and the edge of the window.
pub(super) const SHELL: f32 = 8.;
/// What stands above the page of a narrow window.
const TOP: f32 = 60.;
/// What the buttons of the window take at the start of a sheet on macOS.
const LIGHTS: f32 = 70.;
const LEFT_MIN: f32 = 216.;
const CHAT_MIN: f32 = 400.;
const RIGHT_MIN: f32 = 360.;

#[derive(Default)]
pub(super) struct Panes {
    folded: Option<Tab>,
    /// The browser of the room lies below its settings.
    below: bool,
    left: Option<f32>,
    right: Option<f32>,
    start: Option<f32>,
    pub full: bool,
    request: Option<preview::Request>,
    owner: Option<Owner>,
    /// The agent of the room that has used the page last. Until its turn ends no other one does.
    held: Option<crate::chat::Slot>,
    /// The page was opened for somebody else than whoever has it now: the user may look at it, and no agent.
    foreign: bool,
    sequence: u64,
    active: Option<(u64, crate::chat::Slot, u64)>,
}

/// Whose agents may use the page. There is one page in a window.
#[derive(Clone, PartialEq)]
enum Owner {
    Chat(crate::chat::Slot),
    Room(String),
}

impl Panes {
    pub(super) fn cancel_request(&mut self) {
        self.request = None;
    }

    fn belongs_to(&mut self, owner: Option<Owner>) {
        if self.owner != owner {
            self.held = None;
        }
        self.owner = owner;
    }
}

impl Screen {
    pub(super) fn select_panel(&mut self, tab: Tab) {
        if tab == Tab::Browser && self.studio.embedded && self.studio.web.is_none() {
            if let Some(host) = &mut self.host {
                host.browser_theme(self.studio.dark);
            }
            let here = self.owner_here();
            self.studio.panes.belongs_to(here);
            self.studio.panes.foreign = false;
            let view = rune::NativeView::new();
            view.set_occupied(true);
            self.studio.web = Some(view);
        }
        if tab == Tab::Browser && !self.has_browser_here() {
            let here = self.owner_here();
            self.studio.panes.belongs_to(here);
            self.studio.panes.foreign = true;
        }
        self.studio.panes.folded = None;
        self.studio.panel = Some(tab);
        self.beside.under = true;
    }

    /// The settings of a room, where a chat has its files. Those are there again beside the chat.
    pub(super) fn shows_room_panel(&mut self) {
        let of_chat = self.studio.panel.filter(|tab| matches!(tab, Tab::Files | Tab::Browser));
        let folded = of_chat.or(self.studio.panes.folded);
        let sees = self.panel_here();
        let below = sees == Some(Tab::Browser) || (sees == Some(Tab::Room) && self.studio.panes.below);
        self.select_panel(Tab::Room);
        self.studio.panes.folded = folded;
        self.studio.panes.below = below;
        self.studio.panes.full = false;
    }

    /// The chat or the room that is in the window.
    fn owner_here(&self) -> Option<Owner> {
        if in_room(self) {
            return self.shell.open_room().map(|id| Owner::Room(id.to_owned()));
        }
        self.shell.shown().map(Owner::Chat)
    }

    /// Whether the page is seen where the window is: that of a room is beside that room only, and that of a
    /// chat beside the chats only.
    fn has_browser_here(&self) -> bool {
        match &self.studio.panes.owner {
            Some(Owner::Room(id)) => in_room(self) && self.shell.open_room() == Some(id),
            Some(Owner::Chat(_)) | None => !in_room(self),
        }
    }

    /// The panel that is seen beside the page. It takes turns with an open thread: what was opened last lies
    /// over the other one. A room has its settings, a file or the changes of a turn, and its browser.
    pub(super) fn panel_here(&self) -> Option<Tab> {
        let tab = self.studio.panel?;
        let under = self.beside.under;
        let seen = match self.shell.page() {
            crate::shell::Page::Chat => {
                let is_seen = tab != Tab::Context || super::context::visible(self);
                let is_seen = is_seen && (tab != Tab::Browser || self.has_browser_here());
                in_chat(self) && tab != Tab::Room && is_seen && (under || self.shell.open_thread().is_none())
            }
            crate::shell::Page::Room => {
                let is_seen = match tab {
                    Tab::Room => true,
                    Tab::Files => self.studio.open.is_some(),
                    Tab::Browser => self.has_browser_here(),
                    Tab::Context => false,
                };
                under && is_seen
            }
            _ => false,
        };
        seen.then_some(tab)
    }

    pub(super) fn toggle_panel(&mut self) {
        if matches!(self.panel_here(), Some(Tab::Files | Tab::Browser)) {
            self.fold_panel();
        } else {
            self.select_panel(self.studio.panes.folded.unwrap_or(Tab::Files));
        }
    }

    fn fold_panel(&mut self) {
        self.beside.under = false;
        if self.studio.panel == Some(Tab::Room) {
            self.studio.panel = None;
            // what a chat has stays as it is, and what lay below is there again
            if std::mem::take(&mut self.studio.panes.below) && in_room(self) && self.has_browser_here() {
                self.select_panel(Tab::Browser);
            }
            return;
        }
        self.cancel_control(None);
        self.studio.panes.full = false;
        self.studio.panes.request = None;
        self.studio.panes.folded = self.studio.panel.take().filter(|t| *t != Tab::Context);
    }

    pub(super) fn close_panel(&mut self) {
        let of_room = self.studio.panel == Some(Tab::Room);
        self.fold_panel();
        if of_room {
            return;
        }
        self.studio.panes.folded = None;
        self.studio.open = None;
        self.studio.web = None;
    }
}

fn in_chat(s: &Screen) -> bool {
    s.shell.page() == crate::shell::Page::Chat && s.studio.page.is_none()
}

fn in_room(s: &Screen) -> bool {
    s.shell.page() == crate::shell::Page::Room
}

fn left_max(s: &Screen, width: f32) -> f32 {
    let pane = matches!(s.panel_here(), Some(Tab::Files | Tab::Browser | Tab::Room)) || s.thread_here().is_some();
    let reserve = if pane { RIGHT_MIN + HANDLE } else { 0. };
    (width - CHAT_MIN - HANDLE - SHELL - reserve).min(420.)
}

pub(super) fn sidebar_width(s: &Screen, width: f32) -> f32 {
    if width < super::window::NARROW || s.studio.collapsed(s) {
        return 0.;
    }
    if !in_chat(s) && !in_room(s) {
        return side::WIDE;
    }
    let max = left_max(s, width);
    if max < LEFT_MIN {
        return 0.;
    }
    s.studio.panes.left.unwrap_or(side::WIDE).clamp(LEFT_MIN, max)
}

pub(super) fn left_handle(s: &Screen, on: &Ground, width: f32, left: f32) -> Option<El> {
    (left > 0. && (in_chat(s) || in_room(s))).then(|| handle(on, true, left, left_max(s, width)))
}

fn handle(on: &Ground, left: bool, width: f32, max: f32) -> El {
    use rune::Phase;
    let min = if left { LEFT_MIN } else { RIGHT_MIN };
    let label = if left {
        "ปรับความกว้างแถบซ้าย"
    } else {
        "ปรับความกว้างแผงขวา"
    };
    // Keep the target mounted until release so a drag past the edge can be reversed.
    col()
        .key(if left { "resize-sidebar" } else { "resize-panel" })
        .w(HANDLE)
        .h_full()
        .center()
        .hit()
        .cursor(rune::Cursor::ResizeEw)
        .label(on.lang.text(label))
        .hover_group()
        .child(el().w(2.).h(38.).radius(1.).fill(on.edge).group_opacity(0., 1.))
        .on_drag(move |s: &mut Screen, d, _| {
            let panes = &mut s.studio.panes;
            if d.phase == Phase::Down {
                panes.start = Some(width);
                return;
            }
            let Some(start) = panes.start else { return };
            let raw = start + if left { d.dx } else { -d.dx };
            let value = if left { &mut panes.left } else { &mut panes.right };
            if d.cancelled() {
                *value = Some(start);
            } else if d.phase == Phase::Up && raw < min / 2. {
                *value = Some(start);
                if left {
                    s.studio.hide_side = true;
                } else {
                    s.fold_panel();
                }
            } else if !left && d.phase == Phase::Up && raw > max + CHAT_MIN / 2. {
                *value = Some(start);
                panes.full = true;
            } else {
                *value = Some(raw.clamp(min, max));
            }
            if d.phase == Phase::Up {
                s.studio.panes.start = None;
            }
        })
}

pub(super) fn native_browser(s: &Screen) -> bool {
    !s.lists && s.native_title && s.panel_here() == Some(Tab::Browser) && s.studio.web.is_some()
}

/// The page as a sheet of the window: a little higher than what it lies on, with round corners.
pub(super) fn sheet(on: &Ground, page: El) -> El {
    on.raised(page.fill(on.paper).radius(crate::look::radius::ROW))
}

/// What stands beside the page.
#[derive(Clone, Copy, PartialEq)]
enum Beside {
    Tab(Tab),
    Thread,
}

/// How a window that is so wide is shared out between its sheets.
struct Shares {
    beside: Option<Beside>,
    /// Before the first sheet, at the edges, and all sheets together.
    before: f32,
    shell: f32,
    width: f32,
    /// The panel, and the most it can have. `shared` if the chat stands beside it.
    split: f32,
    max: f32,
    shared: bool,
}

fn shares(s: &Screen, wide: f32) -> Shares {
    let left = sidebar_width(s, wide);
    // on a narrow window the page is all there is, and so is a panel that has the whole window
    let tab = s.panel_here();
    let full = s.studio.panes.full && tab.is_some();
    let shell = if wide < super::window::NARROW || full {
        0.
    } else {
        SHELL
    };
    let before = if left > 0. { left + HANDLE } else { shell };
    let width = wide - before - shell;
    let thread = s.thread_here().map(|_| Beside::Thread);
    let beside = tab.map(Beside::Tab).or(thread);
    let max = width - CHAT_MIN - HANDLE;
    let shared = beside.is_some() && !full && max >= RIGHT_MIN;
    let split = if beside.is_none() {
        0.
    } else if !shared {
        width
    } else {
        let default = match beside {
            Some(Beside::Tab(Tab::Context)) => (width * 0.465).min(640.),
            Some(Beside::Thread) => (width * 0.38).min(480.),
            Some(Beside::Tab(Tab::Room)) => (width * 0.36).min(400.),
            _ => (width * 0.42).min(530.),
        };
        s.studio.panes.right.unwrap_or(default).clamp(RIGHT_MIN, max)
    };
    Shares {
        beside,
        before,
        shell,
        width,
        split,
        max,
        shared,
    }
}

/// Whether the head of the chat is where macOS has the buttons of the window.
pub(super) fn head_at_edge(s: &Screen, wide: f32) -> bool {
    let shares = shares(s, wide);
    s.native_title
        && (in_chat(s) || in_room(s))
        && wide >= super::window::NARROW
        && sidebar_width(s, wide) == 0.
        && shares.width > shares.split
}

pub fn layout(s: &Screen, look: &Look, size: (f32, f32), narrow: bool, touch: bool) -> El {
    let on = &look.window;
    let Shares {
        beside,
        before,
        shell,
        width,
        split,
        max,
        shared,
    } = shares(s, size.0);
    let laid = |page: El| if shell == 0. { page } else { sheet(on, page) };
    let high = size.1 - if narrow { TOP } else { 2. * shell };
    let chat = (width > split).then(|| {
        let wide = width - split - if shared { HANDLE } else { 0. };
        let inset = if head_at_edge(s, size.0) { LIGHTS } else { 0. };
        if in_room(s) {
            let page = super::room::page(s, look, (wide, high), (narrow, touch), inset);
            return laid(page).grow(1.).w(0.).h_full();
        }
        let page = chat::page(
            s,
            look,
            on.kit.dark,
            (wide, size.1 - 2. * shell),
            (narrow, touch),
            inset,
        );
        laid(page.key(chat::PANE)).grow(1.).w(0.).h_full()
    });
    let pane = beside.map(|beside| {
        let pane = match beside {
            Beside::Tab(Tab::Room) => super::room::settings::pane(s, look, !shared, touch),
            Beside::Tab(tab) => pane(s, on, tab, split),
            Beside::Thread => super::room::thread::pane(s, look, (split, high), !shared, touch),
        };
        laid(pane).w(split).h_full().key("right-pane")
    });
    row()
        .w_full()
        .h_full()
        .py(shell)
        .pr(shell)
        .pl(if sidebar_width(s, size.0) > 0. { 0. } else { before })
        .children(chat)
        .children(shared.then(|| handle(&look.side, false, split, max)))
        .children(pane)
}

pub(super) fn expand(s: &Screen, on: &Ground) -> El {
    let (label, icon) = if s.studio.panes.full {
        ("กลับไปมุมมองแยก", &icons::RESTORE)
    } else {
        ("ขยายเต็มหน้าต่าง", &icons::GROW)
    };
    parts::button(on, Kind::Plain, on.lang.text(label))
        .ghost()
        .round(icon)
        .on_press(|s: &mut Screen| s.studio.panes.full = !s.studio.panes.full)
        .build()
        .key("expand-panel")
}

fn pane(s: &Screen, on: &Ground, tab: Tab, width: f32) -> El {
    if native_browser(s) {
        return col().w(width).h_full().child(browser(s, on));
    }
    if tab == Tab::Context {
        return super::context::pane(s, on, width);
    }
    let lang = on.lang;
    let select = |t, name, icon| {
        let button = parts::button(on, Kind::Plain, name)
            .ghost()
            .icon(icon)
            .on_press(move |s: &mut Screen| {
                s.select_panel(t);
            })
            .build();
        if t == tab {
            button.fill(on.pressed(on.paper))
        } else {
            button
        }
    };
    // beside a room there is nothing but what was opened there
    let ways = in_chat(s).then(|| {
        [
            select(Tab::Files, lang.text("ไฟล์"), &icons::FOLDER),
            select(Tab::Browser, lang.text("เบราว์เซอร์"), &icons::WORLD),
        ]
    });
    let tabs = row()
        .w_full()
        .gap(6.)
        .items_center()
        .children(ways.into_iter().flatten())
        .child(el().grow(1.))
        .children(in_chat(s).then(|| expand(s, on)))
        .child(
            parts::button(on, Kind::Plain, lang.text("ปิดแผง"))
                .ghost()
                .round(&icons::CLOSE)
                .on_press(|s: &mut Screen| {
                    s.close_panel();
                })
                .build(),
        );
    let body = match tab {
        Tab::Context | Tab::Room => unreachable!(),
        Tab::Files => match &s.studio.open {
            Some(open) => viewer::view(s, on, open),
            None => files(s, on),
        },
        Tab::Browser => browser(s, on),
    };
    let shows_file = tab == Tab::Files && s.studio.open.is_some();
    col()
        .w(width)
        .h_full()
        .px(10.)
        .pb(10.)
        .gap(10.)
        .pt(10.)
        .child(tabs)
        .child(
            col()
                .w_full()
                .grow(1.)
                .min_h(0.)
                .radius(crate::look::radius::CONTROL)
                .fill(if shows_file { on.code() } else { on.field })
                .border(1., on.line)
                .padding(if shows_file { 1. } else { 14. }) // the lines stay off the border
                .child(body),
        )
}

fn files(s: &Screen, on: &Ground) -> El {
    let lang = on.lang;
    let folder = s
        .shell
        .shown()
        .and_then(|slot| s.shell.chat(slot))
        .map_or(&s.shell.settings().folder, |c| &c.cwd);
    let add = parts::button(on, Kind::Plain, lang.text("เลือกไฟล์"))
        .icon(&icons::NEW)
        .small()
        .on_press(|_: &mut Screen, tx: &mut Tx| {
            tx.open_files(FileDialogOptions::default(), |s: &mut Screen, result, _| match result {
                Ok(Some(files)) => {
                    for file in files {
                        let path = file.to_string_lossy().into_owned();
                        if !s.studio.files.contains(&path) {
                            s.studio.files.push(path);
                        }
                    }
                }
                Err(err) => s.note = Some(err.to_string()),
                _ => {}
            })
        })
        .build();
    let entries = s.studio.files.iter().enumerate().map(|(i, path)| {
        let name = parts::honest(path);
        let path = path.clone();
        row()
            .w_full()
            .gap(6.)
            .items_center()
            .child(
                row()
                    .grow(1.)
                    .w(0.)
                    .min_h(36.)
                    .items_center()
                    .role("button")
                    .focusable(true)
                    .hover_fill(on.touched(on.field))
                    .on_press(move |s: &mut Screen, tx: &mut Tx| {
                        s.close_panel();
                        s.insert(&format!("{} ", parts::honest(&path)), tx);
                    })
                    .child(
                        small(&name, on.ink)
                            .truncate_head()
                            .w_full()
                            .help_when_truncated(parts::loose(&name)),
                    ),
            )
            .child(
                parts::button(on, Kind::Plain, lang.text("เอาออกจากรายการ"))
                    .small()
                    .round(&icons::CLOSE)
                    .on_press(move |s: &mut Screen| {
                        s.studio.files.remove(i);
                    })
                    .build(),
            )
    });
    col()
        .w_full()
        .h_full()
        .gap(12.)
        .scroll(ScrollSpec::default())
        .child(strong(lang.text("โฟลเดอร์ทำงาน"), on.ink))
        .child(
            lines(parts::honest(&card::tilde(folder, &s.home)), on.ink)
                .wrap_anywhere()
                .selectable(true),
        )
        .child(add)
        .child(lines(lang.text("เลือกชื่อไฟล์เพื่อใส่พาธในข้อความก่อนส่ง"), on.mute))
        .children(entries)
        .scroll_bar_styled(on.bar())
}

fn valid(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://")) && link::opens(url)
}
fn launch(s: &mut Screen, tx: &mut Tx) {
    let url = s.studio.address.text.trim().to_string();
    if valid(&url) {
        s.open_link(&url, tx);
    }
}

fn browser(s: &Screen, on: &Ground) -> El {
    let lang = on.lang;
    if s.image_preview.is_some() {
        return el().w_full().h_full().fill(on.paper);
    }
    if let Some(view) = &s.studio.web {
        let round = if s.studio.panes.full {
            0.
        } else {
            crate::look::radius::ROW
        };
        return el()
            .key("web-content")
            .w_full()
            .h_full()
            .radius(round)
            .native_view(view);
    }
    let url = s.studio.address.text.trim();
    let field = TextInput::new(&s.studio.address)
        .label(lang.text("ที่อยู่เว็บ"))
        .placeholder("https://")
        .width(None)
        .on_edit(|s: &mut Screen| -> &mut TextEdit { &mut s.studio.address })
        .on_submit(launch);
    let open = parts::button(on, Kind::Plain, lang.text("เปิดในเบราว์เซอร์"))
        .small()
        .round(&icons::GROW)
        .off(!valid(url))
        .on_press(launch)
        .build();
    let note = if url.is_empty() {
        lang.text("ใส่ URL แล้วกด Enter เพื่อเปิดในเบราว์เซอร์ของเครื่อง")
    } else if valid(url) {
        lang.text("เปิดด้วยเบราว์เซอร์ของเครื่อง")
    } else {
        lang.text("กรอกที่อยู่แบบ https:// หรือ http:// ให้ครบ")
    };
    col()
        .w_full()
        .h_full()
        .child(
            row()
                .w_full()
                .gap(8.)
                .items_center()
                .child(parts::field(on, field).key("address").grow(1.).w(0.))
                .child(open),
        )
        .child(
            col()
                .w_full()
                .grow(1.)
                .center()
                .gap(12.)
                .child(rune::icon(&icons::WORLD, 30.).color(on.mute))
                .child(lines(note, on.mute).align(rune::Align::Center)),
        )
}
