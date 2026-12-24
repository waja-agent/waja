//! What the last request of a chat held, by what it was. The numbers are estimates: only the provider
//! knows how it counts.
use serde_json::{Value, json};

use crate::{Object, Sample, field, some_text, text};

/// What a request held of one category. The names of the categories are in the schema.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Share {
    pub kind: String,
    pub tokens: u64,
    /// How many things there are of it. A call and its result are one.
    pub count: u64,
    /// How many of the tokens the model wrote itself, as the arguments of calls. Told of code only.
    pub sent: u64,
    /// The largest of them, the largest first.
    pub items: Vec<Held>,
}

/// One thing that a request held.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Held {
    pub label: String,
    pub tokens: u64,
    /// The place of its [`Piece`] among those of the request.
    pub at: u64,
}

/// One piece of a request, without its text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Piece {
    /// `system`, `tools` or `messages`.
    pub slot: String,
    /// Where it stands in the request, such as `messages[3]`.
    pub wire: String,
    pub role: String,
    pub kind: String,
    pub title: String,
    pub tokens: u64,
    /// Its length in bytes.
    pub size: u64,
}

/// The text of a piece. A call and its result are told together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PieceText {
    pub at: u64,
    pub text: String,
    pub output: Option<String>,
}

fn number(o: &Object, key: &str) -> u64 {
    o.get(key).and_then(Value::as_u64).unwrap_or_default()
}

impl Share {
    fn read(value: &Value) -> Option<Self> {
        let o = value.as_object()?;
        Some(Self {
            kind: o.get("kind")?.as_str()?.to_string(),
            tokens: o.get("tokens")?.as_u64()?,
            count: number(o, "count"),
            sent: number(o, "sent"),
            items: o
                .get("items")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|item| {
                    Some(Held {
                        label: item["label"].as_str()?.to_string(),
                        tokens: item["tokens"].as_u64()?,
                        at: item["at"].as_u64()?,
                    })
                })
                .collect(),
        })
    }

    /// Those of a list that can be read.
    pub fn list(value: &Value) -> Vec<Self> {
        value.as_array().into_iter().flatten().filter_map(Self::read).collect()
    }

    pub fn value(&self) -> Value {
        let mut value = json!({"kind": self.kind, "tokens": self.tokens, "count": self.count});
        if self.sent > 0 {
            value["sent"] = self.sent.into();
        }
        if !self.items.is_empty() {
            let items = self.items.iter();
            value["items"] = items
                .map(|item| json!({"label": item.label, "tokens": item.tokens, "at": item.at}))
                .collect();
        }
        value
    }

    /// What is known of a request whose sample alone was kept.
    pub fn of(sample: &Sample) -> Vec<Self> {
        let mut shares: Vec<Self> = sample
            .parts
            .iter()
            .map(|(kind, tokens)| Self {
                kind: kind.clone(),
                tokens: *tokens,
                ..Self::default()
            })
            .collect();
        shares.sort_by_key(|share| std::cmp::Reverse(share.tokens));
        shares
    }
}

impl Piece {
    pub(crate) fn read(o: &Object) -> Result<Self, String> {
        let kind = "context";
        Ok(Self {
            slot: text(kind, o, "slot")?,
            wire: text(kind, o, "wire")?,
            role: text(kind, o, "role")?,
            kind: text(kind, o, "kind")?,
            title: text(kind, o, "title")?,
            tokens: number(o, "tokens"),
            size: number(o, "size"),
        })
    }

    pub(crate) fn value(&self) -> Value {
        json!({"slot": self.slot, "wire": self.wire, "role": self.role, "kind": self.kind,
            "title": self.title, "tokens": self.tokens, "size": self.size})
    }
}

impl PieceText {
    pub(crate) fn read(o: &Object) -> Result<Self, String> {
        let kind = "piece";
        Ok(Self {
            at: field(kind, o, "at")?
                .as_u64()
                .ok_or_else(|| "piece: field at must be a nonnegative integer".to_string())?,
            text: text(kind, o, "text")?,
            output: some_text(kind, o, "output")?,
        })
    }

    pub(crate) fn value(&self) -> Value {
        let mut value = json!({"at": self.at, "text": self.text});
        if let Some(output) = &self.output {
            value["output"] = output.as_str().into();
        }
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_share_that_cannot_be_read_is_left_out() {
        let told = json!([{"kind": "shell", "tokens": 9, "count": 2, "items": [{"label": "ls", "tokens": 5, "at": 3}, {"label": 1}]},
            {"kind": "files"}, 3]);
        let shares = Share::list(&told);
        assert_eq!((shares.len(), shares[0].count, shares[0].items.len()), (1, 2, 1));
        assert_eq!(Share::list(&Value::Null), []);
    }

    #[test]
    fn a_sample_alone_tells_the_shares_without_what_they_hold() {
        let parts = [("messages".to_string(), 4), ("shell".to_string(), 9)].into();
        let shares = Share::of(&Sample {
            parts,
            ..Sample::default()
        });
        let told: Vec<_> = shares.iter().map(|s| (s.kind.as_str(), s.tokens)).collect();
        assert_eq!(told, [("shell", 9), ("messages", 4)]);
    }
}
