//! Team assignments and local templates. A choice edits the visible draft, never submits it.
use super::{
    art, chat, panel,
    parts::{self, Kind, icons, lines, small, strong},
    side,
    window::Screen,
};
use crate::{
    chat::{Chat, Item},
    look::{self, Ground},
    shell::{Action, Page},
    words,
};
use rune::{El, ScrollSpec, TextEdit, Tx, col, el, row, text};
use rune_kit::{ScrollBar, TextInput};

#[derive(Clone, Copy, PartialEq)]
pub enum View {
    Agents,
    Abilities,
    Design,
    Team,
}
#[derive(Default)]
pub struct Studio {
    pub page: Option<View>,
    pub panel: Option<panel::Tab>,
    pub hide_side: bool,
    pub dark: Option<bool>,
    pub plain: bool,
    pub files: Vec<String>,
    pub address: TextEdit,
    search: TextEdit,
    saved: Vec<usize>,
    favorites: bool,
    members: Vec<usize>,
    sequential: bool,
    pub embedded: bool,
    pub web: Option<rune::NativeView>,
    featured: usize,
}
impl Studio {
    pub fn collapsed(&self, s: &Screen) -> bool {
        self.hide_side && self.page.is_none() && s.shell.page() == Page::Chat
    }
}
impl Screen {
    pub(super) fn visit(&mut self, view: View, tx: &mut Tx) {
        if self.shell.page() != Page::Chat {
            self.act(Action::Page(Page::Chat), tx);
        }
        self.studio.page = Some(view);
        self.studio.panel = None;
        self.menu = None;
        self.naming = None;
    }

    fn assign(&mut self, ids: &[usize], tx: &mut Tx) {
        let slot = self.shell.shown();
        if slot.is_some_and(|id| !self.shell.writable(id)) {
            self.note = Some("เลือกแชทที่ส่งข้อความได้ก่อน".into());
            return;
        }
        let mode = if self.studio.sequential {
            "ทีละคน"
        } else {
            "พร้อมกัน"
        };
        let names = ids.iter().map(|&i| PEOPLE[i].0).collect::<Vec<_>>().join(" ");
        let draft = self.shell.draft(slot);
        let task = if draft.starts_with("@ทีม ") {
            draft.split_once('\n').map_or("", |(_, task)| task)
        } else {
            draft
        };
        let text = format!("@ทีม {mode} {names}\n{task}");
        self.studio.page = None;
        self.act(Action::Type { slot, text }, tx);
        tx.focus_when_shown(chat::FIELD, false);
    }

    pub(super) fn insert(&mut self, prompt: &str, tx: &mut Tx) {
        self.studio.page = None;
        let slot = self.shell.shown();
        if slot.is_some_and(|id| !self.shell.writable(id)) {
            self.note = Some("เลือกแชทที่ส่งข้อความได้ก่อน".into());
            return;
        }
        let old = self.shell.draft(slot);
        let text = format!(
            "{old}{}{prompt}",
            if old.is_empty() || old.ends_with(char::is_whitespace) {
                ""
            } else {
                "\n"
            }
        );
        self.act(Action::Type { slot, text }, tx);
        tx.focus_when_shown(chat::FIELD, false);
    }
}

const PEOPLE: [(&str, &str); 6] = [
    ("นักวิเคราะห์", "แยกเป้าหมาย ขอบเขต และข้อกำหนดทางธุรกิจ"),
    ("หัวหน้าทีม", "วางลำดับงาน แบ่งหน้าที่ และสรุปผล"),
    ("ผู้ตรวจสอบ", "ตรวจความถูกต้อง ความเสี่ยง และกรณีพิเศษ"),
    ("นักพัฒนา", "เขียนโค้ด แก้บั๊ก และทดสอบการทำงาน"),
    ("นักวิจัย", "รวบรวมข้อมูล เปรียบเทียบหลักฐาน และระบุที่มา"),
    ("นักออกแบบ", "ออกแบบหน้าจอและลำดับการใช้งาน"),
];
const TEAMS: [(&str, &str, [usize; 4]); 2] = [
    ("ทีมพัฒนา", "วางแผน ลงมือเขียนโค้ด และตรวจผลงาน", [1, 3, 4, 2]),
    ("ทีมวางแผน", "ค้นข้อมูล วิเคราะห์ และทบทวนข้อเสนอ", [1, 4, 2, 0]),
];

pub fn roles(s: &Screen, on: &Ground, chat: Option<&Chat>, width: f32) -> Option<El> {
    let draft = s.shell.draft(s.shell.shown());
    let prompt = if draft.is_empty() {
        chat?.items.iter().rev().find_map(|i| {
            if let Item::User { text, .. } = i {
                Some(text.as_str())
            } else {
                None
            }
        })?
    } else {
        draft
    };
    let line = prompt.lines().next()?.strip_prefix("@ทีม ")?;
    let members = line
        .split_whitespace()
        .skip(1)
        .filter_map(|name| PEOPLE.iter().position(|p| p.0 == name))
        .take(6)
        .collect::<Vec<_>>();
    if members.is_empty() {
        return None;
    }
    let show = width > members.len() as f32 * 136. + 32.;
    Some(row().w_full().px(16.).gap(6.).children(members.into_iter().map(|i| {
        row()
            .items_center()
            .gap(6.)
            .py(3.)
            .px(5.)
            .radius(16.)
            .fill(on.field)
            .child(art::face(i, 22.))
            .children(show.then(|| small(PEOPLE[i].0, on.ink)))
    })))
}

fn heading(on: &Ground, name: &str) -> El {
    text(name).font(look::TITLE).color(on.ink).role("heading")
}
fn group(on: &Ground, name: &str) -> El {
    text(name).font(look::strong(look::TEXT)).color(on.ink).role("heading")
}
fn card(on: &Ground, name: &str, desc: &str) -> El {
    let fill = look::toward(on.paper, on.field, 0.45);
    col()
        .role("button")
        .label(name)
        .description(desc)
        .focusable(true)
        .grow(1.)
        .w(0.)
        .padding(16.)
        .gap(10.)
        .radius(12.)
        .fill(fill)
        .border(1., on.line)
        .hover_fill(on.touched(fill))
        .press_fill(on.pressed(fill))
}
fn faces(ids: &[usize], size: f32) -> El {
    row().items_center().children(
        ids.iter()
            .enumerate()
            .map(|(n, &i)| art::face(i, size).ml(if n == 0 { 0. } else { -size * 0.17 })),
    )
}

fn agents(on: &Ground, width: f32) -> El {
    let cols = if width >= 905. {
        3
    } else if width >= 566. {
        2
    } else {
        1
    };
    let create = parts::button(on, Kind::First, "จัดทีม")
        .small()
        .icon(&icons::NEW)
        .on_press(|s: &mut Screen, tx: &mut Tx| {
            s.studio.members.clear();
            s.visit(View::Team, tx)
        })
        .build();
    let mut content = col()
        .w_full()
        .gap(12.)
        .child(
            row()
                .w_full()
                .items_center()
                .child(heading(on, "เอเจนต์").grow(1.))
                .child(create),
        )
        .child(lines("เลือกผู้ช่วยหนึ่งคนหรือจัดทีม แต่ละคนทำงานแยกกัน แล้ว Waja สรุปผลให้", on.mute))
        .child(faces(&[0, 1, 2, 3, 4, 5], 36.))
        .child(group(on, "ทีม").mt(16.));
    for teams in TEAMS.chunks(cols) {
        let cards = teams.iter().map(|&(name, desc, ids)| {
            card(on, name, desc)
                .min_h(152.)
                .on_press(move |s: &mut Screen, tx: &mut Tx| {
                    s.studio.members = ids.to_vec();
                    s.visit(View::Team, tx);
                })
                .child(faces(&ids, 30.))
                .child(strong(name, on.ink))
                .child(lines(desc, on.mute).a11y_hidden())
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .child(small("เลือกสมาชิก", on.mute).grow(1.).a11y_hidden())
                        .child(parts::icon(&icons::GROW, on.mute)),
                )
        });
        content = content.child(
            row()
                .w_full()
                .gap(12.)
                .children(cards)
                .children((teams.len()..cols).map(|_| el().w(0.).grow(1.))),
        );
    }
    content = content.child(group(on, "เอเจนต์ทั้งหมด").mt(20.));
    for start in (0..6).step_by(cols) {
        content = content.child(row().w_full().gap(12.).children((start..start + cols).map(|i| {
            let (name, desc) = PEOPLE[i];
            card(on, name, desc)
                .min_h(102.)
                .on_press(move |s: &mut Screen, tx: &mut Tx| s.assign(&[i], tx))
                .child(
                    row().w_full().gap(12.).items_center().child(art::face(i, 54.)).child(
                        col()
                            .grow(1.)
                            .w(0.)
                            .gap(4.)
                            .child(group(on, name))
                            .child(lines(desc, on.mute).a11y_hidden()),
                    ),
                )
        })));
    }
    content
}

fn team(s: &Screen, on: &Ground) -> El {
    let members = &s.studio.members;
    let cards = PEOPLE.iter().enumerate().map(|(i, &(name, _))| {
        let active = members.contains(&i);
        row()
            .items_center()
            .gap(12.)
            .role("button")
            .label(name)
            .focusable(true)
            .w_full()
            .padding(10.)
            .radius(12.)
            .fill(if active { on.field } else { on.paper })
            .hover_fill(on.touched(on.field))
            .on_press(move |s: &mut Screen| toggle(&mut s.studio.members, i))
            .child(art::face(i, 36.))
            .child(strong(name, on.ink).grow(1.))
            .child(parts::icon(if active { &icons::DONE } else { &icons::NEW }, on.ink))
    });
    col()
        .w_full()
        .max_w(600.)
        .gap(8.)
        .child(heading(on, "จัดทีม"))
        .child(lines("เลือกผู้ช่วยสำหรับข้อความถัดไป หัวหน้าทีมจะรวบรวมผลให้", on.mute))
        .children(cards)
        .child(
            row()
                .gap(8.)
                .children([(false, "พร้อมกัน"), (true, "ทีละคน")].into_iter().map(|(seq, label)| {
                    parts::button(
                        on,
                        if seq == s.studio.sequential {
                            Kind::First
                        } else {
                            Kind::Plain
                        },
                        label,
                    )
                    .small()
                    .on_press(move |s: &mut Screen| s.studio.sequential = seq)
                    .build()
                })),
        )
        .child(lines(
            if s.studio.sequential {
                "ทำตามลำดับที่เลือก ทีละหนึ่งคน"
            } else {
                "พร้อมกันสูงสุด 4 คน ใช้โฟลเดอร์เดียวกันและอาจแก้ไฟล์ทับกันได้"
            },
            on.mute,
        ))
        .child(
            row()
                .w_full()
                .gap(10.)
                .child(
                    parts::button(on, Kind::Plain, words::BACK)
                        .small()
                        .on_press(|s: &mut Screen| s.studio.page = Some(View::Agents))
                        .build(),
                )
                .child(
                    parts::button(on, Kind::First, "ใช้ทีมนี้")
                        .small()
                        .off(members.is_empty())
                        .on_press(|s: &mut Screen, tx: &mut Tx| s.assign(&s.studio.members.clone(), tx))
                        .build(),
                ),
        )
}
fn toggle(list: &mut Vec<usize>, id: usize) {
    if let Some(index) = list.iter().position(|&i| i == id) {
        list.remove(index);
    } else {
        list.push(id);
    }
}

const TASKS: [(&str, &str, &rune::Icon); 8] = [
    ("ตรวจโค้ด", "ตรวจโค้ด ระบุจุดผิดพลาด พร้อมวิธีแก้", &icons::TERMINAL),
    ("วางแผนทดสอบ", "เขียนกรณีทดสอบและผลลัพธ์ที่คาดหวัง", &icons::DONE),
    ("สำรวจโปรเจกต์", "สรุปโครงสร้างโฟลเดอร์และหน้าที่ของแต่ละส่วน", &icons::FOLDER),
    ("ออกแบบหน้าจอ", "ออกแบบลำดับหน้าจอและอธิบายการใช้งาน", &icons::PALETTE),
    ("สรุปเอกสาร", "สรุปประเด็นสำคัญและรายการที่ต้องทำต่อ", &icons::LIST),
    ("วิเคราะห์ข้อมูล", "เปรียบเทียบข้อมูลในตารางและสรุปแนวโน้ม", &icons::GRID),
    ("แปลภาษา", "แปลเป็นภาษาไทยโดยรักษาความหมายเดิม", &icons::WORLD),
    ("ร่างอีเมล", "ร่างอีเมลภาษาไทยให้สุภาพและกระชับ", &icons::RENAME),
];

fn abilities(s: &Screen, on: &Ground, width: f32) -> El {
    let state = &s.studio;
    let filter = |favorites, name| {
        parts::button(
            on,
            if favorites == state.favorites {
                Kind::First
            } else {
                Kind::Plain
            },
            name,
        )
        .small()
        .on_press(move |s: &mut Screen| s.studio.favorites = favorites)
        .build()
    };
    let i = state.featured;
    let (name, desc, icon) = TASKS[i];
    let use_task = move |s: &mut Screen, tx: &mut Tx| s.insert(&format!("ช่วย{desc}\n"), tx);
    let banner = row()
        .w_full()
        .radius(16.)
        .border(1., on.line)
        .fill(on.field)
        .children((width > 590.).then(|| {
            el().w_frac(0.5)
                .h(192.)
                .center()
                .child(art::badge(4, &icons::LIST, 38.).absolute_frac(0.09, 0.15))
                .child(art::badge(1, &icons::DONE, 30.).absolute_frac(0.15, 0.72))
                .child(art::badge(2, &icons::FOLDER, 40.).absolute_frac(0.75, 0.1))
                .child(art::badge(6, &icons::WORLD, 48.).absolute_frac(0.77, 0.57))
                .corners([16., 0., 0., 16.])
                .linear_gradient(
                    2.1,
                    [(0., rune::Color::srgb(0x358f87)), (1., rune::Color::srgb(0x222044))],
                )
                .child(
                    el().size(164., 164.)
                        .radius(82.)
                        .center()
                        .border(1., rune::Color::WHITE.alpha(0.15))
                        .child(
                            el().size(114., 114.)
                                .radius(57.)
                                .center()
                                .border(1., rune::Color::WHITE.alpha(0.24))
                                .child(
                                    el().size(76., 76.)
                                        .radius(19.)
                                        .center()
                                        .fill(on.paper)
                                        .child(art::badge(i, icon, 66.)),
                                ),
                        ),
                )
        }))
        .child(
            col()
                .grow(1.)
                .w(0.)
                .padding(18.)
                .gap(6.)
                .items_start()
                .justify_center()
                .child(small("แนะนำ", on.mute))
                .child(text(name).font(look::HEAD).color(on.ink))
                .child(lines(desc, on.mute))
                .child(
                    row()
                        .items_center()
                        .gap(8.)
                        .child(
                            parts::button(on, Kind::First, "ใช้คำสั่ง")
                                .small()
                                .on_press(use_task)
                                .build(),
                        )
                        .child(
                            parts::button(on, Kind::Plain, "ถัดไป")
                                .small()
                                .round(&icons::FOLD)
                                .on_press(|s: &mut Screen| s.studio.featured = (s.studio.featured + 1) % TASKS.len())
                                .build(),
                        ),
                ),
        );
    let search = TextInput::new(&state.search)
        .label("ค้นหาเครื่องมือ")
        .placeholder("ค้นหาเครื่องมือ")
        .width(None)
        .on_edit(|s: &mut Screen| &mut s.studio.search);
    let mut content = col()
        .w_full()
        .gap(14.)
        .child(
            row()
                .w_full()
                .gap(6.)
                .items_center()
                .child(heading(on, "เครื่องมือ").grow(1.))
                .child(filter(false, "ทั้งหมด"))
                .child(filter(true, "รายการโปรด")),
        )
        .child(banner)
        .child(
            el().w_full()
                .max_w(300.)
                .child(parts::field(on, search).key("search-tools")),
        );
    let query = state.search.text.trim();
    let mut found = false;
    for (start, group_name) in [(0, "พัฒนาโปรแกรม"), (4, "งานทั่วไป")] {
        let matches = (start..start + 4)
            .filter(|&i| {
                let (name, desc, _) = TASKS[i];
                (!state.favorites || state.saved.contains(&i)) && (name.contains(query) || desc.contains(query))
            })
            .collect::<Vec<_>>();
        if matches.is_empty() {
            continue;
        }
        found = true;
        content = content.child(group(on, group_name));
        let cols = if width > 730. { 2 } else { 1 };
        for pair in matches.chunks(cols) {
            let buttons = pair.iter().map(|&i| {
                let (name, desc, icon) = TASKS[i];
                let save = state.saved.contains(&i);
                let use_it = row()
                    .grow(1.)
                    .w(0.)
                    .items_center()
                    .gap(10.)
                    .role("button")
                    .focusable(true)
                    .label(name)
                    .description(desc)
                    .radius(10.)
                    .padding(4.)
                    .hover_fill(on.field)
                    .on_press(move |s: &mut Screen, tx: &mut Tx| s.insert(&format!("ช่วย{desc}\n"), tx))
                    .child(art::badge(i, icon, 36.))
                    .child(
                        col()
                            .grow(1.)
                            .w(0.)
                            .child(strong(name, on.ink))
                            .child(lines(desc, on.mute).a11y_hidden()),
                    );
                row().grow(1.).w(0.).items_center().child(use_it).child(
                    parts::button(
                        on,
                        Kind::Plain,
                        format!(
                            "{} {name}",
                            if save {
                                "เลิกเก็บ"
                            } else {
                                "เก็บ"
                            }
                        ),
                    )
                    .small()
                    .round(if save { &icons::DONE } else { &icons::NEW })
                    .on_press(move |s: &mut Screen| toggle(&mut s.studio.saved, i))
                    .build(),
                )
            });
            content = content.child(
                row()
                    .w_full()
                    .gap(12.)
                    .children(buttons)
                    .children((pair.len()..cols).map(|_| el().grow(1.).w(0.))),
            );
        }
    }
    content.children((!found).then(|| lines("ไม่พบเครื่องมือ", on.mute)))
}

fn design(s: &Screen, on: &Ground) -> El {
    let choose = |dark, name| {
        parts::button(
            on,
            if s.studio.dark == dark {
                Kind::First
            } else {
                Kind::Plain
            },
            name,
        )
        .small()
        .on_press(move |s: &mut Screen| s.studio.dark = dark)
        .build()
    };
    col()
        .w_full()
        .gap(18.)
        .items_start()
        .child(heading(on, "รูปลักษณ์"))
        .child(lines("เลือกธีมและพื้นหลังสำหรับหน้าต่างนี้", on.mute))
        .child(
            row()
                .gap(6.)
                .child(choose(Some(true), "มืด"))
                .child(choose(Some(false), "สว่าง"))
                .child(choose(None, "ตามระบบ")),
        )
        .child(
            parts::button(
                on,
                Kind::Plain,
                if s.studio.plain {
                    "แสดงลายพื้นหลัง"
                } else {
                    "ซ่อนลายพื้นหลัง"
                },
            )
            .small()
            .on_press(|s: &mut Screen| s.studio.plain = !s.studio.plain)
            .build(),
        )
        .child(
            parts::button(on, Kind::First, "กลับไปแชท")
                .small()
                .on_press(|s: &mut Screen| s.studio.page = None)
                .build(),
        )
}

pub fn page(s: &Screen, on: &Ground, view: View, width: f32) -> El {
    let pad = if width < super::window::NARROW { 16. } else { 32. };
    let wide = width - if width < super::window::NARROW { 0. } else { side::WIDE } - 2. * pad;
    let body = match view {
        View::Design => design(s, on),
        View::Agents => agents(on, wide),
        View::Abilities => abilities(s, on, wide),
        View::Team => team(s, on),
    };
    col()
        .w_full()
        .h_full()
        .child(row().w_full().h(48.).window_drag())
        .child(
            col()
                .key(format!("studio-{}", view as u8))
                .w_full()
                .grow(1.)
                .min_h(0.)
                .px(pad)
                .pt(10.)
                .pb(32.)
                .items_center()
                .scroll(ScrollSpec::default())
                .child(body.max_w(if view == View::Abilities { 896. } else { 1080. }))
                .scroll_bar_styled(on.bar()),
        )
}
