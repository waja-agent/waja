//! A script of a skill that is still as it was installed is a command like any other. Nothing else in the home is.
use super::*;
use std::fs;
use waja_ext::library;
use waja_protocol::{Add, PermissionMode, Permissions};

/// Waja with the skill `pdf` installed, in the mode `mode`, or asking for changes as a host without modes does.
struct Home {
    t: T,
    skill: PathBuf,
}

const FILES: [(&str, &str); 4] = [
    (
        "SKILL.md",
        "---\nname: pdf\ndescription: Read a PDF.\n---\nRun scripts/read.py.\n",
    ),
    ("scripts/read.py", "import shared\n"),
    ("scripts/shared.py", "print(1)\n"),
    ("assets/form.txt", "a form\n"),
];

fn installed(mode: Option<PermissionMode>) -> Home {
    let t = begin(vec![], Some(answering));
    t.app.set_env("HOME", t.app.user_home().to_str());
    for (name, files) in [("pdf", &FILES[..]), ("other", &FILES[..1])] {
        let from = t.app.user_home().join("from").join(name);
        for (path, text) in files {
            let text = text.replace("name: pdf", &format!("name: {name}"));
            fs::create_dir_all(from.join(path).parent().unwrap()).unwrap();
            fs::write(from.join(path), text).unwrap();
        }
        let checked = run(library::stage(&t.app, from.to_str().unwrap())).unwrap();
        let add = Add {
            hash: checked.hash,
            ..Default::default()
        };
        assert_eq!(
            library::add(&t.app, &checked.number, &add).unwrap(),
            format!("skill/{name}")
        );
    }
    match mode {
        None => gate::set(&t.app, Some(Approve::Changes)),
        Some(mode) => gate::configure(
            &t.app,
            Permissions {
                mode,
                ..Default::default()
            },
        ),
    }
    let skill = t.app.home().canonicalize().unwrap().join("config/.waja/skills/pdf");
    Home { t, skill }
}

impl Home {
    fn path(&self, name: &str) -> String {
        self.skill.join(name).display().to_string()
    }

    /// Why a call is asked for; `None` when it is not.
    fn asks(&self, args: Value) -> Option<Reason> {
        let _ = run(call(&self.t.app, args));
        let questions = self.t.app.state::<Asked>().questions.take();
        assert!(questions.len() < 2);
        questions.first().map(|question| question.reason)
    }

    fn judged(&self, command: &str) -> Option<Reason> {
        self.asks(json!({"command": command}))
    }
}

#[test]
fn a_script_of_a_skill_is_an_ordinary_command_until_it_is_changed() {
    let home = installed(None);
    let run = home.path("scripts/read.py");
    let short = run.replace(
        &home.t.app.user_home().canonicalize().unwrap().display().to_string(),
        "~",
    );
    assert!(short.starts_with("~/.waja/"), "{short}");
    let form = home.path("assets/form.txt");
    for good in [
        format!("python3 {run} bill.pdf"),
        format!("python3 '{run}' 'my bill.pdf' --out=out.txt"),
        format!("python3 {short} bill.pdf 2>&1"),
        format!("bash {run}"),
        format!("{run} bill.pdf"),
        // what belongs to the same skill
        format!("python3 {run} {form} bill.pdf"),
        format!("cat {form}"),
        format!("head -n 5 {}", home.path("SKILL.md")),
    ] {
        assert_eq!(home.judged(&good), Some(Reason::Change), "{good}");
    }
    let above = home.path("../../../../apps.json");
    let other = home.path("../other/SKILL.md");
    for bad in [
        format!("python3 {run} > {run}"),
        format!("python3 {run} >> {form}"),
        format!("cp evil.py {run}"),
        format!("python3 -c 'x' {run}"),
        format!("python3 -i {run}"),
        format!("python3 {run} && waja agent save"),
        format!("python3 {run}; ls"),
        format!("python3 {run} | sh"),
        format!("python3 {run} &"),
        format!("(python3 {run})"),
        format!("python3 {run} {above}"),
        format!("python3 {run} --into={above}"),
        format!("python3 {run} {other}"),
        format!("python3 {run} ~/.waja"),
        format!("python3 {run} ~/.waj*/apps.json"),
        format!("python3 {run} \"$HOME/.waja/apps.json\""),
        format!("python3 {run} $(cat a)"),
        format!("X=1 python3 {run}"),
        format!("env python3 {run}"),
        format!("exec python3 {run}"),
        format!("sudo python3 {run}"),
        format!("./python3 {run}"),
        format!("awk -f {run}"),
        format!("sed -i s/1/2/ {run}"),
        format!("sort -o {form} a"),
        format!("rm {run}"),
        format!("cat {form} {above}"),
        format!("ls {}", home.path("..")),
        format!("python3 other.py {form}"),
        format!("cd {} && python3 scripts/read.py", home.skill.display()),
        format!("python3 {}", home.path("scripts/new.py")),
    ] {
        // `env` alone is taken for what prints the environment, which weighs more
        let reason = home.judged(&bad);
        assert!(
            matches!(reason, Some(Reason::Critical | Reason::Secret)),
            "{bad}: {reason:?}"
        );
    }
    fs::write(&run, "print(2)\n").unwrap();
    for command in [format!("python3 {run} bill.pdf"), format!("cat {form}")] {
        assert_eq!(home.judged(&command), Some(Reason::Critical), "{command}");
    }
}

/// What is typed into a program that runs is no command, and a session in the home is one among its files.
#[test]
fn only_a_command_runs_a_script_and_not_from_within_the_home() {
    let home = installed(None);
    let run = home.path("scripts/read.py");
    let typed = json!({"command": format!("python3 {run}"), "input": format!("python3 {run}")});
    assert_eq!(home.asks(typed), Some(Reason::Critical));
    answers(&home.t, &[Allow::Once]);
    home.judged(&format!("cd {}", home.skill.display()));
    assert_eq!(home.judged(&format!("python3 {run}")), Some(Reason::Critical));
    chat::end(&home.t.app).unwrap();
}

#[test]
fn a_file_beside_the_script_that_is_new_or_changed_ends_the_trust() {
    let home = installed(None);
    let command = format!("python3 {}", home.path("scripts/read.py"));
    assert_eq!(home.judged(&command), Some(Reason::Change));
    // the script would load it in place of the one of Python
    let new = home.skill.join("scripts/json.py");
    fs::write(&new, "print(3)\n").unwrap();
    assert_eq!(home.judged(&command), Some(Reason::Critical));
    fs::remove_file(new).unwrap();
    assert_eq!(home.judged(&command), Some(Reason::Change));
    fs::write(home.skill.join("scripts/shared.py"), "print(3)\n").unwrap();
    assert_eq!(home.judged(&command), Some(Reason::Critical));
    fs::remove_file(home.skill.join("scripts/shared.py")).unwrap();
    assert_eq!(home.judged(&command), Some(Reason::Critical), "one is gone");
}

#[test]
fn running_a_script_does_not_count_as_a_change() {
    let home = installed(None);
    let command = format!("python3 {}", home.path("scripts/read.py"));
    fs::create_dir(home.skill.join("scripts/__pycache__")).unwrap();
    fs::write(home.skill.join("scripts/__pycache__/shared.cpython-313.pyc"), "x").unwrap();
    fs::write(home.skill.join(".DS_Store"), "x").unwrap();
    assert_eq!(home.judged(&command), Some(Reason::Change));
}

#[test]
fn a_link_in_the_way_is_followed_before_it_is_trusted() {
    let home = installed(None);
    let work = home.t.app.cwd();
    let link = work.join("tool.py");
    std::os::unix::fs::symlink(home.path("scripts/read.py"), &link).unwrap();
    assert_eq!(home.judged("python3 tool.py"), Some(Reason::Change));
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(home.t.app.home().join("apps.json"), &link).unwrap();
    assert_eq!(
        home.judged(&format!("python3 {} tool.py", home.path("scripts/read.py"))),
        Some(Reason::Critical)
    );
}

#[test]
fn nothing_is_known_of_a_skill_while_the_list_of_them_cannot_be_read() {
    let home = installed(None);
    let command = format!("python3 {}", home.path("scripts/read.py"));
    fs::write(home.t.app.home().join("library.json"), r#"{"v":2}"#).unwrap();
    assert_eq!(home.judged(&command), Some(Reason::Critical));
}

/// A mode treats it as any script that is not in the project.
#[test]
fn each_mode_treats_the_script_as_any_other() {
    let of = |mode, command: &dyn Fn(&Home) -> String| {
        let home = installed(Some(mode));
        let elsewhere = home.t.app.user_home().join("tools");
        fs::create_dir_all(&elsewhere).unwrap();
        fs::write(elsewhere.join("read.py"), "print(1)\n").unwrap();
        let command = command(&home);
        let found = home.judged(&command);
        chat::end(&home.t.app).unwrap();
        found
    };
    for mode in [
        PermissionMode::Auto,
        PermissionMode::Manual,
        PermissionMode::AcceptEdits,
        PermissionMode::Bypass,
        PermissionMode::Plan,
    ] {
        let ours = of(mode, &|home| {
            format!("python3 {} bill.pdf", home.path("scripts/read.py"))
        });
        let any = of(mode, &|home| {
            format!("python3 {}/tools/read.py bill.pdf", home.t.app.user_home().display())
        });
        assert_eq!(ours, any, "{mode:?}");
        assert_ne!(ours, Some(Reason::Critical), "{mode:?}");
        let written = of(mode, &|home| format!("cp a {}", home.path("scripts/read.py")));
        if mode != PermissionMode::Plan {
            assert_eq!(written, Some(Reason::Critical), "{mode:?}");
        }
    }
}

#[test]
fn commands_that_change_the_library_are_critical() {
    for command in [
        "waja library add 0123456789abcdef",
        "waja library check",
        "waja library remove skill/pdf",
        "waja skill save pdf",
        "waja skill delete pdf",
    ] {
        assert_eq!(judged(command), Some(Reason::Critical), "{command}");
    }
    for command in ["waja query library", "waja query skill pdf"] {
        assert_eq!(judged(command), Some(Reason::Change), "{command}");
    }
}

/// An agent that came as a package brings skills of its own. What the user sets for it changes none of them.
#[test]
fn a_script_of_an_agent_of_a_package_is_an_ordinary_command_too() {
    let mut home = installed(None);
    let from = home.t.app.user_home().join("from/agent");
    fs::create_dir_all(from.join("skills/pdf/scripts")).unwrap();
    fs::write(from.join("agent.json"), r#"{"v": 1, "name": "Bills"}"#).unwrap();
    fs::write(from.join("AGENT.md"), "Read bills.\n").unwrap();
    for (path, text) in FILES.iter().filter(|(path, _)| !path.starts_with("assets")) {
        fs::write(from.join("skills/pdf").join(path), text).unwrap();
    }
    let checked = run(library::stage(&home.t.app, from.to_str().unwrap())).unwrap();
    let add = Add {
        hash: checked.hash,
        ..Default::default()
    };
    let id = library::add(&home.t.app, &checked.number, &add).unwrap();
    let agent = home.t.app.home().canonicalize().unwrap().join("agents");
    let agent = agent.join(id.strip_prefix("agent/").unwrap());
    let other = home.path("SKILL.md");
    home.skill = agent.join("skills/pdf");
    let command = format!("python3 {}", home.path("scripts/read.py"));
    assert_eq!(home.judged(&command), Some(Reason::Change));
    for file in ["agent.json", "AGENT.md", "memory.json"] {
        let bad = format!("{command} {}", agent.join(file).display());
        assert_eq!(home.judged(&bad), Some(Reason::Critical), "{bad}");
    }
    assert_eq!(home.judged(&format!("{command} {other}")), Some(Reason::Critical));
    let settings = r#"{"v": 1, "name": "Mine", "files": "read"}"#;
    fs::write(agent.join("agent.json"), settings).unwrap();
    assert_eq!(home.judged(&command), Some(Reason::Change));
    fs::write(home.skill.join("scripts/shared.py"), "print(3)\n").unwrap();
    assert_eq!(home.judged(&command), Some(Reason::Critical));
}
