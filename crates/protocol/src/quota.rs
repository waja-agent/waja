//! What is left of the plans of the user, as their providers tell it.

use serde_json::Value;

use crate::{Object, number, put, put_some, some_number, some_text, text};

/// A plan and its windows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quota {
    pub id: String,
    pub title: String,
    pub state: QuotaState,
    pub windows: Vec<QuotaWindow>,
    /// Unix seconds of when the provider told it.
    pub read: Option<i64>,
    pub why: Option<String>,
    /// What the user can do: a command for the terminal, or a page.
    pub help: Option<String>,
}

/// Why there are numbers, or none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuotaState {
    Ok,
    SignedOut,
    /// The program that tells it is not there.
    Missing,
    Off,
    /// It was asked, and gave no numbers.
    Unreadable,
    /// A value this version does not know.
    Unknown,
}

impl QuotaState {
    const ALL: [(QuotaState, &'static str); 6] = [
        (QuotaState::Ok, "ok"),
        (QuotaState::SignedOut, "signed_out"),
        (QuotaState::Missing, "missing"),
        (QuotaState::Off, "off"),
        (QuotaState::Unreadable, "unreadable"),
        (QuotaState::Unknown, "unknown"),
    ];

    fn code(self) -> &'static str {
        let found = Self::ALL.iter().find(|(state, _)| *state == self);
        found.map_or("unknown", |(_, code)| code)
    }

    fn of(code: &str) -> Self {
        let found = Self::ALL.iter().find(|(_, known)| *known == code);
        found.map_or(QuotaState::Unknown, |(state, _)| *state)
    }
}

/// A stretch of time that a plan allows so much in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuotaWindow {
    /// `five_hour`, `week`, `month` or `other`.
    pub name: String,
    pub minutes: Option<u64>,
    /// Percent, at most 100.
    pub used: u64,
    /// Unix seconds.
    pub resets: Option<i64>,
}

impl QuotaWindow {
    /// Percent.
    pub fn left(&self) -> u64 {
        100 - self.used.min(100)
    }

    fn read(kind: &str, value: &Value) -> Result<Self, String> {
        let o = value
            .as_object()
            .ok_or_else(|| format!("{kind}: a window must be an object"))?;
        Ok(Self {
            name: text(kind, o, "name")?,
            minutes: some_number(kind, o, "minutes")?,
            used: number(kind, o, "used")?.min(100),
            resets: o.get("resets").and_then(Value::as_i64),
        })
    }

    fn value(&self) -> Value {
        let mut o = Object::new();
        put(&mut o, "name", self.name.as_str());
        put_some(&mut o, "minutes", &self.minutes);
        put(&mut o, "used", self.used);
        put_some(&mut o, "resets", &self.resets);
        Value::Object(o)
    }
}

impl Quota {
    pub(crate) fn read(kind: &str, o: &Object) -> Result<Self, String> {
        let windows = o.get("windows").and_then(Value::as_array);
        let windows = windows.ok_or_else(|| format!("{kind}: field windows must be an array"))?;
        Ok(Self {
            id: text(kind, o, "id")?,
            title: text(kind, o, "title")?,
            state: QuotaState::of(&text(kind, o, "state")?),
            windows: windows
                .iter()
                .map(|window| QuotaWindow::read(kind, window))
                .collect::<Result<_, _>>()?,
            read: o.get("read").and_then(Value::as_i64),
            why: some_text(kind, o, "why")?,
            help: some_text(kind, o, "help")?,
        })
    }

    pub(crate) fn value(&self) -> Value {
        let mut o = Object::new();
        put(&mut o, "id", self.id.as_str());
        put(&mut o, "title", self.title.as_str());
        put(&mut o, "state", self.state.code());
        put(
            &mut o,
            "windows",
            self.windows.iter().map(QuotaWindow::value).collect::<Vec<_>>(),
        );
        put_some(&mut o, "read", &self.read);
        put_some(&mut o, "why", &self.why);
        put_some(&mut o, "help", &self.help);
        Value::Object(o)
    }
}
