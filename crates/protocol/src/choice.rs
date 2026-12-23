//! A user decision is a tool result, separate from a tool permission.
use super::{Object, text};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptionItem {
    pub label: String,
    pub description: String,
    pub recommended: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub question: String,
    pub multiple: bool,
    pub options: Vec<OptionItem>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub selected: Vec<u64>,
    pub text: String,
    pub skip: bool,
}

/// Reads the parts of a question, and keeps what is wrong with each by its name: whoever wrote it can
/// put all of it right at once.
#[derive(Default)]
struct Reader {
    wrong: Vec<String>,
}
impl Reader {
    /// One line of text. A text that `may_be_empty` may also be missing.
    fn line(&mut self, name: &str, value: Option<&Value>, most: usize, may_be_empty: bool) -> String {
        let says = match value {
            None if may_be_empty => return String::new(),
            None => "is missing".into(),
            Some(value) => match value.as_str().map(str::trim) {
                None => "must be a string".into(),
                Some("") if may_be_empty => return String::new(),
                Some(line) if (1..=most).contains(&line.chars().count()) && !line.contains(char::is_control) => {
                    return line.to_owned();
                }
                Some(_) => format!("must be one line of 1 to {most} characters"),
            },
        };
        self.wrong.push(format!("{name} {says}"));
        String::new()
    }

    /// It is false when it is missing.
    fn flag(&mut self, name: &str, value: Option<&Value>) -> bool {
        let flag = value.map_or(Some(false), Value::as_bool);
        if flag.is_none() {
            self.wrong.push(format!("{name} must be true or false"));
        }
        flag.unwrap_or_default()
    }

    fn option(&mut self, n: usize, value: &Value, before: &[OptionItem]) -> Option<OptionItem> {
        let name = format!("options[{n}]");
        let Some(option) = value.as_object() else {
            self.wrong.push(format!("{name} must be an object with a label"));
            return None;
        };
        let part = |part| (format!("{name}.{part}"), option.get(part));
        let (called, label) = part("label");
        let label = self.line(&called, label, 128, false);
        if !label.is_empty() && before.iter().any(|option| option.label == label) {
            self.wrong.push(format!("{called} is there already"));
        }
        let (called, description) = part("description");
        let description = self.line(&called, description, 400, true);
        let (called, recommended) = part("recommended");
        let recommended = self.flag(&called, recommended);
        Some(OptionItem {
            label,
            description,
            recommended,
        })
    }
}
impl Choice {
    /// The error names everything that is wrong.
    pub fn read(o: &Object) -> Result<Self, String> {
        let mut reader = Reader::default();
        let question = reader.line("question", o.get("question"), 500, false);
        let multiple = reader.flag("multiple", o.get("multiple"));
        let mut options = Vec::new();
        match o.get("options").and_then(Value::as_array) {
            Some(given) if (2..=9).contains(&given.len()) => {
                for (n, option) in given.iter().enumerate() {
                    options.extend(reader.option(n, option, &options));
                }
            }
            _ => reader.wrong.push("options must be a list of 2 to 9 choices".into()),
        }
        if !reader.wrong.is_empty() {
            return Err(reader.wrong.join("; "));
        }
        Ok(Choice {
            question,
            multiple,
            options,
        })
    }
    pub(crate) fn value(&self, id: u64) -> Value {
        let options = self
            .options
            .iter()
            .map(|v| json!({"label":v.label,"description":v.description,"recommended":v.recommended}))
            .collect::<Vec<_>>();
        json!({"choice":{"id":id,"question":self.question,"multiple":self.multiple,"options":options}})
    }
    pub fn valid(&self, reply: &Selection) -> bool {
        let items = &reply.selected;
        if reply.skip {
            return items.is_empty() && reply.text.is_empty();
        }
        (self.multiple || items.len() <= 1)
            && (!items.is_empty() || !reply.text.trim().is_empty())
            && reply.text.chars().count() <= 4000
            && !reply.text.contains('\0')
            && items.len() <= self.options.len()
            && items
                .iter()
                .enumerate()
                .all(|(i, n)| (1..=self.options.len() as u64).contains(n) && !items[..i].contains(n))
    }
}
impl Selection {
    pub(crate) fn read(o: &Object) -> Result<Self, String> {
        let selected = o
            .get("selected")
            .and_then(Value::as_array)
            .ok_or("choose: expected option numbers")?
            .iter()
            .map(|n| n.as_u64().ok_or("choose: invalid option number"))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            selected,
            text: text("choose", o, "text")?,
            skip: o
                .get("skip")
                .and_then(Value::as_bool)
                .ok_or("choose: expected skip flag")?,
        })
    }
}

/// What became of a question, as its call gives it back. The model reads it, and a front end can show
/// it again wherever the output of the call is kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// What the user chose, by name, and what the user wrote.
    Answered { selected: Vec<String>, text: String },
    /// The user did not want to answer.
    Skipped,
}
impl Reply {
    const SKIPPED: &str = "User skipped the question. Do not assume consent or repeat it.";

    /// The output of the call.
    pub fn output(&self) -> String {
        match self {
            Self::Answered { selected, text } => json!({"selected":selected,"text":text}).to_string(),
            Self::Skipped => Self::SKIPPED.into(),
        }
    }

    /// Reads that output, if it is one.
    pub fn read(output: &str) -> Option<Self> {
        let output = output.trim();
        if output == Self::SKIPPED {
            return Some(Self::Skipped);
        }
        let reply: Value = serde_json::from_str(output).ok()?;
        let selected = reply.get("selected")?.as_array()?.iter();
        Some(Self::Answered {
            selected: selected
                .map(|name| name.as_str().map(str::to_owned))
                .collect::<Option<_>>()?,
            text: reply.get("text")?.as_str()?.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Choice, Reply};
    use serde_json::{Value, json};

    fn wrong(question: Value) -> String {
        Choice::read(question.as_object().unwrap()).unwrap_err()
    }

    #[test]
    fn everything_that_is_wrong_with_a_question_is_told_at_once_by_its_name() {
        let named_wrong = json!({"prompt": "Which?", "options": ["table", "chart"]});
        assert_eq!(
            wrong(named_wrong),
            "question is missing; options[0] must be an object with a label; options[1] must be an object with a label"
        );
        let two_lines =
            json!({"question": "a\nb", "multiple": "no", "options": [{"label": 1}, {"label": "b", "description": 2}]});
        assert_eq!(
            wrong(two_lines),
            "question must be one line of 1 to 500 characters; multiple must be true or false; \
             options[0].label must be a string; options[1].description must be a string"
        );
    }

    #[test]
    fn a_question_needs_two_to_nine_different_options() {
        assert_eq!(
            wrong(json!({"question": "q"})),
            "options must be a list of 2 to 9 choices"
        );
        let one = json!({"question": "q", "options": [{"label": "a"}]});
        assert_eq!(wrong(one), "options must be a list of 2 to 9 choices");
        let same = json!({"question": "q", "options": [{"label": "a"}, {"label": "a"}]});
        assert_eq!(wrong(same), "options[1].label is there already");
    }

    #[test]
    fn a_reply_is_read_as_it_was_given() {
        let answered = |selected: &[&str], text: &str| Reply::Answered {
            selected: selected.iter().map(|name| (*name).to_string()).collect(),
            text: text.into(),
        };
        for reply in [
            answered(&["PDF", "a \"b\""], "2 copies\nสองชุด"),
            answered(&[], ""),
            Reply::Skipped,
        ] {
            assert_eq!(Reply::read(&reply.output()), Some(reply));
        }
        for other in [
            "",
            "Error: no",
            "{}",
            r#"{"selected":[1],"text":""}"#,
            r#"{"selected":[]}"#,
        ] {
            assert_eq!(Reply::read(other), None, "{other}");
        }
    }
}
