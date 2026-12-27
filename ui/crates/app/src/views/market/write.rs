//! The form in which the user writes a skill and changes it. What was typed stays in it until it is saved or the
//! user throws it away.
use super::{
    Tab,
    skills::{WRITE, has_skill, seen_agents, title_of},
};
use crate::{
    card::tilde,
    language::Language,
    look::{self, Ground},
    shell::Action,
    views::{
        agents::Go,
        parts::{self, Kind, icons, lines, small, strong},
        studio::{View, heading},
        sure::Sure,
        window::Screen,
    },
    words,
};
use rune::{El, Key, KeyEvent, LiveRegion, ScrollSpec, TextEdit, Tx, col, el, row, text};
use rune_kit::{ScrollBar, TextArea, TextAreaMetrics, TextInput};
use waja_protocol::{SkillDetail, SkillSave};

/// What `waja` takes, in characters and in bytes.
const TITLE: usize = 80;
const SAYS: usize = 500;
const TEXT: usize = 64 * 1024;

const SAVE: &str = "save-skill";
const WIDEST: f32 = 720.;
/// What stands above and below what the skill tells the model, and the least height of that.
const AROUND: f32 = 400.;
const LEAST: f32 = 180.;

const NO_NAME: &str = "ต้องมีชื่อ";
const LONG_NAME: &str = "ชื่อยาวได้ไม่เกิน 80 ตัวอักษร";
const LONG_SAYS: &str = "คำอธิบายยาวได้ไม่เกิน 500 ตัวอักษร";
const LONG_TEXT: &str = "คำแนะนำยาวเกิน 64 KB";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Title,
    Says,
    Text,
}

impl Field {
    const ALL: [Field; 3] = [Field::Title, Field::Says, Field::Text];

    fn key(self) -> &'static str {
        match self {
            Field::Title => "skill-title",
            Field::Says => "skill-says",
            Field::Text => "skill-text",
        }
    }
}

/// What is told above the buttons.
enum Note {
    /// Why `waja` did not do it.
    Failed(String),
    /// The file is not the one that was read.
    Elsewhere,
    /// The newest is read, and what the user changed stays.
    Newest,
}

/// What the skill is asked for.
#[derive(Clone, Copy, PartialEq)]
enum Reads {
    Whole,
    /// It was changed elsewhere meanwhile.
    Newest,
}

pub(in crate::views) struct Form {
    /// The name of its folder. `None` until a new one is saved.
    name: Option<String>,
    fields: [TextEdit; 3],
    /// What stood in them when it was read.
    before: [String; 3],
    /// All that was read of it.
    detail: Option<SkillDetail>,
    reads: Option<Reads>,
    wrong: Option<(Field, &'static str)>,
    note: Option<Note>,
    /// Whether the keyboard needs a place when it is done.
    by_keys: bool,
}

impl Form {
    fn new(name: Option<String>) -> Form {
        Form {
            reads: name.is_some().then_some(Reads::Whole),
            name,
            fields: Default::default(),
            before: Default::default(),
            detail: None,
            wrong: None,
            note: None,
            by_keys: false,
        }
    }

    /// For a picture of the window: a new skill about which so much was said.
    pub(in crate::views) fn picture(words: [&str; 3]) -> Form {
        Form {
            fields: words.map(TextEdit::new),
            ..Form::new(None)
        }
    }

    fn edit(&mut self, field: Field) -> &mut TextEdit {
        &mut self.fields[field as usize]
    }

    fn typed(&self, field: Field) -> &str {
        &self.fields[field as usize].text
    }

    fn is_changed(&self) -> bool {
        self.fields
            .iter()
            .zip(&self.before)
            .any(|(edit, before)| edit.text != *before)
    }

    /// Whether the user may change it. One of another place is only read.
    fn is_own(&self) -> bool {
        self.name.is_none() || self.detail.as_ref().is_some_and(|detail| detail.item.yours)
    }

    /// Takes in what was read, but for what the user has changed.
    fn takes(&mut self, detail: SkillDetail) {
        let item = &detail.item;
        let now = [item.title.clone(), item.description.clone(), detail.text.clone()];
        for ((edit, before), now) in self.fields.iter_mut().zip(&self.before).zip(&now) {
            if edit.text == *before && before != now {
                *edit = TextEdit::new(now);
            }
        }
        (self.before, self.detail) = (now, Some(detail));
    }

    fn wrong(&self) -> Option<(Field, &'static str)> {
        // what was not changed may be longer than what is written here
        let is_long = |field: Field, most: usize| {
            let typed = self.typed(field);
            typed != self.before[field as usize] && typed.trim().chars().count() > most
        };
        let checks = [
            (self.typed(Field::Title).trim().is_empty(), Field::Title, NO_NAME),
            (is_long(Field::Title, TITLE), Field::Title, LONG_NAME),
            (is_long(Field::Says, SAYS), Field::Says, LONG_SAYS),
            (self.typed(Field::Text).len() > TEXT, Field::Text, LONG_TEXT),
        ];
        checks
            .into_iter()
            .find(|(wrong, ..)| *wrong)
            .map(|(_, field, why)| (field, why))
    }
}

/// The field that `waja` does not take so, and why.
fn told(why: &str) -> Option<(Field, &'static str)> {
    Some(match why {
        "A skill needs a name" => (Field::Title, NO_NAME),
        "The name cannot be written down as it is" => (Field::Title, "ชื่อนี้มีอักขระที่ไฟล์เก็บไม่ได้"),
        "The description cannot be written down as it is" => (Field::Says, "คำอธิบายนี้มีอักขระที่ไฟล์เก็บไม่ได้"),
        _ if why.starts_with("The name is longer than") => (Field::Title, LONG_NAME),
        _ if why.starts_with("The description is longer than") => (Field::Says, LONG_SAYS),
        _ if why.starts_with("The skill is larger than") => (Field::Text, LONG_TEXT),
        _ => return None,
    })
}

fn says(lang: Language, note: &Note) -> String {
    match note {
        Note::Failed(why) => super::review::reason(lang, why),
        Note::Elsewhere => lang.text("มีการแก้ทักษะนี้จากที่อื่น").into(),
        Note::Newest => lang.text("ช่องที่คุณแก้ไว้ยังเป็นของคุณ ช่องอื่นเป็นค่าล่าสุดแล้ว").into(),
    }
}

impl Screen {
    fn skill_form(&mut self) -> Option<&mut Form> {
        self.studio.market.skills.form.as_mut()
    }

    /// Whether the form of a skill is what the window shows.
    pub(in crate::views) fn sees_skill_form(&self) -> bool {
        self.studio.market.skills.form.is_some()
            && self.studio.page == Some(View::Market)
            && self.shell.page() == crate::shell::Page::Chat
    }

    /// Whether there is something in it that would be lost, also while something else is shown.
    pub(in crate::views) fn has_unsaved_skill(&self) -> bool {
        let form = self.studio.market.skills.form.as_ref();
        form.is_some_and(|form| form.is_own() && form.is_changed())
    }

    pub(super) fn begins_skill(&mut self, tx: &mut Tx) {
        self.drops_check(tx);
        self.studio.market.skills.form = Some(Form::new(None));
        tx.focus_when_shown(Field::Title.key(), tx.by_keys());
    }

    pub(super) fn opens_skill(&mut self, name: &str, tx: &mut Tx) {
        self.drops_check(tx);
        let form = Form {
            by_keys: tx.by_keys(),
            ..Form::new(Some(name.to_owned()))
        };
        self.studio.market.skills.form = Some(form);
        self.act(Action::LoadSkill { name: name.to_owned() }, tx);
        if tx.by_keys() {
            tx.focus_when_shown(BACK, true);
        }
    }

    fn leaves_skill(&mut self, tx: &mut Tx) {
        if self.has_unsaved_skill() {
            self.sure = Some(Sure::Leave(Go::Out));
            return;
        }
        self.closes_skill(tx);
    }

    /// Back to the list, without what was typed.
    pub(in crate::views) fn closes_skill(&mut self, tx: &mut Tx) {
        let form = self.studio.market.skills.form.take();
        self.studio.market.tab = Tab::Skills;
        if tx.by_keys() {
            let row = form.and_then(|form| form.name).map(|name| format!("open-skill-{name}"));
            tx.focus_when_shown(row.as_deref().unwrap_or(WRITE), true);
        }
    }

    /// Escape leaves the form, unless it ends what is being composed.
    pub(in crate::views) fn escapes_skill(&mut self, tx: &mut Tx) -> bool {
        let form = self.studio.market.skills.form.as_ref();
        let composes = form.is_some_and(|form| form.fields.iter().any(TextEdit::is_composing));
        let leaves = self.sees_skill_form() && !composes && !self.voice.active();
        if leaves {
            self.leaves_skill(tx);
        }
        leaves
    }

    fn reads_skill(&mut self, reads: Reads, tx: &mut Tx) {
        let Some(form) = self.skill_form() else { return };
        let Some(name) = form.name.clone() else { return };
        (form.reads, form.note) = (Some(reads), None);
        self.act(Action::LoadSkill { name }, tx);
    }

    fn typed_in_skill(&mut self, field: Field) {
        if let Some(form) = self.skill_form() {
            form.wrong.take_if(|(wrong, _)| *wrong == field);
            form.note.take_if(|note| matches!(note, Note::Newest));
        }
    }

    fn saves_skill(&mut self, tx: &mut Tx) {
        if self.shell.saves_skill() || self.shell.removes_skill() {
            return;
        }
        let Some(form) = self.skill_form() else { return };
        if form.reads.is_some() || !form.is_own() {
            return;
        }
        for edit in &mut form.fields {
            edit.finish_composition();
        }
        (form.by_keys, form.note) = (tx.by_keys(), None);
        if form.name.is_some() && !form.is_changed() {
            return self.closes_skill(tx);
        }
        if let Some((field, why)) = form.wrong() {
            return self.is_wrong(field, why, tx);
        }
        let [title, says, text] = Field::ALL.map(|field| form.typed(field).to_owned());
        let save = SkillSave {
            title: title.trim().into(),
            says: says.trim().into(),
            text,
            hash: form.detail.as_ref().map(|detail| detail.hash.clone()),
        };
        let name = form.name.clone();
        self.act(Action::SaveSkill { name, save }, tx);
    }

    fn is_wrong(&mut self, field: Field, why: &'static str, tx: &mut Tx) {
        let lang = self.shell.settings().language;
        tx.announce(lang.text(why), LiveRegion::Assertive);
        tx.focus_when_shown(field.key(), tx.by_keys());
        if let Some(form) = self.skill_form() {
            form.wrong = Some((field, why));
        }
    }

    fn tells_in_skill(&mut self, note: Note, tx: &mut Tx) {
        let lang = self.shell.settings().language;
        tx.announce(says(lang, &note), LiveRegion::Assertive);
        if let Some(form) = self.skill_form() {
            form.note = Some(note);
        }
    }

    /// Something has happened: the skill may be read, saved or gone.
    pub(super) fn skill_form_goes_on(&mut self, tx: &mut Tx) {
        let lang = self.shell.settings().language;
        match self.shell.take_saved_skill() {
            Some(Ok(())) => {
                tx.announce(lang.text("บันทึกทักษะแล้ว"), LiveRegion::Polite);
                self.closes_skill(tx);
            }
            Some(Err(why)) => match told(&why) {
                Some((field, why)) => self.is_wrong(field, why, tx),
                None if why.starts_with("The skill was changed since it was read") => {
                    self.tells_in_skill(Note::Elsewhere, tx);
                }
                None => self.tells_in_skill(Note::Failed(why), tx),
            },
            None => {}
        }
        match self.shell.take_removed_skill() {
            Some(Ok(())) => {
                tx.announce(lang.text("ลบทักษะแล้ว"), LiveRegion::Polite);
                self.closes_skill(tx);
            }
            Some(Err(why)) => self.tells_in_skill(Note::Failed(why), tx),
            None => {}
        }
        self.skill_is_read(tx);
    }

    fn skill_is_read(&mut self, tx: &mut Tx) {
        if self.shell.asks_skill() {
            return;
        }
        let Some(form) = &self.studio.market.skills.form else {
            return;
        };
        let (Some(reads), Some(name)) = (form.reads, &form.name) else {
            return;
        };
        if let Some(detail) = self.shell.skill_detail(name).cloned() {
            let Some(form) = self.skill_form() else { return };
            form.takes(detail);
            form.reads = None;
            form.note = (reads == Reads::Newest && form.is_changed()).then_some(Note::Newest);
        } else if form.note.is_none()
            && let Some(why) = self.shell.no_skill().map(str::to_owned)
        {
            self.tells_in_skill(Note::Failed(why), tx);
        }
    }

    // ---- when it goes ----

    fn asks_to_delete_skill(&mut self) {
        let form = self.studio.market.skills.form.as_ref();
        let name = form.and_then(|form| form.name.clone());
        self.sure = name.map(|name| Sure::DeleteSkill { name });
    }

    /// The user is sure.
    pub(in crate::views) fn deletes_skill(&mut self, name: String, tx: &mut Tx) {
        if let Some(form) = self.skill_form() {
            form.note = None;
        }
        self.act(Action::RemoveSkill { name }, tx);
    }

    /// What is told before a skill goes: what it is called, what stays of it, and who has it.
    pub(in crate::views) fn skill_goes(&self, name: &str) -> (String, String, Vec<String>) {
        let lang = self.shell.settings().language;
        let package = self.shell.package_of(name);
        let detail = self.shell.skill_detail(name);
        let title = package.map(|item| title_of(lang, item));
        let title = title
            .or(detail.map(|detail| detail.item.title.as_str()))
            .unwrap_or(name);
        let stays = package.is_none_or(|item| item.edited);
        let copy = if stays {
            let folder = detail.map_or("", |detail| detail.folder.as_str());
            let home = folder
                .strip_suffix(&format!("/skills/{name}"))
                // where earlier versions had it, and where a link of the user may have it still
                .map(|root| root.strip_suffix("/config/.waja").unwrap_or(root))
                .unwrap_or("~/.waja");
            lang.copy_is_at(&tilde(&format!("{home}/library/kept"), &self.home))
        } else {
            lang.text("ไฟล์ยังเหมือนตอนที่เพิ่ม เพิ่มใหม่ได้จากที่เดิม").into()
        };
        let who = seen_agents(self).filter(|agent| has_skill(agent, name));
        let who = who.map(|agent| self.agent_called(&agent.id)).collect();
        (parts::honest(title), copy, who)
    }
}

const BACK: &str = "skill-back";

/// `wide` is the room between the two sides of the page, which are `pad` wide each.
pub(in crate::views) fn page(s: &Screen, on: &Ground, form: &Form, (wide, pad): (f32, f32), height: f32) -> El {
    let lang = on.lang;
    let back = parts::button(on, Kind::Plain, lang.text("กลับ"))
        .ghost()
        .round(&icons::BACK)
        .on_press(|s: &mut Screen, tx: &mut Tx| s.leaves_skill(tx))
        .build()
        .key(BACK);
    let title = match &form.name {
        None => lang.text("เขียนทักษะ").to_owned(),
        Some(name) if form.detail.is_none() => name.clone(),
        Some(_) => form.before[0].clone(),
    };
    let head = row()
        .w_full()
        .gap(4.)
        .items_center()
        .child(back)
        .child(heading(on, &parts::honest(&title)).truncate().shrink().min_w(0.));
    let unread = form.name.is_some() && form.detail.is_none();
    let body = if unread {
        let waits = form.note.is_none().then(|| lang.text("กำลังโหลดทักษะ"));
        col()
            .key("reads")
            .children(waits.map(|says| lines(says, on.mute).role("status")))
    } else {
        fields(s, on, form, height)
    };
    let narrow = wide < 460.;
    col()
        .w_full()
        .h_full()
        .on_key_preview(|s: &mut Screen, event: &KeyEvent, tx: &mut Tx| event.key == Key::Escape && s.escapes_skill(tx))
        .child(row().w_full().h(48.).window_drag())
        .child(
            col()
                .key("skill-form")
                .w_full()
                .grow(1.)
                .min_h(0.)
                .px(pad)
                .pt(10.)
                .pb(20.)
                .items_center()
                .scroll(ScrollSpec::default())
                .child(col().w_full().max_w(WIDEST).gap(18.).child(head).child(body))
                .scroll_bar_styled(on.bar()),
        )
        .child(foot(s, on, form, unread, pad, narrow))
}

fn fields(s: &Screen, on: &Ground, form: &Form, height: f32) -> El {
    let lang = on.lang;
    let fixed = !form.is_own() || s.shell.saves_skill();
    let wrong = |field| {
        let wrong = form.wrong.filter(|(wrong, _)| *wrong == field);
        wrong.map(|(_, why)| lang.text(why))
    };
    let one_line = |field: Field, name: &'static str, hint: &'static str| {
        let input = TextInput::new(&form.fields[field as usize])
            .label(name)
            .description(wrong(field).unwrap_or(hint))
            .invalid(wrong(field).is_some())
            .read_only(fixed)
            .width(None)
            .on_edit_opt(move |s: &mut Screen| Some(s.skill_form()?.edit(field)))
            .on_change(move |s: &mut Screen, _: &mut Tx| s.typed_in_skill(field));
        parts::field(on, input).key(field.key())
    };
    let label = |name: &'static str, hint: &'static str| {
        row()
            .w_full()
            .mb(6.)
            .gap(8.)
            .items_start()
            .a11y_hidden()
            .child(strong(name, on.ink))
            .child(text(hint).font(look::META).color(on.mute).wrap().grow(1.).w(0.).pt(2.))
    };
    let below = |field| wrong(field).map(|why| lines(why.to_owned(), on.bad).mt(6.));
    let mut kit = on.kit.clone();
    kit.metrics.text_area = Some(TextAreaMetrics {
        style: look::BUBBLE,
        padding: 14.,
    });
    let when = lang.text("เอเจนต์อ่านบรรทัดนี้เพื่อเลือกว่าจะใช้ทักษะเมื่อไร");
    let every = lang.text("ขั้นตอนที่เอเจนต์ทำตามเมื่อใช้ทักษะนี้");
    let told = lang.text("คำแนะนำ");
    let area = TextArea::new(&form.fields[Field::Text as usize])
        .label(told)
        .description(wrong(Field::Text).unwrap_or(every))
        .invalid(wrong(Field::Text).is_some())
        .read_only(fixed)
        .return_inserts_newline(true)
        .width(None)
        .rows(usize::from(u8::MAX))
        .max_height((height - AROUND).max(LEAST))
        .scroll_bar_styled(on.bar())
        .on_edit_opt(|s: &mut Screen| Some(s.skill_form()?.edit(Field::Text)))
        .on_change(|s: &mut Screen, _: &mut Tx| s.typed_in_skill(Field::Text))
        .build(&kit)
        .fill(on.field)
        .key(Field::Text.key());
    let about = lang.text("คำอธิบาย");
    let name = lang.text("ชื่อ");
    let theirs = (!form.is_own()).then(|| {
        row()
            .key("theirs")
            .w_full()
            .gap(10.)
            .items_center()
            .child(parts::icon(&icons::INFO, on.mute))
            .child(lines(lang.text("ทักษะนี้มาจากที่อื่น แก้ที่นี่ไม่ได้"), on.ink).grow(1.).w(0.))
    });
    let files = form.detail.as_ref().map(|detail| {
        let others = detail.files.iter().filter(|file| *file != "SKILL.md");
        let others: Vec<String> = others.map(|file| parts::honest(file)).collect();
        let others = (!others.is_empty()).then(|| {
            let files = format!("{} {}", lang.text("ไฟล์อื่นในทักษะ:"), others.join(" · "));
            small(files, on.mute).wrap_anywhere().w_full()
        });
        col().w_full().gap(2.).children(others).child(parts::folder_text(
            on,
            "skill-folder",
            &tilde(&detail.folder, &s.home),
        ))
    });
    col()
        .key("fields")
        .w_full()
        .gap(16.)
        .children(theirs)
        .child(
            col()
                .w_full()
                .child(label(name, ""))
                .child(one_line(Field::Title, name, ""))
                .children(below(Field::Title))
                .key("title-part"),
        )
        .child(
            col()
                .w_full()
                .child(label(about, when))
                .child(one_line(Field::Says, about, when))
                .children(below(Field::Says))
                .key("says-part"),
        )
        .child(
            col()
                .w_full()
                .child(label(told, every))
                .child(area)
                .children(below(Field::Text))
                .key("text-part"),
        )
        .children(files)
}

fn foot(s: &Screen, on: &Ground, form: &Form, unread: bool, pad: f32, narrow: bool) -> El {
    let lang = on.lang;
    let saves = s.shell.saves_skill();
    let goes = s.shell.removes_skill();
    let note = form.note.as_ref().map(|note| {
        let bad = !matches!(note, Note::Newest);
        let reads = match note {
            Note::Elsewhere => Some(("อ่านค่าล่าสุด", Reads::Newest)),
            Note::Failed(_) if unread => Some((words::AGAIN, Reads::Whole)),
            _ => None,
        };
        let again = reads.map(|(word, reads)| {
            parts::button(on, Kind::Plain, lang.text(word))
                .low()
                .on_press(move |s: &mut Screen, tx: &mut Tx| s.reads_skill(reads, tx))
                .build()
        });
        row()
            .key("note")
            .w_full()
            .pt(12.)
            .gap(10.)
            .items_center()
            .children(bad.then(|| parts::icon(&icons::WARNING, on.bad)))
            .child(
                lines(says(lang, note), on.ink)
                    .wrap_anywhere()
                    .selectable(true)
                    .grow(1.)
                    .w(0.),
            )
            .children(again)
    });
    let own = form.is_own() && !unread;
    let away = (own && form.name.is_some()).then(|| {
        parts::button(on, Kind::Danger, lang.text("ลบทักษะ"))
            .small()
            .off(goes || saves)
            .on_press(|s: &mut Screen| s.asks_to_delete_skill())
            .build()
    });
    let cancel = (own && !(narrow && away.is_some())).then(|| {
        parts::button(on, Kind::Plain, lang.text(words::CANCEL))
            .small()
            .on_press(|s: &mut Screen, tx: &mut Tx| s.leaves_skill(tx))
            .build()
    });
    let save = own.then(|| {
        let word = if saves { words::SAVES } else { words::SAVE };
        let save = parts::button(on, Kind::First, lang.text(word))
            .small()
            .on_press(|s: &mut Screen, tx: &mut Tx| s.saves_skill(tx))
            .build()
            .key(SAVE);
        if saves { save.opacity(0.6) } else { save }
    });
    let buttons = own.then(|| {
        row()
            .w_full()
            .py(12.)
            .gap(8.)
            .items_center()
            .children(away)
            .child(el().grow(1.))
            .children(cancel)
            .children(save)
    });
    if note.is_none() && buttons.is_none() {
        return el();
    }
    let padded = buttons.is_none();
    col()
        .w_full()
        .items_center()
        .child(el().w_full().h(1.).fill(on.line))
        .child(
            col().w_full().px(pad).items_center().child(
                col()
                    .w_full()
                    .max_w(WIDEST)
                    .pb(if padded { 12. } else { 0. })
                    .children(note)
                    .children(buttons),
            ),
        )
}
