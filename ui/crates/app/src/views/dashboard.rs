//! Live supervisor view. The sample is local, explicitly selected, and never
//! participates in chat, permissions or execution.
mod graph;

use super::{
    art,
    parts::{self, Kind, icons, lines, small, strong},
    studio::PEOPLE,
    talk,
    window::Screen,
};
use crate::{
    look::{self, Ground},
    swarm::{Review, Run, Status, Worker},
};
use rune::{Color, El, ScrollSpec, col, el, row, text};
use rune_kit::ScrollBar;

pub(super) static ICON: rune::Icon = rune::Icon {
    name: "waja-swarm",
    view: 24.,
    body: r#"<g stroke="currentColor" fill="none" stroke-width="1.7" stroke-linejoin="round"><rect x="9" y="2" width="6" height="6" rx="1.5"/><path d="M12 8v4M5 16v-4h14v4"/><rect x="2" y="16" width="6" height="6" rx="1.5"/><rect x="16" y="16" width="6" height="6" rx="1.5"/></g>"#,
};

#[derive(Default)]
pub(super) struct Options {
    sample: Option<Run>,
    /// The team that was asked for. Else it is the last one.
    team: Option<u64>,
    selected: Option<u64>,
    filter: usize,
    view: graph::View,
}

impl Options {
    /// Tells of this worker, whatever else goes on.
    pub(super) fn shows(&mut self, team: u64, id: u64) {
        (self.team, self.selected) = (Some(team), Some(id));
    }

    pub(super) fn preview(&mut self) {
        *self = Self {
            sample: Some(example()),
            selected: Some(5),
            ..Default::default()
        };
    }
}

fn example() -> Run {
    use waja_protocol::{Agent, Step, StepState};
    let mut run = Run::default();
    let tasks = [
        "วางแผนเปิดตัวหน้ารายงานยอดขาย",
        "ตรวจโครงสร้างข้อมูลรายสาขา",
        "เตรียมตัวกรองเดือนและสาขา",
        "ทดสอบการคำนวณยอดรวม",
        "เทียบยอดสุทธิกับรายการคืนสินค้าของสาขาบางนา",
        "ออกแบบมุมมองรายเดือน",
        "ตรวจการแสดงผลบนจอเล็ก",
        "รวบรวมข้อเสนอแนะจากผู้ใช้",
    ];
    for id in 1..=32u64 {
        let depth = if id > 5 { 1 } else { id };
        let event = Agent {
            id,
            parent: (depth > 1).then_some(id - 1),
            depth,
            limit: 32,
            phase: "start".into(),
            role: Some(
                PEOPLE[if id <= 5 {
                    [1, 4, 3, 2, 0][id as usize - 1]
                } else {
                    id as usize % 6
                }]
                .0
                .into(),
            ),
            task: Some(tasks[(id as usize - 1) % tasks.len()].into()),
            tool: None,
            worktree: None,
        };
        run.update(event.clone(), 0.);
        let mut phase = |name: &str, tool: Option<&str>, time: f64| {
            run.update(
                Agent {
                    phase: name.into(),
                    tool: tool.map(str::to_string),
                    ..event.clone()
                },
                time,
            )
        };
        phase("model", None, 0.4);
        if id < 5 {
            phase("children", None, 1.2);
        } else if id == 5 {
            phase("tool", Some("terminal"), 1.8);
            phase("model", None, 3.6);
            phase("writing", None, 5.2);
            phase("checking", None, 5.3);
            phase("correcting", None, 6.2);
        } else if id == 7 {
            phase("checking", None, 4.);
        } else if id == 9 {
            phase("approval", Some("terminal"), 2.);
        } else if id % 3 == 0 || id == 11 {
            let failed = id == 11;
            if !failed {
                phase("checking", None, 2.);
                if id == 6 {
                    phase("correcting", None, 2.5);
                    phase("checking", None, 3.);
                }
                phase("verified", None, 4.);
            }
            run.finish(
                &Step {
                    id,
                    state: if failed { StepState::Failed } else { StepState::Ok },
                    tool: None,
                    text: None,
                    took: Some(4.7),
                    parent: None,
                    again: false,
                    diff: None,
                    turn: None,
                    about: None,
                    plan: None,
                    output: Some(
                        if failed {
                            "ไม่พบข้อมูลสาขาที่ระบุ"
                        } else {
                            "ตรวจสอบรายการตามขอบเขตที่ได้รับแล้ว"
                        }
                        .into(),
                    ),
                },
                4.7,
            );
        } else if id % 2 == 0 {
            phase("tool", Some("terminal"), 2.5);
        }
    }
    run
}

pub(super) fn accent(on: &Ground, status: Status) -> Color {
    match status {
        Status::Checking => Color::srgb(if on.kit.dark { 0xc6a6ff } else { 0x6931ab }),
        Status::Correcting => Color::srgb(if on.kit.dark { 0xff9c78 } else { 0xa43a14 }),
        Status::Active => {
            if on.kit.dark {
                Color::srgb(0x82c1ff)
            } else {
                Color::srgb(0x185dae)
            }
        }
        Status::Waiting | Status::Approval => {
            if on.kit.dark {
                Color::srgb(0xf3bf6b)
            } else {
                Color::srgb(0x885408)
            }
        }
        Status::Done => on.good,
        Status::Partial => on.partial(),
        Status::Failed => on.bad,
        Status::Stopped => on.mute,
    }
}
fn dot(color: Color) -> El {
    el().size(7., 7.).radius(4.).fill(color).a11y_hidden()
}
fn category(w: &Worker) -> usize {
    match w.status {
        Status::Active | Status::Checking | Status::Correcting => 1,
        Status::Waiting | Status::Approval => 2,
        Status::Done => 3,
        Status::Failed => 4,
        Status::Partial => 5,
        Status::Stopped => 6,
    }
}
fn face(w: &Worker, size: f32) -> El {
    art::face(PEOPLE.iter().position(|p| p.0 == w.role).unwrap_or_default(), size)
}
fn back(on: &Ground) -> El {
    let lang = on.lang;
    parts::button(on, Kind::Plain, lang.text("กลับแชท"))
        .small()
        .icon(&icons::CHAT)
        .on_press(|s: &mut Screen| s.studio.page = None)
        .build()
}
fn select(s: &mut Screen, id: u64) {
    s.studio.dashboard.selected = Some(id);
}
fn open(on: &Ground, w: &Worker, selected: bool, key: &str, label: String) -> El {
    let id = w.id;
    let ink = accent(on, w.status);
    let fill = if selected {
        look::toward(on.field, ink, 0.15)
    } else if w.status.running() {
        look::toward(on.field, ink, 0.065)
    } else {
        on.field
    };
    row()
        .key(format!("swarm-{key}-{id}"))
        .role("button")
        .focusable(true)
        .label(label)
        .description(parts::honest(&format!(
            "{} · {} · {}",
            on.lang.text(&w.role),
            on.lang.activity(w.activity()),
            w.task
        )))
        .fill(fill)
        .radius(9.)
        .border(
            if selected { 2. } else { 1. },
            if selected {
                ink
            } else if w.status.running() {
                look::toward(on.line, ink, 0.55)
            } else {
                on.line
            },
        )
        .hover_fill(on.touched(fill))
        .press_fill(on.pressed(fill))
        .items_center()
        .on_press(move |s: &mut Screen| select(s, id))
}

fn signal(on: &Ground, status: Status) -> El {
    let color = accent(on, status);
    if status.running() {
        row()
            .gap(1.)
            .items_center()
            .a11y_hidden()
            .children([6., 12., 8.].map(|h| el().size(2., h).radius(1.).fill(color)))
    } else {
        dot(color)
    }
}

pub(super) fn page(s: &Screen, on: &Ground, width: f32, height: f32) -> El {
    let lang = on.lang;
    let opts = &s.studio.dashboard;
    let chat = s.shell.shown().and_then(|slot| s.shell.chat(slot));
    let working = chat.is_some_and(|c| c.works());
    let asked = opts.team.and_then(|team| chat?.teams().find(|run| run.key() == team));
    // a turn that goes on may send out another one
    let last = || chat?.teams().next_back().filter(|run| !working || !run.over);
    let live = asked.or_else(last);
    let sample = live.is_none() && !working && opts.sample.is_some();
    let run = live.or_else(|| opts.sample.as_ref().filter(|_| sample));
    let pad = if width >= 800. { 24. } else { 12. };
    let room = width - 2. * pad;
    let split = room >= 610.;
    let title_height = if room < 550. { 36. } else { 44. };
    let drag_height = if width >= 600. { 36. } else { 4. };
    let header = row()
        .h(title_height)
        .w_full()
        .items_center()
        .gap(8.)
        .child(
            text("Swarm Dashboard")
                .role("heading")
                .font(if room < 550. { look::HEAD } else { look::TITLE })
                .color(on.ink)
                .grow(1.)
                .w(0.)
                .truncate(),
        )
        .children((sample && room >= 560.).then(|| {
            parts::button(on, Kind::Plain, lang.text("ปิดตัวอย่าง"))
                .small()
                .on_press(|s: &mut Screen| s.studio.dashboard = Options::default())
                .build()
        }))
        .child(back(on));
    let mut page = col()
        .w_full()
        .h_full()
        .px(pad)
        .pb(12.)
        .gap(10.)
        .child(row().h(drag_height).w_full().window_drag())
        .child(header);
    let Some(run) = run else {
        let waiting = chat.is_some_and(|c| !c.asks.is_empty());
        let hint = if waiting {
            lang.text("มีคำขอรออนุมัติในแชท")
        } else if working {
            lang.text("รอหัวหน้าทีมมอบงานให้เอเจนต์")
        } else {
            lang.text("เลือกทีมในแชทแล้วส่งงาน สถานะและสายการมอบงานจะแสดงที่นี่")
        };
        return page.child(
            col()
                .grow(1.)
                .w_full()
                .center()
                .gap(14.)
                .child(art::bot(56.))
                .child(text("Dynamic Swarm").font(look::HEAD).color(on.ink))
                .child(small(hint, on.mute).max_w(room - 24.).wrap())
                .children((!working).then(|| {
                    parts::button(on, Kind::First, lang.text("ดูตัวอย่าง 32 ตัว"))
                        .small()
                        .on_press(|s: &mut Screen| s.studio.dashboard.preview())
                        .build()
                })),
        );
    };
    let working = working && !run.over;
    let mut counts = [run.workers.len(), 0, 0, 0, 0, 0, 0];
    for worker in &run.workers {
        counts[category(worker)] += 1;
    }
    let depth = run.workers.iter().map(|w| w.depth).max().unwrap_or_default();
    let label = if sample {
        lang.text("ตัวอย่าง · ไม่มีการเรียก API")
    } else if working {
        lang.text("สด")
    } else {
        lang.text("จบรอบ")
    };
    let mut sub = if lang.english() {
        format!("{label}   ·   {} tasks   ·   Depth L{depth}", counts[0])
    } else {
        format!("{label}   ·   {} งาน   ·   ลึกสุด L{depth}", counts[0])
    };
    // it was not kept of every team
    if run.limit > 0 {
        sub += &if lang.english() {
            format!("   ·   Up to {} agents", run.limit)
        } else {
            format!("   ·   สูงสุด {} ตัว", run.limit)
        };
    }
    if room >= 800. {
        let passed = run.workers.iter().filter(|w| w.review == Some(Review::Passed)).count();
        let checking = run.workers.iter().filter(|w| w.status == Status::Checking).count();
        let fixing = run.workers.iter().filter(|w| w.status == Status::Correcting).count();
        let fixed = run
            .workers
            .iter()
            .filter(|w| w.review == Some(Review::Passed) && w.corrections > 0)
            .count();
        sub.push_str(&if lang.english() {
            format!("   ·   Reviewing {checking}   ·   Revising {fixing}   ·   Passed {passed}   ·   Fixed {fixed}")
        } else {
            format!("   ·   กำลังตรวจ {checking}   ·   กำลังแก้ {fixing}   ·   ผ่าน {passed}   ·   แก้แล้ว {fixed}")
        });
    }
    let needs = !sample && chat.is_some_and(|c| c.asks.iter().any(|a| a.answered.is_none()));
    let status_height = if room < 460. {
        42.
    } else if needs {
        36.
    } else {
        21.
    };
    page = page.child(
        row()
            .w_full()
            .h(status_height)
            .gap(7.)
            .items_center()
            .child(dot(if sample {
                on.mute
            } else if working {
                on.good
            } else {
                on.ink
            }))
            .child(small(sub, on.mute).grow(1.).w(0.).wrap())
            .children(needs.then(|| {
                parts::button(on, Kind::First, lang.text("ไปตอบในแชท"))
                    .small()
                    .on_press(|s: &mut Screen| s.studio.page = None)
                    .build()
            })),
    );
    // Keep the delegators in a filtered workflow, without counting them as matches.
    let branch = run.branch();
    let matches = |w: &Worker| opts.filter == 0 || category(w) == opts.filter;
    let mut included = std::collections::BTreeSet::new();
    for &w in branch.iter().filter(|w| matches(w)) {
        let mut next = Some(w);
        while let Some(node) = next {
            if !included.insert(node.id) {
                break;
            }
            next = node.parent.and_then(|id| run.find(id));
        }
    }
    let visible = branch
        .into_iter()
        .filter(|w| included.contains(&w.id))
        .collect::<Vec<_>>();
    let chosen = opts
        .selected
        .filter(|id| included.contains(id))
        .and_then(|id| run.find(id));
    if !split && let Some(w) = chosen {
        return page
            .child(
                parts::button(on, Kind::Plain, lang.text("กลับไปดูทุกงาน"))
                    .small()
                    .on_press(|s: &mut Screen| s.studio.dashboard.selected = None)
                    .build(),
            )
            .child(detail(s, on, run, w, sample, chat).grow(1.).h(0.));
    }
    // Prioritize corrections and inspections unless the user pins a node.
    let chosen = chosen.or_else(|| {
        visible.iter().copied().filter(|w| matches(w)).max_by_key(|w| {
            (
                w.status == Status::Correcting,
                w.status == Status::Checking,
                w.status.running(),
                w.status == Status::Approval,
                w.depth,
                std::cmp::Reverse(w.id),
            )
        })
    });
    let selected = chosen.map(|w| w.id);
    let filters = [
        lang.text("ทั้งหมด"),
        lang.text("ทำงาน"),
        lang.text("รอ"),
        lang.text("เสร็จ"),
        lang.text("มีปัญหา"),
        lang.text(crate::words::STEP_PARTIAL),
        lang.text(crate::words::STEP_STOPPED),
    ];
    let groups = [
        Status::Active,
        Status::Active,
        Status::Waiting,
        Status::Done,
        Status::Failed,
        Status::Partial,
        Status::Stopped,
    ];
    let visible_filters = (0..filters.len()).filter(|&i| i < 5 || counts[i] > 0 || opts.filter == i);
    let per_filter = room / visible_filters.clone().count() as f32;
    let narrow = per_filter < 60.;
    let filters = visible_filters.map(|i| {
        let label = filters[i];
        let name = format!("{label} {}", counts[i]);
        let color = if i == 0 { on.ink } else { accent(on, groups[i]) };
        let compact = match groups[i] {
            Status::Waiting if narrow => Some(&icons::RUNNING),
            Status::Failed if narrow => Some(&icons::CLOSE),
            Status::Partial if per_filter < 84. => Some(&icons::PARTIAL),
            Status::Stopped if per_filter < 84. => Some(&icons::STOP),
            _ => None,
        };
        let selected = i == opts.filter;
        let fill = if selected { on.pressed(on.field) } else { on.field };
        row()
            .role("button")
            .focusable(true)
            .label(name.clone())
            .key(format!("swarm-filter-{i}"))
            .px(if per_filter < 98. { 3. } else { 10. })
            .h(33.)
            .gap(if narrow { 3. } else { 6. })
            .items_center()
            .justify_center()
            .grow(1.)
            .radius(9.)
            .fill(fill)
            .border(1., if selected { on.edge } else { on.line })
            .hover_fill(on.touched(fill))
            .children((i > 0 && per_filter >= 102.).then(|| dot(color)))
            .children(compact.map(|icon| parts::icon(icon, color)))
            .child(strong(
                if compact.is_some() {
                    counts[i].to_string()
                } else if per_filter < 84. {
                    format!(
                        "{} {}",
                        [
                            lang.text("รวม"),
                            lang.text("ทำ"),
                            lang.text("รอ"),
                            lang.text("จบ"),
                            lang.text("ปัญหา")
                        ][i],
                        counts[i]
                    )
                } else {
                    name
                },
                color,
            ))
            .on_press(move |s: &mut Screen| {
                let dash = &mut s.studio.dashboard;
                dash.filter = i;
                dash.view.fit();
                dash.selected = None;
            })
    });
    page = page.child(row().w_full().gap(if narrow { 2. } else { 5. }).children(filters));
    // Reserve the header, status, filters, four gaps and bottom inset before
    // first paint. Graph buttons must already be hit-testable on that frame.
    let inspector_width = (room * 0.32).clamp(268., 366.).round();
    let panel_width = if split { room - inspector_width - 14. } else { room };
    let panel_height = height - drag_height - title_height - status_height - 33. - 4. * 10. - 12.;
    let tree = if visible.is_empty() {
        col()
            .grow(1.)
            .h_full()
            .center()
            .child(small(lang.text("ไม่มีงานในสถานะนี้"), on.mute))
    } else {
        graph::surface(
            on,
            &opts.view,
            &visible,
            selected,
            counts[1],
            [panel_width, panel_height],
        )
    };
    let inspector = chosen
        .filter(|_| split)
        .map(|w| detail(s, on, run, w, sample, chat).w(inspector_width).h_full());
    page.child(
        row()
            .w_full()
            .grow(1.)
            .min_h(0.)
            .gap(14.)
            .child(tree)
            .children(inspector),
    )
}

fn detail(s: &Screen, on: &Ground, run: &Run, w: &Worker, sample: bool, chat: Option<&crate::chat::Chat>) -> El {
    let lang = on.lang;
    let ink = accent(on, w.status);
    let mut path = vec![w];
    while let Some(parent) = path.last().and_then(|node| node.parent).and_then(|id| run.find(id)) {
        path.push(parent);
    }
    let mut detail = col()
        .key(format!("inspection-{}", w.id))
        .w_full()
        .grow(1.)
        .min_h(0.)
        .pr(6.)
        .scroll(ScrollSpec::default())
        .gap(7.)
        .child(
            row().w_full().gap(10.).items_center().child(face(w, 40.)).child(
                col()
                    .grow(1.)
                    .w(0.)
                    .child(
                        text(format!("#{}  {}  ·  L{}", w.id, lang.text(&w.role), w.depth))
                            .font(look::HEAD)
                            .color(on.ink)
                            .wrap(),
                    )
                    .child(
                        strong(parts::honest(&lang.activity(w.activity())), ink)
                            .w_full()
                            .wrap_anywhere(),
                    ),
            ),
        )
        .children(
            chat.filter(|_| !sample)
                .and_then(|chat| super::context::worker(on, chat, run, w.id)),
        )
        .children(w.verification().map(|verdict| {
            let verdict = lang.text(verdict);
            let color = if w.review == Some(Review::Passed) {
                on.good
            } else {
                on.bad
            };
            strong(
                if lang.english() {
                    format!("Review  {verdict}  ·  Revisions {}", w.corrections)
                } else {
                    format!("ผลตรวจ  {verdict}  ·  แก้ไข {} ครั้ง", w.corrections)
                },
                color,
            )
            .w_full()
            .wrap()
        }))
        .child(strong(lang.text("งานที่ได้รับ"), on.mute).pt(8.))
        .child(
            lines(parts::honest(if sample { lang.text(&w.task) } else { &w.task }), on.ink)
                .selectable(true)
                .wrap_anywhere(),
        );
    if !w.report.is_empty() {
        let report = if sample { lang.text(&w.report) } else { &w.report };
        let report = talk::written(report, false, s.studio.embedded).hard_breaks(true);
        detail = detail
            .child(strong(lang.text("ผลลัพธ์"), on.mute).pt(8.))
            .child(report.render(&on.bubble()));
    }
    let link = |node: &Worker| {
        let name = format!("L{}   #{}  {}", node.depth, node.id, lang.text(&node.role));
        open(on, node, node.id == w.id, "link", name.clone())
            .w_full()
            .h(34.)
            .px(9.)
            .gap(7.)
            .child(face(node, 21.))
            .child(strong(name, on.ink).grow(1.).w(0.).truncate())
            .child(signal(on, node.status))
    };
    detail = detail
        .child(strong(lang.text("สายการมอบงาน"), on.mute).pt(8.))
        .child(
            row()
                .gap(8.)
                .items_center()
                .child(art::bot(21.))
                .child(small("L0   Waja", on.ink)),
        )
        .child(col().w_full().children(path.iter().rev().map(|node| {
            let color = accent(on, node.status);
            row()
                .w_full()
                .items_center()
                .child(
                    el().size(22., 42.)
                        .child(
                            el().absolute(10., 0.)
                                .size(1.5, if node.id == w.id { 21. } else { 42. })
                                .fill(on.edge),
                        )
                        .child(el().absolute(10., 20.).size(12., 1.5).fill(color))
                        .child(el().absolute(7., 17.).size(7., 7.).radius(4.).fill(color)),
                )
                .child(link(node).grow(1.).w(0.))
        })));
    let children = run
        .workers
        .iter()
        .filter(|c| c.parent == Some(w.id))
        .collect::<Vec<_>>();
    if !children.is_empty() {
        detail = detail
            .child(
                strong(
                    if lang.english() {
                        format!("Delegated to {} agents", children.len())
                    } else {
                        format!("ส่งต่อให้ {} ตัว", children.len())
                    },
                    on.mute,
                )
                .pt(8.),
            )
            .children(children.into_iter().map(link));
    }
    detail = detail
        .child(strong(lang.text("กิจกรรมล่าสุด"), on.mute).pt(8.))
        .children(w.history.iter().rev().map(|past| {
            row()
                .w_full()
                .gap(10.)
                .items_center()
                .children((!run.untimed).then(|| small(lang.took(past.at), on.mute).w(68.).wrap()))
                .child(
                    small(parts::honest(&lang.activity(&past.text)), on.ink)
                        .grow(1.)
                        .w(0.)
                        .wrap_anywhere(),
                )
        }));
    if let Some(tree) = &w.tree {
        detail = detail
            .child(strong(lang.text("สำเนาทำงาน"), on.mute).pt(8.))
            .child(lines(parts::honest(tree), on.ink).wrap_anywhere().selectable(true));
    }
    if sample {
        detail = detail.child(lines(lang.text("ข้อมูลตัวอย่างสำหรับทดลองหน้าจอ"), on.mute).pt(6.));
    }
    col()
        .padding(14.)
        .border(1., on.line)
        .fill(on.field)
        .radius(15.)
        .child(detail.scroll_bar_styled(on.bar()))
}
