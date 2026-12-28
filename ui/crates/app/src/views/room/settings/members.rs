//! Who is in a room, what each does now, and who can come in.

use rune::{El, Tx, col, el, row};
use waja_protocol::{AgentNow, Doing, RoomItem};

use super::super::form::{MOST, offered};
use super::{ADDS, AROUND, Change, Place, part, wrong};
use crate::look::{self, Ground};
use crate::shell::RoomView;
use crate::views::agents;
use crate::views::parts::{self, Kind, icons, line, small, strong};
use crate::views::window::Screen;
use crate::words;

/// The part of the settings with all of them, and those that can come in.
pub(super) const ALL: &str = "room-settings-members";
pub(super) const OTHERS: &str = "room-others";

pub(super) fn members(s: &Screen, on: &Ground, room: &RoomView, will_be: &RoomItem, touch: bool) -> El {
    let lang = on.lang;
    let settings = &s.room.settings;
    let all = will_be.agents.iter().map(|id| member(s, on, room, will_be, id, touch));
    let adds = settings.adds;
    let add = row()
        .key(ADDS)
        .role("button")
        .label(lang.text("เพิ่มสมาชิก"))
        .expanded(adds)
        .focusable(true)
        .tab_always(true)
        .w_full()
        .h(44.)
        .px(AROUND)
        .gap(10.)
        .items_center()
        .radius(look::radius::CONTROL)
        .focus_ring(2., -2., on.focus())
        .hover(on.hover())
        .press(on.press())
        .on_press(|s: &mut Screen| s.room.settings.adds = !s.room.settings.adds)
        .child(
            el().size(28., 28.)
                .center()
                .radius(14.)
                .fill(on.said())
                .child(rune::icon(&icons::NEW, 16.).color(on.icon_mute()).a11y_hidden()),
        )
        .child(line(lang.text("เพิ่มสมาชิก"), on.ink).grow(1.).w(0.))
        .child(
            rune::icon(if adds { &icons::UNFOLDED } else { &icons::FOLD }, 14.)
                .color(on.icon_mute())
                .a11y_hidden(),
        );
    part()
        .key(ALL)
        .child(
            row()
                .w_full()
                .px(AROUND)
                .items_center()
                .child(strong(lang.text("สมาชิก"), on.ink).role("heading").grow(1.))
                .child(small(format!("{}/{MOST}", will_be.agents.len()), on.mute)),
        )
        .child(
            col()
                .w_full()
                .children(all)
                .child(add)
                .children(adds.then(|| others(s, on, room.item, will_be))),
        )
        .children(wrong(on, settings.wrong(&room.item.id, Place::Members)).map(|why| why.px(AROUND)))
}

/// What an agent does in the room now, if it does anything.
fn state(on: &Ground, room: &RoomView, id: &str) -> Option<(&'static str, rune::Color)> {
    let all = room.now.iter().flat_map(|now| &now.agents);
    let own: Vec<&AgentNow> = all.filter(|now| now.agent == id).collect();
    let does = |doing| own.iter().any(|now| now.doing == doing);
    let (says, ink) = if does(Doing::Waits) {
        (words::NEEDS_YOU, on.wait)
    } else if does(Doing::Works) {
        (words::STEP_RUNS, on.selection())
    } else if does(Doing::Queued) {
        ("รอคิว", on.mute)
    } else {
        return None;
    };
    Some((on.lang.text(says), ink))
}

fn member(s: &Screen, on: &Ground, room: &RoomView, will_be: &RoomItem, id: &str, touch: bool) -> El {
    let lang = on.lang;
    let name = agents::who(s, Some(id), id).0;
    let leads = will_be.lead.as_deref() == Some(id);
    let state = state(on, room, id);
    let about = match (state, leads) {
        (Some((says, _)), true) => format!("{} · {says}", lang.text("ตัวหลักของห้อง")),
        (Some((says, _)), false) => says.to_owned(),
        (None, true) => lang.text("ตัวหลักของห้อง").to_owned(),
        (None, false) => String::new(),
    };
    let own = id.to_owned();
    let page = row()
        .key(format!("member-of-room-{id}"))
        .role("button")
        .label(name.to_owned())
        .description(about)
        .focusable(true)
        .tab_always(true)
        .grow(1.)
        .w(0.)
        .h_full()
        .gap(10.)
        .items_center()
        .focus_ring(2., -2., on.focus())
        .radius(look::radius::CONTROL)
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.open_agent(&own, tx.by_keys(), tx))
        .child(agents::face(s, Some(id), id, 28.))
        .child(line(name.to_owned(), on.ink).truncate_fade().shrink().min_w(0.))
        .children(leads.then(|| rune::icon(&icons::LEAD, 16.).color(on.wait).a11y_hidden()))
        .children(state.map(|(says, ink)| {
            row()
                .gap(6.)
                .items_center()
                .a11y_hidden()
                .child(el().size(6., 6.).radius(3.).fill(ink))
                .child(small(says, on.mute))
        }));
    let rest = if touch { 1. } else { 0. };
    let (of, own) = (room.item.id.clone(), id.to_owned());
    let lead = (!leads).then(|| {
        parts::button(on, Kind::Plain, lang.lets_lead(name))
            .ghost()
            .round(&icons::LEAD)
            .on_press(move |s: &mut Screen, tx: &mut Tx| s.changes_room(of.clone(), Change::Lead(own.clone()), tx))
            .build()
            .group_opacity(rest, 1.)
    });
    let (of, own) = (room.item.id.clone(), id.to_owned());
    let out = (will_be.agents.len() > 1).then(|| {
        parts::button(on, Kind::Plain, lang.takes_out(name))
            .ghost()
            .round(&icons::CLOSE)
            .on_press(move |s: &mut Screen, tx: &mut Tx| s.takes_out(of.clone(), own.clone(), tx))
            .build()
            .group_opacity(rest, 1.)
    });
    row()
        .key(format!("member-row-{id}"))
        .w_full()
        .h(44.)
        .px(AROUND)
        .gap(4.)
        .items_center()
        .hover_group()
        .radius(look::radius::CONTROL)
        .hover(on.hover())
        .child(page)
        .children(lead)
        .children(out)
}

/// Those that can come into the room.
fn others(s: &Screen, on: &Ground, item: &RoomItem, will_be: &RoomItem) -> El {
    let lang = on.lang;
    let full = will_be.agents.len() >= MOST;
    let ids = offered(s).into_iter().filter(|id| !will_be.agents.contains(id));
    let all: Vec<El> = ids.map(|id| other(s, on, item, &id, full)).collect();
    let says = if full {
        Some("ห้องมีได้ไม่เกิน 8 ตัว")
    } else if all.is_empty() {
        Some("เอเจนต์ทุกตัวอยู่ในห้องนี้แล้ว")
    } else {
        None
    };
    col()
        .key(OTHERS)
        .role("group")
        .label(lang.text("เอเจนต์ที่เพิ่มได้"))
        .w_full()
        .children(says.map(|says| small(lang.text(says), on.mute).wrap().w_full().px(AROUND).py(6.)))
        .children(all)
}

fn other(s: &Screen, on: &Ground, item: &RoomItem, id: &str, off: bool) -> El {
    let (of, own) = (item.id.clone(), id.to_owned());
    let name = agents::who(s, Some(id), id).0;
    let row = row()
        .key(format!("adds-{id}"))
        .role("button")
        .label(name.to_owned())
        .w_full()
        .h(40.)
        .pl(26.)
        .pr(8.)
        .gap(10.)
        .items_center()
        .radius(look::radius::CONTROL)
        .child(agents::face(s, Some(id), id, 22.))
        .child(line(name.to_owned(), on.ink).truncate_fade().grow(1.).w(0.))
        .child(rune::icon(&icons::NEW, 16.).color(on.icon_mute()).a11y_hidden());
    if off {
        return row.disabled(true).opacity(0.45);
    }
    row.focusable(true)
        .tab_always(true)
        .focus_ring(2., -2., on.focus())
        .hover(on.hover())
        .press(on.press())
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.changes_room(of.clone(), Change::In(own.clone()), tx))
}
