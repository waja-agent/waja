//! The page of the marketplace that lists the apps, and the form for one at an address of the user.
use super::{ADD, CONNECT, GIVE_UP, NAME, Own, Part, URL, asks, faces, is_there, reason, says, seal, tile, title};
use crate::{
    look::{self, Ground},
    shell::{Action, Connecting},
    swarm::Status,
    views::{
        agents::{grid, leads},
        dashboard::accent,
        parts::{self, Kind, icons, lines, small, strong},
        studio::{group, heading},
        window::Screen,
    },
    words,
};
use rune::{Color, El, Key, KeyEvent, Tx, col, el, row, text};
use rune_kit::TextInput;
use waja_protocol::{AppItem, AppState};

/// From this width on the page has two columns.
const TWO: f32 = 700.;
const APART: f32 = 44.;
const TILE: f32 = 40.;
const HIGH: f32 = 60.;
/// So far beyond its words a row is pressed. The page has this room at both of its sides.
pub(in crate::views) const ROOM: f32 = 8.;
/// From this width on a row has room for the faces of those that have the app.
const FACES: f32 = 380.;
/// The widest form, and how far its way back stands to the left of its fields.
const FORM: f32 = 520.;
const LEFT: f32 = 6.;

/// `wide` is the room between the two sides of the page.
pub(in crate::views) fn page(s: &Screen, on: &Ground, wide: f32) -> El {
    match &s.studio.market.own {
        Some(own) => col().w_full().px(ROOM - LEFT).child(form(s, on, own)),
        None => list(s, on, wide.min(900.)),
    }
}

// ---- the list ----

fn list(s: &Screen, on: &Ground, wide: f32) -> El {
    let lang = on.lang;
    let columns = if wide >= TWO { 2 } else { 1 };
    let each = if columns == 2 { (wide - APART) / 2. } else { wide };
    let told = s.shell.apps();
    let all = told.unwrap_or_default();
    let part = |name: &'static str, some: Vec<&AppItem>| {
        (!some.is_empty()).then(|| {
            let many = some.len();
            let rows = some.into_iter().map(|app| one(s, on, app, each)).collect();
            col()
                .w_full()
                .gap(6.)
                .child(counted(on, lang.text(name), many).px(ROOM))
                .child(grid(columns, APART - ROOM, 4., rows).pr(ROOM))
        })
    };
    let new = |of: &str| -> Vec<&AppItem> {
        let mut new = all.iter().filter(|app| !is_there(app) && app.group == of);
        new.by_ref().collect()
    };
    let there = all.iter().filter(|app| is_there(app)).collect();
    let parts = [
        part("เชื่อมแล้ว", there),
        part("งานประจำ", new("work")),
        part("ข้อมูลและโค้ด", new("code")),
    ];
    let parts = parts.into_iter().flatten().enumerate().map(|(n, part)| {
        let line = (n > 0).then(|| {
            let line = el().w_full().h(1.).fill(on.line);
            row().w_full().px(ROOM).pb(18.).child(line)
        });
        col().w_full().children(line).child(part)
    });
    let add = s.connects_apps().then(|| {
        parts::button(on, Kind::First, lang.text("เพิ่มเอง"))
            .small()
            .icon(&icons::NEW)
            .on_press(|s: &mut Screen, tx: &mut Tx| s.begins_own_app(tx))
            .build()
            .key(ADD)
    });
    let head = row()
        .w_full()
        .gap(16.)
        .items_center()
        .child(
            col()
                .grow(1.)
                .w(0.)
                .child(heading(on, "Marketplace"))
                .child(lines(lang.text("เชื่อมบริการที่เอเจนต์ใช้ทำงาน"), on.mute)),
        )
        .children(add);
    let why = why(s, on);
    let waits = (told.is_none() && why.is_none()).then(|| places(on, columns));
    let above = [Some(head), note(s, on), why, waits];
    col()
        .w_full()
        .gap(18.)
        .children(
            above
                .into_iter()
                .flatten()
                .map(|part| col().w_full().px(ROOM).child(part)),
        )
        .children(parts)
}

/// How a part of the page is called, and how many there are.
fn counted(on: &Ground, name: &str, many: usize) -> El {
    row()
        .w_full()
        .gap(8.)
        .items_center()
        .child(group(on, name))
        .child(small(many.to_string(), on.mute))
}

/// The places of the apps until `waja` has told of them.
fn places(on: &Ground, columns: usize) -> El {
    let bar = |wide: f32, high: f32| el().w(wide).h(high).radius(high / 2.).fill(on.said());
    let one = || {
        row()
            .grow(1.)
            .w(0.)
            .h(HIGH)
            .gap(12.)
            .items_center()
            .child(el().size(TILE, TILE).radius(look::radius::ROW).fill(on.said()))
            .child(col().gap(9.).child(bar(96., 10.)).child(bar(176., 8.)))
    };
    grid(columns, APART, 4., (0..6).map(|_| one()).collect())
        .key("places")
        .role("status")
        .label(on.lang.text("กำลังโหลดแอป"))
}

/// Why the apps are not told, and the way to ask again.
fn why(s: &Screen, on: &Ground) -> Option<El> {
    let why = s.shell.no_apps()?;
    let again = parts::button(on, Kind::Plain, on.lang.text(words::AGAIN))
        .small()
        .off(s.shell.asks_apps())
        .on_press(|s: &mut Screen, tx: &mut Tx| s.act(Action::LoadApps, tx))
        .build();
    let line = row()
        .key("why")
        .w_full()
        .gap(10.)
        .items_center()
        .child(parts::icon(&icons::WARNING, on.mute))
        .child(lines(parts::honest(why), on.ink).wrap_anywhere().grow(1.).w(0.))
        .child(again);
    Some(line)
}

/// Waja did not ask before the tools of apps were used, so whoever had one is told, once.
fn note(s: &Screen, on: &Ground) -> Option<El> {
    let lang = on.lang;
    let has = s.shell.apps()?.iter().any(|app| app.state != AppState::Off);
    if s.shell.settings().knows_apps || !has {
        return None;
    }
    let fill = look::toward(on.paper, on.field, 0.45);
    let away = parts::button(on, Kind::Plain, lang.text("ปิดข้อความนี้"))
        .ghost()
        .round(&icons::CLOSE)
        .on_press(|s: &mut Screen, tx: &mut Tx| {
            s.act(Action::KnowApps, tx);
            if tx.by_keys() {
                tx.focus_when_shown(ADD, true);
            }
        })
        .build()
        .fill(fill)
        .hover_fill(on.touched(fill));
    let says = "Waja ถามก่อนใช้เครื่องมือของแอปทุกครั้งแล้ว เลือกตัวที่ไม่ต้องถามได้ในหน้าของแอป";
    let note = row()
        .key("asks-now")
        .w_full()
        .pl(14.)
        .pr(8.)
        .py(8.)
        .gap(10.)
        .items_center()
        .radius(look::radius::FIELD)
        .fill(fill)
        .border(1., on.line)
        .child(parts::icon(&icons::SHIELD, on.mute))
        .child(lines(lang.text(says), on.ink).grow(1.).w(0.))
        .child(away);
    Some(note)
}

/// What stands below the name of an app, and its colour.
fn about(s: &Screen, on: &Ground, app: &AppItem) -> (String, Color) {
    let lang = on.lang;
    if s.shell.connecting(Some(&app.id)).is_some() {
        return (lang.text("กำลังเชื่อมต่อ").into(), on.mute);
    }
    match (app.state, app.asks) {
        (AppState::Broken, _) => (parts::honest(app.why.as_deref().unwrap_or_default()), on.bad),
        (AppState::SignIn, _) => (lang.text("เข้าสู่ระบบหมดอายุ").into(), accent(on, Status::Approval)),
        (AppState::Ready, Some(all)) => (lang.text(asks(all)).into(), on.mute),
        (AppState::Off, _) if is_there(app) => (lang.text("ปิดอยู่ใน config.json").into(), on.mute),
        _ => (parts::honest(says(lang, app)), on.mute),
    }
}

/// An app in the list, in so much room. All of it leads to its page but the button at its end.
fn one(s: &Screen, on: &Ground, app: &AppItem, wide: f32) -> El {
    let lang = on.lang;
    let name = parts::honest(title(lang, app));
    let (mut below, ink) = about(s, on, app);
    let button = connect(s, on, app, &name);
    let used = (app.state == AppState::Ready && !app.agents.is_empty()).then(|| lang.use_it(app.agents.len()));
    let told = used.iter().fold(below.clone(), |all, used| format!("{all} · {used}"));
    let comes = app.builtin.then(|| lang.text("มากับ Waja"));
    let heard = comes.iter().fold(told.clone(), |all, comes| format!("{all} · {comes}"));
    let has_room = wide >= FACES;
    if !has_room {
        below.clone_from(&told);
    }
    let who = used.filter(|_| has_room).map(|used| {
        row()
            .gap(9.)
            .items_center()
            .child(faces(s, on.paper, &app.agents))
            .child(small(used, on.mute))
            .a11y_hidden()
    });
    let words = col()
        .grow(1.)
        .w(0.)
        .a11y_hidden()
        .child(
            row()
                .w_full()
                .gap(6.)
                .items_center()
                .child(strong(name.clone(), on.ink).truncate().shrink().min_w(0.))
                .children(app.builtin.then(|| seal(on))),
        )
        .child(text(below).font(look::SMALL).color(ink).truncate().w_full());
    let id = app.id.clone();
    let goes_on = button.is_none();
    let leads = row()
        .key(format!("open-app-{id}"))
        .role("button")
        .label(name.clone())
        .description(heard)
        .focusable(true)
        .tab_always(true)
        .grow(1.)
        .w(0.)
        .h(HIGH)
        .px(ROOM)
        .gap(12.)
        .items_center()
        .radius(look::radius::ROW)
        .hover_fill(on.touched(on.paper))
        .press_fill(on.pressed(on.paper))
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.open_app(&id, tx.by_keys(), tx))
        .child(tile(app, TILE))
        .child(words)
        .children(who)
        .children(goes_on.then(|| leads(on)));
    row()
        .key(app.id.clone())
        .role("group")
        .label(name)
        .grow(1.)
        .w(0.)
        .gap(12. - ROOM)
        .items_center()
        .child(leads)
        .children(button)
}

/// The button that connects an app, if that is what is to be done with it.
fn connect(s: &Screen, on: &Ground, app: &AppItem, name: &str) -> Option<El> {
    let (word, icon) = match app.state {
        AppState::Off if !is_there(app) => ("เชื่อมต่อ", &icons::NEW),
        AppState::SignIn => ("เชื่อมใหม่", &icons::AGAIN),
        _ => return None,
    };
    if !s.connects_apps() || s.shell.connecting(Some(&app.id)).is_some() {
        return None;
    }
    let id = app.id.clone();
    let button = parts::button(on, Kind::Plain, on.lang.text(word))
        .low()
        .icon(icon)
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.connects(&id, tx))
        .build()
        .label(format!("{} · {name}", on.lang.text(word)));
    Some(button)
}

// ---- an app at an address of the user ----

fn form(s: &Screen, on: &Ground, own: &Own) -> El {
    let lang = on.lang;
    let connecting = s.shell.connecting(None);
    let busy = connecting.is_some();
    let wrong = |part| {
        let wrong = own.wrong.as_ref().filter(|(wrong, _)| *wrong == part);
        wrong.map(|(_, why)| why.as_str())
    };
    let field = |part: Part, key: &'static str, name: &'static str, hint: &'static str, edit| {
        let input = TextInput::new(edit)
            .label(name)
            .placeholder(hint)
            .description(wrong(part).unwrap_or_default())
            .invalid(wrong(part).is_some())
            .read_only(busy)
            .width(None)
            .on_change(move |s: &mut Screen, _: &mut Tx| s.typed_own_app(part))
            .on_submit(|s: &mut Screen, tx: &mut Tx| s.connects_own_app(tx));
        let input = match part {
            Part::Name => input.on_edit_opt(|s: &mut Screen| Some(&mut s.studio.market.own.as_mut()?.name)),
            Part::Url => input.on_edit_opt(|s: &mut Screen| Some(&mut s.studio.market.own.as_mut()?.url)),
        };
        col()
            .w_full()
            .gap(6.)
            .child(strong(name, on.ink).a11y_hidden())
            .child(parts::field(on, input).key(key))
            .children(wrong(part).map(|why| lines(why.to_owned(), on.bad).wrap_anywhere()))
    };
    let back = parts::button(on, Kind::Plain, lang.text("กลับ"))
        .ghost()
        .round(&icons::BACK)
        .on_press(|s: &mut Screen, tx: &mut Tx| {
            s.gives_up(None, tx);
            s.back_to_market(tx);
        })
        .build();
    let buttons = match connecting {
        Some(one) => waiting(on, one, true),
        None => row().w_full().child(
            parts::button(on, Kind::First, lang.text("เชื่อมต่อ"))
                .small()
                .on_press(|s: &mut Screen, tx: &mut Tx| s.connects_own_app(tx))
                .build()
                .key(CONNECT),
        ),
    };
    let about = "ต่อกับบริการที่มีเซิร์ฟเวอร์ให้เอเจนต์ใช้ ที่อยู่อยู่ในเอกสารของบริการนั้น Waja ไม่รู้จักแอปนี้ จึงถามก่อนใช้ทุกเครื่องมือ";
    col()
        .w_full()
        .max_w(FORM + 2. * LEFT)
        .gap(18.)
        .on_key_preview(|s: &mut Screen, event: &KeyEvent, tx: &mut Tx| event.key == Key::Escape && s.escapes_app(tx))
        .child(
            col()
                .w_full()
                .gap(4.)
                .child(
                    row()
                        .gap(4.)
                        .items_center()
                        .child(back)
                        .child(heading(on, lang.text("เพิ่มแอปเอง"))),
                )
                .child(
                    row()
                        .w_full()
                        .px(LEFT)
                        .child(lines(lang.text(about), on.mute).grow(1.).w(0.)),
                ),
        )
        .child(
            col()
                .w_full()
                .px(LEFT)
                .gap(18.)
                .child(field(Part::Name, NAME, lang.text("ชื่อ"), "", &own.name))
                .child(field(
                    Part::Url,
                    URL,
                    lang.text("ที่อยู่ (https)"),
                    "https://mcp.example.com/mcp",
                    &own.url,
                ))
                .child(buttons),
        )
}

/// What the user does now, while an app is being connected; and the way out of it.
pub(super) fn waiting(on: &Ground, one: &Connecting, own: bool) -> El {
    let lang = on.lang;
    let says = if one.page.is_some() || !own {
        "เข้าสู่ระบบในเบราว์เซอร์ แล้วกลับมาที่นี่"
    } else {
        "กำลังเชื่อมต่อ"
    };
    let fill = look::toward(on.paper, on.field, 0.45);
    let again = one.page.clone().map(|url| {
        parts::button(on, Kind::Plain, lang.text("เปิดเบราว์เซอร์อีกครั้ง"))
            .low()
            .icon(&icons::WORLD)
            .on_press(move |s: &mut Screen, tx: &mut Tx| s.act(Action::OpenLink { url: url.clone() }, tx))
            .build()
    });
    let app = one.app.clone();
    let stop = parts::button(on, Kind::Plain, lang.text(words::CANCEL))
        .low()
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.gives_up(app.clone(), tx))
        .build()
        .key(GIVE_UP);
    row()
        .key("waits")
        .w_full()
        .flex_wrap()
        .px(16.)
        .py(12.)
        .gap(10.)
        .items_center()
        .radius(look::radius::FIELD)
        .fill(fill)
        .border(1., on.line)
        .child(parts::icon(&icons::RUNNING, on.mute))
        .child(lines(lang.text(says), on.ink).role("status").grow(1.).min_w(180.))
        .child(row().gap(8.).children(again).child(stop))
}

/// Why an app was not connected.
pub(super) fn refused(on: &Ground, why: &str) -> El {
    row()
        .key("refused")
        .w_full()
        .gap(10.)
        .items_start()
        .child(parts::icon(&icons::WARNING, on.bad))
        .child(
            lines(reason(on.lang, why), on.ink)
                .wrap_anywhere()
                .selectable(true)
                .grow(1.)
                .w(0.),
        )
}
