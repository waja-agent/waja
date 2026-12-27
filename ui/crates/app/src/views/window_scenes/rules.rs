//! The pictures of the permission rules in the settings, and of a question that one of them asks. All are made up.

use super::{Action, Done, FOLDER, MODELS, Page, Screen, play, set_up};
use crate::shell::{Shell, Unread};

/// The settings with the permissions in view, and what was told of the rules.
fn told(s: &mut Screen, files: &str) {
    let mut p = set_up(s, Done::Folder, Some(Ok(MODELS)));
    p.act(Action::Page(Page::Setup));
    p.s.set_up.nav.permissions();
    let asks = p.act(Action::ReadRules);
    p.answer(&asks, "permissions", &format!(r#"{{"permissions":[{files}]}}"#));
}

pub fn rules(s: &mut Screen) {
    told(
        s,
        r#"{"file":"~/.waja/config.json","kind":"own","grants":true,
"rules":[{"effect":"deny","rule":"Read(.env)"},{"effect":"ask","rule":"Bash(npm publish *)"},{"effect":"allow","rule":"Bash(npm run *)"}],
"skipped":[{"rule":"TodoWrite","why":"Waja has no tool TodoWrite"}]},
{"file":"~/Waja/.waja/config.json","kind":"project","grants":false,"rules":[{"effect":"allow","rule":"Edit(src/**)"}]},
{"file":"~/.claude/settings.json","kind":"claude","grants":false,
"rules":[{"effect":"deny","rule":"Bash(rm -rf *)"},{"effect":"ask","rule":"Bash(git push *)"}]}"#,
    );
}

pub fn none(s: &mut Screen) {
    told(
        s,
        r#"{"file":"~/.waja/config.json","kind":"own","grants":true,"rules":[]}"#,
    );
}

/// The settings of the app were not read, and stand beside now.
pub fn unread(s: &mut Screen) {
    none(s);
    set_unread(s);
}

/// The same in the list of chats.
pub fn unread_chats(s: &mut Screen) {
    play(s);
    set_unread(s);
}

fn set_unread(s: &mut Screen) {
    let file = "/Users/me/Library/Application Support/Waja/settings-unread.json".into();
    let empty = Shell::new(s.shell.settings().clone(), String::new());
    let shell = std::mem::replace(&mut s.shell, empty);
    s.shell = shell.with_unread(Some(Unread { file, stays: false }));
}

pub fn broken(s: &mut Screen) {
    told(
        s,
        r#"{"file":"~/.waja/config.json","kind":"own","grants":true,"rules":[{"effect":"ask","rule":"Bash(git push *)"}]},
{"file":"~/.claude/settings.json","kind":"claude","grants":false,"rules":[],"broken":"line 3, column 5"}"#,
    );
}

/// A question that a rule asks, also under Full access.
pub fn asks(s: &mut Screen) {
    let mut p = play(s);
    p.turn("ส่งงานขึ้น GitHub ให้หน่อย");
    p.says(&format!(
        r#"{{"step":{{"id":9,"state":"running","tool":"terminal","text":"git push origin main"}}}}
{{"ask":{{"id":9,"step":9,"tool":"terminal","args":{{"command":"git push origin main","rule":{{"from":"~/.claude/settings.json","text":"Bash(git push *)"}}}},"cwd":"{FOLDER}","reason":"review"}}}}"#
    ));
}
