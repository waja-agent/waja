//! How the form is drawn: who the agent is and what it is told at the left, what it can do at the right, and
//! below both the buttons, which are always seen.
use super::{Field, Form, Note, Popup, WAYS, apps::apps};
use crate::{
    language::Language,
    look::{self, Ground},
    views::{
        agents::name_of,
        art, crew,
        parts::{self, Kind, icons, lines, small, strong},
        picker::{self, EFFORT, Sub},
        setup::switch,
        window::Screen,
    },
    words,
};
use rune::{Color, El, FocusGroupMove, Key, KeyEvent, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{Menu, MenuEntry, MenuItem, Placement, ScrollBar, TextArea, TextAreaMetrics, TextInput};
use waja_protocol::{AgentItem, Files, Runs};

/// The button that saves.
pub(super) const SAVE: &str = "save-agent";

const WIDEST: f32 = 928.;
/// From this width on what the agent can do stands beside the fields.
const TWO: f32 = 660.;
const APART: f32 = 32.;
/// Below it the choices of the look are smaller.
const NARROW: f32 = 400.;
/// Between two fields, and between a field and what is told of it.
const BETWEEN: f32 = 16.;
const BESIDE: f32 = 6.;
const TOLD: f32 = BESIDE + 21.;
const BROKEN: f32 = 86.;
/// Above the form, its heading with the room below it, and the row of the buttons.
const ABOVE: f32 = 58.;
const HEAD: f32 = 50.;
const FOOT: f32 = 61.;
const BELOW: f32 = 20.;
/// What the fields take beside the instructions, and the least and the usual height of those.
const FIELDS: f32 = 310.;
const LEAST: f32 = 180.;
const USUAL: f32 = 220.;

/// The names of [`art::FACES_OF`] and of [`art::TINTS`].
const FACES: [&str; 4] = ["กระต่าย", "แมว", "หมี", "จิ้งจอก"];
const COLORS: [&str; 8] = ["แดงอิฐ", "ส้ม", "เขียว", "เขียวอมฟ้า", "ฟ้า", "น้ำเงิน", "ม่วง", "เทา"];

/// So many agents can be begun from with one press, all in one line. The others are in a list.
fn beside(wide: f32) -> usize {
    if wide < NARROW { 2 } else { 3 }
}

/// So many models stand in the list itself, as in that of a chat.
const MODELS: usize = 4;

/// The word for what an agent is told. For a chat the same word is one line for a shell.
pub(in crate::views::agents) fn instructions(lang: Language) -> &'static str {
    if lang.english() {
        "Instructions"
    } else {
        "คำสั่ง"
    }
}

/// A note, in the language of the user.
pub(super) fn says(lang: Language, note: &Note) -> String {
    match note {
        Note::Failed(why) => parts::honest(lang.text(why)).to_string(),
        Note::Elsewhere => lang.text("มีการแก้เอเจนต์นี้จากที่อื่น").into(),
        Note::Newest => lang.text("ช่องที่คุณแก้ไว้ยังเป็นของคุณ ช่องอื่นเป็นค่าล่าสุดแล้ว").into(),
    }
}

/// `wide` is the room between the two sides of the page, which are `pad` wide each.
pub(in crate::views) fn page(s: &Screen, on: &Ground, form: &Form, (wide, pad): (f32, f32), height: f32) -> El {
    let wide = wide.min(WIDEST);
    let two = wide >= TWO;
    let body = col().w_full().max_w(WIDEST).child(head(s, on, form, wide));
    let body = if form.is_unread() {
        body.child(unread(on, form))
    } else {
        let room = height - ABOVE - HEAD - BELOW - FOOT;
        let left = if two { wide - APART - card_width(wide) } else { wide };
        // what is told takes from the instructions, so that the rest stays where it is
        let told = [
            (form.wrong.is_some(), TOLD),
            (form.no_draft.is_some(), TOLD),
            (form.broken.is_some(), BROKEN),
        ];
        let told: f32 = told.iter().filter(|(told, _)| *told).map(|(_, high)| high).sum();
        let high = if two { (room - FIELDS - told).max(LEAST) } else { USUAL };
        let fields = fields(s, on, form, left, high);
        let card = card(s, on, form);
        let columns = if two {
            row()
                .w_full()
                .gap(APART)
                .items_stretch()
                .child(fields.grow(1.).w(0.))
                .child(card.w(card_width(wide)))
        } else {
            col().w_full().gap(24.).child(fields).child(card)
        };
        body.children(form.broken.as_deref().map(|why| broken(on, why, !form.is_lost())))
            .child(columns)
    };
    col()
        .w_full()
        .h_full()
        // a field would take it to let go of the keyboard
        .on_key_preview(|s: &mut Screen, event: &KeyEvent, tx: &mut Tx| {
            event.key == Key::Escape && s.escapes_agent_form(tx)
        })
        .child(row().w_full().h(48.).window_drag())
        .child(
            col()
                .key("agent-form")
                .w_full()
                .grow(1.)
                .min_h(0.)
                .px(pad)
                .pt(ABOVE - 48.)
                .pb(BELOW)
                .items_center()
                .scroll(ScrollSpec::default())
                .child(body)
                .scroll_bar_styled(on.bar()),
        )
        .children((!form.is_unread()).then(|| foot(on, form, wide, pad)))
}

fn card_width(wide: f32) -> f32 {
    (wide * 0.4).clamp(300., 372.)
}

fn head(s: &Screen, on: &Ground, form: &Form, wide: f32) -> El {
    let two = wide >= TWO;
    let lang = on.lang;
    let back = parts::button(on, Kind::Plain, lang.text("กลับ"))
        .ghost()
        .round(&icons::BACK)
        .on_press(|s: &mut Screen, tx: &mut Tx| s.leave_agent_form(tx))
        .build();
    let title = match &form.id {
        None => lang.text("สร้างเอเจนต์").to_owned(),
        // before it is read, as the list has it
        Some(id) if form.is_unread() => lang.edits(s.shell.agent(id).map_or(id, |agent| name_of(s, agent))),
        Some(_) => lang.edits(&form.before.1.name),
    };
    let title = row().grow(1.).min_w(0.).gap(4.).items_center().child(back).child(
        text(title)
            .font(look::TITLE)
            .color(on.ink)
            .role("heading")
            .truncate()
            .shrink()
            .min_w(0.),
    );
    let from = form.id.is_none().then(|| from(s, on, wide)).flatten();
    let head = if two {
        row().h(36.).gap(16.).items_center().child(title).children(from)
    } else {
        col().gap(10.).child(title.w_full()).children(from)
    };
    head.w_full().mb(HEAD - 36.)
}

/// Those that a new agent can begin from: the own ones of the user first.
fn beginnings(s: &Screen) -> Vec<&AgentItem> {
    let all = s.shell.agents().unwrap_or_default().iter();
    let mut all: Vec<&AgentItem> = all.filter(|agent| agent.broken.is_none() && !agent.hidden).collect();
    all.sort_by_key(|agent| agent.builtin);
    all
}

const FROM: &str = "agent-from";

fn from(s: &Screen, on: &Ground, wide: f32) -> Option<El> {
    let lang = on.lang;
    let so_many = beside(wide);
    let all = beginnings(s);
    if all.is_empty() {
        return None;
    }
    let some = all.iter().take(so_many).map(|agent| {
        let id = agent.id.clone();
        let fill = on.said();
        row()
            .key(format!("from-{id}"))
            .role("button")
            .label(name_of(s, agent))
            .focusable(true)
            .tab_always(true)
            .h(28.)
            .max_w(150.)
            .pl(5.)
            .pr(12.)
            .gap(7.)
            .items_center()
            .radius(14.)
            .fill(fill)
            .hover_fill(on.touched(fill))
            .press_fill(on.pressed(fill))
            .on_press(move |s: &mut Screen, tx: &mut Tx| s.begin_from(&id, tx))
            .child(art::agent(s, &agent.id, &agent.settings.look, 20.))
            .child(strong(name_of(s, agent), on.ink).truncate().shrink().min_w(0.))
    });
    let more = (all.len() > so_many).then(|| {
        let button = parts::button(on, Kind::Plain, lang.text("เอเจนต์ตัวอื่น"))
            .ghost()
            .round(&icons::MORE)
            .on_press(move |s: &mut Screen, tx: &mut Tx| s.opens_popup(Popup::Others { after: so_many }, tx))
            .build();
        Menu::new(FROM).trigger(button).build_trigger(&on.kit)
    });
    let line = row()
        .key("from")
        .role("group")
        .label(lang.text("เริ่มจาก"))
        .flex_wrap()
        .gap(8.)
        .items_center()
        .child(small(lang.text("เริ่มจาก"), on.mute))
        .children(some)
        .children(more);
    Some(line)
}

/// In the place of the fields until the agent is read, or why it is not.
fn unread(on: &Ground, form: &Form) -> El {
    let lang = on.lang;
    let (Some(note), Some((id, reads))) = (&form.note, &form.reads) else {
        return el().role("status").label(lang.text("กำลังโหลดเอเจนต์"));
    };
    let (id, reads) = (id.clone(), reads.clone());
    let again = parts::button(on, Kind::Plain, lang.text(words::AGAIN))
        .small()
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.read_agent(id.clone(), reads.clone(), tx))
        .build();
    row()
        .w_full()
        .gap(10.)
        .items_center()
        .child(parts::icon(&icons::WARNING, on.mute))
        .child(lines(says(lang, note), on.ink).wrap_anywhere().grow(1.).w(0.))
        .child(again)
}

/// Why the files of the agent cannot be used, and what saving would do then, if that is the next thing here.
pub(in crate::views::agents) fn broken(on: &Ground, why: &str, saves: bool) -> El {
    let lang = on.lang;
    let named = |(file, _): &(&str, &str)| file.contains('.') && !file.contains(char::is_whitespace);
    let (file, why) = why.split_once(": ").filter(named).unwrap_or(("agent.json", why));
    let why = format!("{}: {}", lang.cannot_use(file), parts::honest(why));
    let means = lang.text("เมื่อบันทึก Waja จะเขียนไฟล์ใหม่ตามที่เห็นในหน้านี้");
    row()
        .key("broken")
        .w_full()
        .mb(20.)
        .px(14.)
        .py(12.)
        .gap(10.)
        .items_start()
        .radius(look::radius::FIELD)
        .fill(on.tag(true))
        .child(parts::icon(&icons::WARNING, on.bad))
        .child(
            col()
                .grow(1.)
                .w(0.)
                .child(lines(why, on.ink).wrap_anywhere())
                .children(saves.then(|| lines(means, on.ink))),
        )
}

// ---- who it is, and what it is told ----

fn fields(s: &Screen, on: &Ground, form: &Form, wide: f32, high: f32) -> El {
    let lang = on.lang;
    let busy = form.is_busy();
    let wrong = |field| {
        let wrong = form.wrong.as_ref().filter(|(wrong, _)| *wrong == field);
        wrong.map(|(_, why)| why.as_str())
    };
    let one_line = |field: Field, edit: &rune::TextEdit, name: &'static str, hint: &'static str| {
        TextInput::new(edit)
            .label(name)
            .description(wrong(field).unwrap_or(hint))
            .invalid(wrong(field).is_some())
            .read_only(busy)
            .width(None)
            .on_change(move |s: &mut Screen, _: &mut Tx| s.agent_typed(field))
    };
    let name = one_line(Field::Name, &form.name, lang.text("ชื่อ"), "")
        .on_edit_opt(|s: &mut Screen| Some(&mut s.studio.form.as_mut()?.name));
    let about = lang.text("หนึ่งบรรทัด เอเจนต์ตัวอื่นอ่านบรรทัดนี้ก่อนส่งงานให้");
    let job = one_line(Field::Job, &form.job, lang.text("หน้าที่"), about)
        .on_edit_opt(|s: &mut Screen| Some(&mut s.studio.form.as_mut()?.job));
    let every = lang.text("ใช้กับทุกแชทของเอเจนต์นี้");
    let mut kit = on.kit.clone();
    kit.metrics.text_area = Some(TextAreaMetrics {
        style: look::BUBBLE,
        padding: 14., // its words begin where those of the fields above do
    });
    let told = TextArea::new(&form.instructions)
        .label(instructions(lang))
        .description(wrong(Field::Instructions).unwrap_or(every))
        .invalid(wrong(Field::Instructions).is_some())
        .read_only(busy)
        .return_inserts_newline(true)
        .width(None)
        // as high as there is room, whatever stands in it: more than that scrolls
        .rows(usize::from(u8::MAX))
        .max_height(high)
        .scroll_bar_styled(on.bar())
        .on_edit_opt(|s: &mut Screen| Some(&mut s.studio.form.as_mut()?.instructions))
        .on_change(|s: &mut Screen, _: &mut Tx| s.agent_typed(Field::Instructions))
        .build(&kit)
        .fill(on.field);
    let below = |field| wrong(field).map(|why| lines(why.to_owned(), on.bad).mt(BESIDE));
    let label = |name: &'static str, hint: &'static str| {
        row()
            .w_full()
            .mb(BESIDE)
            .gap(8.)
            .items_start()
            .a11y_hidden()
            .child(strong(name, on.ink))
            .child(text(hint).font(look::META).color(on.mute).wrap().grow(1.).w(0.).pt(2.))
    };
    let beside = wide >= 440.;
    let top = row()
        .w_full()
        .gap(8.)
        .items_center()
        .child(
            label(instructions(lang), if beside { every } else { "" })
                .mb(0.)
                .grow(1.)
                .w(0.),
        )
        .child(draft(on, form));
    col()
        .child(looks(s, on, form, wide))
        .child(label(lang.text("ชื่อ"), "").mt(BETWEEN))
        .child(parts::field(on, name).key(Field::Name.key()))
        .children(below(Field::Name))
        .child(label(lang.text("หน้าที่"), about).mt(BETWEEN))
        .child(parts::field(on, job).key(Field::Job.key()))
        .children(below(Field::Job))
        .child(top.mt(BETWEEN))
        .children((!beside).then(|| {
            text(every)
                .font(look::META)
                .color(on.mute)
                .wrap()
                .w_full()
                .a11y_hidden()
        }))
        .children(form.no_draft.clone().map(|why| lines(why, on.bad).wrap_anywhere()))
        .child(told.key(Field::Instructions.key()).mt(BESIDE))
        .children(below(Field::Instructions))
}

/// What the button sends is told with it: nothing else goes out.
fn draft(on: &Ground, form: &Form) -> El {
    let lang = on.lang;
    let drafts = form.drafts();
    let name = if drafts {
        "กำลังร่าง"
    } else {
        "ให้ Waja ช่วยร่าง"
    };
    let sends = lang.text("ส่งชื่อกับหน้าที่ไปให้โมเดลของคุณร่างคำสั่ง");
    let button = parts::button(on, Kind::Plain, lang.text(name))
        .ghost()
        .icon(&icons::SPARK)
        .on_press(|s: &mut Screen, tx: &mut Tx| s.draft_agent(tx))
        .build()
        .key("draft-agent")
        .description(sends);
    if drafts {
        button.opacity(0.6)
    } else {
        button.help(sends)
    }
}

/// The face and the colour: what is chosen, large, and what can be.
fn looks(s: &Screen, on: &Ground, form: &Form, wide: f32) -> El {
    let lang = on.lang;
    let narrow = wide < NARROW;
    let look = &form.settings.look;
    let id = form.id.as_deref();
    let chosen = |word: &str, one: fn(&str, &waja_protocol::Look) -> usize| match id {
        // it has one all the same, by its id
        Some(id) => Some(one(id, look)),
        None => (!word.is_empty()).then(|| one("", look)),
    };
    let (face, color) = (chosen(&look.face, art::face), chosen(&look.color, art::color));
    let size = if narrow { 64. } else { 84. };
    let now = if face.is_some() {
        art::agent(s, id.unwrap_or_default(), look, size)
    } else {
        el().size(size, size)
            .center()
            .radius(size / 2.)
            .fill(on.said())
            .a11y_hidden()
            .child(rune::icon(&icons::BOT, size * 0.4).color(on.icon_mute()))
    };
    let radio = |name: &'static str, key: String, checked: bool| {
        el().key(key)
            .role("radio")
            .label(lang.text(name))
            .checked(checked)
            .focusable(true)
            .tab_always(true)
            .center()
    };
    let faces = FACES.iter().enumerate().map(|(n, name)| {
        let is = face == Some(n);
        let ring = if is { on.selection() } else { Color::TRANSPARENT };
        radio(name, format!("face-{n}"), is)
            .size(44., 44.)
            .radius(look::radius::FIELD)
            .border(2., ring)
            .hover_fill(on.touched(on.paper))
            .on_press(move |s: &mut Screen| s.choose_look(Some(n), None))
            .child(crew::face(&s.crew, n, 34.))
    });
    let (button, disc) = if narrow { (28., 20.) } else { (32., 24.) };
    let colors = COLORS.iter().enumerate().map(|(n, name)| {
        let is = color == Some(n);
        let ring = if is { on.ink } else { Color::TRANSPARENT };
        radio(name, format!("color-{n}"), is)
            .size(button, button)
            .radius(button / 2.)
            .border(2., ring)
            .hover_fill(on.touched(on.paper))
            .on_press(move |s: &mut Screen| s.choose_look(None, Some(n)))
            .child(art::disc(n, disc))
    });
    let group = |name: &'static str| {
        row()
            .role("radiogroup")
            .label(lang.text(name))
            .focus_group()
            .items_center()
    };
    let faces = group("ตัวละคร")
        .gap(4.)
        .on_focus_group_move(|s: &mut Screen, to: FocusGroupMove, _: &mut Tx| s.choose_look(Some(to.index), None))
        .children(faces);
    let colors = group("สี")
        .gap(if narrow { 3. } else { 2. })
        .on_focus_group_move(|s: &mut Screen, to: FocusGroupMove, _: &mut Tx| s.choose_look(None, Some(to.index)))
        .children(colors);
    row()
        .w_full()
        .gap(if narrow { 12. } else { 14. })
        .items_center()
        .child(now)
        .child(
            col()
                .gap(6.)
                .child(faces)
                .child(colors.ml(if narrow { 0. } else { 6. })),
        )
}

// ---- what it can do ----

fn card(s: &Screen, on: &Ground, form: &Form) -> El {
    let lang = on.lang;
    let settings = &form.settings;
    let line = || el().w_full().h(1.).fill(on.line);
    let model = {
        let id = settings.model.id.as_str();
        let name = if id.is_empty() {
            lang.text("ค่าหลัก")
        } else {
            picker::name(id)
        };
        let effort = effort(&settings.model.effort);
        let value = if settings.model.effort.is_empty() {
            name.to_owned()
        } else {
            format!("{name} · {effort}")
        };
        let hint = lang.text(if id.is_empty() {
            "ตามค่าหลักของ Waja"
        } else {
            "เลือกไว้ให้เอเจนต์นี้"
        });
        let open = matches!(form.popup, Some(Popup::Models(_)));
        let name = lang.text(words::MODEL);
        setting(on, name, hint, drops(on, MODEL, name, value, open, Popup::Models(None)))
    };
    let by_claude = settings.runs == Runs::Claude;
    let works = lang.text("ทำงานด้วย");
    let means = lang.text(if by_claude {
        "ใช้เมื่อหัวหน้าทีมส่งงานให้ และไม่ได้ใช้ทักษะกับแอปของ Waja แชทกับเอเจนต์นี้โดยตรงยังใช้โมเดลของ Waja"
    } else {
        "โมเดลที่เลือกด้านล่าง"
    });
    let open = form.popup == Some(Popup::Runs);
    let program = drops(on, RUNS, works, program(settings.runs).into(), open, Popup::Runs);
    let program = setting(on, works, means, program);
    let shut = (by_claude && s.shell.lets_claude() == Some(false)).then(|| {
        let why = "ยังไม่ได้เปิดให้เอเจนต์ใช้ Claude Code บันทึกเอเจนต์นี้ แล้วเปิดใน ตั้งค่า → ผู้ให้บริการ";
        let why = text(lang.text(why)).font(look::META).color(on.bad).wrap().w_full();
        row().key("agent-claude-off").role("status").w_full().pb(12.).child(why)
    });
    let edits = lang.text("แก้ไฟล์และรันคำสั่ง");
    let means = lang.text("เมื่อคุณเลือกอนุญาตทุกคำสั่ง ตัวนี้รันได้ทุกอย่างที่บัญชีของคุณทำได้");
    let files = switch(on, edits, means, settings.files == Files::Edit)
        .key(Field::Files.key())
        .mr(-ROOM)
        .on_press(|s: &mut Screen| {
            s.choose_for_agent(|settings| {
                settings.files = match settings.files {
                    Files::Edit => Files::Read,
                    Files::Read => Files::Edit,
                }
            })
        });
    let own = lang.text("ความจำของตัวเอง");
    let keeps = lang.text("จำข้ามแชท ข้อที่จดเองรอคุณยืนยันก่อน");
    let memory = switch(on, own, keeps, settings.memory)
        .key(Field::Memory.key())
        .mr(-ROOM)
        .on_press(|s: &mut Screen| s.choose_for_agent(|settings| settings.memory = !settings.memory));
    let asks = lang.text("การอนุมัติ");
    let way = WAYS.iter().find(|(way, _)| *way == settings.approve);
    let way = lang.text(way.map_or("", |(_, name)| name)).to_owned();
    let approve = drops(
        on,
        APPROVE,
        asks,
        way,
        form.popup == Some(Popup::Approve),
        Popup::Approve,
    );
    let note = row()
        .w_full()
        .px(14.)
        .py(10.)
        .gap(10.)
        .items_start()
        .radius(look::radius::ROW)
        .fill(on.said())
        .child(rune::icon(&icons::SHIELD, 16.).color(on.mute).a11y_hidden().mt(1.))
        .child(
            text(lang.text("ค่าในช่องนี้บังคับจริงใน Core สิ่งที่ปิดไว้ โมเดลจะไม่เห็นและเรียกใช้ไม่ได้"))
                .font(look::META)
                .color(on.ink)
                .wrap()
                .grow(1.)
                .w(0.),
        );
    col()
        .w_full()
        .px(18.)
        .pt(14.)
        .pb(14.)
        .radius(look::radius::CARD)
        .fill(look::toward(on.paper, on.field, 0.45))
        .border(1., on.line)
        .child(
            text(lang.text("ทำอะไรได้บ้าง"))
                .role("heading")
                .font(look::strong(look::TEXT))
                .color(on.ink)
                .wrap()
                .w_full(),
        )
        .child(program)
        .children(shut)
        .child(line())
        .children((!by_claude).then(|| model.key("model")))
        .children((!by_claude).then(|| line().key("below-model")))
        .child(skills(s, on, form))
        .child(line())
        .child(apps(s, on, form))
        .child(line())
        .child(setting(on, edits, means, files))
        .child(line())
        .child(setting(on, own, keeps, memory))
        .child(line())
        .child(setting(on, asks, lang.text("ตามโหมดของแชท หรือเข้มกว่าได้"), approve))
        .child(el().grow(1.).min_h(6.))
        .child(note)
}

/// Around the track of a switch, which ends where the lists do.
pub(super) const ROOM: f32 = 4.;

/// One thing that is set: what it is at the left, and the control at the right.
fn setting(on: &Ground, name: &str, hint: &'static str, control: El) -> El {
    row()
        .ml(-ROOM)
        .mr(-ROOM)
        .px(ROOM)
        .py(11.)
        .gap(14.)
        .items_center()
        .child(
            col()
                .grow(1.)
                .w(0.)
                .child(strong(name.to_owned(), on.ink).wrap().w_full())
                .child(text(hint).font(look::META).color(on.mute).wrap().w_full()),
        )
        .child(control)
}

const RUNS: &str = "agent-runs";
const MODEL: &str = "agent-model";
const APPROVE: &str = "agent-approve";
const SKILLS: &str = "agent-skills";

/// The names of programs, which are the same in every language.
fn program(runs: Runs) -> &'static str {
    match runs {
        Runs::Waja => "Waja",
        Runs::Claude => "Claude Code",
    }
}

/// A button that opens a list, with what is chosen there on it.
fn drops(on: &Ground, key: &'static str, name: &str, value: String, open: bool, popup: Popup) -> El {
    let fill = if open { on.pressed(on.button) } else { on.button };
    let button = row()
        .role("button")
        .label(format!("{value} · {name}"))
        .focusable(true)
        .tab_always(true)
        .h(32.)
        .max_w(176.)
        .shrink()
        .pl(12.)
        .pr(8.)
        .gap(6.)
        .items_center()
        .radius(look::radius::CONTROL)
        .fill(fill)
        .hover_fill(on.touched(fill))
        .press_fill(on.pressed(fill))
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.opens_popup(popup, tx))
        .child(strong(value, on.ink).truncate().shrink().min_w(0.))
        .child(rune::icon(&icons::UNFOLDED, 14.).color(on.icon_mute()).a11y_hidden());
    Menu::new(key).open(open).trigger(button).build_trigger(&on.kit)
}

pub(in crate::views::agents) fn effort(code: &str) -> &str {
    let known = EFFORT.iter().find(|(effort, _)| effort.unwrap_or_default() == code);
    known.map_or(code, |(_, name)| name)
}

/// What a skill is called. One that is not there any more keeps its name.
pub(in crate::views::agents) fn title<'a>(s: &'a Screen, name: &'a str) -> &'a str {
    let skill = s.shell.skills().iter().find(|skill| skill.name == name);
    skill
        .map(|skill| skill.title.as_str())
        .filter(|title| !title.is_empty())
        .unwrap_or(name)
}

fn skills(s: &Screen, on: &Ground, form: &Form) -> El {
    let lang = on.lang;
    let chosen = form.settings.skills.as_deref();
    let all = s.shell.skills().len();
    let many = match chosen {
        None => lang.text("ทุกทักษะ").to_owned(),
        Some(some) if all < some.len() => lang.skills(some.len()),
        Some(some) => lang.some_of(some.len(), all),
    };
    let chips = chosen.unwrap_or_default().iter().map(|name| {
        let title = title(s, name);
        let own = name.clone();
        let away = el()
            .role("button")
            .label(format!("{} · {title}", lang.text("เอาออก")))
            .focusable(true)
            .tab_always(true)
            .size(24., 24.)
            .center()
            .radius(look::radius::CONTROL)
            .hover_fill(on.touched(on.said()))
            .on_press(move |s: &mut Screen, tx: &mut Tx| {
                s.choose_skill(&own);
                if tx.by_keys() {
                    s.keyboard_at(Field::Skills, true, tx); // its own place goes
                }
            })
            .child(rune::icon(&icons::CLOSE, 14.).color(on.icon_mute()).a11y_hidden());
        row()
            .key(format!("skill-{name}"))
            .h(28.)
            .max_w_full()
            .pl(10.)
            .pr(2.)
            .gap(6.)
            .items_center()
            .radius(look::radius::CONTROL)
            .fill(on.said())
            .child(rune::icon(&icons::SKILLS, 14.).color(on.mute).a11y_hidden())
            .child(strong(title.to_owned(), on.ink).truncate().shrink().min_w(0.))
            .child(away)
    });
    let open = form.popup == Some(Popup::Skills);
    let add = parts::button(on, Kind::Plain, lang.text("เพิ่มทักษะ"))
        .ghost()
        .icon(&icons::NEW)
        .on_press(|s: &mut Screen, tx: &mut Tx| s.opens_popup(Popup::Skills, tx))
        .build()
        .fill(Color::TRANSPARENT)
        .border(1., on.edge);
    let add = Menu::new(SKILLS).open(open).trigger(add).build_trigger(&on.kit);
    col()
        .w_full()
        .py(11.)
        .gap(8.)
        .child(
            row()
                .w_full()
                .gap(8.)
                .items_center()
                .child(strong(lang.text("ทักษะ"), on.ink))
                .child(text(many).font(look::META).color(on.mute)),
        )
        .child(row().w_full().flex_wrap().gap(6.).children(chips).child(add))
}

// ---- the lists ----

pub(in crate::views) fn overlay(s: &Screen, on: &Ground, over: &mut Vec<El>) {
    let Some(form) = s.studio.form.as_ref().filter(|_| s.sees_agent_form()) else {
        return;
    };
    let lang = on.lang;
    let list = |key: &'static str, name: &'static str| {
        Menu::new(key)
            .open(true)
            .label(lang.text(name))
            .placement(Placement::BottomEnd)
            .on_close(|s: &mut Screen| s.closes_popup())
    };
    let menu = match form.popup {
        None => return,
        Some(Popup::Others { after }) => {
            let rest = beginnings(s).into_iter().skip(after);
            rest.fold(
                list(FROM, "เอเจนต์ตัวอื่น").max_width(300.),
                |menu, agent| {
                    let id = agent.id.clone();
                    let face = art::agent(s, &agent.id, &agent.settings.look, 20.);
                    menu.item(MenuItem::new(name_of(s, agent)).lead(face).on_select_tx(
                        move |s: &mut Screen, tx: &mut Tx| {
                            s.closes_popup();
                            s.begin_from(&id, tx);
                        },
                    ))
                },
            )
        }
        Some(Popup::Approve) => {
            WAYS.iter().fold(list(APPROVE, "การอนุมัติ"), |menu, (way, name)| {
                let item = MenuItem::new(lang.text(name)).radio(form.settings.approve == *way);
                menu.item(item.on_select(move |s: &mut Screen| {
                    s.choose_for_agent(|settings| settings.approve = *way);
                    s.closes_popup();
                }))
            })
        }
        Some(Popup::Runs) => {
            [Runs::Waja, Runs::Claude]
                .into_iter()
                .fold(list(RUNS, "ทำงานด้วย"), |menu, runs| {
                    let item = MenuItem::new(program(runs)).radio(form.settings.runs == runs);
                    menu.item(item.on_select_tx(move |s: &mut Screen, tx: &mut Tx| {
                        s.choose_program(runs, tx);
                        s.closes_popup();
                    }))
                })
        }
        Some(Popup::Skills) => all_skills(s, on, form, list(SKILLS, "ทักษะ").placement(Placement::BottomStart)),
        Some(Popup::Models(open)) => models(s, on, form, open, list(MODEL, words::MODEL)),
    };
    menu.build_overlay(&on.kit, over);
}

/// The list stays open: more than one is chosen in it.
fn all_skills(s: &Screen, on: &Ground, form: &Form, menu: Menu) -> Menu {
    let lang = on.lang;
    let chosen = form.settings.skills.as_deref();
    let every = MenuItem::new(lang.text("ทุกทักษะ")).checked(chosen.is_none());
    let every = every.on_select(|s: &mut Screen| s.choose_for_agent(|settings| settings.skills = None));
    let menu = menu.min_width(240.).max_width(320.).item(every).separator();
    let menu = s.shell.skills().iter().fold(menu, |menu, skill| {
        let own = skill.name.clone();
        let has = chosen.is_some_and(|chosen| chosen.contains(&skill.name));
        let item = MenuItem::new(title(s, &skill.name))
            .key(format!("choose-{own}"))
            .checked(has);
        menu.item(
            item.help(&skill.description)
                .on_select(move |s: &mut Screen| s.choose_skill(&own)),
        )
    });
    if s.shell.no_skills().is_some() {
        menu.group_label(lang.text("โหลดทักษะไม่ได้ · ลองใหม่เมื่อเปิด"))
    } else if s.shell.asks_skills() && s.shell.skills().is_empty() {
        menu.group_label(lang.text("กำลังโหลดทักษะ"))
    } else {
        menu
    }
}

/// As the list of a chat, with what is set for Waja as the first of them.
fn models(s: &Screen, on: &Ground, form: &Form, open: Option<Sub>, menu: Menu) -> Menu {
    let lang = on.lang;
    let chosen = &form.settings.model;
    let mut ids: Vec<&str> = vec![];
    let usual = s.shell.setup().map(|setup| setup.model.as_str());
    let told = s.shell.models().iter().map(String::as_str);
    for id in usual.into_iter().chain(told).chain([chosen.id.as_str()]) {
        if !id.trim().is_empty() && !ids.contains(&id) {
            ids.push(id);
        }
    }
    // the chosen one is always seen
    if let Some(at) = ids.iter().position(|id| *id == chosen.id)
        && at >= MODELS
    {
        ids.swap(MODELS - 1, at);
    }
    let item = |id: &str| {
        let own = id.to_owned();
        let name = if id.is_empty() {
            lang.text("ค่าหลัก")
        } else {
            picker::name(id)
        };
        let item = MenuItem::new(name).radio(chosen.id == id);
        let item = match usual.filter(|_| id.is_empty()) {
            Some(usual) => item.a11y_description(usual).shortcut(picker::name(usual)),
            None => item.help(id),
        };
        item.on_select(move |s: &mut Screen| {
            s.choose_for_agent(|settings| settings.model.id.clone_from(&own));
            s.closes_popup();
        })
    };
    let efforts = EFFORT.iter().map(|(code, name)| {
        let code = code.unwrap_or_default();
        let item = MenuItem::new(*name).radio(chosen.effort == code);
        MenuEntry::item(item.on_select(move |s: &mut Screen| {
            s.choose_for_agent(|settings| settings.model.effort = code.into());
            s.closes_popup();
        }))
    });
    let mut menu = menu.min_width(222.).max_width(300.).item(item("")).separator();
    for id in ids.iter().take(MODELS) {
        menu = menu.item(item(id));
    }
    if s.shell.asks_models() {
        menu = menu.group_label(lang.text("กำลังโหลดโมเดล…"));
    } else if s.shell.no_models().is_some() {
        menu = menu.group_label(lang.text("โหลดรายชื่อไม่ได้ · ลองใหม่เมื่อเปิด"));
    }
    let rest: Vec<MenuEntry> = ids.iter().skip(MODELS).map(|id| MenuEntry::item(item(id))).collect();
    if !rest.is_empty() {
        menu = menu.item(submenu("More models", Sub::More, rest, open));
    }
    let effort = submenu("Effort", Sub::Effort, efforts.collect(), open).shortcut(effort(&chosen.effort));
    menu.separator().item(effort)
}

fn submenu(name: &str, sub: Sub, entries: Vec<MenuEntry>, open: Option<Sub>) -> MenuItem {
    MenuItem::new(name)
        .submenu(entries, open == Some(sub))
        .on_submenu(move |s: &mut Screen, show| {
            if let Some(Popup::Models(open)) = s.studio.form.as_mut().and_then(|form| form.popup.as_mut()) {
                if show {
                    *open = Some(sub);
                } else if *open == Some(sub) {
                    *open = None;
                }
            }
        })
}

// ---- the buttons ----

fn foot(on: &Ground, form: &Form, wide: f32, pad: f32) -> El {
    let lang = on.lang;
    let note = form.note.as_ref().map(|note| {
        let bad = !matches!(note, Note::Newest);
        let newest = matches!(note, Note::Elsewhere).then(|| {
            parts::button(on, Kind::Plain, lang.text("อ่านค่าล่าสุด"))
                .low()
                .on_press(|s: &mut Screen, tx: &mut Tx| s.read_newest(tx))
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
                el().grow(1.)
                    .w(0.)
                    .max_h(84.)
                    .scroll(ScrollSpec::default())
                    .child(lines(says(lang, note), on.ink).wrap_anywhere().selectable(true)),
            )
            .children(newest)
    });
    let hint = if form.is_lost() {
        Some("อ่านไฟล์ของเอเจนต์นี้ไม่ได้ จึงบันทึกทับไม่ได้")
    } else {
        form.id.is_none().then_some("ต้องใส่แค่ชื่อ ที่เหลือแก้ทีหลังได้")
    };
    let hint = hint.map(|hint| small(lang.text(hint), on.mute).wrap());
    let cancel = parts::button(on, Kind::Plain, lang.text(words::CANCEL))
        .small()
        .on_press(|s: &mut Screen, tx: &mut Tx| s.leave_agent_form(tx))
        .build()
        .key("leave-agent");
    let name = lang.text(match &form.id {
        _ if form.saves => words::SAVES,
        None => "สร้างเอเจนต์",
        Some(_) => words::SAVE,
    });
    let save = (!form.is_lost()).then(|| {
        let save = parts::button(on, Kind::First, name)
            .small()
            .on_press(|s: &mut Screen, tx: &mut Tx| s.save_agent(tx))
            .build()
            .key(SAVE);
        if form.saves { save.opacity(0.6) } else { save }
    });
    let beside = wide >= 460.;
    let (left, above) = if beside { (hint, None) } else { (None, hint) };
    let buttons = row()
        .w_full()
        .gap(8.)
        .items_center()
        .child(left.unwrap_or_else(el).grow(1.).w(0.))
        .child(cancel)
        .children(save);
    col()
        .w_full()
        .items_center()
        .child(el().w_full().h(1.).fill(on.line))
        .child(
            col().w_full().px(pad).items_center().child(
                col()
                    .w_full()
                    .max_w(WIDEST)
                    .children(note)
                    .children(above.map(|hint| hint.w_full().mt(10.)))
                    .child(buttons.py((FOOT - 37.) / 2.)),
            ),
        )
}
