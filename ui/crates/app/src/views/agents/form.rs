//! The form in which the user makes and changes an agent. What was typed stays in it, whatever goes wrong and
//! whatever else is shown, until it is saved or the user throws it away.
mod apps;
mod page;

pub(super) use page::{broken, effort, instructions, title};
pub(in crate::views) use page::{overlay, page};

use super::{MAKE, job_of, name_of};
use crate::{
    language::Language,
    shell::Action,
    views::{
        art,
        picker::Sub,
        studio::View,
        sure::{Sure, With},
        window::Screen,
    },
};
use rune::{LiveRegion, TextEdit, Tx};
use waja_protocol::{AgentDetail, AgentSave, AgentSettings, Files, Look, ModelChoice, PermissionMode, Runs};

/// A part of the form that can have the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Name,
    Job,
    Instructions,
    Runs,
    Model,
    Skills,
    Apps,
    Files,
    Memory,
    Approve,
}

impl Field {
    fn key(self) -> &'static str {
        match self {
            Field::Name => "agent-name",
            Field::Job => "agent-job",
            Field::Instructions => "agent-instructions",
            Field::Runs => "agent-runs-trigger",
            Field::Model => "agent-model-trigger",
            Field::Skills => "agent-skills-trigger",
            Field::Apps => "agent-apps",
            Field::Files => "agent-files",
            Field::Memory => "agent-memory",
            Field::Approve => "agent-approve-trigger",
        }
    }

    /// The one that `agent.json` calls so.
    fn of(name: &str) -> Option<Field> {
        Some(match name {
            "name" => Field::Name,
            "job" => Field::Job,
            "instructions" => Field::Instructions,
            "runs" => Field::Runs,
            "model" => Field::Model,
            "skills" => Field::Skills,
            "apps" => Field::Apps,
            "files" => Field::Files,
            "memory" => Field::Memory,
            "approve" => Field::Approve,
            _ => return None,
        })
    }
}

/// Where the user was going when what is not saved held them back.
pub(in crate::views) enum Go {
    /// Out of the form.
    Out,
    Visit(View),
    Do(Box<Action>),
    Appearance,
    New {
        like: Option<String>,
    },
    Edit {
        id: String,
        at: Option<Field>,
    },
    Close,
    Quit,
}

/// What stands in the three fields.
#[derive(Clone, Default, PartialEq)]
struct Words {
    name: String,
    job: String,
    instructions: String,
}

/// What `waja` is asked for an agent for.
#[derive(Clone)]
enum Reads {
    /// To be changed, with the keyboard at this field.
    Whole { at: Option<Field>, by_keys: bool },
    /// It was changed elsewhere meanwhile.
    Newest,
    /// To begin a new one from it, while this is what the fields hold.
    Like(Words),
}

/// What is told above the buttons.
enum Note {
    /// Why `waja` did not do it, in its words.
    Failed(String),
    /// The files are not those that were read.
    Elsewhere,
    /// The newest is read, and what the user changed stays.
    Newest,
}

/// The list that is open.
#[derive(Clone, Copy, PartialEq)]
enum Popup {
    /// More agents to begin from, after so many that are seen beside it.
    Others {
        after: usize,
    },
    Models(Option<Sub>),
    Skills,
    Runs,
    Approve,
}

pub(in crate::views) struct Form {
    /// `None` until a new one is saved.
    id: Option<String>,
    /// The agent whose page the way back leads to. Without one it leads to the list.
    back: Option<String>,
    /// Of the files that were read. What is saved takes their place only while they are the same.
    hash: Option<String>,
    /// What is chosen, and all that is not on the screen. Its words are in the fields.
    settings: AgentSettings,
    name: TextEdit,
    job: TextEdit,
    instructions: TextEdit,
    /// What it was before the user did something: as it was read, and as the fields show it. The words of an
    /// agent that comes with Waja are shown in the language of the user.
    before: (AgentSettings, Words),
    /// Why the files that were read cannot be used.
    broken: Option<String>,
    /// The field that cannot be saved so, and why.
    wrong: Option<(Field, String)>,
    note: Option<Note>,
    reads: Option<(String, Reads)>,
    saves: bool,
    /// The number of the draft that was asked for, and what the fields held then.
    draft: Option<(u64, Words)>,
    /// Why there is no draft.
    no_draft: Option<String>,
    popup: Option<Popup>,
    /// The app whose tools are shown.
    unfolds: Option<String>,
    /// Whether it was saved with the keyboard, which needs a place when that is done.
    by_keys: bool,
}

/// An agent of which nothing is said.
fn nothing() -> AgentSettings {
    AgentSettings {
        name: String::new(),
        job: String::new(),
        look: Look::default(),
        model: ModelChoice::default(),
        approve: None,
        files: Files::Edit,
        skills: None,
        apps: Default::default(),
        memory: true,
        steps: None,
        runs: Runs::default(),
    }
}

impl Form {
    fn new(id: Option<String>) -> Form {
        Form {
            back: id.clone(),
            id,
            hash: None,
            settings: nothing(),
            name: TextEdit::default(),
            job: TextEdit::default(),
            instructions: TextEdit::default(),
            before: (nothing(), Words::default()),
            broken: None,
            wrong: None,
            note: None,
            reads: None,
            saves: false,
            draft: None,
            no_draft: None,
            popup: None,
            unfolds: None,
            by_keys: false,
        }
    }

    /// For a picture of the window: a new agent about which so much was said.
    pub(in crate::views) fn picture(settings: AgentSettings, instructions: &str) -> Form {
        Form {
            name: TextEdit::new(&settings.name),
            job: TextEdit::new(&settings.job),
            instructions: TextEdit::new(instructions),
            settings,
            ..Form::new(None)
        }
    }

    /// The same, with the tools of this app unfolded.
    pub(in crate::views) fn unfolds(mut self, app: &str) -> Form {
        self.unfolds = Some(app.into());
        self
    }

    /// The same, of an agent that works with Claude Code.
    pub(in crate::views) fn with_claude(mut self) -> Form {
        self.settings.runs = Runs::Claude;
        self
    }

    /// The same, after it could not be saved.
    pub(in crate::views) fn wrong_name(mut self, lang: Language) -> Form {
        self.wrong = Some((Field::Name, lang.text(TAKEN).into()));
        self
    }

    /// The form of an agent as it was read. `words` is what the fields show of it.
    fn of(detail: AgentDetail, words: Words) -> Form {
        Form {
            hash: Some(detail.hash),
            settings: detail.item.settings.clone(),
            name: TextEdit::new(&words.name),
            job: TextEdit::new(&words.job),
            instructions: TextEdit::new(&words.instructions),
            before: (detail.item.settings, words),
            broken: detail.item.broken,
            ..Form::new(Some(detail.item.id))
        }
    }

    fn words(&self) -> Words {
        Words {
            name: self.name.text.clone(),
            job: self.job.text.clone(),
            instructions: self.instructions.text.clone(),
        }
    }

    /// What would be saved.
    fn settings(&self) -> AgentSettings {
        let (before, shown) = &self.before;
        let own = |edit: &TextEdit, shown: &str, before: &str| {
            let typed = if edit.text == shown { before } else { &edit.text };
            typed.to_owned()
        };
        AgentSettings {
            name: own(&self.name, &shown.name, &before.name),
            job: own(&self.job, &shown.job, &before.job),
            ..self.settings.clone()
        }
    }

    fn is_changed(&self) -> bool {
        self.settings() != self.before.0 || self.instructions.text != self.before.1.instructions
    }

    /// Whether the agent is still to be read.
    fn is_unread(&self) -> bool {
        matches!(self.reads, Some((_, Reads::Whole { .. })))
    }

    /// Whether it takes nothing from the user now.
    fn is_busy(&self) -> bool {
        self.saves || self.is_unread()
    }

    /// Whether its files could not even be read whole. `waja` does not write over them.
    fn is_lost(&self) -> bool {
        self.hash.as_deref() == Some("")
    }

    /// Whether a draft is on its way that would be taken. It is not once the user goes on typing.
    fn drafts(&self) -> bool {
        self.draft.as_ref().is_some_and(|(_, words)| *words == self.words())
    }

    /// Whether the user typed something that beginning from an agent would replace.
    fn holds_own_words(&self) -> bool {
        let shown = &self.before.1;
        let own = |edit: &TextEdit, shown: &str| !edit.text.trim().is_empty() && edit.text != shown;
        own(&self.job, &shown.job) || own(&self.instructions, &shown.instructions)
    }

    /// Takes over what another agent does and may do, but not who it is. A field in which the user has
    /// typed since it held the words `were` stays.
    fn begins_from(&mut self, detail: AgentDetail, words: Words, were: &Words) {
        for (edit, were, now) in [
            (&mut self.job, &were.job, &words.job),
            (&mut self.instructions, &were.instructions, &words.instructions),
        ] {
            if edit.text == *were {
                edit.replace_text_recorded(now);
            }
        }
        self.settings = AgentSettings {
            name: String::new(),
            job: words.job.clone(),
            ..detail.item.settings
        };
        let name = String::new();
        self.before = (self.settings.clone(), Words { name, ..words });
        self.wrong = None;
    }

    /// Takes in what `waja` has now, but for what the user changed.
    fn takes_newest(&mut self, detail: AgentDetail, words: Words) {
        fn newest<T: Clone + PartialEq>(mine: &mut T, before: &T, now: &T) {
            if mine == before {
                mine.clone_from(now);
            }
        }
        let now = detail.item.settings;
        let (before, shown) = std::mem::replace(&mut self.before, (now.clone(), words.clone()));
        let mine = &mut self.settings;
        newest(&mut mine.look, &before.look, &now.look);
        newest(&mut mine.model, &before.model, &now.model);
        newest(&mut mine.approve, &before.approve, &now.approve);
        newest(&mut mine.files, &before.files, &now.files);
        newest(&mut mine.skills, &before.skills, &now.skills);
        newest(&mut mine.apps, &before.apps, &now.apps);
        newest(&mut mine.memory, &before.memory, &now.memory);
        newest(&mut mine.runs, &before.runs, &now.runs);
        mine.steps = now.steps; // not on the screen, so the user did not change it
        for (edit, before, now) in [
            (&mut self.name, shown.name, words.name),
            (&mut self.job, shown.job, words.job),
            (&mut self.instructions, shown.instructions, words.instructions),
        ] {
            if edit.text == before && before != now {
                edit.replace_text(now);
            }
        }
        (self.hash, self.broken) = (Some(detail.hash), detail.item.broken);
        self.wrong = None;
    }
}

/// A word that is not known is as good as the one of what is shown for it, and only that one is seen here.
fn looks_as_shown(id: &str, look: &mut Look) {
    if !look.face.is_empty() {
        look.face = art::FACES_OF[art::face(id, look)].into();
    }
    if !look.color.is_empty() {
        look.color = art::TINTS[art::color(id, look)].0.into();
    }
}

/// Why a field cannot be saved so, in the language of the user. `why` is what `waja` says of it. `None` for
/// what the user cannot bring about in the form.
fn told(lang: Language, field: Field, why: &str) -> Option<String> {
    let says = match (field, why) {
        (Field::Name, why) if why.starts_with("must have") => "ชื่อยาวได้ไม่เกิน 40 ตัวอักษร",
        (Field::Name, why) if why.starts_with("must not hold") => "ชื่อใช้ @ หรืออักขระที่มองไม่เห็นไม่ได้",
        (Field::Name, "another agent has this name") => TAKEN,
        (Field::Job, why) if why.starts_with("is longer") => "หน้าที่ยาวได้ไม่เกิน 200 ตัวอักษร",
        (Field::Job, "must be one line") => "หน้าที่ต้องอยู่ในบรรทัดเดียว",
        (Field::Instructions, why) if why.starts_with("is larger") => "คำสั่งยาวเกิน 32 KB",
        _ => return None,
    };
    Some(lang.text(says).into())
}

const TAKEN: &str = "มีเอเจนต์ชื่อนี้แล้ว";

impl Screen {
    // ---- in and out ----

    /// Whether the form is what the window shows.
    pub(in crate::views) fn sees_agent_form(&self) -> bool {
        self.studio.form.is_some()
            && self.studio.page == Some(View::Agents)
            && self.shell.page() == crate::shell::Page::Chat
    }

    /// Whether there is something in the form that would be lost, also while something else is shown.
    pub(in crate::views) fn has_unsaved_agent(&self) -> bool {
        self.studio.form.as_ref().is_some_and(Form::is_changed)
    }

    /// Whether something was typed in a form of an agent or a skill that would be lost.
    pub(in crate::views) fn has_unsaved(&self) -> bool {
        self.has_unsaved_agent() || self.has_unsaved_skill()
    }

    /// Whether it is lost when the window shows something else.
    pub(in crate::views) fn asks_before_leaving(&self) -> bool {
        let agent = self.sees_agent_form() && self.has_unsaved_agent();
        agent || self.sees_skill_form() && self.has_unsaved_skill()
    }

    /// Makes a new agent, or a copy of the one with the id `like`.
    pub fn begin_agent(&mut self, like: Option<&str>, tx: &mut Tx) {
        let like = like.map(str::to_owned);
        if self.has_unsaved_agent() || self.asks_before_leaving() {
            self.sure = Some(Sure::Leave(Go::New { like }));
            return;
        }
        self.visit(View::Agents, tx);
        self.studio.form = Some(Form {
            back: like.clone(),
            ..Form::new(None)
        });
        self.act(Action::LoadApps, tx);
        match like {
            Some(id) => self.read_agent(id, Reads::Like(Words::default()), tx),
            None => self.act(Action::LoadSkills, tx),
        }
        self.keyboard_at(Field::Name, false, tx);
    }

    /// Changes an agent. The keyboard comes to the field `at`, or to the first one.
    pub fn edit_agent(&mut self, id: &str, at: Option<Field>, tx: &mut Tx) {
        if self.sees_skill_form() && self.has_unsaved_skill() {
            let id = id.to_owned();
            self.sure = Some(Sure::Leave(Go::Edit { id, at }));
            return;
        }
        if self.has_unsaved_agent() {
            let here = |form: &Form| form.id.as_deref() == Some(id);
            if !self.studio.form.as_ref().is_some_and(here) {
                let id = id.to_owned();
                self.sure = Some(Sure::Leave(Go::Edit { id, at }));
                return;
            }
            // it is there already, with what was typed
            if !self.sees_agent_form() {
                self.visit(View::Agents, tx);
            }
            self.keyboard_at(at.unwrap_or(Field::Name), tx.by_keys(), tx);
            return;
        }
        self.visit(View::Agents, tx);
        self.studio.form = Some(Form::new(Some(id.to_owned())));
        self.act(Action::LoadApps, tx);
        let by_keys = tx.by_keys();
        self.read_agent(id.to_owned(), Reads::Whole { at, by_keys }, tx);
    }

    /// Back to the page of the agent, or to that of all agents. What is not saved is asked for first.
    pub(in crate::views) fn leave_agent_form(&mut self, tx: &mut Tx) {
        if self.has_unsaved_agent() {
            self.sure = Some(Sure::Leave(Go::Out));
            return;
        }
        let back = self.studio.form.take().and_then(|form| form.back);
        self.goes_back(back, tx);
    }

    fn goes_back(&mut self, to: Option<String>, tx: &mut Tx) {
        if let Some(id) = to.filter(|id| self.shell.agent(id).is_some()) {
            return self.open_agent(&id, tx.by_keys(), tx);
        }
        self.visit(View::Agents, tx);
        if tx.by_keys() {
            tx.focus_when_shown(MAKE, true);
        }
    }

    /// Escape leaves the form, unless it ends what is being composed.
    pub(in crate::views) fn escapes_agent_form(&mut self, tx: &mut Tx) -> bool {
        let Some(form) = self.studio.form.as_ref().filter(|_| self.sees_agent_form()) else {
            return false;
        };
        let composes = [&form.name, &form.job, &form.instructions]
            .iter()
            .any(|edit| edit.is_composing());
        let leaves = !composes && !self.voice.active(); // the voice ends first
        if leaves {
            self.leave_agent_form(tx);
        }
        leaves
    }

    /// The window is to be closed. Gives whether the user is asked first.
    pub fn asks_to_close(&mut self) -> bool {
        let asks = self.asks_before_leaving();
        if asks {
            self.sure = Some(Sure::Leave(Go::Close));
        }
        asks
    }

    /// The app is to be quit, and with it goes what was typed. Gives whether the user is asked first; the
    /// window shows what it is about.
    pub(in crate::views) fn asks_to_throw_away(&mut self, tx: &mut Tx) -> bool {
        let asks = self.has_unsaved();
        if asks {
            let page = Action::Page(crate::shell::Page::Chat);
            self.on(crate::shell::Event::User(page), tx); // it comes to the front, also when it was closed
            if !self.asks_before_leaving() {
                let agent = self.has_unsaved_agent();
                self.studio.page = Some(if agent { View::Agents } else { View::Market });
            }
            self.sure = Some(Sure::Leave(Go::Quit));
        }
        asks
    }

    /// The user does not want what is in the form, and goes on to where they were going.
    pub(in crate::views) fn throw_away(&mut self, go: Go, tx: &mut Tx) {
        // only what is seen: the other form may hold something too
        let skill = self.sees_skill_form();
        let back = if skill {
            self.closes_skill(tx);
            None
        } else {
            self.studio.form.take().and_then(|form| form.back)
        };
        match go {
            Go::Out if skill => {}
            Go::Out => self.goes_back(back, tx),
            Go::Visit(view) => self.visit(view, tx),
            Go::Do(action) => {
                self.act(*action, tx);
                if self.shell.page() == crate::shell::Page::Chat {
                    self.back_to_field(tx);
                }
            }
            Go::Appearance => crate::views::setup::appearance(self, tx),
            Go::New { like } => self.begin_agent(like.as_deref(), tx),
            Go::Edit { id, at } => self.edit_agent(&id, at, tx),
            Go::Close => {
                if !self.host.as_mut().is_some_and(|host| host.close_window()) {
                    tx.close_window();
                }
            }
            Go::Quit => self.act(Action::AskQuit, tx),
        }
    }

    fn keyboard_at(&self, field: Field, ring: bool, tx: &mut Tx) {
        tx.focus_when_shown(field.key(), ring);
        tx.scroll_into_view(field.key());
    }

    // ---- what waja answers ----

    fn read_agent(&mut self, id: String, reads: Reads, tx: &mut Tx) {
        if let Some(form) = &mut self.studio.form {
            (form.reads, form.note) = (Some((id.clone(), reads)), None);
        }
        self.act(Action::LoadAgent { id }, tx);
    }

    /// Something has happened: what the form waits for may be there.
    pub(in crate::views) fn agent_form_goes_on(&mut self, tx: &mut Tx) {
        let Some(form) = &mut self.studio.form else { return };
        if form.saves && !self.shell.saving_agent() {
            form.saves = false;
            match self.shell.take_unsaved() {
                None => return self.agent_is_saved(tx),
                Some(why) => self.agent_is_not_saved(why, tx),
            }
        }
        self.agent_is_read(tx);
    }

    fn agent_is_saved(&mut self, tx: &mut Tx) {
        let seen = self.sees_agent_form();
        let by_keys = self.studio.form.take().is_some_and(|form| form.by_keys);
        let lang = self.shell.settings().language;
        tx.announce(lang.text("บันทึกเอเจนต์แล้ว"), LiveRegion::Polite);
        if seen && let Some(id) = self.shell.saved_agent().map(str::to_owned) {
            self.open_agent(&id, by_keys, tx);
        }
    }

    fn agent_is_not_saved(&mut self, why: String, tx: &mut Tx) {
        let lang = self.shell.settings().language;
        let Some(form) = &mut self.studio.form else { return };
        let elsewhere = form.id.is_some() && why.starts_with("The agent was changed since it was read");
        let note = if elsewhere {
            Note::Elsewhere
        } else {
            // `waja` names the field first
            let of = why.split_once(": ");
            let of = of.and_then(|(field, why)| told(lang, Field::of(field)?, why));
            Note::Failed(of.unwrap_or(why))
        };
        tx.announce(page::says(lang, &note), LiveRegion::Assertive);
        form.note = Some(note);
        if form.by_keys {
            tx.focus_when_shown(page::SAVE, true);
        }
    }

    fn agent_is_read(&mut self, tx: &mut Tx) {
        let lang = self.shell.settings().language;
        if self.shell.asks_agent() {
            return;
        }
        let Some(form) = self.studio.form.as_mut().filter(|form| form.note.is_none()) else {
            return;
        };
        let Some((id, _)) = &form.reads else { return };
        if let Some(why) = self.shell.no_agent() {
            let note = Note::Failed(why.into());
            tx.announce(page::says(lang, &note), LiveRegion::Assertive);
            form.note = Some(note);
            if !form.is_unread() {
                form.reads = None;
            }
            return;
        }
        let Some(mut detail) = self.shell.agent_detail(id).cloned() else {
            return;
        };
        looks_as_shown(&detail.item.id, &mut detail.item.settings.look);
        let words = Words {
            name: name_of(self, &detail.item).into(),
            job: job_of(self, &detail.item).into(),
            instructions: detail.instructions.clone(),
        };
        let Some(form) = &mut self.studio.form else { return };
        match form.reads.take() {
            Some((_, Reads::Whole { at, by_keys })) => {
                *form = Form::of(detail, words);
                self.keyboard_at(at.unwrap_or(Field::Name), by_keys, tx);
            }
            Some((_, Reads::Newest)) => {
                form.takes_newest(detail, words);
                form.note = form.is_changed().then_some(Note::Newest);
            }
            Some((_, Reads::Like(were))) => form.begins_from(detail, words, &were),
            None => {}
        }
    }

    // ---- what the user does ----

    /// One of the fields was typed in.
    fn agent_typed(&mut self, field: Field) {
        let Some(form) = &mut self.studio.form else { return };
        form.wrong.take_if(|(wrong, _)| *wrong == field);
        form.no_draft = None;
        if matches!(form.note, Some(Note::Newest)) {
            form.note = None;
        }
    }

    /// Who does the work of the agent. Claude Code takes the model that is set there.
    fn choose_program(&mut self, runs: Runs, tx: &mut Tx) {
        self.choose_for_agent(|settings| {
            settings.runs = runs;
            if runs == Runs::Claude {
                settings.model = ModelChoice::default();
            }
        });
        self.asks_for_plans(tx);
    }

    /// Whether the form shows an agent that works with Claude Code: then it matters whether it may.
    pub(in crate::views) fn sees_agent_of_claude(&self) -> bool {
        let form = self.studio.form.as_ref().filter(|_| self.sees_agent_form());
        form.is_some_and(|form| !form.is_unread() && form.settings.runs == Runs::Claude)
    }

    fn choose_for_agent(&mut self, choose: impl FnOnce(&mut AgentSettings)) {
        if let Some(form) = self.studio.form.as_mut().filter(|form| !form.is_busy()) {
            choose(&mut form.settings);
        }
    }

    /// The face and the colour are both chosen from the first choice on: what is seen here is then what the
    /// agent has, also when its id is not known yet.
    fn choose_look(&mut self, face: Option<usize>, color: Option<usize>) {
        let new = self.studio.form.as_ref().is_some_and(|form| form.id.is_none());
        self.choose_for_agent(|settings| {
            let look = &mut settings.look;
            if let Some(face) = face.or((new && look.face.is_empty()).then_some(0)) {
                look.face = art::FACES_OF[face].into();
            }
            if let Some(color) = color.or((new && look.color.is_empty()).then_some(0)) {
                look.color = art::TINTS[color].0.into();
            }
        });
    }

    /// Gives the agent a skill, or takes it away. Without a choice it has all of them, and the first choice
    /// is all that it has then.
    fn choose_skill(&mut self, name: &str) {
        self.choose_for_agent(|settings| {
            let skills = settings.skills.get_or_insert_default();
            if skills.iter().any(|skill| skill == name) {
                skills.retain(|skill| skill != name);
            } else {
                skills.push(name.to_owned());
            }
        });
    }

    fn opens_popup(&mut self, popup: Popup, tx: &mut Tx) {
        let Some(form) = self.studio.form.as_mut().filter(|form| !form.is_busy()) else {
            return;
        };
        form.popup = Some(popup);
        match popup {
            Popup::Models(_) => self.act(Action::LoadModels, tx),
            Popup::Skills => self.act(Action::LoadSkills, tx),
            Popup::Others { .. } | Popup::Approve | Popup::Runs => {}
        }
    }

    fn closes_popup(&mut self) {
        if let Some(form) = &mut self.studio.form {
            form.popup = None;
        }
    }

    /// Begins the new one from this agent.
    fn begin_from(&mut self, id: &str, tx: &mut Tx) {
        let Some(form) = self.studio.form.as_ref().filter(|form| !form.is_busy()) else {
            return;
        };
        if form.holds_own_words() {
            self.sure = Some(Sure::Replace(With::Agent { id: id.into() }));
        } else {
            self.replace_words(With::Agent { id: id.into() }, tx);
        }
    }

    /// The user lets this take the place of what is in the fields.
    pub(in crate::views) fn replace_words(&mut self, with: With, tx: &mut Tx) {
        match with {
            With::Agent { id } => {
                let Some(words) = self.studio.form.as_ref().map(Form::words) else {
                    return;
                };
                self.read_agent(id, Reads::Like(words), tx);
            }
            With::Draft => self.ask_for_draft(tx),
        }
    }

    /// The user has read that the files were changed elsewhere.
    fn read_newest(&mut self, tx: &mut Tx) {
        if let Some(id) = self.studio.form.as_ref().and_then(|form| form.id.clone()) {
            self.read_agent(id, Reads::Newest, tx);
        }
    }

    // ---- a draft ----

    fn draft_agent(&mut self, tx: &mut Tx) {
        let lang = self.shell.settings().language;
        let Some(form) = self.studio.form.as_mut().filter(|form| !form.is_busy()) else {
            return;
        };
        if form.drafts() {
            return;
        }
        let empty = |edit: &TextEdit| edit.text.trim().is_empty();
        if empty(&form.name) && empty(&form.job) {
            return self.tells_of_draft(lang.text("ต้องมีชื่อหรือหน้าที่ก่อน").into(), tx);
        }
        if empty(&form.instructions) {
            self.ask_for_draft(tx);
        } else {
            self.sure = Some(Sure::Replace(With::Draft));
        }
    }

    fn ask_for_draft(&mut self, tx: &mut Tx) {
        let lang = self.shell.settings().language;
        let Some(form) = &mut self.studio.form else { return };
        let mut asks = AgentSettings {
            job: form.job.text.clone(),
            ..nothing()
        };
        // `waja` drafts for a name; one that is still to come is called so
        asks.name = match form.name.text.trim() {
            "" => lang.text("เอเจนต์ใหม่").into(),
            name => name.into(),
        };
        let asks = match AgentSettings::checked(&asks.value()) {
            Ok(asks) => asks,
            Err(wrong) => {
                let field = Field::of(&wrong.field).unwrap_or(Field::Name);
                let why = told(lang, field, &wrong.why).unwrap_or(wrong.why);
                return self.tells_wrong(field, why, tx);
            }
        };
        self.studio.drafts += 1;
        let number = self.studio.drafts;
        (form.draft, form.no_draft) = (Some((number, form.words())), None);
        let cwd = self.shell.settings().folder.clone();
        let host = self.host.as_mut();
        if !host.is_some_and(|host| host.draft_agent(number, &cwd, &asks.name, &asks.job)) {
            form.draft = None;
            self.tells_of_draft(lang.text("ร่างไม่ได้").into(), tx);
        }
    }

    /// The draft with this number has come, or why there is none. It is taken only into the form that it was
    /// asked for, and only while nothing was typed since.
    pub fn agent_drafted(&mut self, number: u64, result: Result<String, String>, tx: &mut Tx) {
        let lang = self.shell.settings().language;
        let Some(form) = &mut self.studio.form else { return };
        let fits = form.drafts();
        if form.draft.take_if(|(asked, _)| *asked == number).is_none() || !fits {
            return;
        }
        match result {
            Ok(draft) if draft.trim().is_empty() => {
                self.tells_of_draft(lang.text("โมเดลไม่ได้ส่งร่างมา ลองอีกครั้ง").into(), tx);
            }
            Ok(draft) => {
                form.instructions.replace_text_recorded(draft);
                form.wrong.take_if(|(field, _)| *field == Field::Instructions);
                tx.announce(lang.text("ร่างคำสั่งแล้ว"), LiveRegion::Polite);
            }
            Err(why) => {
                let says = format!("{}: {}", lang.text("ร่างไม่ได้"), lang.text(&why));
                self.tells_of_draft(says, tx);
            }
        }
    }

    fn tells_of_draft(&mut self, says: String, tx: &mut Tx) {
        tx.announce(says.clone(), LiveRegion::Assertive);
        if let Some(form) = &mut self.studio.form {
            form.no_draft = Some(says);
        }
    }

    // ---- saving ----

    fn save_agent(&mut self, tx: &mut Tx) {
        let Some(form) = &mut self.studio.form else { return };
        if form.is_busy() || form.reads.is_some() || form.is_lost() || self.shell.saving_agent() {
            return;
        }
        for edit in [&mut form.name, &mut form.job, &mut form.instructions] {
            edit.finish_composition();
        }
        form.by_keys = tx.by_keys();
        (form.wrong, form.note) = (None, None);
        if form.id.is_some() && form.broken.is_none() && !form.is_changed() {
            return self.leave_agent_form(tx); // one of Waja's would count as changed
        }
        let (id, instructions, hash) = (form.id.clone(), form.instructions.text.clone(), form.hash.clone());
        let settings = match self.checked_agent() {
            Ok(settings) => settings,
            Err((Some(field @ (Field::Name | Field::Job)), why)) => return self.tells_wrong(field, why, tx),
            Err((_, why)) => return self.agent_is_not_saved(why, tx),
        };
        let save = AgentSave {
            settings,
            instructions,
            hash,
        };
        self.act(Action::SaveAgent { id, save }, tx);
        let saves = self.shell.saving_agent();
        if let Some(form) = &mut self.studio.form {
            form.saves = saves;
            form.draft.take_if(|_| saves); // it would change what is being saved
        }
    }

    /// What is to be saved, or the field that cannot be saved so and why.
    fn checked_agent(&self) -> Result<AgentSettings, (Option<Field>, String)> {
        let lang = self.shell.settings().language;
        let Some(form) = &self.studio.form else {
            return Err((None, String::new()));
        };
        let settings = AgentSettings::checked(&form.settings().value()).map_err(|wrong| {
            let field = Field::of(&wrong.field);
            let empty = field == Some(Field::Name) && form.name.text.trim().is_empty();
            let why = if empty {
                Some(lang.text("ต้องมีชื่อ").into())
            } else {
                field.and_then(|field| told(lang, field, &wrong.why))
            };
            (field, why.unwrap_or_else(|| wrong.to_string()))
        })?;
        // as `waja` compares them; those that are hidden have a name too
        let name = settings.name.to_lowercase();
        let others = self.shell.agents().unwrap_or_default().iter();
        let mut others = others.filter(|agent| agent.broken.is_none() && Some(&agent.id) != form.id.as_ref());
        if others.any(|agent| agent.settings.name.to_lowercase() == name) {
            return Err((Some(Field::Name), lang.text(TAKEN).into()));
        }
        Ok(settings)
    }

    fn tells_wrong(&mut self, field: Field, why: String, tx: &mut Tx) {
        tx.announce(why.clone(), LiveRegion::Assertive);
        self.keyboard_at(field, tx.by_keys(), tx);
        if let Some(form) = &mut self.studio.form {
            form.wrong = Some((field, why));
        }
    }
}

/// The ways to approve that an agent can have, the freest first.
pub(in crate::views) const WAYS: [(Option<PermissionMode>, &str); 4] = [
    (None, "ตามแชท"),
    (Some(PermissionMode::AcceptEdits), "แก้ไฟล์ได้ ถามเรื่องอื่น"),
    (Some(PermissionMode::Manual), "ถามก่อนแก้"),
    (Some(PermissionMode::Plan), "วางแผนอย่างเดียว"),
];
