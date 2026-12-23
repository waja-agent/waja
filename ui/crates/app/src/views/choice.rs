//! A pending preference replaces only the composer, never its draft.
use super::{
    parts::{self, Kind, icons, small},
    window::Screen,
};
use crate::{
    chat::{PendingChoice, Slot},
    look::{self, Ground},
    shell::{Action, Page},
    words,
};
use rune::{El, Key, KeyEvent, PhysicalKeyCode as Code, ScrollSpec, TextEdit, Tx, col, el, row, text};
use rune_kit::{ScrollBar, TextInput};
use waja_protocol::Selection;

#[derive(Default)]
pub(super) struct Draft {
    edit: TextEdit,
    selected: Vec<u64>,
}

impl Draft {
    fn reply(&self) -> Selection {
        Selection {
            selected: self.selected.clone(),
            text: self.edit.text.trim().into(),
            skip: false,
        }
    }
}

type Id = (Slot, u64);

fn current(s: &Screen, id: Id) -> Option<&PendingChoice> {
    s.shell.chat(id.0)?.choice.as_ref().filter(|q| q.id == id.1 && !q.sent)
}

fn toggle(s: &mut Screen, id: Id, n: u64) {
    let Some(q) = current(s, id) else { return };
    let multiple = q.prompt.multiple;
    let selected = &mut s.decisions.entry(id).or_default().selected;
    if selected.contains(&n) {
        selected.retain(|&i| i != n);
    } else {
        if !multiple {
            selected.clear();
        }
        selected.push(n);
        selected.sort_unstable();
    }
}

fn send(s: &mut Screen, id: Id, skip: bool, tx: &mut Tx) {
    if current(s, id).is_none() {
        return;
    }
    let reply = if skip {
        Selection {
            skip: true,
            ..Default::default()
        }
    } else {
        let Some(d) = s.decisions.get(&id) else { return };
        if d.edit.is_composing() {
            return;
        }
        d.reply()
    };
    s.act(
        Action::Choose {
            slot: id.0,
            question: id.1,
            reply,
        },
        tx,
    );
}

pub(super) fn shortcut(s: &mut Screen, event: &KeyEvent, tx: &mut Tx) -> bool {
    if s.shell.page() != Page::Chat
        || s.lists
        || s.studio.page.is_some()
        || s.naming.is_some()
        || s.menu.is_some()
        || s.studio.composer.is_some()
        || event.mods != Default::default()
        || tx.focused().is_some_and(|key| !key.starts_with("choice-option-"))
    {
        return false;
    }
    let Some(slot) = s.shell.shown() else { return false };
    let Some(q) = s.shell.chat(slot).and_then(|c| c.choice.as_ref()) else {
        return false;
    };
    let id = (slot, q.id);
    // On a Thai keyboard the top row produces characters such as _ instead of 3.
    // Keep the logical digit fallback for the numeric keypad and non-window hosts.
    let n = match tx.physical_key() {
        Some(Code::Digit1) => 1,
        Some(Code::Digit2) => 2,
        Some(Code::Digit3) => 3,
        Some(Code::Digit4) => 4,
        Some(Code::Digit5) => 5,
        Some(Code::Digit6) => 6,
        Some(Code::Digit7) => 7,
        Some(Code::Digit8) => 8,
        Some(Code::Digit9) => 9,
        _ => {
            let Key::Text(value) = &event.key else { return false };
            let [digit @ b'1'..=b'9'] = value.as_bytes() else {
                return false;
            };
            u64::from(digit - b'0')
        }
    };
    if n > q.prompt.options.len() as u64 {
        return false;
    }
    if !tx.key_repeat() {
        toggle(s, id, n);
    }
    true
}

pub(super) fn panel(s: &Screen, on: &Ground, slot: Slot, q: &PendingChoice, height: f32) -> El {
    let id = (slot, q.id);
    let lang = on.lang;
    let empty = Draft::default();
    let draft = s.decisions.get(&id).unwrap_or(&empty);
    let question = q.prompt.question.to_lowercase();
    let has_hint = [
        "เลือกได้หลาย",
        "เลือกหลาย",
        "select all that apply",
        "select multiple",
        "choose multiple",
        "multi-select",
    ]
    .iter()
    .any(|hint| question.contains(hint));
    let title = if q.prompt.multiple && !has_hint {
        format!("{}  ({})", q.prompt.question, lang.text("เลือกได้หลายข้อ"))
    } else {
        q.prompt.question.clone()
    };
    let header = row()
        .w_full()
        .items_center()
        .gap(6.)
        .pl(10.)
        .pr(2.)
        .py(4.)
        .child(
            text(title)
                .role("heading")
                .font(look::strong(look::TEXT))
                .color(on.ink)
                .grow(1.)
                .w(0.)
                .wrap_anywhere(),
        )
        .child(
            parts::button(on, Kind::Plain, lang.text("ข้ามคำถาม"))
                .small()
                .round(&icons::CLOSE)
                .off(q.sent)
                .on_press(move |s: &mut Screen, tx: &mut Tx| send(s, id, true, tx))
                .build()
                .key("choice-skip"),
        );
    let mut list = col().w_full().padding(6.).child(header);
    for (index, item) in q.prompt.options.iter().enumerate() {
        let n = index as u64 + 1;
        let selected = draft.selected.contains(&n);
        let label =
            if item.recommended && !item.label.contains("แนะนำ") && !item.label.to_lowercase().contains("recommended")
            {
                format!("{} ({})", item.label, lang.text("แนะนำ"))
            } else {
                item.label.clone()
            };
        let ring = el()
            .size(16., 16.)
            .center()
            .radius(8.)
            .border(1., if selected { on.ink } else { on.edge })
            .children(selected.then(|| el().size(9., 9.).radius(5.).fill(on.ink)));
        let colour = if selected { on.pressed(on.paper) } else { on.paper };
        let option = row()
            .key(format!("choice-option-{n}"))
            .role("button")
            .label(format!(
                "{label} {} {n} {}",
                item.description,
                if selected {
                    lang.text("เลือกแล้ว")
                } else {
                    ""
                }
            ))
            .focusable(true)
            .tab_always(true)
            .items_center()
            .w_full()
            .gap(10.)
            .px(10.)
            .py(5.)
            .min_h(40.)
            .radius(6.)
            .fill(colour)
            .hover_fill(on.touched(colour))
            .press_fill(on.pressed(colour))
            .on_press(move |s: &mut Screen| toggle(s, id, n))
            .child(ring)
            .child(
                col()
                    .w(0.)
                    .grow(1.)
                    .child(text(label).font(look::TEXT).color(on.ink).w_full().wrap_anywhere())
                    .children(
                        (!item.description.is_empty())
                            .then(|| small(&item.description, on.mute).w_full().wrap_anywhere()),
                    ),
            )
            .child(
                el().size(17., 17.)
                    .radius(4.)
                    .center()
                    .fill(look::toward(colour, on.ink, 0.09))
                    .child(small(n.to_string(), on.mute)),
            );
        list = list.child(option);
    }
    let frame = col()
        .key(format!("choices-{}", q.id))
        .w_full()
        .max_h((height - 292.).clamp(105., 560.))
        .fill(on.paper)
        .border(1., on.line)
        .radius(11.)
        .scroll(ScrollSpec::default())
        .child(list)
        .scroll_bar_styled(on.bar());
    let input = TextInput::new(&draft.edit)
        .width(None)
        .height(32.)
        .plain()
        .label(lang.text("คำตอบของคุณ"))
        .placeholder(lang.text("พิมพ์คำตอบของคุณ…"))
        .on_edit_opt(move |s: &mut Screen| {
            current(s, id)?;
            Some(&mut s.decisions.entry(id).or_default().edit)
        })
        .on_submit(move |s: &mut Screen, tx: &mut Tx| send(s, id, false, tx));
    let too_long = draft.edit.text.trim().chars().count() > 4000;
    let bar = row()
        .w_full()
        .items_center()
        .gap(8.)
        .pl(4.)
        .pr(8.)
        .py(4.)
        .radius(11.)
        .fill(on.field)
        .border(1., if draft.edit.focused { on.mute } else { on.edge })
        .child(input.build(&on.kit).key("choice-input").w(0.).grow(1.))
        .child(
            parts::button(on, Kind::First, lang.text(words::SEND))
                .small()
                .off(q.sent || !q.prompt.valid(&draft.reply()))
                .on_press(move |s: &mut Screen, tx: &mut Tx| send(s, id, false, tx))
                .build()
                .key("choice-send")
                .radius(6.),
        );
    let status = row()
        .w_full()
        .items_center()
        .px(12.)
        .child(small(lang.text("รอคำตอบจากคุณ"), on.mute).grow(1.))
        .child(
            parts::button(on, Kind::Plain, lang.text(words::STOP))
                .small()
                .on_press(move |s: &mut Screen, tx: &mut Tx| s.act(Action::Stop { slot }, tx))
                .build(),
        );
    col()
        .w_full()
        .key("decision")
        .px(16.)
        .pb(12.)
        .gap(7.)
        .child(status)
        .child(frame)
        .children(too_long.then(|| small(lang.text("พิมพ์ได้สูงสุด 4,000 ตัวอักษร"), on.bad)))
        .child(bar)
}
