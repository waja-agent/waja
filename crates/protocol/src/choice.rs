//! A user decision is a tool result, separate from a tool permission.
use super::{Object, put, text};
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

    fn option(&mut self, name: &str, value: &Value, before: &[OptionItem]) -> Option<OptionItem> {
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

    /// `place` is what the names of its parts begin with.
    fn question(&mut self, place: &str, o: &Object) -> Choice {
        let part = |part| (format!("{place}{part}"), o.get(part));
        let (called, question) = part("question");
        let question = self.line(&called, question, 500, false);
        let (called, multiple) = part("multiple");
        let multiple = self.flag(&called, multiple);
        let (called, given) = part("options");
        let mut options = Vec::new();
        match given.and_then(Value::as_array) {
            Some(given) if (2..=MOST).contains(&given.len()) => {
                for (n, option) in given.iter().enumerate() {
                    options.extend(self.option(&format!("{called}[{n}]"), option, &options));
                }
            }
            _ => self
                .wrong
                .push(format!("{called} must be a list of 2 to {MOST} choices")),
        }
        Choice {
            question,
            multiple,
            options,
        }
    }

    fn ends<T>(self, read: T) -> Result<T, String> {
        if self.wrong.is_empty() {
            Ok(read)
        } else {
            Err(self.wrong.join("; "))
        }
    }
}

/// The most options of a question, and the most questions that are asked at once.
const MOST: usize = 9;

impl Choice {
    /// The error names everything that is wrong.
    pub fn read(o: &Object) -> Result<Self, String> {
        let mut reader = Reader::default();
        let question = reader.question("", o);
        reader.ends(question)
    }

    /// Reads what is asked at once: the list `questions`, or the one question that `o` is itself.
    pub fn read_all(o: &Object) -> Result<Vec<Self>, String> {
        let Some(given) = o.get("questions") else {
            return Self::read(o).map(|question| vec![question]);
        };
        let given = given.as_array().filter(|given| (1..=MOST).contains(&given.len()));
        let given = given.ok_or_else(|| format!("questions must be a list of 1 to {MOST} questions"))?;
        let mut reader = Reader::default();
        let mut questions: Vec<Self> = Vec::new();
        for (n, question) in given.iter().enumerate() {
            let name = format!("questions[{n}]");
            let Some(question) = question.as_object() else {
                reader.wrong.push(format!("{name} must be an object with a question"));
                continue;
            };
            let question = reader.question(&format!("{name}."), question);
            if !question.question.is_empty() && questions.iter().any(|q| q.question == question.question) {
                reader.wrong.push(format!("{name}.question is there already"));
            }
            questions.push(question);
        }
        reader.ends(questions)
    }

    /// Whether these are answers to these questions, in their order. There may be fewer: the first of
    /// them are answered then. One that is skipped among others has no answer.
    pub fn answered(questions: &[Self], answers: &[Selection]) -> bool {
        (1..=questions.len()).contains(&answers.len())
            && questions
                .iter()
                .zip(answers)
                .all(|(question, answer)| question.valid(answer))
    }

    /// Writes its parts into `o`.
    pub(crate) fn write(&self, o: &mut Object) {
        let options = self
            .options
            .iter()
            .map(|v| json!({"label":v.label,"description":v.description,"recommended":v.recommended}))
            .collect::<Vec<_>>();
        put(o, "question", self.question.as_str());
        put(o, "multiple", self.multiple);
        put(o, "options", options);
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

    /// Writes its parts into `o`.
    pub(crate) fn write(&self, o: &mut Object) {
        put(o, "selected", self.selected.clone());
        put(o, "text", self.text.as_str());
        put(o, "skip", self.skip);
    }
}

/// Reads the questions, or the answers, that come with the first.
pub(crate) fn more<T>(kind: &str, o: &Object, read: fn(&Object) -> Result<T, String>) -> Result<Vec<T>, String> {
    let Some(more) = o.get("more") else {
        return Ok(vec![]);
    };
    let more = more
        .as_array()
        .ok_or_else(|| format!("{kind}: expected a list of more"))?;
    more.iter()
        .map(|one| {
            read(
                one.as_object()
                    .ok_or_else(|| format!("{kind}: expected objects in more"))?,
            )
        })
        .collect()
}

/// Writes them.
pub(crate) fn put_more<T>(o: &mut Object, more: &[T], write: fn(&T, &mut Object)) {
    if !more.is_empty() {
        let more = more.iter().map(|one| {
            let mut o = Object::new();
            write(one, &mut o);
            Value::Object(o)
        });
        put(o, "more", more.collect::<Vec<_>>());
    }
}

/// What the user answered to one question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    /// It is empty when nothing else was asked: the call says it.
    pub question: String,
    /// What the user chose, by name.
    pub selected: Vec<String>,
    /// What the user wrote.
    pub text: String,
}
impl Answer {
    fn read(answer: &Value) -> Option<Self> {
        let selected = answer.get("selected")?.as_array()?.iter();
        Some(Self {
            question: String::new(),
            selected: selected
                .map(|name| name.as_str().map(str::to_owned))
                .collect::<Option<_>>()?,
            text: answer.get("text")?.as_str()?.to_owned(),
        })
    }
}

/// What became of the questions of a call, as the call gives it back. The model reads it, and a front
/// end can show it again wherever the output of the call is kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// An answer to each, in their order.
    Answered(Vec<Answer>),
    /// The user did not want to answer.
    Skipped,
}
impl Reply {
    const SKIPPED: &str = "User skipped the question. Do not assume consent or repeat it.";

    /// The output of the call.
    pub fn output(&self) -> String {
        match self {
            Self::Answered(answers) => match &answers[..] {
                [answer] => json!({"selected":answer.selected,"text":answer.text}).to_string(),
                answers => answers
                    .iter()
                    .map(|answer| json!({"question":answer.question,"selected":answer.selected,"text":answer.text}))
                    .collect::<Value>()
                    .to_string(),
            },
            Self::Skipped => Self::SKIPPED.into(),
        }
    }

    /// Reads that output, if it is one.
    pub fn read(output: &str) -> Option<Self> {
        let output = output.trim();
        if output == Self::SKIPPED {
            return Some(Self::Skipped);
        }
        let answers = match serde_json::from_str(output).ok()? {
            Value::Array(answers) if !answers.is_empty() => answers
                .iter()
                .map(|answer| {
                    Some(Answer {
                        question: answer.get("question")?.as_str()?.to_owned(),
                        ..Answer::read(answer)?
                    })
                })
                .collect::<Option<_>>()?,
            answer => vec![Answer::read(&answer)?],
        };
        Some(Self::Answered(answers))
    }
}

#[cfg(test)]
mod tests {
    use super::{Answer, Choice, Reply, Selection};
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
    fn several_questions_are_read_from_one_list() {
        let read = |args: Value| Choice::read_all(args.as_object().unwrap());
        let one = json!({"question": "q", "options": [{"label": "a"}, {"label": "b"}]});
        let two = json!({"question": "r", "multiple": true, "options": [{"label": "c"}, {"label": "d"}]});
        let asked = |args| -> Vec<String> { read(args).unwrap().into_iter().map(|q| q.question).collect() };
        assert_eq!(asked(one.clone()), ["q"]);
        assert_eq!(asked(json!({"questions": [one, two]})), ["q", "r"]);
        assert_eq!(
            read(json!({"questions": [one, {"question": "r", "options": [{"label": "c"}, {}]}, 3]})).unwrap_err(),
            "questions[1].options[1].label is missing; questions[2] must be an object with a question"
        );
        let same = read(json!({"questions": [one, one]})).unwrap_err();
        assert_eq!(same, "questions[1].question is there already");
        for none in [json!({"questions": []}), json!({"questions": "q"})] {
            assert_eq!(read(none).unwrap_err(), "questions must be a list of 1 to 9 questions");
        }
    }

    #[test]
    fn answers_belong_to_the_questions_in_their_order() {
        let question = |multiple| Choice {
            question: "q".into(),
            multiple,
            options: ["a", "b"]
                .map(|label| super::OptionItem {
                    label: label.into(),
                    description: String::new(),
                    recommended: false,
                })
                .into(),
        };
        let asked = [question(false), question(true)];
        let picks = |selected: &[u64]| Selection {
            selected: selected.into(),
            ..Selection::default()
        };
        let skip = Selection {
            skip: true,
            ..Selection::default()
        };
        for answers in [
            vec![picks(&[1])],
            vec![picks(&[1]), picks(&[1, 2])],
            vec![skip.clone(), picks(&[2])],
            vec![skip.clone()],
        ] {
            assert!(Choice::answered(&asked, &answers), "{answers:?}");
        }
        for answers in [
            vec![],
            vec![picks(&[1, 2])],
            vec![picks(&[1]), picks(&[])],
            vec![picks(&[1]), picks(&[1]), picks(&[1])],
        ] {
            assert!(!Choice::answered(&asked, &answers), "{answers:?}");
        }
    }

    #[test]
    fn a_reply_is_read_as_it_was_given() {
        let answer = |question: &str, selected: &[&str], text: &str| Answer {
            question: question.into(),
            selected: selected.iter().map(|name| (*name).to_string()).collect(),
            text: text.into(),
        };
        for reply in [
            Reply::Answered(vec![answer("", &["PDF", "a \"b\""], "2 copies\nสองชุด")]),
            Reply::Answered(vec![answer("", &[], "")]),
            Reply::Answered(vec![answer("Which?", &["PDF"], ""), answer("How many?", &[], "2")]),
            Reply::Skipped,
        ] {
            assert_eq!(Reply::read(&reply.output()), Some(reply));
        }
        let one = Reply::Answered(vec![answer("Which?", &["PDF"], "")]);
        assert_eq!(
            one.output(),
            r#"{"selected":["PDF"],"text":""}"#,
            "the call has the question"
        );
        for other in [
            "",
            "Error: no",
            "{}",
            "[]",
            r#"{"selected":[1],"text":""}"#,
            r#"{"selected":[]}"#,
            r#"[{"selected":[],"text":""}]"#,
        ] {
            assert_eq!(Reply::read(other), None, "{other}");
        }
    }
}
