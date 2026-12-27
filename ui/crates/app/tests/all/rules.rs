//! The permission rules of the user in the settings and on the card of a question.

use waja_app::language::Language;
use waja_app::port::Call;
use waja_app::shell::{Action, Effect, Event, Page, Shell, Unread};
use waja_app::words;
use waja_protocol::{PermissionMode, Permissions};

use crate::drive::{SETUP, WAJA, call};
use crate::window::{WIDE, Window};

const NARROW: (f32, f32) = (360., 780.);
/// A file of each kind that an app is told of, with all that can be said of one.
const RULES: &str = r#"{"permissions":[
    {"file":"~/.waja/config.json","kind":"own","grants":true,
     "rules":[{"effect":"deny","rule":"Read(.env)"},{"effect":"allow","rule":"Bash(npm run *)"}],
     "skipped":[{"rule":"TodoWrite","why":"Waja has no tool TodoWrite"},{"rule":"Bash(x","why":"a bracket does not end"}]},
    {"file":"~/Waja/.waja/config.json","kind":"project","grants":false,
     "rules":[{"effect":"allow","rule":"Edit(src/**)"}]},
    {"file":"~/.claude/settings.json","kind":"claude","grants":false,
     "rules":[{"effect":"ask","rule":"Bash(git push *)"}]},
    {"file":"/Library/Application Support/ClaudeCode/managed-settings.json","kind":"managed","grants":false,
     "rules":[],"broken":"line 3, column 5"}]}"#;
const NONE: &str = r#"{"permissions":[{"file":"~/.waja/config.json","kind":"own","grants":true,"rules":[]}]}"#;

/// Opens the permissions in the settings. Gives the number of the question for the rules.
fn asks(w: &mut Window, size: (f32, f32)) -> u64 {
    w.did();
    if size.0 < 720. {
        w.rt.click("settings-menu");
        w.settle();
    }
    w.rt.click("settings-permissions");
    w.settle();
    call(&w.did(), "query permissions")
}

fn page(size: (f32, f32)) -> Window {
    let mut w = Window::with(size, SETUP, vec![]);
    w.act(Action::Page(Page::Setup));
    w.settle();
    w
}

fn told(size: (f32, f32), rules: &str) -> Window {
    let mut w = page(size);
    let call = asks(&mut w, size);
    w.answer(call, Ok(rules));
    w.settle();
    w
}

#[test]
fn the_settings_tell_the_rules_of_each_file() {
    let mut w = told(WIDE, RULES);
    for says in [
        "~/.waja/config.json",
        "Read(.env)",
        "ห้าม",
        "Bash(npm run *)",
        "อนุญาต",
        "Bash(git push *)",
        "ถามก่อน",
        "/Library/Application Support/ClaudeCode/managed-settings.json",
        // what is not used, and why
        "TodoWrite",
        "Waja ไม่มีเครื่องมือ TodoWrite",
        "วงเล็บไม่ปิด",
        // a project that is not trusted
        "กฎที่อนุญาตยังไม่มีผล จนกว่าคุณจะเชื่อถือโปรเจกต์นี้",
        // one that cannot be read
        "อ่านไฟล์นี้ไม่ได้ (บรรทัด 3 คอลัมน์ 5) Waja จึงถามก่อนทุกขั้นตอนจนกว่าจะแก้",
    ] {
        assert!(w.says_it(says), "{says}: {:?}", w.texts());
    }
    assert!(w.did().is_empty(), "nothing is asked twice by itself");
    w.button("อ่านใหม่");
    let again = call(&w.did(), "query permissions");
    assert!(w.is_off("อ่านใหม่") && w.says_it("Read(.env)"));
    // what was told stays when it cannot be told anew
    w.answer(again, Err("waja did not answer"));
    w.settle();
    assert!(w.says_it("waja did not answer") && w.says_it("Read(.env)"));
    assert!(!w.is_off("อ่านใหม่") && w.did().is_empty());
}

#[test]
fn without_a_rule_the_settings_tell_where_to_write_one() {
    let w = told(WIDE, NONE);
    assert!(
        w.says_it("ยังไม่มีกฎ") && w.says_it("~/.waja/config.json"),
        "{:?}",
        w.texts()
    );
    // the file is where waja says it is
    let w = told(WIDE, &NONE.replace("~/.waja/", "/Volumes/work/waja/"));
    assert!(w.says_it("/Volumes/work/waja/config.json") && !w.says_it("~/.waja/config.json"));
}

#[test]
fn the_rules_of_the_app_are_told_too() {
    let mut w = Window::with(WIDE, SETUP, vec![]);
    let own = serde_json::json!({"permissions": {"deny": ["Bash(rm *)", "Bash(git push *"]}});
    let mut settings = w.rt.state.shell.settings().clone();
    settings.permissions = Permissions::read(&own);
    let sent = settings.permissions.clone();
    w.rt.update(|s, _| s.shell = Shell::new(settings, WAJA.into()));
    w.on(Event::Started);
    let effects = w.did();
    w.answer(call(&effects, "query setup"), Ok(SETUP));
    w.act(Action::Page(Page::Setup));
    w.settle();
    w.did();
    w.rt.click("settings-permissions");
    w.settle();
    let effects = w.did();
    let is_sent =
        |effect: &Effect| matches!(effect, Effect::Call { what: Call::Rules { sent: with }, .. } if *with == sent);
    assert!(
        effects.iter().any(is_sent),
        "waja is asked about the rules of the app too"
    );
    let app = r#"{"kind":"app","grants":true,"rules":[{"effect":"deny","rule":"Bash(rm *)"}],
        "skipped":[{"rule":"Bash(git push *","why":"a bracket does not end"}]}"#;
    let told = NONE.replacen('[', &format!("[{app},"), 1);
    w.answer(call(&effects, "query permissions"), Ok(&told));
    w.settle();
    for says in ["การตั้งค่าของแอป", "Bash(rm *)", "Bash(git push *", "วงเล็บไม่ปิด"]
    {
        assert!(w.says_it(says), "{says}: {:?}", w.texts());
    }
}

#[test]
fn settings_that_were_not_read_are_told_until_they_are_mended() {
    for (stays, thai, english) in [
        (false, "กฎในนั้นอาจไม่มีผล", "rules among them may not hold"),
        (true, "จะไม่จำสิ่งที่คุณตั้ง", "Nothing you set now is kept"),
    ] {
        let mut w = Window::with(WIDE, SETUP, vec![]);
        let settings = w.rt.state.shell.settings().clone();
        let file = "/home/me/Library/a\u{202e}/settings-unread.json".into();
        w.rt.update(|s, _| s.shell = Shell::new(settings, WAJA.into()).with_unread(Some(Unread { file, stays })));
        w.on(Event::Started);
        let effects = w.did();
        w.answer(call(&effects, "query setup"), Ok(SETUP));
        w.settle();
        assert!(w.says_it("อ่านการตั้งค่าของแอปได้ไม่ครบ"), "{:?}", w.texts());
        w.act(Action::Page(Page::Setup));
        w.settle();
        w.rt.click("settings-permissions");
        w.settle();
        assert!(w.says_it(thai) && w.says_it("settings-unread.json"), "{:?}", w.texts());
        assert!(!w.texts().concat().contains('\u{202e}'));
        w.act(Action::SetLanguage(Language::English));
        w.settle();
        assert!(w.says_it(english), "{:?}", w.texts());
    }
}

#[test]
fn a_failure_of_the_first_question_is_told_and_can_be_tried_again() {
    let mut w = page(WIDE);
    let first = asks(&mut w, WIDE);
    w.answer(first, Err("waja did not answer"));
    w.settle();
    assert!(w.says_it("waja did not answer") && !w.says_it("ยังไม่มีกฎ"));
    assert!(w.did().is_empty(), "it is not asked for ever");
    w.button("อ่านใหม่");
    call(&w.did(), "query permissions");
}

#[test]
fn the_rules_of_another_folder_are_asked_for_anew() {
    let mut w = told(WIDE, RULES);
    let path = "/home/me/other".to_string();
    w.act(Action::SetFolder { path: path.clone() });
    w.on(Event::FolderMade { path, result: Ok(()) });
    w.settle();
    let call = asks(&mut w, WIDE);
    assert!(!w.says_it("Read(.env)"), "they are not those of this folder");
    w.answer(call, Ok(NONE));
    w.settle();
    assert!(w.says_it("ยังไม่มีกฎ") && w.did().is_empty());
}

#[test]
fn a_file_with_very_many_rules_shows_the_first_and_counts_the_others() {
    let rules: Vec<String> = (0..500)
        .map(|n| format!(r#"{{"effect":"deny","rule":"Bash(tool-{n} *)"}}"#))
        .collect();
    let rules = format!(
        r#"{{"permissions":[{{"file":"~/.waja/config.json","kind":"own","grants":true,"rules":[{}]}}]}}"#,
        rules.join(",")
    );
    let w = told(WIDE, &rules);
    assert!(w.says_it("Bash(tool-0 *)") && !w.says_it("Bash(tool-499 *)"));
    assert!(w.says_it("และอีก 400 ข้อในไฟล์"), "{:?}", w.texts());
}

#[test]
fn what_a_file_says_cannot_deceive_the_eye() {
    let rules = r#"{"permissions":[{"file":"~/a\u202eb.json","kind":"claude","grants":false,"rules":[{"effect":"deny","rule":"Bash(\u200brm *)"}]}]}"#;
    let w = told(WIDE, rules);
    let texts = w.texts().concat();
    assert!(!texts.contains(['\u{202e}', '\u{200b}']), "{texts:?}");
}

/// All that `waja` says of a rule or a file, as in `gate/rules` of `waja-ext`.
#[test]
fn what_is_wrong_is_told_in_the_language_of_the_user() {
    for why in [
        "a bracket does not end",
        "it does not begin with the name of a tool",
        "nothing stands in its brackets",
        "a pattern for tools cannot allow",
        "Waja has no tool TodoWrite",
        "a pattern for tools cannot allow without the name of one app",
        "Waja takes no exceptions with !",
        "a rule for the tools of an app takes no brackets",
        "Waja has no rules for a single value of a call",
        "a path is allowed with Edit(src/**)",
        "a site is written WebFetch(domain:example.com)",
        "WebSearch takes no brackets",
        "its domain is none",
        "its path steps back",
        "its path is no pattern",
        "it names no path",
        "a [ in its path does not end",
        "its path has a class like [:alpha:]",
        "Waja does not know such a rule",
        "it holds something that is no text",
        "deny holds something that is no text",
        "it is no list",
        "ask is no list",
        "it is no file",
        "it is larger than 1 MB",
        "it is a link that leads nowhere",
        "it cannot be opened",
        "it is no JSON object",
        "permissions is no object",
        "line 3, column 5",
    ] {
        assert_ne!(Language::Thai.rule_fault(why), why);
        assert_eq!(Language::English.rule_fault(why), why);
    }
    assert_eq!(Language::Thai.rule_fault("ask is no list"), "ask ไม่ใช่รายการ");
    // what a later version says is told as it is
    assert_eq!(Language::Thai.rule_fault("something new"), "something new");
}

#[test]
fn the_rules_fit_both_languages_and_a_narrow_window() {
    for (size, language) in [
        (NARROW, Language::Thai),
        (NARROW, Language::English),
        (WIDE, Language::English),
    ] {
        for rules in [RULES, NONE] {
            let mut w = told(size, rules);
            w.act(Action::SetLanguage(language));
            w.settle();
            let too_wide = w.rt.overflow_warnings();
            assert!(too_wide.is_empty(), "{size:?} {language:?} {too_wide:?}");
            let options = rune::A11yAuditOptions::all().min_target_size(20.).allow_key("input");
            let issues = w.rt.a11y_audit_with(&options);
            assert!(issues.is_empty(), "{size:?} {language:?} {issues:?}");
            if language == Language::English {
                let thai = |text: &String| text.chars().any(|c| ('\u{e00}'..='\u{e7f}').contains(&c));
                let left: Vec<String> = w
                    .texts()
                    .into_iter()
                    .filter(thai)
                    .filter(|text| text != "ไทย")
                    .collect();
                assert!(left.is_empty(), "{left:?}");
            }
        }
    }
}

#[test]
fn full_access_says_that_rules_still_hold() {
    let mut w = told(WIDE, NONE);
    w.button("Auto");
    assert!(w.says_it("เว้นแต่กฎของคุณห้ามหรือให้ถาม"), "{:?}", w.texts());
    w.act(Action::SetLanguage(Language::English));
    w.settle();
    assert!(w.says_it("unless your rules deny it or ask first"));
}

/// The card of a question that a rule has asked.
fn card(rule: &str, reason: &str) -> Window {
    let (mut w, slot) = Window::working();
    w.act(Action::SetPermission(PermissionMode::Manual));
    w.says(
        slot,
        &format!(
            r#"{{"step":{{"id":4,"state":"running","tool":"terminal","text":"git push"}}}}
            {{"ask":{{"id":4,"step":4,"tool":"terminal","args":{{"command":"git push"{rule}}},"cwd":"/home/me/Waja","reason":"{reason}"}}}}"#
        ),
    );
    w.settle();
    w
}

#[test]
fn a_question_names_the_rule_that_has_it_asked() {
    let rule = r#","rule":{"from":"~/.claude/settings.json","text":"Bash(git push *)"}"#;
    let mut w = card(rule, "review");
    assert!(
        w.says_it("ตามกฎ Bash(git push *) ใน ~/.claude/settings.json"),
        "{:?}",
        w.texts()
    );
    assert!(w.has_button(words::ALLOW_ONCE) && !w.has_button(words::ALLOW_OTHERS));
    w.act(Action::SetLanguage(Language::English));
    w.settle();
    assert!(w.says_it("By the rule Bash(git push *) in ~/.claude/settings.json"));
    // the same question without one
    let mut w = card("", "change");
    assert!(!w.says_it("ตามกฎ") && w.has_button(words::ALLOW_OTHERS));
    w.act(Action::SetLanguage(Language::English));
    w.settle();
    assert!(!w.says_it("By the rule") && w.says_it("May make changes"));
}
