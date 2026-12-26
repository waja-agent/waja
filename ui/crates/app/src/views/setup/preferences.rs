//! Settings use a separate navigation column. First use still follows the missing steps.
mod devices;
mod qr;
use super::{Draw, NOTHING, Screen};
use crate::views::agents::Go;
use crate::views::parts::{self, Kind, icons, lines, small, strong};
use crate::views::sure::Sure;
use crate::views::{
    background,
    side::{self, order::ChatSort},
    updates, voice,
};
use crate::{
    card,
    look::{self, Ground},
    shell::{Action, Leave, Page, Step},
    words,
};
use rune::{El, Icon, ScrollSpec, TextEdit, Tx, col, el, row, text};
use rune_kit::{Menu, MenuItem, ScrollBar, TextInput};
use waja_protocol::KeyState;

#[derive(Default, Debug)]
pub(in crate::views) struct Navigation {
    current: Section,
    pair_remote: bool,
    copied: bool,
    revealed: std::cell::Cell<Option<i64>>,
    query: TextEdit,
    projects: TextEdit,
    menu: bool,
    popup: Option<Popup>,
    pub(in crate::views) background: background::Page,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Section {
    #[default]
    General,
    Appearance,
    Shortcuts,
    Providers,
    Models,
    Projects,
    Worktrees,
    Tools,
    Permissions,
    Background,
    Pairing,
    Browser,
    About,
}

use Section::*;

struct Info {
    id: &'static str,
    icon: &'static Icon,
    title: [&'static str; 2],
    subtitle: [&'static str; 2],
    keywords: &'static str,
}

impl Section {
    fn info(self) -> Info {
        match self {
            General => Info {
                id: "preferences",
                icon: &icons::SET_UP,
                title: ["Preferences", "ทั่วไป"],
                subtitle: [
                    "Choose how to organize chats and set your defaults.",
                    "จัดรายการแชทและกำหนดค่าเริ่มต้นของ Waja",
                ],
                keywords: "language layout sort context compact ภาษา หน้าตา แถบข้าง เรียง ย่อ บริบท",
            },
            Appearance => Info {
                id: "appearance",
                icon: &icons::PALETTE,
                title: ["Appearance", "รูปลักษณ์"],
                subtitle: [
                    "Choose a color scheme and how agent teams are shown.",
                    "เลือกธีมและวิธีแสดงทีมเอเจนต์ในแชท",
                ],
                keywords: "theme dark light system team agent office monitor ธีม มืด สว่าง ระบบ ทีม เอเจนต์",
            },
            Shortcuts => Info {
                id: "shortcuts",
                icon: &icons::SHIFT,
                title: ["Shortcuts", "ปุ่มลัด"],
                subtitle: [
                    "Keyboard controls for chat and settings.",
                    "ใช้แป้นพิมพ์ควบคุมหน้าแชทและการตั้งค่า",
                ],
                keywords: "keyboard voice speech microphone เสียง ไมค์ พูด",
            },
            Providers => Info {
                id: "providers",
                icon: &icons::CHIP,
                title: ["Providers", "ผู้ให้บริการ"],
                subtitle: [
                    "Connect a provider and manage its API key.",
                    "เชื่อมต่อผู้ให้บริการและจัดการคีย์ API",
                ],
                keywords: "url endpoint server address คีย์ ที่อยู่ เซิร์ฟเวอร์",
            },
            Models => Info {
                id: "models",
                icon: &icons::SPARK,
                title: ["Models", "โมเดล"],
                subtitle: [
                    "Choose the default model from your provider.",
                    "เลือกโมเดลเริ่มต้นจากผู้ให้บริการที่เชื่อมต่ออยู่",
                ],
                keywords: "inference ai",
            },
            Tools => Info {
                id: "tools",
                icon: &icons::GRID,
                title: ["Tools", "เครื่องมือ"],
                subtitle: [
                    "Choose favorite prompts for the Tools page in this window.",
                    "เลือกรายการโปรดสำหรับหน้าเครื่องมือในหน้าต่างนี้",
                ],
                keywords: "favorites prompts skills extensions คำสั่ง ทักษะ",
            },
            Worktrees => Info {
                id: "worktrees",
                icon: &icons::SPLIT,
                title: ["Worktrees", "Worktrees"],
                subtitle: [
                    "Choose how agents work with Git when you build a team.",
                    "เลือกวิธีใช้ Git เมื่อจัดทีมเอเจนต์ในหน้าต่างนี้",
                ],
                keywords: "swarm team ทีม โฟลเดอร์ แยก",
            },
            Projects => Info {
                id: "projects",
                icon: &icons::FOLDER,
                title: ["Projects", "โปรเจกต์"],
                subtitle: [
                    "Manage project folders and pinned shortcuts.",
                    "จัดการโฟลเดอร์ทำงานและโปรเจกต์ที่ปักหมุด",
                ],
                keywords: "folder directory workspace โฟลเดอร์ งาน ปักหมุด",
            },
            Permissions => Info {
                id: "permissions",
                icon: &icons::SHIELD,
                title: ["Permissions", "สิทธิ์การทำงาน"],
                subtitle: ["Choose when Waja asks for approval.", "เลือกว่าจะให้ Waja ขออนุญาตเมื่อใด"],
                keywords: "auto manual full access commands ask คำสั่ง อนุญาต ถาม",
            },
            Pairing => Info {
                id: "pairing",
                icon: &icons::DEVICES,
                title: ["Pairing", "จับคู่อุปกรณ์"],
                subtitle: [
                    "Chat with Waja from another device on your private network.",
                    "แชทกับ Waja จากอุปกรณ์อื่นในเครือข่ายส่วนตัวของคุณ",
                ],
                keywords: "QR code scan Wi-Fi remote access tailscale device phone awake sleep สแกน จับคู่ ทางไกล โทรศัพท์ หน้าจอ",
            },
            Browser => Info {
                id: "browser",
                icon: &icons::WORLD,
                title: ["Browser", "เบราว์เซอร์"],
                subtitle: [
                    "Import bookmarks and choose where links open.",
                    "นำเข้าบุ๊กมาร์กและเลือกวิธีเปิดลิงก์จากแชท",
                ],
                keywords: "links web bookmarks import chrome safari edge waja ลิงก์ เว็บ นำเข้า บุ๊กมาร์ก",
            },
            Background => Info {
                id: "background",
                icon: &icons::RUNNING,
                title: ["Background work", "ทำงานเบื้องหลัง"],
                subtitle: ["What goes on after you quit Waja.", "งานที่ทำต่อหลังออกจาก Waja"],
                keywords: "quit close keeper schedule limit ceiling tokens login start awake sleep ออก ปิดแอพ เพดาน โทเคน เวลา เริ่มพร้อมเครื่อง หลับ ตามเวลา",
            },
            About => Info {
                id: "about",
                icon: &icons::INFO,
                title: ["About", "เกี่ยวกับ"],
                subtitle: ["Waja version and project links.", "เวอร์ชันของ Waja และลิงก์โปรเจกต์"],
                keywords: "updates github releases version อัปเดต อัพเดท เวอร์ชั่น",
            },
        }
    }

    fn title(self, on: &Ground) -> &'static str {
        let [en, th] = self.info().title;
        tr(on, en, th)
    }

    fn matches(self, s: &Screen) -> bool {
        if (self == Browser && !s.studio.embedded) || (matches!(self, Pairing | Background) && !s.desktop) {
            return false;
        }
        if s.set_up.nav.query.text.trim().is_empty() {
            return true;
        }
        let Info {
            title: [en, th],
            subtitle: [desc, hint],
            keywords: extra,
            ..
        } = self.info();
        let haystack = format!("{en} {th} {desc} {hint} {extra}").to_lowercase();
        s.set_up
            .nav
            .query
            .text
            .to_lowercase()
            .split_whitespace()
            .all(|word| haystack.contains(word))
    }

    fn select(self, s: &mut Screen, tx: &mut Tx) {
        s.studio.composer = None;
        s.set_up.nav = Navigation {
            current: self,
            ..Default::default()
        };
        if self == Models && s.shell.setup().is_some() && s.shell.changing().is_none() {
            s.unfold(Some(Step::Model), tx);
        } else if s.shell.changing().is_none() {
            s.set_up.done();
        }
        tx.scroll_to_y("setup", 0.);
        s.background_goes_on();
    }
}

/// Whether the page about what goes on without the app is there.
pub(in crate::views) fn sees_background(s: &Screen) -> bool {
    s.shell.page() == Page::Setup && !s.shell.leads() && s.set_up.nav.current == Background
}

impl Navigation {
    /// For a picture of the window.
    pub(super) fn look(&mut self) {
        self.current = Appearance;
    }

    /// For a picture of the window.
    pub(in crate::views) fn background(&mut self) {
        self.current = Background;
    }

    pub(super) fn follow(&mut self, step: Step) {
        self.current = match step {
            Step::Provider | Step::Key => Providers,
            Step::Model => Models,
            Step::Folder => Projects,
        };
        self.menu = false;
        self.popup = None;
    }
}

fn tr(on: &Ground, en: &'static str, th: &'static str) -> &'static str {
    if on.lang.english() { en } else { th }
}

pub(in crate::views) fn appearance(s: &mut Screen, tx: &mut Tx) {
    if s.sees_agent_form() && s.has_unsaved_agent() {
        s.sure = Some(Sure::Leave(Go::Appearance));
        return;
    }
    s.act(Action::Page(Page::Setup), tx);
    Appearance.select(s, tx);
}

fn back(s: &mut Screen, tx: &mut Tx) {
    s.act(Action::Page(Page::Chat), tx);
    s.back_to_field(tx);
}

pub(in crate::views) fn escape(s: &mut Screen, tx: &mut Tx) -> bool {
    if s.shell.page() != Page::Setup || s.shell.leads() || s.voice.open || s.sure.is_some() || s.updates.open {
        return false;
    }
    if devices::modal(s) {
        devices::cancel(s);
        return true;
    }
    let nav = &mut s.set_up.nav;
    if nav.popup.is_some() {
        nav.popup = None;
    } else if !nav.query.text.is_empty() {
        nav.query = TextEdit::default();
    } else if nav.menu {
        nav.menu = false;
    } else if !nav.projects.text.is_empty() {
        nav.projects = TextEdit::default();
    } else if s.set_up.open.is_some() && s.shell.changing().is_none() {
        s.unfold(None, tx);
    } else {
        back(s, tx);
    }
    true
}

fn link(on: &Ground, name: &str, icon: &'static Icon, active: bool) -> El {
    let ink = if active { on.ink } else { on.mute };
    let bg = if active {
        look::toward(on.paper, on.ink, if on.kit.dark { 0.15 } else { 0.063 })
    } else {
        on.paper
    };
    row()
        .role("button")
        .label(name)
        .focusable(true)
        .tab_always(true)
        .h(32.)
        .px(8.)
        .gap(8.)
        .items_center()
        .radius(6.)
        .fill(bg)
        .hover_fill(on.touched(bg))
        .press_fill(on.pressed(bg))
        .child(rune::icon(icon, 16.).color(ink).a11y_hidden())
        .child(text(name).font(look::TEXT).color(ink))
}

fn back_button(on: &Ground) -> El {
    link(on, tr(on, "Back to app", "กลับไปที่แอป"), &icons::BACK, false)
        .key("settings-back")
        .on_press(back)
}

fn search(on: &Ground, label: &str, field: TextInput) -> El {
    field
        .label(label)
        .placeholder(label)
        .width(None)
        .leading_icon(&icons::SEARCH)
        .text_style(look::TEXT)
        .height(36.)
        .build(&on.kit)
        .fill(on.paper)
        .radius(7.)
}

fn navigation(s: &Screen, on: &Ground, compact: bool) -> El {
    let nav = &s.set_up.nav;
    let input = TextInput::new(&nav.query).on_edit(|s: &mut Screen| &mut s.set_up.nav.query);
    let mut list = col()
        .key("settings-navigation")
        .role("navigation")
        .label(on.lang.text(words::SET_UP))
        .w_full()
        .h_full()
        .px(3.)
        .pb(32.)
        .scroll(ScrollSpec::default())
        .children((!compact).then(|| el().w_full().pb(36.).child(back_button(on))))
        .child(search(on, tr(on, "Search", "ค้นหา"), input).key("settings-search"));
    let mut any = false;
    for sections in [
        &[General, Appearance, Shortcuts][..],
        &[Providers, Models, Tools, Projects, Worktrees][..],
        &[Permissions, Background, Pairing, Browser][..],
        &[About][..],
    ] {
        let items: Vec<_> = sections
            .iter()
            .copied()
            .filter(|section| section.matches(s))
            .map(|section| {
                let Info { id, icon, .. } = section.info();
                link(on, section.title(on), icon, section == nav.current)
                    .w_full()
                    .key(format!("settings-{id}"))
                    .on_press(move |s: &mut Screen, tx: &mut Tx| section.select(s, tx))
            })
            .collect();
        if !items.is_empty() {
            any = true;
            list = list.child(col().w_full().pt(14.).gap(2.).children(items));
        }
    }
    list.children((!any).then(|| lines(on.lang.text(words::NO_MATCH), on.mute).mt(16.)))
        .scroll_bar_styled(on.bar())
}

pub(super) fn page(s: &Screen, on: &Ground, width: f32) -> El {
    let nav = &s.set_up.nav;
    let compact = width < 720.;
    let pad = if compact { 14. } else { 24. };
    let wide = (width - 2. * pad).min(1014.);
    let rail = (wide * 0.247).min(250.);
    let gutter = (wide * 0.04).min(41.);
    let body = if compact { wide } else { wide - rail - gutter };
    let top = if s.native_title {
        4.
    } else if compact {
        12.
    } else {
        48.
    };
    let frame = col()
        .w_full()
        .h_full()
        .items_center()
        .pt(top)
        .px(pad)
        .children(compact.then(|| {
            let name = if nav.menu {
                tr(on, "Close", "ปิด")
            } else {
                on.lang.text(words::SET_UP)
            };
            row()
                .w_full()
                .items_center()
                .pb(12.)
                .child(back_button(on))
                .child(el().grow(1.))
                .child(
                    link(on, name, if nav.menu { &icons::CLOSE } else { &icons::LIST }, nav.menu)
                        .key("settings-menu")
                        .on_press(|s: &mut Screen| s.set_up.nav.menu = !s.set_up.nav.menu),
                )
        }));
    let panes = row()
        .w_full()
        .max_w(1014.)
        .grow(1.)
        .min_h(0.)
        .gap(gutter)
        .children((!compact || nav.menu).then(|| {
            el().w(if compact { wide } else { rail })
                .h_full()
                .child(navigation(s, on, compact))
        }));
    if compact && nav.menu {
        return frame.child(panes);
    }
    let d = Draw {
        s,
        on,
        dark: on.kit.dark,
        narrow: body < 480.,
    };
    let content = col()
        .key("setup")
        .w(body)
        .h_full()
        .px(3.)
        .pt(2.)
        .pb(44.)
        .gap(28.)
        .scroll(ScrollSpec::default())
        .drawn_rect_into(&s.view)
        .child(d.header())
        .children(s.shell.unknown().map(|why| d.failed("note-setup", why, None)))
        .child(d.content(body - 6.).key(nav.current.info().id))
        .scroll_bar_styled(on.bar());
    frame.child(panes.child(content))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Popup {
    Sort,
    Language,
    Color,
    Leave,
}

impl Popup {
    fn key(self) -> &'static str {
        match self {
            Self::Sort => "settings-sort",
            Self::Language => "settings-language",
            Self::Color => "settings-color",
            Self::Leave => "settings-leave",
        }
    }

    fn label(self, on: &Ground) -> &'static str {
        match self {
            Self::Sort => on.lang.text("เรียงแชทตาม"),
            Self::Language => tr(on, "Language", "ภาษา"),
            Self::Color => tr(on, "Color scheme", "ธีมสี"),
            Self::Leave => on.lang.text(words::WHEN_QUITTING),
        }
    }

    fn value(self, s: &Screen, on: &Ground) -> &'static str {
        match self {
            Self::Language => {
                if on.lang.english() {
                    "English"
                } else {
                    "ไทย"
                }
            }
            Self::Color => on.lang.text(match s.studio.dark {
                None => "ตามระบบ",
                Some(false) => "สว่าง",
                Some(true) => "มืด",
            }),
            Self::Sort => on.lang.text(match s.sidebar.order.sort {
                ChatSort::Recent => "ล่าสุดก่อน",
                ChatSort::Title => words::NAME,
                ChatSort::Manual => "เรียงเอง",
            }),
            Self::Leave => on
                .lang
                .text(background::leave_name(s.shell.settings().background.leave)),
        }
    }

    fn button(self, s: &Screen, on: &Ground) -> El {
        let current = self.value(s, on);
        let trigger = row()
            .role("button")
            .key(self.key())
            .label(format!("{current} · {}", self.label(on)))
            .focusable(true)
            .tab_always(true)
            .items_center()
            .h(34.)
            .px(7.)
            .radius(6.)
            .gap(7.)
            .hover_fill(on.touched(on.paper))
            .on_press(move |s: &mut Screen| s.set_up.nav.popup = Some(self))
            .child(text(current).font(look::strong(look::TEXT)).color(on.ink))
            .child(rune::icon(&icons::UNFOLDED, 13.).color(on.mute).a11y_hidden());
        Menu::new(self.key())
            .open(s.set_up.nav.popup == Some(self))
            .trigger(trigger)
            .build_trigger(&on.kit)
    }
}

pub(in crate::views) fn overlay(s: &Screen, on: &Ground, cx: &rune::Cx<Screen>, over: &mut Vec<El>) {
    if devices::modal(s) {
        devices::dialog(s, on, cx, over);
        return;
    }
    let Some(popup) = s.set_up.nav.popup else {
        return;
    };
    if s.shell.page() != Page::Setup || s.voice.open {
        return;
    }
    let mut menu = Menu::new(popup.key())
        .open(true)
        .label(popup.label(on))
        .on_close(|s: &mut Screen| s.set_up.nav.popup = None);
    let item = |label: &'static str| MenuItem::new(label).radio(label == popup.value(s, on));
    match popup {
        Popup::Sort => {
            for (mode, label) in [
                (ChatSort::Recent, "ล่าสุดก่อน"),
                (ChatSort::Title, words::NAME),
                (ChatSort::Manual, "เรียงเอง"),
            ] {
                menu = menu.item(item(on.lang.text(label)).on_select(move |s: &mut Screen| {
                    s.sidebar.order.sort = mode;
                    s.save_sidebar();
                    s.set_up.nav.popup = None;
                }));
            }
        }
        Popup::Language => {
            use crate::language::Language;
            for (language, label) in [(Language::Thai, "ไทย"), (Language::English, "English")] {
                menu = menu.item(item(label).on_select_tx(move |s: &mut Screen, tx: &mut Tx| {
                    s.set_up.nav.popup = None;
                    if s.shell.settings().language != language {
                        s.act(Action::SetLanguage(language), tx);
                    }
                }));
            }
        }
        Popup::Color => {
            for (mode, label) in [(None, "ตามระบบ"), (Some(false), "สว่าง"), (Some(true), "มืด")]
            {
                menu = menu.item(item(on.lang.text(label)).on_select(move |s: &mut Screen| {
                    s.set_appearance(mode);
                    s.set_up.nav.popup = None;
                }));
            }
        }
        Popup::Leave => {
            for leave in [Leave::Ask, Leave::Keep, Leave::Stop] {
                let name = on.lang.text(background::leave_name(leave));
                menu = menu.item(item(name).on_select_tx(move |s: &mut Screen, tx: &mut Tx| {
                    s.set_up.nav.popup = None;
                    s.chooses_leave(leave, tx);
                }));
            }
        }
    }
    menu.build_overlay(&on.kit, over);
}

/// What turns something on and off. `hint` is for who does not see the words beside it.
pub(in crate::views) fn switch(on: &Ground, name: &str, hint: &str, enabled: bool) -> El {
    let track = row()
        .size(28., 18.)
        .radius(5.)
        .padding(2.)
        .fill(if enabled { on.selection() } else { on.edge })
        .children(enabled.then(|| el().grow(1.)))
        .child(el().size(14., 14.).radius(3.).fill(rune::Color::WHITE));
    el().size(36., 32.)
        .center()
        .role("switch")
        .label(name)
        .description(hint)
        .checked(enabled)
        .focusable(true)
        .tab_always(true)
        .radius(6.)
        .hover_fill(on.touched(on.paper))
        .child(track)
}

impl Draw<'_> {
    fn header(&self) -> El {
        let (s, on) = (self.s, self.on);
        let lang = on.lang;
        let section = s.set_up.nav.current;
        let [en, th] = section.info().subtitle;
        let trailing = match section {
            General => Some(updates::settings(s, on)),
            Projects => Some(
                parts::button(on, Kind::Plain, tr(on, "Add project", "เพิ่มโปรเจกต์"))
                    .small()
                    .icon(&icons::NEW)
                    .on_press(move |_: &mut Screen, tx: &mut Tx| {
                        super::folder_dialog(lang, tx, |s: &mut Screen, path, _| {
                            let order = &mut s.sidebar.order;
                            if !order.empty_projects.contains(&path)
                                && !s.shell.list().iter().any(|item| item.cwd == path)
                                && !s.shell.chats().iter().any(|chat| chat.cwd == path)
                            {
                                order.empty_projects.push(path);
                                s.save_sidebar();
                            }
                            s.set_up.nav.projects = TextEdit::default();
                        })
                    })
                    .build(),
            ),
            _ => None,
        };
        col()
            .w_full()
            .gap(4.)
            .child(
                row()
                    .w_full()
                    .flex_wrap()
                    .gap(6.)
                    .items_center()
                    .child(
                        text(section.title(on))
                            .role("heading")
                            .font(look::HEAD)
                            .color(on.ink)
                            .grow(1.),
                    )
                    .children(trailing),
            )
            .child(text(tr(on, en, th)).font(look::TEXT).color(on.mute).w_full().wrap())
    }

    pub(in crate::views) fn group(&self, title: &str, items: Vec<El>) -> El {
        let on = self.on;
        let bg = look::toward(on.paper, on.ink, if self.dark { 0.068 } else { 0.019 });
        let line = look::toward(on.paper, on.ink, if self.dark { 0.18 } else { 0.105 });
        let mut panel = col()
            .w_full()
            .radius(9.)
            .border(1., line)
            .fill(bg)
            .px(if self.narrow { 12. } else { 19. });
        for (n, item) in items.into_iter().enumerate() {
            if n > 0 {
                panel = panel.child(el().w_full().h(1.).fill(line));
            }
            panel = panel.child(item);
        }
        col()
            .w_full()
            .gap(14.)
            .children((!title.is_empty()).then(|| {
                text(title)
                    .font(look::strong(look::TEXT))
                    .role("heading")
                    .color(on.ink)
                    .wrap()
                    .w_full()
            }))
            .child(panel)
    }

    pub(in crate::views) fn setting(&self, name: &str, hint: &str, control: El) -> El {
        let on = self.on;
        let copy = col()
            .gap(2.)
            .child(text(name).font(look::strong(look::TEXT)).color(on.ink).w_full().wrap())
            .children((!hint.is_empty()).then(|| text(hint).font(look::TEXT).color(on.mute).w_full().wrap()));
        let base = if self.narrow {
            col().gap(10.).child(copy.w_full())
        } else {
            row().gap(16.).items_center().child(copy.w(0.).grow(1.))
        };
        base.w_full().py(if hint.is_empty() { 10. } else { 16. }).child(control)
    }

    pub(in crate::views) fn toggle(
        &self,
        name: &str,
        hint: &str,
        enabled: bool,
        press: impl Fn(&mut Screen) + 'static,
    ) -> El {
        let button = switch(self.on, name, hint, enabled).on_press(press);
        self.setting(name, hint, button)
    }

    fn layout(&self, flat: bool) -> El {
        let (s, on) = (self.s, self.on);
        let selected = flat == s.sidebar.order.flat;
        let name = if flat {
            tr(on, "List", "รายการ")
        } else {
            tr(on, "Projects", "ตามโปรเจกต์")
        };
        let stroke = |w, active| {
            el().size(w, 4.).radius(2.).fill(if active {
                look::toward(on.paper, on.selection(), 0.56)
            } else {
                look::toward(on.paper, on.ink, 0.2)
            })
        };
        let mock = col()
            .size(49., 39.)
            .padding(5.)
            .gap(4.)
            .fill(on.touched(on.paper))
            .child(stroke(25., false))
            .child(stroke(38., flat).ml(if flat { 0. } else { 5. }))
            .child(stroke(32., !flat).ml(if flat { 0. } else { 5. }))
            .child(stroke(36., false));
        let badge = el()
            .absolute(93., 4.)
            .size(17., 17.)
            .center()
            .radius(9.)
            .fill(on.selection())
            .child(rune::icon(&icons::DONE, 13.).color(s.look.of(false).window.paper));
        col()
            .key(if flat { "layout-list" } else { "layout-projects" })
            .role("radio")
            .label(name)
            .focusable(true)
            .tab_always(true)
            .checked(selected)
            .size(116., 78.)
            .items_center()
            .pt(8.)
            .px(8.)
            .gap(3.)
            .radius(8.)
            .fill(on.paper)
            .border(
                if selected { 2. } else { 1. },
                if selected {
                    look::toward(on.paper, on.ink, 0.26)
                } else {
                    on.line
                },
            )
            .hover_fill(on.touched(on.paper))
            .on_press(move |s: &mut Screen| {
                s.sidebar.order.flat = flat;
                s.save_sidebar();
            })
            .child(
                row()
                    .w_full()
                    .h(39.)
                    .clip_rounded(4.)
                    .fill(look::toward(on.paper, on.ink, 0.025))
                    .child(mock)
                    .child(
                        col()
                            .padding(6.)
                            .gap(4.)
                            .child(stroke(26., false))
                            .child(stroke(32., false)),
                    ),
            )
            .child(strong(name, if selected { on.ink } else { on.mute }))
            .children(selected.then_some(badge))
    }

    fn general(&self, width: f32) -> El {
        let (s, on) = (self.s, self.on);
        let layout = tr(on, "Layout", "รูปแบบรายการแชท");
        let layouts = row()
            .role("radiogroup")
            .label(layout)
            .gap(10.)
            .flex_wrap()
            .child(self.layout(true))
            .child(self.layout(false));
        let general = self.group(
            tr(on, "General", "การตั้งค่าทั่วไป"),
            vec![
                self.setting(
                    layout,
                    tr(
                        on,
                        "Show all chats together or group them by project.",
                        "แสดงแชทรวมกันหรือแยกตามโปรเจกต์ในแถบด้านข้าง",
                    ),
                    layouts,
                ),
                self.setting(
                    tr(on, "Language", "ภาษา"),
                    tr(on, "Set the display language for Waja.", "เลือกภาษาที่ใช้แสดงผลใน Waja"),
                    Popup::Language.button(s, on),
                ),
                self.setting(
                    on.lang.text("เรียงแชทตาม"),
                    tr(
                        on,
                        "Choose the order of chats in the sidebar.",
                        "เลือกลำดับแชทในแถบด้านข้าง",
                    ),
                    Popup::Sort.button(s, on),
                ),
                el().w_full()
                    .py(16.)
                    .child(crate::views::context::threshold(s, on, width - 40.)),
            ],
        );
        let defaults = match s.shell.setup() {
            Some(setup) => self.steps(setup),
            None => vec![self.step(1, Step::Folder, &NOTHING)],
        };
        col()
            .w_full()
            .gap(28.)
            .child(general)
            .child(self.group(tr(on, "Chat defaults", "ค่าเริ่มต้นของแชท"), defaults))
    }

    fn appearance(&self) -> El {
        let (s, on) = (self.s, self.on);
        self.group(
            "",
            vec![
                self.setting(
                    tr(on, "Color scheme", "ธีมสี"),
                    tr(
                        on,
                        "Match the system or choose a theme for this window.",
                        "ใช้สีตามระบบหรือเลือกธีมสำหรับหน้าต่างนี้",
                    ),
                    Popup::Color.button(s, on),
                ),
                {
                    let title = tr(on, "Agent teams in the chat", "ทีมเอเจนต์ในแชท");
                    let hint = tr(
                        on,
                        "How two or more agents are shown while they work.",
                        "เลือกวิธีแสดงเมื่อมีเอเจนต์ทำงานตั้งแต่สองตัวขึ้นไป",
                    );
                    let copy = col()
                        .gap(2.)
                        .child(text(title).font(look::strong(look::TEXT)).color(on.ink))
                        .child(text(hint).font(look::TEXT).color(on.mute).w_full().wrap());
                    col()
                        .w_full()
                        .py(16.)
                        .gap(12.)
                        .child(copy)
                        .child(crate::views::crew::choice(s, on))
                },
            ],
        )
    }

    fn providers(&self) -> El {
        let (s, on) = (self.s, self.on);
        let Some(setup) = s.shell.setup() else {
            return lines(on.lang.text(words::SETUP_IS_READ), on.mute);
        };
        let mut current = vec![self.step(1, Step::Provider, setup)];
        if setup.key != KeyState::NotNeeded {
            current.push(self.step(2, Step::Key, setup));
        }
        let active = self.group(tr(on, "Current provider", "ผู้ให้บริการปัจจุบัน"), current);
        if s.step().is_some_and(|step| matches!(step, Step::Provider | Step::Key)) || s.shell.changing().is_some() {
            return active;
        }
        let choices: Vec<_> = s
            .shell
            .providers()
            .iter()
            .filter(|p| p.name != setup.provider)
            .map(|item| {
                let id = item.name.clone();
                let connect = tr(on, "Connect", "เชื่อมต่อ");
                let button = parts::button(on, Kind::Plain, connect)
                    .small()
                    .icon(&icons::NEW)
                    .on_press(move |s: &mut Screen, tx: &mut Tx| {
                        s.unfold(Some(Step::Provider), tx);
                        s.set_up.marked = Some(id.clone());
                    })
                    .build()
                    .radius(6.)
                    .fill(on.paper)
                    .border(1., on.line)
                    .key(format!("connect-{}", item.name))
                    .label(format!("{connect} · {}", item.title));
                let desc = if on.lang.english() {
                    &item.description
                } else {
                    words::about_provider(&item.name).unwrap_or(&item.description)
                };
                self.setting(&item.title, desc, button)
            })
            .collect();
        col().w_full().gap(28.).child(active).children(
            (!choices.is_empty()).then(|| self.group(tr(on, "Available providers", "ผู้ให้บริการที่เลือกได้"), choices)),
        )
    }

    fn projects(&self) -> El {
        let (s, on) = (self.s, self.on);
        let folder = s.shell.settings().folder.as_str();
        let mut paths = std::collections::BTreeSet::from([folder]);
        paths.extend(s.shell.list().iter().map(|item| item.cwd.as_str()));
        paths.extend(s.shell.chats().iter().map(|chat| chat.cwd.as_str()));
        paths.extend(s.sidebar.order.empty_projects.iter().map(String::as_str));
        paths.remove("");
        let mut paths: Vec<_> = paths.into_iter().collect();
        paths.sort_by_key(|path| *path != folder);
        let filter = &s.set_up.nav.projects;
        let field = TextInput::new(filter).on_edit(|s: &mut Screen| &mut s.set_up.nav.projects);
        let query = filter.text.trim().to_lowercase();
        let mut items = vec![];
        for path in paths {
            let title = side::project_name(s, on, path);
            if !query.is_empty() && !format!("{title} {path}").to_lowercase().contains(&query) {
                continue;
            }
            let key = format!("project-{path}");
            let pinned = s.sidebar.order.pins.contains(&key);
            items.push(
                row()
                    .w_full()
                    .items_center()
                    .py(10.)
                    .gap(10.)
                    .child(rune::icon(&icons::FOLDER, 18.).color(on.mute).a11y_hidden())
                    .child(
                        col()
                            .w(0.)
                            .grow(1.)
                            .child(strong(parts::honest(title), on.ink).w_full().truncate_middle())
                            .child(
                                small(parts::honest(&card::tilde(path, &s.home)), on.mute)
                                    .w_full()
                                    .truncate_middle(),
                            ),
                    )
                    .child(side::pin(on, key, title, pinned)),
            );
        }
        let setup = s.shell.setup().unwrap_or(&NOTHING);
        col()
            .w_full()
            .gap(22.)
            .child(self.group("", vec![self.step(1, Step::Folder, setup)]))
            .child(search(on, tr(on, "Search projects", "ค้นหาโปรเจกต์"), field).key("project-search"))
            .child(if items.is_empty() {
                lines(on.lang.text(words::NO_MATCH), on.mute)
            } else {
                self.group("", items)
            })
    }

    fn shortcuts(&self) -> El {
        let (s, on) = (self.s, self.on);
        let row = |name, keys: &str| {
            self.setting(
                name,
                "",
                el().px(9.)
                    .py(3.)
                    .radius(5.)
                    .border(1., on.line)
                    .fill(on.paper)
                    .child(small(keys, on.ink)),
            )
        };
        let mut keyboard = vec![
            row(tr(on, "Send message", "ส่งข้อความ"), "Enter"),
            row(tr(on, "New line", "ขึ้นบรรทัดใหม่"), "Shift + Enter"),
            row(tr(on, "Close a menu or go back", "ปิดเมนูหรือย้อนกลับ"), "Esc"),
        ];
        if let Some(shortcut) = self.shortcut() {
            keyboard.push(if s.voice.available {
                self.setting(
                    tr(on, "Voice input", "พิมพ์ด้วยเสียง"),
                    voice::LABELS[s.voice.settings.key.min(voice::LABELS.len() - 1)],
                    shortcut,
                )
            } else {
                shortcut
            });
        }
        let mut page = col()
            .w_full()
            .gap(28.)
            .child(self.group(tr(on, "Keyboard", "แป้นพิมพ์"), keyboard));
        if s.voice.available {
            page = page.child(self.group(
                tr(on, "Sound", "เสียง"),
                vec![self.toggle(
                    tr(on, "Read replies aloud", "อ่านคำตอบออกเสียง"),
                    tr(
                        on,
                        "Speak the answer when Waja finishes responding.",
                        "อ่านคำตอบเมื่อ Waja ตอบเสร็จ",
                    ),
                    s.voice.settings.reply,
                    |s| {
                        s.voice.settings.reply = !s.voice.settings.reply;
                        s.control(voice::Control::Save);
                    },
                )],
            ));
        }
        page
    }

    fn content(&self, width: f32) -> El {
        let (s, on) = (self.s, self.on);
        match s.set_up.nav.current {
            General => self.general(width),
            Appearance => self.appearance(),
            Shortcuts => self.shortcuts(),
            Permissions => self.group("", vec![self.asks()]),
            Worktrees => {
                let (choices, hint) = crate::views::studio::worktrees(s, on);
                self.group("Git", vec![col().w_full().py(18.).gap(12.).child(choices).child(hint)])
            }
            Tools => self.group(
                on.lang.text("รายการโปรด"),
                crate::views::studio::TASKS
                    .iter()
                    .enumerate()
                    .map(|(i, (title, hint, _))| {
                        self.toggle(
                            on.lang.text(title),
                            on.lang.text(hint),
                            s.studio.is_favorite(i),
                            move |s| s.studio.toggle_favorite(i),
                        )
                    })
                    .collect(),
            ),
            Projects => self.projects(),
            Providers => self.providers(),
            Models => match s.shell.setup() {
                Some(setup) => self.group(self.set_title(), vec![self.step(1, Step::Model, setup)]),
                None => lines(on.lang.text(words::SETUP_IS_READ), on.mute),
            },
            Background => self.background(Popup::Leave.button(s, on)),
            Pairing => self.pairing(),
            Browser => self.browser(),
            About => {
                let github = |title: &str, url: &'static str| {
                    self.setting(
                        title,
                        "",
                        parts::button(on, Kind::Plain, tr(on, "Open", "เปิด"))
                            .small()
                            .icon(&icons::RESTORE)
                            .on_press(move |s: &mut Screen, tx: &mut Tx| {
                                s.act(Action::OpenLink { url: url.into() }, tx)
                            })
                            .build()
                            .label(format!("{} · {title}", tr(on, "Open", "เปิด"))),
                    )
                };
                col()
                    .w_full()
                    .gap(28.)
                    .child(self.group(
                        "",
                        vec![self.setting(
                            "Waja",
                            tr(on, "Current version", "เวอร์ชันปัจจุบัน"),
                            updates::settings(s, on),
                        )],
                    ))
                    .child(self.group(
                        "GitHub",
                        vec![
                            github(tr(on, "Source code", "ซอร์สโค้ด"), "https://github.com/waja-agent/waja"),
                            github(
                                tr(on, "Release notes", "บันทึกประจำรุ่น"),
                                "https://github.com/waja-agent/waja/releases",
                            ),
                            github(
                                tr(on, "Help & feedback", "แจ้งปัญหาและข้อเสนอแนะ"),
                                "https://github.com/waja-agent/waja/issues",
                            ),
                        ],
                    ))
            }
        }
    }
}
