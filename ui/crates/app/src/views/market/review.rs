//! What a package holds, shown before it is added: every file of it can be read, and nothing in it is drawn as
//! anything but text.
use super::{
    skills::{care, has_skill, says_of, seen_agents, tile, title_of},
    tag, title,
};
use crate::{
    language::Language,
    look::{self, Ground},
    shell::{Action, Check, Wanted},
    swarm::Status,
    views::{
        agents, art,
        dashboard::accent,
        panel::viewer::whole,
        parts::{self, Kind, icons, lines, small, strong},
        setup::switch,
        still, talk,
        window::Screen,
    },
    words,
};
use rune::{Color, El, Icon, ScrollSpec, Tx, col, el, memo, row, text};
use rune_kit::{Dialog, ScrollBar, diff::FileDiff};
use std::sync::Arc;
use waja_protocol::{Add, Checked, Files, FoundFile, How, LibraryItem, Source};

const DIALOG: &str = "package";
/// The buttons that add it. No press counts that was meant for something else.
const ADD: &str = "package-add";
const KEEP: &str = "package-keep";
const TAKE: &str = "package-take";
const BACK: &str = "package-back";

const WIDEST: f32 = 680.;
/// From this width on who gets it stands beside its files.
const TWO: f32 = 560.;
const BESIDE: f32 = 248.;
/// So many rows of files are seen, and the others are scrolled to.
const FILES: f32 = 8.5;
const FILE: f32 = 32.;

/// A file of a package that is read.
pub(in crate::views) struct File {
    path: String,
    size: u64,
    /// `None` when it cannot be shown, and then what is in it, if anything is.
    text: Option<Option<Arc<[FileDiff]>>>,
}

impl File {
    pub(super) fn of(file: &FoundFile) -> File {
        File {
            path: file.path.clone(),
            size: file.size,
            text: file.text.as_deref().map(|text| whole(&file.path, text)),
        }
    }
}

/// Why something was not done with a package, by how `waja` begins it. What it says behind that is told too.
const REASONS: [(&str, &str); 25] = [
    ("The package has more than 200 files", "มีไฟล์มากกว่า 200 ไฟล์"),
    ("The package is larger than 5 MB", "ใหญ่เกิน 5 MB"),
    ("The package has a link, which could lead out of it", "มีไฟล์ที่ชี้ไปที่อื่น"),
    (
        "The package has a name that Waja does not write",
        "มีชื่อไฟล์ที่ Waja ไม่เขียนลงเครื่อง",
    ),
    (
        "The package has two names that a disk can take for one",
        "มีสองชื่อที่ดิสก์อาจนับเป็นชื่อเดียวกัน",
    ),
    (
        "The package seems to hold a key or a password",
        "ดูเหมือนมีคีย์หรือรหัสผ่านในไฟล์",
    ),
    (
        "The package has a file that is kept elsewhere (Git LFS)",
        "มีไฟล์ที่เก็บไว้ที่อื่น (Git LFS)",
    ),
    (
        "The folder has no SKILL.md and no agent.json",
        "ไม่มี SKILL.md หรือ agent.json ในโฟลเดอร์นี้",
    ),
    ("The package cannot be used", "ใช้แพ็กเกจนี้ไม่ได้"),
    (
        "The repository has no branch and no tag for this link",
        "ที่เก็บนี้ไม่มี branch หรือ tag ตามลิงก์",
    ),
    ("The repository has no folder", "ที่เก็บนี้ไม่มีโฟลเดอร์"),
    (
        "There is no repository at this link that everybody can read",
        "ไม่พบที่เก็บที่เปิดให้ทุกคนอ่านตามลิงก์นี้",
    ),
    ("The repository could not be read", "อ่านที่เก็บไม่ได้"),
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
        "This needs git, which is not here. Install it with",
        "ต้องมี git ในเครื่องก่อน ติดตั้งด้วย",
    ),
    ("There is no folder", "ไม่พบโฟลเดอร์"),
    ("Waja uses this folder already", "Waja ใช้โฟลเดอร์นี้อยู่แล้ว"),
    (
        "Give a link such as https://github.com/owner/repository/tree/main/folder, or a folder of this computer",
        "ใช้ลิงก์แบบ https://github.com/เจ้าของ/ที่เก็บ/tree/main/โฟลเดอร์ หรือโฟลเดอร์ในเครื่องนี้",
    ),
    ("Unknown package", "ไม่พบแพ็กเกจนี้แล้ว"),
    ("library.json cannot be used", "อ่าน library.json ไม่ได้"),
    ("There are too many packages called", "มีแพ็กเกจชื่อนี้มากเกินไป:"),
    (
        "You have changed this package. Say whether your changes stay",
        "คุณแก้แพ็กเกจนี้ไว้ เลือกก่อนว่าจะเก็บของใคร",
    ),
];

/// Those after which it has to be looked at again.
const STALE: [(&str, &str); 3] = [
    ("The check is too old", "ตรวจไว้นานเกินไป ตรวจใหม่อีกครั้ง"),
    (
        "The package is not the one that was shown",
        "ของที่ตรวจไว้เปลี่ยนไปแล้ว ตรวจใหม่อีกครั้ง",
    ),
    (
        "What is installed was changed since the check",
        "ของที่ติดตั้งไว้เปลี่ยนไปหลังตรวจ ตรวจใหม่อีกครั้ง",
    ),
];

fn is_stale(why: &str) -> bool {
    STALE.iter().any(|(stale, _)| why.starts_with(stale))
}

/// The same reason in the language of the user. `waja` tells it in English.
pub(super) fn reason(lang: Language, why: &str) -> String {
    if lang.english() {
        return parts::honest(why);
    }
    if let Some((_, says)) = STALE.iter().find(|(stale, _)| why.starts_with(stale)) {
        return says.to_string();
    }
    if let Some(path) = why.strip_suffix(" is a symlink") {
        return parts::honest(&format!("{path} เป็นทางลัดไปที่อื่น"));
    }
    if let Some(path) = why.strip_suffix(" is taken") {
        return parts::honest(&format!("มี {path} อยู่แล้ว"));
    }
    let known = REASONS
        .iter()
        .find_map(|(begins, says)| Some((says, why.strip_prefix(begins)?)));
    match known {
        Some((says, rest)) => parts::honest(&format!("{says}{rest}")),
        None => parts::honest(lang.text(why)),
    }
}

/// How large a file is, in the largest unit that it has one of.
fn size(bytes: u64) -> String {
    const KB: f64 = 1024.;
    let size = bytes as f64;
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..10_240 => format!("{:.1} KB", size / KB),
        10_240..1_048_576 => format!("{:.0} KB", size / KB),
        _ => format!("{:.1} MB", size / KB / KB),
    }
}

impl Screen {
    /// What was found, while it is shown.
    fn package(&self) -> Option<(&Check, &Checked)> {
        let check = self.shell.check().filter(|_| self.sees_packages())?;
        Some((check, check.found.as_ref()?.as_ref().ok()?))
    }

    /// Back from a file to the package, and from there to the page.
    fn leaves_package(&mut self, tx: &mut Tx) {
        if let Some(file) = self.studio.market.skills.file.take() {
            if tx.by_keys() {
                tx.focus_when_shown(see(&file.path), true);
            }
            return;
        }
        self.drops_check(tx);
    }

    fn reads_file(&mut self, path: &str, tx: &mut Tx) {
        let file = self
            .package()
            .and_then(|(_, found)| found.files.iter().find(|file| file.path == path));
        self.studio.market.skills.file = file.map(File::of);
        if tx.by_keys() {
            tx.focus_when_shown(BACK, true);
        }
    }

    /// The user has read what it holds, and wants it. `keep` says what becomes of their own changes.
    fn adds(&mut self, key: &str, keep: Option<bool>, tx: &mut Tx) {
        if !self.is_meant(key, tx) || self.shell.adds_package() {
            return;
        }
        let Some((_, found)) = self.package() else { return };
        let new = found.replaces.is_none();
        let agents = self.studio.market.skills.agents.iter().filter(|_| new);
        // of an agent what was shown, also when the user has not touched it
        let files = found.settings.as_ref().filter(|_| new);
        let files = files.map(|settings| self.studio.market.skills.files.unwrap_or(settings.files));
        let add = Add {
            hash: found.hash.clone(),
            agents: agents.cloned().collect(),
            files,
            keep,
        };
        self.act(Action::AddPackage(add), tx);
    }
}

/// The name of the button that shows a file.
fn see(path: &str) -> String {
    format!("see-{path}")
}

pub(in crate::views) fn dialog(s: &Screen, on: &Ground, (w, h): (f32, f32), over: &mut Vec<El>) {
    let Some((check, found)) = s.package() else { return };
    let lang = on.lang;
    let width = (w - 32.).clamp(0., WIDEST);
    let side = if width < TWO { 16. } else { 24. };
    let name = called(s, lang, found);
    let file = s.studio.market.skills.file.as_ref();
    let (body, foot) = match file {
        Some(file) => (read(on, file, (h - 220.).clamp(160., 460.), side), None),
        None => {
            let left = col().gap(16.).children(files(on, found)).child(looked_at(on, found));
            let right = [needs(s, on, found), rights(s, on, found), who(s, on, found)];
            let right: Vec<El> = right.into_iter().flatten().collect();
            let beside = width >= TWO && !right.is_empty();
            let columns = if beside {
                row()
                    .w_full()
                    .gap(28.)
                    .items_start()
                    .child(left.grow(1.).w(0.))
                    .child(col().gap(16.).w(BESIDE).children(right))
            } else {
                col().w_full().gap(16.).child(left.w_full()).children(right)
            };
            let body = col()
                .w_full()
                .px(side)
                .pt(if width < TWO { 16. } else { 22. })
                .pb(20.)
                .gap(18.)
                .child(head(s, on, found, &name))
                .children(edited(on, found))
                .child(columns);
            (body, Some(foot(s, on, check, found, width)))
        }
    };
    // a dialog keeps its presses and its keys to itself: a press is heard once wherever it is, and a key in the
    // part that has the keyboard
    let body = still::hears_keys::<Screen>(still::hears::<Screen>(body));
    let title = match file {
        Some(file) => parts::honest(&file.path),
        None => name,
    };
    let dialog = Dialog::new(DIALOG, title)
        .open(true)
        .fit()
        .header(false)
        .width(width)
        .body_padded(false)
        .body_scrollable(file.is_none())
        .close_button(false)
        .on_close_tx(|s: &mut Screen, tx: &mut Tx| s.leaves_package(tx))
        .child(body);
    let dialog = match foot {
        Some(foot) => dialog.footer(still::hears_keys::<Screen>(foot)),
        None => dialog,
    };
    dialog.build(&on.kit, over);
}

/// A package of Waja in the list, which has its words in the language of the user.
fn listed_as<'a>(s: &'a Screen, found: &Checked) -> Option<&'a LibraryItem> {
    let Source::Waja { id } = &found.source else {
        return None;
    };
    s.shell.library()?.iter().find(|item| item.id == *id)
}

/// What the package is called.
fn called(s: &Screen, lang: Language, found: &Checked) -> String {
    let ours = listed_as(s, found);
    parts::honest(ours.map_or(&found.title, |item| title_of(lang, item)))
}

/// Where it comes from, and which one it is.
fn place(lang: Language, found: &Checked) -> String {
    let mut parts = vec![];
    match &found.source {
        Source::Waja { .. } => {}
        Source::Git { url, folder, .. } => {
            let url = url.strip_prefix("https://").unwrap_or(url);
            let slash = if folder.is_empty() { "" } else { "/" };
            parts.push(format!("{url}{slash}{folder}"));
        }
        Source::Folder { path } => parts.push(path.clone()),
    }
    let commit = match &found.source {
        Source::Git { commit, .. } => Some(commit.chars().take(7).collect::<String>()),
        _ => None,
    };
    // one that tells no version is called by its commit
    if !found.version.is_empty() && commit.as_ref() != Some(&found.version) {
        parts.push(lang.version_of(&found.version));
    }
    parts.extend(commit);
    parts::honest(&parts.join(" · "))
}

fn head(s: &Screen, on: &Ground, found: &Checked, name: &str) -> El {
    let lang = on.lang;
    let picture = match &found.settings {
        Some(settings) => art::agent(s, &found.name, &settings.look, 48.),
        None => tile(&found.name, 48.),
    };
    let ours = matches!(found.source, Source::Waja { .. });
    let mark = if ours {
        tag(on, lang.text("มากับ Waja"), on.mute)
    } else {
        tag(on, lang.text("ภายนอก ยังไม่มีใครตรวจ"), care(on))
    };
    let name = row()
        .w_full()
        .flex_wrap()
        .gap(9.)
        .items_center()
        .child(
            text(name.to_owned())
                .font(look::HEAD)
                .color(on.ink)
                .role("heading")
                .wrap_anywhere()
                .max_w_full(),
        )
        .child(mark);
    let place = place(lang, found);
    // the words of a skill are those that the model reads
    let ours = listed_as(s, found).filter(|_| found.kind == waja_protocol::Kind::Agent);
    let says = parts::honest(ours.map_or(&found.says, |item| says_of(lang, item)));
    row()
        .w_full()
        .gap(14.)
        .items_start()
        .child(picture)
        .child(
            col()
                .grow(1.)
                .w(0.)
                .child(name)
                .children((!place.is_empty()).then(|| lines(place, on.mute).wrap_anywhere()))
                .children((!says.is_empty()).then(|| lines(says, on.ink).mt(4.).wrap_anywhere())),
        )
        .child(
            parts::button(on, Kind::Plain, lang.text("ปิด"))
                .ghost()
                .round(&icons::CLOSE)
                .on_press(|s: &mut Screen, tx: &mut Tx| s.leaves_package(tx))
                .build(),
        )
}

/// That the user has changed what it takes the place of.
fn edited(on: &Ground, found: &Checked) -> Option<El> {
    let lang = on.lang;
    if !found.edited || found.same.is_some() {
        return None;
    }
    let note = row()
        .key("edited")
        .w_full()
        .flex_wrap()
        .px(14.)
        .py(10.)
        .gap(10.)
        .items_center()
        .radius(look::radius::FIELD)
        .fill(look::toward(on.paper, on.field, 0.45))
        .child(tag(on, lang.text("คุณแก้ไว้"), care(on)))
        .child(
            lines(lang.text("ถ้าใช้ของใหม่ ของเดิมจะถูกเก็บเป็นสำเนา"), on.ink)
                .grow(1.)
                .min_w(180.),
        );
    Some(note)
}

fn part(on: &Ground, name: &str) -> El {
    col().w_full().child(
        text(name.to_owned())
            .font(look::strong(look::META))
            .color(on.mute)
            .role("heading")
            .mb(4.),
    )
}

// ---- its files ----

fn icon_of(file: &FoundFile) -> &'static Icon {
    if file.runs { &icons::SCRIPT } else { &icons::DOCUMENT }
}

/// A file in the list. `how` is what an update does to it.
fn one(on: &Ground, path: &str, file: Option<&FoundFile>, how: Option<How>) -> El {
    let lang = on.lang;
    let shown = parts::honest(path);
    let how = how.map(|how| match how {
        How::Added => (lang.add(), accent(on, Status::Done)),
        How::Changed => (lang.text("แก้"), care(on)),
        How::Removed => (lang.text(words::DELETED), on.bad),
    });
    let unused = file.is_some_and(|file| file.unused);
    let runs = file.is_some_and(|file| file.runs) && !unused;
    let tags = how
        .map(|(word, ink)| tag(on, word, ink))
        .into_iter()
        .chain(runs.then(|| tag(on, lang.text("รันโค้ดได้"), care(on))))
        .chain(unused.then(|| tag(on, lang.text("ไม่ได้ใช้"), on.mute)));
    let see = file.map(|file| {
        let word = lang.text("ดู");
        let path = file.path.clone();
        parts::button(on, Kind::Plain, word)
            .low()
            .ghost()
            .on_press(move |s: &mut Screen, tx: &mut Tx| s.reads_file(&path, tx))
            .build()
            .label(format!("{word} · {shown}"))
            .key(see(&file.path))
    });
    let icon = file.map_or(&icons::DELETE, icon_of);
    row()
        .key(format!("file-{path}"))
        .role("group")
        .label(shown.clone())
        .w_full()
        .min_h(FILE)
        .py(2.)
        .gap(9.)
        .items_center()
        .child(rune::icon(icon, 15.).color(on.icon_mute()).a11y_hidden())
        .child(
            // whole, on as many lines as it needs: who adds it has to know what runs
            text(parts::loose(&shown))
                .font(look::RAW)
                .color(on.ink)
                .wrap()
                .shrink()
                .min_w(0.)
                .a11y_hidden(),
        )
        .children(tags)
        .child(el().grow(1.))
        .children(file.map(|file| text(size(file.size)).font(look::COUNT).color(on.mute)))
        .children(see)
}

fn listed(on: &Ground, key: &'static str, name: &str, rows: Vec<El>) -> El {
    let list = col()
        .key(key)
        .w_full()
        .max_h(FILE * FILES)
        .scroll(ScrollSpec::default())
        .children(rows)
        .scroll_bar_styled(on.bar());
    part(on, name).child(list)
}

fn files(on: &Ground, found: &Checked) -> Vec<El> {
    let lang = on.lang;
    if found.replaces.is_none() || found.changes.is_empty() {
        let rows = found.files.iter().map(|file| one(on, &file.path, Some(file), None));
        let name = if found.replaces.is_none() {
            "ไฟล์ที่จะเพิ่ม"
        } else {
            "ไฟล์"
        };
        return vec![listed(on, "files", lang.text(name), rows.collect())];
    }
    let changed = found.changes.iter().map(|change| {
        let file = found.files.iter().find(|file| file.path == change.path);
        one(on, &change.path, file, Some(change.how))
    });
    let is_same = |file: &&FoundFile| !found.changes.iter().any(|change| change.path == file.path);
    let same: Vec<El> = found
        .files
        .iter()
        .filter(is_same)
        .map(|file| one(on, &file.path, Some(file), None))
        .collect();
    let changed = listed(on, "changed", lang.text("สิ่งที่เปลี่ยน"), changed.collect());
    let same = (!same.is_empty()).then(|| listed(on, "files", lang.text("ไฟล์ที่เหมือนเดิม"), same));
    [Some(changed), same].into_iter().flatten().collect()
}

/// What Waja has looked for. A package in which it found a key or a link is not here at all.
fn looked_at(on: &Ground, found: &Checked) -> El {
    let lang = on.lang;
    let good = accent(on, Status::Done);
    let line = |icon, ink: Color, says: String| {
        row()
            .w_full()
            .min_h(26.)
            .gap(8.)
            .items_start()
            .child(parts::icon(icon, ink))
            .child(lines(says, on.ink).grow(1.).w(0.))
    };
    let scripts = found.files.iter().filter(|file| file.runs && !file.unused).count();
    part(on, lang.text("ตรวจแล้ว"))
        .child(line(&icons::DONE, good, lang.text("ไม่พบคีย์หรือรหัสผ่านในไฟล์").into()))
        .child(line(&icons::DONE, good, lang.text("ไม่มีไฟล์ที่ชี้ออกนอกโฟลเดอร์").into()))
        .children((scripts > 0).then(|| line(&icons::WARNING, care(on), lang.has_scripts(scripts))))
}

/// A file of the package, as it is. `high` is the room for its lines.
fn read(on: &Ground, file: &File, high: f32, side: f32) -> El {
    let lang = on.lang;
    let shown = parts::honest(&file.path);
    let back = parts::button(on, Kind::Plain, lang.text("กลับ"))
        .ghost()
        .round(&icons::BACK)
        .on_press(|s: &mut Screen, tx: &mut Tx| s.leaves_package(tx))
        .build()
        .key(BACK);
    let head = row()
        .w_full()
        .px(side - 8.)
        .py(12.)
        .gap(6.)
        .items_center()
        .child(back)
        .child(
            text(shown.clone())
                .font(look::strong(look::RAW))
                .color(on.ink)
                .role("heading")
                .truncate_middle()
                .grow(1.)
                .w(0.)
                .help_when_truncated(parts::loose(&shown)),
        )
        .child(text(size(file.size)).font(look::COUNT).color(on.mute).pr(8.));
    let note = |says: &'static str| el().w_full().px(side).py(8.).child(lines(lang.text(says), on.mute));
    let body = match &file.text {
        None => note("เปิดไม่ได้ ไม่ใช่ข้อความหรือยาวเกิน 64 KB"),
        Some(None) => note("ไฟล์นี้ว่างเปล่า"),
        Some(Some(text)) => {
            let key = (
                Arc::as_ptr(text).cast::<u8>() as usize,
                on.ink,
                lang,
                rune::text::font_epoch(),
            );
            memo("package-text", key, || {
                talk::diff::lines(on, "package-lines".into(), (Arc::clone(text), 0), true, 0.)
            })
        }
    };
    let body = col()
        .key("package-file")
        .w_full()
        .max_h(high)
        .scroll(ScrollSpec::default())
        .child(col().w_full().child(body))
        .scroll_bar_styled(on.bar());
    col()
        .w_full()
        .pb(20.) // the lower corners are round
        .child(head)
        .child(el().w_full().h(1.).fill(on.line))
        .child(body)
}

// ---- who gets it ----

/// The apps that it says it needs. It gets none of them by that.
fn needs(s: &Screen, on: &Ground, found: &Checked) -> Option<El> {
    let lang = on.lang;
    let rows = found.apps.iter().map(|id| {
        let app = s.shell.app(id);
        let name = parts::honest(app.map_or(id, |app| title(lang, app)));
        let there = app.is_some_and(|app| app.state == waja_protocol::AppState::Ready);
        let note = (!there).then(|| small(lang.text("ยังไม่ได้เชื่อม"), on.mute));
        row()
            .w_full()
            .min_h(26.)
            .gap(8.)
            .items_center()
            .child(parts::icon(&icons::MARKET, on.mute))
            .child(lines(name, on.ink).wrap_anywhere().shrink().min_w(0.))
            .children(note)
    });
    (!found.apps.is_empty()).then(|| part(on, lang.text("บอกว่าต้องใช้")).children(rows))
}

/// What a new agent may do. The user says whether it changes files. An update changes nothing of this.
fn rights(s: &Screen, on: &Ground, found: &Checked) -> Option<El> {
    let lang = on.lang;
    let settings = found.settings.as_ref().filter(|_| found.replaces.is_none())?;
    let files = s.studio.market.skills.files.unwrap_or(settings.files);
    let (name, only) = (lang.text("แก้ไฟล์และรันคำสั่งได้"), lang.text("อ่านอย่างเดียว"));
    let edits = files == Files::Edit;
    let turns = switch(on, name, "", edits).on_press(move |s: &mut Screen| {
        s.studio.market.skills.files = Some(if edits { Files::Read } else { Files::Edit });
    });
    let choice = row()
        .w_full()
        .min_h(36.)
        .gap(9.)
        .items_center()
        .child(
            col()
                .grow(1.)
                .w(0.)
                .child(strong(name, on.ink).wrap().a11y_hidden())
                .children((!edits).then(|| small(only, on.mute))),
        )
        .child(turns);
    let way = agents::WAYS.iter().find(|(way, _)| *way == settings.approve);
    let skills = match settings.skills.as_deref() {
        None => lang.text("ทุกทักษะ").to_owned(),
        Some([]) => lang.text("ไม่มีทักษะ").to_owned(),
        Some(some) => parts::honest(&some.join(" · ")),
    };
    let set = [
        (
            lang.text("การอนุมัติ"),
            lang.text(way.map_or("", |(_, name)| name)).to_owned(),
        ),
        (lang.text("ทักษะ"), skills),
    ];
    let set = set.into_iter().map(|(name, says)| {
        col()
            .w_full()
            .pt(6.)
            .child(small(name, on.mute))
            .child(lines(says, on.ink).wrap_anywhere())
    });
    Some(part(on, lang.text("ทำอะไรได้")).child(choice).children(set))
}

fn who(s: &Screen, on: &Ground, found: &Checked) -> Option<El> {
    let lang = on.lang;
    let is_skill = found.kind == waja_protocol::Kind::Skill;
    if !is_skill || found.replaces.is_some() || found.same.is_some() {
        return None; // whoever has it keeps it
    }
    let has_all = |agent: &&waja_protocol::AgentItem| agent.settings.skills.is_none();
    let (all, some): (Vec<_>, Vec<_>) = seen_agents(s).partition(has_all);
    let rows = some.into_iter().map(|agent| {
        let (name, _) = agents::who(s, Some(&agent.id), &agent.id);
        let id = agent.id.clone();
        let gets = s.studio.market.skills.agents.contains(&id) || has_skill(agent, &found.name) && found.same.is_some();
        let turns = switch(on, name, "", gets).on_press(move |s: &mut Screen| {
            let agents = &mut s.studio.market.skills.agents;
            if !agents.remove(&id) {
                agents.insert(id.clone());
            }
        });
        row()
            .key(format!("gets-{}", agent.id))
            .w_full()
            .min_h(36.)
            .gap(9.)
            .items_center()
            .child(agents::face(s, Some(&agent.id), &agent.id, 24.))
            .child(strong(name.to_owned(), on.ink).truncate().grow(1.).w(0.).a11y_hidden())
            .child(turns)
    });
    let names = all.iter().map(|agent| agents::who(s, Some(&agent.id), &agent.id).0);
    let names = ["Waja"].into_iter().chain(names).collect::<Vec<_>>().join(" · ");
    let already = col()
        .w_full()
        .pt(6.)
        .child(lines(lang.text("ได้อยู่แล้ว ใช้ทุกทักษะ"), on.ink))
        .child(small(names, on.mute).wrap());
    Some(part(on, lang.text("ให้ใครใช้")).children(rows).child(already))
}

// ---- the buttons ----

fn foot(s: &Screen, on: &Ground, check: &Check, found: &Checked, width: f32) -> El {
    let lang = on.lang;
    let is_agent = found.kind == waja_protocol::Kind::Agent;
    let goes = s.shell.adds_package();
    let stale = check.refusal.as_deref().is_some_and(is_stale);
    let button = |key: &'static str, kind, word: &'static str, keep: Option<bool>| {
        let button = parts::button(on, kind, lang.text(word))
            .small()
            .on_press(move |s: &mut Screen, tx: &mut Tx| s.adds(key, keep, tx))
            .build();
        let button = if goes { button.opacity(0.6) } else { button };
        s.careful(button, key, None)
    };
    let buttons: Vec<El> = if found.same.is_some() {
        vec![]
    } else if stale {
        let again = parts::button(on, Kind::First, lang.text("ตรวจใหม่"))
            .small()
            .icon(&icons::AGAIN)
            .on_press(|s: &mut Screen, tx: &mut Tx| s.checks_again(tx))
            .build();
        vec![again]
    } else if found.replaces.is_some() && found.edited {
        vec![
            button(KEEP, Kind::Plain, "เก็บของฉัน", Some(true)),
            button(TAKE, Kind::First, "ใช้ของใหม่", Some(false)),
        ]
    } else if found.replaces.is_some() {
        vec![button(
            ADD,
            Kind::First,
            if is_agent {
                "อัปเดตเอเจนต์"
            } else {
                "อัปเดตทักษะ"
            },
            None,
        )]
    } else {
        vec![button(
            ADD,
            Kind::First,
            if is_agent {
                "เพิ่มเอเจนต์"
            } else {
                "เพิ่มทักษะ"
            },
            None,
        )]
    };
    let cancel = (!buttons.is_empty()).then(|| {
        parts::button(on, Kind::Plain, lang.text(words::CANCEL))
            .small()
            .off(goes)
            .on_press(|s: &mut Screen, tx: &mut Tx| s.leaves_package(tx))
            .build()
    });
    let says = match (&found.same, &check.what) {
        (Some(_), Wanted::Update(_)) => "เป็นรุ่นล่าสุดแล้ว",
        (Some(_), Wanted::Source(_)) if is_agent => "มีเอเจนต์นี้อยู่แล้ว",
        (Some(_), Wanted::Source(_)) => "มีทักษะนี้อยู่แล้ว",
        (None, _) if !is_agent => "ทักษะไม่ให้สิทธิ์ใหม่กับเอเจนต์",
        (None, _) if found.replaces.is_some() => "อัปเดตไม่เปลี่ยนสิทธิ์และแอปที่ตั้งไว้",
        (None, _) => "เพิ่มแล้วยังไม่ได้แอปใด เปิดให้ในหน้าของเอเจนต์",
    };
    let icon = if found.same.is_some() {
        &icons::DONE
    } else {
        &icons::SHIELD
    };
    let note = row()
        .gap(8.)
        .items_center()
        .child(parts::icon(icon, on.mute))
        .child(lines(lang.text(says), on.mute).shrink().min_w(0.));
    let buttons = row()
        .gap(8.)
        .flex_wrap()
        .items_center()
        .children(cancel)
        .children(buttons);
    let line = if width >= TWO {
        row()
            .w_full()
            .gap(12.)
            .items_center()
            .child(note.grow(1.).w(0.))
            .child(buttons)
    } else {
        col()
            .w_full()
            .gap(12.)
            .child(note)
            .child(row().w_full().justify_end().child(buttons))
    };
    let why = check.refusal.as_deref().map(|why| {
        row()
            .key("not-added")
            .w_full()
            .gap(10.)
            .items_start()
            .child(parts::icon(&icons::WARNING, on.bad))
            .child(
                lines(reason(lang, why), on.ink)
                    .wrap_anywhere()
                    .selectable(true)
                    .grow(1.)
                    .w(0.),
            )
    });
    col().grow(1.).w(0.).gap(12.).children(why).child(line)
}
