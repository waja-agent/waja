//! The permission rules that hold in a folder, by the file that they stand in.

use serde_json::Value;

use crate::{Object, PermissionEffect as Effect, flag, put, put_some, some_text, text};

/// A file with permission rules, or the app that sent them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleFile {
    /// `None` for what the app sent.
    pub file: Option<String>,
    pub kind: RuleKind,
    /// Whether what it allows counts.
    pub grants: bool,
    pub rules: Vec<(Effect, String)>,
    /// Those that are not used.
    pub skipped: Vec<SkippedRule>,
    /// Why it could not be read, or not all of it. Then every call is asked for.
    pub broken: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedRule {
    pub rule: String,
    pub why: String,
}

/// Whose rules they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleKind {
    App,
    /// The user, in the home of Waja.
    Own,
    Project,
    /// The settings of Claude Code.
    Claude,
    /// Those of an organization for Claude Code.
    Managed,
    /// The session that this one works for.
    Parent,
    /// A value this version does not know.
    Unknown,
}

impl RuleKind {
    const ALL: [(RuleKind, &'static str); 7] = [
        (RuleKind::App, "app"),
        (RuleKind::Own, "own"),
        (RuleKind::Project, "project"),
        (RuleKind::Claude, "claude"),
        (RuleKind::Managed, "managed"),
        (RuleKind::Parent, "parent"),
        (RuleKind::Unknown, "unknown"),
    ];

    pub fn code(self) -> &'static str {
        let found = Self::ALL.iter().find(|(kind, _)| *kind == self);
        found.map_or("unknown", |(_, code)| code)
    }

    fn of(code: &str) -> Self {
        let found = Self::ALL.iter().find(|(_, known)| *known == code);
        found.map_or(RuleKind::Unknown, |(kind, _)| *kind)
    }
}

impl RuleFile {
    pub(crate) fn read(kind: &str, o: &Object) -> Result<Self, String> {
        let list = |name: &str| match o.get(name) {
            None => Ok(Vec::new()),
            Some(rows) => {
                let rows = rows.as_array().map(|rows| rows.iter().map(Value::as_object).collect());
                rows.and_then(|rows: Option<Vec<_>>| rows)
                    .ok_or_else(|| format!("{kind}: field {name} must be an array of objects"))
            }
        };
        if !o.contains_key("rules") {
            return Err(format!("{kind}: field rules is missing"));
        }
        let mut rules = Vec::new();
        for rule in list("rules")? {
            // one with an effect that this version does not know is passed over
            if let Some(effect) = Effect::parse(&text(kind, rule, "effect")?) {
                rules.push((effect, text(kind, rule, "rule")?));
            }
        }
        let skipped = list("skipped")?.into_iter().map(|skipped| {
            Ok(SkippedRule {
                rule: text(kind, skipped, "rule")?,
                why: text(kind, skipped, "why")?,
            })
        });
        Ok(Self {
            file: some_text(kind, o, "file")?,
            kind: RuleKind::of(&text(kind, o, "kind")?),
            grants: flag(kind, o, "grants")?,
            rules,
            skipped: skipped.collect::<Result<_, String>>()?,
            broken: some_text(kind, o, "broken")?,
        })
    }

    pub(crate) fn value(&self) -> Value {
        let two = |names: [&str; 2], first: &str, second: &str| {
            let mut o = Object::new();
            put(&mut o, names[0], first);
            put(&mut o, names[1], second);
            Value::Object(o)
        };
        let mut o = Object::new();
        put_some(&mut o, "file", &self.file);
        put(&mut o, "kind", self.kind.code());
        put(&mut o, "grants", self.grants);
        let rules = self.rules.iter();
        let rules = rules.map(|(effect, rule)| two(["effect", "rule"], effect.name(), rule));
        put(&mut o, "rules", rules.collect::<Vec<_>>());
        if !self.skipped.is_empty() {
            let skipped = self.skipped.iter();
            let skipped = skipped.map(|skipped| two(["rule", "why"], &skipped.rule, &skipped.why));
            put(&mut o, "skipped", skipped.collect::<Vec<_>>());
        }
        put_some(&mut o, "broken", &self.broken);
        Value::Object(o)
    }
}
