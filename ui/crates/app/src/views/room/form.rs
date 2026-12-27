//! The form in which a room is made or changed: its name, the folder it works in, who is in it, and who answers
//! when nobody is called.

use rune::{Color, El, LiveRegion, ScrollSpec, TextEdit, Tx, col, el, row};
use rune_kit::{Dialog, ScrollBar, TextInput};
use waja_protocol::{RoomItem, RoomSave};

use crate::card::tilde;
use crate::look::{self, Ground};
use crate::shell::Action;
use crate::views::chat::folder_dialog;
use crate::views::parts::{self, Kind, icons, line, lines, small, strong};
use crate::views::window::Screen;
use crate::views::{agents, still};
use crate::words;

const DIALOG: &str = "room-form";
const NAME: &str = "room-name";
const PEOPLE: &str = "room-people";
/// So many agents a room can have, and so many characters its name, as for `waja`.
const MOST: usize = 8;
const LENGTH: usize = 80;

/// The forms that the user has begun, one of which may be open.
#[derive(Default)]
pub(super) struct Forms {
    open: bool,
    /// The last one is the one that was open last.
    all: Vec<Form>,
    /// Whether what is in it is on its way.
    sent: bool,
}

struct Form {
    /// The room that is changed. A new one has none.
    id: Option<String>,
    name: TextEdit,
    folder: String,
    agents: Vec<String>,
    /// The one that the user chose for who calls nobody.
    lead: Option<String>,
    /// What was in it at first: without a change it begins anew the next time.
    began: RoomSave,
    wrong: Option<(Part, &'static str)>,
    /// Why it was not kept.
    why: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Name,
    Agents,
}

impl Forms {
    fn form(&self) -> Option<&Form> {
        self.all.last().filter(|_| self.open)
    }

    fn form_mut(&mut self) -> Option<&mut Form> {
        self.all.last_mut().filter(|_| self.open)
    }

    pub fn is_open(&self) -> bool {
        self.form().is_some()
    }

    pub fn has_unsaved(&self) -> bool {
        self.form().is_some_and(|form| form.holds() != form.began)
    }
}

impl Form {
    fn new(id: Option<String>, began: RoomSave) -> Form {
        Form {
            id,
            name: TextEdit::new(&began.name),
            folder: began.folder.clone(),
            agents: began.agents.clone(),
            lead: Some(began.lead.clone()).filter(|lead| !lead.is_empty()),
            began,
            wrong: None,
            why: None,
        }
    }

    /// Who answers when nobody is called: the one that was chosen, or the first of them.
    fn lead(&self) -> Option<&str> {
        let chosen = self.lead.as_deref();
        let chosen = chosen.filter(|lead| self.agents.iter().any(|id| id == lead));
        chosen.or(self.agents.first().map(String::as_str))
    }

    fn holds(&self) -> RoomSave {
        RoomSave {
            name: self.name.text.trim().to_owned(),
            folder: self.folder.clone(),
            agents: self.agents.clone(),
            lead: self.lead().unwrap_or_default().to_owned(),
        }
    }

    /// What is wrong, and where. `waja` looks at it again.
    fn wrong(&self) -> Option<(Part, &'static str)> {
        match self.name.text.trim() {
            "" => Some((Part::Name, "ห้องต้องมีชื่อ")),
            name if name.chars().count() > LENGTH => Some((Part::Name, "ชื่อห้องยาวเกิน 80 ตัวอักษร")),
            _ if self.agents.is_empty() => Some((Part::Agents, "เลือกเอเจนต์อย่างน้อยหนึ่งตัว")),
            _ => None,
        }
    }

    /// Takes an agent in, or out again.
    fn choose(&mut self, id: &str) {
        self.wrong.take_if(|(part, _)| *part == Part::Agents);
        if let Some(at) = self.agents.iter().position(|one| one == id) {
            self.agents.remove(at);
        } else if self.agents.len() < MOST {
            self.agents.push(id.to_owned());
        }
    }
}

fn kept(item: &RoomItem) -> RoomSave {
    RoomSave {
        name: item.name.clone(),
        folder: item.folder.clone(),
        agents: item.agents.clone(),
        lead: item.lead.clone().unwrap_or_default(),
    }
}

impl Screen {
    pub(in crate::views) fn new_room(&mut self, tx: &mut Tx) {
        let began = RoomSave {
            name: String::new(),
            folder: self.shell.settings().folder.clone(),
            agents: vec![],
            lead: String::new(),
        };
        self.shows_room_form(None, began, tx);
    }

    pub(in crate::views) fn edit_room(&mut self, id: &str, tx: &mut Tx) {
        let Some(began) = self.shell.room(id).map(|room| kept(room.item)) else {
            return;
        };
        self.shows_room_form(Some(id.to_owned()), began, tx);
    }

    /// What was typed before stands there again.
    fn shows_room_form(&mut self, id: Option<String>, began: RoomSave, tx: &mut Tx) {
        self.studio.composer = None;
        let forms = &mut self.room.forms;
        let at = forms.all.iter().position(|form| form.id == id);
        let form = at.map(|at| forms.all.remove(at));
        let form = form.filter(|form| form.holds() != form.began);
        forms.all.push(form.unwrap_or_else(|| Form::new(id, began)));
        forms.open = true;
        self.act(Action::LoadAgents, tx); // there may be new ones
        tx.focus_when_shown(NAME, false);
    }

    /// It stays as it is until it is opened again.
    fn closes_room_form(&mut self, tx: &mut Tx) {
        self.room.forms.open = false;
        self.back_to_field(tx);
    }

    fn saves_room(&mut self, tx: &mut Tx) {
        if self.shell.saving_room() {
            return;
        }
        let lang = self.shell.settings().language;
        let Some(form) = self.room.forms.form_mut() else { return };
        form.name.finish_composition();
        form.why = None;
        form.wrong = form.wrong();
        if let Some((part, why)) = form.wrong {
            tx.announce(lang.text(why).to_owned(), LiveRegion::Assertive);
            if part == Part::Name {
                tx.focus_when_shown(NAME, tx.by_keys());
            }
            return;
        }
        let (id, save) = (form.id.clone(), form.holds());
        self.room.forms.sent = true;
        self.act(Action::SaveRoom { id, save }, tx);
    }

    /// Something has happened: the room may be saved by now, or refused.
    pub(in crate::views) fn room_form_goes_on(&mut self, tx: &mut Tx) {
        let there = |id: &String| self.shell.room(id).is_some();
        let forms = &mut self.room.forms;
        let last = forms.all.last().map(|form| form.id.clone());
        forms.all.retain(|form| form.id.as_ref().is_none_or(there));
        forms.open &= forms.all.last().map(|form| form.id.clone()) == last;
        if !self.room.forms.sent || self.shell.saving_room() {
            return;
        }
        self.room.forms.sent = false;
        let lang = self.shell.settings().language;
        if let Some(why) = self.shell.take_unsaved_room() {
            let why = parts::honest(lang.text(&why));
            tx.announce(why.clone(), LiveRegion::Assertive);
            match self.room.forms.all.last_mut() {
                Some(form) if self.room.forms.open => form.why = Some(why),
                _ => self.note = Some(why),
            }
            return;
        }
        let made = self.room.forms.all.pop();
        self.room.forms.open = false;
        match (made, self.shell.saved_room().map(str::to_owned)) {
            (Some(Form { id: None, .. }), Some(room)) => self.open_room(&room, tx),
            _ => self.back_to_field(tx),
        }
    }
}

/// The form with this in it, for a picture.
pub(in crate::views) fn form_of(s: &mut Screen, name: &str, folder: &str, agents: &[&str], lead: &str) {
    let began = RoomSave {
        name: name.into(),
        folder: folder.into(),
        agents: agents.iter().map(|id| (*id).to_owned()).collect(),
        lead: lead.into(),
    };
    s.room.forms.all = vec![Form::new(None, began)];
    s.room.forms.open = true;
}

/// The box of one that can be chosen, and the ring of one of several.
fn mark(on: &Ground, is: bool, round: bool) -> El {
    let fill = if is { on.selection() } else { on.field };
    let edge = if is { on.selection() } else { on.edge };
    let mark = el().size(18., 18.).center().border(1., edge).fill(fill);
    if round {
        let dot = el()
            .size(6., 6.)
            .radius(3.)
            .fill(if is { on.paper } else { Color::TRANSPARENT });
        return mark.radius(9.).child(dot);
    }
    let tick = rune::icon(&icons::DONE, 14.).color(on.paper);
    mark.radius(4.)
        .child(tick.opacity(if is { 1. } else { 0. }).a11y_hidden())
}

/// An agent in the form, to be ticked or to be the one that answers.
pub(super) fn one(s: &Screen, on: &Ground, id: &str, role: &'static str, is: bool, off: bool) -> El {
    let name = agents::who(s, Some(id), id).0;
    let row = row()
        .key(format!("{role}-{id}"))
        .role(role)
        .label(name.to_owned())
        .checked(is)
        .w_full()
        .h(36.)
        .px(8.)
        .gap(10.)
        .items_center()
        .radius(look::radius::CONTROL)
        .child(mark(on, is, role == "radio"))
        .child(agents::face(s, Some(id), id, 22.))
        .child(line(name.to_owned(), on.ink).truncate_fade().grow(1.).w(0.));
    if off {
        return row.disabled(true).opacity(0.45);
    }
    row.focusable(true)
        .tab_always(true)
        .focus_ring(2., -2., on.focus())
        .hover(on.hover())
        .press(on.press())
}

/// Those that can be in the room: the ones that the user sees, and those that are in it already.
fn offered(s: &Screen, form: &Form) -> Vec<String> {
    let all = s.shell.agents().unwrap_or_default().iter();
    let fit = all.filter(|agent| agent.broken.is_none() && !agent.hidden);
    let mut ids: Vec<String> = fit.map(|agent| agent.id.clone()).collect();
    for id in form.began.agents.iter().chain(&form.agents) {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    ids
}

pub(in crate::views) fn dialog(s: &Screen, on: &Ground, over: &mut Vec<El>) {
    let Some(form) = s.room.forms.form() else { return };
    let lang = on.lang;
    let busy = s.shell.saving_room();
    let wrong = |part| {
        form.wrong
            .filter(|(one, _)| *one == part)
            .map(|(_, why)| lang.text(why))
    };
    let below = |part| wrong(part).map(|why| small(why, on.bad).wrap().w_full());
    let part = || col().w_full().gap(8.);
    let label = |name: &'static str| strong(lang.text(name), on.ink).a11y_hidden();
    let name = TextInput::new(&form.name)
        .label(lang.text("ชื่อห้อง"))
        .description(wrong(Part::Name).unwrap_or_default())
        .invalid(wrong(Part::Name).is_some())
        .read_only(busy)
        .width(None)
        .on_edit_opt(|s: &mut Screen| Some(&mut s.room.forms.form_mut()?.name))
        .on_change(|s: &mut Screen, _: &mut Tx| {
            if let Some(form) = s.room.forms.form_mut() {
                form.wrong.take_if(|(part, _)| *part == Part::Name);
            }
        })
        .on_submit(|s: &mut Screen, tx: &mut Tx| s.saves_room(tx));
    let choose = form.id.is_none().then(|| {
        parts::button(on, Kind::Plain, lang.text(words::CHOOSE_FOLDER))
            .small()
            .off(busy)
            .on_press(move |_: &mut Screen, tx: &mut Tx| {
                folder_dialog(lang, tx, |s: &mut Screen, path, _| {
                    if let Some(form) = s.room.forms.form_mut() {
                        form.folder = path;
                    }
                });
            })
            .build()
    });
    let folder = parts::folder_text(on, "room-folder", &tilde(&form.folder, &s.home));
    let folder = part()
        .child(label(words::FOLDER))
        .child(
            row()
                .w_full()
                .gap(10.)
                .items_center()
                .child(folder.grow(1.).w(0.))
                .children(choose),
        )
        .children(
            form.id
                .is_some()
                .then(|| lines(lang.text("เปลี่ยนโฟลเดอร์ของห้องที่สร้างแล้วไม่ได้"), on.mute)),
        );
    let full = form.agents.len() >= MOST;
    let all = offered(s, form).into_iter().map(|id| {
        let is = form.agents.contains(&id);
        one(s, on, &id, "checkbox", is, busy || (full && !is)).on_press(move |s: &mut Screen| {
            if let Some(form) = s.room.forms.form_mut() {
                form.choose(&id);
            }
        })
    });
    let people = part()
        .child(
            row()
                .w_full()
                .items_center()
                .child(label("เอเจนต์ (ไม่เกิน 8)").grow(1.))
                .child(small(format!("{}/{MOST}", form.agents.len()), on.mute)),
        )
        .child(
            // however many there are, the rest of the form is seen
            col()
                .key(PEOPLE)
                .role("group")
                .label(lang.text("เอเจนต์ (ไม่เกิน 8)"))
                .w_full()
                .max_h(200.)
                .padding(4.)
                .radius(look::radius::CONTROL)
                .border(1., on.soft_border())
                .scroll(ScrollSpec::default())
                .children(all)
                .scroll_bar_styled(on.bar()),
        )
        .children(below(Part::Agents));
    let leads = (form.agents.len() > 1).then(|| {
        let lead = form.lead().map(str::to_owned);
        let all = form.agents.iter().map(|id| {
            let own = id.clone();
            one(s, on, id, "radio", lead.as_deref() == Some(id), busy).on_press(move |s: &mut Screen| {
                if let Some(form) = s.room.forms.form_mut() {
                    form.lead = Some(own.clone());
                }
            })
        });
        part().child(label("ตอบเมื่อไม่ได้เรียกใคร")).child(
            col()
                .key("room-leads")
                .role("radiogroup")
                .label(lang.text("ตอบเมื่อไม่ได้เรียกใคร"))
                .w_full()
                .max_h(160.)
                .padding(4.)
                .radius(look::radius::CONTROL)
                .border(1., on.soft_border())
                .scroll(ScrollSpec::default())
                .children(all)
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
    let title = if form.id.is_some() {
        "แก้ห้อง"
    } else {
        "สร้างห้อง"
    };
    let does = if form.id.is_some() {
        words::SAVE
    } else {
        "สร้างห้อง"
    };
    let save = parts::button(on, Kind::First, lang.text(does))
        .off(busy)
        .on_press(|s: &mut Screen, tx: &mut Tx| s.saves_room(tx))
        .build()
        .key("room-save");
    let cancel = parts::button(on, Kind::Plain, lang.text(words::CANCEL))
        .on_press(|s: &mut Screen, tx: &mut Tx| s.closes_room_form(tx))
        .build();
    let body = col()
        .w_full()
        .gap(16.)
        .child(
            part()
                .child(label("ชื่อห้อง"))
                .child(parts::field(on, name).key(NAME).w_full())
                .children(below(Part::Name)),
        )
        .child(folder)
        .child(people)
        // these two come and go, so what is below them has a name of its own
        .children(leads.map(|leads| leads.key("room-lead-part")))
        .children(why.map(|why| why.key("room-why")))
        .child(
            row()
                .key("room-form-does")
                .w_full()
                .gap(10.)
                .flex_wrap()
                .justify_end()
                .child(cancel)
                .child(save),
        );
    // a dialog keeps its presses and its keys to itself
    let body = still::hears_keys::<Screen>(still::hears::<Screen>(body));
    Dialog::new(DIALOG, lang.text(title).to_owned())
        .open(true)
        .fit()
        .width(480.)
        .body_padded(true)
        .body_scrollable(true)
        .close_label(lang.text("ปิด"))
        .on_close(|s: &mut Screen| s.room.forms.open = false)
        .child(body)
        .build(&on.kit, over);
}
