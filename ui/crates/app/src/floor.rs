//! Where the workers of a team stand in the office of the chat, and the ways they walk there. The place
//! tells what a worker does: in its own corner it works, in the meeting room its answer is checked, at the
//! door it waits for the user, in the corridor are those that gave work on and the ones they gave it to,
//! and whoever is done is in the café. All of it is in points of the drawn picture, 2000 wide.
use std::collections::BTreeMap;

use crate::swarm::{Doing, Run, Worker};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Area {
    Corner(usize),
    Review,
    Cafe,
    Door,
    Hall,
}

/// The pictures of a figure, in the order of its sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pose {
    Stand,
    Walk,
    WalkOn,
    Away,
    AwayOn,
    Tablet,
    Mug,
    Think,
    Ask,
    Note,
    Sorry,
    Sit,
    SitSide,
    SitAway,
}

/// How a figure is seen. While it walks, `at` is the end of the straight line it is on, and it is there
/// in `secs` seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Seen {
    pub at: [f32; 2],
    pub secs: f32,
    pub walks: bool,
    pub pose: Pose,
    pub mirrored: bool,
    pub size: f32,
    /// What is nearer to the eye has a higher one.
    pub near: i16,
}

/// What came out of a look at the team.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Step {
    pub changed: bool,
    /// When to look again, if nothing else happens before.
    pub next: Option<f64>,
}

/// A place where one can stand or sit. Who stands does it in the pose of its work.
#[derive(Clone, Copy)]
struct Spot {
    at: [f32; 2],
    sits: Option<Pose>,
    mirrored: bool,
    /// For who sits: the chair hides a part of it.
    near: Option<i16>,
}

const fn stand(x: f32, y: f32) -> Spot {
    Spot {
        at: [x, y],
        sits: None,
        mirrored: false,
        near: None,
    }
}

const fn seat(x: f32, y: f32, pose: Pose, mirrored: bool, near: i16) -> Spot {
    Spot {
        at: [x, y],
        sits: Some(pose),
        mirrored,
        near: Some(near),
    }
}

const REVIEW: [Spot; 16] = [
    seat(734., 778., Pose::SitSide, false, 787),
    seat(878., 825., Pose::SitSide, true, 837),
    seat(731., 825., Pose::SitSide, false, 837),
    seat(877., 873., Pose::SitSide, true, 891),
    seat(815., 731., Pose::Sit, false, 716),
    seat(727., 873., Pose::SitSide, false, 891),
    seat(880., 778., Pose::SitSide, true, 787),
    seat(794., 926., Pose::SitAway, false, 959),
    stand(945., 800.),
    stand(948., 868.),
    stand(690., 930.),
    stand(895., 945.),
    stand(955., 940.),
    stand(840., 962.),
    stand(664., 985.),
    stand(722., 975.),
];
const CAFE: [Spot; 32] = [
    seat(1151., 767., Pose::Sit, false, 769),
    seat(1384., 795., Pose::SitSide, true, 817),
    seat(1096., 832., Pose::SitSide, false, 863),
    seat(1271., 832., Pose::SitSide, false, 863),
    seat(1211., 795., Pose::SitSide, true, 817),
    seat(1268., 795., Pose::SitSide, false, 817),
    seat(1212., 832., Pose::SitSide, true, 863),
    seat(1387., 832., Pose::SitSide, true, 863),
    seat(1094., 795., Pose::SitSide, false, 817),
    seat(1331., 854., Pose::SitAway, false, 899),
    seat(1155., 854., Pose::SitAway, false, 899),
    seat(1323., 767., Pose::Sit, false, 769),
    stand(1242., 912.),
    stand(1300., 918.),
    stand(1360., 914.),
    stand(1418., 912.),
    stand(1270., 946.),
    stand(1330., 950.),
    stand(1390., 948.),
    stand(1242., 978.),
    stand(1300., 982.),
    stand(1360., 980.),
    stand(1420., 978.),
    stand(1062., 850.),
    stand(1062., 780.),
    stand(1426., 850.),
    stand(1424., 780.),
    stand(1241., 860.),
    stand(1240., 760.),
    stand(1212., 950.),
    stand(1450., 948.),
    stand(1185., 742.),
];
const DOOR: [Spot; 5] = [
    stand(1050., 512.),
    stand(1130., 512.),
    stand(1090., 504.),
    stand(1008., 520.),
    stand(1170., 520.),
];
/// The corridor on both sides of the door.
const HALL: [Spot; 24] = [
    stand(690., 520.),
    stand(742., 524.),
    stand(792., 514.),
    stand(842., 524.),
    stand(892., 512.),
    stand(942., 524.),
    stand(717., 500.),
    stand(867., 498.),
    stand(917., 498.),
    stand(966., 502.),
    stand(816., 498.),
    stand(767., 500.),
    stand(1230., 520.),
    stand(1280., 524.),
    stand(1330., 514.),
    stand(1380., 524.),
    stand(1430., 514.),
    stand(1255., 500.),
    stand(1305., 498.),
    stand(1355., 498.),
    stand(1405., 498.),
    stand(640., 520.),
    stand(665., 500.),
    stand(1208., 502.),
];
/// So many who were given work by a worker stand with it. The others go to the corner of their role.
const WITH_IT: usize = 16;

/// The corners: one place in the middle, eight around it, and the outline of the floor for more.
struct Corner {
    middle: [f32; 2],
    around: [[f32; 2]; 8],
    outline: &'static [[f32; 2]],
    /// From where to where feet can stand, for more than eight.
    rows: [f32; 2],
}

const CORNERS: [Corner; 4] = [
    Corner {
        middle: [485., 372.],
        around: [
            [435., 372.],
            [550., 372.],
            [492., 300.],
            [495., 468.],
            [375., 305.],
            [608., 305.],
            [322., 388.],
            [664., 388.],
        ],
        outline: &[
            [500., 182.],
            [616., 182.],
            [766., 262.],
            [742., 452.],
            [500., 556.],
            [229., 440.],
            [246., 322.],
        ],
        rows: [292., 490.],
    },
    Corner {
        middle: [1500., 352.],
        around: [
            [1627., 372.],
            [1512., 372.],
            [1570., 300.],
            [1567., 468.],
            [1687., 305.],
            [1454., 305.],
            [1740., 388.],
            [1398., 388.],
        ],
        outline: &[
            [1490., 184.],
            [1622., 184.],
            [1826., 330.],
            [1833., 452.],
            [1575., 549.],
            [1354., 456.],
            [1339., 262.],
        ],
        rows: [292., 490.],
    },
    Corner {
        middle: [312., 768.],
        around: [
            [340., 755.],
            [420., 842.],
            [250., 760.],
            [325., 850.],
            [440., 755.],
            [232., 845.],
            [385., 935.],
            [290., 945.],
        ],
        outline: &[
            [160., 690.],
            [304., 640.],
            [560., 655.],
            [588., 684.],
            [548., 918.],
            [468., 981.],
            [298., 981.],
            [139., 850.],
        ],
        rows: [745., 950.],
    },
    Corner {
        middle: [1608., 806.],
        around: [
            [1660., 835.],
            [1745., 865.],
            [1640., 752.],
            [1590., 905.],
            [1680., 925.],
            [1572., 822.],
            [1825., 890.],
            [1765., 958.],
        ],
        outline: &[
            [1490., 684.],
            [1562., 636.],
            [1846., 640.],
            [1904., 700.],
            [1880., 892.],
            [1756., 985.],
            [1592., 985.],
            [1516., 912.],
        ],
        rows: [755., 955.],
    },
];

impl Corner {
    /// How far the floor goes to the left and to the right of the feet at `y`.
    fn sides(&self, y: f32) -> [f32; 2] {
        let next = self.outline.iter().cycle().skip(1);
        let cuts = self.outline.iter().zip(next).filter_map(|(a, b)| {
            let up = (a[1] <= y) != (b[1] <= y);
            up.then(|| a[0] + (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]))
        });
        cuts.fold([f32::MAX, f32::MIN], |[left, right], x| [left.min(x), right.max(x)])
    }

    /// The place of the `nth` of so many.
    fn place(&self, nth: usize, many: usize) -> [f32; 2] {
        if many <= 1 {
            return self.middle;
        }
        if many <= self.around.len() {
            return self.around[nth];
        }
        /// From the line on the floor.
        const EDGE: f32 = 48.;
        let (rows, wide) = if many <= 20 { (4, 5) } else { (5, 7) };
        let (row, along) = (nth / wide % rows, nth % wide);
        let y = self.rows[0] + (self.rows[1] - self.rows[0]) * row as f32 / (rows - 1) as f32;
        let [left, right] = self.sides(y);
        let gap = (right - left - 2. * EDGE) / (wide as f32 - 0.5);
        // each row stands between those before it, and who has no place left stands close to another one
        let half = if row % 2 == 1 { 0.5 } else { 0. };
        let more = (nth / (rows * wide)) as f32;
        [left + EDGE + gap * (along as f32 + half) + 9. * more, y + 7. * more]
    }
}

/// How large they are where the fullest corner has so many.
fn size(many: usize) -> f32 {
    match many {
        0..=1 => 1.,
        2 => 0.85,
        3..=4 => 0.7,
        5..=8 => 0.54,
        9..=20 => 0.47,
        _ => 0.4,
    }
}

/// Where one turns on the way from one place to another, and what is joined.
const TURNS: [[f32; 2]; 13] = [
    [560., 640.],
    [612., 522.],
    [640., 522.],
    [760., 522.],
    [1092., 522.],
    [1420., 522.],
    [1440., 522.],
    [1488., 640.],
    [592., 640.],
    [590., 800.],
    [668., 862.],
    [1490., 870.],
    [1432., 915.],
];
const JOINED: [[usize; 2]; 12] = [
    [0, 1],
    [1, 2],
    [2, 3],
    [3, 4],
    [4, 5],
    [5, 6],
    [6, 7],
    [1, 8],
    [8, 9],
    [9, 10],
    [7, 11],
    [11, 12],
];

fn far(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// The shortest way, by its turns.
fn way(from: [f32; 2], out: &[usize], to: [f32; 2], into: &[usize]) -> Vec<usize> {
    let mut long = [(f32::MAX, usize::MAX); TURNS.len()];
    for turn in out {
        long[*turn] = (far(from, TURNS[*turn]), usize::MAX);
    }
    for _ in 0..TURNS.len() {
        for [a, b] in JOINED {
            for [a, b] in [[a, b], [b, a]] {
                let by = long[a].0 + far(TURNS[a], TURNS[b]);
                if by < long[b].0 {
                    long[b] = (by, a);
                }
            }
        }
    }
    let whole = |turn: &usize| long[*turn].0 + far(TURNS[*turn], to);
    let last = into.iter().copied().min_by(|a, b| whole(a).total_cmp(&whole(b)));
    let mut way: Vec<usize> =
        std::iter::successors(last, |turn| Some(long[*turn].1).filter(|n| *n < TURNS.len())).collect();
    way.reverse();
    way
}

impl Area {
    /// The turns that one comes to first from here.
    fn exits(self) -> &'static [usize] {
        match self {
            Self::Corner(0) => &[2],
            Self::Corner(1) => &[5],
            Self::Corner(2) => &[0, 9],
            Self::Corner(_) => &[7, 11],
            Self::Review => &[10],
            Self::Cafe => &[12],
            Self::Door | Self::Hall => &[2, 3, 4, 5],
        }
    }

    fn in_corridor(self) -> bool {
        matches!(self, Self::Door | Self::Hall)
    }

    fn spot(self, seat: usize, many: usize) -> Spot {
        let spots: &[Spot] = match self {
            Self::Corner(corner) => {
                let [x, y] = CORNERS[corner].place(seat, many);
                return Spot {
                    mirrored: x > 1000.,
                    ..stand(x, y)
                };
            }
            Self::Review => &REVIEW,
            Self::Cafe => &CAFE,
            Self::Door => &DOOR,
            Self::Hall => &HALL,
        };
        let spot = spots[seat % spots.len()];
        // who finds no place stands behind another one
        match seat / spots.len() {
            0 => spot,
            more => stand(
                spot.at[0] + 14. * (more % 3) as f32,
                spot.at[1] - 20. * (more / 3) as f32,
            ),
        }
    }
}

/// How long something has to go on before anybody walks for it.
const HOLD: f64 = 0.35;
/// So many points of the picture in a second, and how long a way takes at least and at most.
const PACE: f64 = 800.;
const QUICK: f64 = 0.6;
const SLOW: f64 = 2.4;
/// What is nearer is looked at anew after going so far up or down.
const DEEP: f32 = 80.;

#[derive(Default)]
pub(crate) struct Floor {
    folk: BTreeMap<u64, Folk>,
    corners: Corners,
}

/// A straight line of a way, by its end.
struct Line {
    to: [f32; 2],
    /// The turn that is there.
    turn: Option<usize>,
    ends: f64,
}

struct Folk {
    area: Area,
    seat: usize,
    spot: Spot,
    /// Where it is to go if that lasts, and since when.
    wants: Option<(Area, f64)>,
    /// Where the line began that it is on, and when.
    from: ([f32; 2], Option<usize>, f64),
    way: std::collections::VecDeque<Line>,
    /// How long it had for this line when it was told to go.
    secs: f32,
    seen: Seen,
}

impl Folk {
    /// Where it is at `now`.
    fn at(&self, now: f64) -> [f32; 2] {
        let Some(line) = self.way.front() else {
            return self.spot.at;
        };
        let (from, _, began) = self.from;
        let gone = ((now - began) / (line.ends - began)).clamp(0., 1.) as f32;
        [0, 1].map(|n| from[n] + (line.to[n] - from[n]) * gone)
    }

    /// Goes to another place, or only to another spot of the same one.
    fn goes(&mut self, area: Area, seat: usize, spot: Spot, now: f64) {
        let at = self.at(now);
        let turns = if area == self.area || (area.in_corridor() && self.area.in_corridor() && self.way.is_empty()) {
            vec![]
        } else {
            // on the way it can only go on or back to a turn
            let ends = [self.from.1, self.way.front().and_then(|line| line.turn)];
            let ends: Vec<usize> = ends.into_iter().flatten().filter(|_| !self.way.is_empty()).collect();
            let out = if ends.is_empty() { self.area.exits() } else { &ends };
            way(at, out, spot.at, area.exits())
        };
        let mut stops: Vec<([f32; 2], Option<usize>)> = turns.iter().map(|turn| (TURNS[*turn], Some(*turn))).collect();
        stops.push((spot.at, None));
        let mut lines = vec![];
        let (mut last, mut came) = (at, None);
        for (to, turn) in stops {
            let parts = ((to[1] - last[1]).abs() / DEEP).ceil().max(1.) as usize;
            for part in 1..=parts {
                let gone = part as f32 / parts as f32;
                let to = [0, 1].map(|n| last[n] + (to[n] - last[n]) * gone);
                // who is called back within a line goes on to its turn, or back to the last one
                lines.push((to, if part == parts { turn } else { turn.or(came) }));
            }
            (last, came) = (to, turn);
        }
        let mut before = at;
        let longs: Vec<f64> = lines
            .iter()
            .map(|(to, _)| f64::from(far(std::mem::replace(&mut before, *to), *to)))
            .collect();
        let whole: f64 = longs.iter().sum();
        let time = (whole / PACE).clamp(QUICK, SLOW);
        let mut ends = now;
        self.way = lines
            .into_iter()
            .zip(longs)
            .filter(|(_, long)| *long > 0.5)
            .map(|((to, turn), long)| {
                ends += time * long / whole;
                Line { to, turn, ends }
            })
            .collect();
        self.from = (at, None, now);
        self.secs = self.way.front().map_or(0., |line| (line.ends - now) as f32);
        (self.area, self.seat, self.spot, self.wants) = (area, seat, spot, None);
    }

    /// Goes on along its way until `now`.
    fn walks(&mut self, now: f64) {
        while let Some(line) = self.way.pop_front_if(|line| line.ends <= now + 1e-6) {
            self.from = (line.to, line.turn, line.ends);
            self.secs = self.way.front().map_or(0., |next| (next.ends - now).max(0.) as f32);
        }
    }

    fn look(&self, doing: Doing, size: f32) -> Seen {
        if let Some(line) = self.way.front() {
            let (from, to) = (self.from.0, line.to);
            let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
            return Seen {
                at: to,
                secs: self.secs,
                walks: true,
                pose: if dy < -dx.abs() * 0.4 { Pose::Away } else { Pose::Walk },
                mirrored: dx < 0.,
                size: size.min(0.8),
                near: from[1].max(to[1]).round() as i16 + 10,
            };
        }
        let Spot {
            at: [x, y],
            sits,
            mirrored,
            near,
        } = self.spot;
        let (pose, mirrored) = match self.area {
            _ if sits.is_some() => (sits.unwrap_or(Pose::Sit), mirrored),
            Area::Review => (Pose::Tablet, x > 800.),
            Area::Cafe if x as i32 % 3 != 0 => (Pose::Mug, x as i32 % 2 == 0),
            Area::Cafe => (Pose::Stand, x as i32 % 2 == 0),
            _ => match doing {
                Doing::Think => (Pose::Think, mirrored),
                Doing::Tool => (Pose::Tablet, !mirrored),
                Doing::Write | Doing::Fix => (Pose::Note, mirrored),
                Doing::Ask => (Pose::Ask, mirrored),
                Doing::Failed | Doing::Stopped => (Pose::Sorry, mirrored),
                _ => (Pose::Stand, mirrored),
            },
        };
        Seen {
            at: [x, y],
            secs: 0.,
            walks: false,
            pose,
            mirrored,
            size: if sits.is_some() { size.min(0.6) } else { size },
            near: near.unwrap_or(y.round() as i16 + 10),
        }
    }
}

/// The roles of a team in the order they came, each with its corner.
#[derive(Debug, Default)]
pub(crate) struct Corners(Vec<(String, usize)>);

impl Corners {
    /// Those that the office of this team has, also while nobody looks at it.
    pub fn of(run: &Run) -> Corners {
        let mut corners = Corners::default();
        corners.homes(run);
        corners
    }

    fn of_role(&self, role: &str) -> Option<usize> {
        self.0.iter().find(|(name, _)| name == role).map(|(_, corner)| *corner)
    }

    /// Which of the four figures a worker is. Each corner has its own.
    pub fn figure(&self, w: &Worker) -> usize {
        self.of_role(&w.role).unwrap_or((w.id % 4) as usize)
    }

    /// Those of the drawn signs have their corner, unless another role is there and a corner is free.
    fn finds(&mut self, role: &str) -> usize {
        if let Some(corner) = self.of_role(role) {
            return corner;
        }
        let shared = |corner: usize| self.0.iter().filter(|(_, other)| *other == corner).count();
        let own = match role {
            "นักวิเคราะห์" => Some(0),
            "นักพัฒนา" => Some(1),
            "นักวิจัย" => Some(2),
            "นักออกแบบ" | "ผู้ตรวจสอบ" => Some(3),
            _ => None,
        };
        let corner = (0..4).min_by_key(|corner| (shared(*corner), own != Some(*corner)));
        let corner = own.filter(|own| shared(*own) == 0).or(corner).unwrap_or_default();
        self.0.push((role.into(), corner));
        corner
    }

    /// Where each worker does its work and which one it is there, and how many each corner has.
    fn homes(&mut self, run: &Run) -> (Vec<(Area, usize)>, [usize; 4]) {
        let (mut many, mut given) = ([0; 4], 0);
        let homes = run.workers.iter().map(|w| {
            given += usize::from(w.depth > 1);
            if w.depth > 1 && given <= WITH_IT {
                return (Area::Hall, 0);
            }
            let corner = self.finds(&w.role);
            many[corner] += 1;
            (Area::Corner(corner), many[corner] - 1)
        });
        (homes.collect(), many)
    }
}

impl Floor {
    pub fn seen(&self, id: u64) -> Option<&Seen> {
        self.folk.get(&id).map(|folk| &folk.seen)
    }

    pub fn area(&self, id: u64) -> Option<Area> {
        self.folk.get(&id).map(|folk| folk.area)
    }

    pub fn corner(&self, role: &str) -> Option<usize> {
        self.corners.of_role(role)
    }

    /// The first seat of a place that nobody has.
    fn free(&self, area: Area, id: u64) -> usize {
        let taken = |seat: usize| {
            self.folk
                .iter()
                .any(|(other, folk)| *other != id && folk.area == area && folk.seat == seat)
        };
        (0..).find(|seat| !taken(*seat)).unwrap_or(0)
    }

    /// Takes a look at the team at `now`. Nobody walks if it is to be `still`.
    pub fn step(&mut self, run: &Run, now: f64, still: bool) -> Step {
        let before = self.folk.len();
        self.folk.retain(|id, _| run.find(*id).is_some());
        let mut step = Step {
            changed: self.folk.len() != before,
            next: None,
        };
        if run.workers.is_empty() {
            self.corners = Corners::default();
            return step;
        }
        let (homes, many) = self.corners.homes(run);
        let full = size(many.into_iter().max().unwrap_or(1));
        for (w, (home, nth)) in run.workers.iter().zip(homes) {
            let goal = match w.doing {
                Doing::Check => Area::Review,
                Doing::Ask => Area::Door,
                Doing::Team => Area::Hall,
                Doing::Done | Doing::Partial => Area::Cafe,
                _ => home,
            };
            let size = if w.depth > 1 { (full * 0.72).min(0.5) } else { full };
            let known = self.folk.get(&w.id).map(|folk| (folk.area, folk.seat));
            let seat = match (goal, known) {
                (Area::Corner(_), _) => nth,
                (_, Some((area, seat))) if area == goal => seat,
                _ => self.free(goal, w.id),
            };
            let spot = goal.spot(
                seat,
                if let Area::Corner(corner) = goal {
                    many[corner]
                } else {
                    0
                },
            );
            let new = known.is_none();
            let folk = self.folk.entry(w.id).or_insert_with(|| Folk {
                area: goal,
                seat,
                spot,
                wants: None,
                from: (spot.at, None, now),
                way: Default::default(),
                secs: 0.,
                seen: Seen {
                    at: spot.at,
                    secs: 0.,
                    walks: false,
                    pose: Pose::Stand,
                    mirrored: false,
                    size,
                    near: 0,
                },
            });
            if new || still {
                (folk.area, folk.seat, folk.spot, folk.wants) = (goal, seat, spot, None);
                folk.way.clear();
            } else if folk.area == goal {
                folk.wants = None;
                if folk.spot.at != spot.at {
                    folk.goes(goal, seat, spot, now);
                }
            } else {
                let since = folk
                    .wants
                    .filter(|(area, _)| *area == goal)
                    .map_or(now, |(_, since)| since);
                folk.wants = Some((goal, since));
                if since + HOLD <= now + 1e-6 {
                    folk.goes(goal, seat, spot, now);
                }
            }
            folk.walks(now);
            let seen = folk.look(w.doing, size);
            step.changed |= new || seen != folk.seen;
            folk.seen = seen;
            let turn = folk.way.front().map(|line| line.ends);
            let goes = folk.wants.map(|(_, since)| since + HOLD);
            for at in [turn, goes].into_iter().flatten() {
                step.next = Some(step.next.map_or(at, |next| next.min(at)));
            }
        }
        step
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use waja_protocol::{Agent, Step as Told, StepState};

    const DEVELOPER: &str = "นักพัฒนา";
    const ANALYST: &str = "นักวิเคราะห์";

    struct Team {
        run: Run,
        floor: Floor,
        now: f64,
        next: Option<f64>,
    }

    impl Team {
        fn new() -> Team {
            Team {
                run: Run::default(),
                floor: Floor::default(),
                now: 100.,
                next: None,
            }
        }
        fn tell(&mut self, id: u64, parent: Option<u64>, phase: &str, role: Option<&str>) {
            let depth = parent.map_or(1, |parent| self.run.find(parent).unwrap().depth + 1);
            let event = Agent {
                id,
                parent,
                depth,
                limit: 32,
                phase: phase.into(),
                role: role.map(str::to_owned),
                agent: None,
                task: role.map(|_| "งาน".into()),
                tool: None,
                worktree: None,
            };
            self.run.update(event, self.now);
            self.look();
        }
        fn begin(&mut self, id: u64, role: &str) {
            self.tell(id, None, "start", Some(role));
            self.tell(id, None, "model", None);
        }
        fn ends(&mut self, id: u64, state: StepState) {
            let line = format!(
                r#"{{"step":{{"id":{id},"state":"{}"}}}}"#,
                if state == StepState::Ok { "ok" } else { "failed" }
            );
            let Ok(waja_protocol::FromWaja::Step(step)) = waja_protocol::decode_from(&line) else {
                unreachable!()
            };
            let step: Told = step;
            self.run.finish(&step, self.now);
            self.look();
        }
        fn look(&mut self) -> bool {
            let step = self.floor.step(&self.run, self.now, false);
            assert!(step.next.is_none_or(|next| next > self.now), "it would look for ever");
            self.next = step.next;
            step.changed
        }
        /// Looks whenever it was told to, until so much time has gone.
        fn wait(&mut self, seconds: f64) {
            let end = self.now + seconds;
            while let Some(next) = self.next.filter(|next| *next <= end) {
                self.now = next;
                self.look();
            }
            self.now = end;
            self.look();
        }
        fn seen(&self, id: u64) -> Seen {
            *self.floor.seen(id).unwrap()
        }
    }

    #[test]
    fn a_worker_begins_in_the_corner_of_its_role_without_a_walk() {
        let mut team = Team::new();
        team.begin(1, DEVELOPER);
        team.begin(2, ANALYST);
        assert_eq!(team.floor.area(1), Some(Area::Corner(1)));
        assert_eq!(team.floor.area(2), Some(Area::Corner(0)));
        let seen = team.seen(1);
        assert!(!seen.walks && seen.at[0] > 1300. && seen.pose == Pose::Think);
    }

    #[test]
    fn each_thing_a_worker_does_has_its_place() {
        for (phase, area) in [
            ("tool", Area::Corner(1)),
            ("writing", Area::Corner(1)),
            ("resume", Area::Corner(1)),
            ("checking", Area::Review),
            ("checking_local", Area::Review),
            ("correcting", Area::Corner(1)),
            ("approval", Area::Door),
            ("children", Area::Hall),
        ] {
            let mut team = Team::new();
            team.begin(1, DEVELOPER);
            team.tell(1, None, phase, None);
            team.wait(5.);
            assert_eq!(team.floor.area(1), Some(area), "{phase}");
            assert!(!team.seen(1).walks && team.next.is_none(), "{phase}");
        }
    }

    #[test]
    fn who_is_done_goes_to_the_cafe_and_who_failed_stays() {
        let mut team = Team::new();
        team.begin(1, DEVELOPER);
        team.begin(2, DEVELOPER);
        team.ends(1, StepState::Ok);
        team.ends(2, StepState::Failed);
        team.wait(5.);
        assert_eq!(team.floor.area(1), Some(Area::Cafe));
        assert_eq!(
            (team.floor.area(2), team.seen(2).pose),
            (Some(Area::Corner(1)), Pose::Sorry)
        );
    }

    #[test]
    fn it_walks_by_the_door_of_the_room_and_not_through_a_wall() {
        let mut team = Team::new();
        team.begin(1, DEVELOPER);
        let home = team.seen(1).at;
        team.tell(1, None, "checking", None);
        let mut way = vec![home];
        while let Some(next) = team.next {
            team.now = next;
            team.look();
            let seen = team.seen(1);
            if seen.walks {
                assert!(matches!(seen.pose, Pose::Walk | Pose::Away));
                assert!(seen.secs > 0. && seen.secs < 3.);
                assert_eq!(seen.mirrored, seen.at[0] < way.last().unwrap()[0]);
                way.push(seen.at);
            }
        }
        // along the corridor behind the two rooms, then in at the left side of the meeting room
        assert!(way.iter().any(|at| at[1] == 522. && at[0] < 640.), "{way:?}");
        assert!(way.iter().any(|at| at[0] < 610. && at[1] == 800.), "{way:?}");
        assert!(team.now - 100. < 3.5, "{}", team.now);
    }

    #[test]
    fn what_goes_by_in_a_moment_moves_nobody() {
        let mut team = Team::new();
        team.begin(1, DEVELOPER);
        let home = team.seen(1).at;
        team.tell(1, None, "checking_local", None);
        team.now += 0.1;
        team.tell(1, None, "model", None);
        team.wait(3.);
        assert_eq!(team.seen(1).at, home);
        assert!(team.next.is_none());
    }

    #[test]
    fn who_is_called_back_turns_where_it_is() {
        let mut team = Team::new();
        team.begin(1, DEVELOPER);
        let home = team.seen(1).at;
        team.tell(1, None, "approval", None);
        team.wait(0.9);
        assert!(team.seen(1).walks);
        let before = team.floor.folk[&1].at(team.now);
        team.tell(1, None, "tool", None);
        team.wait(0.4);
        let after = team.floor.folk[&1].at(team.now);
        let far = (before[0] - after[0]).hypot(before[1] - after[1]);
        assert!(far < 330., "it jumps by {far}");
        team.wait(4.);
        assert_eq!(team.seen(1).at, home);
    }

    #[test]
    fn nobody_walks_where_less_motion_is_asked_for() {
        let mut team = Team::new();
        team.begin(1, DEVELOPER);
        team.run.update(
            Agent {
                id: 1,
                parent: None,
                depth: 1,
                limit: 32,
                phase: "checking".into(),
                role: None,
                agent: None,
                task: None,
                tool: None,
                worktree: None,
            },
            team.now,
        );
        let step = team.floor.step(&team.run, team.now, true);
        assert!(step.changed && step.next.is_none());
        assert_eq!((team.floor.area(1), team.seen(1).walks), (Some(Area::Review), false));
    }

    #[test]
    fn a_role_that_is_not_known_shares_the_corner_with_the_fewest() {
        let mut team = Team::new();
        for (id, role) in [ANALYST, DEVELOPER, "นักวิจัย", "ผู้ตรวจสอบ", "ผู้แปล", "นักบัญชี"]
            .into_iter()
            .enumerate()
        {
            team.begin(id as u64 + 1, role);
        }
        let corners = |team: &Team| ["ผู้แปล", "นักบัญชี"].map(|role| team.floor.corner(role).unwrap());
        assert_eq!(corners(&team), [0, 1]);
        team.begin(9, "คนใหม่");
        assert_eq!(corners(&team), [0, 1]);
    }

    #[test]
    fn a_role_shares_its_own_corner_once_all_are_taken() {
        let mut team = Team::new();
        for (id, role) in [ANALYST, DEVELOPER, "นักวิจัย", "ผู้ตรวจสอบ", "นักออกแบบ"]
            .into_iter()
            .enumerate()
        {
            team.begin(id as u64 + 1, role);
        }
        assert_eq!(team.floor.corner("นักออกแบบ"), Some(3));
    }

    #[test]
    fn those_that_were_given_work_by_a_worker_stand_with_it() {
        let mut team = Team::new();
        team.begin(1, DEVELOPER);
        team.tell(1, None, "children", None);
        for id in 2..6 {
            team.tell(id, Some(1), "start", Some(ANALYST));
        }
        team.wait(4.);
        for id in 1..6 {
            assert_eq!(team.floor.area(id), Some(Area::Hall));
        }
        assert!(team.seen(2).size < team.seen(1).size);
        team.ends(2, StepState::Ok);
        team.wait(4.);
        assert_eq!(team.floor.area(2), Some(Area::Cafe));
    }

    /// Whoever stands is somewhere by itself, also when all have the same role.
    fn all_apart(team: &Team) {
        assert_eq!(team.floor.folk.len(), team.run.workers.len());
        let stand: Vec<_> = team.floor.folk.iter().filter(|(_, folk)| !folk.seen.walks).collect();
        for (n, (id, one)) in stand.iter().enumerate() {
            let [x, y] = one.seen.at;
            assert!(
                (60. ..1960.).contains(&x) && (200. ..1010.).contains(&y),
                "{id} is outside: {x} {y}"
            );
            for (other_id, other) in &stand[n + 1..] {
                let far = (x - other.seen.at[0]).hypot(y - other.seen.at[1]);
                assert!(
                    far >= 14.,
                    "{id} and {other_id} are at one place: {x} {y}, {:?} {:?}",
                    one.area,
                    other.area
                );
            }
        }
    }

    #[test]
    fn a_whole_team_of_one_role_has_room_everywhere() {
        for (many, role) in [
            (1, DEVELOPER),
            (3, ANALYST),
            (8, "นักวิจัย"),
            (9, "นักวิจัย"),
            (32, DEVELOPER),
            (32, "นักออกแบบ"),
            (32, "นักวิจัย"),
            (128, ANALYST),
        ] {
            let mut team = Team::new();
            for id in 1..=many {
                team.begin(id, role);
            }
            team.wait(3.);
            if many <= 32 {
                all_apart(&team);
            }
            for phase in ["checking", "approval", "children"] {
                for id in 1..=many {
                    team.tell(id, None, phase, None);
                }
                team.wait(6.);
                if many <= 32 {
                    all_apart(&team);
                }
            }
            for id in 1..=many {
                team.ends(id, StepState::Ok);
            }
            team.wait(6.);
            if many <= 32 {
                all_apart(&team);
            }
        }
    }

    #[test]
    fn a_long_turn_with_everything_in_it_never_puts_two_at_one_place() {
        const PHASES: [&str; 9] = [
            "model",
            "tool",
            "writing",
            "checking",
            "correcting",
            "approval",
            "children",
            "verified",
            "resume",
        ];
        const ROLES: [&str; 6] = [ANALYST, DEVELOPER, "นักวิจัย", "ผู้ตรวจสอบ", "นักออกแบบ", "หัวหน้าทีม"];
        let mut team = Team::new();
        let mut chance = 7_u64;
        let mut dice = |sides: u64| {
            chance = chance
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (chance >> 33) % sides
        };
        for id in 1..=32 {
            team.begin(id, ROLES[dice(6) as usize]);
        }
        for _ in 0..1500 {
            let id = dice(32) + 1;
            team.tell(id, None, PHASES[dice(9) as usize], None);
            team.wait(dice(8) as f64 * 0.05);
            all_apart(&team);
        }
    }

    #[test]
    fn a_new_turn_begins_with_an_empty_office() {
        let mut team = Team::new();
        team.begin(1, DEVELOPER);
        team.run = Run::default();
        assert!(team.look());
        assert!(team.floor.seen(1).is_none() && team.floor.corner(DEVELOPER).is_none());
        assert!(!team.look());
    }
}
