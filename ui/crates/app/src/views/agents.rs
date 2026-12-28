//! The lasting agents: the page that lists them, and how one is called and drawn wherever it is seen.
mod form;
pub(super) mod page;

pub use form::Field;
pub(super) use form::{Form, Go, WAYS, page as form_page};
pub(super) use page::{Page, agent};

use super::{
    art,
    crew::dot,
    dashboard::accent,
    parts::{self, Kind, icons, lines, small, strong},
    studio::{TEAMS, View, group, heading},
    window::Screen,
};
use crate::{
    chat::{Chat, From},
    language::Language,
    look::{self, Ground},
    shell::Action,
    swarm::{Status, Worker},
    words,
};
use rune::{Color, El, Tx, col, el, row, text};
use waja_protocol::{AgentItem, Files, Look};

/// The six that come with Waja, as chats from before there were agents call them: the id, that name, and
/// the face and the colour. They stand in too until `waja` has told of its agents.
pub(super) const PEOPLE: [(&str, &str, (&str, &str)); 6] = [
    ("analyst", "นักวิเคราะห์", ("rabbit", "brick")),
    ("lead", "หัวหน้าทีม", ("rabbit", "blue")),
    ("reviewer", "ผู้ตรวจสอบ", ("fox", "slate")),
    ("developer", "นักพัฒนา", ("cat", "sky")),
    ("researcher", "นักวิจัย", ("bear", "violet")),
    ("designer", "นักออกแบบ", ("fox", "teal")),
];

/// What those do.
const JOBS: [(&str, &str); 6] = [
    ("analyst", "แยกเป้าหมาย ขอบเขต และข้อกำหนดทางธุรกิจ"),
    ("lead", "วางลำดับงาน แบ่งหน้าที่ และสรุปผล"),
    ("reviewer", "ตรวจความถูกต้อง ความเสี่ยง และกรณีพิเศษ"),
    ("developer", "เขียนโค้ด แก้บั๊ก และทดสอบการทำงาน"),
    ("researcher", "รวบรวมข้อมูล เปรียบเทียบหลักฐาน และระบุที่มา"),
    ("designer", "ออกแบบหน้าจอและลำดับการใช้งาน"),
];

/// What those of the marketplace are called, and what they do. An own id tells nothing of them once they are there.
const MARKET: [(&str, &str); 3] = [
    ("ผู้ช่วยประชุม", "เปลี่ยนบันทึกประชุมเป็นรายการงาน พร้อมชื่อคนรับและกำหนดส่ง"),
    ("คนทดสอบ", "ลองใช้งานตามขั้นตอนจริง แล้วรายงานจุดที่พัง พร้อมวิธีทำซ้ำ"),
    ("นักแปล", "แปลไทยและอังกฤษโดยรักษาความหมายเดิม"),
];

/// Whether an agent is still called and described as one of the marketplace.
fn of_market(agent: &AgentItem) -> bool {
    let both = (agent.settings.name.as_str(), agent.settings.job.as_str());
    MARKET.contains(&both)
}

/// The button that begins a new one.
const MAKE: &str = "make-agent";

/// From this width on the page has two columns.
const TWO: f32 = 700.;
/// Between the two columns of agents, and between the two teams.
const APART: f32 = 44.;
const TEAMS_APART: f32 = 14.;
const FACE: f32 = 44.;
/// So far beyond its words a row is pressed. The page has this room at both of its sides.
pub(super) const ROOM: f32 = 8.;

// ---- one agent, wherever it is seen ----

/// The id of the agent that a chat from before there were agents calls so.
pub(super) fn old(name: &str) -> Option<&'static str> {
    let is = |own: &str| own == name || Language::English.text(own) == name;
    PEOPLE.iter().find(|(_, own, _)| is(own)).map(|(id, ..)| *id)
}

/// What stands in the settings of an agent. The words that came with Waja are in the language of the user,
/// those that the user gave it are as they are.
fn told<'a>(s: &Screen, words: &'a str, shipped: Option<&str>) -> &'a str {
    if shipped == Some(words) {
        s.shell.settings().language.text(words)
    } else {
        words
    }
}

fn name_of<'a>(s: &Screen, agent: &'a AgentItem) -> &'a str {
    let shipped = PEOPLE.iter().find(|(id, ..)| *id == agent.id);
    let name = agent.settings.name.as_str();
    told(
        s,
        name,
        shipped.map(|(_, name, _)| *name).or(of_market(agent).then_some(name)),
    )
}

fn job_of<'a>(s: &Screen, agent: &'a AgentItem) -> &'a str {
    let shipped = JOBS.iter().find(|(id, _)| *id == agent.id);
    let job = agent.settings.job.as_str();
    told(s, job, shipped.map(|(_, job)| *job).or(of_market(agent).then_some(job)))
}

/// The name and the look of an agent. `role` is what the chat calls it: without an id that tells which one it
/// is. One that `waja` does not know keeps that name, and its face is chosen by its id.
pub(super) fn who<'a>(s: &'a Screen, agent: Option<&str>, role: &'a str) -> (&'a str, Look) {
    let id = agent.or_else(|| old(role));
    if let Some(agent) = id.and_then(|id| s.shell.agent(id)) {
        return (name_of(s, agent), agent.settings.look.clone());
    }
    let lang = s.shell.settings().language;
    match PEOPLE.iter().find(|(own, ..)| Some(*own) == id) {
        Some((_, name, (face, color))) => {
            let (face, color) = (face.to_string(), color.to_string());
            (lang.text(name), Look { face, color })
        }
        None => (lang.text(role), Look::default()),
    }
}

pub(super) fn face(s: &Screen, agent: Option<&str>, role: &str, size: f32) -> El {
    let (_, look) = who(s, agent, role);
    art::agent(s, agent.unwrap_or(role), &look, size)
}

pub(super) fn name<'a>(s: &'a Screen, w: &'a Worker) -> &'a str {
    who(s, w.agent.as_deref(), &w.role).0
}

pub(super) fn portrait(s: &Screen, w: &Worker, size: f32) -> El {
    face(s, w.agent.as_deref(), &w.role, size)
}

/// The ids of those that a team can be made of. As for `waja`, the hidden ones are among them.
pub(super) fn usable(s: &Screen) -> Vec<&str> {
    let Some(all) = s.shell.agents() else {
        return PEOPLE.iter().map(|(id, ..)| *id).collect();
    };
    let fit = all.iter().filter(|agent| agent.broken.is_none());
    fit.map(|agent| agent.id.as_str()).collect()
}

/// Whether an id is one of an agent, as far as `waja` has told.
pub(super) fn knows(s: &Screen, id: &str) -> bool {
    s.shell.agent(id).is_some() || PEOPLE.iter().any(|(own, ..)| *own == id)
}

/// The agent of a chat, once `waja` has told of it.
pub(super) fn of<'a>(s: &'a Screen, chat: Option<&Chat>) -> Option<&'a AgentItem> {
    s.shell.agent(chat?.agent.as_deref()?)
}

/// Whose chat it is, below the title.
pub(super) fn band(s: &Screen, on: &Ground, chat: Option<&Chat>) -> Option<El> {
    let agent = of(s, chat)?;
    let job = job_of(s, agent);
    let id = agent.id.clone();
    let name = row()
        .role("button")
        .label(name_of(s, agent))
        .focusable(true)
        .tab_always(true)
        .h(28.)
        // it looks as if there was no button here until the pointer comes
        .ml(-6.)
        .px(6.)
        .gap(8.)
        .items_center()
        .radius(look::radius::CONTROL)
        .hover_fill(on.touched(on.paper))
        .press_fill(on.pressed(on.paper))
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.open_agent(&id, tx.by_keys(), tx))
        .child(art::agent(s, &agent.id, &agent.settings.look, 22.))
        .child(strong(name_of(s, agent), on.ink));
    let line = row()
        .key("agent")
        .w_full()
        .px(16.)
        .gap(2.)
        .items_center()
        .child(name)
        .child(small(job, on.mute).truncate_fade().shrink().min_w(0.));
    Some(line)
}

// ---- the page ----

/// What waits for the user in the chats of an agent, and whether it works in one, also for another agent.
fn does(s: &Screen, id: &str) -> (usize, bool) {
    let own = s.shell.chats().iter().filter(|chat| chat.agent.as_deref() == Some(id));
    let waits = own.map(|chat| {
        let asks = chat.asks.iter().filter(|ask| ask.answered.is_none()).count();
        asks + usize::from(chat.choice.as_ref().is_some_and(|q| !q.sent))
    });
    (waits.sum(), s.shell.agent_works(id))
}

/// What it does, in the colour of that. A dot stands before it while something goes on.
fn doing(s: &Screen, on: &Ground, agent: &AgentItem) -> (String, Color, bool) {
    let lang = on.lang;
    if agent.broken.is_some() {
        return (lang.text("ใช้ไม่ได้").into(), on.bad, false);
    }
    match does(s, &agent.id) {
        (0, false) => (lang.text(words::NOTHING_WORKS).into(), on.mute, false),
        (0, true) => (lang.text(words::WORKS).into(), accent(on, Status::Active), true),
        (waits, _) => (lang.needs_approval(waits), accent(on, Status::Approval), true),
    }
}

fn state(s: &Screen, on: &Ground, agent: &AgentItem) -> El {
    let (says, ink, goes_on) = doing(s, on, agent);
    row()
        .gap(6.)
        .items_center()
        .children(goes_on.then(|| dot(ink)))
        .child(text(says).font(look::META).color(ink))
}

pub(super) fn begins(s: &mut Screen, action: Action, tx: &mut Tx) {
    s.act(action, tx);
    s.back_to_field(tx);
}

/// An agent in the list. All of it leads to its page but the button at its end.
fn one(s: &Screen, on: &Ground, agent: &AgentItem) -> El {
    let lang = on.lang;
    let (settings, name, job) = (&agent.settings, name_of(s, agent), job_of(s, agent));
    let skills = settings.skills.as_ref();
    let mut meta = skills.map_or_else(|| lang.text("ทุกทักษะ").to_owned(), |skills| lang.skills(skills.len()));
    if settings.files == Files::Read {
        meta = format!("{meta} · {}", lang.text("อ่านอย่างเดียว"));
    }
    let about = match &agent.broken {
        Some(why) => vec![lines(parts::honest(why), on.mute).wrap_anywhere()],
        None => {
            let job = (!job.is_empty()).then(|| lines(job, on.mute).max_lines(2));
            let meta = text(meta.clone()).font(look::META).color(on.mute).wrap().w_full();
            job.into_iter().chain([meta]).collect()
        }
    };
    let (does, ..) = doing(s, on, agent);
    let told = match &agent.broken {
        Some(why) => vec![does, parts::honest(why)],
        None => vec![does, job.to_owned(), meta],
    };
    let told: Vec<String> = told.into_iter().filter(|says| !says.is_empty()).collect();
    // the state stays in this line, however long the name is: nothing moves when it changes
    let head = row()
        .w_full()
        .gap(8.)
        .items_center()
        .child(strong(name, on.ink).truncate().shrink().min_w(0.))
        .child(state(s, on, agent));
    let id = agent.id.clone();
    let leads = row()
        .key(format!("open-{id}"))
        .role("button")
        .label(name)
        .description(told.join(" · "))
        .focusable(true)
        .tab_always(true)
        .grow(1.)
        .w(0.)
        .min_h(72.)
        .px(ROOM)
        .py(6.)
        .gap(12.)
        // beside the first three lines, also where the job takes two
        .items_start()
        .radius(look::radius::ROW)
        .hover_fill(on.touched(on.paper))
        .press_fill(on.pressed(on.paper))
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.open_agent(&id, tx.by_keys(), tx))
        .child(art::agent(s, &agent.id, &settings.look, FACE).mt(8.))
        .child(col().grow(1.).w(0.).a11y_hidden().child(head).children(about));
    let button = if agent.broken.is_some() {
        edits(on, &agent.id).label(format!("{} · {name}", lang.text(EDIT)))
    } else {
        let id = agent.id.clone();
        parts::button(on, Kind::Plain, lang.text(words::CHAT))
            .low()
            .icon(&icons::CHAT)
            .on_press(move |s: &mut Screen, tx: &mut Tx| {
                begins(s, Action::NewAgentChat { agent: id.clone() }, tx);
            })
            .build()
            .label(format!("{} · {name}", lang.text(words::CHAT)))
    };
    row()
        .key(agent.id.clone())
        .role("group")
        .label(name)
        .grow(1.)
        .w(0.)
        .gap(12. - ROOM)
        .items_start()
        .child(leads)
        .child(button.mt(22.))
}

const EDIT: &str = "แก้ไข";

/// The way to the form of an agent that cannot be used: there the user sees why, and writes its files anew.
pub(super) fn edits(on: &Ground, id: &str) -> El {
    let id = id.to_owned();
    parts::button(on, Kind::Plain, on.lang.text(EDIT))
        .low()
        .icon(&icons::RENAME)
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.edit_agent(&id, None, tx))
        .build()
}

/// So many beside each other, and the place of those that are missing in the last row.
pub(super) fn grid(columns: usize, apart: f32, below: f32, all: Vec<El>) -> El {
    let mut all = all.into_iter().peekable();
    let mut grid = col().w_full().gap(below);
    while all.peek().is_some() {
        let some: Vec<El> = all.by_ref().take(columns).collect();
        let empty = (some.len()..columns).map(|_| el().grow(1.).w(0.));
        grid = grid.child(row().w_full().gap(apart).children(some).children(empty));
    }
    grid
}

/// The agents, whose words stand in line with the rest of the page.
fn rows(s: &Screen, on: &Ground, columns: usize, all: &[&AgentItem]) -> El {
    let all = all.iter().map(|agent| one(s, on, agent)).collect();
    let grid = grid(columns, APART - ROOM, 0., all);
    row().ml(-ROOM).child(grid.grow(1.).w(0.))
}

/// The places of the agents until `waja` has told of them.
fn places(on: &Ground, columns: usize) -> El {
    let bar = |wide: f32, high: f32| el().w(wide).h(high).radius(high / 2.).fill(on.said());
    let one = || {
        let face = el().size(FACE, FACE).radius(FACE / 2.).fill(on.said());
        let words = col()
            .gap(9.)
            .child(bar(96., 10.))
            .child(bar(176., 8.))
            .child(bar(72., 8.));
        row()
            .grow(1.)
            .w(0.)
            .h(72.)
            .gap(12.)
            .items_center()
            .child(face)
            .child(words)
    };
    grid(columns, APART, 0., (0..PEOPLE.len()).map(|_| one()).collect())
        .key("places")
        .role("status")
        .label(on.lang.text("กำลังโหลดเอเจนต์"))
}

/// Why the agents are not told, and the way to ask again.
fn why(s: &Screen, on: &Ground) -> Option<El> {
    let why = s.shell.no_agents()?;
    let again = parts::button(on, Kind::Plain, on.lang.text(words::AGAIN))
        .small()
        .off(s.shell.asks_agents())
        .on_press(|s: &mut Screen, tx: &mut Tx| s.act(Action::LoadAgents, tx))
        .build();
    let line = row()
        .key("why")
        .w_full()
        .py(8.)
        .gap(10.)
        .items_center()
        .child(parts::icon(&icons::WARNING, on.mute))
        .child(lines(parts::honest(why), on.ink).wrap_anywhere().grow(1.).w(0.))
        .child(again);
    Some(line)
}

/// A line that is pressed as a whole and leads somewhere else.
fn card(on: &Ground, name: &str, about: &str) -> El {
    let fill = look::toward(on.paper, on.field, 0.45);
    row()
        .role("button")
        .label(name)
        .description(about)
        .focusable(true)
        .hover_group()
        .min_h(70.)
        .px(16.)
        .py(12.)
        .gap(14.)
        .items_center()
        .radius(look::radius::FIELD)
        .fill(fill)
        .border(1., on.line)
        .hover_fill(on.touched(fill))
        .press_fill(on.pressed(fill))
}

/// Words in line with the edge of the page that are pressed. What stands behind them comes after them.
fn quiet(on: &Ground, name: &str) -> El {
    row()
        .role("button")
        .label(name)
        .focusable(true)
        .tab_always(true)
        .hover_group()
        .h(28.)
        .gap(6.)
        .items_center()
        .radius(look::radius::SMALL)
        .child(small(name.to_owned(), on.mute).group_color(on.ink))
}

pub(super) fn leads(on: &Ground) -> El {
    rune::icon(&icons::FOLD, 14.).color(on.icon_mute()).a11y_hidden()
}

fn waja(on: &Ground) -> El {
    let about = on.lang.text("รับทุกเรื่องที่คุณไม่ได้ระบุชื่อ และเรียกเอเจนต์อื่นเมื่องานต้องใช้");
    let main = on.lang.text("ตัวหลัก");
    let mark = text(main)
        .font(look::TAG)
        .color(on.mute)
        .px(8.)
        .py(1.)
        .radius(9.)
        .fill(on.said())
        .a11y_hidden();
    let name = row().gap(8.).items_center().child(strong("Waja", on.ink)).child(mark);
    card(on, "Waja", &format!("{main} · {about}"))
        .w_full()
        .on_press(|s: &mut Screen, tx: &mut Tx| {
            let from = From::Window;
            begins(s, Action::NewChat { from, cwd: None }, tx);
        })
        .child(art::bot(40.))
        .child(
            col()
                .grow(1.)
                .w(0.)
                .child(name)
                .child(lines(about, on.mute).a11y_hidden()),
        )
        .child(leads(on))
}

/// Faces over each other, each with a gap round it that has the ground of the card.
fn faces(s: &Screen, on: &Ground, ids: &[&str]) -> El {
    const SIZE: f32 = 34.;
    const GAP: f32 = 2.;
    let fill = look::toward(on.paper, on.field, 0.45);
    row().items_center().children(ids.iter().enumerate().map(|(n, id)| {
        el().size(SIZE + 2. * GAP, SIZE + 2. * GAP)
            .center()
            .radius(SIZE / 2. + GAP)
            .fill(fill)
            .group_fill(on.touched(fill))
            .ml(if n == 0 { 0. } else { -10. - GAP })
            .child(face(s, Some(id), id, SIZE))
    }))
}

fn teams(s: &Screen, on: &Ground, columns: usize) -> El {
    let lang = on.lang;
    let make = lang.text("จัดทีม");
    let make = quiet(on, make)
        .on_press(|s: &mut Screen, tx: &mut Tx| {
            s.studio.preset(&[]);
            s.visit(View::Team, tx);
        })
        .child(leads(on));
    let cards = TEAMS.iter().map(|(name, about, ids)| {
        let (name, about) = (lang.text(name), lang.text(about));
        card(on, name, about)
            .grow(1.)
            .w(0.)
            .on_press(move |s: &mut Screen, tx: &mut Tx| {
                s.studio.preset(ids);
                s.visit(View::Team, tx);
            })
            .child(faces(s, on, ids))
            .child(
                col()
                    .grow(1.)
                    .w(0.)
                    .child(strong(name, on.ink))
                    .child(lines(about, on.mute).a11y_hidden()),
            )
            .child(leads(on))
    });
    let title = counted(on, lang.text("ทีม"), Some(TEAMS.len()))
        .child(el().grow(1.))
        .child(make);
    col()
        .w_full()
        .gap(10.)
        .child(title)
        .child(grid(columns, TEAMS_APART, 10., cards.collect()))
}

/// A heading, and how many there are.
fn counted(on: &Ground, name: &str, many: Option<usize>) -> El {
    row()
        .w_full()
        .gap(8.)
        .items_center()
        .child(group(on, name))
        .children(many.map(|many| small(many.to_string(), on.mute)))
}

/// Those that the user has put away, folded at the end.
fn hidden(s: &Screen, on: &Ground, columns: usize, all: &[&AgentItem]) -> El {
    let open = s.studio.shows_hidden;
    let name = format!("{} {}", on.lang.text("ที่ซ่อนไว้"), all.len());
    let line = quiet(on, &name)
        .expanded(open)
        .on_press(|s: &mut Screen| s.studio.shows_hidden = !s.studio.shows_hidden)
        .child(parts::arrow(on, open));
    col()
        .key("hidden")
        .w_full()
        .gap(6.)
        .child(row().child(line))
        .children(open.then(|| rows(s, on, columns, all)))
}

/// What was not done to one of them. Asking for the list again would not help there.
fn refused(s: &Screen, on: &Ground) -> Option<El> {
    let why = s.studio.refused.as_deref()?;
    let line = row()
        .key("refused")
        .w_full()
        .py(8.)
        .gap(10.)
        .items_center()
        .child(parts::icon(&icons::WARNING, on.bad))
        .child(lines(why, on.ink).wrap_anywhere().grow(1.).w(0.));
    Some(line)
}

/// That an agent is not there any more whose page was open.
fn gone(s: &Screen, on: &Ground) -> Option<El> {
    let name = s.studio.gone.as_deref()?;
    let line = row()
        .key("gone")
        .w_full()
        .py(8.)
        .gap(10.)
        .items_center()
        .child(parts::icon(&icons::INFO, on.mute))
        .child(lines(on.lang.is_gone(name), on.ink).wrap_anywhere().grow(1.).w(0.));
    Some(line)
}

/// The menus of the pages about agents.
pub(super) fn overlay(s: &Screen, on: &Ground, over: &mut Vec<El>) {
    form::overlay(s, on, over);
    page::overlay(s, on, over);
}

pub fn page(s: &Screen, on: &Ground, width: f32) -> El {
    let lang = on.lang;
    let columns = if width >= TWO { 2 } else { 1 };
    let told = s.shell.agents();
    let (away, own): (Vec<_>, Vec<_>) = told.unwrap_or_default().iter().partition(|agent| agent.hidden);
    let why = why(s, on);
    let list = match told {
        None => why.is_none().then(|| places(on, columns)),
        Some(_) if own.is_empty() => Some(lines(lang.text("ซ่อนเอเจนต์ไว้ทั้งหมด"), on.mute)),
        Some(_) => Some(rows(s, on, columns, &own).key("list")),
    };
    let make = parts::button(on, Kind::First, lang.text("สร้างเอเจนต์"))
        .small()
        .icon(&icons::NEW)
        .on_press(|s: &mut Screen, tx: &mut Tx| s.begin_agent(None, tx))
        .build()
        .key(MAKE);
    let title = row()
        .w_full()
        .gap(16.)
        .items_center()
        .child(
            col()
                .grow(1.)
                .w(0.)
                .child(heading(on, lang.text("เอเจนต์")))
                .child(lines(lang.text("แต่ละตัวมีคำสั่ง ความจำ และสิทธิ์ของตัวเอง"), on.mute)),
        )
        .child(make);
    col()
        .w_full()
        .px(ROOM)
        .child(title)
        .child(waja(on).mt(18.))
        .child(
            counted(on, lang.text("เอเจนต์ของคุณ"), told.map(|_| own.len()))
                .mt(20.)
                .mb(6.),
        )
        .children(gone(s, on))
        .children(refused(s, on))
        .children(why)
        .children(list)
        .child(el().w_full().h(1.).mt(16.).mb(18.).fill(on.line))
        .child(teams(s, on, columns))
        .children((!away.is_empty()).then(|| hidden(s, on, columns, &away).mt(18.)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use waja_protocol::AgentSettings;

    #[test]
    fn those_of_the_table_are_as_waja_has_them() {
        macro_rules! files {
            ($($id:literal),*) => {
                [$(($id, include_str!(concat!("../../../../../assets/agents/", $id, "/agent.json")))),*]
            };
        }
        let files = files!["analyst", "lead", "reviewer", "developer", "researcher", "designer"];
        for (((id, name, (face, color)), job), (own, file)) in PEOPLE.into_iter().zip(JOBS).zip(files) {
            let settings = AgentSettings::checked(&serde_json::from_str(file).unwrap()).unwrap();
            assert_eq!((id, name), (own, settings.name.as_str()));
            assert_eq!(job, (own, settings.job.as_str()));
            assert_eq!((face, color), (&*settings.look.face, &*settings.look.color));
            for words in [name, &settings.job] {
                assert_ne!(Language::English.text(words), words, "it is told in English too");
            }
            assert_eq!(old(Language::English.text(name)), Some(id));
        }
    }

    #[test]
    fn those_of_the_marketplace_are_as_waja_has_them() {
        let list = include_str!("../../../../../assets/library/index.json");
        let list: serde_json::Value = serde_json::from_str(list).unwrap();
        let list = list["agents"].as_array().unwrap();
        assert_eq!(list.len(), MARKET.len());
        for ((name, job), one) in MARKET.into_iter().zip(list) {
            for (own, field) in [(name, "title"), (job, "says")] {
                assert_eq!(own, one[field]["th"]);
                assert_eq!(Language::English.text(own), one[field]["en"]);
            }
        }
    }
}
