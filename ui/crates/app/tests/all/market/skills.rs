//! Skills in the marketplace: what a package holds is shown before it is added, and the user writes their own.

use rune::Key;
use waja_app::port::Call;
use waja_app::shell::{Action, Effect};
use waja_app::words;
use waja_protocol::{
    Add, AgentItem, Change, Checked, FoundFile, How, Kind, LibraryItem, Query, SkillDetail, SkillItem, SkillSave,
    Source, Words, encode_query,
};

use super::{enter, focused, on, tabs_to, tells};
use crate::agents::{agents, six};
use crate::drive::{OK, brief, call};
use crate::window::{WIDE, Window, last_call};

const LINK: &str = "https://github.com/example/skills/tree/main/pdf";
const SEARCH: &str = "ค้นหาทักษะ หรือวางลิงก์ GitHub";
const COMMIT: &str = "5b26318d7b0e4f2f9a1c3d5e7f9b1d3f5a7c9e1b";
const HASH: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

fn git() -> Source {
    Source::Git {
        url: "https://github.com/example/skills".into(),
        branch: Some("main".into()),
        folder: "pdf".into(),
        commit: COMMIT.into(),
    }
}

/// One that comes with Waja and is not installed.
fn tasks() -> LibraryItem {
    LibraryItem {
        id: "skill/meeting-tasks".into(),
        kind: Kind::Skill,
        name: "meeting-tasks".into(),
        title: "สรุปประชุมเป็นงาน".into(),
        says: "แยกเรื่องที่ตัดสินใจ".into(),
        english: Some(Words {
            title: "Meeting to tasks".into(),
            says: "Decisions and tasks".into(),
        }),
        group: "general".into(),
        version: "1".into(),
        source: Source::Waja {
            id: "skill/meeting-tasks".into(),
        },
        installed: false,
        edited: false,
        newer: None,
        failed: None,
        agent: None,
    }
}

fn tests() -> LibraryItem {
    LibraryItem {
        id: "skill/write-tests".into(),
        name: "write-tests".into(),
        title: "เขียนเทสต์".into(),
        says: "ล้มก่อนแล้วจึงแก้".into(),
        group: "code".into(),
        ..tasks()
    }
}

/// One of somebody else that is installed.
fn pdf() -> LibraryItem {
    LibraryItem {
        id: "skill/pdf".into(),
        name: "pdf".into(),
        title: "PDF".into(),
        says: "Read a PDF.".into(),
        english: None,
        group: "yours".into(),
        version: "1.2.0".into(),
        source: git(),
        installed: true,
        ..tasks()
    }
}

fn skill(name: &str, title: &str, yours: bool) -> SkillItem {
    SkillItem {
        name: name.into(),
        title: title.into(),
        description: format!("About {title}"),
        yours,
    }
}

fn file(path: &str, text: Option<&str>) -> FoundFile {
    FoundFile {
        path: path.into(),
        size: text.map_or(120_000, str::len) as u64,
        runs: path.ends_with(".py"),
        text: text.map(Into::into),
        unused: false,
    }
}

/// What was found behind the link.
fn found() -> Checked {
    Checked {
        number: "0123456789abcdef".into(),
        hash: HASH.into(),
        kind: Kind::Skill,
        name: "pdf".into(),
        title: "PDF".into(),
        says: "Read a PDF.".into(),
        version: "1.3.0".into(),
        source: git(),
        files: vec![
            file("SKILL.md", Some("---\nname: PDF\n---\nOpen the file.")),
            file("scripts/read.py", Some("print(1)\n")),
            file("font.ttf", None),
        ],
        apps: vec![],
        settings: None,
        replaces: None,
        changes: vec![],
        edited: false,
        same: None,
    }
}

/// The same as a newer one of what is installed.
fn newer() -> Checked {
    let change = |path: &str, how| Change { path: path.into(), how };
    Checked {
        replaces: Some("skill/pdf".into()),
        changes: vec![change("SKILL.md", How::Changed), change("old.md", How::Removed)],
        ..found()
    }
}

fn library(items: Vec<LibraryItem>) -> String {
    encode_query(&Query::Library(items))
}

fn skills(all: Vec<SkillItem>) -> String {
    encode_query(&Query::Skills(all))
}

fn checked(found: &Checked) -> String {
    encode_query(&Query::Checked(Box::new(found.clone())))
}

fn whole(item: SkillItem, text: &str) -> String {
    whole_in("/home/me/.waja", item, text)
}

fn whole_in(root: &str, item: SkillItem, text: &str) -> String {
    encode_query(&Query::Skill(Box::new(SkillDetail {
        folder: format!("{root}/skills/{}", item.name),
        item,
        text: text.into(),
        hash: "abc123".into(),
        files: vec!["SKILL.md".into(), "notes.md".into()],
    })))
}

/// The six agents, of which one has only these skills.
fn some_skills(names: &[&str]) -> Vec<AgentItem> {
    let mut all = six();
    let one = all.iter_mut().find(|agent| agent.id == "researcher").unwrap();
    one.settings.skills = Some(names.iter().map(|name| name.to_string()).collect());
    all
}

/// The tab of the skills, once `waja` has told of these. Gives what was called then, too.
fn opens(size: (f32, f32), items: Vec<LibraryItem>, all: Vec<SkillItem>) -> (Window, Vec<Effect>) {
    let mut w = Window::new(size, vec![]);
    w.agents(Ok(&agents(some_skills(&["pdf"]))));
    w.did();
    w.button("เพิ่มเครื่องมือ");
    w.press("menuitem", "Marketplace");
    tells(&mut w, vec![]);
    w.press("radio", "ทักษะ · Marketplace");
    let effects = answers(&mut w, items, all);
    (w, effects)
}

/// `waja` answers which packages and skills there are. Gives what is called because of that.
fn answers(w: &mut Window, items: Vec<LibraryItem>, all: Vec<SkillItem>) -> Vec<Effect> {
    let effects = w.did();
    w.answer(call(&effects, "query library"), Ok(&library(items)));
    w.answer(call(&effects, "query skills"), Ok(&skills(all)));
    w.settle();
    w.did()
}

fn page() -> Window {
    opens(WIDE, vec![tasks(), tests()], vec![skill("report", "Report", true)]).0
}

/// The page once this was found behind the link.
fn shows(found: &Checked) -> Window {
    let mut w = page();
    w.fills(SEARCH, LINK);
    w.button("ตรวจลิงก์นี้");
    let effects = w.did();
    w.answer(call(&effects, &format!("check {LINK}")), Ok(&checked(found)));
    w.settle();
    w.did();
    w
}

/// The page of an installed package whose newer one was asked for.
fn updates(found: &Checked) -> Window {
    let item = LibraryItem {
        newer: Some("9c1b2d3".into()),
        edited: found.edited,
        ..pdf()
    };
    let (mut w, _) = opens(WIDE, vec![item], vec![skill("pdf", "PDF", true)]);
    w.button("อัปเดต · PDF");
    let effects = w.did();
    w.answer(call(&effects, "check update skill/pdf"), Ok(&checked(found)));
    w.settle();
    w.did();
    w
}

fn added(effects: &[Effect]) -> (u64, String, Add) {
    let found = effects.iter().find_map(|effect| match effect {
        Effect::Call {
            call,
            what: Call::AddPackage { number, add },
            ..
        } => Some((*call, number.clone(), add.clone())),
        _ => None,
    });
    found.unwrap_or_else(|| panic!("nothing is added: {:?}", brief(effects)))
}

fn saved(effects: &[Effect]) -> (u64, Option<String>, SkillSave) {
    let found = effects.iter().find_map(|effect| match effect {
        Effect::Call {
            call,
            what: Call::SaveSkill { name, save },
            ..
        } => Some((*call, name.clone(), save.clone())),
        _ => None,
    });
    found.unwrap_or_else(|| panic!("nothing is saved: {:?}", brief(effects)))
}

// ---- the list ----

#[test]
fn the_skills_are_told_with_who_has_them() {
    let edited = LibraryItem {
        edited: true,
        newer: Some("9c1b2d3".into()),
        ..pdf()
    };
    let all = vec![skill("pdf", "PDF", true), skill("report", "Report", true)];
    let (w, _) = opens(WIDE, vec![tasks(), tests(), edited], all);
    assert!(w.says_it("คำแนะนำที่สอนเอเจนต์ให้ทำงานแบบหนึ่ง"));
    let tops = [
        "ทักษะของคุณ",
        "PDF",
        "งานทั่วไป",
        "สรุปประชุมเป็นงาน",
        "พัฒนาโปรแกรม",
        "เขียนเทสต์",
    ];
    let tops = tops.map(|text| w.place(text)[1]);
    assert!(tops.is_sorted(), "{tops:?}");
    // five agents use every skill, and one has this one
    for says in ["6 ตัวใช้อยู่", "5 ตัวใช้อยู่", "แก้แล้ว", "มีรุ่นใหม่ 9c1b2d3"]
    {
        assert!(w.says_it(says), "{says}: {:?}", w.texts());
    }
    assert!(w.has_button("เพิ่ม · สรุปประชุมเป็นงาน") && w.has_button("อัปเดต · PDF"));
    assert!(!w.has_button("เพิ่ม · PDF"));
}

#[test]
fn a_word_and_a_source_narrow_the_list() {
    let all = vec![skill("pdf", "PDF", true), skill("report", "Report", true)];
    let (mut w, _) = opens(WIDE, vec![tasks(), tests(), pdf()], all);
    w.press("radio", "มากับ Waja · ที่มา");
    assert!(w.says_it("สรุปประชุมเป็นงาน") && !w.says_it("PDF") && !w.says_it("Report"));
    w.press("radio", "ภายนอก · ที่มา");
    assert!(w.says_it("PDF") && !w.says_it("สรุปประชุมเป็นงาน") && !w.says_it("Report"));
    w.press("radio", "ทั้งหมด · ที่มา");
    w.fills(SEARCH, "REPO");
    assert!(w.has_button("Report") && !w.has_button("PDF"));
    assert!(!w.has_button("ตรวจลิงก์นี้"), "a word is no link");
    w.fills(SEARCH, "nothing like it");
    assert!(w.says_it("ไม่พบทักษะที่ตรงกัน"), "{:?}", w.texts());
}

#[test]
fn the_page_works_without_the_net() {
    let local = vec![skill("pdf", "PDF", true)];
    let (mut w, effects) = opens(WIDE, vec![tasks(), pdf()], local.clone());
    assert_eq!(brief(&effects), ["news"]);
    w.announced();
    w.answer(last_call(&effects), Err("Could not resolve host"));
    w.settle();
    assert!(w.has_button("PDF") && w.has_button("เพิ่ม · สรุปประชุมเป็นงาน"));
    assert!(w.says_it("ดูรุ่นใหม่ไม่ได้") && !w.says_it("Could not resolve host"));
    assert!(w.announced().is_empty(), "nobody has asked for it");
    w.button(words::AGAIN);
    let effects = w.did();
    assert_eq!(brief(&effects), ["news"]);
    let one = LibraryItem {
        failed: Some("The repository did not answer in time".into()),
        ..pdf()
    };
    w.answer(last_call(&effects), Ok(&library(vec![one])));
    w.settle();
    assert!(w.says_it("ดูรุ่นใหม่ไม่ได้"), "{:?}", w.texts());

    // it is asked once in ten minutes, and what was told stays
    w.button(words::AGAIN);
    let one = LibraryItem {
        newer: Some("9c1b2d3".into()),
        ..pdf()
    };
    let effects = w.did();
    w.answer(last_call(&effects), Ok(&library(vec![one])));
    w.settle();
    assert!(w.has_button("อัปเดต · PDF") && !w.says_it("ดูรุ่นใหม่ไม่ได้"));
    let again = |w: &mut Window| {
        w.press("radio", "แอป · Marketplace");
        w.press("radio", "ทักษะ · Marketplace");
        answers(w, vec![tasks(), pdf()], local.clone())
    };
    assert!(brief(&again(&mut w)).is_empty());
    assert!(w.has_button("อัปเดต · PDF"));
    w.later(601.);
    assert_eq!(brief(&again(&mut w)), ["news"]);
}

#[test]
fn nobody_is_asked_for_news_of_what_comes_with_waja() {
    let ours = LibraryItem {
        installed: true,
        ..tasks()
    };
    let (_, effects) = opens(WIDE, vec![ours], vec![skill("meeting-tasks", "Tasks", true)]);
    assert!(brief(&effects).is_empty());
}

// ---- what is found behind a link ----

#[test]
fn a_link_is_checked_and_shown_before_it_is_added() {
    let mut w = page();
    w.fills(SEARCH, LINK);
    assert!(w.has_button("Report"), "a link hides nothing");
    w.key(Key::Enter);
    w.settle();
    let effects = w.did();
    assert_eq!(brief(&effects), [format!("check {LINK}")]);
    assert!(w.says_it("กำลังตรวจ"), "{:?}", w.texts());
    w.answer(last_call(&effects), Ok(&checked(&found())));
    w.settle();
    for says in [
        "ภายนอก ยังไม่มีใครตรวจ",
        "github.com/example/skills/pdf · รุ่น 1.3.0 · 5b26318",
        "ไฟล์ที่จะเพิ่ม",
        "scripts/read.py",
        "รันโค้ดได้",
        "ตรวจแล้ว",
        "ไม่พบคีย์หรือรหัสผ่านในไฟล์",
        "ไม่มีไฟล์ที่ชี้ออกนอกโฟลเดอร์",
        "มีสคริปต์ 1 ไฟล์ อ่านก่อนเพิ่ม",
        "ให้ใครใช้",
        "ได้อยู่แล้ว ใช้ทุกทักษะ",
        "ทักษะไม่ให้สิทธิ์ใหม่กับเอเจนต์",
    ] {
        assert!(w.says_it(says), "{says}: {:?}", w.texts());
    }
    assert!(w.has("switch", "นักวิจัย") && !w.has("switch", "หัวหน้าทีม"));
    assert!(!on(&w, "นักวิจัย"));
    assert!(brief(&w.did()).is_empty(), "nothing is added yet");
    w.button(words::CANCEL);
    assert!(!w.says_it("ไฟล์ที่จะเพิ่ม") && w.has("textbox", SEARCH));
    assert!(brief(&w.did()).is_empty());
}

#[test]
fn one_of_waja_is_shown_too() {
    let mut w = page();
    w.button("เพิ่ม · สรุปประชุมเป็นงาน");
    let effects = w.did();
    let ours = Checked {
        title: "Meeting to tasks".into(),
        source: tasks().source,
        files: vec![file("SKILL.md", Some("Read the notes."))],
        ..found()
    };
    w.answer(call(&effects, "check waja:skill/meeting-tasks"), Ok(&checked(&ours)));
    w.settle();
    assert!(w.has("heading", "สรุปประชุมเป็นงาน"), "{:?}", w.texts());
    assert!(!w.says_it("ภายนอก ยังไม่มีใครตรวจ") && !w.says_it("อ่านก่อนเพิ่ม"));
}

#[test]
fn every_file_can_be_read_before_it_is_added() {
    let mut w = shows(&found());
    w.button("ดู · scripts/read.py");
    assert!(w.says_it("print(1)"), "{:?}", w.texts());
    assert!(!w.has_button("เพิ่มทักษะ"), "this shows a file, and nothing is added here");
    w.key(Key::Escape);
    w.settle();
    assert!(w.has_button("เพิ่มทักษะ"), "back to the package: {:?}", w.texts());
    w.button("ดู · font.ttf");
    assert!(
        w.says_it("เปิดไม่ได้ ไม่ใช่ข้อความหรือยาวเกิน 64 KB") && w.says_it("117 KB"),
        "{:?}",
        w.texts()
    );
    w.button("กลับ");
    w.button("ดู · SKILL.md");
    assert!(w.says_it("Open the file."));
    assert!(brief(&w.did()).is_empty());
}

#[test]
fn what_is_shown_as_text_runs_nothing_and_hides_nothing() {
    let text = "# Head\n[a link](https://evil.example)\nhttps://evil.example\nrm \u{202e}x\u{200b}y\n<b>bold</b>\n";
    let odd = Checked {
        title: "PDF\u{202e}".into(),
        files: vec![file("SKILL.md", Some(text)), file("a\u{200b}.md", Some(""))],
        ..found()
    };
    let mut w = shows(&odd);
    assert!(w.says_it("PDF\\u{202e}"), "{:?}", w.texts());
    assert!(w.says_it("a\\u{200b}.md"));
    w.button("ดู · SKILL.md");
    for says in [
        "# Head",
        "[a link](https://evil.example)",
        "\\u{202e}x\\u{200b}y",
        "<b>bold</b>",
    ] {
        assert!(w.says_it(says), "{says}: {:?}", w.texts());
    }
    assert!(!w.all().iter().any(|e| e.role == "link"));
    w.button("กลับ");
    w.button("ดู · a\\u{200b}.md");
    assert!(w.says_it("ไฟล์นี้ว่างเปล่า"));
    assert!(brief(&w.did()).is_empty());
}

/// Every reason that `waja` has for not taking a package, as `crates/ext/src/library` tells it, and what the
/// user reads.
const REFUSED: [(&str, &str); 24] = [
    ("The package has more than 200 files", "มีไฟล์มากกว่า 200 ไฟล์"),
    ("The package is larger than 5 MB", "ใหญ่เกิน 5 MB"),
    (
        "The package has a link, which could lead out of it: a.md",
        "มีไฟล์ที่ชี้ไปที่อื่น: a.md",
    ),
    (
        "The package has a name that Waja does not write: a:b",
        "มีชื่อไฟล์ที่ Waja ไม่เขียนลงเครื่อง: a:b",
    ),
    (
        "The package has two names that a disk can take for one: a.md and A.md",
        "มีสองชื่อที่ดิสก์อาจนับเป็นชื่อเดียวกัน: a.md and A.md",
    ),
    (
        "The package seems to hold a key or a password: .env",
        "ดูเหมือนมีคีย์หรือรหัสผ่านในไฟล์: .env",
    ),
    (
        "The package has a file that is kept elsewhere (Git LFS): a.bin",
        "มีไฟล์ที่เก็บไว้ที่อื่น (Git LFS): a.bin",
    ),
    (
        "The folder has no SKILL.md and no agent.json",
        "ไม่มี SKILL.md หรือ agent.json ในโฟลเดอร์นี้",
    ),
    (
        "The package cannot be used: SKILL.md is empty",
        "ใช้แพ็กเกจนี้ไม่ได้: SKILL.md is empty",
    ),
    (
        "The repository has no branch and no tag for this link: man/pdf",
        "ที่เก็บนี้ไม่มี branch หรือ tag ตามลิงก์: man/pdf",
    ),
    ("The repository has no folder pdf", "ที่เก็บนี้ไม่มีโฟลเดอร์ pdf"),
    (
        "There is no repository at this link that everybody can read",
        "ไม่พบที่เก็บที่เปิดให้ทุกคนอ่านตามลิงก์นี้",
    ),
    (
        "The repository could not be read: fatal: odd",
        "อ่านที่เก็บไม่ได้: fatal: odd",
    ),
    (
        "The repository holds more than the 20 MB that Waja takes of one",
        "ที่เก็บนี้ใหญ่เกิน 20 MB",
    ),
    ("The repository did not answer in time", "ที่เก็บไม่ตอบในเวลาที่กำหนด"),
    ("The repository does not hold what it named", "ที่เก็บนี้ส่งข้อมูลมาไม่ครบ"),
    (
        "The repository has a name that is no text",
        "มีชื่อไฟล์ที่ Waja ไม่เขียนลงเครื่อง",
    ),
    (
        "This needs git, which is not here. Install it with xcode-select --install",
        "ต้องมี git ในเครื่องก่อน ติดตั้งด้วย xcode-select --install",
    ),
    ("There is no folder /work/pdf", "ไม่พบโฟลเดอร์ /work/pdf"),
    (
        "Waja uses this folder already: /home/me/.waja/skills/pdf",
        "Waja ใช้โฟลเดอร์นี้อยู่แล้ว: /home/me/.waja/skills/pdf",
    ),
    (
        "Give a link such as https://github.com/owner/repository/tree/main/folder, or a folder of this computer",
        "ใช้ลิงก์แบบ https://github.com/เจ้าของ/ที่เก็บ/tree/main/โฟลเดอร์ หรือโฟลเดอร์ในเครื่องนี้",
    ),
    ("Unknown package: skill/pdf", "ไม่พบแพ็กเกจนี้แล้ว: skill/pdf"),
    (
        "library.json cannot be used: expected a value",
        "อ่าน library.json ไม่ได้: expected a value",
    ),
    (
        "/home/me/.waja/library is a symlink",
        "/home/me/.waja/library เป็นทางลัดไปที่อื่น",
    ),
];

#[test]
fn a_refused_package_says_why_in_the_words_of_the_user() {
    let mut w = page();
    for (why, says) in REFUSED {
        w.fills(SEARCH, LINK);
        w.button("ตรวจลิงก์นี้");
        let effects = w.did();
        w.announced();
        w.answer(last_call(&effects), Err(why));
        w.settle();
        assert!(w.says_it(says), "{why}: {:?}", w.texts());
        assert!(!w.says_it("The "), "{why}: {:?}", w.texts());
        assert!(w.announced().iter().any(|told| told.contains(says)), "{why}");
        assert!(!w.has_button("เพิ่มทักษะ"));
    }
    // what is wrong with the link goes when another one is typed
    w.fills(SEARCH, "pdf");
    assert!(!w.says_it("เป็นทางลัดไปที่อื่น"));
}

#[test]
fn a_check_can_be_given_up() {
    let mut w = page();
    w.fills(SEARCH, LINK);
    w.button("ตรวจลิงก์นี้");
    let effects = w.did();
    w.button(words::CANCEL);
    w.answer(last_call(&effects), Ok(&checked(&found())));
    w.settle();
    assert!(!w.has_button("เพิ่มทักษะ") && !w.says_it("กำลังตรวจ"));
}

// ---- adding ----

#[test]
fn adding_sends_the_hash_that_was_shown() {
    let mut w = shows(&found());
    assert_ne!(focused(&w), "เพิ่มทักษะ");
    w.press("switch", "นักวิจัย");
    assert!(on(&w, "นักวิจัย"));
    w.button("เพิ่มทักษะ");
    let effects = w.did();
    let (call, number, add) = added(&effects);
    assert_eq!(number, "0123456789abcdef");
    assert_eq!((add.hash.as_str(), add.keep, add.files), (HASH, None, None));
    assert_eq!(add.agents, ["researcher"]);
    w.button("เพิ่มทักษะ");
    assert!(brief(&w.did()).is_empty(), "it is added once");
    w.announced();
    w.answer(call, Ok(&library(vec![pdf()])));
    w.settle();
    assert!(!w.says_it("ไฟล์ที่จะเพิ่ม"));
    assert!(w.announced().iter().any(|told| told == "เพิ่ม PDF แล้ว"));
    let all = vec![skill("report", "Report", true), skill("pdf", "PDF", true)];
    let effects = w.did();
    assert_eq!(brief(&effects), ["query library", "query skills", "query agents"]);
    w.answer(
        super::call(&effects, "query library"),
        Ok(&library(vec![tasks(), pdf()])),
    );
    w.answer(super::call(&effects, "query skills"), Ok(&skills(all)));
    w.settle();
    assert!(w.has_button("PDF") && !w.says_it(LINK), "the link is done with");
}

#[test]
fn a_press_that_was_on_its_way_adds_nothing() {
    let mut w = page();
    w.fills(SEARCH, LINK);
    w.button("ตรวจลิงก์นี้");
    let effects = w.did();
    w.answer(last_call(&effects), Ok(&checked(&found())));
    for _ in 0..12 {
        w.frame();
    }
    w.click("button", "เพิ่มทักษะ");
    assert!(brief(&w.did()).is_empty(), "nobody can have read it yet");
    w.settle();
    w.button("เพิ่มทักษะ");
    added(&w.did());
}

#[test]
fn only_the_last_check_is_shown() {
    let mut w = page();
    w.fills(SEARCH, LINK);
    w.button("ตรวจลิงก์นี้");
    let given_up = last_call(&w.did());
    w.button(words::CANCEL);
    w.button("ตรวจลิงก์นี้");
    let wanted = last_call(&w.did());
    let other = Checked {
        title: "Other".into(),
        ..found()
    };
    w.answer(given_up, Ok(&checked(&other)));
    w.settle();
    assert!(w.says_it("กำลังตรวจ") && !w.says_it("Other"), "{:?}", w.texts());
    w.answer(wanted, Ok(&checked(&found())));
    w.settle();
    assert!(w.has("heading", "PDF"));
    w.button(words::CANCEL);

    // nor does one come when nobody waits any more
    w.button("ตรวจลิงก์นี้");
    let left = last_call(&w.did());
    w.press("radio", "แอป · Marketplace");
    w.answer(left, Ok(&checked(&found())));
    w.press("radio", "ทักษะ · Marketplace");
    assert!(!w.has("heading", "PDF"), "{:?}", w.texts());
}

#[test]
fn what_is_not_added_says_why_where_it_was_read() {
    let mut w = shows(&found());
    w.button("เพิ่มทักษะ");
    let (call, ..) = added(&w.did());
    w.answer(call, Err("There are too many packages called pdf"));
    w.settle();
    assert!(
        w.says_it("มีแพ็กเกจชื่อนี้มากเกินไป: pdf") && w.has_button("เพิ่มทักษะ"),
        "{:?}",
        w.texts()
    );
}

#[test]
fn an_old_check_is_done_again() {
    for (why, says) in [
        ("The check is too old. Check it again", "ตรวจไว้นานเกินไป ตรวจใหม่อีกครั้ง"),
        (
            "The package is not the one that was shown. Check it again",
            "ของที่ตรวจไว้เปลี่ยนไปแล้ว ตรวจใหม่อีกครั้ง",
        ),
        (
            "What is installed was changed since the check. Check it again",
            "ของที่ติดตั้งไว้เปลี่ยนไปหลังตรวจ ตรวจใหม่อีกครั้ง",
        ),
    ] {
        let mut w = shows(&found());
        w.button("เพิ่มทักษะ");
        let (call, ..) = added(&w.did());
        w.answer(call, Err(why));
        w.settle();
        assert!(w.says_it(says), "{:?}", w.texts());
        assert!(!w.has_button("เพิ่มทักษะ"), "that would fail again");
        assert_eq!(brief(&w.did()), ["query library"], "it may be there all the same");
        w.button("ตรวจใหม่");
        let effects = w.did();
        assert_eq!(brief(&effects), [format!("check {LINK}")]);
        let other = Checked {
            number: "fedcba9876543210".into(),
            ..found()
        };
        w.answer(last_call(&effects), Ok(&checked(&other)));
        w.settle();
        w.button("เพิ่มทักษะ");
        assert_eq!(added(&w.did()).1, "fedcba9876543210");
    }
}

#[test]
fn what_is_installed_already_is_not_added_twice() {
    let same = Checked {
        same: Some("skill/pdf".into()),
        ..found()
    };
    let w = shows(&same);
    assert!(w.says_it("มีทักษะนี้อยู่แล้ว"), "{:?}", w.texts());
    assert!(!w.has_button("เพิ่มทักษะ") && w.has_button("ปิด"));
    let w = updates(&Checked {
        same: Some("skill/pdf".into()),
        ..newer()
    });
    assert!(w.says_it("เป็นรุ่นล่าสุดแล้ว"), "{:?}", w.texts());
}

// ---- a newer one ----

#[test]
fn an_update_shows_what_changes() {
    let mut w = updates(&newer());
    assert!(w.says_it("สิ่งที่เปลี่ยน"), "{:?}", w.texts());
    assert!(w.says_it("old.md") && w.says_it("ลบ") && w.says_it("แก้"));
    assert!(!w.says_it("ให้ใครใช้"), "whoever has it keeps it");
    w.button("อัปเดตทักษะ");
    let (_, _, add) = added(&w.did());
    assert_eq!((add.keep, add.agents.len()), (None, 0));
}

#[test]
fn what_the_user_changed_is_kept_unless_they_say_so() {
    let edited = Checked {
        edited: true,
        ..newer()
    };
    for (button, keep) in [("เก็บของฉัน", true), ("ใช้ของใหม่", false)] {
        let mut w = updates(&edited);
        assert!(
            w.says_it("คุณแก้ไว้") && w.says_it("ของเดิมจะถูกเก็บเป็นสำเนา"),
            "{:?}",
            w.texts()
        );
        assert!(!w.has_button("อัปเดตทักษะ"));
        w.button(button);
        assert_eq!(added(&w.did()).2.keep, Some(keep));
    }
}

// ---- the own ones ----

#[test]
fn a_skill_is_written_changed_and_deleted() {
    let mut w = page();
    w.button("เขียนทักษะ");
    assert_eq!(focused(&w), "ชื่อ");
    w.button(words::SAVE);
    assert!(w.says_it("ต้องมีชื่อ") && brief(&w.did()).is_empty());
    w.fills("ชื่อ", "Weekly");
    w.fills("คำอธิบาย", "Sums up a week");
    w.fills("คำแนะนำ", "Read the notes.");
    w.button(words::SAVE);
    let (call, name, save) = saved(&w.did());
    assert_eq!(name, None);
    assert_eq!(
        (&*save.title, &*save.says, &*save.text, &save.hash),
        ("Weekly", "Sums up a week", "Read the notes.", &None)
    );
    let weekly = skill("weekly", "Weekly", true);
    w.announced();
    w.answer(call, Ok(&whole(weekly.clone(), "Read the notes.")));
    w.settle();
    assert!(w.announced().iter().any(|told| told == "บันทึกทักษะแล้ว"));
    assert!(w.has("heading", "Marketplace"), "back to the list: {:?}", w.texts());
    answers(&mut w, vec![tasks()], vec![weekly.clone()]);

    // it is read when it is opened, and saved over what was read
    w.button("Weekly");
    let effects = w.did();
    w.answer(
        super::call(&effects, "query skill weekly"),
        Ok(&whole(weekly.clone(), "Read the notes.")),
    );
    w.settle();
    assert!(w.says_it("Read the notes.") && w.says_it("notes.md"), "{:?}", w.texts());
    w.fills("คำแนะนำ", "Read them twice.");
    w.button(words::SAVE);
    let (call, name, save) = saved(&w.did());
    assert_eq!(name.as_deref(), Some("weekly"));
    assert_eq!(save.hash.as_deref(), Some("abc123"));
    w.answer(call, Err("The skill was changed since it was read; read it again"));
    w.settle();
    assert!(w.says_it("มีการแก้ทักษะนี้จากที่อื่น") && w.says_it("Read them twice."));
    assert_eq!(
        brief(&w.did()),
        ["query library", "query skills"],
        "it may be there all the same"
    );

    // it goes only after its agents were named
    w.button("ลบทักษะ");
    assert!(brief(&w.did()).is_empty());
    assert!(w.says_it("ลบทักษะ Weekly ไหม"), "{:?}", w.texts());
    assert!(w.says_it("สำเนาอยู่ที่ ~/.waja/library/kept"));
    assert!(w.says_it("เอเจนต์ที่ใช้อยู่") && w.says_it("หัวหน้าทีม"));
    w.click("button", "ลบทักษะ");
    w.settle();
    let effects = w.did();
    assert_eq!(brief(&effects), ["delete skill weekly"]);
    w.answer(last_call(&effects), Ok(OK));
    w.settle();
    answers(&mut w, vec![tasks()], vec![]);
    assert!(w.has("heading", "Marketplace") && !w.has_button("Weekly"));
}

#[test]
fn the_copy_of_a_skill_is_in_the_home_wherever_the_skill_is() {
    // in the home itself, and in the folder of earlier versions that is a link of the user
    for root in ["/home/me/.waja", "/home/me/.waja/config/.waja"] {
        let weekly = skill("weekly", "Weekly", true);
        let (mut w, _) = opens(WIDE, vec![], vec![weekly.clone()]);
        w.button("Weekly");
        let effects = w.did();
        w.answer(
            call(&effects, "query skill weekly"),
            Ok(&whole_in(root, weekly, "Read the notes.")),
        );
        w.settle();
        w.button("ลบทักษะ");
        assert!(w.says_it("สำเนาอยู่ที่ ~/.waja/library/kept"), "{root}: {:?}", w.texts());
    }
}

/// A description of somebody else may be longer than one that is written here, and need not be cut for that.
#[test]
fn a_long_description_that_was_not_changed_is_no_obstacle() {
    let long = "a ".repeat(400) + "z";
    let mut item = skill("bills", "Bills", true);
    item.description = long.clone();
    let (mut w, _) = opens(WIDE, vec![], vec![item.clone()]);
    w.button("Bills");
    let effects = w.did();
    w.answer(call(&effects, "query skill bills"), Ok(&whole(item, "Old.")));
    w.settle();
    w.fills("คำแนะนำ", "New.");
    w.button(words::SAVE);
    assert_eq!(saved(&w.did()).2.says, long);
}

#[test]
fn a_skill_of_another_place_is_only_read() {
    let theirs = skill("review", "Review", false);
    let (mut w, _) = opens(WIDE, vec![], vec![theirs.clone()]);
    w.button("Review");
    let effects = w.did();
    w.answer(
        super::call(&effects, "query skill review"),
        Ok(&whole(theirs, "Look at it.")),
    );
    w.settle();
    assert!(w.says_it("Look at it.") && w.says_it("แก้ที่นี่ไม่ได้"), "{:?}", w.texts());
    assert!(!w.has_button(words::SAVE) && !w.has_button("ลบทักษะ"));
}

#[test]
fn what_was_typed_is_not_lost_without_a_word() {
    const LEAVE: &str = "ทิ้งสิ่งที่แก้ไว้ไหม";
    let mut w = page();
    w.button("เขียนทักษะ");
    w.fills("ชื่อ", "Weekly");
    for leaves in ["กลับ", "สร้างแชทใหม่", "เอเจนต์", "Marketplace"] {
        w.button(leaves);
        assert!(w.says_it(LEAVE), "{leaves}: {:?}", w.texts());
        w.button("แก้ต่อ");
        assert!(w.says_it("Weekly"));
    }
    let mut asks = false;
    w.rt.update(|s, _| asks = s.asks_to_close());
    w.settle();
    assert!(asks);
    w.button("แก้ต่อ");
    w.did();
    w.act(Action::AskQuit);
    w.settle();
    assert!(w.says_it(LEAVE) && !brief(&w.did()).contains(&"quit".into()));
    w.button("แก้ต่อ");
    w.button("กลับ");
    w.button("ทิ้ง");
    assert!(w.has("heading", "Marketplace") && !w.has("textbox", "ชื่อ"));
    w.button("เขียนทักษะ");
    w.button("เอเจนต์");
    assert!(!w.says_it(LEAVE), "nothing was typed");
}

// ---- all of it ----

#[test]
fn all_of_it_works_with_the_keyboard_alone() {
    let mut w = page();
    tabs_to(&mut w, SEARCH);
    w.types_anywhere(LINK);
    w.key(Key::Enter);
    w.settle();
    let effects = w.did();
    w.answer(last_call(&effects), Ok(&checked(&found())));
    w.settle();
    enter(&mut w, "ดู · SKILL.md");
    assert_eq!(focused(&w), "กลับ");
    w.key(Key::Enter);
    w.settle();
    assert_eq!(focused(&w), "ดู · SKILL.md", "where they were");
    enter(&mut w, "นักวิจัย");
    enter(&mut w, "เพิ่มทักษะ");
    let (call, _, add) = added(&w.did());
    assert_eq!(add.agents, ["researcher"]);
    w.answer(call, Ok(&library(vec![pdf()])));
    w.settle();
    answers(&mut w, vec![tasks(), pdf()], vec![skill("pdf", "PDF", true)]);
    enter(&mut w, "เขียนทักษะ");
    assert_eq!(focused(&w), "ชื่อ");
    w.key(Key::Escape);
    w.settle();
    assert_eq!(focused(&w), "เขียนทักษะ");
    enter(&mut w, "เพิ่ม · สรุปประชุมเป็นงาน");
    assert_eq!(brief(&w.did()), ["check waja:skill/meeting-tasks"]);
    w.key(Key::Escape);
    w.settle();
    assert!(!w.says_it("กำลังตรวจ"), "{:?}", w.texts());
}

#[test]
fn long_names_fit_a_small_window() {
    let long = "ทักษะสำหรับสรุปรายงานยอดขายรายสาขาและภาคทั้งหมดของบริษัท";
    let named = LibraryItem {
        title: long.into(),
        newer: Some("9c1b2d3".into()),
        edited: true,
        ..pdf()
    };
    let deep = "references/a-folder-with-a-name-that-is-longer-than-the-window/and-a-file-in-it.md";
    let odd = Checked {
        title: long.into(),
        files: vec![file(deep, Some("text")), file("run.py", Some("x"))],
        ..found()
    };
    for (width, height) in [WIDE, (360., 780.)] {
        let (mut w, _) = opens(
            (width, height),
            vec![named.clone(), tasks()],
            vec![skill("pdf", long, true)],
        );
        let fits = |w: &Window| {
            let pressed = ["button", "radio", "switch", "textbox"];
            for e in w.all().into_iter().filter(|e| pressed.contains(&e.role)) {
                let [x, _, wide, _] = e.rect;
                assert!(
                    x >= 0. && x + wide <= width + 0.5,
                    "{:?} at {x} + {wide}",
                    e.accessible_name
                );
            }
        };
        fits(&w);
        w.fills(SEARCH, LINK);
        w.button("ตรวจลิงก์นี้");
        let effects = w.did();
        w.answer(call(&effects, &format!("check {LINK}")), Ok(&checked(&odd)));
        w.settle();
        fits(&w);
        w.button(&format!("ดู · {deep}"));
        fits(&w);
        w.button("กลับ");
        w.button("เพิ่มทักษะ");
        added(&w.did());
    }
}
