//! What the page draws, counted from what `waja` told: how much of the request is what, and how it
//! grew from one to the next.
//!
//! Adapted from the context tab of opencode's desktop app (MIT, Copyright (c) 2026 Anomaly).

use rune::Icon;
use waja_protocol::{Held, Sample, Share};

use super::super::parts::icons;
use super::tr;
use crate::look::Ground;

/// What was sent and nobody can say what it was.
pub(super) const REST: &str = "rest";
/// The tile of all that is too small for one of its own.
pub(super) const SMALL: &str = "small";
/// Under this part of the whole a category is small.
const LITTLE: f64 = 0.018;

/// A category as it is shown.
#[derive(Clone, Copy)]
pub(super) struct Category {
    pub kind: &'static str,
    name: (&'static str, &'static str),
    /// Where there is little room.
    short: (&'static str, &'static str),
    pub icon: &'static Icon,
    /// It is there before anything is said.
    pub setup: bool,
}

macro_rules! categories {
    ($($kind:literal $en:literal $th:literal [$short_en:literal $short_th:literal] $icon:ident $setup:literal;)*) => {
        static CATEGORIES: &[Category] = &[$(Category {
            kind: $kind,
            name: ($en, $th),
            short: ($short_en, $short_th),
            icon: &icons::$icon,
            setup: $setup,
        }),*];
    };
}

categories! {
    "thinking" "Thinking" "ความคิด" ["Thinking" "ความคิด"] THOUGHTS false;
    "summary" "Checkpoint" "สรุปก่อนหน้า" ["Checkpoint" "สรุปก่อนหน้า"] ARCHIVE false;
    "shell" "Shell" "Shell" ["Shell" "Shell"] TERMINAL false;
    "team" "Team" "ทีม" ["Team" "ทีม"] BRANCHES false;
    "code" "Code Mode" "Code Mode" ["Code Mode" "Code Mode"] SCRIPT false;
    "files" "Files" "ไฟล์" ["Files" "ไฟล์"] DOCUMENT false;
    "tools" "Tools" "เครื่องมือ" ["Tools" "เครื่องมือ"] GRID false;
    "media" "Images" "รูปภาพ" ["Images" "รูปภาพ"] PHOTO false;
    "messages" "Messages" "ข้อความ" ["Messages" "ข้อความ"] CHAT false;
    "notices" "Notices" "ข้อความระบบ" ["Notices" "ข้อความระบบ"] INFO false;
    "skills" "Skills" "ทักษะ" ["Skills" "ทักษะ"] SKILLS true;
    "catalog" "Tool catalog" "รายการเครื่องมือ" ["Catalog" "เครื่องมือ"] LIST true;
    "rules" "AGENTS.md (project)" "AGENTS.md (โปรเจกต์)" ["Project AGENTS" "AGENTS โปรเจกต์"] FOLDER true;
    "rules_global" "AGENTS.md (global)" "AGENTS.md (ส่วนกลาง)" ["Global AGENTS" "AGENTS ส่วนกลาง"] WORLD true;
    "system" "System" "ระบบ" ["System" "ระบบ"] SLIDERS true;
    "rest" "Unattributed" "ไม่ทราบที่มา" ["Unattributed" "ไม่ทราบที่มา"] MORE true;
}

/// The category of a name in what `waja` told. The names of older chats are among them.
pub(super) fn category(kind: &str) -> &'static Category {
    let kind = if kind == "context" { "rules" } else { kind };
    let find = |kind: &str| CATEGORIES.iter().find(|category| category.kind == kind);
    find(kind).or_else(|| find("tools")).expect("the tools are among them")
}

impl Category {
    pub fn name(&self, on: &Ground) -> &'static str {
        tr(on, self.name.0, self.name.1)
    }

    pub fn short(&self, on: &Ground) -> &'static str {
        tr(on, self.short.0, self.short.1)
    }
}

/// A category of the request that is shown.
pub(super) struct Bucket {
    pub category: &'static Category,
    pub tokens: u64,
    /// The part of the whole.
    pub share: f64,
    pub count: u64,
    /// How many of a hundred tokens the model wrote itself, where that says something.
    pub sent: Option<u64>,
    pub items: Vec<Held>,
}

/// One request of the chat.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Step {
    /// Its number among all of them, from 1.
    pub number: usize,
    pub tokens: u64,
    pub cached: u64,
    /// By how much it is larger than the one before it.
    pub added: u64,
    /// What it grew by, the most first. The first request is all setup.
    pub grew: Vec<&'static str>,
}

/// What is known of the last request, and of those before it.
pub(super) struct Usage {
    /// Its tokens as the provider counted them.
    pub tokens: u64,
    pub limit: Option<u64>,
    /// At how many tokens the chat is summarized by itself.
    pub trigger: Option<u64>,
    pub buckets: Vec<Bucket>,
    pub rest: u64,
    /// By how many percent the estimates were too high.
    pub drift: Option<u64>,
    pub steps: Vec<Step>,
}

/// The estimates by category as parts of what the provider counted, what is left of it, and by how
/// many percent they were too high. Where they are too low nothing is made up to fill it.
fn reconcile(shares: &[Share], counted: u64) -> (Vec<(&Share, u64)>, u64, Option<u64>) {
    let sum = shares.iter().fold(0u64, |sum, share| sum.saturating_add(share.tokens));
    if sum <= counted {
        let same = shares.iter().map(|share| (share, share.tokens)).collect();
        return (same, counted - sum, None);
    }
    let part = counted as f64 / sum as f64;
    let scaled = shares
        .iter()
        .map(|share| (share, (share.tokens as f64 * part).round() as u64));
    let over = ((sum - counted) as f64 * 100. / counted.max(1) as f64).round() as u64;
    // what an older chat kept is in bytes, and says nothing of how good an estimate was
    (scaled.collect(), 0, (6..=60).contains(&over).then_some(over))
}

/// A part of a category whose estimate of `whole` became `n`.
fn scaled(item: &Held, n: u64, whole: u64) -> Held {
    Held {
        tokens: (item.tokens as f64 * n as f64 / whole.max(1) as f64).round() as u64,
        ..item.clone()
    }
}

/// What the requests were, one after another.
fn steps<'a>(samples: impl Iterator<Item = &'a Sample>) -> Vec<Step> {
    let mut before: Option<(u64, Vec<(&'static str, u64)>)> = None;
    let mut steps = Vec::new();
    for sample in samples {
        let Some(tokens) = sample.input.filter(|tokens| *tokens > 0) else {
            continue;
        };
        let shares = Share::of(sample);
        let (parts, ..) = reconcile(&shares, tokens);
        let parts: Vec<_> = parts
            .iter()
            .map(|(share, n)| (category(&share.kind).kind, *n))
            .collect();
        let (added, grew) = match &before {
            None => (tokens, vec!["system"]),
            Some((last, had)) => {
                let had = |kind: &str| had.iter().find(|(name, _)| *name == kind).map_or(0, |(_, n)| *n);
                let mut grew: Vec<_> = parts
                    .iter()
                    .map(|(kind, n)| (*kind, n.saturating_sub(had(kind))))
                    .filter(|(_, more)| *more > 0)
                    .collect();
                grew.sort_by_key(|(_, more)| std::cmp::Reverse(*more));
                (
                    tokens.saturating_sub(*last),
                    grew.into_iter().map(|(kind, _)| kind).collect(),
                )
            }
        };
        steps.push(Step {
            number: steps.len() + 1,
            tokens,
            cached: sample.cached.unwrap_or_default(),
            added,
            grew,
        });
        before = Some((tokens, parts));
    }
    steps
}

impl Usage {
    /// `shares` is what the last request held, if more is known of it than its sample tells.
    pub fn of(samples: &[&Sample], shares: Option<&[Share]>, limit: Option<u64>, percent: u8) -> Option<Self> {
        let last = samples.last()?;
        let tokens = last.input.unwrap_or_default();
        let own;
        let shares = match shares.filter(|shares| !shares.is_empty()) {
            Some(shares) => shares,
            None => {
                own = Share::of(last);
                &own
            }
        };
        let (parts, rest, drift) = reconcile(shares, tokens);
        let mut buckets: Vec<Bucket> = Vec::new();
        for (share, n) in parts.into_iter().filter(|(_, n)| *n > 0) {
            let category = category(&share.kind);
            let part = n as f64 / tokens.max(1) as f64;
            if let Some(same) = buckets.iter_mut().find(|bucket| bucket.category.kind == category.kind) {
                same.tokens += n;
                same.share += part;
                continue;
            }
            buckets.push(Bucket {
                category,
                tokens: n,
                share: part,
                count: share.count,
                sent: (share.sent > 0).then(|| (share.sent as f64 * 100. / share.tokens as f64).round() as u64),
                items: share.items.iter().map(|item| scaled(item, n, share.tokens)).collect(),
            });
        }
        buckets.sort_by_key(|bucket| std::cmp::Reverse(bucket.tokens));
        Some(Self {
            tokens,
            limit,
            trigger: limit.map(|limit| limit * u64::from(percent) / 100),
            // without any category it is not known that something is missing
            rest: if buckets.is_empty() { 0 } else { rest },
            buckets,
            drift,
            steps: steps(samples.iter().copied()),
        })
    }

    pub fn part(&self, tokens: u64) -> f64 {
        tokens as f64 / self.tokens.max(1) as f64
    }

    /// Whether a category has no tile of its own.
    pub fn little(&self, kind: &str) -> bool {
        let found = self.buckets.iter().find(|bucket| bucket.category.kind == kind);
        found.is_some_and(|bucket| bucket.share < LITTLE)
    }

    /// Whether what is pointed at or chosen is this category. The tile of the small ones means all of them.
    pub fn is(&self, chosen: Option<&str>, kind: &str) -> bool {
        match chosen {
            Some(SMALL) => kind == SMALL || self.little(kind),
            Some(chosen) => chosen == kind || (kind == SMALL && self.little(chosen)),
            None => false,
        }
    }
}

/// Tokens in short: `787`, `1.1k`, `135k`, `1.05M`.
pub(super) fn short(n: u64) -> String {
    let value = n as f64;
    match n {
        0..1000 => n.to_string(),
        1000..9950 => format!("{:.1}k", value / 1e3),
        9950..999_500 => format!("{:.0}k", value / 1e3),
        _ => {
            let millions = value / 1e6;
            let whole = (millions - millions.round()).abs() < 0.004;
            if millions >= 10. || whole {
                format!("{millions:.0}M")
            } else if millions < 2. && (millions * 10. - (millions * 10.).round()).abs() >= 0.08 {
                format!("{millions:.2}M")
            } else {
                format!("{millions:.1}M")
            }
        }
    }
}

/// A part of the whole in percent.
pub(super) fn percent(part: f64) -> String {
    let percent = part * 100.;
    if percent <= 0. {
        "0%".into()
    } else if percent < 0.1 {
        "<0.1%".into()
    } else if percent < 1. {
        format!("{percent:.1}%")
    } else {
        format!("{percent:.0}%")
    }
}

/// A number with its thousands apart.
pub(super) fn whole(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn share(kind: &str, tokens: u64) -> Share {
        Share {
            kind: kind.into(),
            tokens,
            count: 1,
            ..Share::default()
        }
    }

    fn sample(input: u64, parts: &[(&str, u64)]) -> Sample {
        Sample {
            input: Some(input),
            parts: parts.iter().map(|(kind, n)| (kind.to_string(), *n)).collect(),
            ..Sample::default()
        }
    }

    fn told(usage: &Usage) -> Vec<(&'static str, u64)> {
        let buckets = usage.buckets.iter();
        buckets.map(|bucket| (bucket.category.kind, bucket.tokens)).collect()
    }

    #[test]
    fn what_the_estimates_leave_open_is_told_as_such() {
        let sample = sample(1000, &[]);
        let shares = [share("shell", 600), share("skills", 300)];
        let usage = Usage::of(&[&sample], Some(&shares), Some(10_000), 85).unwrap();
        assert_eq!(told(&usage), [("shell", 600), ("skills", 300)]);
        assert_eq!((usage.rest, usage.drift, usage.trigger), (100, None, Some(8500)));
    }

    #[test]
    fn estimates_that_are_too_high_are_scaled_to_what_was_counted() {
        let of = |shares: &[Share]| Usage::of(&[&sample(1000, &[])], Some(shares), None, 85).unwrap();
        let item = Held {
            label: "ls".into(),
            tokens: 90,
            at: 4,
        };
        let shell = Share {
            items: vec![item],
            ..share("shell", 900)
        };
        let usage = of(&[shell, share("files", 300)]);
        assert_eq!(usage.buckets[0].items[0].tokens, 75);
        assert_eq!((told(&usage), usage.rest), (vec![("shell", 750), ("files", 250)], 0));
        assert_eq!(usage.drift, Some(20));
        assert_eq!(of(&[share("shell", 1040)]).drift, None, "that close is close enough");
    }

    #[test]
    fn an_older_chat_is_drawn_from_its_samples_in_bytes() {
        let sample = sample(1000, &[("context", 1000), ("tools", 2000), ("later", 1000)]);
        let usage = Usage::of(&[&sample], Some(&[]), None, 85).unwrap();
        assert_eq!(
            told(&usage),
            [("tools", 750), ("rules", 250)],
            "an unknown name is a tool"
        );
        assert_eq!((usage.rest, usage.drift), (0, None));
        assert!(Usage::of(&[], None, None, 85).is_none());
    }

    #[test]
    fn a_step_is_told_by_what_grew_the_most() {
        let samples = [
            sample(100, &[("system", 100)]),
            sample(180, &[("system", 100), ("shell", 60), ("messages", 20)]),
            Sample::default(),
            sample(90, &[("system", 70), ("summary", 20)]),
        ];
        let steps = steps(samples.iter());
        let told: Vec<_> = steps
            .iter()
            .map(|step| (step.number, step.added, step.grew.clone()))
            .collect();
        assert_eq!(
            told,
            [
                (1, 100, vec!["system"]),
                (2, 80, vec!["shell", "messages"]),
                (3, 0, vec!["summary"]),
            ]
        );
    }

    #[test]
    fn the_tile_of_the_small_ones_stands_for_each_of_them() {
        let sample = sample(1000, &[]);
        let shares = [share("shell", 970), share("system", 15), share("notices", 15)];
        let usage = Usage::of(&[&sample], Some(&shares), None, 85).unwrap();
        assert!(usage.is(Some(SMALL), "system") && usage.is(Some("system"), SMALL));
        assert!(!usage.is(Some(SMALL), "shell") && !usage.is(Some("shell"), SMALL));
        assert!(!usage.is(None, "shell"));
    }

    #[test]
    fn numbers_are_short_but_not_wrong() {
        let short: Vec<_> = [787, 1040, 9949, 9960, 135_300, 999_499, 999_500, 1_050_000, 2_500_000]
            .map(short)
            .into();
        assert_eq!(
            short,
            ["787", "1.0k", "9.9k", "10k", "135k", "999k", "1M", "1.05M", "2.5M"]
        );
        let percent: Vec<_> = [0., 0.0005, 0.0024, 0.015, 0.39].map(percent).into();
        assert_eq!(percent, ["0%", "<0.1%", "0.2%", "2%", "39%"]);
        assert_eq!([999, 1000, 524_288].map(whole), ["999", "1,000", "524,288"]);
    }
}
