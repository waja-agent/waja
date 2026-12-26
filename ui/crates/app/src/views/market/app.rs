//! The page of one app: what its tools may do without asking, and which agents have it.
use super::{
    BACK, CONNECT, KEY,
    apps::{refused, waiting},
    asks, is_there, one_of, reason, says, seal, tile, title,
};
use crate::{
    look::{self, Ground},
    shell::{Action, AppOrder},
    swarm::Status,
    views::{
        agents,
        dashboard::accent,
        parts::{self, Kind, icons, lines, small, strong},
        setup::switch,
        studio::group,
        window::Screen,
    },
    words,
};
use rune::{ClipboardContent, El, Key, KeyEvent, ScrollSpec, Tx, col, el, row, text};
use rune_kit::ScrollBar;
use waja_protocol::{AppDetail, AppItem, AppSet, AppState, AppTool, Level, SignIn};

const WIDEST: f32 = 900.;
/// From this width on the agents stand beside the tools.
const TWO: f32 = 700.;
const APART: f32 = 44.;
const BESIDE: f32 = 288.;
/// From this width on a level stands beside its tool.
const LEVEL_BESIDE: f32 = 420.;

const LEVELS: [(&str, Level); 3] = [("อนุญาต", Level::Allow), ("ถามก่อน", Level::Ask), ("ปิด", Level::Off)];
const LATER: &str = "เครื่องมือที่เพิ่มมาทีหลัง";

/// `wide` is the room between the two sides of the page, which are `pad` wide each. `None` when the app is
/// not there.
pub(in crate::views) fn page(s: &Screen, on: &Ground, (wide, pad): (f32, f32)) -> Option<El> {
    let app = s.page_app()?;
    let detail = s.shell.app_detail(&app.id);
    let wide = wide.min(WIDEST);
    let two = wide >= TWO;
    let left = if two { wide - APART - BESIDE } else { wide };
    let there = is_there(app);
    let tools = match detail {
        _ if !there => None,
        Some(detail) => Some(tools(s, on, app, detail, left)),
        None => Some(unread(s, on, app)),
    };
    let beside = col()
        .w_full()
        .gap(16.)
        .children(there.then(|| who(s, on, app)))
        .child(keeps(on))
        .children(detail.and_then(|detail| help(on, app, detail)));
    let body = match tools {
        Some(tools) if two => row()
            .w_full()
            .gap(APART)
            .items_start()
            .child(tools.grow(1.).w(0.))
            .child(beside.w(BESIDE)),
        tools => col().w_full().gap(28.).children(tools).child(beside),
    };
    let body = col()
        .w_full()
        .max_w(WIDEST)
        .gap(22.)
        .child(head(s, on, app, wide))
        .children(connecting(s, on, app))
        .child(body);
    let back = parts::button(on, Kind::Plain, on.lang.text("กลับ"))
        .ghost()
        .round(&icons::BACK)
        .on_press(|s: &mut Screen, tx: &mut Tx| s.back_to_market(tx))
        .build()
        .key(BACK);
    let page = col()
        .w_full()
        .h_full()
        .on_key_preview(|s: &mut Screen, event: &KeyEvent, tx: &mut Tx| event.key == Key::Escape && s.escapes_app(tx))
        .child(
            row()
                .w_full()
                .h(48.)
                .px(pad - 6.)
                .items_center()
                .window_drag()
                .child(back),
        )
        .child(
            col()
                .key(format!("app-page-{}", app.id))
                .w_full()
                .grow(1.)
                .min_h(0.)
                .px(pad)
                .pt(4.)
                .pb(32.)
                .items_center()
                .scroll(ScrollSpec::default())
                .drawn_rect_into(&s.view)
                .child(body)
                .scroll_bar_styled(on.bar()),
        )
        .children(why(s, on, app, pad));
    Some(page)
}

// ---- what it is ----

/// How it stands, in a word beside its name.
fn mark(on: &Ground, app: &AppItem) -> Option<El> {
    let (word, ink) = match app.state {
        AppState::Ready => ("เชื่อมแล้ว", accent(on, Status::Done)),
        AppState::SignIn => ("เข้าสู่ระบบหมดอายุ", accent(on, Status::Approval)),
        AppState::Broken => ("ใช้ไม่ได้", on.bad),
        AppState::Off => return None,
    };
    let mark = row()
        .h(20.)
        .px(8.)
        .items_center()
        .radius(10.)
        .fill(look::toward(on.paper, ink, 0.14))
        .child(text(on.lang.text(word)).font(look::TAG).color(ink));
    Some(mark)
}

fn head(s: &Screen, on: &Ground, app: &AppItem, wide: f32) -> El {
    let lang = on.lang;
    let is_beside = wide >= 540.;
    let size = if is_beside { 52. } else { 44. };
    let about = [says(lang, app), app.host.as_str()]
        .into_iter()
        .filter(|says| !says.is_empty());
    let about = parts::honest(&about.collect::<Vec<_>>().join(" · "));
    let name = row()
        .w_full()
        .flex_wrap()
        .gap(8.)
        .items_center()
        .child(
            text(parts::honest(title(lang, app)))
                .font(look::TITLE)
                .color(on.ink)
                .role("heading")
                .wrap_anywhere()
                .max_w_full(),
        )
        .children(app.builtin.then(|| seal(on)))
        .children(mark(on, app));
    let who = row().gap(14.).items_center().child(tile(app, size)).child(
        col()
            .grow(1.)
            .w(0.)
            .child(name)
            .children((!about.is_empty()).then(|| lines(about, on.mute).wrap_anywhere())),
    );
    let buttons = buttons(s, on, app);
    if is_beside {
        row()
            .w_full()
            .gap(20.)
            .items_center()
            .child(who.grow(1.).w(0.))
            .child(buttons)
    } else {
        col().w_full().gap(14.).child(who.w_full()).child(buttons)
    }
}

fn buttons(s: &Screen, on: &Ground, app: &AppItem) -> El {
    let lang = on.lang;
    let goes = s.shell.disconnects_app(&app.id);
    let types = app.sign_in == SignIn::Key && s.studio.market.types_key;
    let can = s.connects_apps() && s.shell.connecting(Some(&app.id)).is_none() && !types && !goes;
    let connect = |word: &'static str, kind, icon| {
        let id = app.id.clone();
        parts::button(on, kind, lang.text(word))
            .small()
            .icon(icon)
            .on_press(move |s: &mut Screen, tx: &mut Tx| s.connects(&id, tx))
            .build()
            .key(CONNECT)
    };
    let connect = match app.state {
        _ if !can => None,
        AppState::Off if !is_there(app) => Some(connect("เชื่อมต่อ", Kind::First, &icons::NEW)),
        AppState::SignIn => Some(connect("เชื่อมใหม่", Kind::First, &icons::AGAIN)),
        _ => None,
    };
    let away = is_there(app).then(|| {
        parts::button(on, Kind::Danger, lang.text("เลิกเชื่อม"))
            .small()
            .off(goes)
            .on_press(super::asks_to_disconnect)
            .build()
    });
    row().gap(8.).items_center().children(connect).children(away)
}

/// What there is to do or to see while the app is being connected, and why it was not.
fn connecting(s: &Screen, on: &Ground, app: &AppItem) -> Option<El> {
    let lang = on.lang;
    if let Some(one) = s.shell.connecting(Some(&app.id)) {
        return Some(waiting(on, one, app.sign_in != SignIn::Browser));
    }
    let refusal = s.shell.app_refusal(Some(&app.id));
    let why = refusal.filter(|refusal| refusal.what == AppOrder::Connect);
    let market = &s.studio.market;
    if app.sign_in == SignIn::Key && market.types_key {
        let why = market.odd_key.map(|why| lang.text(why).to_owned());
        let refused = refusal.filter(|refusal| refusal.what == AppOrder::Connect);
        let why = why.or_else(|| refused.map(|refusal| reason(lang, &refusal.why)));
        return Some(key(s, on, app, why));
    }
    why.map(|refusal| refused(on, &refusal.why))
}

/// The field of the key, with what is wrong below it.
fn key(s: &Screen, on: &Ground, app: &AppItem, why: Option<String>) -> El {
    let lang = on.lang;
    let key = &s.studio.market.key;
    let label = lang.key_of(&parts::honest(title(lang, app)));
    let (line, edge) = if key.is_focused() { (2., on.ink) } else { (1., on.edge) };
    let field = rune::secret_input(key, look::TEXT)
        .label(label.clone())
        .placeholder(lang.text(words::KEY_HINT), on.mute)
        .color(on.ink)
        .on_secret_edit(Screen::app_key)
        .on_input_paste(|s: &mut Screen, pasted: &ClipboardContent, tx: &mut Tx| s.is_odd_app_key(pasted.text(), tx))
        .on_input_change(|s: &mut Screen, _: &mut Tx| s.studio.market.odd_key = None)
        .on_drop_text(|s: &mut Screen, text: &str, tx: &mut Tx| {
            if !s.is_odd_app_key(text, tx) {
                s.app_key().paste(text);
            }
        })
        .on_submit(Screen::connects_with_key);
    let field = row()
        .grow(1.)
        .min_w(180.)
        .radius(look::radius::FIELD)
        .fill(on.field)
        .border(line, edge)
        .child(field.key(KEY).grow(1.).w(0.).px(14.).py(6.));
    let connect = parts::button(on, Kind::First, lang.text("เชื่อมต่อ"))
        .small()
        .off(key.is_empty())
        .on_press(Screen::connects_with_key)
        .build()
        .key(CONNECT);
    col()
        .key("types-key")
        .w_full()
        .max_w(520.)
        .gap(6.)
        .child(strong(label, on.ink).a11y_hidden())
        .child(
            row()
                .w_full()
                .flex_wrap()
                .gap(8.)
                .items_center()
                .child(field)
                .child(connect),
        )
        .children(why.map(|why| lines(why, on.bad).wrap_anywhere()))
}

// ---- its tools ----

fn rule(on: &Ground) -> El {
    el().w_full().h(1.).fill(on.line)
}

/// In the place of the tools until they are told.
fn unread(s: &Screen, on: &Ground, app: &AppItem) -> El {
    let failed = s.shell.app_refusal(Some(&app.id));
    if failed.is_some_and(|refusal| refusal.what == AppOrder::Load) {
        return el(); // why is told below the page
    }
    lines(on.lang.text("กำลังโหลดเครื่องมือ"), on.mute).role("status")
}

/// The tools that only read, and all others with those that come later.
fn tools(s: &Screen, on: &Ground, app: &AppItem, detail: &AppDetail, wide: f32) -> El {
    let lang = on.lang;
    let name = parts::honest(title(lang, app));
    let (reads, writes): (Vec<_>, Vec<_>) = detail.tools.iter().partition(|tool| tool.reads);
    let part = |name: &str, hint: String, all: Vec<El>| {
        let rows = all.into_iter().flat_map(|row| [rule(on), row]);
        col()
            .w_full()
            .child(group(on, name))
            .child(lines(hint, on.mute).mb(6.))
            .children(rows)
    };
    let one = |tool: &&AppTool| one(s, on, app, Some(tool), wide);
    let reads = (!reads.is_empty()).then(|| {
        let hint = lang.changes_nothing(&name);
        part(lang.text("อ่าน"), hint, reads.iter().map(one).collect())
    });
    let later = self::one(s, on, app, None, wide);
    let hint = lang.text("เครื่องมือที่ Waja ไม่รู้ว่าอ่านอย่างเดียว นับเป็นเขียนเสมอ");
    let writes = writes.iter().map(one).chain([later]).collect();
    let writes = part(lang.text("เขียน"), hint.to_owned(), writes);
    let none = detail.tools.is_empty().then(|| {
        let says = if s.shell.refreshes_app(&app.id) {
            "กำลังอ่านรายการเครื่องมือจากแอป"
        } else {
            "แอปยังไม่ได้บอกว่ามีเครื่องมืออะไร"
        };
        lines(lang.text(says), on.mute).role("status")
    });
    col().w_full().gap(22.).children(none).children(reads).child(writes)
}

/// A tool with its level, or without one those that the app gets later.
fn one(s: &Screen, on: &Ground, app: &AppItem, tool: Option<&AppTool>, wide: f32) -> El {
    let lang = on.lang;
    let name = tool.map_or_else(|| lang.text(LATER).to_owned(), |tool| parts::honest(&tool.title));
    let code = tool.map(|tool| parts::honest(&tool.name)).filter(|code| *code != name);
    let key = tool.map_or_else(|| "later".to_owned(), |tool| format!("tool-{}", tool.name));
    let own = tool.map(|tool| tool.name.clone());
    let level = s.shell.app_level(&app.id, own.as_deref()).unwrap_or(Level::Ask);
    let levels = one_of(on, &key, &name, &LEVELS, level, move |s, level, tx| {
        s.sets_level(own.as_deref(), level, tx)
    });
    let words = col()
        .child(strong(name, on.ink).wrap_anywhere().w_full())
        .children(code.map(|code| {
            text(code)
                .font(look::META.mono())
                .color(on.mute)
                .wrap_anywhere()
                .w_full()
        }));
    let words = match tool
        .map(|tool| parts::honest(&tool.says))
        .filter(|says| !says.is_empty())
    {
        Some(says) => words.help(says),
        None => words,
    };
    let line = if wide >= LEVEL_BESIDE {
        row().gap(12.).items_center().child(words.grow(1.).w(0.)).child(levels)
    } else {
        col().gap(8.).items_start().child(words.w_full()).child(levels)
    };
    line.key(format!("row-{key}")).w_full().py(9.)
}

// ---- who has it ----

fn who(s: &Screen, on: &Ground, app: &AppItem) -> El {
    let lang = on.lang;
    let all = s.shell.agents().unwrap_or_default().iter();
    let all = all.filter(|agent| agent.broken.is_none());
    let rows = all.filter_map(|agent| {
        let has = s.shell.app_used_by(&app.id, &agent.id);
        if agent.hidden && !has {
            return None;
        }
        let rules = agent.settings.apps.get(&app.id).and_then(|rules| rules.as_object());
        let note = match app.asks {
            _ if !has => "ยังไม่ได้ให้",
            _ if rules.is_some_and(|rules| !rules.is_empty()) => "ตั้งไว้เข้มกว่าแอป",
            Some(all) => asks(all),
            None => "",
        };
        let (name, _) = agents::who(s, Some(&agent.id), &agent.id);
        let id = agent.id.clone();
        let turns = switch(on, name, lang.text(note), has).on_press(move |s: &mut Screen, tx: &mut Tx| {
            let has = s.studio.market.app.as_deref();
            let has = has.is_some_and(|app| s.shell.app_used_by(app, &id));
            let agents = [(id.clone(), !has)].into();
            s.sets_app(
                AppSet {
                    agents,
                    ..Default::default()
                },
                tx,
            );
        });
        let row = row()
            .key(format!("who-{}", agent.id))
            .w_full()
            .min_h(46.)
            .gap(10.)
            .items_center()
            .child(agents::face(s, Some(&agent.id), &agent.id, 28.))
            .child(
                col()
                    .grow(1.)
                    .w(0.)
                    .child(strong(name.to_owned(), on.ink).truncate().w_full())
                    .child(
                        text(lang.text(note))
                            .font(look::META)
                            .color(on.mute)
                            .truncate()
                            .w_full(),
                    )
                    .a11y_hidden(),
            )
            .child(turns.fill(rune::Color::TRANSPARENT));
        Some(row)
    });
    card(on)
        .px(16.)
        .pt(12.)
        .pb(10.)
        .child(group(on, lang.text("ใครใช้ได้")))
        .child(
            text(lang.text("Waja ใช้ได้ทุกแอปที่เชื่อมไว้"))
                .font(look::META)
                .color(on.mute)
                .wrap()
                .w_full()
                .mb(4.),
        )
        .children(rows)
}

fn card(on: &Ground) -> El {
    col()
        .w_full()
        .radius(look::radius::FIELD)
        .fill(look::toward(on.paper, on.field, 0.45))
        .border(1., on.line)
}

/// Where what opens the app is kept, and who does not see it.
fn keeps(on: &Ground) -> El {
    card(on).px(16.).py(14.).child(
        row()
            .w_full()
            .gap(9.)
            .items_start()
            .child(rune::icon(&icons::SHIELD, 16.).color(on.mute).a11y_hidden().mt(2.))
            .child(
                lines(on.lang.text("กุญแจเข้าระบบเก็บในเครื่องนี้ โมเดลและเอเจนต์ไม่เห็น"), on.ink)
                    .grow(1.)
                    .w(0.),
            ),
    )
}

/// The way to what its maker says of it, such as how to get a key.
fn help(on: &Ground, app: &AppItem, detail: &AppDetail) -> Option<El> {
    let url = detail.help.clone().filter(|url| crate::link::opens(url))?;
    let name = on.lang.guide_of(&parts::honest(title(on.lang, app)));
    let link = row()
        .role("link")
        .label(name.clone())
        .focusable(true)
        .tab_always(true)
        .hover_group()
        .h(28.)
        .gap(6.)
        .items_center()
        .radius(look::radius::SMALL)
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.act(Action::OpenLink { url: url.clone() }, tx))
        .child(rune::icon(&icons::WORLD, 14.).color(on.icon_mute()).a11y_hidden())
        .child(small(name, on.mute).group_color(on.ink));
    Some(row().child(link))
}

/// Why something was not done, where it is seen wherever the page is scrolled to.
fn why(s: &Screen, on: &Ground, app: &AppItem, pad: f32) -> Option<El> {
    let refusal = s.shell.app_refusal(Some(&app.id));
    let refusal = refusal.filter(|refusal| refusal.what != AppOrder::Connect);
    let broken = app.why.as_deref().filter(|_| app.state == AppState::Broken);
    let (why, what) = match (refusal, broken) {
        (Some(refusal), _) => (&*refusal.why, Some(refusal.what)),
        (None, broken) => (broken?, None),
    };
    let reads = what == Some(AppOrder::Refresh);
    let says = reason(on.lang, why);
    let says = if reads { on.lang.not_refreshed(&says) } else { says };
    let again = matches!(what, Some(AppOrder::Load | AppOrder::Refresh)).then(|| {
        let id = app.id.clone();
        parts::button(on, Kind::Plain, on.lang.text(words::AGAIN))
            .low()
            .on_press(move |s: &mut Screen, tx: &mut Tx| {
                let (id, fresh) = (id.clone(), true);
                s.act(Action::LoadApp { id, fresh }, tx);
            })
            .build()
    });
    let line = row()
        .key("why")
        .w_full()
        .max_w(WIDEST)
        .py(12.)
        .gap(10.)
        .items_center()
        .child(parts::icon(&icons::WARNING, if reads { on.mute } else { on.bad }))
        .child(
            el().grow(1.)
                .w(0.)
                .max_h(84.)
                .scroll(ScrollSpec::default())
                .child(lines(says, on.ink).wrap_anywhere().selectable(true)),
        )
        .children(again);
    let foot = col()
        .w_full()
        .items_center()
        .child(rule(on))
        .child(col().w_full().px(pad).items_center().child(line));
    Some(foot)
}
