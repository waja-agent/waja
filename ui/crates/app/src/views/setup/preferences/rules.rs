//! The permission rules of the user: which files they come from, what each says, and what of it is not used.
//! They are only shown here. The user writes them in the files.

use rune::{El, Tx, col, row, text};
use waja_protocol::{PermissionEffect as Effect, RuleFile, RuleKind};

use super::{Draw, Screen, tr};
use crate::card::{short, tilde};
use crate::look::{self, Ground};
use crate::shell::{Action, Page};
use crate::views::parts::{self, Kind, icons, lines, small, strong};

/// The most rules of a file that are shown.
const MOST: usize = 100;

impl Screen {
    /// Asks for the rules when they have come into view and nothing is known of them.
    pub(in crate::views) fn asks_for_rules(&mut self, tx: &mut Tx) {
        let shell = &self.shell;
        let sees = shell.page() == Page::Setup && !shell.leads() && self.set_up.nav.current == super::Permissions;
        let knows = shell.rules().is_some() || shell.reads_rules() || shell.no_rules().is_some();
        if sees && !knows {
            self.act(Action::ReadRules, tx);
        }
    }
}

impl Draw<'_> {
    pub(super) fn rules(&self) -> El {
        let (s, on) = (self.s, self.on);
        let reads = s.shell.reads_rules();
        let again = parts::button(on, Kind::Plain, tr(on, "Refresh", "อ่านใหม่"))
            .low()
            .icon(&icons::AGAIN)
            .off(reads)
            .on_press(|s: &mut Screen, tx: &mut Tx| s.act(Action::ReadRules, tx))
            .build()
            .key("read-rules");
        let head = row()
            .w_full()
            .min_h(28.)
            .gap(12.)
            .items_center()
            .child(
                text(tr(on, "Rules from files", "กฎจากไฟล์"))
                    .font(look::strong(look::TEXT))
                    .color(on.ink)
                    .role("heading")
                    .grow(1.)
                    .w(0.),
            )
            .children(reads.then(|| small(tr(on, "Reading…", "กำลังอ่าน"), on.mute)))
            .child(again);
        let failed = s.shell.no_rules();
        let blocks = match s.shell.rules() {
            Some(files) => files.iter().enumerate().map(|(n, file)| self.file(n, file)).collect(),
            None => vec![],
        };
        let folder = tilde(&s.shell.settings().folder, &s.home);
        col()
            .key("rules")
            .w_full()
            .gap(14.)
            .child(
                col()
                    .w_full()
                    .gap(2.)
                    .child(head)
                    .child(lines(on.lang.rules_in(&parts::honest(&folder)), on.mute).wrap_anywhere()),
            )
            .children(s.shell.unread().map(|unread| {
                let file = parts::honest(&tilde(&unread.file, &s.home));
                parts::why(on, "note-unread", &on.lang.unread(&file, unread.stays), 0.)
            }))
            .children(failed.map(|why| parts::why(on, "note-rules", on.lang.text(why), 0.)))
            .children((!blocks.is_empty()).then(|| self.group("", blocks)))
    }

    fn file(&self, n: usize, file: &RuleFile) -> El {
        let on = self.on;
        let name = file.file.as_deref();
        let name = name.unwrap_or(tr(on, "The settings of the app", "การตั้งค่าของแอป"));
        let whose = small(whose(on, file.kind), on.mute);
        let path = path(on, format!("rules-{n}"), name);
        let head = if self.narrow {
            col().child(path).child(whose)
        } else {
            row().gap(12.).child(path.w(0.).grow(1.)).child(whose)
        };
        let shown = file.rules.iter().take(MOST).enumerate();
        let shown = shown.map(|(m, (effect, rule))| {
            row()
                .key(format!("rule-{m}"))
                .w_full()
                .gap(12.)
                .child(small(effect_name(on, *effect), on.mute).w(64.))
                .child(says(on, format!("rule-{n}-{m}"), rule).w(0.).grow(1.))
        });
        let skipped = file.skipped.iter().take(MOST).enumerate().map(|(m, skipped)| {
            let why = on.lang.rule_fault(&short(&skipped.why));
            col()
                .key(format!("skipped-{m}"))
                .w_full()
                .child(says(on, format!("skipped-{n}-{m}"), &skipped.rule))
                .child(parts::told(on, format!("fault-{n}-{m}"), &why, false).color(on.mute))
        });
        let more = |all: usize| {
            all.checked_sub(MOST)
                .filter(|more| *more > 0)
                .map(|more| small(on.lang.more_rules(more), on.mute))
        };
        let list = |key: &str| col().key(key.to_owned()).w_full().gap(4.);
        col()
            .key(format!("file-{n}"))
            .role("group")
            .label(parts::honest(name))
            .w_full()
            .py(16.)
            .gap(10.)
            .child(head.w_full())
            .children(note(on, file).map(|note| lines(note, on.mute)))
            .children(says_nothing(file).then(|| {
                let none = tr(
                    on,
                    "No rules yet. Write your own in this file.",
                    "ยังไม่มีกฎ เขียนกฎของคุณได้ในไฟล์นี้",
                );
                lines(none, on.mute)
            }))
            .children(
                file.broken
                    .as_ref()
                    .map(|why| lines(parts::honest(&on.lang.broken_rules(&short(why))), on.bad).wrap_anywhere()),
            )
            .children((!file.rules.is_empty()).then(|| list("rules").children(shown).children(more(file.rules.len()))))
            .children((!file.skipped.is_empty()).then(|| {
                list("skipped")
                    .child(strong(tr(on, "Not used", "ข้อที่ไม่ได้ใช้"), on.ink))
                    .children(skipped)
                    .children(more(file.skipped.len()))
            }))
    }
}

/// The name of a file, which can be selected and copied.
fn path(on: &Ground, key: String, path: &str) -> El {
    parts::told(on, key, path, false).font(look::strong(look::TEXT))
}

/// A rule in the letters of code, as honest as a command.
fn says(on: &Ground, key: String, rule: &str) -> El {
    parts::told(on, key, &short(rule), true)
}

/// The file for the rules of the user is told also when there are none in it.
fn says_nothing(file: &RuleFile) -> bool {
    file.rules.is_empty() && file.skipped.is_empty() && file.broken.is_none()
}

fn effect_name(on: &Ground, effect: Effect) -> &'static str {
    match effect {
        Effect::Deny => tr(on, "Deny", "ห้าม"),
        Effect::Ask => tr(on, "Ask first", "ถามก่อน"),
        Effect::Allow => tr(on, "Allow", "อนุญาต"),
    }
}

fn whose(on: &Ground, kind: RuleKind) -> &'static str {
    match kind {
        RuleKind::Own => tr(on, "Yours", "ของคุณ"),
        RuleKind::Project => tr(on, "Project", "โปรเจกต์"),
        RuleKind::Claude => "Claude Code",
        RuleKind::Managed => tr(on, "Your organization", "องค์กรของคุณ"),
        RuleKind::App | RuleKind::Parent | RuleKind::Unknown => "",
    }
}

/// What of the file does not count.
fn note(on: &Ground, file: &RuleFile) -> Option<&'static str> {
    match file.kind {
        RuleKind::Claude | RuleKind::Managed => Some(tr(
            on,
            "Waja uses only what this file denies or asks for.",
            "Waja ใช้เฉพาะกฎที่ห้ามหรือให้ถามจากไฟล์นี้",
        )),
        RuleKind::Project if !file.grants && file.rules.iter().any(|(effect, _)| *effect == Effect::Allow) => Some(tr(
            on,
            "What it allows does not count until you trust this project.",
            "กฎที่อนุญาตยังไม่มีผล จนกว่าคุณจะเชื่อถือโปรเจกต์นี้",
        )),
        _ => None,
    }
}
