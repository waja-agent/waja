//! The page of one agent: how it is set up, what it remembers and the last chats with it. What can be
//! changed is changed in the form, but for the notes, which are kept and dropped here.
use super::{
    MAKE,
    form::{Field, WAYS, broken, effort, instructions, title},
    job_of, leads, name_of, state,
};
use crate::{
    card,
    chat::Chat,
    look::{self, Ground},
    port::{AgentOrder, Incoming},
    shell::{Action, Event, Refusal},
    swarm::Status,
    views::{
        art,
        dashboard::accent,
        market,
        parts::{self, Kind, icons, lines, small, strong},
        picker, schedule, side,
        studio::{View, group},
        sure::Sure,
        window::Screen,
    },
    words,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    hash::{DefaultHasher, Hash, Hasher},
};

use rune::{Color, El, Icon, LiveRegion, ScrollSpec, Span, TextEdit, Tx, col, el, rich, row, text};
use rune_kit::{Menu, MenuItem, Placement, ScrollBar, TextInput};
use waja_protocol::{AgentDetail, AgentItem, AgentNote, Files, FromWaja, Runs};

const WIDEST: f32 = 900.;
/// From this width on the last chats stand beside what is set.
const TWO: f32 = 700.;
const APART: f32 = 36.;
/// From this width on the buttons stand beside the name.
const BESIDE: f32 = 540.;
/// Before the words of a row: its edge, its icon, and the gap behind that.
const EDGE: f32 = 5.;
const INSET: f32 = EDGE + 16. + 13.;
/// So many chats are shown.
const LAST: usize = 5;

const MENU: &str = "agent-menu";
/// The button that gets the keyboard when the page opens.
const FIRST: &str = "edit-agent";
const MEMORY: &str = "agent-memory-row";
const REMEMBER: &str = "agent-remember";

/// What the user does on the page of an agent. It waits while the form or something else is shown, and what
/// they typed also while the page of another agent is.
#[derive(Default)]
pub(in crate::views) struct Page {
    /// The agent that it is about.
    id: String,
    /// Whether its memory is unfolded.
    memory: bool,
    menu: bool,
    /// What the agent is to remember.
    memo: Memo,
    /// The same for the agents whose pages were open before, as far as something is left there.
    others: BTreeMap<String, Memo>,
    /// Why the last order was not done.
    why: Option<String>,
    /// The keys of the notes that were written anew after the user could read them.
    changed: BTreeSet<String>,
    /// The apps that the packages of agents asked for, by the agent, until the user puts them away.
    pub(in crate::views) wants: BTreeMap<String, Vec<String>>,
}

/// What the user writes for the memory of an agent.
#[derive(Default)]
struct Memo {
    typed: TextEdit,
    /// The same, once it is on its way.
    sent: Option<String>,
}

impl Page {
    /// For a picture of the window: with its memory unfolded.
    pub(in crate::views) fn unfolded() -> Page {
        Page {
            memory: true,
            ..Page::default()
        }
    }

    /// For a picture of the window: its package asked for these apps.
    pub(in crate::views) fn wants(agent: &str, apps: &[&str]) -> Page {
        let apps = apps.iter().map(ToString::to_string).collect();
        Page {
            wants: [(agent.to_owned(), apps)].into(),
            ..Page::default()
        }
    }

    /// The same, after the note with this `key` was written anew.
    pub(in crate::views) fn changed(key: &str) -> Page {
        Page {
            changed: [key.into()].into(),
            ..Page::unfolded()
        }
    }
}

/// What the menu does at once or after a question.
const ORDERS: [AgentOrder; 4] = [
    AgentOrder::Delete,
    AgentOrder::Reset,
    AgentOrder::Hide,
    AgentOrder::Show,
];

impl Screen {
    /// Shows the page of an agent, and asks for what is new of it. Whoever comes `by_keys` needs a place
    /// for the keyboard there.
    pub(in crate::views) fn open_agent(&mut self, id: &str, by_keys: bool, tx: &mut Tx) {
        if self.shell.agent(id).is_none() {
            return self.visit(View::Agents, tx);
        }
        self.visit(View::Agent, tx);
        if self.studio.page != Some(View::Agent) {
            return; // the form asks first
        }
        let page = &mut self.studio.about;
        if page.id != id {
            let was = std::mem::replace(&mut page.id, id.into());
            let left = std::mem::replace(&mut page.memo, page.others.remove(id).unwrap_or_default());
            if !left.typed.text.is_empty() {
                page.others.insert(was, left);
            }
            page.memory = !page.memo.typed.text.is_empty(); // so that it is seen
        }
        page.menu = false;
        page.why = None;
        page.changed.clear();
        self.studio.agent = Some(id.into());
        self.act(Action::LoadAgent { id: id.into() }, tx);
        self.act(Action::LoadSchedules, tx);
        if by_keys {
            tx.focus_when_shown(FIRST, true);
        }
    }

    /// Why something that was asked for on the page was not done.
    pub(in crate::views) fn agent_page_says(&mut self, why: Option<String>) {
        self.studio.about.why = why;
    }

    /// The agent whose page is open, also while the settings are over it.
    fn page_agent(&self) -> Option<&AgentItem> {
        self.shell.agent(self.studio.agent.as_deref()?)
    }

    /// What the agent is called whose page is open.
    pub(in crate::views) fn agent_of_page(&self) -> Option<String> {
        self.page_agent().map(|agent| name_of(self, agent).to_owned())
    }

    /// The agent whose page is open, when this ends a turn in which it may have written a note: one of its
    /// own chats, or of one with it in a team.
    pub(in crate::views) fn ends_work_of_page(&self, event: &Event) -> Option<String> {
        let Event::Incoming {
            slot,
            what: Incoming::Gone { .. } | Incoming::Message(FromWaja::Done {} | FromWaja::Error { .. }),
        } = event
        else {
            return None;
        };
        let id = self
            .studio
            .agent
            .as_ref()
            .filter(|_| self.studio.page == Some(View::Agent))?;
        let chat = self.shell.chat(*slot)?;
        let part = chat.agent.as_ref() == Some(id) || chat.workers_of(id).next().is_some();
        part.then(|| id.clone())
    }

    /// The notes that can be read on the open page, and whose they are.
    pub(in crate::views) fn notes_of_page(&self) -> Option<(String, Vec<AgentNote>)> {
        let shows = self.studio.page == Some(View::Agent) && self.studio.about.memory;
        let id = self.studio.agent.as_ref().filter(|_| shows)?;
        Some((id.clone(), self.shell.agent_detail(id)?.notes.clone()))
    }

    /// Tells of the notes that say something else now than when they were `read`. The agent may write one
    /// anew at any time, and the user must not decide about words that came in the place of others.
    fn tells_of_new_words(&mut self, read: Option<(String, Vec<AgentNote>)>, tx: &mut Tx) {
        let (Some((whose, read)), Some((id, notes))) = (read, self.notes_of_page()) else {
            return;
        };
        if whose != id {
            return;
        }
        let now = |old: &AgentNote| {
            let same = |note: &&AgentNote| (&note.key, note.waiting) == (&old.key, old.waiting);
            notes.iter().find(same)
        };
        // one that waited and is kept now stood there as well
        let seen = |note: &AgentNote| {
            read.iter()
                .any(|old| (&old.key, &old.value) == (&note.key, &note.value))
        };
        let gone: Vec<&AgentNote> = read
            .iter()
            .filter(|old| now(old).is_some_and(|note| !seen(note)))
            .collect();
        let mut news = false;
        for old in &gone {
            news |= self.studio.about.changed.insert(old.key.clone());
        }
        if news {
            let lang = self.shell.settings().language;
            tx.announce(lang.text(CHANGED), LiveRegion::Assertive);
        }
        let buttons = gone
            .iter()
            .flat_map(|old| [true, false].map(|keeps| button_of(old, keeps)));
        let held = tx.focused().map(str::to_owned);
        if held.is_some_and(|held| buttons.into_iter().any(|key| key == held)) {
            tx.focus_when_shown(MEMORY, tx.by_keys());
        }
    }

    /// Something has happened, before which the agent whose page is open was called `was`, and its notes were
    /// those that the user has `read`.
    pub(in crate::views) fn agent_page_goes_on(
        &mut self,
        was: Option<String>,
        read: Option<(String, Vec<AgentNote>)>,
        tx: &mut Tx,
    ) {
        self.memos_are_sent();
        self.tells_of_new_words(read, tx);
        let lang = self.shell.settings().language;
        if self.studio.page == Some(View::Agent)
            && let Some(id) = &self.studio.agent
            && self.shell.agent(id).is_none()
        {
            // back to the list, which has just been told
            (self.studio.page, self.studio.agent, self.studio.gone) = (Some(View::Agents), None, was);
            if let Some(name) = &self.studio.gone
                && self.shell.page() == crate::shell::Page::Chat
            {
                tx.announce(lang.is_gone(name), LiveRegion::Polite);
                if tx.focused().is_some() {
                    tx.focus_when_shown(MAKE, tx.by_keys());
                }
            }
        }
        let open = match self.studio.page {
            Some(View::Agent) if self.studio.agent.is_some() => self.studio.agent.clone(),
            Some(View::Agents) if self.studio.form.is_none() => None,
            _ => return, // it is told once the user comes to one of these pages
        };
        let Some(Refusal { agent, what, why }) = self.shell.take_agent_refusal() else {
            return;
        };
        let note = match what {
            Some(AgentOrder::Keep(note) | AgentOrder::Forget(note)) if why.starts_with(IS_ANOTHER) => Some(note.key),
            _ => None,
        };
        let why = if note.is_some() { CHANGED } else { &why };
        let why = parts::honest(lang.text(why));
        let about_it = open.is_some() && open == agent;
        let why = match agent.filter(|_| !about_it) {
            Some(id) => format!("{}: {why}", self.agent_called(&id)),
            None => why,
        };
        tx.announce(why.clone(), LiveRegion::Assertive);
        let page = &mut self.studio.about;
        if open.is_none() {
            self.studio.refused = Some(why);
        } else if let Some(key) = note.filter(|_| about_it) {
            page.changed.insert(key);
            page.memory = true;
        } else {
            page.why = Some(why);
        }
    }

    /// Empties the fields for what the agents are to remember, once they do. What was refused stays there.
    fn memos_are_sent(&mut self) {
        let (page, shell) = (&mut self.studio.about, &self.shell);
        let own = std::iter::once((&page.id, &mut page.memo));
        for (id, memo) in own.chain(&mut page.others) {
            let Some(what) = memo.sent.clone().map(AgentOrder::Remember) else {
                continue;
            };
            if shell.orders_agent(id, &what) {
                continue;
            }
            memo.sent = None;
            let refused =
                |refusal: &Refusal| refusal.agent.as_ref() == Some(id) && refusal.what.as_ref() == Some(&what);
            if !shell.agent_refusal().is_some_and(refused) {
                memo.typed = TextEdit::default();
            }
        }
        page.others.retain(|_, memo| !memo.typed.text.is_empty());
    }

    /// Gives an order for the agent whose page is open, once.
    fn orders_agent_now(&mut self, what: AgentOrder, tx: &mut Tx) {
        let Some(id) = self.page_agent().map(|agent| agent.id.clone()) else {
            return;
        };
        self.studio.about.menu = false;
        if self.shell.orders_agent(&id, &what) {
            return;
        }
        self.studio.about.why = None;
        if let AgentOrder::Keep(note) | AgentOrder::Forget(note) = &what {
            let there = self.shell.agent_detail(&id).map_or(&[][..], |detail| &detail.notes);
            let is_there = |key: &String| there.iter().any(|note| note.key == *key);
            // the others are still to be read
            self.studio
                .about
                .changed
                .retain(|key| *key != note.key && is_there(key));
        }
        self.act(Action::OrderAgent { id, what }, tx);
    }

    /// The same for a note, which goes from its place then, and its buttons with it.
    fn orders_note(&mut self, what: AgentOrder, tx: &mut Tx) {
        self.orders_agent_now(what, tx);
        if tx.by_keys() {
            tx.focus_when_shown(MEMORY, true);
        }
    }

    fn remembers_typed(&mut self, tx: &mut Tx) {
        let memo = &mut self.studio.about.memo;
        memo.typed.finish_composition();
        let text = memo.typed.text.trim().to_owned();
        if text.is_empty() || memo.sent.is_some() {
            return;
        }
        memo.sent = Some(text.clone());
        self.orders_agent_now(AgentOrder::Remember(text), tx);
    }

    fn is_ordered(&self, id: &str) -> bool {
        ORDERS.iter().any(|what| self.shell.orders_agent(id, what))
    }

    fn opens_agent_menu(&mut self) {
        let busy = self.page_agent().is_none_or(|agent| self.is_ordered(&agent.id));
        self.studio.about.menu = !busy;
    }

    /// The numbers that are told before an agent is deleted are those of now.
    fn asks_to_delete_agent(&mut self, id: String, tx: &mut Tx) {
        self.studio.about.menu = false;
        self.sure = Some(Sure::DeleteAgent { id: id.clone() });
        self.act(Action::LoadAgent { id }, tx);
    }

    /// What an agent is called, in the language of the user.
    pub(in crate::views) fn agent_called(&self, id: &str) -> String {
        self.shell.agent(id).map_or(id, |agent| name_of(self, agent)).to_owned()
    }

    /// The user is sure.
    pub(in crate::views) fn does_to_agent(&mut self, id: String, what: AgentOrder, tx: &mut Tx) {
        self.studio.about.why = None;
        self.act(Action::OrderAgent { id, what }, tx);
    }
}

/// The page. `wide` is the room between its two sides, which are `pad` wide each.
pub(in crate::views) fn agent(s: &Screen, on: &Ground, (wide, pad): (f32, f32)) -> Option<El> {
    let agent = s.page_agent()?;
    let detail = s.shell.agent_detail(&agent.id);
    let wide = wide.min(WIDEST);
    let two = wide >= TWO;
    let left = if two { wide - APART - beside(wide) } else { wide };
    let first = match &agent.broken {
        Some(why) => broken(on, why, false).mb(0.),
        None => settings(s, on, agent, detail, left),
    };
    let last = last(s, on, &agent.id);
    let place = detail.map(|detail| place(s, on, detail));
    let scheduled = schedule::of_agent(s, on, &agent.id, agent.broken.is_some());
    let body = if two {
        row()
            .w_full()
            .gap(APART)
            .items_start()
            .child(
                col()
                    .grow(1.)
                    .w(0.)
                    .gap(28.)
                    .child(first)
                    .children(scheduled)
                    .children(place),
            )
            .child(last.w(beside(wide)))
    } else {
        col()
            .w_full()
            .gap(28.)
            .child(first)
            .children(scheduled)
            .child(last)
            .children(place)
    };
    let body = col()
        .w_full()
        .max_w(WIDEST)
        .child(head(s, on, agent, wide))
        .children(market::asked(s, on, agent).map(|asked| asked.mt(22.)))
        .child(body.mt(26.));
    // without the menu at the side nothing else leads back to the list
    let back = s.narrow.get().then(|| {
        parts::button(on, Kind::Plain, on.lang.text("กลับ"))
            .ghost()
            .round(&icons::BACK)
            .on_press(|s: &mut Screen, tx: &mut Tx| s.visit(View::Agents, tx))
            .build()
    });
    let page = col()
        .w_full()
        .h_full()
        .child(
            row()
                .w_full()
                .h(48.)
                .px(pad - 6.)
                .items_center()
                .window_drag()
                .children(back),
        )
        .child(
            col()
                .key("agent-page")
                .w_full()
                .grow(1.)
                .min_h(0.)
                .px(pad)
                .pb(32.)
                .items_center()
                .scroll(ScrollSpec::default())
                .drawn_rect_into(&s.view)
                .child(body)
                .scroll_bar_styled(on.bar()),
        )
        .children(why(s, on, pad));
    Some(page)
}

fn beside(wide: f32) -> f32 {
    (wide * 0.367).clamp(240., 330.)
}

// ---- who it is ----

/// A word about it, beside its name.
fn mark(on: &Ground, word: El) -> El {
    row()
        .h(20.)
        .px(8.)
        .items_center()
        .radius(10.)
        .fill(on.said())
        .child(word)
}

fn head(s: &Screen, on: &Ground, agent: &AgentItem, wide: f32) -> El {
    let lang = on.lang;
    let is_beside = wide >= BESIDE;
    let face = if is_beside { 76. } else { 60. };
    let job = job_of(s, agent);
    let hidden = agent
        .hidden
        .then(|| mark(on, text(lang.text("ซ่อนอยู่")).font(look::META).color(on.mute)));
    // as high as it takes to stand apart from the job, below a name that leaves no room beside it
    let marks = row()
        .h(28.)
        .gap(6.)
        .items_center()
        .child(mark(on, state(s, on, agent)))
        .children(hidden);
    let name = row()
        .w_full()
        .flex_wrap()
        .gap(8.)
        .items_center()
        .child(
            text(name_of(s, agent))
                .font(look::TITLE)
                .color(on.ink)
                .role("heading")
                .wrap()
                .max_w_full(),
        )
        .child(marks);
    // all of it is in the middle of the face, until the words are higher than that
    let who = row()
        .gap(18.)
        .items_start()
        .child(art::agent(s, &agent.id, &agent.settings.look, face))
        .child(
            col()
                .grow(1.)
                .w(0.)
                .min_h(face)
                .justify_center()
                .child(name)
                .children((!job.is_empty()).then(|| lines(job, on.mute))),
        );
    let buttons = buttons(s, on, agent);
    if is_beside {
        row()
            .w_full()
            .gap(20.)
            .items_start()
            .child(who.grow(1.).w(0.))
            .child(buttons.h(face).gap(18.))
    } else {
        col().w_full().gap(16.).child(who.w_full()).child(buttons.gap(10.))
    }
}

fn buttons(s: &Screen, on: &Ground, agent: &AgentItem) -> El {
    let lang = on.lang;
    let goes = s.shell.orders_agent(&agent.id, &AgentOrder::Delete);
    let more = parts::button(on, Kind::Plain, lang.text("ตัวเลือกเอเจนต์"))
        .small()
        .round(&icons::MORE)
        .on_press(|s: &mut Screen| s.opens_agent_menu())
        .build()
        .radius(look::radius::CONTROL);
    let more = if s.is_ordered(&agent.id) {
        more.opacity(0.6)
    } else {
        more
    };
    let more = Menu::new(MENU)
        .open(s.studio.about.menu)
        .trigger(more)
        .build_trigger(&on.kit);
    let id = agent.id.clone();
    let edit = parts::button(on, Kind::Plain, lang.text(super::EDIT))
        .small()
        .icon(&icons::RENAME)
        .off(goes)
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.edit_agent(&id, None, tx))
        .build()
        .key(FIRST);
    let id = agent.id.clone();
    let chat = agent.broken.is_none().then(|| {
        parts::button(on, Kind::First, lang.text(words::CHAT))
            .small()
            .icon(&icons::CHAT)
            .off(goes)
            .on_press(move |s: &mut Screen, tx: &mut Tx| {
                super::begins(s, Action::NewAgentChat { agent: id.clone() }, tx);
            })
            .build()
            .label(format!("{} · {}", lang.text(words::CHAT), name_of(s, agent)))
    });
    row().items_center().child(more).child(edit).children(chat)
}

/// The menu of the page. A broken agent can only be repaired in the form, or go.
pub(in crate::views) fn overlay(s: &Screen, on: &Ground, over: &mut Vec<El>) {
    let Some(agent) = s.page_agent().filter(|_| s.studio.about.menu) else {
        return;
    };
    let lang = on.lang;
    let item = |name: &'static str, icon| MenuItem::new(lang.text(name)).lead(parts::icon(icon, on.ink));
    let mut menu = Menu::new(MENU)
        .open(true)
        .label(lang.text("ตัวเลือกเอเจนต์"))
        .placement(if s.narrow.get() {
            Placement::BottomStart
        } else {
            Placement::BottomEnd
        })
        .min_width(180.)
        .on_close(|s: &mut Screen| s.studio.about.menu = false);
    if agent.broken.is_none() {
        let id = agent.id.clone();
        let (name, icon, order) = if agent.hidden {
            ("แสดง", &icons::EYE, AgentOrder::Show)
        } else {
            ("ซ่อน", &icons::EYE_OFF, AgentOrder::Hide)
        };
        menu = menu
            .item(
                item("ทำสำเนา", &icons::COPY).on_select_tx(move |s: &mut Screen, tx: &mut Tx| {
                    s.studio.about.menu = false;
                    s.begin_agent(Some(&id), tx);
                }),
            )
            .item(
                item(name, icon).on_select_tx(move |s: &mut Screen, tx: &mut Tx| s.orders_agent_now(order.clone(), tx)),
            );
    }
    if agent.edited {
        let id = agent.id.clone();
        menu = menu.item(item("คืนค่าเดิม", &icons::AGAIN).on_select(move |s: &mut Screen| {
            s.studio.about.menu = false;
            s.sure = Some(Sure::ResetAgent { id: id.clone() });
        }));
    }
    if !agent.builtin {
        let id = agent.id.clone();
        if agent.broken.is_none() {
            menu = menu.separator();
        }
        menu = menu.item(
            MenuItem::new(lang.text("ลบเอเจนต์"))
                .lead(parts::icon(&icons::DELETE, on.bad))
                .danger(true)
                .on_select_tx(move |s: &mut Screen, tx: &mut Tx| s.asks_to_delete_agent(id.clone(), tx)),
        );
    }
    menu.build_overlay(&on.kit, over);
}

// ---- how it is set up ----

fn rule(on: &Ground) -> El {
    el().w_full().h(1.).fill(on.line)
}

/// One thing that is set and its value. It is pressed as a whole.
fn setting(on: &Ground, wide: f32, icon: &'static Icon, name: &'static str, value: &str, whole: bool) -> El {
    let words = small(value.to_owned(), on.mute).a11y_hidden(); // the name of the button tells it
    let says = [name, value].into_iter().filter(|says| !says.is_empty());
    let words = if whole { words.wrap() } else { words.truncate() };
    row()
        .role("button")
        .label(says.collect::<Vec<_>>().join(" · "))
        .focusable(true)
        .tab_always(true)
        .w_full()
        .min_h(52.)
        .px(EDGE)
        .py(8.)
        .gap(13.)
        .items_center()
        .radius(look::radius::CONTROL)
        .hover_fill(on.touched(on.paper))
        .press_fill(on.pressed(on.paper))
        .child(rune::icon(icon, 16.).color(on.mute).a11y_hidden())
        .child(
            row()
                .grow(1.)
                .w(0.)
                .gap(8.)
                .items_center()
                .child(strong(name, on.ink).w(if wide >= 480. { 116. } else { 76. }))
                .child(words.grow(1.).w(0.)),
        )
}

/// The first line in which something stands, as far as a row can show it.
fn beginning(text: &str) -> String {
    let mut all = text.lines().map(str::trim);
    let line = all.find(|line| !line.is_empty()).unwrap_or_default();
    parts::honest(&line.chars().take(200).collect::<String>())
}

fn settings(s: &Screen, on: &Ground, agent: &AgentItem, detail: Option<&AgentDetail>, wide: f32) -> El {
    let lang = on.lang;
    let set = &agent.settings;
    let told = detail.map(|detail| beginning(&detail.instructions));
    let told = match told.as_deref() {
        Some("") => lang.text("ยังไม่ได้เขียน"),
        told => told.unwrap_or_default(),
    };
    let model = if set.model.id.is_empty() {
        lang.text("ค่าหลักของ Waja")
    } else {
        picker::name(&set.model.id)
    };
    let model = match set.model.effort.as_str() {
        "" => model.to_owned(),
        code => format!("{model} · {}", effort(code)),
    };
    let skills = match set.skills.as_deref() {
        None => lang.text("ทุกทักษะ").to_owned(),
        Some([]) => lang.text("ไม่มีทักษะ").to_owned(),
        Some(some) => some.iter().map(|name| title(s, name)).collect::<Vec<_>>().join(" · "),
    };
    let known = |id: &String| {
        s.shell
            .app(id)
            .map_or(id.clone(), |app| parts::honest(market::title(lang, app)))
    };
    let apps: Vec<String> = set.apps.keys().map(known).collect();
    let apps = if apps.is_empty() {
        lang.text("ไม่มีแอป").to_owned()
    } else {
        apps.join(" · ")
    };
    let files = lang.text(match set.files {
        Files::Edit => "แก้ไฟล์และรันคำสั่งได้",
        Files::Read => "อ่านอย่างเดียว",
    });
    let way = WAYS.iter().find(|(way, _)| *way == set.approve);
    let way = lang.text(way.map_or("", |(_, name)| name));
    let rows = [
        (Field::Instructions, &icons::RENAME, instructions(lang), told),
        match set.runs {
            Runs::Waja => (Field::Model, &icons::CHIP, lang.text(words::MODEL), &*model),
            Runs::Claude => (Field::Runs, &icons::CHIP, lang.text("ทำงานด้วย"), "Claude Code"),
        },
        (Field::Skills, &icons::SKILLS, lang.text("ทักษะ"), &*skills),
        (Field::Apps, &icons::MARKET, lang.text("แอป"), &*apps),
        (Field::Files, &icons::FOLDER, lang.text("ไฟล์"), files),
        (Field::Approve, &icons::SHIELD, lang.text("การอนุมัติ"), way),
    ];
    let rows = rows.into_iter().flat_map(|(field, icon, name, value)| {
        let id = agent.id.clone();
        let whole = field != Field::Instructions;
        let row = setting(on, wide, icon, name, value, whole)
            .key(format!("row-{field:?}"))
            .on_press(move |s: &mut Screen, tx: &mut Tx| s.edit_agent(&id, Some(field), tx))
            .child(leads(on));
        [row, rule(on)]
    });
    let open = s.studio.about.memory;
    col()
        .w_full()
        .child(group(on, lang.text("ตั้งไว้แบบนี้")).mb(6.))
        .children(rows)
        .child(memory(on, agent, detail, wide, open))
        .children(open.then(|| {
            notes(s, on, agent, detail)
                .pl(if wide >= 480. { INSET } else { EDGE })
                .pr(EDGE)
        }))
}

// ---- what it remembers ----

fn memory(on: &Ground, agent: &AgentItem, detail: Option<&AgentDetail>, wide: f32, open: bool) -> El {
    let lang = on.lang;
    let on_it = agent.settings.memory;
    let many = |waiting| detail.map(|detail| detail.notes.iter().filter(|note| note.waiting == waiting).count());
    let (kept, waits) = (many(false), many(true).map_or(agent.waiting, |many| many as u64));
    let value = match kept {
        _ if !on_it => lang.text("ปิดอยู่").to_owned(),
        None => String::new(),
        Some(0) => lang.text("ยังไม่มี").to_owned(),
        Some(kept) => lang.kept_notes(kept),
    };
    let waits = (waits > 0).then(|| lang.waiting_notes(waits));
    let name = lang.text("ความจำ");
    let says = [name, value.as_str()].into_iter().chain(waits.as_deref());
    let says: Vec<&str> = says.filter(|says| !says.is_empty()).collect();
    let arrow = if open { &icons::UNFOLDED } else { &icons::FOLD };
    setting(on, wide, &icons::BOOKMARK, name, &value, true)
        .key(MEMORY)
        .label(says.join(" · "))
        .expanded(open)
        .on_press(|s: &mut Screen| s.studio.about.memory = !s.studio.about.memory)
        .children(waits.map(|waits| {
            row()
                .h(20.)
                .px(8.)
                .items_center()
                .radius(10.)
                .fill(look::toward(on.paper, on.wait, 0.14))
                .a11y_hidden()
                .child(text(waits).font(look::TAG).color(accent(on, Status::Approval)))
        }))
        .child(rune::icon(arrow, 14.).color(on.icon_mute()).a11y_hidden())
}

/// The key of the button that keeps a note, or of the one that drops it. Another one takes its place when
/// the note says something else.
pub(in crate::views) fn button_of(note: &AgentNote, keeps: bool) -> String {
    let mut hash = DefaultHasher::new();
    (&note.key, &note.value, note.waiting).hash(&mut hash);
    format!("note-{keeps}-{:x}", hash.finish())
}

/// A button for a note, with the note in its name. It stands on `ground`, and only the one that keeps the
/// note has a fill of its own there. It takes no press that was meant for what stood there before.
fn for_note(s: &Screen, on: &Ground, id: &str, name: &'static str, ground: Color, note: &AgentNote) -> El {
    let keeps = name == KEEP;
    let what = if keeps { AgentOrder::Keep } else { AgentOrder::Forget };
    let what = what(note.clone());
    let busy = s.shell.orders_agent(id, &what);
    let key = button_of(note, keeps);
    let name = on.lang.text(name);
    let button = parts::button(on, Kind::Plain, name);
    let short: String = note.value.chars().take(80).collect();
    let button = if keeps { button.low() } else { button.ghost() };
    let pressed = key.clone();
    let button = button
        .on_press(move |s: &mut Screen, tx: &mut Tx| {
            if s.is_meant(&pressed, tx) {
                s.orders_note(what.clone(), tx);
            }
        })
        .build()
        .label(format!("{name} · {}", parts::honest(&short)));
    let button = if keeps {
        button
    } else {
        button
            .fill(ground)
            .hover_fill(on.touched(ground))
            .press_fill(on.pressed(ground))
    };
    let button = if busy { button.opacity(0.6) } else { button };
    s.careful(button, &key, Some(&s.view))
}

const KEEP: &str = "จำไว้";
/// So `waja` begins to say that a note is not the one that was shown.
pub(in crate::views) const IS_ANOTHER: &str = "The note was changed since it was read";
pub(in crate::views) const CHANGED: &str = "ข้อนี้เปลี่ยนไปแล้ว อ่านใหม่ก่อนเลือก";

/// That the user has decided about another note than the one that is there now.
fn is_another(on: &Ground) -> El {
    text(on.lang.text(CHANGED))
        .key("changed")
        .font(look::META)
        .color(on.bad)
        .wrap()
        .w_full()
}

fn notes(s: &Screen, on: &Ground, agent: &AgentItem, detail: Option<&AgentDetail>) -> El {
    let lang = on.lang;
    let Some(detail) = detail else {
        return lines(lang.text("กำลังโหลดความจำ"), on.mute).role("status");
    };
    let (waits, kept): (Vec<_>, Vec<_>) = detail.notes.iter().partition(|note| note.waiting);
    let off = (!agent.settings.memory).then(|| lines(lang.text("เอเจนต์นี้ไม่อ่านและไม่จดความจำ เปิดได้เมื่อกดแก้ไข"), on.mute));
    let nothing = (detail.notes.is_empty() && off.is_none())
        .then(|| lines(lang.text("ยังไม่มีข้อที่จำไว้ ข้อที่เอเจนต์จดเองจะรอคุณยืนยันที่นี่"), on.mute));
    // at the one that waits, which is decided about first, and here when there is none any more
    let changed = &s.studio.about.changed;
    let went = |key: &String| detail.notes.iter().all(|note| note.key != *key);
    let went = changed.iter().any(went).then(|| is_another(on));
    let head = |name: &'static str, ink| {
        text(lang.text(name))
            .font(look::strong(look::META))
            .color(ink)
            .role("heading")
    };
    let waiting = waits
        .iter()
        .map(|note| waiting(s, on, agent, note, is_there(&kept, note)));
    let many = kept.len();
    let all_kept = kept.iter().enumerate().flat_map(|(n, note)| {
        let line = (n + 1 < many).then(|| rule(on));
        let button = if is_there(&waits, note) {
            // it would drop the one that waits
            text(lang.text("มีข้อใหม่รออยู่")).font(look::META).color(on.mute).pr(8.)
        } else {
            for_note(s, on, &agent.id, "ลืม", on.paper, note)
        };
        let another = changed.contains(&note.key) && !is_there(&waits, note);
        let row = row()
            .key(format!("kept-{}", note.key))
            .w_full()
            .py(6.)
            .gap(12.)
            .items_center()
            .child(
                col()
                    .grow(1.)
                    .w(0.)
                    .gap(4.)
                    .child(parts::told(on, format!("kept-text-{}", note.key), &note.value, false))
                    .children(another.then(|| is_another(on))),
            )
            .child(button);
        [Some(row), line].into_iter().flatten()
    });
    let part = |name, ink, all: Vec<El>, gap| {
        (!all.is_empty()).then(|| {
            col()
                .w_full()
                .gap(6.)
                .child(head(name, ink))
                .child(col().w_full().gap(gap).children(all))
        })
    };
    col()
        .key("notes")
        .w_full()
        .pt(4.)
        .gap(14.)
        .children(off)
        .children(went)
        .children(nothing)
        .children(part("รอคุณยืนยัน", accent(on, Status::Approval), waiting.collect(), 8.))
        .children(part("จำไว้แล้ว", on.mute, all_kept.collect(), 0.))
        .children(agent.settings.memory.then(|| remember(s, on)))
}

fn is_there(notes: &[&AgentNote], note: &AgentNote) -> bool {
    notes.iter().any(|other| other.key == note.key)
}

/// A note that the agent wrote. It is shown whole and as it is, with the key that would go into the prompt
/// with it.
fn waiting(s: &Screen, on: &Ground, agent: &AgentItem, note: &AgentNote, replaces: bool) -> El {
    let replaces = replaces.then(|| {
        text(on.lang.text("มาแทนข้อที่จำไว้"))
            .font(look::META)
            .color(on.ink)
            .wrap()
            .w_full()
    });
    let another = s.studio.about.changed.contains(&note.key);
    let key = parts::told(on, format!("key-{}", note.key), &note.key, true)
        .font(look::META.mono())
        .color(on.mute);
    let fill = look::toward(on.paper, on.field, 0.45);
    col()
        .key(format!("waits-{}", note.key))
        .w_full()
        .px(14.)
        .py(10.)
        .gap(8.)
        .radius(look::radius::FIELD)
        .fill(fill)
        .border(1., on.line)
        .child(parts::told(on, format!("waits-text-{}", note.key), &note.value, false))
        .children(another.then(|| is_another(on)))
        .child(
            row()
                .w_full()
                .gap(8.)
                .items_center()
                .child(col().grow(1.).w(0.).children(replaces).child(key))
                .child(for_note(s, on, &agent.id, "ไม่จำ", fill, note))
                .child(for_note(s, on, &agent.id, KEEP, fill, note)),
        )
}

/// What the user writes is kept at once.
fn remember(s: &Screen, on: &Ground) -> El {
    let lang = on.lang;
    let memo = &s.studio.about.memo;
    let busy = memo.sent.is_some();
    let name = lang.text("เพิ่มสิ่งที่ให้จำ");
    let input = TextInput::new(&memo.typed)
        .height(36.)
        .label(name)
        .placeholder(name)
        .read_only(busy)
        .width(None)
        .on_edit(|s: &mut Screen| &mut s.studio.about.memo.typed)
        .on_submit(|s: &mut Screen, tx: &mut Tx| s.remembers_typed(tx));
    let add = parts::button(on, Kind::Plain, lang.text("เพิ่มข้อนี้"))
        .small()
        .on_press(|s: &mut Screen, tx: &mut Tx| s.remembers_typed(tx))
        .build();
    row()
        .w_full()
        .gap(8.)
        .items_center()
        .child(parts::field(on, input).key(REMEMBER).grow(1.).w(0.))
        .child(if busy { add.opacity(0.6) } else { add })
}

// ---- the last chats with it ----

/// What a chat does that is worth a word.
fn does(on: &Ground, chat: &Chat) -> Option<(&'static str, Color)> {
    if card::waits(chat) {
        Some((words::NEEDS_YOU, accent(on, Status::Approval)))
    } else if chat.works() {
        Some((words::WORKS, accent(on, Status::Active)))
    } else {
        None
    }
}

/// A chat of the agent. It is pressed as a whole.
fn talk(s: &Screen, on: &Ground, title: &str, cwd: &str, chat: Option<&Chat>) -> El {
    let does = chat.and_then(|chat| does(on, chat));
    let does = does.map(|(says, ink)| (on.lang.text(says), ink));
    let label = does.map_or_else(|| title.to_owned(), |(says, _)| format!("{title} · {says}"));
    let place = parts::honest(side::project_name(s, on, cwd));
    row()
        .role("button")
        .label(label)
        .description(place.clone())
        .focusable(true)
        .tab_always(true)
        .w_full()
        .px(10.)
        .py(8.)
        .gap(10.)
        .items_start()
        .radius(look::radius::CONTROL)
        .hover_fill(on.touched(on.paper))
        .press_fill(on.pressed(on.paper))
        .child(
            col()
                .grow(1.)
                .w(0.)
                .child(strong(title, on.ink).truncate().w_full())
                .child(
                    text(place)
                        .font(look::META)
                        .color(on.mute)
                        .truncate()
                        .w_full()
                        .a11y_hidden(),
                ),
        )
        .children(does.map(|(says, ink)| text(says).font(look::META).color(ink).mt(1.).a11y_hidden()))
}

fn last(s: &Screen, on: &Ground, id: &str) -> El {
    let lang = on.lang;
    let own = |agent: &Option<String>| agent.as_deref() == Some(id);
    // those that `waja` does not know yet are newer than all others
    let new = s.shell.unlisted().into_iter().filter(|chat| own(&chat.agent));
    let new = new.map(|chat| {
        let slot = chat.slot;
        talk(s, on, &card::title(lang, chat), &chat.cwd, Some(chat))
            .key(format!("last-new-{slot}"))
            .on_press(move |s: &mut Screen, tx: &mut Tx| super::begins(s, Action::Show { slot }, tx))
    });
    let kept = s.shell.list().iter().filter(|item| own(&item.agent)).map(|item| {
        let chat = s.shell.chats().iter().find(|chat| chat.id.as_ref() == Some(&item.id));
        let title = match item.title.trim() {
            "" => lang.text(words::NEW_CHAT),
            title => title,
        };
        let id = item.id.clone();
        talk(s, on, title, &item.cwd, chat)
            .key(format!("last-{id}"))
            .on_press(move |s: &mut Screen, tx: &mut Tx| super::begins(s, Action::Pick { chat: id.clone() }, tx))
    });
    let rows: Vec<El> = new.chain(kept).take(LAST).collect();
    let nothing = rows.is_empty().then(|| lines(lang.text("ยังไม่มีแชท"), on.mute).mt(9.));
    let many = rows.len();
    let rows = rows.into_iter().enumerate().flat_map(|(n, row)| {
        let line = (n + 1 < many).then(|| rule(on));
        [Some(row), line].into_iter().flatten()
    });
    col()
        .w_full()
        .child(group(on, lang.text("งานล่าสุด")).mb(6.))
        .children(rows)
        .children(nothing)
}

// ---- below ----

/// Where its files are. One of Waja that was not changed has none there yet.
fn place(s: &Screen, on: &Ground, detail: &AgentDetail) -> El {
    let path = parts::honest(&card::tilde(&detail.folder, &s.home));
    let AgentItem { builtin, edited, .. } = detail.item;
    let (before, after) = on.lang.kept_in(builtin && !edited);
    let start = before.len();
    let spans = vec![Span::new(start, start + path.len()).mono()];
    row()
        .w_full()
        .gap(8.)
        .items_start()
        .child(rune::icon(&icons::FOLDER, 14.).color(on.mute).a11y_hidden().mt(2.))
        .child(
            rich(format!("{before}{path}{after}"), spans)
                .font(look::META)
                .color(on.mute)
                .wrap_anywhere()
                .selectable(true)
                .grow(1.)
                .w(0.),
        )
}

/// Why something was not done or not told, where it is seen wherever the page is scrolled to.
fn why(s: &Screen, on: &Ground, pad: f32) -> Option<El> {
    let lang = on.lang;
    let page = &s.studio.about;
    let unread = s.shell.no_agent().filter(|_| !s.shell.asks_agent());
    let why = page.why.clone().or_else(|| unread.map(parts::honest))?;
    let again = page.why.is_none().then(|| {
        let id = page.id.clone();
        parts::button(on, Kind::Plain, lang.text(words::AGAIN))
            .low()
            .on_press(move |s: &mut Screen, tx: &mut Tx| s.act(Action::LoadAgent { id: id.clone() }, tx))
            .build()
    });
    let line = row()
        .key("why")
        .w_full()
        .max_w(WIDEST)
        .py(14.)
        .gap(10.)
        .items_center()
        .child(parts::icon(&icons::WARNING, on.bad))
        .child(
            el().grow(1.)
                .w(0.)
                .max_h(84.)
                .scroll(ScrollSpec::default())
                .child(lines(why, on.ink).wrap_anywhere().selectable(true)),
        )
        .children(again);
    let foot = col()
        .w_full()
        .items_center()
        .child(rule(on))
        .child(col().w_full().px(pad).items_center().child(line));
    Some(foot)
}
