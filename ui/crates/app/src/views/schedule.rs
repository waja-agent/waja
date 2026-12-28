//! What chats send by themselves: the form in which that is set, the strip above the field of a chat, and the
//! part of the page of an agent.

use std::hash::{DefaultHasher, Hash, Hasher};

use rune::{Color, El, FocusGroupMove, LiveRegion, ScrollSpec, TextEdit, Tx, col, el, row, text};
use rune_kit::{Dialog, ScrollBar, TextArea, TextAreaMetrics, TextInput};
use waja_protocol::{Missed, RoomRoutine, ScheduleItem, addressed};

use super::agents;
use super::chat::folder_dialog;
use super::parts::{self, Kind, icons, lines, small, strong};
use super::permissions::mode_name;
use super::side::project_name;
use super::still;
use super::studio::group;
use super::window::Screen;
use crate::card::tilde;
use crate::language::Language;
use crate::look::{self, Ground};
use crate::port::{RoomEdit, RoomsIn, ScheduleOrder};
use crate::shell::{Action, Whose};
use crate::words;

const DIALOG: &str = "schedule";
/// So many bytes of a message `waja` takes.
const LENGTH: usize = 8192;
const DAY: u32 = 24 * 60;

/// The forms that the user has begun, one of which may be open, and the change that is on its way.
#[derive(Default)]
pub(super) struct Forms {
    open: bool,
    /// The last one is the one that was open last.
    all: Vec<Form>,
    /// Whose schedule changes, and whether a message is added.
    sent: Option<(Target, bool)>,
}

/// What a form is about.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Chat(String),
    Agent(String),
    Room(String),
}

struct Form {
    target: Target,
    /// The agents of the room that the message calls. None: what it says itself, or who answers there.
    to: Vec<String>,
    /// The folder of the chat that is made.
    cwd: String,
    text: TextEdit,
    kind: How,
    clock: TextEdit,
    count: TextEdit,
    unit: Unit,
    wrong: Option<(Field, &'static str)>,
    /// Why it was not kept.
    why: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum How {
    Daily,
    Every,
    Once,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Unit {
    Minutes,
    Hours,
    Days,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Text,
    Clock,
    Count,
}

impl Field {
    fn key(self) -> &'static str {
        match self {
            Field::Text => "schedule-text",
            Field::Clock => "schedule-clock",
            Field::Count => "schedule-count",
        }
    }
}

impl How {
    const ALL: [(How, &'static str, &'static str); 3] = [
        (How::Daily, "ทุกวัน", "daily"),
        (How::Every, "ทำซ้ำ", "every"),
        (How::Once, "ครั้งเดียว", "once"),
    ];
}

impl Unit {
    /// Its name, its letter, and how many minutes it has.
    const ALL: [(Unit, &'static str, &'static str, u32); 3] = [
        (Unit::Minutes, words::MINUTES, "m", 1),
        (Unit::Hours, "ชั่วโมง", "h", 60),
        (Unit::Days, "วัน", "d", DAY),
    ];
}

impl Form {
    fn new(target: Target, cwd: String) -> Form {
        Form {
            target,
            to: vec![],
            cwd,
            text: TextEdit::default(),
            kind: How::Daily,
            clock: TextEdit::new("09:00"),
            count: TextEdit::new("30"),
            unit: Unit::Minutes,
            wrong: None,
            why: None,
        }
    }

    fn edit(&mut self, field: Field) -> &mut TextEdit {
        match field {
            Field::Text => &mut self.text,
            Field::Clock => &mut self.clock,
            Field::Count => &mut self.count,
        }
    }

    /// What `waja` is to do, or what is wrong and where. `waja` looks at it again.
    fn order(&self) -> Result<ScheduleOrder, (Field, &'static str)> {
        let text = self.text.text.trim();
        let wrong = match text {
            "" => Some(words::SCHEDULE_NO_TEXT),
            _ if text.starts_with('/') => Some(words::SCHEDULE_COMMAND),
            _ if text.len() > LENGTH => Some(words::SCHEDULE_TOO_LONG),
            _ => None,
        };
        if let Some(wrong) = wrong {
            return Err((Field::Text, wrong));
        }
        let when = match self.kind {
            How::Every => format!(
                "every {}",
                self.distance().ok_or((Field::Count, words::SCHEDULE_COUNT))?
            ),
            How::Daily => format!("daily {}", self.time().ok_or((Field::Clock, words::SCHEDULE_CLOCK))?),
            How::Once => format!("at {}", self.time().ok_or((Field::Clock, words::SCHEDULE_CLOCK))?),
        };
        let text = text.to_owned();
        Ok(ScheduleOrder::Add { when, text })
    }

    fn time(&self) -> Option<String> {
        let (hour, minute) = self.clock.text.trim().split_once(':')?;
        let part = |text: &str, end: u32| {
            let digits = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
            text.parse::<u32>().ok().filter(|n| digits && *n < end)
        };
        let (hour, minute) = (part(hour, 24)?, part(minute, 60).filter(|_| minute.len() == 2)?);
        Some(format!("{hour:02}:{minute:02}"))
    }

    fn distance(&self) -> Option<String> {
        let count = self.count.text.trim();
        let digits = count.bytes().all(|b| b.is_ascii_digit());
        let count: u32 = count.parse().ok().filter(|_| digits)?;
        let (.., letter, minutes) = Unit::ALL.into_iter().find(|(unit, ..)| *unit == self.unit)?;
        let far = count.checked_mul(minutes)?;
        (1..=30 * DAY).contains(&far).then(|| format!("{count}{letter}"))
    }
}

impl Forms {
    fn form(&self) -> Option<&Form> {
        self.all.last().filter(|_| self.open)
    }

    fn form_mut(&mut self) -> Option<&mut Form> {
        self.all.last_mut().filter(|_| self.open)
    }

    /// Whether the form lies over the window.
    pub(super) fn covers(&self, key: &str) -> bool {
        self.open && !key.starts_with(OWN)
    }
}

impl Screen {
    /// Opens the form for a chat, with what was typed there before.
    pub(super) fn schedules_chat(&mut self, id: String, tx: &mut Tx) {
        self.menu = None;
        self.opens_schedule(Target::Chat(id), String::new(), tx);
    }

    pub(super) fn schedules_agent(&mut self, id: String, tx: &mut Tx) {
        let cwd = self.shell.settings().folder.clone();
        self.opens_schedule(Target::Agent(id), cwd, tx);
    }

    pub(super) fn schedules_room(&mut self, id: String, tx: &mut Tx) {
        self.opens_schedule(Target::Room(id), String::new(), tx);
    }

    fn opens_schedule(&mut self, target: Target, cwd: String, tx: &mut Tx) {
        let forms = &mut self.studio.schedule;
        let at = forms.all.iter().position(|form| form.target == target);
        let form = at.map_or_else(|| Form::new(target, cwd), |at| forms.all.remove(at));
        forms.all.push(form);
        forms.open = true;
        self.act(Action::LoadSchedules, tx);
        tx.focus_when_shown(Field::Text.key(), tx.by_keys());
    }

    /// For a picture of the window: the form for an agent, with these words.
    pub(super) fn schedule_for(&mut self, agent: &str, text: &str) {
        let cwd = self.shell.settings().folder.clone();
        self.shows_schedule(Form::new(Target::Agent(agent.into()), cwd), text);
    }

    /// The same for a room.
    pub(super) fn schedule_for_room(&mut self, room: &str, to: &str, text: &str) {
        let mut form = Form::new(Target::Room(room.into()), String::new());
        form.to = vec![to.into()];
        self.shows_schedule(form, text);
    }

    /// The same for the chat that is shown, with a time that is none.
    pub(super) fn schedule_wrong(&mut self, text: &str, clock: &str) {
        let chat = self.shell.shown().and_then(|slot| self.shell.chat(slot));
        let Some(id) = chat.and_then(|chat| chat.id.clone()) else {
            return;
        };
        let mut form = Form::new(Target::Chat(id), String::new());
        form.clock = TextEdit::new(clock);
        form.wrong = Some((Field::Clock, words::SCHEDULE_CLOCK));
        self.shows_schedule(form, text);
    }

    fn shows_schedule(&mut self, mut form: Form, text: &str) {
        form.text = TextEdit::new(text);
        self.studio.schedule = Forms {
            open: true,
            all: vec![form],
            sent: None,
        };
    }

    /// It stays as it is until it is opened again.
    fn closes_schedule(&mut self) {
        self.studio.schedule.open = false;
    }

    fn schedule_typed(&mut self, field: Field) {
        if let Some(form) = self.studio.schedule.form_mut() {
            form.wrong.take_if(|(wrong, _)| *wrong == field);
        }
    }

    /// Whether the change of a form is on its way, or one that it would have to wait for.
    fn changes_schedule(&self) -> bool {
        self.shell.is_scheduling() || self.shell.edits_room().is_some()
    }

    /// Whom a message for a room calls: those that were chosen, else those that it calls itself.
    fn routine_calls(&self, room: &str, chosen: &[String], text: &str) -> Vec<String> {
        let Some(room) = self.shell.room(room).map(|room| room.item) else {
            return vec![];
        };
        match chosen.is_empty() {
            true => addressed(text, &self.shell.cast(room)),
            false => chosen.iter().filter(|id| room.agents.contains(id)).cloned().collect(),
        }
    }

    fn sets_schedule(&mut self, tx: &mut Tx) {
        if self.changes_schedule() {
            return;
        }
        let lang = self.shell.settings().language;
        let Some(form) = self.studio.schedule.form_mut() else {
            return;
        };
        for field in [Field::Text, Field::Clock, Field::Count] {
            form.edit(field).finish_composition();
        }
        (form.why, form.wrong) = (None, None);
        match form.order() {
            Ok(order) => {
                let (target, cwd) = (form.target.clone(), form.cwd.clone());
                let (chosen, text) = (form.to.clone(), form.text.text.clone());
                self.studio.schedule.sent = Some((target.clone(), true));
                let action = match target {
                    Target::Chat(id) => Action::Schedule {
                        whose: Whose::Chat(id),
                        order,
                    },
                    Target::Agent(id) => Action::Schedule {
                        whose: Whose::Agent { id, cwd },
                        order,
                    },
                    Target::Room(room) => {
                        let to = self.routine_calls(&room, &chosen, &text);
                        let what = RoomEdit::Schedule { order, to };
                        Action::EditRoom { room, what }
                    }
                };
                self.act(action, tx);
            }
            Err((field, why)) => {
                form.wrong = Some((field, why));
                tx.announce(lang.text(why).to_owned(), LiveRegion::Assertive);
                tx.focus_when_shown(field.key(), tx.by_keys());
            }
        }
    }

    /// Takes one away, from the form or from the page of its agent.
    fn unschedules(&mut self, key: &str, plan: &ScheduleItem, tx: &mut Tx) {
        if self.changes_schedule() || !self.is_meant(key, tx) {
            return;
        }
        let forms = &mut self.studio.schedule;
        let target = match forms.form_mut() {
            Some(form) => {
                form.why = None;
                form.target.clone()
            }
            None => Target::Agent(plan.agent.clone().unwrap_or_default()),
        };
        forms.sent = Some((target, false));
        self.agent_page_says(None);
        let order = ScheduleOrder::Remove {
            when: plan.when.clone(),
            text: plan.text.clone(),
        };
        let whose = Whose::Chat(plan.chat.clone());
        self.act(Action::Schedule { whose, order }, tx);
    }

    /// Takes away one that comes to a room.
    pub(super) fn unschedules_room(&mut self, room: String, routine: &RoomRoutine, tx: &mut Tx) {
        if self.changes_schedule() {
            return;
        }
        self.studio.schedule.sent = Some((Target::Room(room.clone()), false));
        let order = ScheduleOrder::Remove {
            when: routine.when.clone(),
            text: routine.text.clone(),
        };
        let to = routine.to.clone();
        let what = RoomEdit::Schedule { order, to };
        self.act(Action::EditRoom { room, what }, tx);
    }

    /// Something has happened: the change may be made by now, or refused.
    pub(super) fn schedules_go_on(&mut self, tx: &mut Tx) {
        let there = |target: &Target| match target {
            Target::Agent(id) => self.shell.agent(id).is_some(),
            Target::Room(id) => self.shell.room(id).is_some(),
            Target::Chat(id) => {
                let here = self.shell.chats().iter().any(|chat| chat.id.as_ref() == Some(id));
                here || self.shell.list().iter().any(|item| item.id == *id)
            }
        };
        let forms = &mut self.studio.schedule;
        let open = forms.form().map(|form| form.target.clone());
        forms.all.retain(|form| there(&form.target));
        forms.open &= forms.all.last().map(|form| &form.target) == open.as_ref();
        if self.changes_schedule() {
            return;
        }
        let Some((target, adds)) = self.studio.schedule.sent.take() else {
            return;
        };
        let lang = self.shell.settings().language;
        let refused = match &target {
            Target::Room(_) => self.shell.take_room_refusal(true).map(|refused| refused.why),
            Target::Chat(_) | Target::Agent(_) => self.shell.take_unscheduled(),
        };
        let forms = &mut self.studio.schedule;
        let Some(why) = refused else {
            if adds {
                forms.open &= forms.form().is_none_or(|form| form.target != target);
                forms.all.retain(|form| form.target != target); // the next one begins anew
            }
            let done = if adds { words::SCHEDULED } else { words::UNSCHEDULED };
            return tx.announce(lang.text(done).to_owned(), LiveRegion::Polite);
        };
        if let Target::Room(room) = &target
            && !adds
        {
            return self.routine_stays(room.clone(), &why, tx);
        }
        let why = parts::honest(lang.text(&why));
        tx.announce(why.clone(), LiveRegion::Assertive);
        let on_page = self.studio.agent.as_ref().map(|id| Target::Agent(id.clone())) == Some(target.clone());
        match forms.all.iter_mut().find(|form| form.target == target) {
            Some(form) if adds || forms.open => form.why = Some(why),
            _ if on_page => self.agent_page_says(Some(why)),
            _ => self.note = Some(why),
        }
    }
}

// ---- the form ----

/// Before the keys of the buttons of the form that must not be pressed by accident.
const OWN: &str = "unschedule-form-";

/// Another one than that of any other message, so that no press meant for one goes to the next.
fn key_of(begins: &str, plan: &ScheduleItem) -> String {
    let mut hash = DefaultHasher::new();
    (&plan.chat, &plan.when, &plan.text).hash(&mut hash);
    format!("{begins}{:x}", hash.finish())
}

fn unset(s: &Screen, on: &Ground, begins: &str, plan: &ScheduleItem) -> El {
    let lang = on.lang;
    let key = key_of(begins, plan);
    let name = format!("{} {}", lang.text("เอาออก"), lang.sent_when(&plan.when));
    let (own, whole) = (key.clone(), plan.clone());
    let button = parts::button(on, Kind::Plain, name)
        .small()
        .ghost()
        .round(&icons::CLOSE)
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.unschedules(&own, &whole, tx))
        .build();
    let button = if s.changes_schedule() {
        button.opacity(0.6)
    } else {
        button
    };
    let view = (begins != OWN).then_some(&s.view);
    s.careful(button, &key, view)
}

fn label(on: &Ground, name: &'static str) -> El {
    strong(name, on.ink).a11y_hidden()
}

/// Several ways side by side, of which one is chosen.
fn ways<T: Copy + PartialEq + 'static, const N: usize>(
    on: &Ground,
    name: &'static str,
    all: [(T, &'static str, &'static str); N],
    now: T,
    set: fn(&mut Form, T),
) -> El {
    let choose = move |s: &mut Screen, to: T| {
        if let Some(form) = s.studio.schedule.form_mut() {
            set(form, to);
            form.wrong = None;
        }
    };
    row()
        .role("radiogroup")
        .label(on.lang.text(name))
        .focus_group()
        .on_focus_group_move(move |s: &mut Screen, to: FocusGroupMove, _: &mut Tx| {
            if let Some((way, ..)) = all.get(to.index) {
                choose(s, *way);
            }
        })
        .gap(2.)
        .padding(2.)
        .radius(look::radius::CONTROL)
        .fill(on.field)
        .children(all.map(|(way, says, key)| {
            let is = way == now;
            let (fill, ink) = if is {
                (on.paper, on.ink)
            } else {
                (Color::TRANSPARENT, on.mute)
            };
            row()
                .key(format!("schedule-{key}"))
                .role("radio")
                .label(on.lang.text(says))
                .checked(is)
                .focusable(true)
                .tab_always(true)
                .h(30.)
                .px(12.)
                .center()
                .radius(look::radius::CONTROL - 2.)
                .fill(fill)
                .border(1., if is { on.line } else { Color::TRANSPARENT })
                .hover_fill(if is { fill } else { on.touched(on.field) })
                .on_press(move |s: &mut Screen| choose(s, way))
                .child(small(on.lang.text(says), ink).a11y_hidden())
        }))
}

/// What the rounds may do without asking.
fn mode(s: &Screen, on: &Ground, target: &Target) -> String {
    let lang = on.lang;
    let mode = match target {
        Target::Room(_) => return lang.text(words::SCHEDULE_ROOM_MODE).to_owned(),
        Target::Chat(id) => s.shell.round_mode(id),
        Target::Agent(_) => s.shell.new_round_mode(),
    };
    let Some(mode) = mode else {
        return lang.text(words::SCHEDULE_ASKS).to_owned();
    };
    let says = match target {
        _ if s.shell.sends_alone() => words::SCHEDULE_NOW_MODE,
        Target::Agent(_) => words::SCHEDULE_NEW_MODE,
        Target::Chat(_) | Target::Room(_) => words::SCHEDULE_MODE,
    };
    format!("{} {}", lang.text(says), mode_name(mode, on))
}

/// Those that a message for the room may call, each of which is chosen or not.
fn called(s: &Screen, on: &Ground, room: &str, form: &Form, busy: bool) -> Option<El> {
    let lang = on.lang;
    let room = s.shell.room(room)?.item;
    let one = |id: &String| {
        let is = form.to.contains(id);
        let name = agents::who(s, Some(id), id).0.to_string();
        let own = id.clone();
        row()
            .key(format!("schedule-to-{id}"))
            .role("checkbox")
            .label(name.clone())
            .checked(is)
            .focusable(true)
            .tab_always(true)
            .h(32.)
            .pl(5.)
            .pr(11.)
            .gap(7.)
            .items_center()
            .radius(16.)
            .fill(if is { on.said() } else { on.paper })
            .border(1., if is { on.edge } else { on.line })
            .hover_fill(on.touched(if is { on.said() } else { on.paper }))
            .opacity(if busy { 0.6 } else { 1. })
            .on_press(move |s: &mut Screen| {
                if let Some(form) = s.studio.schedule.form_mut().filter(|_| !busy) {
                    match form.to.iter().position(|one| *one == own) {
                        Some(at) => _ = form.to.remove(at),
                        None => form.to.push(own.clone()),
                    }
                }
            })
            .child(agents::face(s, Some(id), id, 22.))
            .child(small(name, if is { on.ink } else { on.mute }).a11y_hidden())
    };
    let none = form.to.iter().all(|id| !room.agents.contains(id));
    let lead = room.lead.as_deref().filter(|_| none);
    let hint = lead.map(|id| lines(lang.goes_to_lead(agents::who(s, Some(id), id).0), on.mute));
    Some(
        col()
            .role("group")
            .label(lang.text("ถึง"))
            .w_full()
            .gap(8.)
            .child(label(on, lang.text("ถึง")))
            .child(row().w_full().gap(6.).flex_wrap().children(room.agents.iter().map(one)))
            .children(hint),
    )
}

pub(super) fn dialog(s: &Screen, on: &Ground, over: &mut Vec<El>) {
    let Some(form) = s.studio.schedule.form() else { return };
    let lang = on.lang;
    let busy = s.changes_schedule();
    let wrong = |field| {
        let wrong = form.wrong.filter(|(wrong, _)| *wrong == field);
        wrong.map(|(_, why)| lang.text(why))
    };
    let below = |field| wrong(field).map(|why| lines(why.to_owned(), on.bad));
    let one_line = |field: Field, edit: &TextEdit, name: &'static str, wide: f32| {
        let input = TextInput::new(edit)
            .label(lang.text(name))
            .description(wrong(field).unwrap_or_default())
            .invalid(wrong(field).is_some())
            .read_only(busy)
            .width(None)
            .on_edit_opt(move |s: &mut Screen| Some(s.studio.schedule.form_mut()?.edit(field)))
            .on_change(move |s: &mut Screen, _: &mut Tx| s.schedule_typed(field))
            .on_submit(|s: &mut Screen, tx: &mut Tx| s.sets_schedule(tx));
        parts::field(on, input).key(field.key()).w(wide)
    };
    let mut kit = on.kit.clone();
    kit.metrics.text_area = Some(TextAreaMetrics {
        style: look::BUBBLE,
        padding: 14.,
    });
    let said = TextArea::new(&form.text)
        .label(lang.text(words::SCHEDULE_TEXT))
        .description(wrong(Field::Text).unwrap_or_default())
        .invalid(wrong(Field::Text).is_some())
        .read_only(busy)
        .return_inserts_newline(true)
        .width(None)
        .auto_grow(3, 7)
        .scroll_bar_styled(on.bar())
        .on_edit_opt(|s: &mut Screen| Some(s.studio.schedule.form_mut()?.edit(Field::Text)))
        .on_change(|s: &mut Screen, _: &mut Tx| s.schedule_typed(Field::Text))
        .build(&kit)
        .fill(on.field)
        .key(Field::Text.key());
    let part = || col().w_full().gap(8.);
    let units = Unit::ALL.map(|(unit, name, key, _)| (unit, name, key));
    let at = match form.kind {
        How::Every => part()
            .child(
                row()
                    .w_full()
                    .gap(10.)
                    .flex_wrap()
                    .items_center()
                    .child(label(on, lang.text(words::EVERY)))
                    .child(one_line(Field::Count, &form.count, words::EVERY, 72.))
                    .child(ways(on, words::SCHEDULE_UNIT, units, form.unit, |form, unit| {
                        form.unit = unit
                    })),
            )
            .children(below(Field::Count)),
        How::Daily | How::Once => part()
            .child(
                row()
                    .gap(10.)
                    .items_center()
                    .child(label(on, lang.text(words::TIME)))
                    .child(one_line(Field::Clock, &form.clock, words::TIME, 96.)),
            )
            .children(below(Field::Clock)),
    };
    let cwd = form.cwd.clone();
    let folder = matches!(form.target, Target::Agent(_)).then(|| {
        let choose = parts::button(on, Kind::Plain, lang.text(words::CHOOSE_FOLDER))
            .small()
            .off(busy)
            .on_press(move |_: &mut Screen, tx: &mut Tx| {
                folder_dialog(lang, tx, |s: &mut Screen, path, _| {
                    if let Some(form) = s.studio.schedule.form_mut() {
                        form.cwd = path;
                    }
                });
            })
            .build();
        row()
            .w_full()
            .gap(10.)
            .items_center()
            .child(label(on, lang.text(words::FOLDER)))
            .child(
                parts::folder_text(on, "schedule-folder", &tilde(&cwd, &s.home))
                    .grow(1.)
                    .w(0.),
            )
            .child(choose)
    });
    let to = match &form.target {
        Target::Room(id) => called(s, on, id, form, busy),
        Target::Chat(_) | Target::Agent(_) => None,
    };
    let note = |says: String| lines(says, on.mute).w_full();
    let alone = match &form.target {
        Target::Room(_) => *s.shell.rooms_in() == RoomsIn::App,
        Target::Chat(_) | Target::Agent(_) => s.shell.sends_alone(),
    };
    let alone = alone.then(|| {
        row()
            .w_full()
            .gap(8.)
            .items_start()
            .child(parts::icon(&icons::WARNING, on.icon_mute()))
            .child(lines(lang.text(words::ONLY_WHILE_OPEN), on.ink).grow(1.).w(0.))
    });
    let plans: Vec<El> = match &form.target {
        Target::Chat(id) => s
            .shell
            .schedules_of(id)
            .map(|plan| {
                let says = col()
                    .grow(1.)
                    .w(0.)
                    .child(strong(lang.sent_when(&plan.when), on.ink))
                    .child(small(first_line(&plan.text), on.mute).truncate().w_full());
                row()
                    .w_full()
                    .py(4.)
                    .gap(8.)
                    .items_center()
                    .child(says)
                    .child(unset(s, on, OWN, plan))
            })
            .collect(),
        Target::Agent(_) | Target::Room(_) => vec![],
    };
    let missed = match &form.target {
        Target::Chat(id) => missed_in(s, lang, id),
        Target::Agent(_) | Target::Room(_) => None,
    };
    let plans = (!plans.is_empty()).then(|| {
        part()
            .gap(2.)
            .child(small(lang.text(words::SCHEDULED_ALREADY), on.mute))
            .children(missed.map(|says| lines(says, on.bad).wrap_anywhere().w_full()))
            .child(
                // however many there are, the form is seen
                col()
                    .key("schedule-list")
                    .w_full()
                    .max_h(152.)
                    .scroll(ScrollSpec::default())
                    .children(plans)
                    .scroll_bar_styled(on.bar()),
            )
    });
    let why = form.why.clone().map(|why| {
        row()
            .w_full()
            .gap(8.)
            .items_start()
            .child(parts::icon(&icons::WARNING, on.bad))
            .child(lines(why, on.ink).wrap_anywhere().selectable(true).grow(1.).w(0.))
    });
    let set = parts::button(on, Kind::First, lang.text(words::SCHEDULE_IT))
        .off(busy)
        .on_press(|s: &mut Screen, tx: &mut Tx| s.sets_schedule(tx))
        .build()
        .key("schedule-set");
    let cancel = parts::button(on, Kind::Plain, lang.text(words::CANCEL))
        .on_press(|s: &mut Screen| s.closes_schedule())
        .build();
    let body = col()
        .w_full()
        .gap(16.)
        .children(plans)
        .child(
            part()
                .child(label(on, lang.text(words::SCHEDULE_TEXT)))
                .child(said)
                .children(below(Field::Text)),
        )
        .child(
            row().child(ways(on, words::SCHEDULE_KIND, How::ALL, form.kind, |form, kind| {
                form.kind = kind
            })),
        )
        .child(at)
        .children(to)
        .children(folder)
        .child(part().gap(4.).child(note(mode(s, on, &form.target))).children(alone))
        .children(why)
        .child(
            row()
                .w_full()
                .gap(10.)
                .flex_wrap()
                .justify_end()
                .child(cancel)
                .child(set),
        );
    // a dialog keeps its presses and its keys to itself
    let body = still::hears_keys::<Screen>(still::hears::<Screen>(body));
    let title = match form.target {
        Target::Chat(_) => words::SCHEDULE_IT,
        Target::Agent(_) | Target::Room(_) => words::SCHEDULE_WORK,
    };
    Dialog::new(DIALOG, lang.text(title).to_owned())
        .open(true)
        .fit()
        .width(480.)
        .body_padded(true)
        .body_scrollable(true)
        .close_label(lang.text("ปิด"))
        .on_close(|s: &mut Screen| s.closes_schedule())
        .child(body)
        .build(&on.kit, over);
}

pub(super) fn first_line(text: &str) -> String {
    parts::honest(text.trim().lines().next().unwrap_or_default())
}

// ---- above the field of a chat ----

/// When the chat sends something the next time. It leads to the form. `room` is at both sides of what stands
/// above the field.
pub(super) fn strip(s: &Screen, on: &Ground, id: &str, room: f32) -> Option<El> {
    const INSIDE: f32 = 8.;
    let lang = on.lang;
    let next = s.shell.schedules_of(id).min_by_key(|plan| plan.next)?;
    let says = next_round(lang, next).unwrap_or_else(|| lang.sent_when(&next.when));
    let missed = missed_in(s, lang, id);
    let id = id.to_owned();
    let label = [Some(says.clone()), missed.clone()].into_iter().flatten();
    let line = row()
        .key("schedule-strip")
        .role("button")
        .label(label.collect::<Vec<_>>().join(" · "))
        .shrink()
        .min_w(0.)
        .focusable(true)
        .tab_always(true)
        .min_h(28.)
        .px(INSIDE)
        .py(4.)
        .gap(7.)
        .items_center()
        .radius(look::radius::CONTROL)
        .hover_fill(on.touched(on.paper))
        .press_fill(on.pressed(on.paper))
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.schedules_chat(id.clone(), tx))
        .child(parts::icon(&icons::CLOCK, on.icon_mute()))
        .child(
            // where there is no room for both, the second one goes below
            row()
                .shrink()
                .min_w(0.)
                .gap(7.)
                .flex_wrap()
                .child(small(says, on.mute).a11y_hidden())
                // the form tells one whole that is longer
                .children(missed.map(|says| {
                    small(says, on.bad)
                        .wrap()
                        .wrap_anywhere()
                        .max_lines(2)
                        .min_w(0.)
                        .a11y_hidden()
                })),
        );
    Some(row().w_full().px((room - INSIDE).max(0.)).child(line))
}

/// Why the last round of a chat did not go out. It is known of the chat, not of one of its messages.
fn missed_in(s: &Screen, lang: Language, chat: &str) -> Option<String> {
    let mut plans = s.shell.schedules_of(chat);
    plans.find_map(|plan| Some(missed(lang, plan.missed.as_ref()?)))
}

pub(super) fn missed(lang: Language, missed: &Missed) -> String {
    let why = match missed.why.as_str() {
        "terminal" => lang.text(words::MISSED_TERMINAL).to_owned(),
        "late" => lang.text(words::MISSED_LATE).to_owned(),
        why => parts::honest(why),
    };
    lang.missed(missed.on.as_deref(), &why)
}

/// When it goes out next, as far as `waja` has told it.
fn next_round(lang: Language, plan: &ScheduleItem) -> Option<String> {
    next_time(lang, plan.on.as_deref())
}

pub(super) fn next_time(lang: Language, on: Option<&str>) -> Option<String> {
    let on = on?;
    Some(format!("{} {}", lang.text(words::NEXT_ROUND), lang.day_and_time(on)))
}

/// Above a message that nobody has typed then.
pub(super) fn tag(on: &Ground) -> El {
    row()
        .mb(4.)
        .gap(4.)
        .items_center()
        .child(rune::icon(&icons::CLOCK, 13.).color(on.icon_mute()).a11y_hidden())
        .child(text(on.lang.text(words::BY_TIME)).font(look::META).color(on.mute))
}

// ---- on the page of an agent ----

/// All that chats with this agent send by themselves. One that is broken gets no new ones.
pub(super) fn of_agent(s: &Screen, on: &Ground, agent: &str, broken: bool) -> Option<El> {
    let lang = on.lang;
    let own = |plan: &&ScheduleItem| plan.agent.as_deref() == Some(agent);
    let rows: Vec<El> = s
        .shell
        .schedules()
        .iter()
        .filter(own)
        .map(|plan| line(s, on, plan))
        .collect();
    if broken && rows.is_empty() {
        return None;
    }
    let nothing = rows
        .is_empty()
        .then(|| lines(lang.text(words::NOTHING_SCHEDULED), on.mute).mt(9.));
    let id = agent.to_owned();
    let set = (!broken).then(|| {
        parts::button(on, Kind::Plain, lang.text(words::SCHEDULE_WORK))
            .small()
            .icon(&icons::CLOCK)
            .on_press(move |s: &mut Screen, tx: &mut Tx| s.schedules_agent(id.clone(), tx))
            .build()
    });
    let many = rows.len();
    let rows = rows.into_iter().enumerate().flat_map(|(n, row)| {
        let rule = (n + 1 < many).then(|| el().w_full().h(1.).fill(on.line));
        [Some(row), rule].into_iter().flatten()
    });
    let head = row()
        .w_full()
        .mb(6.)
        .gap(8.)
        .items_center()
        .child(group(on, lang.text(words::SCHEDULED_WORK)).grow(1.).w(0.))
        .children(set);
    Some(
        col()
            .key("agent-schedules")
            .w_full()
            .child(head)
            .children(rows)
            .children(nothing),
    )
}

/// One message. It is pressed as a whole, and leads to its chat.
fn line(s: &Screen, on: &Ground, plan: &ScheduleItem) -> El {
    let lang = on.lang;
    let when = lang.sent_when(&plan.when);
    let says = first_line(&plan.text);
    let place = parts::honest(project_name(s, on, &plan.cwd));
    let used = plan.last.as_ref().map(|last| lang.last_round(last.tokens));
    let about: Vec<String> = [next_round(lang, plan), Some(place), used]
        .into_iter()
        .flatten()
        .collect();
    let about = about.join(" · ");
    let missed = plan.missed.as_ref().map(|missed| self::missed(lang, missed));
    let described = [Some(about.clone()), missed.clone()].into_iter().flatten();
    let chat = plan.chat.clone();
    let words = col()
        .role("button")
        .label(format!("{when} · {says}"))
        .description(described.collect::<Vec<_>>().join(" "))
        .focusable(true)
        .tab_always(true)
        .grow(1.)
        .w(0.)
        .px(10.)
        .py(8.)
        .radius(look::radius::CONTROL)
        .hover_fill(on.touched(on.paper))
        .press_fill(on.pressed(on.paper))
        .on_press(move |s: &mut Screen, tx: &mut Tx| {
            super::agents::begins(s, Action::Pick { chat: chat.clone() }, tx);
        })
        .child(strong(when, on.ink).a11y_hidden())
        .child(small(says, on.ink).truncate().w_full().a11y_hidden())
        .child(
            text(about)
                .font(look::META)
                .color(on.mute)
                .wrap()
                .w_full()
                .a11y_hidden(),
        )
        .children(missed.map(|says| {
            text(says)
                .font(look::META)
                .color(on.bad)
                .wrap()
                .wrap_anywhere()
                .w_full()
                .a11y_hidden()
        }));
    row()
        .key(key_of("scheduled-", plan))
        .w_full()
        .gap(4.)
        .items_center()
        .child(words)
        .child(unset(s, on, "unschedule-page-", plan))
}
