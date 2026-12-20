//! Live supervisor view. The sample is local, explicitly selected, and never
//! participates in chat, permissions or execution.
use super::{
    art,
    parts::{self, Kind, icons, lines, small, strong},
    studio::PEOPLE,
    window::Screen,
};
use crate::{
    look::{self, Ground},
    swarm::{Run, Status, Worker},
    words,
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
    selected: Option<u64>,
    filter: usize,
}

impl Options {
    pub(super) fn preview(&mut self) {
        *self = Self {
            sample: Some(example()),
            selected: Some(5),
            filter: 0,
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
        } else if id == 9 {
            phase("approval", Some("terminal"), 2.);
        } else if id % 3 == 0 || id == 11 {
            let failed = id == 11;
            run.finish(
                &Step {
                    id,
                    state: if failed { StepState::Failed } else { StepState::Ok },
                    tool: None,
                    text: None,
                    took: Some(4.7),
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
                false,
            );
        } else if id % 2 == 0 {
            phase("tool", Some("terminal"), 2.5);
        }
    }
    run
}

fn accent(on: &Ground, status: Status) -> Color {
    match status {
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
        Status::Failed | Status::Stopped => on.bad,
    }
}
fn dot(color: Color) -> El {
    el().size(7., 7.).radius(4.).fill(color).a11y_hidden()
}
fn category(w: &Worker) -> usize {
    match w.status {
        Status::Active => 1,
        Status::Waiting | Status::Approval => 2,
        Status::Done => 3,
        Status::Failed | Status::Stopped => 4,
    }
}
fn face(w: &Worker, size: f32) -> El {
    art::face(PEOPLE.iter().position(|p| p.0 == w.role).unwrap_or_default(), size)
}
fn back(on: &Ground) -> El {
    parts::button(on, Kind::Plain, "กลับแชท")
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
    } else if w.status == Status::Active {
        look::toward(on.field, ink, 0.065)
    } else {
        on.field
    };
    row()
        .key(format!("swarm-{key}-{id}"))
        .role("button")
        .focusable(true)
        .label(label)
        .description(parts::honest(&format!("{} · {} · {}", w.role, w.activity(), w.task)))
        .fill(fill)
        .radius(9.)
        .border(
            if selected { 2. } else { 1. },
            if selected {
                ink
            } else if w.status == Status::Active {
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
    if status == Status::Active {
        row()
            .gap(1.)
            .items_center()
            .a11y_hidden()
            .children([6., 12., 8.].map(|h| el().size(2., h).radius(1.).fill(color)))
    } else {
        dot(color)
    }
}

fn branch_row(node: El, rails: &[bool], spacing: f32, children: bool, full: bool, state: Color, line: Color) -> El {
    let height = if full { 86. } else { 64. };
    let mid = height / 2.;
    let indent = 11. + spacing * rails.len() as f32 - 6.;
    let mut branch = row().w_full().h(height).items_center().pl(indent);
    let wire = |x, y, w, h, color| el().absolute(x, y).size(w, h).fill(color).a11y_hidden();
    for (i, &continues) in rails.iter().enumerate() {
        let x = 11. + i as f32 * spacing;
        if continues {
            branch = branch.child(wire(x, 0., 1.5, height, line));
        }
        if i + 1 == rails.len() {
            branch = branch
                .child(wire(x, 0., 1.5, mid, if continues { line } else { state }))
                .child(wire(x, mid - 1., spacing - 6., 2., state))
                .child(wire(x - 2., mid - 3., 6., 6., state).radius(3.));
        }
    }
    if children {
        branch = branch.child(wire(indent + 6., height - 8., 1.5, 8., line));
    }
    branch.child(node)
}

pub(super) fn page(s: &Screen, on: &Ground, width: f32) -> El {
    let opts = &s.studio.dashboard;
    let chat = s.shell.shown().and_then(|slot| s.shell.chat(slot));
    let working = chat.is_some_and(|c| c.works());
    let live = chat.map(|c| &c.swarm).filter(|r| !r.workers.is_empty());
    let sample = live.is_none() && !working && opts.sample.is_some();
    let run = live.or_else(|| opts.sample.as_ref().filter(|_| sample));
    let pad = if width >= 800. { 24. } else { 12. };
    let room = width - 2. * pad;
    let split = room >= 610.;
    let header = row()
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
            parts::button(on, Kind::Plain, "ปิดตัวอย่าง")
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
        .child(row().h(if width >= 600. { 36. } else { 4. }).w_full().window_drag())
        .child(header);
    let Some(run) = run else {
        let waiting = chat.is_some_and(|c| !c.asks.is_empty());
        let hint = if waiting {
            "มีคำขอรออนุมัติในแชท"
        } else if working {
            "รอหัวหน้าทีมมอบงานให้เอเจนต์"
        } else {
            "เลือกทีมในแชทแล้วส่งงาน สถานะและสายการมอบงานจะแสดงที่นี่"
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
                    parts::button(on, Kind::First, "ดูตัวอย่าง 32 ตัว")
                        .small()
                        .on_press(|s: &mut Screen| s.studio.dashboard.preview())
                        .build()
                })),
        );
    };
    let mut counts = [run.workers.len(), 0, 0, 0, 0];
    for worker in &run.workers {
        counts[category(worker)] += 1;
    }
    let depth = run.workers.iter().map(|w| w.depth).max().unwrap_or_default();
    let label = if sample {
        "ตัวอย่าง · ไม่มีการเรียก API"
    } else if working {
        "สด"
    } else {
        "จบรอบ"
    };
    let sub = format!(
        "{label}   ·   {} งาน   ·   ลึกสุด L{depth}   ·   สูงสุด {} ตัว",
        counts[0], run.limit
    );
    let needs = !sample && chat.is_some_and(|c| c.asks.iter().any(|a| a.answered.is_none()));
    page = page.child(
        row()
            .w_full()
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
                parts::button(on, Kind::First, "ไปตอบในแชท")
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
    let chosen = opts.selected.and_then(|id| run.find(id));
    if !split && let Some(w) = chosen {
        return page
            .child(
                parts::button(on, Kind::Plain, "กลับไปดูทุกงาน")
                    .small()
                    .on_press(|s: &mut Screen| s.studio.dashboard.selected = None)
                    .build(),
            )
            .child(detail(on, run, w, sample).grow(1.).h(0.));
    }
    let chosen = chosen
        .or_else(|| {
            visible
                .iter()
                .copied()
                .find(|w| w.status == Status::Active && matches(w))
        })
        .or_else(|| visible.iter().copied().find(|w| matches(w)));
    let selected = chosen.map(|w| w.id);
    let filters = ["ทั้งหมด", "ทำงาน", "รอ", "เสร็จ", "มีปัญหา"];
    let groups = [
        Status::Active,
        Status::Active,
        Status::Waiting,
        Status::Done,
        Status::Failed,
    ];
    let filters = filters.iter().enumerate().map(|(i, label)| {
        let name = format!("{label} {}", counts[i]);
        let color = if i == 0 { on.ink } else { accent(on, groups[i]) };
        let selected = i == opts.filter;
        let fill = if selected { on.pressed(on.field) } else { on.field };
        row()
            .role("button")
            .focusable(true)
            .label(name.clone())
            .key(format!("swarm-filter-{i}"))
            .px(if room < 490. { 3. } else { 10. })
            .h(33.)
            .gap(6.)
            .items_center()
            .justify_center()
            .grow(1.)
            .radius(9.)
            .fill(fill)
            .border(1., if selected { on.edge } else { on.line })
            .hover_fill(on.touched(fill))
            .children((i > 0 && room >= 510.).then(|| dot(color)))
            .child(strong(
                if room < 420. {
                    format!("{} {}", ["รวม", "ทำ", "รอ", "จบ", "ปัญหา"][i], counts[i])
                } else {
                    name
                },
                color,
            ))
            .on_press(move |s: &mut Screen| {
                let dash = &mut s.studio.dashboard;
                dash.filter = i;
                dash.selected = None;
            })
    });
    page = page.child(row().w_full().gap(5.).children(filters));
    let tree_width = if split {
        room - (room * 0.415).clamp(280., 440.) - 14.
    } else {
        room
    };
    let mut list = col()
        .key(format!("tree-{}", opts.filter))
        .w_full()
        .gap(0.)
        .pr(4.)
        .grow(1.)
        .min_h(0.)
        .scroll(ScrollSpec::default());
    if opts.filter == 0 && run.workers.len() > 1 {
        let columns = if tree_width >= 708. {
            16
        } else if tree_width >= 350. && run.workers.iter().all(|w| w.id < 100) || tree_width >= 440. {
            8
        } else {
            6
        };
        for chunk in run.workers.chunks(columns) {
            let size = (tree_width - 4. - (columns - 1) as f32 * 5.) / columns as f32;
            list = list.child(row().w_full().pb(5.).gap(5.).children(chunk.iter().map(|w| {
                open(on, w, Some(w.id) == selected, "cell", format!("{:02} ดูงาน", w.id))
                    .w(size)
                    .h(33.)
                    .gap(4.)
                    .justify_center()
                    .child(signal(on, w.status))
                    .child(strong(
                        format!("{:02}", w.id),
                        if w.status == Status::Active {
                            accent(on, w.status)
                        } else {
                            on.ink
                        },
                    ))
            })));
        }
    }
    list = list.child(
        row()
            .w_full()
            .pt(7.)
            .pb(3.)
            .gap(7.)
            .items_center()
            .child(art::bot(23.))
            .child(strong("Waja", on.ink))
            .child(small("หัวหน้าทีม  ·  L0", on.mute))
            .child(el().grow(1.))
            .child(strong(
                format!("กำลังทำงาน {} ตัว", counts[1]),
                accent(on, Status::Active),
            )),
    );
    if visible.is_empty() {
        list = list.child(lines("ไม่มีงานในสถานะนี้", on.mute));
    }
    let spacing = if tree_width < 440. { 14. } else { 23. };
    // A rail continues past the entire subtree only when a sibling follows.
    let mut rails = [false; 5];
    for (i, &w) in visible.iter().enumerate() {
        let level = w.depth;
        let lane = level as usize - 1;
        let after = &visible[i + 1..];
        rails[lane] = after.iter().take_while(|n| n.depth >= level).any(|n| n.depth == level);
        let children = after.first().is_some_and(|n| n.parent == Some(w.id));
        let indent = 5. + spacing * level as f32;
        let parent = w
            .parent
            .map(|id| format!("จาก #{id}"))
            .unwrap_or_else(|| "จาก Waja".into());
        let role = format!("#{}  {}", w.id, w.role);
        let label = format!("{role} · {parent} · L{level}");
        let state = accent(on, w.status);
        let body = col()
            .grow(1.)
            .w(0.)
            .gap(2.)
            .child(
                row()
                    .w_full()
                    .gap(6.)
                    .items_center()
                    .child(strong(&role, on.ink).grow(1.).w(0.).truncate())
                    .child(small(format!("{parent}   L{level}"), on.mute)),
            )
            .children(matches(w).then(|| small(parts::honest(&w.task), on.mute).w_full().truncate()))
            .child(
                row()
                    .w_full()
                    .items_center()
                    .gap(6.)
                    .child(signal(on, w.status))
                    .child(strong(parts::honest(w.activity()), state).grow(1.).w(0.).truncate())
                    .children(w.took.map(|t| small(words::took(t), on.mute))),
            );
        let node = open(on, w, Some(w.id) == selected, "node", label)
            .grow(1.)
            .w(0.)
            .gap(8.)
            .px(8.)
            .h(if matches(w) { 74. } else { 52. })
            .child(face(w, if tree_width - indent < 265. { 23. } else { 30. }))
            .child(body.a11y_hidden());
        list = list.child(branch_row(
            node,
            &rails[..=lane],
            spacing,
            children,
            matches(w),
            state,
            on.edge,
        ));
    }
    let tree = col().h_full().w(tree_width).child(list.scroll_bar_styled(on.bar()));
    let inspector = chosen
        .filter(|_| split)
        .map(|w| detail(on, run, w, sample).grow(1.).w(0.).h_full());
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

fn detail(on: &Ground, run: &Run, w: &Worker, sample: bool) -> El {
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
                        text(format!("#{}  {}  ·  L{}", w.id, w.role, w.depth))
                            .font(look::HEAD)
                            .color(on.ink)
                            .wrap(),
                    )
                    .child(strong(parts::honest(w.activity()), ink).w_full().wrap_anywhere()),
            ),
        )
        .child(strong("งานที่ได้รับ", on.mute).pt(8.))
        .child(lines(parts::honest(&w.task), on.ink).selectable(true).wrap_anywhere());
    if !w.report.is_empty() {
        detail = detail
            .child(strong("ผลลัพธ์", on.mute).pt(8.))
            .child(lines(parts::honest(&w.report), on.ink).selectable(true).wrap_anywhere());
    }
    let link = |node: &Worker| {
        let name = format!("L{}   #{}  {}", node.depth, node.id, node.role);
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
        .child(strong("สายการมอบงาน", on.mute).pt(8.))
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
            .child(strong(format!("ส่งต่อให้ {} ตัว", children.len()), on.mute).pt(8.))
            .children(children.into_iter().map(link));
    }
    detail = detail
        .child(strong("กิจกรรมล่าสุด", on.mute).pt(8.))
        .children(w.history.iter().rev().map(|(secs, desc)| {
            row()
                .w_full()
                .gap(10.)
                .items_center()
                .child(small(words::took(*secs), on.mute).w(68.).wrap())
                .child(small(parts::honest(desc), on.ink).grow(1.).w(0.).wrap_anywhere())
        }));
    if let Some(tree) = &w.tree {
        detail = detail
            .child(
                strong(
                    if w.active() {
                        "Git Worktree"
                    } else {
                        "Git Worktree ที่ใช้"
                    },
                    on.mute,
                )
                .pt(8.),
            )
            .child(lines(parts::honest(tree), on.ink).wrap_anywhere().selectable(true));
    }
    if sample {
        detail = detail.child(lines("ข้อมูลตัวอย่างสำหรับทดลองหน้าจอ", on.mute).pt(6.));
    }
    col()
        .padding(14.)
        .border(1., on.line)
        .fill(on.field)
        .radius(15.)
        .child(detail.scroll_bar_styled(on.bar()))
}
