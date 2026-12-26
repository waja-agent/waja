//! The part of the form that gives an agent apps, and sets their tools stricter than they are for all.
use super::{Field, Form, page::ROOM};
use crate::{
    look::Ground,
    shell::{Action, AppOrder},
    views::{
        market::{self, one_of, tile},
        parts::{self, Kind, icons, lines, small, strong},
        setup::switch,
        studio::View,
        window::Screen,
    },
};
use rune::{El, ScrollSpec, Tx, col, el, row, text};
use rune_kit::ScrollBar;
use serde_json::{Value, json};
use waja_protocol::{AppItem, AppState, AppTool, Level};

/// The tools of an app scroll in so much room, which ends within one of them when there are more.
const TOOLS: f32 = 300.;

/// What an agent has set for a tool of an app: nothing, or something stricter.
fn rule(form: &Form, app: &str, tool: &str) -> Option<Level> {
    match form.settings.apps.get(app)?.get(tool)?.as_str()? {
        "ask" => Some(Level::Ask),
        "off" => Some(Level::Off),
        _ => None,
    }
}

impl Screen {
    /// Gives the agent an app, or takes it away with all that was set for it.
    fn choose_app(&mut self, id: &str) {
        self.choose_for_agent(|settings| {
            if settings.apps.shift_remove(id).is_none() {
                settings.apps.insert(id.to_owned(), json!({}));
            }
        });
        if let Some(form) = &mut self.studio.form {
            form.unfolds.take_if(|open| open == id);
        }
    }

    fn unfold_app(&mut self, id: &str, tx: &mut Tx) {
        let Some(form) = &mut self.studio.form else { return };
        if form.unfolds.take_if(|open| open == id).is_some() {
            return;
        }
        form.unfolds = Some(id.to_owned());
        let (id, fresh) = (id.to_owned(), false);
        self.act(Action::LoadApp { id, fresh }, tx);
    }

    /// Without a level it is as the app has it.
    fn choose_rule(&mut self, app: &str, tool: &str, level: Option<Level>) {
        self.choose_for_agent(|settings| {
            let Some(rules) = settings.apps.get_mut(app).and_then(Value::as_object_mut) else {
                return;
            };
            match level {
                Some(level) => drop(rules.insert(tool.to_owned(), json!(level.code()))),
                None => drop(rules.shift_remove(tool)),
            }
        });
    }
}

pub(super) fn apps(s: &Screen, on: &Ground, form: &Form) -> El {
    let lang = on.lang;
    let all = s.shell.apps();
    let there: Vec<&AppItem> = all
        .unwrap_or_default()
        .iter()
        .filter(|app| app.state != AppState::Off)
        .collect();
    let body = match (&*there, s.shell.no_apps()) {
        ([], Some(why)) => col().child(lines(parts::honest(why), on.mute).wrap_anywhere()),
        ([], None) if all.is_none() => col().child(small(lang.text("กำลังโหลดแอป"), on.mute).role("status")),
        ([], None) => col()
            .gap(8.)
            .items_start()
            .child(small(lang.text("ยังไม่ได้เชื่อมแอป"), on.mute))
            .child(
                parts::button(on, Kind::Plain, lang.text("เปิด Marketplace"))
                    .low()
                    .icon(&icons::MARKET)
                    .on_press(|s: &mut Screen, tx: &mut Tx| s.visit(View::Market, tx))
                    .build()
                    .key(Field::Apps.key()),
            ),
        (there, _) => col()
            .gap(4.)
            .children(there.iter().enumerate().map(|(n, app)| one(s, on, form, app, n == 0))),
    };
    let inside = if there.is_empty() { ROOM } else { 0. };
    col()
        .ml(-ROOM)
        .mr(-ROOM)
        .py(11.)
        .gap(6.)
        .child(row().px(ROOM).child(strong(lang.text("แอป"), on.ink)))
        .child(body.w_full().px(inside))
}

/// An app with its switch. The one that the agent has can be unfolded.
fn one(s: &Screen, on: &Ground, form: &Form, app: &AppItem, first: bool) -> El {
    let lang = on.lang;
    let name = parts::honest(market::title(lang, app));
    let rules = form.settings.apps.get(&app.id);
    let has = rules.is_some();
    let stricter = rules.and_then(Value::as_object).is_some_and(|rules| !rules.is_empty());
    let note = match app.asks {
        _ if stricter => "ตั้งไว้เข้มกว่าแอป",
        _ if app.state == AppState::SignIn => "เข้าสู่ระบบหมดอายุ",
        _ if app.state == AppState::Broken => "ใช้ไม่ได้",
        Some(all) => market::asks(all),
        None => "",
    };
    let note = lang.text(note);
    let key = if first {
        Field::Apps.key().to_owned()
    } else {
        format!("agent-app-{}", app.id)
    };
    let own = app.id.clone();
    let turns = switch(on, &name, note, has)
        .key(key)
        .fill(rune::Color::TRANSPARENT)
        .on_press(move |s: &mut Screen| s.choose_app(&own));
    let line = row()
        .w_full()
        .min_h(40.)
        .pl(ROOM)
        .gap(10.)
        .items_center()
        .child(tile(app, 26.))
        .child(
            col()
                .grow(1.)
                .w(0.)
                .child(strong(name.clone(), on.ink).truncate().w_full())
                .child(
                    text(note.to_owned())
                        .font(crate::look::META)
                        .color(on.mute)
                        .truncate()
                        .w_full(),
                ),
        )
        .child(turns);
    let open = has && form.unfolds.as_deref() == Some(&app.id);
    let id = app.id.clone();
    let word = lang.text("ตั้งให้เข้มกว่า");
    let unfolds = has.then(|| {
        let arrow = if open { &icons::UNFOLDED } else { &icons::FOLD };
        row()
            .key(format!("stricter-{id}"))
            .role("button")
            .label(format!("{word} · {name}"))
            .expanded(open)
            .focusable(true)
            .tab_always(true)
            .h(26.)
            .ml(32. + ROOM)
            .pl(4.)
            .pr(8.)
            .gap(4.)
            .items_center()
            .radius(crate::look::radius::SMALL)
            .hover_fill(on.touched(on.paper))
            .on_press(move |s: &mut Screen, tx: &mut Tx| s.unfold_app(&id, tx))
            .child(rune::icon(arrow, 12.).color(on.icon_mute()).a11y_hidden())
            .child(small(word, on.mute).a11y_hidden())
    });
    col()
        .key(format!("app-{}", app.id))
        .w_full()
        .items_start()
        .child(line)
        .children(unfolds)
        .children(open.then(|| tools(s, on, form, app)))
}

/// The tools that the app has for all, each with what is stricter for this agent.
fn tools(s: &Screen, on: &Ground, form: &Form, app: &AppItem) -> El {
    let lang = on.lang;
    let room = |body: El| col().w_full().pl(36. + ROOM).pr(ROOM).py(6.).child(body);
    let Some(detail) = s.shell.app_detail(&app.id) else {
        let why = s.shell.app_refusal(Some(&app.id));
        let why = why.filter(|refusal| refusal.what == AppOrder::Load);
        return room(match why {
            Some(refusal) => lines(parts::honest(&refusal.why), on.bad).wrap_anywhere(),
            None => small(lang.text("กำลังโหลดเครื่องมือ"), on.mute).role("status"),
        });
    };
    let level = |tool: &AppTool| s.shell.app_level(&app.id, Some(&tool.name)).unwrap_or(tool.level);
    // nobody has one that is off for all
    let some: Vec<_> = detail
        .tools
        .iter()
        .map(|tool| (tool, level(tool)))
        .filter(|(_, level)| *level != Level::Off)
        .collect();
    if some.is_empty() {
        return room(small(lang.text("ไม่มีเครื่องมือที่เปิดอยู่"), on.mute).wrap());
    }
    let rows = some.into_iter().map(|(tool, level)| {
        let title = parts::honest(&tool.title);
        let asks = level == Level::Allow;
        let all = [
            Some((lang.text("ตามแอป"), None)),
            asks.then_some((lang.level(Level::Ask), Some(Level::Ask))),
            Some((lang.level(Level::Off), Some(Level::Off))),
        ];
        let all: Vec<_> = all.into_iter().flatten().collect();
        // one that asks as the app does is no stricter
        let now = rule(form, &app.id, &tool.name).filter(|rule| asks || *rule == Level::Off);
        let (id, name) = (app.id.clone(), tool.name.clone());
        let key = format!("rule-{}", tool.name);
        let choice = one_of(on, &key, &title, &all, now, move |s, level, _| {
            s.choose_rule(&id, &name, level)
        });
        col()
            .key(format!("row-{key}"))
            .w_full()
            .py(6.)
            .gap(5.)
            .items_start()
            .child(small(title.clone(), on.ink).wrap_anywhere().w_full())
            .child(choice)
    });
    let list = col()
        .key(format!("tools-{}", app.id))
        .w_full()
        .max_h(TOOLS)
        .pr(8.)
        .scroll(ScrollSpec::default())
        .children(rows)
        .scroll_bar_styled(on.bar());
    room(el().w_full().child(list))
}
