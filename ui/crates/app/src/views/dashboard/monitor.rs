//! One long lane for each worker, all on one scale of time.
use super::{Pick, Team, Worker, accent, agents, crew};
use crate::{look, views::parts};
use rune::{El, ScrollSpec, col, el, row, text};
use rune_kit::ScrollBar;

const HIGH: f32 = 27.;
/// Narrower than this there is no room for the role beside the task.
const ROLES: f32 = 520.;

/// The time between two lines of the scale, so that this is not more than `most` times in it.
fn step(span: f64, most: f64) -> f64 {
    let steps = [
        1., 2., 5., 10., 15., 30., 60., 120., 300., 600., 900., 1800., 3600., 7200., 14400.,
    ];
    let fits = |step: &f64| span / step <= most;
    steps
        .into_iter()
        .find(fits)
        .unwrap_or((span / most / 3600.).ceil() * 3600.)
}

pub(super) fn lanes(team: &Team, workers: &[&Worker], about: Option<u64>, wide: f32) -> El {
    let (on, times) = (team.on, team.times);
    let key = team.run.key();
    let roles = wide >= ROLES;
    let (name, state) = ((wide * if roles { 0.31 } else { 0.4 }).round(), 98.);
    let room = wide - name - state;
    let font = look::META.features("\"tnum\"");
    // the first of them says what they count
    let step = step(times.span, f64::from((room / 58.).floor().clamp(1., 5.)));
    let (unit, one) = match (step as u64, on.lang.english()) {
        (0..60, false) => ("วินาที", 1.),
        (60..3600, false) => ("นาที", 60.),
        (_, false) => ("ชั่วโมง", 3600.),
        (0..60, true) => ("sec", 1.),
        (60..3600, true) => ("min", 60.),
        (_, true) => ("hours", 3600.),
    };
    let marks: Vec<(f32, String)> = (0..)
        .map(|n| f64::from(n) * step)
        .take_while(|at| *at <= times.span && !team.run.untimed)
        .map(|at| {
            let says = if at == 0. {
                format!("0 {unit}")
            } else {
                (at / one).to_string()
            };
            ((at / times.span) as f32 * room, says)
        })
        .collect();
    // the last line may be too near to the end to be told
    let fits = |(at, says): &&(f32, String)| at + 4. + rune::text::measure(says, &[], font, None).0.ceil() <= room;
    let scale = el().size(room, 18.).children(
        marks
            .iter()
            .filter(fits)
            .map(|(at, says)| text(says.clone()).font(font).color(on.mute).absolute(at + 4., 0.)),
    );
    let head = row()
        .w_full()
        .h(24.)
        .a11y_hidden()
        .child(
            text(crew::tr(on, "Task", "งาน"))
                .font(font)
                .color(on.mute)
                .w(name)
                .pl(6.),
        )
        .child(scale)
        .child(text(crew::tr(on, "State", "สถานะ")).font(font).color(on.mute).pl(IN));
    let high = workers.len() as f32 * HIGH;
    let lines = marks.iter().map(|(at, _)| {
        el().absolute(name + at, 0.)
            .size(1., high)
            .fill(on.soft_border())
            .a11y_hidden()
    });
    let rows = workers.iter().map(|w| {
        let id = w.id;
        // a long task leaves no room for the role, which the face and the details tell too
        let duty = parts::honest(w.duty());
        let role = agents::name(team.s, w).to_owned();
        let long = |words: &str, font| rune::text::measure(words, &[], font, None).0.ceil();
        let both = long(&duty, look::medium(look::SMALL)) + long(&role, look::META);
        let role = (roles && both <= name - ROUND).then(|| text(role).font(look::META).color(on.mute));
        crew::press(team.s, on, w, about == Some(id))
            .key(format!("lane-{id}"))
            .w_full()
            .h(HIGH)
            .on_press(move |s: &mut super::Screen| Pick::Dashboard.choose(s, key, id))
            .child(
                row()
                    .a11y_hidden()
                    .w(name)
                    .pl(6.)
                    .pr(8.)
                    .gap(8.)
                    .items_center()
                    .child(team.face(w, 20.))
                    .child(
                        text(duty)
                            .font(look::medium(look::SMALL))
                            .color(on.ink)
                            .truncate()
                            .shrink(),
                    )
                    .children(role),
            )
            .child(times.lane(on, w, room, 10.))
            .child(
                text(crew::doing(on, w.doing))
                    .a11y_hidden()
                    .font(look::medium(look::META))
                    .color(accent(on, w.status))
                    .w(state)
                    .pl(IN)
                    .truncate(),
            )
    });
    let rows = col().w_full().h(high).children(lines).children(rows);
    col().w_full().grow(1.).min_h(0.).child(head).child(
        col()
            .key("monitor-lanes")
            .w_full()
            .grow(1.)
            .min_h(0.)
            .scroll(ScrollSpec::default())
            .child(rows)
            .scroll_bar_styled(on.bar()),
    )
}

/// Ahead of the state of a worker.
const IN: f32 = 14.;
/// What of the first column is neither the task nor the role: the ends, the face and two gaps.
const ROUND: f32 = 50.;

#[cfg(test)]
mod tests {
    use super::step;

    #[test]
    fn the_scale_of_time_has_a_few_round_steps_however_long_it_is() {
        assert_eq!(
            [1., 7., 21.8, 60., 301., 7000.].map(|span| step(span, 5.)),
            [1., 2., 5., 15., 120., 1800.]
        );
        for span in [1., 59., 3601., 86_400., 400_000.] {
            for most in [1., 2., 5.] {
                assert!(span / step(span, most) <= most, "{span}: {}", step(span, most));
            }
        }
    }
}
