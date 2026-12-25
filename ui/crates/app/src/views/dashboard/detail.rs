//! All that is known of one worker.
use super::{Status, Team, Worker, accent, crew};
use crate::{
    chat::Chat,
    look,
    swarm::{Doing, Past, Review},
    views::{
        agents, art, context,
        parts::{self, lines, small, strong},
        talk,
        window::Screen,
    },
};
use rune::{Color, El, ScrollSpec, col, el, row, text};
use rune_kit::ScrollBar;

/// So many of the last things that a worker did are told at once.
const LAST: usize = 8;
/// The height of a worker in the path of delegation, and the size of its face.
const LINK: f32 = 32.;
const FACE: f32 = 22.;
/// What is free around such a worker on its ground.
const ROUND: f32 = 8.;

/// What there is to tell of something a worker did beside what it is called.
fn beside(past: &Past) -> Option<&str> {
    if let Some((_, tool)) = past.text.split_once(" · ") {
        return Some(tool);
    }
    let plain = matches!(
        (past.doing, past.text.as_str()),
        (Doing::Prepare, "กำลังเตรียมงาน")
            | (Doing::Think | Doing::Write | Doing::Team, _)
            | (Doing::Check, "กำลังตรวจคำตอบด้วยโมเดล")
    );
    (!plain && past.doing.goes_on()).then_some(&past.text)
}

pub(super) fn detail(team: &Team, w: &Worker, chat: Option<&Chat>) -> El {
    let (on, run) = (team.on, team.run);
    let lang = on.lang;
    let nth = run
        .workers
        .iter()
        .position(|other| other.id == w.id)
        .map_or(0, |at| at + 1);
    let label = |says: &'static str| {
        text(lang.text(says))
            .font(look::medium(look::META))
            .color(on.mute)
            .pt(12.)
            .pb(4.)
    };
    let head = row().w_full().gap(12.).items_center().child(team.face(w, 44.)).child(
        col()
            .grow(1.)
            .w(0.)
            .child(
                text(agents::name(team.s, w).to_owned())
                    .font(look::HEAD.lh(24.))
                    .color(on.ink)
                    .w_full()
                    .truncate(),
            )
            .child(
                row()
                    .w_full()
                    .gaps(0., 8.)
                    .flex_wrap()
                    .child(strong(crew::doing(on, w.doing), accent(on, w.status)))
                    .child(small(format!("#{} · {nth}/{}", w.id, run.workers.len()), on.mute)),
            ),
    );
    let review = w.verification().map(|verdict| {
        let verdict = lang.text(verdict);
        let says = if lang.english() {
            format!("Review  {verdict}  ·  Revisions {}", w.corrections)
        } else {
            format!("ผลตรวจ  {verdict}  ·  แก้ไข {} ครั้ง", w.corrections)
        };
        let passed = w.review == Some(Review::Passed);
        lines(says, if passed { on.good } else { on.bad }).pt(8.)
    });
    let took = chat
        .filter(|_| !team.sample)
        .and_then(|chat| context::worker(on, chat, run, w.id))
        .map(|took| took.pt(8.));
    let words = |what: &str| {
        text(parts::honest(what))
            .font(look::BUBBLE)
            .color(on.ink)
            .w_full()
            .wrap()
            .wrap_anywhere()
            .selectable(true)
    };
    let mut all = col()
        .key(format!("inspection-{}", w.id))
        .w_full()
        .grow(1.)
        .min_h(0.)
        .px(16.)
        .pt(16.)
        .pb(14.)
        .scroll(ScrollSpec::default())
        .child(head)
        .children(review)
        .children(took)
        .child(label("งานที่ได้รับ"))
        .child(words(&w.task));
    if !w.report.is_empty() {
        let report = talk::written(&w.report, false, team.s.studio.embedded).hard_breaks(true);
        all = all.child(label("ผลลัพธ์")).child(report.render(&on.bubble()));
    }
    all = all
        .child(label(if run.untimed {
            "กิจกรรมล่าสุด"
        } else {
            "เวลาที่ใช้"
        }))
        .children(spent(team, w))
        .child(label("สายการมอบงาน"))
        .child(path(team, w));
    let hired: Vec<&Worker> = run.workers.iter().filter(|c| c.parent == Some(w.id)).collect();
    if !hired.is_empty() {
        let says = if lang.english() {
            format!("Delegated to {} agents", hired.len())
        } else {
            format!("ส่งต่อให้ {} ตัว", hired.len())
        };
        let says = text(says).font(look::medium(look::META)).color(on.mute).pt(12.).pb(4.);
        let hired = hired.into_iter().map(|node| link(team, node, false));
        all = all.child(says).child(links_of().children(hired));
    }
    if let Some(tree) = &w.tree {
        all = all.child(label("สำเนาทำงาน")).child(words(tree));
    }
    col().fill(on.said().alpha(0.5)).child(all.scroll_bar_styled(on.bar()))
}

/// What the worker spent its time on: its lane, and each thing with how long it took.
fn spent(team: &Team, w: &Worker) -> Vec<El> {
    let (on, times) = (team.on, team.times);
    let lang = on.lang;
    let whole = w.lasted(times.now);
    let did: Vec<(usize, &Past)> = w
        .history
        .iter()
        .enumerate()
        .filter(|(_, past)| past.doing.goes_on())
        .collect();
    let hidden = if team.s.studio.dashboard.whole == Some(w.id) {
        0
    } else {
        did.len().saturating_sub(LAST)
    };
    let mut all = vec![];
    if !times.run.untimed {
        // it takes the width that there is, so its parts are told as shares of it
        all.push(lane(team, w).mb(6.));
    }
    if hidden > 0 {
        let says = if lang.english() {
            format!("Show {hidden} earlier")
        } else {
            format!("ดูก่อนหน้านี้อีก {hidden} อย่าง")
        };
        let id = w.id;
        all.push(
            row()
                .key("earlier")
                .role("button")
                .label(says.clone())
                .focusable(true)
                .h(24.)
                .items_center()
                .radius(look::radius::SMALL)
                .hover_fill(on.hover())
                .on_press(move |s: &mut Screen| s.studio.dashboard.whole = Some(id))
                .child(small(says, on.mute)),
        );
    }
    all.extend(did.into_iter().skip(hidden).map(|(n, past)| {
        let next = w.history.get(n + 1).map(|next| next.at);
        let took = match next {
            None if w.active() => crew::tr(on, "now", "ตอนนี้").to_owned(),
            _ => lang.took((next.unwrap_or(whole) - past.at).max(0.)),
        };
        let beside = beside(past).map(|says| {
            let says = parts::honest(&lang.activity(says));
            // it is called that already
            says.strip_prefix("กำลังแก้คำตอบ").map(str::to_owned).unwrap_or(says)
        });
        let ink = accent(on, past.doing.status()).alpha(crew::strength(past.doing));
        row()
            .w_full()
            .min_h(24.)
            .gap(8.)
            .items_center()
            .child(el().size(8., 8.).radius(2.).fill(ink).a11y_hidden())
            .child(
                row()
                    .grow(1.)
                    .w(0.)
                    .gaps(0., 6.)
                    .flex_wrap()
                    .child(small(crew::doing(on, past.doing), on.ink))
                    .children(beside.map(|says| small(says, on.mute).wrap_anywhere())),
            )
            .children((!times.run.untimed).then(|| text(took).font(look::SMALL.features("\"tnum\"")).color(on.mute)))
    }));
    all
}

/// The lane of the worker on the scale of its team, as wide as there is room.
fn lane(team: &Team, w: &Worker) -> El {
    let (on, times) = (team.on, team.times);
    let whole = w.lasted(times.now);
    let share = |seconds: f64| (seconds.max(0.) / times.span) as f32;
    let since = times.run.since(w);
    let part = |share: f32, ink: Color| el().h_full().w(0.).grow(share).fill(ink);
    let first = w.history.first().map_or(0., |past| past.at);
    let parts_of = w.history.iter().enumerate().map(|(n, past)| {
        let end = w.history.get(n + 1).map_or(whole, |next| next.at);
        let ink = accent(on, past.doing.status()).alpha(crew::strength(past.doing));
        part(
            share(end - past.at),
            if past.doing.goes_on() { ink } else { Color::TRANSPARENT },
        )
    });
    row()
        .w_full()
        .h(8.)
        .clip_rounded(4.)
        .fill(on.said())
        .a11y_hidden()
        .child(part(share(since + first), Color::TRANSPARENT))
        .children(parts_of)
        .child(part(share(times.span - since - whole), Color::TRANSPARENT))
}

/// From Waja down to the worker, each below the one that gave it its work.
fn path(team: &Team, w: &Worker) -> El {
    let (on, run) = (team.on, team.run);
    let mut path = vec![w];
    while let Some(parent) = path.last().and_then(|node| node.parent).and_then(|id| run.find(id)) {
        path.push(parent);
    }
    let line = el()
        .absolute(ROUND + (FACE - 1.) / 2., LINK / 2.)
        .size(1., LINK * path.len() as f32)
        .fill(on.icon_faint())
        .a11y_hidden();
    let first = row()
        .px(ROUND)
        .h(LINK)
        .gap(9.)
        .items_center()
        .child(art::bot(FACE))
        .child(text("Waja").font(look::medium(look::SMALL)).color(on.ink));
    let links = path.iter().rev().map(|node| link(team, node, node.id == w.id));
    links_of().child(line).child(first).children(links)
}

/// The ground of a link reaches a little further than the words above it.
fn links_of() -> El {
    col().ml(-ROUND).mr(-ROUND)
}

fn link(team: &Team, w: &Worker, chosen: bool) -> El {
    let (on, id) = (team.on, w.id);
    let role = agents::name(team.s, w).to_owned();
    crew::press(team.s, on, w, chosen)
        .key(format!("swarm-link-{id}"))
        .label(format!("L{}   #{id}  {role}", w.depth))
        .description(format!("{} · {}", parts::honest(w.duty()), crew::doing(on, w.doing)))
        .px(ROUND)
        .h(LINK)
        .gap(9.)
        .radius(look::radius::CONTROL)
        .on_press(move |s: &mut Screen| s.studio.dashboard.select(id))
        .child(team.face(w, FACE).a11y_hidden())
        .child(
            row()
                .a11y_hidden()
                .grow(1.)
                .w(0.)
                .gap(5.)
                .items_center()
                .child(
                    text(role)
                        .font(look::medium(look::SMALL))
                        .color(on.ink)
                        .truncate()
                        .shrink(),
                )
                .child(small(format!("#{id}"), on.mute)),
        )
        .child(state(team, w.doing, w.status).a11y_hidden())
}

fn state(team: &Team, doing: Doing, status: Status) -> El {
    text(crew::doing(team.on, doing))
        .font(look::medium(look::META))
        .color(accent(team.on, status))
}
