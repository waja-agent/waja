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
};
use rune::{El, ScrollSpec, TextEdit, Tx, col, el, row, text};
use rune_kit::{ScrollBar, TextInput};

#[derive(Clone, Copy, PartialEq)]
pub enum View {
    Agents,
    Abilities,
    Design,
    Team,
    Dashboard,
}
pub(super) fn team_header(text: &str) -> Option<&str> {
    text.strip_prefix("@team ").or_else(|| text.strip_prefix("@ทีม "))
}
const MODES: [&str; 3] = ["อัตโนมัติ", "พร้อมกัน", "ทีละคน"];
const TREES: [&str; 3] = ["auto", "required", "shared"];

struct SwarmOptions {
    mode: usize,
    agents: usize,
    depth: usize,
    budget: usize,
    tree: usize,
}
impl Default for SwarmOptions {
    fn default() -> Self {
        Self {
            mode: 0,
            agents: 4,
            depth: 3,
            budget: 32,
            tree: 0,
        }
    }
}
impl SwarmOptions {
    fn agents(&self) -> usize {
        if self.mode == 2 { 1 } else { self.agents }
    }
}
#[derive(Default)]
pub struct Studio {
    pub(super) composer: Option<super::composer::Menu>,
    pub dropping: bool,
    pub dashboard: super::dashboard::Options,
    pub page: Option<View>,
    pub panel: Option<panel::Tab>,
    pub hide_side: bool,
    pub(super) panes: panel::Panes,
    pub dark: Option<bool>,
    pub plain: bool,
    pub files: Vec<String>,
    pub address: TextEdit,
    search: TextEdit,
    saved: Vec<usize>,
    favorites: bool,
    members: Vec<usize>,
    swarm: SwarmOptions,
    pub embedded: bool,
    pub web: Option<rune::NativeView>,
    featured: usize,
}
impl Studio {
    pub(super) fn preset(&mut self, ids: &[usize]) {
        self.members = ids.to_vec();
    }

    pub fn collapsed(&self, s: &Screen) -> bool {
        (self.hide_side || self.panes.full || super::context::visible(s))
            && self.page.is_none()
            && s.shell.page() == Page::Chat
    }
}
impl Screen {
    pub(super) fn visit(&mut self, view: View, tx: &mut Tx) {
        if self.shell.page() != Page::Chat {
            self.act(Action::Page(Page::Chat), tx);
        }
        self.studio.dashboard = Default::default();
        self.studio.page = Some(view);
        self.studio.composer = None;
        self.close_panel();
        self.menu = None;
        self.naming = None;
    }

    fn assign(&mut self, ids: &[usize], tx: &mut Tx) {
        let lang = self.shell.settings().language;
        let slot = self.shell.shown();
        if slot.is_some_and(|id| !self.shell.writable(id)) {
            self.note = Some(lang.text("เลือกแชทที่ส่งข้อความได้ก่อน").into());
            return;
        }
        let opts = &self.studio.swarm;
        let prefix = if lang.english() { "@team" } else { "@ทีม" };
        let mode = lang.text(MODES[opts.mode]);
        let names = ids
            .iter()
            .map(|&i| lang.text(PEOPLE[i].0))
            .collect::<Vec<_>>()
            .join(" ");
        let draft = self.shell.draft(slot);
        let task = if team_header(draft).is_some() {
            draft.split_once('\n').map_or("", |(_, task)| task)
        } else {
            draft
        };
        let text = format!(
            "{prefix} {mode} {names} agents={} depth={} budget={} worktree={}\n{task}",
            opts.agents(),
            opts.depth,
            opts.budget,
            TREES[opts.tree]
        );
        self.studio.page = None;
        self.act(Action::Type { slot, text }, tx);
        tx.focus_when_shown(chat::FIELD, false);
    }

    pub(super) fn insert(&mut self, prompt: &str, tx: &mut Tx) {
        let lang = self.shell.settings().language;
        self.studio.page = None;
        let slot = self.shell.shown();
        if slot.is_some_and(|id| !self.shell.writable(id)) {
            self.note = Some(lang.text("เลือกแชทที่ส่งข้อความได้ก่อน").into());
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

pub(super) const PEOPLE: [(&str, &str); 6] = [
    ("นักวิเคราะห์", "แยกเป้าหมาย ขอบเขต และข้อกำหนดทางธุรกิจ"),
    ("หัวหน้าทีม", "วางลำดับงาน แบ่งหน้าที่ และสรุปผล"),
    ("ผู้ตรวจสอบ", "ตรวจความถูกต้อง ความเสี่ยง และกรณีพิเศษ"),
    ("นักพัฒนา", "เขียนโค้ด แก้บั๊ก และทดสอบการทำงาน"),
    ("นักวิจัย", "รวบรวมข้อมูล เปรียบเทียบหลักฐาน และระบุที่มา"),
    ("นักออกแบบ", "ออกแบบหน้าจอและลำดับการใช้งาน"),
];
pub(super) const TEAMS: [(&str, &str, [usize; 4]); 2] = [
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
    let line = team_header(prompt.lines().next()?)?;
    let members = line
        .split_whitespace()
        .skip(1)
        .filter_map(|name| {
            PEOPLE
                .iter()
                .position(|p| p.0 == name || crate::language::Language::English.text(p.0) == name)
        })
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
            .children(show.then(|| small(on.lang.text(PEOPLE[i].0), on.ink)))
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
    let lang = on.lang;
    let cols = if width >= 905. {
        3
    } else if width >= 566. {
        2
    } else {
        1
    };
    let create = parts::button(on, Kind::First, lang.text("จัดทีม"))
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
                .child(heading(on, lang.text("เอเจนต์")).grow(1.))
                .child(create),
        )
        .child(lines(
            lang.text("เลือกผู้ช่วยหนึ่งคนหรือจัดทีม แต่ละคนทำงานแยกกัน แล้ว Waja สรุปผลให้"),
            on.mute,
        ))
        .child(faces(&[0, 1, 2, 3, 4, 5], 36.))
        .child(group(on, lang.text("ทีม")).mt(16.));
    for teams in TEAMS.chunks(cols) {
        let cards = teams.iter().map(|&(name, desc, ids)| {
            let (name, desc) = (lang.text(name), lang.text(desc));
            card(on, name, desc)
                .min_h(152.)
                .on_press(move |s: &mut Screen, tx: &mut Tx| {
                    s.visit(View::Team, tx);
                    s.studio.preset(&ids);
                })
                .child(faces(&ids, 30.))
                .child(strong(name, on.ink))
                .child(lines(desc, on.mute).a11y_hidden())
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .child(small(lang.text("เลือกสมาชิก"), on.mute).grow(1.).a11y_hidden())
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
    content = content.child(group(on, lang.text("เอเจนต์ทั้งหมด")).mt(20.));
    for start in (0..6).step_by(cols) {
        content = content.child(row().w_full().gap(12.).children((start..start + cols).map(|i| {
            let (name, desc) = PEOPLE[i];
            let (name, desc) = (lang.text(name), lang.text(desc));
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

fn choice(on: &Ground, label: &str, active: bool, change: impl Fn(&mut SwarmOptions) + 'static) -> El {
    parts::button(on, if active { Kind::First } else { Kind::Plain }, label)
        .small()
        .on_press(move |s: &mut Screen| change(&mut s.studio.swarm))
        .build()
}

fn setting(on: &Ground, wide: bool, name: &str, controls: El) -> El {
    if wide {
        row()
            .w_full()
            .items_center()
            .gap(8.)
            .child(strong(name, on.ink).grow(1.))
            .child(controls)
    } else {
        col().w_full().gap(6.).child(strong(name, on.ink)).child(controls)
    }
}

fn team(s: &Screen, on: &Ground, width: f32) -> El {
    let lang = on.lang;
    let members = &s.studio.members;
    let opts = &s.studio.swarm;
    let wide = width >= 590.;
    let cols = if wide {
        3
    } else if width >= 376. {
        2
    } else {
        1
    };
    let mut grid = col().w_full().gap(8.);
    for start in (0..PEOPLE.len()).step_by(cols) {
        grid = grid.child(row().w_full().gap(8.).children((start..start + cols).map(|i| {
            let name = lang.text(PEOPLE[i].0);
            let active = members.contains(&i);
            row()
                .items_center()
                .gap(8.)
                .role("button")
                .label(name)
                .focusable(true)
                .grow(1.)
                .w(0.)
                .padding(10.)
                .radius(12.)
                .border(1., if active { on.mute } else { on.line })
                .fill(if active { on.field } else { on.paper })
                .hover_fill(on.touched(on.field))
                .on_press(move |s: &mut Screen| toggle(&mut s.studio.members, i))
                .child(art::face(i, 32.))
                .child(strong(name, on.ink).grow(1.))
                .child(parts::icon(if active { &icons::DONE } else { &icons::NEW }, on.ink))
        })));
    }
    let modes = row().gap(6.).children(
        MODES
            .into_iter()
            .enumerate()
            .map(|(i, label)| choice(on, lang.text(label), opts.mode == i, move |o| o.mode = i)),
    );
    let agents = row()
        .items_center()
        .gap(6.)
        .children(
            [1, 8, 16, 32]
                .into_iter()
                .filter(|&n| wide || n == 1 || n == 32)
                .map(|n| {
                    choice(
                        on,
                        &if lang.english() {
                            format!("{n} agents")
                        } else {
                            format!("{n} ตัว")
                        },
                        opts.agents == n,
                        move |o| o.agents = n,
                    )
                }),
        )
        .child(
            parts::button(on, Kind::Plain, "−")
                .small()
                .off(opts.agents <= 1)
                .on_press(|s: &mut Screen| s.studio.swarm.agents -= 1)
                .build()
                .label(lang.text("ลดจำนวนเอเจนต์")),
        )
        .child(
            row()
                .w(24.)
                .justify_center()
                .child(strong(opts.agents.to_string(), on.ink)),
        )
        .child(
            parts::button(on, Kind::Plain, "+")
                .small()
                .off(opts.agents >= 32)
                .on_press(|s: &mut Screen| s.studio.swarm.agents += 1)
                .build()
                .label(lang.text("เพิ่มจำนวนเอเจนต์")),
        );
    let depth = row().gap(6.).children((3..=5).map(|n| {
        choice(
            on,
            &if lang.english() {
                format!("{n} levels")
            } else {
                format!("{n} ชั้น")
            },
            opts.depth == n,
            move |o| o.depth = n,
        )
    }));
    let budget = row().gap(6.).children([16, 32, 64, 128].into_iter().map(|n| {
        let label = if width < 400. {
            n.to_string()
        } else {
            if lang.english() {
                format!("{n} tasks")
            } else {
                format!("{n} งาน")
            }
        };
        choice(on, &label, opts.budget == n, move |o| o.budget = n)
    }));
    let trees = row().gap(6.).children(
        [lang.text("แยกเมื่อมี Git"), lang.text("บังคับแยก"), lang.text("ใช้ร่วมกัน")]
            .into_iter()
            .enumerate()
            .map(|(i, label)| choice(on, label, opts.tree == i, move |o| o.tree = i)),
    );
    let details = match opts.mode {
        0 => lang.text("หัวหน้าทีมแบ่งงานตามความซับซ้อน ใช้บทบาทเดิมได้หลายตัว"),
        1 => lang.text("เริ่มหนึ่งงานต่อบทบาทที่เลือก แล้วมอบหมายงานเพิ่มได้"),
        _ => lang.text("เริ่มตามลำดับที่เลือก ทำงานครั้งละหนึ่งตัวทุกชั้น"),
    };
    let note = match opts.tree {
        0 => lang.text("แยกจาก HEAD เฉพาะไฟล์ที่ commit แล้ว ถ้าไม่มี Git จะใช้โฟลเดอร์เดียวกันทีละตัว"),
        1 => lang.text("ต้องมี Git และ commit แล้ว แยกจาก HEAD เก็บงานที่แก้ไขไว้ให้ตรวจเอง"),
        _ => lang.text("ทุกตัวใช้โฟลเดอร์เดียวกัน งานที่ทำพร้อมกันอาจแก้ไฟล์ทับกัน"),
    };
    let panel = col()
        .w_full()
        .padding(if wide { 16. } else { 8. })
        .gap(10.)
        .radius(14.)
        .fill(look::toward(on.paper, on.field, 0.36))
        .border(1., on.line)
        .child(setting(on, wide, lang.text("การแบ่งงาน"), modes))
        .child(lines(details, on.mute))
        .children((opts.mode != 2).then(|| setting(on, wide, lang.text("ทำงานพร้อมกันสูงสุด"), agents)))
        .child(setting(on, wide, lang.text("ความลึกของ Sub-Agent"), depth))
        .child(setting(on, wide, lang.text("งบงานรวมทุกชั้นต่อข้อความ"), budget))
        .child(setting(on, wide, "Git Worktree", trees))
        .child(lines(note, if opts.tree == 2 { on.bad } else { on.mute }));
    col()
        .w_full()
        .max_w(700.)
        .gap(12.)
        .child(
            row()
                .w_full()
                .items_center()
                .child(heading(on, lang.text("จัดทีม")).grow(1.))
                .child(strong("Dynamic Swarm", on.mute)),
        )
        .child(lines(
            lang.text("เลือกบทบาทสำหรับข้อความถัดไป หัวหน้าทีมจะรวบรวมผลให้"),
            on.mute,
        ))
        .child(grid)
        .child(panel)
        .child(
            row()
                .w_full()
                .items_center()
                .gap(10.)
                .child(
                    parts::button(on, Kind::Plain, lang.text("กลับไปเลือกทีม"))
                        .small()
                        .on_press(|s: &mut Screen| s.studio.page = Some(View::Agents))
                        .build(),
                )
                .child(el().grow(1.))
                .children(wide.then(|| small(lang.text("ตรวจข้อความก่อนกดส่ง"), on.mute)))
                .child(
                    parts::button(on, Kind::First, lang.text("ใช้ทีมนี้"))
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

pub(super) const TASKS: [(&str, &str, &rune::Icon); 8] = [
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
    let lang = on.lang;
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
    let (name, desc) = (lang.text(name), lang.text(desc));
    let use_task = move |s: &mut Screen, tx: &mut Tx| {
        s.insert(
            &if lang.english() {
                format!("{desc}\n")
            } else {
                format!("ช่วย{desc}\n")
            },
            tx,
        )
    };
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
                .child(small(lang.text("แนะนำ"), on.mute))
                .child(text(name).font(look::HEAD).color(on.ink))
                .child(lines(desc, on.mute))
                .child(
                    row()
                        .items_center()
                        .gap(8.)
                        .child(
                            parts::button(on, Kind::First, lang.text("ใช้คำสั่ง"))
                                .small()
                                .on_press(use_task)
                                .build(),
                        )
                        .child(
                            parts::button(on, Kind::Plain, lang.text("ถัดไป"))
                                .small()
                                .round(&icons::FOLD)
                                .on_press(|s: &mut Screen| s.studio.featured = (s.studio.featured + 1) % TASKS.len())
                                .build(),
                        ),
                ),
        );
    let search = TextInput::new(&state.search)
        .label(lang.text("ค้นหาเครื่องมือ"))
        .placeholder(lang.text("ค้นหาเครื่องมือ"))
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
                .child(heading(on, lang.text("เครื่องมือ")).grow(1.))
                .child(filter(false, lang.text("ทั้งหมด")))
                .child(filter(true, lang.text("รายการโปรด"))),
        )
        .child(banner)
        .child(
            el().w_full()
                .max_w(300.)
                .child(parts::field(on, search).key("search-tools")),
        );
    let query = state.search.text.trim();
    let mut found = false;
    for (start, group_name) in [(0, lang.text("พัฒนาโปรแกรม")), (4, lang.text("งานทั่วไป"))]
    {
        let matches = (start..start + 4)
            .filter(|&i| {
                let (name, desc, _) = TASKS[i];
                let (name, desc) = (lang.text(name), lang.text(desc));
                (!state.favorites || state.saved.contains(&i))
                    && (name.to_lowercase().contains(&query.to_lowercase())
                        || desc.to_lowercase().contains(&query.to_lowercase()))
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
                let (name, desc) = (lang.text(name), lang.text(desc));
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
                    .on_press(move |s: &mut Screen, tx: &mut Tx| {
                        s.insert(
                            &if lang.english() {
                                format!("{desc}\n")
                            } else {
                                format!("ช่วย{desc}\n")
                            },
                            tx,
                        )
                    })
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
                                lang.text("เลิกเก็บ")
                            } else {
                                lang.text("เก็บ")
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
    content.children((!found).then(|| lines(lang.text("ไม่พบเครื่องมือ"), on.mute)))
}

fn design(s: &Screen, on: &Ground) -> El {
    let lang = on.lang;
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
        .on_press(move |s: &mut Screen| s.set_appearance(dark))
        .build()
    };
    col()
        .w_full()
        .gap(18.)
        .items_start()
        .child(heading(on, lang.text("รูปลักษณ์")))
        .child(lines(lang.text("เลือกธีมและพื้นหลังสำหรับหน้าต่างนี้"), on.mute))
        .child(
            row()
                .gap(6.)
                .child(choose(Some(true), lang.text("มืด")))
                .child(choose(Some(false), lang.text("สว่าง")))
                .child(choose(None, lang.text("ตามระบบ"))),
        )
        .child(
            parts::button(
                on,
                Kind::Plain,
                if s.studio.plain {
                    lang.text("แสดงลายพื้นหลัง")
                } else {
                    lang.text("ซ่อนลายพื้นหลัง")
                },
            )
            .small()
            .on_press(|s: &mut Screen| s.studio.plain = !s.studio.plain)
            .build(),
        )
        .child(
            parts::button(on, Kind::First, lang.text("กลับไปแชท"))
                .small()
                .on_press(|s: &mut Screen| s.studio.page = None)
                .build(),
        )
}

pub fn page(s: &Screen, on: &Ground, view: View, width: f32, height: f32) -> El {
    let pad = if width < super::window::NARROW { 16. } else { 32. };
    let wide = width - if width < super::window::NARROW { 0. } else { side::WIDE } - 2. * pad;
    let body = match view {
        View::Dashboard => return super::dashboard::page(s, on, wide + 2. * pad, height),
        View::Design => design(s, on),
        View::Agents => agents(on, wide),
        View::Abilities => abilities(s, on, wide),
        View::Team => team(s, on, wide),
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
                .child(body.max_w(match view {
                    View::Abilities => 896.,
                    View::Team => 700.,
                    _ => 1080.,
                }))
                .scroll_bar_styled(on.bar()),
        )
}
