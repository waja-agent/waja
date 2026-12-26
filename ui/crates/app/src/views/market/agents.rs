//! The page of the marketplace that lists whole agents, and the apps that one of them asks for once it is there.
use super::{
    Entry, ROOM,
    apps::{APART, TILE, TWO, counted, places},
    entry, is_ours, reason, seal,
    skills::{above, care, narrowed, offers, says_of, source_of, title_of, updates},
    tag, tile, title,
};
use crate::{
    look::{self, Ground},
    shell::Action,
    views::{
        agents::{self, grid},
        art,
        parts::{self, Kind, icons, lines, small, strong},
        setup::switch,
        window::Screen,
    },
};
use rune::{El, Tx, col, el, row};
use waja_protocol::{AgentItem, AppSet, AppState, LibraryItem};

/// From this width on two of those that are suggested stand beside each other. Three do where a list has two columns.
const CARDS: f32 = 460.;
const CARDS_APART: f32 = 14.;
/// The button that begins an agent of the user.
const MAKE: &str = "make-own-agent";

fn is_agent(item: &LibraryItem) -> bool {
    item.kind == waja_protocol::Kind::Agent
}

/// `wide` is the room between the two sides of the page.
pub(super) fn page(s: &Screen, on: &Ground, wide: f32) -> El {
    let lang = on.lang;
    let columns = if wide >= TWO { 2 } else { 1 };
    let told = s.shell.library();
    let seen = |item: &&LibraryItem| {
        is_agent(item)
            && narrowed(
                s,
                Some(&item.source),
                [title_of(lang, item), says_of(lang, item), &item.name],
            )
    };
    let all: Vec<&LibraryItem> = told.unwrap_or_default().iter().filter(seen).collect();
    let rows = |name: &'static str, rows: Vec<El>| {
        (!rows.is_empty()).then(|| {
            col()
                .w_full()
                .gap(6.)
                .child(counted(on, lang.text(name), rows.len()).px(ROOM))
                .child(grid(columns, APART - ROOM, 4., rows).pr(ROOM))
        })
    };
    let mine = |newer: bool| {
        let mine = all
            .iter()
            .filter(|item| item.installed && item.newer.is_some() == newer);
        mine.map(|item| installed(s, on, item)).collect()
    };
    let new = |group: &'static str| all.iter().filter(move |item| !item.installed && item.group == group);
    let cards: Vec<El> = new("suggested").map(|item| card(s, on, item)).collect();
    let cards = (!cards.is_empty()).then(|| {
        let columns = match wide {
            TWO.. => 3,
            CARDS.. => 2,
            _ => 1,
        };
        col()
            .w_full()
            .px(ROOM)
            .gap(12.)
            .child(counted(on, lang.text("แนะนำ"), cards.len()))
            .child(grid(columns, CARDS_APART, CARDS_APART, cards))
    });
    let parts = [
        rows("มีรุ่นใหม่", mine(true)),
        cards,
        rows("งานเอกสาร", new("documents").map(|item| offered(s, on, item)).collect()),
        rows("เพิ่มไว้แล้ว", mine(false)),
    ];
    let parts: Vec<El> = parts.into_iter().flatten().collect();
    let nothing =
        (parts.is_empty() && told.is_some()).then(|| lines(lang.text("ไม่พบเอเจนต์ที่ตรงกัน"), on.mute).role("status"));
    let waits = (told.is_none() && s.shell.no_library().is_none()).then(|| places(on, columns, "กำลังโหลดเอเจนต์"));
    let make = parts::button(on, Kind::First, lang.text("สร้างเอง"))
        .small()
        .icon(&icons::NEW)
        .on_press(|s: &mut Screen, tx: &mut Tx| s.begin_agent(None, tx))
        .build()
        .key(MAKE);
    let texts = ["เอเจนต์สำเร็จรูป พร้อมคำสั่งและทักษะของตัวเอง", "ค้นหาเอเจนต์ หรือวางลิงก์ GitHub"];
    above(s, on, texts, make, wide, nothing.or(waits), parts)
}

/// One that is there already. Its row leads to its page.
fn installed(s: &Screen, on: &Ground, item: &LibraryItem) -> El {
    let lang = on.lang;
    let (id, ours) = (item.name.clone(), is_ours(&item.source));
    let name = match s.shell.agent(&id) {
        Some(_) => agents::who(s, Some(&id), &id).0.to_owned(),
        None => parts::honest(title_of(lang, item)),
    };
    let newer = item.newer.as_deref().map(|newer| lang.has_newer(&parts::honest(newer)));
    let says = newer.unwrap_or_else(|| parts::honest(says_of(lang, item)));
    let marks = [
        ours.then(|| lang.text("มากับ Waja")),
        item.edited.then(|| lang.text("คุณแก้ไว้")),
    ];
    let heard = [says.as_str()].into_iter().chain(marks.into_iter().flatten());
    let row = Entry {
        key: format!("open-package-{id}"),
        heard: heard.filter(|text| !text.is_empty()).collect::<Vec<_>>().join(" · "),
        lead: agents::face(s, Some(&id), &id, TILE),
        ours,
        tag: item.edited.then(|| tag(on, lang.text("คุณแก้ไว้"), care(on))),
        below: (says, on.mute),
        after: None,
        button: item.newer.is_some().then(|| updates(s, on, item, &name)),
        name,
    };
    entry(on, row, move |s, tx| s.open_agent(&id, tx.by_keys(), tx))
}

fn face(s: &Screen, item: &LibraryItem, size: f32) -> El {
    let look = item.agent.as_ref().map(|agent| agent.look.clone()).unwrap_or_default();
    art::agent(s, &item.name, &look, size)
}

/// One of Waja that is not there, in one line.
fn offered(s: &Screen, on: &Ground, item: &LibraryItem) -> El {
    let lang = on.lang;
    let says = parts::honest(says_of(lang, item));
    let name = parts::honest(title_of(lang, item));
    let row = Entry {
        key: format!("look-at-{}", item.id),
        heard: format!("{says} · {}", lang.text("มากับ Waja")),
        lead: face(s, item, TILE),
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

/// One of Waja that is suggested, with what it is for and what it needs.
fn card(s: &Screen, on: &Ground, item: &LibraryItem) -> El {
    let lang = on.lang;
    let name = parts::honest(title_of(lang, item));
    let (skills, apps) = item
        .agent
        .as_ref()
        .map_or((0, &[][..]), |agent| (agent.skills, &agent.apps[..]));
    let apps: Vec<String> = apps.iter().map(|id| called(s, on, id)).collect();
    let needs = lang.brings(skills as usize, &apps);
    col()
        .key(format!("card-{}", item.id))
        .role("group")
        .label(name.clone())
        .grow(1.)
        .w(0.)
        .px(18.)
        .py(18.)
        .gap(10.)
        .radius(look::radius::FIELD)
        .fill(look::toward(on.paper, on.field, 0.45))
        .border(1., on.line)
        .child(
            row()
                .w_full()
                .items_start()
                .child(face(s, item, 54.))
                .child(el().grow(1.))
                .child(offers(s, on, item, &name)),
        )
        .child(
            col()
                .w_full()
                .gap(2.)
                .child(
                    row()
                        .w_full()
                        .gap(6.)
                        .items_center()
                        .child(strong(name, on.ink).shrink().min_w(0.).wrap())
                        .child(seal(on)),
                )
                .child(lines(parts::honest(says_of(lang, item)), on.ink)),
        )
        .child(el().grow(1.))
        .child(small(needs, on.mute).wrap().w_full())
}

/// The name of an app that a package asks for.
fn called(s: &Screen, on: &Ground, id: &str) -> String {
    parts::honest(s.shell.app(id).map_or(id, |app| title(on.lang, app)))
}

// ---- the page of the agent ----

/// The apps that the package of this agent asked for. The user turns on what it gets, here and nowhere before.
pub(in crate::views) fn asked(s: &Screen, on: &Ground, agent: &AgentItem) -> Option<El> {
    let lang = on.lang;
    let apps = s.studio.about.wants.get(&agent.id)?;
    let says = lang.text("เอเจนต์นี้บอกว่าต้องใช้แอป");
    let id = agent.id.clone();
    let away = parts::button(on, Kind::Plain, lang.text("ปิด"))
        .ghost()
        .round(&icons::CLOSE)
        .on_press(move |s: &mut Screen| drop(s.studio.about.wants.remove(&id)))
        .build()
        .label(format!("{} · {says}", lang.text("ปิด")));
    let head = row()
        .w_full()
        .gap(12.)
        .items_center()
        .child(
            col()
                .grow(1.)
                .w(0.)
                .child(strong(says, on.ink))
                .child(small(lang.text("ยังไม่ได้แอปใดจนกว่าคุณจะเปิดให้"), on.mute).wrap()),
        )
        .child(away);
    let card = col()
        .key("asked-apps")
        .w_full()
        .px(16.)
        .py(12.)
        .gap(6.)
        .radius(look::radius::FIELD)
        .fill(look::toward(on.paper, on.field, 0.45))
        .border(1., on.line)
        .child(head)
        .children(apps.iter().map(|app| wanted(s, on, &agent.id, app)));
    Some(card)
}

fn wanted(s: &Screen, on: &Ground, agent: &str, id: &str) -> El {
    let lang = on.lang;
    let name = called(s, on, id);
    let line = row().w_full().min_h(40.).gap(12.).items_center();
    let words = strong(name.clone(), on.ink).wrap_anywhere().grow(1.).w(0.);
    let Some(app) = s.shell.app(id) else {
        let unknown = small(lang.text("ไม่รู้จักแอปนี้"), on.mute);
        return line.key(format!("wants-{id}")).child(words).child(unknown);
    };
    let (app_id, agent) = (id.to_owned(), agent.to_owned());
    let end = if app.state == AppState::Ready {
        let has = s.shell.app_used_by(id, &agent);
        switch(on, &name, "", has).on_press(move |s: &mut Screen, tx: &mut Tx| {
            let set = AppSet {
                agents: [(agent.clone(), !s.shell.app_used_by(&app_id, &agent))].into(),
                ..Default::default()
            };
            let id = app_id.clone();
            s.act(Action::SetApp { id, set }, tx);
        })
    } else {
        let word = lang.text(if app.state == AppState::Off {
            "เชื่อมต่อ"
        } else {
            "เชื่อมใหม่"
        });
        parts::button(on, Kind::Plain, word)
            .low()
            .on_press(move |s: &mut Screen, tx: &mut Tx| s.open_app(&app_id, tx.by_keys(), tx))
            .build()
            .label(format!("{word} · {name}"))
    };
    let line = line.child(tile(app, 28.)).child(words.a11y_hidden()).child(end);
    let why = s.shell.app_refusal(Some(id));
    let why = why.map(|refusal| lines(reason(lang, &refusal.why), on.bad).wrap_anywhere());
    col().key(format!("wants-{id}")).w_full().child(line).children(why)
}
