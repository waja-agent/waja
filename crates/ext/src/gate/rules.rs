//! The rules of the user on what may be done: `Bash(git push *)`, `Read(.env)` and so on, as Claude Code writes
//! them. A rule sees what a call says it does, and no further.

mod files;
mod limits;
mod order;
mod paths;
pub(super) mod text;
mod verdict;

use std::cell::OnceCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use regex_lite::Regex;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use waja_protocol::PermissionEffect as Effect;

use super::{READS, Word, only_reads};
pub use files::{Kind, Source, find, sources};
pub(crate) use limits::standing;
pub use limits::{inherit, limits};
use paths::Places;
pub(crate) use verdict::{Hidden, Verdict};
pub(super) use verdict::{allows, allows_command, verdict};

/// Where the paths of a rule begin.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Anchors {
    /// The folders of work.
    pub work: Vec<PathBuf>,
    /// Where `/x` begins.
    pub source: PathBuf,
    pub home: PathBuf,
    /// The copies of a project, each with the folder it was made of: what is meant there is meant in the copy too.
    pub twins: Vec<(PathBuf, PathBuf)>,
}

/// What a call does, as far as rules can tell.
pub(crate) enum Deed<'a> {
    Command(Box<Command<'a>>),
    /// A tool for files, with the full paths it was given.
    Files {
        tool: &'a str,
        writes: bool,
        named: Vec<PathBuf>,
    },
    Url(&'a str),
    /// A search on the web for this.
    Search(&'a str),
    /// A call to the server of an app, or another request to it.
    App {
        server: &'a str,
        tool: Option<&'a str>,
    },
    Skill(&'a str),
    /// The agents that get a task, each by all the names it has.
    Agents(Vec<Vec<String>>),
    /// Any other tool, by its name in Waja.
    Other(&'a str),
}

/// What is typed into a shell, and where.
#[derive(Default)]
pub(crate) struct Command<'a> {
    pub text: &'a str,
    /// What of the text was typed before, and is no part of this call.
    pub before: &'a str,
    /// Where the shell is, the folder of the chat and the home of the user.
    pub folder: PathBuf,
    pub work: PathBuf,
    pub home: PathBuf,
    parts: OnceCell<Parts>,
    /// The files that it names, and those that it may change.
    named: [OnceCell<Named>; 2],
}

/// The commands in a text.
struct Parts {
    new: Vec<text::Part>,
    pieces: Vec<String>,
    folders: Vec<PathBuf>,
    /// Whether nobody can tell all the folders it goes to.
    lost: bool,
}

/// Files that a command is about.
#[derive(Default)]
struct Named {
    files: Vec<paths::File>,
    /// What it takes with all that is in it.
    whole: Vec<PathBuf>,
    /// Whether it names more of them in a folder that nobody knows.
    lost: bool,
}

/// The tools of Claude Code that Waja has too, by other names.
const TOOLS: [&str; 13] = [
    "Agent",
    "Bash",
    "Edit",
    "Glob",
    "Grep",
    "MultiEdit",
    "NotebookEdit",
    "Read",
    "Skill",
    "Task",
    "WebFetch",
    "WebSearch",
    "Write",
];

/// One rule that can be used.
#[derive(Clone, Debug)]
pub(crate) struct Rule {
    pub effect: Effect,
    /// As it was written.
    pub text: String,
    what: What,
}

#[derive(Clone, Debug)]
enum What {
    /// Every call of the tools with such a name.
    Tool(String),
    Command(String),
    Files {
        writes: bool,
        places: Places,
    },
    Site(Regex),
    Skill(String),
    Agent(String),
}

impl Rule {
    /// `Err` says for the user why it cannot be used.
    pub fn parse(text: &str, effect: Effect, at: &Anchors) -> Result<Rule, String> {
        let what = what(text.trim(), effect == Effect::Allow, at)?;
        Ok(Rule {
            effect,
            text: text.trim().to_owned(),
            what,
        })
    }

    /// Whether it is about this deed. One that allows has to be about all of it, and takes a command as one: the
    /// caller takes a text apart. One that asks or denies is about it as soon as a part of it is meant.
    pub fn covers(&self, deed: &Deed) -> bool {
        let allows = self.effect == Effect::Allow;
        match (&self.what, deed) {
            (What::Tool(name), Deed::App { server, tool }) => app(name, server, *tool, allows),
            (What::Tool(name), deed) => {
                names(deed).iter().any(|tool| text::wild(name, tool))
                    // to write a file is to edit it
                    || !allows && name == "Edit" && matches!(deed, Deed::Command(command) if command.writes())
            }
            (What::Command(rule), Deed::Command(command)) if allows => text::wild(rule, command.text),
            (What::Command(rule), Deed::Command(command)) => {
                let mut pieces = command.parts().pieces.iter();
                pieces.any(|piece| text::runs(rule, piece, text::wild))
                    || !rule.contains('*') && *rule == text::plain(command.text)
            }
            (
                What::Files { writes, places },
                Deed::Files {
                    writes: does, named, ..
                },
            ) => {
                if allows {
                    writes == does && !named.is_empty() && named.iter().all(|path| places.have(path))
                } else {
                    // who may not read a file may not change it either, without knowing what it held
                    let meant = writes == does || *does && self.effect == Effect::Deny;
                    meant && named.iter().any(|path| places.have(path))
                }
            }
            (What::Files { writes, places }, Deed::Command(command)) if !allows => {
                let named = command.named(*writes);
                named.lost
                    || named.files.iter().any(|file| places.have_file(file))
                    || named.whole.iter().any(|path| places.holds(path))
            }
            (What::Site(sites), Deed::Url(url)) => host(url).is_some_and(|host| sites.is_match(&host)),
            (What::Skill(rule), Deed::Skill(name)) => text::wild(rule, name),
            (What::Agent(rule), Deed::Agents(agents)) => {
                let meant = |names: &Vec<String>| names.iter().any(|name| text::wild(rule, name));
                if allows {
                    !agents.is_empty() && agents.iter().all(meant)
                } else {
                    agents.iter().any(meant)
                }
            }
            _ => false,
        }
    }
}

fn what(text: &str, allows: bool, at: &Anchors) -> Result<What, String> {
    let (tool, inner) = match text.split_once('(') {
        None => (text, None),
        Some((tool, rest)) => {
            let inner = rest.strip_suffix(')').ok_or("a bracket does not end")?;
            (tool.trim_end(), Some(inner.trim()))
        }
    };
    let odd = |c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '*' | '.'));
    if tool.is_empty() || tool.contains(odd) {
        return Err("it does not begin with the name of a tool".into());
    }
    if inner == Some("") {
        return Err("nothing stands in its brackets".into());
    }
    let of_app = tool.strip_prefix("mcp__").filter(|rest| !rest.is_empty());
    if !TOOLS.contains(&tool) && of_app.is_none() && (allows || !tool.contains('*')) {
        return Err(if tool.contains('*') {
            "a pattern for tools cannot allow".into()
        } else {
            format!("Waja has no tool {tool}")
        });
    }
    if let Some(of_app) = of_app.filter(|_| allows && tool.contains('*')) {
        // it has to say of which app: `mcp__notion__get_*`
        if of_app
            .split_once("__")
            .is_none_or(|(server, _)| server.is_empty() || server.contains('*'))
        {
            return Err("a pattern for tools cannot allow without the name of one app".into());
        }
    }
    let files = |path: &str, writes: bool| {
        if path.starts_with('!') {
            return Err("Waja takes no exceptions with !".to_owned());
        }
        Ok(What::Files {
            writes,
            places: Places::new(path, allows, at)?,
        })
    };
    let all = inner.is_none() || inner == Some("*") && !(allows && matches!(tool, "Read" | "Edit"));
    if tool == "NotebookEdit" && all {
        // Waja changes them with its tools for text
        return if allows {
            Err("Waja has no tool NotebookEdit".into())
        } else {
            files("//**/*.ipynb", true)
        };
    }
    let Some(inner) = inner.filter(|_| !all || of_app.is_some()) else {
        return Ok(What::Tool(tool.to_owned()));
    };
    if of_app.is_some() || !TOOLS.contains(&tool) {
        return Err("a rule for the tools of an app takes no brackets".into());
    }
    if by_value(tool, inner) {
        return Err("Waja has no rules for a single value of a call".into());
    }
    match tool {
        "Bash" => {
            let inner = inner.strip_suffix(":*").map(|inner| format!("{inner} *"));
            let rule = text::plain(inner.as_deref().unwrap_or(text_in(text)));
            Ok(What::Command(rule))
        }
        "Read" => files(inner, false),
        "Edit" => files(inner, true),
        "Write" | "MultiEdit" | "NotebookEdit" if allows => Err(format!("a path is allowed with Edit({inner})")),
        "Write" | "MultiEdit" | "NotebookEdit" => files(inner, true),
        "Glob" | "Grep" if allows => Err(format!("a path is allowed with Read({inner})")),
        "Glob" | "Grep" => files(inner, false),
        "WebFetch" => match inner.strip_prefix("domain:") {
            Some(domain) => site(domain.trim()).map(What::Site),
            None => Err("a site is written WebFetch(domain:example.com)".into()),
        },
        "Skill" => Ok(What::Skill(named(inner))),
        "Agent" | "Task" => Ok(What::Agent(named(inner))),
        _ => Err(format!("{tool} takes no brackets")),
    }
}

/// What stands between the outer brackets.
fn text_in(text: &str) -> &str {
    let inner = text.split_once('(').map_or(text, |(_, rest)| rest);
    inner.strip_suffix(')').unwrap_or(inner)
}

/// `name:*` is `name *`: with whatever is given to it.
fn named(inner: &str) -> String {
    inner
        .strip_suffix(":*")
        .map_or_else(|| inner.to_owned(), |name| format!("{name} *"))
}

/// Whether the brackets hold `field:value`, with a field that the tool has in Claude Code.
fn by_value(tool: &str, inner: &str) -> bool {
    let fields: &[&str] = match tool {
        "Bash" => &[
            "command",
            "description",
            "timeout",
            "run_in_background",
            "dangerouslyDisableSandbox",
        ],
        "Agent" | "Task" => &[
            "description",
            "prompt",
            "subagent_type",
            "model",
            "isolation",
            "run_in_background",
            "name",
        ],
        "Skill" => &["skill", "args"],
        "Read" => &["file_path", "offset", "limit", "pages"],
        "Edit" | "MultiEdit" => &["file_path", "old_string", "new_string", "replace_all", "edits"],
        "Write" => &["file_path", "content"],
        "Glob" => &["pattern", "path"],
        "Grep" => &["pattern", "path", "glob", "type", "output_mode"],
        "WebFetch" => &["url", "prompt"],
        _ => &[],
    };
    let field = inner.split_once(':').map(|(field, _)| field.trim());
    field.is_some_and(|field| fields.contains(&field))
}

/// The names in Claude Code of the tool that does this.
fn names<'a>(deed: &Deed<'a>) -> Vec<&'a str> {
    match deed {
        Deed::Command(_) => vec!["Bash"],
        Deed::Files { tool, .. } => match *tool {
            "read" => vec!["Read"],
            "glob" => vec!["Glob"],
            "grep" => vec!["Grep"],
            "write" => vec!["Write", "Edit"],
            "edit" | "patch" => vec!["Edit", "MultiEdit"],
            "revert" | "land" => vec!["Edit"],
            tool => vec![tool],
        },
        Deed::Url(_) => vec!["WebFetch"],
        Deed::Search(_) => vec!["WebSearch"],
        Deed::App { .. } => vec![],
        Deed::Skill(_) => vec!["Skill"],
        Deed::Agents(_) => vec!["Agent", "Task"],
        Deed::Other(tool) => vec![tool],
    }
}

/// The name of an app or of its tool, as it stands in rules.
fn clean(name: &str) -> String {
    let kept = |c: char| match c {
        '_' | '-' => c,
        c if c.is_ascii_alphanumeric() => c,
        _ => '_',
    };
    name.chars().map(kept).collect()
}

/// Whether the name of a tool in a rule is that of an app, or of one of its tools.
fn app(rule: &str, server: &str, tool: Option<&str>, allows: bool) -> bool {
    let clean = |name: &str| match allows {
        true => clean(name),
        false => clean(name).to_lowercase(),
    };
    let rule = if allows { rule.to_owned() } else { rule.to_lowercase() };
    let server = format!("mcp__{}", clean(server));
    let name = tool.map_or_else(|| server.clone(), |tool| format!("{server}__{}", clean(tool)));
    rule == server
        || rule.strip_suffix("__*") == Some(&server)
        || text::wild(&rule, &name)
        // the names of servers may hold `__`, so one that is denied may be longer
        || !allows && !rule.contains('*') && name.starts_with(&format!("{rule}__"))
}

/// The pattern for the hosts of a rule. `*.` ahead is any number of names, and `*` elsewhere a part of one.
fn site(domain: &str) -> Result<Regex, String> {
    let wrong = || "its domain is none".to_owned();
    let domain = domain.trim_end_matches('.').to_lowercase();
    if domain == "*" {
        return Regex::new("").map_err(|_| wrong());
    }
    let (ahead, rest) = domain
        .strip_prefix("*.")
        .map_or(("", domain.as_str()), |rest| (r"(?:.+\.)", rest));
    // as an address has it: a name in other letters than ASCII is written differently there
    let rest = if rest.contains('*') {
        rest.to_owned()
    } else {
        host(&format!("http://{rest}")).ok_or_else(wrong)?
    };
    let known = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '*' | ':' | '[' | ']');
    if rest.is_empty()
        || !rest.chars().all(known)
        || rest != domain.trim_start_matches("*.") && rest.is_ascii() && domain.is_ascii()
    {
        return Err(wrong());
    }
    let mut text = format!("^{ahead}");
    for c in rest.chars() {
        match c {
            '*' => text.push_str("[^.]*"),
            c if c.is_ascii_alphanumeric() => text.push(c),
            c => text.extend(['\\', c]),
        }
    }
    Regex::new(&format!("{text}$")).map_err(|_| wrong())
}

/// The host of an address, also of one without `https://`.
fn host(url: &str) -> Option<String> {
    let url = url.trim();
    let url = Url::parse(url)
        .ok()
        .filter(Url::has_host)
        .or_else(|| Url::parse(&format!("https://{url}")).ok())?;
    Some(url.host_str()?.trim_end_matches('.').to_lowercase())
}

impl Command<'_> {
    fn parts(&self) -> &Parts {
        self.parts.get_or_init(|| {
            let mut new = text::parts(self.text);
            let (folders, lost) = text::folders(&new, &self.folder, &self.work, &self.home);
            let mut pieces = text::texts(&new);
            if !self.before.is_empty() {
                let before = text::parts(self.before);
                new.retain(|part| !before.contains(part));
                let known: HashSet<String> = text::texts(&before).into_iter().collect();
                pieces.retain(|piece| !known.contains(piece));
            }
            Parts {
                new,
                pieces,
                folders,
                lost,
            }
        })
    }

    /// Whether it surely writes a file.
    fn writes(&self) -> bool {
        self.parts().new.iter().any(text::Part::writes)
    }

    /// The files that it names, or with `changed` those of them that it may change. A bare word that stands for no
    /// file is not one that it reads: `status` in `git status`.
    fn named(&self, changed: bool) -> &Named {
        self.named[usize::from(changed)].get_or_init(|| {
            let mut found = Named::default();
            for part in &self.parts().new {
                let mut names: Vec<&str> = part.to.iter().map(String::as_str).collect();
                if !changed {
                    names.extend(part.from.iter().map(String::as_str));
                }
                if !(changed && part.only_reads(reads)) {
                    names.extend(part.names());
                }
                let (more, whole) = part.moves(changed);
                names.extend(more.iter().map(String::as_str));
                for name in names {
                    self.find(name, changed, false, &mut found);
                }
                for name in &whole {
                    self.find(name, changed, true, &mut found);
                }
            }
            found
        })
    }

    fn find(&self, name: &str, changed: bool, whole: bool, found: &mut Named) {
        let Parts { folders, lost, .. } = self.parts();
        let looks_so = changed || whole || name.contains(['/', '.', '~', '$', '*', '?', '[']);
        found.lost |= *lost && looks_so && text::at(Path::new(""), name, &self.home).is_relative();
        for folder in folders {
            let path = text::at(folder, name, &self.home);
            if !looks_so && path.symlink_metadata().is_err() {
                continue;
            }
            if name.contains(['*', '?', '[']) {
                match paths::meets(&path) {
                    Ok(met) if whole => found.whole.extend(met),
                    Ok(met) => found.files.extend(met.into_iter().map(paths::File::new)),
                    // too many to look at each
                    Err(folder) => found.whole.push(folder),
                }
            }
            match whole {
                true => found.whole.push(path),
                false => found.files.push(paths::File::new(path)),
            }
        }
    }
}

/// Whether a command changes none of the files that it names.
fn reads(words: &[String]) -> bool {
    let bare = |word: &String| Word {
        text: word.clone(),
        quoted: word.len(),
        single_quoted: false,
    };
    only_reads(&words.iter().map(bare).collect::<Vec<_>>(), READS).is_some()
}

#[cfg(test)]
mod tests {
    use waja_util::TempDir;

    use super::*;

    const WORK: &str = "/home/me/work";

    pub(super) fn anchors() -> Anchors {
        Anchors {
            work: vec![WORK.into()],
            source: WORK.into(),
            home: "/home/me".into(),
            twins: vec![],
        }
    }

    fn rule(text: &str, effect: Effect) -> Rule {
        Rule::parse(text, effect, &anchors()).unwrap_or_else(|why| panic!("{text}: {why}"))
    }

    pub(super) fn runs(text: &str) -> Deed<'_> {
        Deed::Command(Box::new(Command {
            text,
            folder: WORK.into(),
            work: WORK.into(),
            home: "/home/me".into(),
            ..Command::default()
        }))
    }

    pub(super) fn files<'a>(tool: &'a str, named: &[&str]) -> Deed<'a> {
        Deed::Files {
            tool,
            writes: matches!(tool, "edit" | "write" | "patch" | "revert"),
            named: named.iter().map(|name| Path::new(WORK).join(name)).collect(),
        }
    }

    pub(super) fn app_of<'a>(server: &'a str, tool: &'a str) -> Deed<'a> {
        Deed::App {
            server,
            tool: (!tool.is_empty()).then_some(tool),
        }
    }

    pub(super) fn agents(all: &[&[&str]]) -> Deed<'static> {
        Deed::Agents(
            all.iter()
                .map(|names| names.iter().map(|name| name.to_string()).collect())
                .collect(),
        )
    }

    #[test]
    fn a_denial_is_about_every_part_of_a_command() {
        for (text, command, does) in [
            ("Bash", "ls", true),
            ("Bash(*)", "ls", true),
            ("Bash(rm *)", "cd a && FOO=1 /bin/rm -rf x", true),
            ("Bash(rm:*)", "rm x", true),
            ("Bash(rm:*)", "rmdir x", false),
            ("Bash(rm *)", "for f in $(ls); do echo \"$f\"; done", false),
            ("Bash(npm run test:unit)", "npm run test:unit", true),
            ("Bash(git push *)", "git push", true),
            ("Bash(git push *)", "git pull", false),
            ("Bash(git add . && git commit *)", "git add . && git commit -m x", false),
            ("Bash(make a && make b)", "make a  && make 'b'", true),
            ("Bash(echo \"a b\")", "echo 'a b'", true),
            ("Bash(* --force)", "ls; git push --force", true),
            ("Bash(git * main)", "git status && echo main", false),
        ] {
            for effect in [Effect::Deny, Effect::Ask] {
                assert_eq!(rule(text, effect).covers(&runs(command)), does, "{text} for {command}");
            }
        }
        // what allows takes the text as one command
        assert!(rule("Bash(npm run *)", Effect::Allow).covers(&runs("npm run a")));
        assert!(!rule("Bash(rm *)", Effect::Allow).covers(&runs("sudo rm a")));
    }

    #[test]
    fn a_rule_for_a_file_is_about_whatever_names_it() {
        for (text, deed, deny, ask, allow) in [
            ("Read(.env)", files("read", &[".env"]), true, true, true),
            ("Read(.env)", files("grep", &["a/.env"]), true, true, true),
            ("Read(.env)", files("read", &[".env", "b"]), true, true, false),
            ("Read(.env)", files("write", &[".env"]), true, false, false),
            ("Read(.env)", files("read", &["env"]), false, false, false),
            ("Read(.env)", files("read", &[]), false, false, false),
            ("Read(.env)", runs("cat .env"), true, true, false),
            ("Read(.env)", runs("cd a && head -n 1 ../.env"), true, true, false),
            ("Read(.env)", runs("cat < .env"), true, true, false),
            ("Read(.env)", runs("cat {.env,b}"), true, true, false),
            ("Read(.env)", runs("cat ~/work/.env"), true, true, false),
            ("Read(.env)", runs("cat $HOME/work/.env"), true, true, false),
            ("Read(.env)", runs("cat $PWD/.env"), true, true, false),
            ("Read(.env)", runs("cp .env x"), true, true, false),
            (
                "Read(.env)",
                runs("git commit -m \"take .env out of the docs\""),
                false,
                false,
                false,
            ),
            ("Read(.env)", runs("echo .env >> .gitignore"), false, false, false),
            ("Read(/a/b.txt)", runs("cd a && cat b.txt"), true, true, false),
            ("Read(**)", runs("git status"), false, false, false),
            ("Read(~/.ssh/**)", runs("cat ~/.ssh/id"), true, true, false),
            ("Edit(src/**)", files("edit", &["src/a"]), true, true, true),
            ("Edit(src/**)", files("patch", &["src/a", "b"]), true, true, false),
            ("Edit(src/**)", files("read", &["src/a"]), false, false, false),
            ("Edit(src/**)", runs("cat src/a"), false, false, false),
            ("Edit(src/**)", runs("cat src/a | grep x"), false, false, false),
            ("Edit(.env)", runs("cat .env"), false, false, false),
            ("Edit(.env)", runs("cat .env | tee .env"), true, true, false),
            ("Edit(src/**)", runs("sed -i s/a/b/ src/a"), true, true, false),
            ("Edit(src/**)", runs("cat a > src/a"), true, true, false),
            ("Edit(src/**)", runs("ls | tee src/a"), true, true, false),
            ("Edit(src/**)", runs("sudo rm src/a"), true, true, false),
            ("Edit(src/**)", runs("ls src/a # it's rm"), false, false, false),
            ("Edit(src/**)", runs("sed -n 5,9p src/a"), false, false, false),
            ("Edit(src/**)", runs("sed -n 'w src/a' b"), true, true, false),
            (
                "Edit(src/**)",
                runs("sed -e s/a/b/w -e 's/a/b/gw src/a' b"),
                true,
                true,
                false,
            ),
            (
                "Edit(src/**)",
                runs("find src -name a -exec cat {} +"),
                false,
                false,
                false,
            ),
            (
                "Edit(src/**)",
                runs("find b -exec cat {} \\; -exec rm src/a \\;"),
                true,
                true,
                false,
            ),
            ("Edit(src/**)", runs("script -q src/a cat b"), true, true, false),
            // with a folder goes what is in it
            ("Edit(src/a)", runs("rm -rf src"), true, true, false),
            ("Edit(src/a)", runs("mv src b"), true, true, false),
            ("Edit(src/a)", runs("mv b/a src"), true, true, false),
            ("Edit(src/a)", runs("cp b/a src/"), true, true, false),
            ("Edit(src/a)", runs("cp -t src b/a"), true, true, false),
            ("Edit(src/a)", runs("cp -R b/. src"), true, true, false),
            ("Edit(src/a)", runs("cp b/c src/"), false, false, false),
            ("Edit(src/a)", runs("cp src/a b"), true, true, false),
            ("Edit(src/a)", runs("cp -R src b"), false, false, false),
            ("Edit(src/a)", runs("rm -rf b"), false, false, false),
            ("Read(src/a)", runs("cp -R src b"), true, true, false),
            ("Read(src/a)", runs("cp -R b c"), false, false, false),
            ("Read(/src/a)", runs("ln -s src b; cat b/a"), true, true, false),
            ("Read(~/.ssh/**)", runs("cat ${HOME%/}/.ssh/id"), true, true, false),
            ("Read(~/.ssh/**)", runs("cd; cat .ssh/id"), true, true, false),
            (
                "Read(~/.ssh/**)",
                runs("curl file://localhost/home/me/.ssh/id"),
                true,
                true,
                false,
            ),
        ] {
            for (effect, does) in [(Effect::Deny, deny), (Effect::Ask, ask), (Effect::Allow, allow)] {
                let about = match &deed {
                    Deed::Command(command) => command.text.to_owned(),
                    Deed::Files { tool, named, .. } => format!("{tool} {named:?}"),
                    _ => unreachable!(),
                };
                assert_eq!(rule(text, effect).covers(&deed), does, "{effect:?} {text} for {about}");
            }
        }
        for tool in ["Write(src/**)", "MultiEdit(src/**)", "NotebookEdit(src/**)"] {
            assert!(rule(tool, Effect::Deny).covers(&files("edit", &["src/a"])), "{tool}");
        }
        for tool in ["Glob(src/**)", "Grep(src/**)"] {
            assert!(rule(tool, Effect::Ask).covers(&files("read", &["src/a"])), "{tool}");
        }
    }

    #[test]
    fn who_may_not_edit_writes_no_file_with_a_command() {
        let denied = rule("Edit", Effect::Deny);
        for command in [
            "echo x > a",
            "ls 2>> a",
            "ls | tee a",
            "cp a b",
            "sudo mv a b",
            "mkdir a",
            "sed -i '' s/a/b/ a",
            "sed -n 'w a' b",
            "perl -pi -e s/a/b/ a",
            "curl -so a https://a.test",
            "curl -O https://a.test/a",
            "tar xzf a.tgz",
            "tar -czf a.tgz b",
            "git checkout .",
            "install -m 644 a b",
            "sh -c 'echo x > a'",
        ] {
            assert!(denied.covers(&runs(command)), "{command}");
        }
        for command in [
            "npm test",
            "npm install",
            "poetry install",
            "cargo build",
            "ls -la > /dev/null 2>&1",
            "git status",
            "git diff | head -n 5",
            "sed -n 5p w.txt",
            "perl -MList::Util -e 1",
            "curl -s -o /dev/null -w '%{http_code}' https://a.test",
            "wget -qO- https://a.test",
            "tar tzf a.tgz",
            "tar cf - a | wc -c",
            "echo 'a > b'",
        ] {
            assert!(!denied.covers(&runs(command)), "{command}");
        }
        assert!(!rule("Edit", Effect::Allow).covers(&runs("echo x > a")));
        assert!(!rule("Write", Effect::Deny).covers(&runs("echo x > a")));
    }

    #[test]
    fn what_was_typed_before_ends_a_line_and_counts_once() {
        let typed = |before: &'static str, text: &'static str| {
            Deed::Command(Box::new(Command {
                text,
                before,
                folder: WORK.into(),
                work: WORK.into(),
                home: "/home/me".into(),
                ..Command::default()
            }))
        };
        let denied = rule("Bash(rm *)", Effect::Deny);
        assert!(denied.covers(&typed("r\\", "r\\\nm x")));
        assert!(denied.covers(&typed("echo '", "echo '\n'; rm x; echo '")));
        assert!(!denied.covers(&typed("rm x", "rm x\ny")));
        let read = rule("Read(.env)", Effect::Deny);
        assert!(read.covers(&typed("cat \\", "cat \\\n.env")));
        assert!(!read.covers(&typed("cat .env", "cat .env\nls")));
    }

    #[test]
    fn a_pattern_in_a_command_stands_for_the_files_it_meets() {
        let disk = TempDir::new("waja-rules").unwrap();
        let folder = disk.path().canonicalize().unwrap();
        std::fs::write(folder.join(".env"), "").unwrap();
        let at = Anchors {
            work: vec![folder.clone()],
            source: folder.clone(),
            home: folder.clone(),
            twins: vec![],
        };
        let rule = Rule::parse("Read(.env)", Effect::Deny, &at).unwrap();
        let covers = |text| {
            rule.covers(&Deed::Command(Box::new(Command {
                text,
                folder: folder.clone(),
                work: folder.clone(),
                home: folder.clone(),
                ..Command::default()
            })))
        };
        assert!(covers("cat .e*") && covers("cat .en?") && covers("cat .[e]nv"));
        assert!(!covers("cat *") && !covers("cat e*"));
    }

    #[test]
    fn a_name_is_every_call_of_the_tools_it_stands_for() {
        let all = || {
            [
                ("Bash", runs("ls")),
                ("Read", files("read", &["a"])),
                ("Glob", files("glob", &["a"])),
                ("Grep", files("grep", &["a"])),
                ("Edit MultiEdit", files("edit", &["a"])),
                ("Edit MultiEdit", files("patch", &["a"])),
                ("Edit", files("revert", &["a"])),
                ("Edit Write", files("write", &["a"])),
                ("WebFetch", Deed::Url("https://a.test")),
                ("WebSearch", Deed::Search("news")),
                ("Skill", Deed::Skill("pdf")),
                ("Agent Task", agents(&[&["lead"]])),
                ("", Deed::Other("todo")),
                ("", app_of("notion", "search")),
            ]
        };
        for name in TOOLS.iter().filter(|name| **name != "NotebookEdit") {
            for effect in [Effect::Allow, Effect::Ask, Effect::Deny] {
                for (names, deed) in all() {
                    let does = names.split(' ').any(|one| one == *name);
                    assert_eq!(rule(name, effect).covers(&deed), does, "{name} for {names}");
                }
            }
        }
        for (_, deed) in all() {
            assert!(rule("*", Effect::Deny).covers(&deed));
        }
        assert!(rule("Web*", Effect::Ask).covers(&Deed::Search("news")));
        let notebooks = rule("NotebookEdit", Effect::Deny);
        assert!(notebooks.covers(&files("write", &["a.ipynb"])) && !notebooks.covers(&files("write", &["a.py"])));
        // in the folder of work, where the name alone is everywhere
        let read = rule("Read(*)", Effect::Allow);
        assert!(read.covers(&files("read", &["a/b"])) && !read.covers(&files("read", &["../b"])));
    }

    #[test]
    fn apps_sites_skills_and_agents_go_by_their_names() {
        use Effect::{Allow, Deny};
        for (text, effect, deed, does) in [
            ("mcp__notion", Allow, app_of("notion", "search"), true),
            ("mcp__notion", Deny, app_of("notion", ""), true),
            ("mcp__notion__*", Deny, app_of("notion", ""), true),
            ("mcp__notion__*", Allow, app_of("notion", "search"), true),
            ("mcp__notion__search", Allow, app_of("notion", "search"), true),
            ("mcp__notion__search", Allow, app_of("notion", "search_all"), false),
            ("mcp__notion__search", Deny, app_of("notion", ""), false),
            ("mcp__notion__get_*", Allow, app_of("notion", "get_page"), true),
            ("mcp__notion", Allow, app_of("notion__v2", "x"), false),
            ("mcp__notion", Deny, app_of("notion__v2", "x"), true),
            ("mcp__notion", Deny, app_of("notions", "x"), false),
            ("mcp__my_server__*", Deny, app_of("my.server", "a b"), true),
            ("mcp__notion", Deny, app_of("Notion", "x"), true),
            ("mcp__notion", Allow, app_of("Notion", "x"), false),
            ("mcp__*", Deny, app_of("a", "b"), true),
            ("mcp__*", Deny, app_of("a", ""), true),
            (
                "WebFetch(domain:example.com)",
                Deny,
                Deed::Url("https://example.com/a"),
                true,
            ),
            ("WebFetch(domain:example.com)", Deny, Deed::Url("example.com"), true),
            (
                "WebFetch(domain:Example.com.)",
                Allow,
                Deed::Url("http://EXAMPLE.com.:80/"),
                true,
            ),
            (
                "WebFetch(domain:example.com)",
                Allow,
                Deed::Url("https://api.example.com"),
                false,
            ),
            (
                "WebFetch(domain:example.com)",
                Allow,
                Deed::Url("https://example.com@evil.test"),
                false,
            ),
            (
                "WebFetch(domain:example.com)",
                Allow,
                Deed::Url("https://example.com.evil.test"),
                false,
            ),
            (
                "WebFetch(domain:*.example.com)",
                Deny,
                Deed::Url("https://a.b.example.com"),
                true,
            ),
            (
                "WebFetch(domain:*.example.com)",
                Deny,
                Deed::Url("https://example.com"),
                false,
            ),
            (
                "WebFetch(domain:example.*)",
                Allow,
                Deed::Url("https://example.org"),
                true,
            ),
            (
                "WebFetch(domain:example.*)",
                Allow,
                Deed::Url("https://example.evil.com"),
                false,
            ),
            ("WebFetch(domain:*)", Deny, Deed::Url("https://a.test"), true),
            ("WebFetch(domain:ไทย.ไทย)", Deny, Deed::Url("https://ไทย.ไทย/x"), true),
            ("Skill(pdf)", Deny, Deed::Skill("pdf"), true),
            ("Skill(pdf)", Deny, Deed::Skill("pdf-tools"), false),
            ("Skill(pdf *)", Allow, Deed::Skill("pdf"), true),
            ("Skill(pdf:*)", Allow, Deed::Skill("pdf"), true),
            ("Agent(lead)", Deny, agents(&[&["x1", "coder"], &["x2", "lead"]]), true),
            ("Task(x2)", Deny, agents(&[&["x1", "coder"], &["x2", "lead"]]), true),
            (
                "Agent(lead)",
                Allow,
                agents(&[&["x1", "coder"], &["x2", "lead"]]),
                false,
            ),
            ("Agent(lead)", Allow, agents(&[&["x2", "lead"]]), true),
            ("Agent(lead)", Allow, agents(&[]), false),
        ] {
            assert_eq!(rule(text, effect).covers(&deed), does, "{effect:?} {text}");
        }
    }

    #[test]
    fn a_rule_that_cannot_be_used_says_why() {
        use Effect::{Allow, Ask, Deny};
        for (text, effect, why) in [
            ("", Deny, "it does not begin with the name of a tool"),
            ("(rm)", Deny, "it does not begin with the name of a tool"),
            ("rm -rf", Deny, "it does not begin with the name of a tool"),
            ("Bash(rm *", Deny, "a bracket does not end"),
            ("Bash()", Ask, "nothing stands in its brackets"),
            ("Bsh(rm *)", Deny, "Waja has no tool Bsh"),
            ("TodoWrite", Deny, "Waja has no tool TodoWrite"),
            ("bash", Deny, "Waja has no tool bash"),
            ("*", Allow, "a pattern for tools cannot allow"),
            (
                "mcp__*",
                Allow,
                "a pattern for tools cannot allow without the name of one app",
            ),
            (
                "mcp__no*__x",
                Allow,
                "a pattern for tools cannot allow without the name of one app",
            ),
            (
                "mcp__notion__x(a:b)",
                Deny,
                "a rule for the tools of an app takes no brackets",
            ),
            (
                "mcp__notion__x(*)",
                Allow,
                "a rule for the tools of an app takes no brackets",
            ),
            (
                "Bash(run_in_background:true)",
                Deny,
                "Waja has no rules for a single value of a call",
            ),
            (
                "Agent(model: opus)",
                Deny,
                "Waja has no rules for a single value of a call",
            ),
            ("Read(!.env)", Deny, "Waja takes no exceptions with !"),
            ("Write(src/**)", Allow, "a path is allowed with Edit(src/**)"),
            ("Grep(src/**)", Allow, "a path is allowed with Read(src/**)"),
            ("NotebookEdit", Allow, "Waja has no tool NotebookEdit"),
            ("Read(a/../b)", Deny, "its path steps back"),
            (
                "WebFetch(https://a.test)",
                Deny,
                "a site is written WebFetch(domain:example.com)",
            ),
            ("WebFetch(domain:)", Deny, "its domain is none"),
            ("WebFetch(domain:a.test/x)", Deny, "its domain is none"),
            ("WebSearch(news)", Deny, "WebSearch takes no brackets"),
        ] {
            assert_eq!(Rule::parse(text, effect, &anchors()).unwrap_err(), why, "{text}");
        }
    }
}
