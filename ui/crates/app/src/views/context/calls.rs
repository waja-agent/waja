//! What the calls to the models took: added up, and one by one for each agent of a team.
use std::collections::BTreeMap;

use rune::{El, col, row, text};
use waja_protocol::Sample;

use super::super::parts::{icons, lines};
use super::super::window::Screen;
use super::ledger::{card, part};
use super::usage::whole;
use super::{model, tr};
use crate::chat::{Chat, Item, Sent};
use crate::look::{self, Ground};
use crate::swarm::Run;

#[derive(Default)]
pub(super) struct Totals {
    pub input: u64,
    pub output: u64,
    cached: u64,
    eligible: u64,
    pub decode: u64,
    pub generated: u64,
    ms: u64,
    pub calls: usize,
    pub missing: usize,
}
impl Totals {
    pub fn of<'a>(samples: impl Iterator<Item = &'a Sample>) -> Self {
        let mut t = Self::default();
        for s in samples {
            t.calls += 1;
            t.ms = t.ms.saturating_add(s.ms);
            t.input = t.input.saturating_add(s.input.unwrap_or_default());
            t.output = t.output.saturating_add(s.output.unwrap_or_default());
            if s.input.is_none() || s.output.is_none() {
                t.missing += 1;
            }
            if let (Some(n), Some(read)) = (s.input, s.cached) {
                t.cached = t.cached.saturating_add(read.min(n));
                t.eligible = t.eligible.saturating_add(n);
            }
            if let Some(output) = s.output
                && s.decode_ms > 0
            {
                t.decode = t.decode.saturating_add(s.decode_ms);
                t.generated = t.generated.saturating_add(output);
            }
        }
        t
    }
    pub fn speed(&self) -> String {
        if self.decode == 0 || self.generated == 0 {
            "— tok/s".into()
        } else {
            format!("{:.1} tok/s", self.generated as f64 * 1000. / self.decode as f64)
        }
    }
    pub fn tokens(&self) -> String {
        let n = self.input.saturating_add(self.output);
        if self.missing == 0 {
            whole(n)
        } else if n > 0 {
            format!("≥{}", whole(n))
        } else {
            "—".into()
        }
    }
    pub fn cache(&self) -> String {
        if self.eligible == 0 {
            "—".into()
        } else {
            format!("{:.2}%", 100. * self.cached as f64 / self.eligible as f64)
        }
    }
}

fn raw_line(on: &Ground, s: &Sample, index: usize) -> El {
    let label = match s.kind.as_str() {
        "compaction" => tr(on, "Context summary", "สรุปบริบท"),
        "approval" => tr(on, "Permission check", "ตรวจสิทธิ์"),
        "warming" => tr(on, "Cache kept warm", "ต่ออายุ cache"),
        "review" => tr(on, "Review", "ตรวจคำตอบ"),
        _ if s.tools.is_empty() => tr(on, "Reply", "ตอบกลับ"),
        _ => tr(on, "Tool request", "ขอใช้เครื่องมือ"),
    };
    let tools = s.tools.join(", ");
    let show = |v: Option<u64>| v.map(|n| n.to_string()).unwrap_or_else(|| "—".into());
    let who = s.worker.map(|id| format!(" · #{id}")).unwrap_or_default();
    let t = Totals::of(std::iter::once(s));
    col()
        .w_full()
        .gap(3.)
        .py(6.)
        .child(lines(format!("{}  {label}{who}  {tools}", index + 1), on.ink).wrap_anywhere())
        .child(
            lines(
                format!(
                    "{} / {}  ·  {}  ·  {}",
                    s.provider,
                    model(s),
                    on.lang.took(s.ms as f64 / 1000.),
                    t.speed()
                ),
                on.mute,
            )
            .wrap_anywhere(),
        )
        .child(lines(
            format!(
                "↑ {}   ↓ {}   ·   Cache {}   ·   {} {}",
                show(s.input),
                show(s.output),
                show(s.cached),
                tr(on, "Thinking", "คิด"),
                show(s.reasoning)
            ),
            on.mute,
        ))
}

fn tool_names(samples: &[&Sample]) -> String {
    let mut names = BTreeMap::new();
    for name in samples.iter().flat_map(|s| &s.tools) {
        *names.entry(name).or_insert(0usize) += 1;
    }
    names
        .into_iter()
        .map(|(name, n)| format!("{name} ×{n}"))
        .collect::<Vec<_>>()
        .join("  ·  ")
}

pub(in crate::views) fn worker(on: &Ground, chat: &Chat, run: &Run, id: u64) -> Option<El> {
    let samples = if !run.over && (chat.works() || !chat.items.live.is_empty()) {
        &chat.items.live
    } else {
        // what a turn took is known by its answer, and the numbers of workers may be there again in another
        let usage = &chat.items.usage;
        let turn = if run.key() == u64::MAX {
            usage.last_key_value()
        } else {
            usage.range(run.key()..).next()
        };
        let asked = |item: &Item| matches!(item, Item::User { state: Sent::Read, .. });
        let (answer, usage) = turn?;
        if chat.items.between(run.key(), *answer).iter().any(asked) {
            return None;
        }
        &usage.samples
    };
    let group = samples.iter().filter(|s| s.worker == Some(id)).collect::<Vec<_>>();
    let first = group.first()?;
    let t = Totals::of(group.iter().copied());
    Some(
        col()
            .w_full()
            .gap(4.)
            .child(lines(format!("{} · {} tok · {}", model(first), t.tokens(), t.speed()), on.ink).wrap_anywhere())
            .children((!tool_names(&group).is_empty()).then(|| lines(tool_names(&group), on.mute).wrap_anywhere())),
    )
}

/// The tokens and the calls of all of them, on one card.
pub(super) fn sums(on: &Ground, sum: &Totals) -> El {
    let cell = |name: &'static str, n: u64| {
        row()
            .gap(5.)
            .items_center()
            .child(text(name).font(look::PART).color(on.mute))
            .child(text(whole(n)).font(look::medium(look::TOKENS)).color(on.ink))
    };
    let cells = row()
        .w_full()
        .min_h(28.)
        .px(12.)
        .py(5.)
        .gap(14.)
        .flex_wrap()
        .items_center()
        .child(cell(tr(on, "Input", "ขาเข้า"), sum.input))
        .child(cell(tr(on, "Output", "ขาออก"), sum.output))
        .child(cell(tr(on, "Calls", "จำนวนครั้ง"), sum.calls as u64));
    let missing = (sum.missing > 0).then(|| {
        let says = tr(on, "Some calls have no token counts.", "บางคำขอไม่มีข้อมูลจำนวนโทเคน");
        col()
            .w_full()
            .px(12.)
            .py(7.)
            .child(text(says).font(look::MICRO).color(on.faint).wrap().w_full())
    });
    card(on, std::iter::once(cells).chain(missing).collect())
}

/// What each agent took. A press on one lists its calls.
pub(super) fn team(s: &Screen, on: &Ground, samples: &[Sample]) -> El {
    let mut groups = BTreeMap::<Option<u64>, Vec<&Sample>>::new();
    for sample in samples {
        groups.entry(sample.worker).or_default().push(sample);
    }
    let total = Totals::of(samples.iter());
    let turn = s.inspect.answer.is_some();
    let name = match (groups.keys().all(Option::is_none), turn) {
        (true, true) => tr(on, "Agent · this turn", "เอเจนต์ · รอบนี้"),
        (true, false) => tr(on, "Agent · latest turn", "เอเจนต์ · รอบล่าสุด"),
        (false, true) => tr(on, "Team · this turn", "ทีม · รอบนี้"),
        (false, false) => tr(on, "Team · latest turn", "ทีม · รอบล่าสุด"),
    };
    let rows = groups.into_iter().map(|(id, calls)| {
        let first = calls[0];
        let name = if let Some(id) = id {
            let parent = first.parent.map(|p| format!("#{p} → ")).unwrap_or_default();
            format!("L{}  {parent}#{id}  {}", first.depth, on.lang.text(&first.role))
        } else {
            tr(on, "Lead", "หัวหน้าทีม").into()
        };
        let sum = Totals::of(calls.iter().copied());
        let tools = tool_names(&calls);
        let open = s.inspect.expanded == Some(id);
        let label = format!(
            "{} · {} · {} {}",
            model(first),
            on.lang.took(sum.ms as f64 / 1000.),
            sum.calls,
            tr(on, if sum.calls == 1 { "call" } else { "calls" }, "ครั้ง")
        );
        let less = |says: String| text(says).font(look::MICRO).color(on.faint).wrap_anywhere().w_full();
        let head = row()
            .w_full()
            .gap(8.)
            .items_center()
            .child(
                rune::icon(if open { &icons::UNFOLDED } else { &icons::FOLD }, 13.)
                    .color(on.icon_mute())
                    .a11y_hidden(),
            )
            .child(text(name).font(look::UI).color(on.ink).wrap().grow(1.).w(0.))
            .child(
                text(format!("{} tok  ·  {}", sum.tokens(), sum.speed()))
                    .font(look::TOKENS)
                    .color(on.ink),
            );
        let line = col()
            .key(format!("usage-agent-{id:?}"))
            .role("button")
            .expanded(open)
            .focusable(true)
            .w_full()
            .px(12.)
            .py(6.)
            .gap(3.)
            .hover(on.hover())
            .press(on.press())
            .on_press(move |s: &mut Screen| s.inspect.expanded = (!open).then_some(id))
            .child(head)
            .child(
                col()
                    .w_full()
                    .pl(21.)
                    .gap(2.)
                    .child(less(label))
                    .children((!tools.is_empty()).then(|| less(tools))),
            );
        let listed = open.then(|| {
            let calls = calls.iter().enumerate().map(|(n, call)| raw_line(on, call, n));
            col().w_full().pl(33.).pr(12.).py(3.).fill(on.first()).children(calls)
        });
        col().w_full().child(line).children(listed)
    });
    let rows = rows.collect();
    part(
        on,
        name,
        format!("{} tok · {}", total.tokens(), total.speed()),
        card(on, rows),
    )
}
