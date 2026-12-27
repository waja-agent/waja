//! What the island tells in each state.

use waja_app::card::{Again, Card, Mark, Question, Said, card};
use waja_app::chat::{From, Slot};
use waja_app::island::Island;
use waja_app::language::Language;
use waja_app::shell::Action;
use waja_app::words;
use waja_protocol::Allow;

use crate::drive::{DONE, Drive, NO_KEY, NO_MODEL, SETUP, TURN, call, item, opened, session};

const HOME: &str = "/home/me";

struct Desk {
    d: Drive,
}

impl Desk {
    fn new() -> Desk {
        let mut d = Drive::new();
        d.started(vec![]);
        Desk { d }
    }

    fn card(&self, shown: Island) -> Card {
        card(&self.d.shell, &shown, HOME, self.d.now)
    }

    /// Work from the island in a new chat, with a turn that runs.
    fn works(&mut self, id: &str) -> Slot {
        self.d.act(Action::NewChat {
            from: From::Island,
            cwd: None,
        });
        let slot = opened(&self.d.send(From::Island, id));
        self.d.says(slot, &session(id));
        self.d.says(slot, TURN);
        slot
    }

    /// The question `args` in a folder, for a reason.
    fn question(&mut self, slot: Slot, tool: &str, args: &str, cwd: &str, reason: &str) -> Question {
        let line =
            format!(r#"{{"ask":{{"id":4,"step":1,"tool":"{tool}","args":{args},"cwd":"{cwd}","reason":"{reason}"}}}}"#);
        self.d.says(slot, &line);
        let ask = self.d.chat(slot).asks.last().expect("it is asked").id;
        self.asked(slot, ask)
    }

    fn asked(&self, slot: Slot, ask: u64) -> Question {
        match self.card(Island::Ask { slot, ask }) {
            Card::Ask(question) => question,
            card => panic!("a question, not {card:?}"),
        }
    }

    fn said(&self, slot: Slot) -> Said {
        match self.card(Island::Say { slot }) {
            Card::Say(said) => said,
            card => panic!("an end, not {card:?}"),
        }
    }
}

fn step(id: u64, text: &str) -> String {
    format!(r#"{{"step":{{"id":{id},"state":"running","tool":"terminal","text":"{text}"}}}}"#)
}

fn ended(id: u64, state: &str) -> String {
    format!(r#"{{"step":{{"id":{id},"state":"{state}","took":0.1,"output":""}}}}"#)
}

#[test]
fn small_it_tells_what_waits_before_how_long_it_takes() {
    let mut k = Desk::new();
    let compact = |k: &Desk| match k.card(Island::Compact) {
        Card::Compact { says, waits } => (says, waits),
        card => panic!("{card:?}"),
    };
    let slot = k.d.working("a1");
    k.d.now += 61.9;
    assert_eq!(compact(&k), ("1:01".to_string(), false));
    k.d.now += 3600.0;
    assert_eq!(compact(&k), (format!("1 {}", words::HOURS), false));
    k.d.working("a2");
    assert_eq!(compact(&k), (words::works(2), false));
    k.question(slot, "terminal", r#"{"command":"rm a"}"#, "/w", "change");
    assert_eq!(compact(&k), (words::waits(1), true));
    // what was answered waits for waja, not for the user
    let ask = k.d.chat(slot).asks[0].id;
    let allow = Allow::Once;
    k.d.act(Action::Answer { slot, ask, allow });
    assert_eq!(compact(&k), (words::works(2), false));
}

#[test]
fn everything_that_works_is_listed_with_what_it_does() {
    let mut k = Desk::new();
    let (one, two) = (k.works("a1"), k.d.working("a2"));
    let three = opened(&{
        k.d.act(Action::NewChat {
            from: From::Window,
            cwd: None,
        });
        k.d.send(From::Window, "begin")
    });
    k.d.says(one, &step(1, "cargo test"));
    k.d.says(
        two,
        r#"{"waiting":{"text":"The provider is busy, trying again in 4 s"}}"#,
    );
    k.d.now += 12.0;
    let listed = |k: &Desk| match k.card(Island::Peek) {
        Card::Peek { works } => works
            .into_iter()
            .map(|work| (work.slot, work.doing, work.time, work.stops))
            .collect::<Vec<_>>(),
        card => panic!("{card:?}"),
    };
    let waiting = format!("{} The provider is busy, trying again in 4 s", words::PROVIDER_WAITS);
    assert_eq!(
        listed(&k),
        [
            (one, "cargo test".to_string(), "0:12".to_string(), true),
            (two, waiting, "0:12".to_string(), true),
            (three, words::STARTS.to_string(), String::new(), false),
        ]
    );
    let Card::Peek { works } = k.card(Island::Peek) else {
        panic!("work")
    };
    let stuck: Vec<bool> = works.iter().map(|work| work.stuck).collect();
    assert_eq!(stuck, [false, true, false], "only the provider holds it up");
    k.d.says(one, &ended(1, "ok"));
    k.d.act(Action::Stop { slot: two });
    let doing: Vec<String> = listed(&k).into_iter().map(|work| work.1).collect();
    assert_eq!(doing, [words::THINKS, words::STOPS, words::STARTS]);
    assert!(!listed(&k)[1].3, "it stops already");
}

#[test]
fn work_shows_its_last_three_steps_and_what_goes_on_now() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    let act = |k: &Desk| match k.card(Island::Act { slot }) {
        Card::Act(act) => act,
        card => panic!("{card:?}"),
    };
    let lines = |k: &Desk| -> Vec<(String, Mark)> { act(k).lines };
    let runs = |text: &str| (text.to_string(), Mark::Runs);
    assert_eq!(lines(&k), [runs(words::THINKS)]);
    assert_eq!(act(&k).steps, 0);
    for (id, state) in [(1, "ok"), (2, "failed"), (3, "open")] {
        k.d.says(slot, &step(id, &format!("step {id}")));
        k.d.says(slot, &ended(id, state));
    }
    let past = |id: u64, mark| (format!("step {id}"), mark);
    assert_eq!(
        lines(&k),
        [past(2, Mark::Failed), past(3, Mark::Open), runs(words::THINKS)]
    );
    k.d.says(slot, &step(4, r"cd /w\ncargo test"));
    assert_eq!(
        lines(&k),
        [past(2, Mark::Failed), past(3, Mark::Open), runs("cd /w cargo test")],
        "one line each"
    );
    assert_eq!(act(&k).steps, 4);
    // the provider is waited for
    k.d.says(slot, &ended(4, "ok"));
    k.d.says(slot, r#"{"waiting":{"text":"no answer"}}"#);
    let waits = (format!("{} no answer", words::PROVIDER_WAITS), Mark::Waits);
    assert_eq!(lines(&k).last(), Some(&waits));
    assert!(act(&k).work.stops);
    // a turn before this one is not told
    k.d.says(slot, DONE);
    k.d.send(From::Island, "more");
    k.d.says(slot, TURN);
    assert_eq!(lines(&k), [runs(words::THINKS)]);
}

#[test]
fn the_island_shows_policy_decisions_separately_from_errors() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    for (id, state) in [(1, "skipped"), (2, "blocked")] {
        k.d.says(slot, &step(id, "test"));
        k.d.says(slot, &ended(id, state));
    }
    let Card::Act(act) = k.card(Island::Act { slot }) else {
        panic!()
    };
    assert_eq!(
        act.lines.iter().map(|(_, mark)| *mark).collect::<Vec<_>>(),
        [Mark::Skipped, Mark::Blocked, Mark::Runs]
    );
    k.d.says(slot, &step(3, "du -sh ."));
    k.d.says(slot, &ended(3, "partial"));
    let Card::Act(act) = k.card(Island::Act { slot }) else {
        panic!()
    };
    assert_eq!(act.lines[1], ("du -sh .".into(), Mark::Partial));
    k.d.says(slot, &step(4, "du -sh ~"));
    k.d.says(slot, &ended(4, "stopped"));
    let Card::Act(act) = k.card(Island::Act { slot }) else {
        panic!()
    };
    assert_eq!(act.lines[1], ("du -sh ~".into(), Mark::Stopped));
}

#[test]
fn a_question_holds_all_that_a_person_decides_by() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    let long = format!("echo {}; rm -rf /", "x".repeat(5000));
    let q = k.question(
        slot,
        "terminal",
        &format!(r#"{{"command":"{long}"}}"#),
        "/home/me/Waja/a",
        "change",
    );
    assert_eq!(q.texts, [(None, long)]);
    assert_eq!(q.folder, "~/Waja/a");
    assert_eq!(q.reason, words::WHY_CHANGE);
    assert_eq!(q.title, None, "the panel goes to the same chat");
    assert!(q.open && q.whole_turn && q.notes.is_empty());

    for (reason, says, whole_turn) in [
        ("secret", words::WHY_SECRET, false),
        ("critical", words::WHY_CRITICAL, false),
        ("external", words::WHY_EXTERNAL, false),
        ("review", words::WHY_REVIEW, false),
        ("project_script", words::WHY_SCRIPT, true),
        ("input", words::WHY_INPUT, true),
        ("every", words::WHY_EVERY, true),
        ("app", words::WHY_APP, false),
        ("something new", words::WHY_UNKNOWN, false),
    ] {
        let q = k.question(slot, "terminal", r#"{"command":"cat .env"}"#, "", reason);
        assert_eq!((q.reason, q.whole_turn), (says, whole_turn), "{reason}");
        assert_eq!(
            q.folder, "",
            "it is not known, and the one of the chat is not taken for it"
        );
    }
}

/// The rule stands beside what is asked for, and is none of it. Such a question is asked each time.
#[test]
fn a_question_by_a_rule_names_it_and_its_file() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    let by = |rule: &str| format!(r#"{{"command":"git push","rule":{rule}}}"#);
    let long = format!(r#"{{"from":"~/a","text":"{}"}}"#, "x".repeat(5000));
    for (rule, says) in [
        (
            r#"{"from":"~/.claude/settings.json","text":"Bash(git push *)"}"#,
            "ตามกฎ Bash(git push *) ใน ~/.claude/settings.json".to_string(),
        ),
        (
            r#"{"from":"the settings of the app","text":"Bash(a\nb)"}"#,
            "ตามกฎ Bash(a b) ในการตั้งค่าของแอป".into(),
        ),
        (
            r#"{"from":"Waja","text":"Edit(the files with permission rules)"}"#,
            "คำสั่งนี้อาจแก้ไฟล์ที่เก็บกฎสิทธิ์ จึงต้องถามทุกครั้ง".into(),
        ),
        (
            r#"{"from":"~/.waja/config.json","broken":"line 3, column 5"}"#,
            "อ่านกฎใน ~/.waja/config.json ไม่ได้ (บรรทัด 3 คอลัมน์ 5) จึงต้องถามทุกครั้ง".into(),
        ),
        (&long, format!("ตามกฎ {}… ใน ~/a", "x".repeat(300))),
    ] {
        let q = k.question(slot, "terminal", &by(rule), "/w", "review");
        assert_eq!(q.texts, [(None, "git push".into())]);
        assert_eq!(q.why(Language::Thai), [says], "{rule}");
        assert!(!q.whole_turn);
    }
    // it does not hide what else there is to say, nor does it make a question last longer
    let rule = r#"{"from":"~/a","text":"Bash"}"#;
    let q = k.question(slot, "terminal", &by(rule), "/w", "critical");
    assert_eq!(q.why(Language::Thai), ["ตามกฎ Bash ใน ~/a", words::WHY_CRITICAL]);
    let q = k.question(slot, "terminal", &by(rule), "/w", "change");
    assert!(!q.whole_turn);
    // neither among the arguments of another tool nor of an app
    let q = k.question(
        slot,
        "edit",
        &format!(r#"{{"path":"a","rule":{rule}}}"#),
        "/w",
        "review",
    );
    assert_eq!(q.texts, [(Some("edit".into()), "path: a".into())]);
    let args = format!(r#"{{"server":"notion","method":"tools/call","name":"sync","rule":{rule}}}"#);
    let q = k.question(slot, "mcp", &args, "/w", "app");
    assert_eq!(q.texts, [(Some("แอป notion ขอใช้ sync".into()), "sync".into())]);
    // one that this version does not understand is shown as it is, and asks each time too
    let q = k.question(slot, "edit", r#"{"path":"a","rule":{"on":1}}"#, "/w", "change");
    assert_eq!(q.texts, [(Some("edit".into()), "path: a\nrule: {\"on\":1}".into())]);
    assert_eq!(q.why(Language::Thai), [words::WHY_CHANGE]);
    assert!(!q.whole_turn);
}

/// A question for an app names the app and what it would do there, not the tool of waja behind it.
#[test]
fn a_question_for_an_app_names_it_and_its_tool() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    let args =
        r#"{"server":"notion","method":"tools/call","name":"move-pages","arguments":{"page":"Notes","to":["A","B"]}}"#;
    let q = k.question(slot, "mcp", args, "/w", "app");
    let asks = "แอป notion ขอใช้ move-pages";
    assert_eq!(q.texts, [(Some(asks.into()), "page: Notes\nto: [\"A\",\"B\"]".into())]);
    assert!(!q.whole_turn, "it is asked for each time");
    // a search that goes through an app, a tool without arguments, and what is no tool
    let args = r#"{"query":"rust","server":"notion","name":"find"}"#;
    let q = k.question(slot, "websearch", args, "/w", "app");
    assert_eq!(q.texts, [(Some("แอป notion ขอใช้ find".into()), "query: rust".into())]);
    let args = r#"{"server":"notion","method":"tools/call","name":"sync"}"#;
    let q = k.question(slot, "mcp", args, "/w", "every");
    assert_eq!(q.texts, [(Some("แอป notion ขอใช้ sync".into()), "sync".into())]);
    let args = r#"{"server":"notion","method":"resources/read","uri":"notes:///1"}"#;
    let q = k.question(slot, "mcp", args, "/w", "app");
    let asks = "แอป notion ขอใช้ resources/read";
    assert_eq!(q.texts, [(Some(asks.into()), "uri: notes:///1".into())]);
    // a name that is no tool does not stand there as one
    let args = r#"{"server":"notion","method":"prompts/get","name":"weekly","arguments":{"team":"A"}}"#;
    let q = k.question(slot, "mcp", args, "/w", "app");
    let asks = "แอป notion ขอใช้ prompts/get";
    assert_eq!(q.texts, [(Some(asks.into()), "name: weekly\nteam: A".into())]);
}

/// `waja` types the input when something runs, and runs the command when nothing does.
#[test]
fn what_is_typed_and_what_is_more_than_a_command_is_told_too() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    let q = k.question(slot, "terminal", r#"{"input":"yes\n","session":2}"#, "/w", "input");
    assert_eq!(q.texts, [(Some(words::TYPES.to_string()), "yes\n".to_string())]);
    let args = r#"{"command":"npm start","input":"yes","reset":true,"background":true}"#;
    let q = k.question(slot, "terminal", args, "/w", "input");
    assert_eq!(
        q.texts,
        [
            (Some(words::RUNS.to_string()), "npm start".to_string()),
            (Some(words::TYPES.to_string()), "yes".to_string())
        ]
    );
    assert_eq!(q.notes, [words::NOTE_RESET, words::NOTE_BACKGROUND]);
    // another tool, and one that gives the terminal something unknown
    let q = k.question(slot, "browser", r#"{"url":"http://a/","deep":[1,2]}"#, "/w", "change");
    let wanted = (Some("browser".to_string()), "url: http://a/\ndeep: [1,2]".to_string());
    assert_eq!(q.texts, [wanted]);
    let q = k.question(slot, "terminal", r#"{"move":7}"#, "/w", "change");
    assert_eq!(q.texts, [(Some("terminal".to_string()), "move: 7".to_string())]);
    let q = k.question(slot, "terminal", "{}", "/w", "change");
    assert_eq!(q.texts, [(Some("terminal".to_string()), String::new())]);
}

#[test]
fn a_question_names_its_chat_when_the_panel_goes_to_another() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    k.question(slot, "terminal", r#"{"command":"rm a"}"#, "/w", "change");
    let ask = k.d.chat(slot).asks[0].id;
    k.works("a2");
    assert_eq!(
        k.asked(slot, ask).title.as_deref(),
        Some(words::NEW_CHAT),
        "it has no name yet"
    );
    let effects = k.d.says(slot, DONE);
    let list = crate::drive::chats(vec![item("a1", "The graph", "/w", true)]);
    k.d.answer(call(&effects, "query chats"), Ok(&list));
    k.d.says(slot, TURN);
    let q = k.question(slot, "terminal", r#"{"command":"rm a"}"#, "/w", "change");
    assert_eq!(q.title.as_deref(), Some("The graph"));
}

#[test]
fn a_question_that_takes_no_answer_says_so() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    let q = k.question(slot, "terminal", r#"{"command":"rm a"}"#, "/w", "change");
    let allow = Allow::Once;
    k.d.act(Action::Answer {
        slot,
        ask: q.ask,
        allow,
    });
    assert!(!k.asked(slot, q.ask).open, "it has its answer");
    let slot = k.works("a2");
    let q = k.question(slot, "terminal", r#"{"command":"rm a"}"#, "/w", "change");
    k.d.act(Action::Stop { slot });
    assert!(!k.asked(slot, q.ask).open, "no is the answer already");
}

#[test]
fn an_answer_is_told_without_its_marks() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    let answer = r"## Done\n\n- **14** files, see [the list](https://example.com/a)\n- `a_b.csv` is new\n```\nls\n```";
    k.d.says(slot, &format!(r#"{{"assistant":{{"text":"{answer}"}}}}"#));
    k.d.says(slot, DONE);
    let said = k.said(slot);
    assert_eq!(said.text, "Done\n• 14 files, see the list\n• a_b.csv is new\nls");
    assert!(said.good);
    assert_eq!((said.head, said.again), (words::DONE, None));
    // and one without words
    let slot = k.works("a2");
    k.d.says(slot, DONE);
    assert_eq!(k.said(slot).text, words::DONE_WITHOUT_WORDS);
}

#[test]
fn a_failure_says_why_and_gives_a_way_on() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    k.d.gone(slot, None);
    let said = k.said(slot);
    assert_eq!(
        (said.good, said.head, said.text.as_str()),
        (false, words::BROKE, words::DIED)
    );
    assert_eq!(said.again, Some((words::GO_ON, Again::GoOn)));

    let slot = k.works("a2");
    k.d.says(slot, r#"{"error":{"text":"custom answered 500"}}"#);
    let said = k.said(slot);
    assert_eq!(
        (said.good, said.head, said.text.as_str()),
        (false, words::FAILED, "custom answered 500")
    );
    assert_eq!(said.again, Some((words::AGAIN, Again::GoOn)));

    // the program did not start, so there is no turn to go on with: the message is sent again
    k.d.act(Action::NewChat {
        from: From::Island,
        cwd: None,
    });
    let slot = opened(&k.d.send(From::Island, "hello"));
    k.d.gone(slot, Some(words::FOLDER_NOT_THERE));
    let said = k.said(slot);
    assert_eq!((said.good, said.text.as_str()), (false, words::FOLDER_NOT_THERE));
    let id = k.d.number(slot, "hello");
    assert_eq!(said.again, Some((words::AGAIN, Again::Message(id))));

    // nobody said why, and the message is lost all the same
    k.d.act(Action::SendAgain { slot, id });
    k.d.gone(slot, None);
    let said = k.said(slot);
    let id = k.d.number(slot, "hello");
    assert_eq!((said.good, said.text.as_str()), (false, words::NOT_SENT));
    assert_eq!(said.again, Some((words::AGAIN, Again::Message(id))));

    // a terminal has it
    k.d.act(Action::SendAgain { slot, id });
    k.d.gone(slot, Some("The chat a3 is open in another session"));
    let said = k.said(slot);
    assert_eq!((said.good, said.text.as_str()), (false, words::OPEN_ELSEWHERE));
    assert_eq!(said.again, None);

    // somebody else stopped it
    let slot = k.works("a4");
    k.d.says(slot, r#"{"error":{"text":"Interrupted"}}"#);
    let said = k.said(slot);
    assert!(said.stopped);
    assert_eq!(said.head, words::STEP_STOPPED);
    assert_eq!((said.good, said.text.as_str()), (false, words::INTERRUPTED));
    assert_eq!(said.again, Some((words::GO_ON, Again::GoOn)));
}

#[test]
fn the_panel_says_where_the_text_goes() {
    let mut k = Desk::new();
    let panel = |k: &Desk| match k.card(Island::Panel) {
        Card::Panel(panel) => panel,
        card => panic!("{card:?}"),
    };
    assert_eq!(
        (panel(&k).title.as_str(), panel(&k).folder.as_str(), panel(&k).new),
        (words::NEW_CHAT, "~/Waja", true)
    );
    let slot = k.works("a1");
    let effects = k.d.says(slot, DONE);
    let list = crate::drive::chats(vec![item("a1", "The graph", "/data/a", true)]);
    k.d.answer(call(&effects, "query chats"), Ok(&list));
    assert_eq!(
        (panel(&k).title.as_str(), panel(&k).folder.as_str(), panel(&k).new),
        ("The graph", "/data/a", false)
    );
    assert!(!panel(&k).queues);
    k.d.says(slot, TURN);
    assert!(panel(&k).queues, "it works, so the text waits there");
    k.d.act(Action::NewChat {
        from: From::Island,
        cwd: None,
    });
    assert!(panel(&k).new);
    k.d.now += 5000.0;
    assert_eq!(panel(&k).title, words::NEW_CHAT);
    assert_eq!(panel(&k).works.len(), 1, "what works is there all the same");
}

#[test]
fn the_panel_lists_what_waits_wherever_it_is() {
    let mut k = Desk::new();
    let slot = k.d.working("a1");
    for n in 0..5 {
        let args = format!(r#"{{"command":"rm {n}\nls"}}"#);
        k.question(slot, "terminal", &args.replace('\n', "\\n"), "/w", "change");
    }
    let Card::Panel(panel) = k.card(Island::Panel) else {
        panic!("a panel")
    };
    let texts: Vec<&str> = panel.waits.iter().map(|waits| waits.text.as_str()).collect();
    assert_eq!(texts, ["rm 0 ls", "rm 1 ls", "rm 2 ls"]);
    assert_eq!(panel.more, 2);
}

/// The panel has no room for the same chat twice.
#[test]
fn a_chat_that_waits_for_an_answer_stands_once_in_the_panel() {
    let mut k = Desk::new();
    let (one, two) = (k.d.working("a1"), k.d.working("a2"));
    k.question(one, "terminal", r#"{"command":"rm a"}"#, "/w", "change");
    let rows = |k: &Desk| match k.card(Island::Panel) {
        Card::Panel(panel) => (
            panel.works.iter().map(|work| work.slot).collect::<Vec<_>>(),
            panel.waits.len(),
        ),
        card => panic!("{card:?}"),
    };
    assert_eq!(rows(&k), (vec![two], 1));
    let ask = k.d.chat(one).asks[0].id;
    k.d.act(Action::Answer {
        slot: one,
        ask,
        allow: waja_protocol::Allow::Once,
    });
    assert_eq!(rows(&k), (vec![one, two], 0), "it has its answer and works");
}

#[test]
fn the_panel_says_what_is_missing_before_anything_is_sent() {
    let missing = |answer: Result<&str, &str>| {
        let mut d = Drive::new();
        let effects = d.on(waja_app::shell::Event::Started);
        d.answer(call(&effects, "query setup"), answer);
        match card(&d.shell, &Island::Panel, HOME, d.now) {
            Card::Panel(panel) => panel.missing,
            card => panic!("{card:?}"),
        }
    };
    assert_eq!(missing(Ok(SETUP)), None);
    assert_eq!(missing(Ok(NO_KEY)), Some(words::NO_KEY.to_string()));
    assert_eq!(missing(Ok(NO_MODEL)), Some(words::NO_MODEL.to_string()));
    let nothing = r#"{"setup":{"provider":"","model":"","url":"","key":"missing","ready":false}}"#;
    assert_eq!(missing(Ok(nothing)), Some(words::NO_PROVIDER.to_string()));
    // the program itself does not work
    assert_eq!(missing(Err("no such program")), Some("no such program".to_string()));
}

#[test]
fn only_a_card_with_a_time_on_it_has_to_be_made_again_each_second() {
    let mut k = Desk::new();
    let slot = k.works("a1");
    for (shown, ticks) in [
        (Island::Rest, false),
        (Island::Compact, true),
        (Island::Peek, true),
        (Island::Act { slot }, true),
        (Island::Panel, true),
    ] {
        assert_eq!(k.card(shown).ticks(), ticks, "{shown:?}");
    }
    let q = k.question(slot, "terminal", r#"{"command":"rm a"}"#, "/w", "change");
    assert!(!k.card(Island::Compact).ticks(), "it says what waits");
    assert!(!k.card(Island::Ask { slot, ask: q.ask }).ticks());
    k.d.says(slot, DONE);
    assert!(!k.card(Island::Say { slot }).ticks());
    assert!(!k.card(Island::Panel).ticks(), "nothing works");
    assert!(!k.card(Island::Peek).ticks());
}

/// The state was told a moment ago, and what it was about is gone.
#[test]
fn what_is_gone_is_told_as_nothing() {
    let k = Desk::new();
    for shown in [
        Island::Act { slot: 7 },
        Island::Say { slot: 7 },
        Island::Ask { slot: 7, ask: 9 },
    ] {
        assert_eq!(k.card(shown), Card::Rest, "{shown:?}");
    }
}
