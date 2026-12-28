//! Rules of which the last match wins: `{"action": "shell", "resource": "git *", "effect": "ask"}`, as opencode has
//! them. That holds within one file. What the file says then is weighed against the others.

use std::path::{Path, PathBuf};

use reqwest::Url;
use waja_protocol::{ActionRule, PermissionEffect as Effect};

use super::super::{own, shell};
use super::text::{at, like, runs};
use super::{Anchors, Deed, clean, host, paths};

/// The rules of one file, in their order.
#[derive(Clone, Debug)]
pub(crate) struct Ordered {
    pub(super) rules: Vec<ActionRule>,
    at: Anchors,
    /// Whether commands are left to `gate::shell`, which holds to those of the app.
    pub(super) without_shell: bool,
}

/// What a rule is compared with: its action, and any of the texts that tell what it is about.
struct Thing<'a> {
    action: &'a str,
    texts: Vec<String>,
}

/// The ways to write the address of a page.
struct Address {
    host: Option<String>,
    /// As it was given, with its letters as they are or as numbers.
    given: Vec<String>,
    /// As a server may read it: with each letter as it is, and without steps up and doubled `/`.
    read: String,
}

impl Address {
    fn new(url: &str) -> Address {
        let host = host(url);
        let Ok(mut page) = Url::parse(url) else {
            return Address {
                host,
                given: vec![url.to_owned()],
                read: url.to_owned(),
            };
        };
        // the place on a page makes no other page of it, nor does a dot behind the host
        page.set_fragment(None);
        let plain = page.host_str().map(|host| host.trim_end_matches('.').to_owned());
        if let Some(plain) = plain.filter(|plain| !plain.is_empty()) {
            let _ = page.set_host(Some(&plain)); // it was one with the dot, so it is one without
        }
        let whole = |page: &Url| {
            let query = page.query().map(|query| format!("?{query}")).unwrap_or_default();
            let origin = page.origin().ascii_serialization();
            format!("{origin}{}{query}", decoded(page.path()))
        };
        let given = vec![page.to_string(), whole(&page)];
        let steps: Vec<String> = decoded(page.path())
            .split(['/', '\\'])
            .filter(|step| !step.is_empty())
            .map(str::to_owned)
            .collect();
        let end = if page.path().ends_with('/') && !steps.is_empty() {
            "/"
        } else {
            ""
        };
        page.set_path(&format!("/{}{end}", steps.join("/")));
        Address {
            host,
            given,
            read: whole(&page),
        }
    }

    /// Whether a rule is about it. What is allowed has to be so however it is read, and for anything else one
    /// way is enough.
    fn is_of(&self, rule: &ActionRule) -> bool {
        let written = [Some(rule.resource.clone()), with_plain_host(&rule.resource)];
        let fits = |text: &String| written.iter().flatten().any(|resource| alike(rule, resource, text));
        let (given, read) = (self.given.iter().any(fits), fits(&self.read));
        let page = match rule.effect {
            Effect::Allow => given && read,
            _ => given || read,
        };
        page || self.host.iter().any(fits)
    }
}

/// A path with its letters in place of their numbers.
fn decoded(path: &str) -> String {
    let mut bytes = Vec::with_capacity(path.len());
    let mut rest = path.as_bytes();
    while let [first, after @ ..] = rest {
        let number = after.get(..2).filter(|_| *first == b'%');
        let number = number.and_then(|digits| std::str::from_utf8(digits).ok());
        let letter = number.and_then(|digits| u8::from_str_radix(digits, 16).ok());
        bytes.push(letter.unwrap_or(*first));
        rest = if letter.is_some() { &after[2..] } else { after };
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// What a rule says of an address with its host as an address has it, where that is in other letters than ASCII.
fn with_plain_host(resource: &str) -> Option<String> {
    let start = resource.find("://").map_or(0, |at| at + 3);
    let end = resource[start..].find('/').map_or(resource.len(), |at| start + at);
    let names = &resource[start..end];
    let plain = |name: &str| match name.is_ascii() {
        true => Some(name.to_owned()),
        false => host(&format!("http://{name}")),
    };
    let names: Option<Vec<String>> = (!names.is_ascii()).then(|| names.split('.').map(plain).collect())?;
    Some(format!(
        "{}{}{}",
        &resource[..start],
        names?.join("."),
        &resource[end..]
    ))
}

impl Ordered {
    pub fn new(rules: Vec<ActionRule>, at: &Anchors, without_shell: bool) -> Ordered {
        Ordered {
            rules,
            at: at.clone(),
            without_shell,
        }
    }

    /// Whether one of them asks or denies.
    pub fn is_strict(&self) -> bool {
        self.rules.iter().any(|rule| rule.effect != Effect::Allow)
    }

    /// What it says to a call and which rule that is: the strictest of what it says to its parts. `Allow` only
    /// when each part is allowed, and never for a command, see [`Ordered::allows_command`].
    pub fn says(&self, deed: &Deed) -> Option<(Effect, &ActionRule)> {
        let one = |action: &str, text: String| {
            vec![self.last(&Thing {
                action,
                texts: vec![text],
            })]
        };
        let found: Vec<Option<&ActionRule>> = match deed {
            Deed::Command(command) => {
                let shell = command.parts().pieces.iter().filter(|_| !self.without_shell);
                let mut found: Vec<_> = shell.map(|piece| self.of_command(piece)).collect();
                // a rule for everything has had its say on the command
                for (action, changed) in [("read", false), ("edit", true)] {
                    if self.rules.iter().any(|rule| about_files_alone(rule, action)) {
                        let named = command.named(changed);
                        found.extend(named.files.iter().map(|file| self.of_file(&file.path, action, true)));
                        found.extend(named.whole.iter().map(|folder| self.of_folder(folder, action)));
                        if named.lost {
                            found.push(self.strictest(action, true));
                        }
                    }
                }
                found.retain(|rule| rule.is_some_and(|rule| rule.effect != Effect::Allow));
                found
            }
            Deed::Files { writes, named, .. } => {
                let action = if *writes { "edit" } else { "read" };
                named.iter().map(|file| self.of_file(file, action, false)).collect()
            }
            Deed::Url(url) => {
                let address = Address::new(url);
                let about = |rule: &&ActionRule| alike(rule, &rule.action, "webfetch") && address.is_of(rule);
                vec![self.rules.iter().rev().find(about)]
            }
            Deed::Search(query) => one("websearch", (*query).to_owned()),
            Deed::App { server, tool } => {
                let tool = tool.unwrap_or_default();
                one(&format!("{}_{}", clean(server), clean(tool)), tool.to_owned())
            }
            Deed::Skill(name) => one("skill", (*name).to_owned()),
            Deed::Agents(agents) => {
                let each = agents.iter().map(|names| {
                    self.last(&Thing {
                        action: "subagent",
                        texts: names.clone(),
                    })
                });
                each.collect()
            }
            Deed::Other(tool) => one(tool, String::new()),
        };
        for effect in [Effect::Deny, Effect::Ask] {
            if let Some(rule) = found.iter().flatten().find(|rule| rule.effect == effect) {
                return Some((effect, *rule));
            }
        }
        let all = found.iter().all(Option::is_some);
        found
            .first()
            .copied()
            .flatten()
            .filter(|_| all)
            .map(|rule| (Effect::Allow, rule))
    }

    /// Whether one plain command is allowed.
    pub fn allows_command(&self, command: &str) -> bool {
        !self.without_shell
            && self
                .of_command(command)
                .is_some_and(|rule| rule.effect == Effect::Allow)
    }

    fn of_command(&self, command: &str) -> Option<&ActionRule> {
        let about = |rule: &&ActionRule| {
            let is = match rule.effect {
                Effect::Allow => shell::matches(&rule.resource, command),
                _ => runs(&rule.resource, command, shell::matches),
            };
            is && like(&rule.action, "shell", true)
        };
        self.rules.iter().rev().find(about)
    }

    /// The strictest rule for files, with `alone` without those that are for commands too.
    fn strictest(&self, action: &str, alone: bool) -> Option<&ActionRule> {
        self.first(|rule| about_files_alone(rule, action) || !alone && like(&rule.action, action, true))
    }

    /// The last rule that denies and is so, or else the last that asks.
    fn first(&self, is: impl Fn(&ActionRule) -> bool) -> Option<&ActionRule> {
        let of = |effect: Effect| self.rules.iter().rev().find(|rule| rule.effect == effect && is(rule));
        of(Effect::Deny).or_else(|| of(Effect::Ask))
    }

    /// What it says to all that is in a folder: by the folder itself, and by a rule for something below it.
    fn of_folder(&self, folder: &Path, action: &str) -> Option<&ActionRule> {
        let lower = |path: &Path| PathBuf::from(path.to_string_lossy().to_lowercase());
        let folders = [Some(paths::straight(folder)), shell::resolve(folder)];
        let folders: Vec<PathBuf> = folders.iter().flatten().map(|folder| lower(folder)).collect();
        let below = |rule: &ActionRule| {
            let resource = rule.resource.split(['*', '?']).next().unwrap_or_default();
            let each = self.at.work.iter().map(|work| at(work, resource, &self.at.home));
            let mut each = each.flat_map(|path| [shell::resolve(&path), Some(path)]).flatten();
            !resource.is_empty() && each.any(|path| folders.iter().any(|folder| lower(&path).starts_with(folder)))
        };
        let itself = self.of_file(folder, action, true);
        let denied = itself.filter(|rule| rule.effect == Effect::Deny);
        denied
            .or_else(|| self.first(|rule| about_files_alone(rule, action) && below(rule)))
            .or(itself)
    }

    /// What it says to a file, by its name and by where it leads: the stricter of both, and nothing where only one
    /// of them is allowed. `alone` leaves out the rules for commands too.
    pub fn of_file(&self, file: &Path, action: &str, alone: bool) -> Option<&ActionRule> {
        if own::by_number(file) {
            return self.strictest(action, alone); // its name tells nothing
        }
        let letters = self.rules.iter().flat_map(|rule| rule.resource.split('/'));
        let letters: Vec<&str> = letters.filter(|name| !name.is_ascii()).collect();
        let last = |path: &Path| {
            let mut texts = self.names(path);
            for other in [paths::without_data(path), paths::respelled(path, &letters)]
                .into_iter()
                .flatten()
            {
                texts.extend(self.names(&other));
            }
            for twin in paths::twins(&self.at.twins, path) {
                texts.extend(self.names(&twin));
            }
            let about = |rule: &&ActionRule| {
                (!alone || about_files_alone(rule, action)) && like(&rule.action, action, true) && fits(rule, &texts)
            };
            self.rules.iter().rev().find(about)
        };
        let named = last(&paths::straight(file));
        let leads = shell::resolve(file).map_or(named, |real| last(&real));
        let strict = |rule: &Option<&ActionRule>| rule.is_some_and(|rule| rule.effect != Effect::Allow);
        match (named, leads) {
            (named, leads) if strict(&named) && strict(&leads) => {
                let denied = [named, leads]
                    .into_iter()
                    .flatten()
                    .find(|rule| rule.effect == Effect::Deny);
                denied.or(named)
            }
            (named, _) if strict(&named) => named,
            (_, leads) if strict(&leads) => leads,
            (Some(named), Some(_)) => Some(named),
            _ => None,
        }
    }

    /// A path as a rule may write it: from the folder of work, from the home of the user, and whole.
    fn names(&self, path: &Path) -> Vec<String> {
        let mut names = vec![path.to_string_lossy().into_owned()];
        let real = |folder: &PathBuf| [Some(folder.clone()), shell::resolve(folder)];
        for folder in self.at.work.iter().flat_map(real).flatten() {
            names.extend(
                path.strip_prefix(folder)
                    .ok()
                    .map(|below| below.to_string_lossy().into_owned()),
            );
        }
        for home in real(&self.at.home).into_iter().flatten() {
            names.extend(
                path.strip_prefix(home)
                    .ok()
                    .map(|below| format!("~/{}", below.display())),
            );
        }
        names
    }

    fn last(&self, thing: &Thing) -> Option<&ActionRule> {
        let about = |rule: &&ActionRule| alike(rule, &rule.action, thing.action) && fits(rule, &thing.texts);
        self.rules.iter().rev().find(about)
    }
}

/// Whether a rule is about files and not about commands too, as one for `*` is.
fn about_files_alone(rule: &ActionRule, action: &str) -> bool {
    like(&rule.action, action, true) && !like(&rule.action, "shell", true)
}

fn fits(rule: &ActionRule, texts: &[String]) -> bool {
    let resource = rule.resource.strip_prefix("./").unwrap_or(&rule.resource);
    texts.iter().any(|text| alike(rule, resource, text))
}

/// What asks or denies takes the letters for the same, as the disk of a Mac does.
fn alike(rule: &ActionRule, pattern: &str, text: &str) -> bool {
    match rule.effect {
        Effect::Allow => like(pattern, text, true),
        _ => like(&pattern.to_lowercase(), &text.to_lowercase(), true),
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{agents, anchors, app_of, files, runs};
    use super::*;

    fn ordered(rules: &[(&str, &str, Effect)], without_shell: bool) -> Ordered {
        let rules = rules.iter().map(|(action, resource, effect)| ActionRule {
            action: action.to_string(),
            resource: resource.to_string(),
            effect: *effect,
        });
        Ordered::new(rules.collect(), &anchors(), without_shell)
    }

    use Effect::{Allow, Ask, Deny};

    /// What is allowed is allowed as the page that it leads to, not as the way it is written.
    #[test]
    fn an_allowed_address_has_to_be_one_in_each_spelling() {
        let rules = ordered(
            &[("webfetch", "*", Deny), ("webfetch", "https://a.test/public/*", Allow)],
            false,
        );
        for (url, says) in [
            ("https://a.test/public/x", Allow),
            ("https://a.test/public/ข่าว", Allow),
            ("https://a.test/public%2F..%2Fprivate", Deny),
            ("https://a.test/private", Deny),
        ] {
            assert_eq!(
                rules.says(&Deed::Url(url)).map(|(effect, _)| effect),
                Some(says),
                "{url}"
            );
        }
    }

    #[test]
    fn the_last_match_wins_for_each_part() {
        let git = ordered(
            &[
                ("shell", "git *", Ask),
                ("shell", "git status *", Allow),
                ("shell", "git push *", Deny),
            ],
            false,
        );
        for (command, says) in [
            ("git commit", Some(Ask)),
            ("git status --short", None),
            ("git status; git commit", Some(Ask)),
            ("git status; git commit; $(git push)", Some(Deny)),
            ("ls", None),
        ] {
            assert_eq!(git.says(&runs(command)).map(|(effect, _)| effect), says, "{command}");
        }
        assert!(git.allows_command("git status") && !git.allows_command("git commit") && !git.allows_command("ls"));
        // those of the app are held to elsewhere
        let app = ordered(&[("shell", "git *", Deny)], true);
        assert!(app.says(&runs("git push")).is_none() && !app.allows_command("git status"));
    }

    #[test]
    fn each_action_is_about_its_tools() {
        for (action, resource, deed, does) in [
            ("read", "*.env", files("read", &["a/x.env"]), true),
            ("read", "*.env", files("grep", &["A/X.ENV"]), true),
            ("read", "*.env", files("write", &["x.env"]), false),
            ("read", "./src/*", files("read", &["src/deep/a"]), true),
            ("read", "~/notes/*", files("read", &["../notes/a"]), true),
            ("read", "*.env", runs("cat x.env"), true),
            ("*", "*.env", runs("cat x.env"), true),
            ("edit", "src/*", files("patch", &["b", "src/a"]), true),
            ("edit", "src/*", runs("rm src/a"), true),
            ("edit", "src/*", runs("cat src/a"), false),
            ("webfetch", "example.com", Deed::Url("https://example.com/a"), true),
            // the same page in other words
            (
                "webfetch",
                "https://example.com/a",
                Deed::Url("https://example.com/a#top"),
                true,
            ),
            (
                "webfetch",
                "https://example.com/*",
                Deed::Url("https://example.com./a"),
                true,
            ),
            (
                "webfetch",
                "https://example.com/*",
                Deed::Url("https://example.com/a"),
                true,
            ),
            (
                "webfetch",
                "https://example.com/*",
                Deed::Url("https://example.com.evil.test/a"),
                false,
            ),
            (
                "webfetch",
                "https://a.test/private/*",
                Deed::Url("https://a.test/%70rivate/x"),
                true,
            ),
            (
                "webfetch",
                "https://a.test/private/*",
                Deed::Url("https://a.test//private/x"),
                true,
            ),
            (
                "webfetch",
                "https://a.test/private/*",
                Deed::Url("https://a.test/public%2F..%2Fprivate/x"),
                true,
            ),
            ("webfetch", "https://ไทย.test/*", Deed::Url("https://ไทย.test/x"), true),
            ("webfetch", "ไทย.test", Deed::Url("https://xn--o3cw4h.test/x"), true),
            ("webfetch", "*.ไทย.test", Deed::Url("https://a.ไทย.test/x"), true),
            (
                "webfetch",
                "https://a.test/ข่าว*",
                Deed::Url("https://a.test/%E0%B8%82%E0%B9%88%E0%B8%B2%E0%B8%A7/1"),
                true,
            ),
            ("webfetch", "https://a.test/ข่าว*", Deed::Url("https://a.test/x"), false),
            ("websearch", "*secret*", Deed::Search("a secret b"), true),
            ("skill", "pdf*", Deed::Skill("pdf-tools"), true),
            ("subagent", "lead", agents(&[&["x1", "coder"], &["x2", "lead"]]), true),
            ("notion_search", "*", app_of("notion", "search"), true),
            ("notion_*", "*", app_of("Notion", ""), true),
            ("notion_*", "*", app_of("my.notion", "search"), false),
            ("my_notion_*", "*", app_of("my.notion", "search"), true),
            ("*", "*", Deed::Other("todo"), true),
            ("shell", "*", Deed::Other("todo"), false),
        ] {
            let rules = ordered(&[(action, resource, Deny)], false);
            assert_eq!(rules.says(&deed).is_some(), does, "{action} {resource}");
        }
    }

    #[test]
    fn what_is_allowed_is_allowed_as_a_whole() {
        let rules = ordered(&[("read", "*", Deny), ("read", "src/*", Allow)], false);
        let says = |named: &[&str]| rules.says(&files("read", named)).map(|(effect, _)| effect);
        assert_eq!(says(&["src/a"]), Some(Allow));
        assert_eq!(says(&["SRC/a"]), Some(Deny), "it may be another folder");
        assert_eq!(says(&["src/a", "b"]), Some(Deny));
        assert_eq!(says(&["src/../b"]), Some(Deny));
        let some = ordered(&[("edit", "src/*", Allow)], false);
        assert!(some.says(&files("edit", &["src/a", "b"])).is_none());
        // all but git: the words of a command are not taken for files by a rule for everything
        let git = ordered(&[("*", "*", Deny), ("shell", "git *", Allow)], false);
        assert!(git.says(&runs("git log src/a.txt")).is_none());
        assert!(git.says(&runs("git log && ls")).is_some());
    }
}
