//! Team assignments and local templates. A choice edits the visible draft, never submits it.
use super::{
    agents, art, chat, panel,
    parts::{self, Kind, icons, lines, small, strong},
    side,
    sure::Sure,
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
    /// The page of the agent that [`Studio::agent`] names.
    Agent,
    Abilities,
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
    pub files: Vec<String>,
    /// The file that is shown in the panel.
    pub(super) open: Option<panel::viewer::Open>,
    pub address: TextEdit,
    search: TextEdit,
    saved: Vec<usize>,
    favorites: bool,
    /// The ids of those that are chosen for a team.
    members: Vec<String>,
    /// Whether the page of the agents shows those that the user has put away.
    pub(super) shows_hidden: bool,
    /// The agent whose page is shown.
    pub(super) agent: Option<String>,
    /// What the user does on that page.
    pub(super) about: agents::Page,
    /// What an agent was called that went while its page was shown. The page of the agents says it once.
    pub(super) gone: Option<String>,
    /// What was not done to an agent, and why. The page of the agents says it once too.
    pub(super) refused: Option<String>,
    /// The agent that is made or changed. It stays while something else is shown, with all that was typed.
    pub(super) form: Option<agents::Form>,
    /// The forms for what is sent at a set time.
    pub(super) schedule: super::schedule::Forms,
    /// The number of the last draft that a model was asked for.
    pub(super) drafts: u64,
    swarm: SwarmOptions,
    pub embedded: bool,
    pub external_links: bool,
    pub web: Option<rune::NativeView>,
    featured: usize,
}
impl Studio {
    pub(super) fn is_favorite(&self, id: usize) -> bool {
        self.saved.contains(&id)
    }
    pub(super) fn toggle_favorite(&mut self, id: usize) {
        toggle(&mut self.saved, id)
    }

    pub(super) fn preset(&mut self, ids: &[&str]) {
        self.members = ids.iter().map(|id| id.to_string()).collect();
    }

    pub fn collapsed(&self, s: &Screen) -> bool {
        (self.hide_side || self.panes.full || super::context::visible(s))
            && self.page.is_none()
            && s.shell.page() == Page::Chat
    }
}
impl Screen {
    pub(super) fn visit(&mut self, view: View, tx: &mut Tx) {
        if self.sees_agent_form() && self.has_unsaved_agent() {
            self.sure = Some(Sure::Leave(agents::Go::Visit(view)));
            return;
        }
        if !self.has_unsaved_agent() {
            self.studio.form = None;
        }
        if self.shell.page() != Page::Chat {
            self.act(Action::Page(Page::Chat), tx);
        }
        self.studio.dashboard = Default::default();
        self.studio.page = Some(view);
        (self.studio.agent, self.studio.gone, self.studio.refused) = (None, None, None);
        self.studio.composer = None;
        self.close_panel();
        self.menu = None;
        self.naming = None;
        if matches!(view, View::Agents | View::Agent) {
            self.act(Action::LoadAgents, tx);
        }
    }

    fn assign(&mut self, ids: &[String], tx: &mut Tx) {
        let lang = self.shell.settings().language;
        let slot = self.shell.shown();
        if slot.is_some_and(|id| !self.shell.writable(id)) {
            self.note = Some(lang.text("เลือกแชทที่ส่งข้อความได้ก่อน").into());
            return;
        }
        let opts = &self.studio.swarm;
        let prefix = if lang.english() { "@team" } else { "@ทีม" };
        let mode = lang.text(MODES[opts.mode]);
        let ids = ids.join(" ");
        let draft = self.shell.draft(slot);
        let task = if team_header(draft).is_some() {
            draft.split_once('\n').map_or("", |(_, task)| task)
        } else {
            draft
        };
        let text = format!(
            "{prefix} {mode} {ids} agents={} depth={} budget={} worktree={}\n{task}",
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

/// The teams that come with Waja, by the ids of their members.
pub(super) const TEAMS: [(&str, &str, [&str; 4]); 2] = [
    (
        "ทีมพัฒนา",
        "วางแผน ลงมือเขียนโค้ด และตรวจผลงาน",
        ["lead", "developer", "researcher", "reviewer"],
    ),
    (
        "ทีมวางแผน",
        "ค้นข้อมูล วิเคราะห์ และทบทวนข้อเสนอ",
        ["lead", "researcher", "reviewer", "analyst"],
    ),
];

/// The members of the team that the draft chooses, or that the chat keeps for what is asked next.
pub fn roles(s: &Screen, on: &Ground, chat: Option<&Chat>, width: f32) -> Option<El> {
    let chosen = |text| team_header(str::lines(text).next()?);
    let kept = || {
        let said = chat?.items.iter().rev();
        said.filter_map(|item| match item {
            Item::User { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .find_map(chosen)
    };
    let line = chosen(s.shell.draft(s.shell.shown())).or_else(kept)?;
    // as `waja` reads it: ids in any case, and the names from before there were agents
    let mut members: Vec<String> = vec![];
    for word in line.split_whitespace().skip(1) {
        let id = agents::old(word).map_or_else(|| word.to_ascii_lowercase(), str::to_owned);
        if agents::knows(s, &id) && !members.contains(&id) {
            members.push(id);
        }
    }
    if members.is_empty() {
        return None;
    }
    let show = width > members.len() as f32 * 136. + 32.;
    Some(
        row()
            .w_full()
            .px(16.)
            .gap(6.)
            .flex_wrap()
            .children(members.iter().map(|id| {
                let name = agents::who(s, Some(id), id).0;
                row()
                    .items_center()
                    .gap(6.)
                    .py(3.)
                    .px(5.)
                    .radius(16.)
                    .fill(on.field)
                    .child(agents::face(s, Some(id), id, 22.))
                    .children(show.then(|| small(name.to_owned(), on.ink)))
            })),
    )
}

pub(super) fn heading(on: &Ground, name: &str) -> El {
    text(name).font(look::TITLE).color(on.ink).role("heading")
}
pub(super) fn group(on: &Ground, name: &str) -> El {
    text(name).font(look::strong(look::TEXT)).color(on.ink).role("heading")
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

pub(super) fn worktrees(s: &Screen, on: &Ground) -> (El, El) {
    let lang = on.lang;
    let opts = &s.studio.swarm;
    let trees = row().gap(6.).flex_wrap().children(
        [lang.text("แยกเมื่อทำได้"), lang.text("บังคับแยก"), lang.text("ใช้ร่วมกัน")]
            .into_iter()
            .enumerate()
            .map(|(i, label)| choice(on, label, opts.tree == i, move |o| o.tree = i)),
    );
    let note = match opts.tree {
        0 => lang.text(
            "แต่ละตัวได้สำเนาของโปรเจกต์ รวมงานที่ยังไม่ commit หัวหน้าทีมตรวจแล้วนำเข้าโปรเจกต์ ถ้าทำสำเนาไม่ได้จะใช้โฟลเดอร์เดียวกันทีละตัว",
        ),
        1 => lang.text("แต่ละตัวต้องได้สำเนาของตัวเอง ไม่จำเป็นต้องมี Git ถ้าทำสำเนาไม่ได้จะไม่เริ่มงาน"),
        _ => lang.text("ทุกตัวใช้โฟลเดอร์เดียวกัน งานที่ทำพร้อมกันอาจแก้ไฟล์ทับกัน"),
    };
    (trees, lines(note, if opts.tree == 2 { on.bad } else { on.mute }))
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
    let usable = agents::usable(s);
    let chosen = members.iter().filter(|id| usable.contains(&id.as_str())).cloned();
    let chosen: Vec<String> = chosen.collect();
    let mut grid = col().w_full().gap(8.);
    for some in usable.chunks(cols) {
        // as wide as a member, which has room and a line at its sides
        let missing = (some.len()..cols).map(|_| el().grow(1.).w(0.).px(11.));
        grid = grid.child(
            row()
                .w_full()
                .gap(8.)
                .children(some.iter().map(|&id| {
                    let name = agents::who(s, Some(id), id).0;
                    let active = chosen.iter().any(|chosen| chosen == id);
                    let own = id.to_owned();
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
                        .on_press(move |s: &mut Screen| toggle(&mut s.studio.members, own.clone()))
                        .child(agents::face(s, Some(id), id, 32.))
                        .child(strong(name.to_owned(), on.ink).wrap().grow(1.).w(0.))
                        .child(parts::icon(if active { &icons::DONE } else { &icons::NEW }, on.ink))
                }))
                .children(missing),
        );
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
    let (trees, note) = worktrees(s, on);
    let details = match opts.mode {
        0 => lang.text("หัวหน้าทีมแบ่งงานตามความซับซ้อน ใช้บทบาทเดิมได้หลายตัว"),
        1 => lang.text("เริ่มหนึ่งงานต่อบทบาทที่เลือก แล้วมอบหมายงานเพิ่มได้"),
        _ => lang.text("เริ่มตามลำดับที่เลือก ทำงานครั้งละหนึ่งตัวทุกชั้น"),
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
        .child(setting(on, wide, lang.text("สำเนาทำงาน"), trees))
        .child(note);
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
                        .on_press(|s: &mut Screen, tx: &mut Tx| s.visit(View::Agents, tx))
                        .build(),
                )
                .child(el().grow(1.))
                .children(wide.then(|| small(lang.text("ตรวจข้อความก่อนกดส่ง"), on.mute)))
                .child(
                    parts::button(on, Kind::First, lang.text("ใช้ทีมนี้"))
                        .small()
                        .off(chosen.is_empty())
                        .on_press(move |s: &mut Screen, tx: &mut Tx| s.assign(&chosen, tx))
                        .build(),
                ),
        )
}
fn toggle<T: PartialEq>(list: &mut Vec<T>, id: T) {
    if let Some(index) = list.iter().position(|other| *other == id) {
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
                            parts::button(on, Kind::Plain, lang.text(crate::words::NEXT))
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
                (!state.favorites || state.is_favorite(i))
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
                let save = state.is_favorite(i);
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
                    .on_press(move |s: &mut Screen| s.studio.toggle_favorite(i))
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

pub fn page(s: &Screen, on: &Ground, view: View, width: f32, height: f32) -> El {
    let pad = if width < super::window::NARROW { 16. } else { 32. };
    let beside = if width < super::window::NARROW {
        0.
    } else {
        side::WIDE + 2. * super::panel::SHELL
    };
    let wide = width - beside - 2. * pad;
    let room = if matches!(view, View::Agents | View::Agent) {
        agents::ROOM
    } else {
        0.
    };
    let body = match view {
        View::Dashboard => return super::dashboard::page(s, on, wide + 2. * pad, height),
        View::Agents if let Some(form) = &s.studio.form => {
            return agents::form_page(s, on, form, (wide, pad), height);
        }
        View::Agent if let Some(page) = agents::agent(s, on, (wide, pad)) => return page,
        View::Agents | View::Agent => agents::page(s, on, wide),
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
                .px(pad - room)
                .pt(10.)
                .pb(32.)
                .items_center()
                .scroll(ScrollSpec::default())
                .child(body.max_w(match view {
                    View::Abilities => 896.,
                    View::Team => 700.,
                    _ => 900. + 2. * room,
                }))
                .scroll_bar_styled(on.bar()),
        )
}
