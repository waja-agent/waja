//! The page of the marketplace that lists the skills, and how a package is looked at before it is added.
use super::{
    Entry, ROOM, Tab,
    apps::{APART, FACES, TILE, TWO, counted, places},
    entry, faces, head, is_ours, one_of, review, tag,
    write::Form,
};
use crate::{
    language::Language,
    look::{self, Ground},
    shell::{Action, Added, Check, Wanted},
    swarm::Status,
    views::{
        agents::{self, grid},
        dashboard::accent,
        parts::{self, icons, lines, small},
        studio::View,
        window::Screen,
    },
    words,
};
use rune::{Color, El, Icon, Key, KeyEvent, LiveRegion, TextEdit, Tx, col, el, row};
use rune_kit::TextInput;
use std::collections::BTreeSet;
use waja_protocol::{AgentItem, Checked, Files, Kind, LibraryItem, SkillItem, Source};

const SEARCH: &str = "skill-search";
/// The button that begins a new skill.
pub(super) const WRITE: &str = "write-skill";
const GIVE_UP: &str = "check-give-up";
/// What tells how the check goes.
const STRIP: &str = "check-strip";
/// From this width on the field stands beside what narrows the list.
const BESIDE: f32 = 620.;

/// Where a skill comes from.
#[derive(Clone, Copy, Default, PartialEq)]
enum From {
    #[default]
    All,
    Waja,
    Others,
}

const FROM: [(&str, From); 3] = [
    ("ทั้งหมด", From::All),
    ("มากับ Waja", From::Waja),
    ("ภายนอก", From::Others),
];

/// What the user does with skills.
#[derive(Default)]
pub(in crate::views) struct Skills {
    /// A word of the skill that is looked for, or the link of a package.
    search: TextEdit,
    from: From,
    /// The skill that is written or changed. It stays while something else is shown, with all that was typed.
    pub(in crate::views) form: Option<Form>,
    /// The agents that get the package that is shown.
    pub(super) agents: BTreeSet<String>,
    /// Whether an agent may change files, once the user has said so. Else it is as the package has it.
    pub(super) files: Option<Files>,
    /// An agent that was added, whose page opens as soon as it is told of.
    opens: Option<String>,
    /// The file of it that is read.
    pub(super) file: Option<review::File>,
    /// Whether it was begun with the keyboard, which needs a place when that is done.
    by_keys: bool,
}

impl Skills {
    /// For a picture of the window: this is typed in the field.
    pub(super) fn looks_for(text: &str) -> Skills {
        Skills {
            search: TextEdit::new(text),
            ..Default::default()
        }
    }

    /// For a picture of the window: the agent that is looked at only reads.
    pub(super) fn only_reads(mut self) -> Skills {
        self.files = Some(Files::Read);
        self
    }

    /// For a picture of the window: the form.
    pub(super) fn writes(form: Form) -> Skills {
        Skills {
            form: Some(form),
            ..Default::default()
        }
    }

    pub(super) fn gives_to(mut self, agent: &str) -> Skills {
        self.agents.insert(agent.into());
        self
    }

    pub(super) fn reads(mut self, file: review::File) -> Skills {
        self.file = Some(file);
        self
    }
}

/// How far the check was before something happened.
#[derive(PartialEq)]
pub(super) struct Before {
    found: Option<bool>,
    refusal: Option<String>,
}

/// Whether this is the place of a package, and no word that is looked for.
fn is_link(text: &str) -> bool {
    let text = text.trim();
    let begins = ["/", "~/", "github.com/", "www."]
        .iter()
        .any(|start| text.starts_with(start));
    begins || text.contains("://")
}

/// What a package is called, in the language of the user if Waja has it so.
pub(super) fn title_of(lang: Language, item: &LibraryItem) -> &str {
    match &item.english {
        Some(english) if lang.english() => &english.title,
        _ => &item.title,
    }
}

pub(super) fn says_of(lang: Language, item: &LibraryItem) -> &str {
    match &item.english {
        Some(english) if lang.english() => &english.says,
        _ => &item.says,
    }
}

/// Whether an agent has a skill: one of which nothing is said has them all.
pub(super) fn has_skill(agent: &AgentItem, skill: &str) -> bool {
    let some = agent.settings.skills.as_ref();
    some.is_none_or(|some| some.iter().any(|name| name == skill))
}

/// Those that can be given a skill.
pub(super) fn seen_agents(s: &Screen) -> impl Iterator<Item = &AgentItem> {
    let all = s.shell.agents().unwrap_or_default().iter();
    all.filter(|agent| agent.broken.is_none() && !agent.hidden)
}

impl Screen {
    /// Whether the window shows a page of the marketplace on which packages are looked at.
    pub(super) fn sees_packages(&self) -> bool {
        self.studio.page == Some(View::Market)
            && self.studio.market.tab != Tab::Apps
            && self.shell.page() == crate::shell::Page::Chat
    }

    pub(super) fn chooses_tab(&mut self, tab: Tab, tx: &mut Tx) {
        if self.studio.market.tab == tab {
            return;
        }
        self.drops_check(tx);
        self.studio.market.tab = tab;
        // a word for one list is none for the other
        let skills = &mut self.studio.market.skills;
        (skills.search, skills.from) = Default::default();
        let load = match tab {
            Tab::Apps => Action::LoadApps,
            Tab::Agents | Tab::Skills => Action::LoadLibrary,
        };
        self.act(load, tx);
    }

    // ---- what is looked at ----

    pub(super) fn checks(&mut self, what: Wanted, tx: &mut Tx) {
        let skills = &mut self.studio.market.skills;
        (skills.file, skills.by_keys) = (None, tx.by_keys());
        skills.agents.clear();
        (skills.files, skills.opens) = (None, None);
        self.act(Action::CheckPackage(what), tx);
        tx.scroll_into_view(STRIP);
        if tx.by_keys() {
            tx.focus_when_shown(GIVE_UP, true);
        }
    }

    /// Looks at what is typed, if that is a link.
    fn checks_link(&mut self, tx: &mut Tx) {
        let search = &mut self.studio.market.skills.search;
        search.finish_composition();
        let link = search.text.trim().to_owned();
        if is_link(&link) {
            self.checks(Wanted::Source(link), tx);
        }
    }

    /// Looks once more at the same.
    pub(super) fn checks_again(&mut self, tx: &mut Tx) {
        if let Some(what) = self.shell.check().map(|check| check.what.clone()) {
            self.checks(what, tx);
        }
    }

    /// The user does not want what is looked at. What is being added stays until that is done.
    pub(in crate::views) fn drops_check(&mut self, tx: &mut Tx) {
        if self.shell.check().is_some() && !self.shell.adds_package() {
            self.act(Action::DropCheck, tx);
        }
    }

    fn gives_up_check(&mut self, tx: &mut Tx) {
        self.drops_check(tx);
        if tx.by_keys() {
            tx.focus_when_shown(SEARCH, true);
        }
    }

    fn typed_search(&mut self, tx: &mut Tx) {
        // what was wrong with one link is not wrong with another
        if self
            .shell
            .check()
            .is_some_and(|check| matches!(check.found, Some(Err(_))))
        {
            self.drops_check(tx);
        }
    }

    /// Escape gives up what is looked at, unless it ends what is being composed.
    fn escapes_check(&mut self, tx: &mut Tx) -> bool {
        let gives_up = self.shell.check().is_some() && !self.studio.market.skills.search.is_composing();
        if gives_up {
            self.gives_up_check(tx);
        }
        gives_up
    }

    // ---- what waja answers ----

    /// Leads to the agent that was added, unless the user has gone on to something else.
    fn opens_new_agent(&mut self, tx: &mut Tx) {
        let skills = &mut self.studio.market.skills;
        let Some(id) = skills.opens.take() else { return };
        let by_keys = skills.by_keys;
        if !self.sees_packages() {
            return;
        }
        if self.shell.agent(&id).is_some() {
            self.open_agent(&id, by_keys, tx);
        } else {
            self.studio.market.skills.opens = Some(id);
        }
    }

    pub(super) fn before_skills(&self) -> Before {
        let check = self.shell.check();
        Before {
            found: check.and_then(|check| check.found.as_ref()).map(Result::is_ok),
            refusal: check.and_then(|check| check.refusal.clone()),
        }
    }

    /// Something has happened: a package may be found or added, or not.
    pub(super) fn skills_go_on(&mut self, before: &Before, tx: &mut Tx) {
        let lang = self.shell.settings().language;
        let now = self.before_skills();
        if now != *before && self.sees_packages() {
            let check = self.shell.check();
            let why = check.and_then(|check| match (&check.found, &check.refusal) {
                (_, Some(why)) | (Some(Err(why)), None) => Some(why.as_str()),
                _ => None,
            });
            if let Some(why) = why {
                tx.announce(review::reason(lang, why), LiveRegion::Assertive);
                if self.studio.market.skills.by_keys && now.found == Some(false) {
                    tx.focus_when_shown(SEARCH, true);
                }
            }
        }
        if let Some(Added { item, wants }) = self.shell.take_added() {
            let skills = &mut self.studio.market.skills;
            skills.file = None;
            skills.agents.clear();
            if is_link(&skills.search.text) {
                skills.search = TextEdit::default();
            }
            let name = parts::honest(title_of(lang, &item));
            tx.announce(lang.is_added(&name), LiveRegion::Polite);
            match (item.kind, wants) {
                (Kind::Agent, Some(apps)) => {
                    skills.opens = Some(item.name.clone());
                    if !apps.is_empty() {
                        self.studio.about.wants.insert(item.name, apps);
                    }
                    self.act(Action::LoadApps, tx);
                }
                (kind, _) => {
                    if kind == Kind::Skill && self.sees_packages() {
                        self.studio.market.tab = Tab::Skills; // where it is seen now
                    }
                    if self.studio.market.skills.by_keys && self.sees_packages() {
                        tx.focus_when_shown(SEARCH, true);
                    }
                }
            }
        }
        self.opens_new_agent(tx);
        self.skill_form_goes_on(tx);
    }
}

// ---- the page ----

/// `wide` is the room between the two sides of the page.
pub(super) fn page(s: &Screen, on: &Ground, wide: f32) -> El {
    let lang = on.lang;
    let columns = if wide >= TWO { 2 } else { 1 };
    let each = if columns == 2 { (wide - APART) / 2. } else { wide };
    let part = |name: &'static str, rows: Vec<El>| {
        (!rows.is_empty()).then(|| {
            col()
                .w_full()
                .gap(6.)
                .child(counted(on, lang.text(name), rows.len()).px(ROOM))
                .child(grid(columns, APART - ROOM, 4., rows).pr(ROOM))
        })
    };
    let mine = mine(s, lang).into_iter().filter(|one| {
        let source = one.item.map(|item| &item.source);
        narrowed(s, source, [&one.title, one.says, one.name])
    });
    let mine = mine.map(|one| installed(s, on, &one, each)).collect();
    let told = s.shell.library();
    let new = |group: &str| -> Vec<El> {
        let new = told.unwrap_or_default().iter().filter(|item| {
            let is_new = !item.installed && item.kind == Kind::Skill && item.group == group;
            let texts = [title_of(lang, item), says_of(lang, item), &item.name];
            is_new && narrowed(s, Some(&item.source), texts)
        });
        new.map(|item| offered(s, on, item)).collect()
    };
    let parts = [
        part("ทักษะของคุณ", mine),
        part("งานทั่วไป", new("general")),
        part("พัฒนาโปรแกรม", new("code")),
    ];
    let parts: Vec<El> = parts.into_iter().flatten().collect();
    let nothing = parts.is_empty() && told.is_some();
    let nothing = nothing.then(|| lines(lang.text("ไม่พบทักษะที่ตรงกัน"), on.mute).role("status"));
    let waits = told.is_none() && s.shell.no_library().is_none();
    let waits = waits.then(|| places(on, columns, "กำลังโหลดทักษะ"));
    let write = parts::button(on, parts::Kind::First, lang.text("เขียนทักษะ"))
        .small()
        .icon(&icons::NEW)
        .on_press(|s: &mut Screen, tx: &mut Tx| s.begins_skill(tx))
        .build()
        .key(WRITE);
    let texts = ["คำแนะนำที่สอนเอเจนต์ให้ทำงานแบบหนึ่ง", "ค้นหาทักษะ หรือวางลิงก์ GitHub"];
    above(s, on, texts, write, wide, nothing.or(waits), parts)
}

/// Whether a package is among those that the user looks for. `source` is `None` for what they wrote themself.
pub(super) fn narrowed(s: &Screen, source: Option<&Source>, texts: [&str; 3]) -> bool {
    let skills = &s.studio.market.skills;
    let word = skills.search.text.trim().to_lowercase();
    let finds = is_link(&word) || texts.iter().any(|text| text.to_lowercase().contains(&word));
    finds
        && match skills.from {
            From::All => true,
            From::Waja => source.is_some_and(is_ours),
            From::Others => source.is_some_and(|source| !is_ours(source)),
        }
}

/// A list of packages below what is said of it, the field and how the check goes. `button` makes one of the user, and
/// `instead` stands where the list has nothing.
pub(super) fn above(
    s: &Screen,
    on: &Ground,
    [says, hint]: [&'static str; 2],
    button: El,
    wide: f32,
    instead: Option<El>,
    parts: Vec<El>,
) -> El {
    let (above_field, beside_field) = if wide >= BESIDE {
        (None, Some(button))
    } else {
        (Some(button), None)
    };
    let why = s.shell.no_library().filter(|_| s.shell.library().is_none());
    let above = [
        Some(head(s, on, on.lang.text(says), above_field, wide)),
        Some(search(s, on, on.lang.text(hint), beside_field)),
        strip(s, on),
        s.shell.has_no_news().then(|| no_news(on)),
        why.map(|why| failed(on, "library-why", parts::honest(why), || Action::LoadLibrary)),
        instead,
    ];
    let parts = parts.into_iter().enumerate().map(|(n, part)| {
        let line = (n > 0).then(|| {
            let line = el().w_full().h(1.).fill(on.line);
            row().w_full().px(ROOM).pb(18.).child(line)
        });
        col().w_full().children(line).child(part)
    });
    col()
        .w_full()
        .gap(18.)
        .on_key_preview(|s: &mut Screen, event: &KeyEvent, tx: &mut Tx| event.key == Key::Escape && s.escapes_check(tx))
        .children(
            above
                .into_iter()
                .flatten()
                .map(|part| col().w_full().px(ROOM).child(part)),
        )
        .children(parts)
}

/// The field for a word or a link, and what narrows the list. `button` stands beside them if there is room.
fn search(s: &Screen, on: &Ground, hint: &str, button: Option<El>) -> El {
    let lang = on.lang;
    let skills = &s.studio.market.skills;
    let link = is_link(&skills.search.text);
    let input = TextInput::new(&skills.search)
        .label(hint)
        .placeholder(hint)
        .leading_icon(&icons::SEARCH)
        .width(None)
        .on_edit(|s: &mut Screen| &mut s.studio.market.skills.search)
        .on_change(|s: &mut Screen, tx: &mut Tx| s.typed_search(tx))
        .on_submit(|s: &mut Screen, tx: &mut Tx| s.checks_link(tx));
    let field = parts::field(on, input).key(SEARCH);
    let from = one_of(
        on,
        "skill-from",
        lang.text("ที่มา"),
        &FROM.map(|(word, from)| (lang.text(word), from)),
        skills.from,
        |s, from, _| {
            s.studio.market.skills.from = from;
        },
    );
    let line = if let Some(button) = button {
        let line = row().w_full().gap(8.).items_center();
        line.child(field.grow(1.).w(0.)).child(from).child(button)
    } else {
        col().w_full().gap(8.).child(field.w_full()).child(row().child(from))
    };
    let checks = (link && s.shell.check().is_none()).then(|| {
        let word = lang.text("ตรวจลิงก์นี้");
        row()
            .key("check-link")
            .role("button")
            .label(word)
            .description(lang.text("ดูว่ามีอะไรข้างในก่อน ยังไม่เพิ่มอะไร"))
            .focusable(true)
            .tab_always(true)
            .w_full()
            .min_h(44.)
            .px(14.)
            .gap(10.)
            .items_center()
            .radius(look::radius::FIELD)
            .border(1., on.line)
            .hover_fill(on.touched(on.paper))
            .press_fill(on.pressed(on.paper))
            .on_press(|s: &mut Screen, tx: &mut Tx| s.checks_link(tx))
            .child(parts::icon(&icons::SHIELD, on.mute))
            .child(parts::strong(word, on.ink).a11y_hidden())
            .child(
                small(lang.text("ดูว่ามีอะไรข้างในก่อน ยังไม่เพิ่มอะไร"), on.mute)
                    .truncate()
                    .shrink()
                    .min_w(0.)
                    .a11y_hidden(),
            )
            .child(el().grow(1.))
            .child(agents::leads(on))
    });
    col().w_full().gap(8.).child(line).children(checks)
}

/// How the check goes, or why nothing can be added.
fn strip(s: &Screen, on: &Ground) -> Option<El> {
    let lang = on.lang;
    let check = s.shell.check()?;
    let why = match &check.found {
        None => None,
        Some(Err(why)) => Some(why),
        Some(Ok(_)) => return None,
    };
    let about = called(s, lang, check);
    let away = |word: &'static str| {
        parts::button(on, parts::Kind::Plain, lang.text(word))
            .low()
            .on_press(|s: &mut Screen, tx: &mut Tx| s.gives_up_check(tx))
            .build()
            .key(GIVE_UP)
    };
    let (icon, says, buttons) = match why {
        None => (
            parts::icon(&icons::RUNNING, on.mute),
            lines(format!("{} {about}", lang.text("กำลังตรวจ")), on.ink).role("status"),
            row().child(away(words::CANCEL)),
        ),
        Some(why) => {
            let again = parts::button(on, parts::Kind::Plain, lang.text(words::AGAIN))
                .low()
                .on_press(|s: &mut Screen, tx: &mut Tx| s.checks_again(tx))
                .build();
            let why = review::reason(lang, why);
            (
                parts::icon(&icons::WARNING, on.bad),
                lines(format!("{} {why}", lang.text("เพิ่มไม่ได้:")), on.ink).selectable(true),
                row().gap(8.).child(again).child(away("ปิด")),
            )
        }
    };
    let strip = row()
        .key(STRIP)
        .w_full()
        .flex_wrap()
        .px(16.)
        .py(12.)
        .gap(10.)
        .items_center()
        .radius(look::radius::FIELD)
        .fill(look::toward(on.paper, on.field, 0.45))
        .border(1., on.line)
        .child(icon)
        .child(says.wrap_anywhere().grow(1.).w(0.).min_w(180.))
        .child(buttons);
    Some(strip)
}

/// What is looked at, in a word.
fn called(s: &Screen, lang: Language, check: &Check) -> String {
    let id = match &check.what {
        Wanted::Update(id) => id.as_str(),
        Wanted::Source(source) => match source.strip_prefix("waja:") {
            Some(id) => id,
            None => return parts::honest(source),
        },
    };
    let item = s.shell.library().unwrap_or_default().iter().find(|item| item.id == id);
    parts::honest(item.map_or(id, |item| title_of(lang, item)))
}

/// That it is not known whether there is anything newer. All else works.
fn no_news(on: &Ground) -> El {
    failed(on, "no-news", on.lang.text("ดูรุ่นใหม่ไม่ได้").into(), || Action::LookForNews)
}

/// What was not told, and the way to ask again.
fn failed(on: &Ground, key: &'static str, says: String, again: fn() -> Action) -> El {
    let again = parts::button(on, parts::Kind::Plain, on.lang.text(words::AGAIN))
        .low()
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.act(again(), tx))
        .build();
    row()
        .key(key)
        .w_full()
        .gap(10.)
        .items_center()
        .child(parts::icon(&icons::WARNING, on.mute))
        .child(lines(says, on.mute).wrap_anywhere().shrink().min_w(0.))
        .child(again)
}

// ---- the rows ----

/// A skill that agents can be given, and the package that it came in.
struct Mine<'a> {
    name: &'a str,
    title: String,
    says: &'a str,
    item: Option<&'a LibraryItem>,
}

fn mine<'a>(s: &'a Screen, lang: Language) -> Vec<Mine<'a>> {
    let all = s.shell.skills();
    let one = |skill: &'a SkillItem| {
        let item = s.shell.package_of(&skill.name).filter(|_| skill.yours);
        let ours = item.filter(|item| item.english.is_some());
        let title = ours.map_or(skill.title.as_str(), |item| title_of(lang, item));
        Mine {
            name: &skill.name,
            title: parts::honest(if title.is_empty() { &skill.name } else { title }),
            says: ours.map_or(&skill.description, |item| says_of(lang, item)),
            item,
        }
    };
    let mut mine: Vec<Mine> = all.iter().map(one).collect();
    // one that no agent can be given now, as when its file is broken
    let left = s.shell.library().unwrap_or_default().iter().filter(|item| {
        let is_mine = item.installed && item.kind == Kind::Skill;
        is_mine && !s.shell.asks_skills() && !all.iter().any(|skill| skill.yours && skill.name == item.name)
    });
    mine.extend(left.map(|item| Mine {
        name: &item.name,
        title: parts::honest(title_of(lang, item)),
        says: says_of(lang, item),
        item: Some(item),
    }));
    mine
}

fn installed(s: &Screen, on: &Ground, one: &Mine, wide: f32) -> El {
    let lang = on.lang;
    let has: Vec<String> = seen_agents(s)
        .filter(|agent| has_skill(agent, one.name))
        .map(|agent| agent.id.clone())
        .collect();
    let used = if has.is_empty() {
        lang.text("ยังไม่มีใครใช้").to_owned()
    } else {
        lang.use_it(has.len())
    };
    let newer = one.item.and_then(|item| item.newer.as_deref());
    let says = newer.map_or_else(
        || parts::honest(one.says),
        |newer| lang.has_newer(&parts::honest(newer)),
    );
    let has_room = wide >= FACES;
    let below = match has_room {
        true => says.clone(),
        false => [says.as_str(), &used]
            .into_iter()
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(" · "),
    };
    let edited = one.item.is_some_and(|item| item.edited);
    let ours = one.item.is_some_and(|item| is_ours(&item.source));
    let mut heard = vec![says, used.clone()];
    heard.extend(ours.then(|| lang.text("มากับ Waja").into()));
    heard.extend(edited.then(|| lang.text("แก้แล้ว").into()));
    let after = has_room.then(|| {
        row()
            .gap(9.)
            .items_center()
            .child(faces(s, on.paper, &has))
            .child(small(used, on.mute))
            .a11y_hidden()
    });
    let update = newer.zip(one.item).map(|(_, item)| updates(s, on, item, &one.title));
    let name = one.name.to_owned();
    let row = Entry {
        key: format!("open-skill-{name}"),
        name: one.title.clone(),
        heard: heard
            .into_iter()
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(" · "),
        lead: tile(one.name, TILE),
        ours,
        tag: edited.then(|| tag(on, lang.text("แก้แล้ว"), on.mute)),
        below: (below, on.mute),
        after,
        button: update,
    };
    entry(on, row, move |s, tx| s.opens_skill(&name, tx))
}

fn offered(s: &Screen, on: &Ground, item: &LibraryItem) -> El {
    let lang = on.lang;
    let name = parts::honest(title_of(lang, item));
    let says = parts::honest(says_of(lang, item));
    let row = Entry {
        key: format!("look-at-{}", item.id),
        heard: format!("{says} · {}", lang.text("มากับ Waja")),
        lead: tile(&item.name, TILE),
        ours: true,
        tag: None,
        below: (says, on.mute),
        after: None,
        button: Some(offers(s, on, item, &name)),
        name,
    };
    let source = source_of(item);
    entry(on, row, move |s, tx| s.checks(source.clone(), tx))
}

/// How a package of Waja is asked for.
pub(super) fn source_of(item: &LibraryItem) -> Wanted {
    Wanted::Source(format!("waja:{}", item.id))
}

/// The button that shows a package before it is added.
pub(super) fn offers(s: &Screen, on: &Ground, item: &LibraryItem, name: &str) -> El {
    let source = source_of(item);
    let word = on.lang.add();
    let busy = s.shell.check().is_some_and(|check| check.found.is_none());
    parts::button(on, parts::Kind::Plain, word)
        .low()
        .icon(&icons::NEW)
        .off(busy)
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.checks(source.clone(), tx))
        .build()
        .label(format!("{word} · {name}"))
}

/// The button that shows what a newer one changes.
pub(super) fn updates(s: &Screen, on: &Ground, item: &LibraryItem, name: &str) -> El {
    let id = item.id.clone();
    let busy = s.shell.check().is_some_and(|check| check.found.is_none());
    let button = |word: &'static str| {
        parts::button(on, parts::Kind::Plain, on.lang.text(word))
            .low()
            .off(busy)
            .on_press(move |s: &mut Screen, tx: &mut Tx| s.checks(Wanted::Update(id.clone()), tx))
    };
    let (word, button) = if item.edited && item.kind == Kind::Agent {
        ("ดูสิ่งที่เปลี่ยน", button("ดูสิ่งที่เปลี่ยน"))
    } else {
        ("อัปเดต", button("อัปเดต").icon(&icons::AGAIN))
    };
    button.build().label(format!("{} · {name}", on.lang.text(word)))
}

/// The pictures of the skills of Waja, and the colours of all.
const TILES: [(&str, &Icon, u32); 6] = [
    ("meeting-tasks", &icons::DONE, 0xb0641c),
    ("summarize-documents", &icons::DOCUMENT, 0x6b4fb8),
    ("project-plan", &icons::LIST, 0xa04a62),
    ("compare-sources", &icons::WORLD, 0x3f6fb0),
    ("find-root-cause", &icons::SCRIPT, 0x2f66a8),
    ("write-tests", &icons::TERMINAL, 0x24806d),
];

/// The picture of a skill on its colour. Others than those of Waja get one of the colours by their name.
pub(super) fn tile(name: &str, size: f32) -> El {
    let known = TILES.iter().find(|(own, ..)| *own == name);
    let at = || {
        name.bytes()
            .fold(7, |sum: usize, byte| sum * 31 % 9973 + usize::from(byte))
            % TILES.len()
    };
    let (icon, tint) = known.map_or_else(|| (&icons::SKILLS, TILES[at()].2), |(_, icon, tint)| (*icon, *tint));
    el().size(size, size)
        .center()
        .radius((size * 0.26).round())
        .fill(Color::srgb(tint))
        .a11y_hidden()
        .child(rune::icon(icon, (size * 0.48).round()).color(Color::WHITE))
}

/// The colour of what the user should look at.
pub(super) fn care(on: &Ground) -> Color {
    accent(on, Status::Approval)
}

/// For a picture of the window: a file of what is looked at.
pub(super) fn opened(found: &Checked, path: &str) -> Option<review::File> {
    let file = found.files.iter().find(|file| file.path == path)?;
    Some(review::File::of(file))
}
