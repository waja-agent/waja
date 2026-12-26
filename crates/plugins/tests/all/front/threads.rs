//! What came of a thread on its way into the chat that it began from, and how a thread stands.

use waja_plugins::rooms::files::{self, NewThread, Of};
use waja_plugins::rooms::results::{self, Outcome, RESULTS};
use waja_protocol::{Compose, RoomCause, RoomTurn, ThreadState};

use super::*;

/// A chat of an agent, open here, with a thread that began from it.
struct Parent {
    t: T,
    chat: String,
    thread: String,
}

fn parent(replies: Vec<Reply>, config: Value) -> Parent {
    let t = start_with(&TABLE, &["wire"], replies, config, Some(with_wire));
    let mut more = waja_core::config::Settings::new();
    more.insert("agent".into(), "analyst".into());
    let chat = chat::make(&t.app, more).unwrap();
    let thread = NewThread {
        of: Of::Chat(&chat, 0),
        agent: "researcher",
        title: "ยอดธันวา",
    };
    let thread = files::new_thread(&t.app, &thread).unwrap();
    chat::load(&t.app, &chat, false).unwrap();
    Parent { t, chat, thread }
}

impl Parent {
    fn outcome(&self, text: &str, at: i64) -> Outcome {
        Outcome {
            thread: self.thread.clone(),
            title: "ยอดธันวา".into(),
            agent: "researcher".into(),
            state: ThreadState::Done,
            text: text.into(),
            at,
        }
    }

    fn brings(&self, text: &str, at: i64) {
        results::bring(&self.t.app, &self.chat, &self.outcome(text, at)).unwrap();
    }

    fn waits(&self) -> Vec<Outcome> {
        results::brought(&self.t.app, &self.chat)
    }

    /// The last message of this request, without the looks at the list of models.
    fn asked(&self, request: usize) -> Value {
        let mut bodies = self.t.model.requests().into_iter().filter_map(|request| request.body);
        let messages = bodies.nth(request).expect("the request")["messages"].clone();
        messages.as_array().unwrap().last().unwrap()["content"].clone()
    }

    /// What came of threads in it.
    fn got(&self, request: usize) -> Vec<Value> {
        let asked = self.asked(request);
        let parts = asked.as_array().cloned().unwrap_or_default();
        let mut texts = parts.iter().filter_map(|part| part["text"].as_str());
        let results = texts.find_map(|text| text.strip_prefix(RESULTS));
        results.map_or(vec![], |results| serde_json::from_str(results).unwrap())
    }

    fn says(&self, text: &str) {
        run(async { waja_core::kernel::handle(&self.t.app, text).await }).unwrap();
    }

    /// How the thread stands, as it is kept.
    fn stands(&self) -> (String, Option<String>) {
        let meta = chat::stored(&self.t.app, &self.thread).unwrap();
        let text = |name: &str| meta[chat::THREAD][name].as_str().map(str::to_string);
        (text("state").unwrap(), text("says"))
    }
}

fn replies(count: usize) -> Vec<Reply> {
    (0..count).map(|n| chat_text(&format!("answer {n}"))).collect()
}

/// No app is there: it is the same in a terminal.
#[test]
fn a_result_goes_with_the_next_message_and_only_once() {
    let p = parent(replies(3), json!({}));
    p.brings("บางนาลด 14%", 100);
    // what Waja says by itself is no message of the user
    p.says(&waja_ext::background::finished(1, "exit code 0"));
    assert_eq!((p.got(0).len(), p.waits().len()), (0, 1));
    p.says("ได้ความว่าไง");
    let [result] = &p.got(1)[..] else {
        panic!("{:?}", p.got(1))
    };
    assert_eq!(result["text"], "บางนาลด 14%");
    assert_eq!(
        (&result["thread"], &result["by"], &result["state"]),
        (&json!("ยอดธันวา"), &json!("agent"), &json!("done"))
    );
    assert_eq!(p.asked(1)[0]["text"], "ได้ความว่าไง");
    assert!(p.waits().is_empty());
    p.says("อีกเรื่อง");
    assert_eq!(p.got(2).len(), 0);
}

#[test]
fn a_result_that_came_while_the_message_went_out_is_not_lost() {
    let p = parent(vec![], json!({}));
    p.brings("หนึ่ง", 100);
    let read = p.waits();
    p.brings("สอง", 100); // within the same second
    results::taken(&p.t.app, &p.chat, &p.thread, read[0].at).unwrap();
    let left = p.waits();
    assert_eq!(left.iter().map(|one| one.text.as_str()).collect::<Vec<_>>(), ["สอง"]);
    results::taken(&p.t.app, &p.chat, &p.thread, left[0].at).unwrap();
    assert!(p.waits().is_empty());
    results::taken(&p.t.app, &p.chat, &p.thread, left[0].at).unwrap();
}

#[test]
fn a_message_of_the_mailbox_and_a_result_do_not_mix() {
    let p = parent(replies(2), json!({"session_messaging": true}));
    let other = chat::make(&p.t.app, Default::default()).unwrap();
    p.brings("บางนาลด 14%", 100);
    let inbox = chat::folder(&p.t.app, &p.chat).unwrap().join("inbox");
    let mail = json!({"depth": 1, "chat_id": p.chat, "request_id": "r1", "text": "รายงานหน่อย",
        "status": "queued", "source": other, "sent": 1});
    std::fs::write(inbox.join("r1"), mail.to_string()).unwrap();
    run(async {
        waja_core::kernel::start(&p.t.app).await.unwrap();
        for _ in 0..100 {
            let mail = std::fs::read_to_string(inbox.join("r1")).unwrap();
            if mail.contains("completed") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        chat::end(&p.t.app).unwrap();
    });
    assert!(p.asked(0).to_string().contains("รายงานหน่อย"));
    assert_eq!(
        (p.got(0).len(), p.waits().len()),
        (0, 1),
        "it is not for the other chat"
    );
    p.says("ได้ความว่าไง");
    assert_eq!(p.got(1).len(), 1);
    assert!(inbox.join("r1").is_file());
}

#[test]
fn results_that_are_too_many_for_one_message_come_with_the_next() {
    let p = parent(replies(2), json!({}));
    let mut second = p.outcome(&"ข".repeat(8 * 1024), 101);
    let thread = NewThread {
        of: Of::Chat(&p.chat, 0),
        agent: "designer",
        title: "ภาพ",
    };
    second.thread = files::new_thread(&p.t.app, &thread).unwrap();
    p.brings(&"ก".repeat(64 * 1024), 100);
    results::bring(&p.t.app, &p.chat, &second).unwrap();
    p.says("หนึ่ง");
    let first = p.got(0);
    assert_eq!(first.len(), 1);
    assert!(first[0]["text"].as_str().unwrap().ends_with(files::CUT));
    p.says("สอง");
    assert_eq!(p.got(1)[0]["text"], second.text.as_str());
}

#[test]
fn a_chat_that_is_gone_gets_no_result_and_no_folder() {
    let p = parent(vec![], json!({}));
    let folder = chat::folder(&p.t.app, &p.chat).unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(results::bring(&p.t.app, &p.chat, &p.outcome("x", 1)).is_err());
    assert!(!folder.exists());
}

#[test]
fn a_file_that_is_no_result_is_passed_over_and_stays() {
    let p = parent(vec![], json!({}));
    p.brings("หนึ่ง", 100);
    let file = chat::folder(&p.t.app, &p.chat)
        .unwrap()
        .join("inbox/threads")
        .join(format!("{}.json", p.thread));
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    let good: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let mut newer = good.clone();
    newer["v"] = 2.into();
    let mut of_another = good.clone();
    of_another["thread"] = p.chat.as_str().into();
    for odd in ["{".to_string(), newer.to_string(), of_another.to_string()] {
        std::fs::write(&file, &odd).unwrap();
        assert!(p.waits().is_empty(), "{odd}");
        let _ = results::taken(&p.t.app, &p.chat, &p.thread, 100);
        assert!(file.is_file(), "{odd}");
    }
    assert!(results::bring(&p.t.app, "../x", &p.outcome("x", 1)).is_err());
}

/// The card shows it, also once the result was read.
#[test]
fn a_thread_keeps_how_it_stands() {
    let p = parent(vec![chat_text("ลด 14%"), chat_text("ลด 15%")], json!({}));
    p.t.app.state::<Wire>().keeper.set(true);
    chat::load(&p.t.app, &p.thread, false).unwrap();
    assert_eq!(p.stands(), ("open".into(), None));
    let turn = RoomTurn {
        id: 1,
        cause: RoomCause::Thread,
        text: "ตรวจยอด".into(),
        from: None,
        request: "ตรวจยอด".into(),
        quote: None,
        about: vec![],
        upto: 0,
    };
    front(&p.t, async |wire| {
        wire.say(&ToWaja::Room(turn));
        wire.ends(1).await;
        assert_eq!(p.stands(), ("done".into(), Some("ลด 14%".into())));
        let message = |id: u64| ToWaja::Message {
            id,
            text: "ดูอีกที".into(),
            hints: vec![],
            compose: Compose::default(),
        };
        wire.say(&message(1));
        wire.ends(2).await;
        assert_eq!(p.stands(), ("done".into(), Some("ลด 15%".into())));
        // nobody answers any more
        wire.say(&message(2));
        wire.ends(3).await;
        let (state, says) = p.stands();
        assert_eq!(state, "failed");
        assert_ne!(says.as_deref(), Some("ลด 15%"));
    });
}
