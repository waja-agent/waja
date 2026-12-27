//! Installed version and public release metadata. The desktop host owns the request.
use super::parts::{self, Kind, icons, lines, small, strong};
use super::window::Screen;
use crate::look::{self, Ground};
use crate::shell::Action;
use rune::{El, Tx, col, el, row, text};
use rune_kit::Dialog;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES: &str = "https://github.com/waja-agent/waja/releases";
const INTERVAL: f64 = 12. * 60. * 60.;

fn version(tag: &str) -> Option<[u64; 3]> {
    let mut fields = tag.strip_prefix('v').unwrap_or(tag).split('.');
    let mut numbers = [0; 3];
    for n in &mut numbers {
        let field = fields.next()?;
        *n = field.parse().ok()?;
        if n.to_string() != field {
            return None;
        }
    }
    fields.next().is_none().then_some(numbers)
}

pub struct Release {
    tag: String,
    notes: String,
    newer: bool,
    digest: Option<String>,
}

impl Release {
    pub fn new(tag: &str, body: &str, digest: Option<&str>) -> Option<Self> {
        let newer = version(tag)? > version(VERSION)?;
        // Display public notes as bounded plain text. Never follow URLs in the body.
        let notes = body
            .lines()
            .take_while(|line| !line.starts_with("### Install or update"))
            .map(|line| line.trim().replace("**", "").replace('`', ""))
            .take(100)
            .collect::<Vec<_>>()
            .join("\n");
        let notes = notes.trim().chars().take(6000).collect::<String>();
        Some(Self {
            tag: tag.into(),
            notes,
            newer,
            digest: digest
                .and_then(|d| d.strip_prefix("sha256:"))
                .filter(|d| d.len() == 64 && d.bytes().all(|c| c.is_ascii_hexdigit()))
                .map(str::to_ascii_lowercase),
        })
    }

    fn number(&self) -> &str {
        self.tag.trim_start_matches('v')
    }

    pub fn installer(&self) -> Option<(&str, &str)> {
        Some((&self.tag, self.digest.as_deref()?))
    }

    fn page(&self) -> String {
        format!("{RELEASES}/tag/{}", self.tag)
    }
}

enum Install {
    Downloading,
    Verifying,
    Ready(Box<dyn FnOnce()>),
    Busy,
    Failed,
    ReadOnly,
}

#[derive(Default)]
pub(super) struct Updates {
    install: Option<Install>,
    next: Option<f64>,
    checking: bool,
    failed: bool,
    latest: Option<Release>,
    pub(super) open: bool,
    notes: bool,
}

impl Updates {
    fn installing(&self) -> bool {
        matches!(
            self.install,
            Some(Install::Downloading | Install::Verifying | Install::Ready(_))
        )
    }

    fn offer(&self) -> Option<&Release> {
        self.available()
            .filter(|r| r.installer().is_some() && !self.checking && !self.installing())
    }

    fn available(&self) -> Option<&Release> {
        self.latest.as_ref().filter(|r| r.newer)
    }
}

impl Screen {
    /// Only enabled by the desktop entry point, never by the web demo or snapshots.
    pub fn enable_updates(&mut self, tx: &mut Tx) {
        if !self.updates.checking && !self.updates.installing() {
            self.updates.install = None;
            let next = tx.clock() + INTERVAL;
            self.updates.next = Some(next);
            tx.wake_at(next);
            self.updates.checking = self.host.as_mut().is_some_and(|host| host.check_release());
            self.updates.failed = !self.updates.checking;
        }
    }

    pub(super) fn poll_updates(&mut self, tx: &mut Tx) -> bool {
        if self.updates.next.is_some_and(|due| tx.clock() >= due)
            && !self.updates.checking
            && !self.updates.installing()
            && !self.shell.ends()
        {
            self.enable_updates(tx);
            return true;
        }
        false
    }

    pub fn release_checked(&mut self, release: Option<Release>) {
        self.updates.checking = false;
        self.updates.failed = release.is_none();
        if release.is_some() {
            self.updates.latest = release;
        }
    }

    fn busy(&self) -> bool {
        self.sure.is_some()
            || self.voice.active()
            || self.shell.has_unsent_input()
            || self.has_unsaved()
            || self.room.has_unsaved()
            // QuitToUpdate refreshes terminal status since a previous command may have finished.
            || self.shell.at_work() > 0
    }

    fn update(&mut self) {
        self.about();
        let Some(release) = self.updates.offer() else { return };
        self.updates.install = Some(if self.busy() {
            Install::Busy
        } else if self.host.as_mut().is_some_and(|host| host.install_release(release)) {
            Install::Downloading
        } else {
            Install::Failed
        });
    }

    pub fn verifying_update(&mut self) {
        self.updates.install = Some(Install::Verifying);
    }

    pub fn update_failed(&mut self, read_only: bool) {
        self.about();
        self.updates.install = Some(if read_only { Install::ReadOnly } else { Install::Failed });
    }

    /// Dropping the handoff cancels the staged installation. Only a normal shutdown commits it.
    pub fn update_ready(&mut self, handoff: Box<dyn FnOnce()>, tx: &mut Tx) {
        if self.shell.ends() || self.busy() {
            self.about();
            self.updates.install = Some(Install::Busy);
            return;
        }
        self.updates.install = Some(Install::Ready(handoff));
        self.act(Action::QuitToUpdate, tx);
    }

    pub(super) fn pause_update_for_work(&mut self) -> bool {
        if !matches!(self.updates.install, Some(Install::Ready(_))) {
            return false;
        }
        self.about();
        self.updates.install = Some(Install::Busy);
        true
    }

    pub fn commit_update(&mut self) {
        if self.shell.ends()
            && let Some(Install::Ready(handoff)) = self.updates.install.take()
        {
            handoff();
        }
    }

    fn about(&mut self) {
        self.updates.open = true;
        self.updates.notes = false;
    }
}

fn update_button(s: &Screen, on: &Ground) -> Option<El> {
    s.updates.offer()?;
    let label = if on.lang.english() {
        "Update"
    } else {
        "อัปเดต"
    };
    Some(
        parts::button(on, Kind::First, label)
            .small()
            .on_press(Screen::update)
            .build(),
    )
}

pub(super) fn sidebar(s: &Screen, on: &Ground) -> El {
    let label = if on.lang.english() {
        "About Waja"
    } else {
        "เกี่ยวกับ Waja"
    };
    let version = row()
        .items_center()
        .gap(7.)
        .h(36.)
        .radius(8.)
        .child(parts::mark(on, 28.).a11y_hidden())
        .child(small(format!("v{VERSION}"), on.mute));
    let version = if s.updates.next.is_some() {
        version
            .role("button")
            .focusable(true)
            .label(label)
            .key("about-waja")
            .hover_fill(on.touched(on.paper))
            .on_press(Screen::about)
    } else {
        version
    };
    row()
        .items_center()
        .grow(1.)
        .gap(4.)
        .child(version)
        .child(el().grow(1.))
        .children(update_button(s, on))
}

pub(super) fn settings(s: &Screen, on: &Ground) -> El {
    if s.updates.next.is_none() {
        return small(format!("Waja {VERSION}"), on.mute);
    }
    row()
        .items_center()
        .gap(4.)
        .child(
            parts::button(on, Kind::Plain, format!("Waja {VERSION}"))
                .small()
                .icon(&parts::MARK)
                .on_press(Screen::about)
                .build()
                .key("settings-version"),
        )
        .children(update_button(s, on))
}

fn external(on: &Ground, kind: Kind, label: &str, url: String) -> El {
    parts::button(on, kind, label)
        .small()
        .on_press(move |s: &mut Screen, tx: &mut Tx| s.act(Action::OpenLink { url: url.clone() }, tx))
        .build()
}

pub(super) fn dialog(s: &Screen, on: &Ground, over: &mut Vec<El>) {
    let u = &s.updates;
    if !u.open {
        return;
    }
    let en = on.lang.english();
    let t = |english, thai| if en { english } else { thai };
    let mut body = col().w_full().gap(16.).pb(8.);
    let mut title = t("About Waja", "เกี่ยวกับ Waja").to_string();
    if let Some(release) = u.latest.as_ref().filter(|r| u.notes && !r.notes.is_empty()) {
        title = format!("{} · Waja {}", t("What’s New", "มีอะไรใหม่"), release.number());
        let notes = release.notes.lines().filter(|line| !line.is_empty()).map(|line| {
            if line.starts_with('#') {
                return strong(parts::honest(line.trim_start_matches('#').trim()), on.ink)
                    .w_full()
                    .wrap_anywhere()
                    .pt(6.);
            }
            let bullet = line.strip_prefix("- ").or_else(|| line.strip_prefix("* "));
            row()
                .w_full()
                .gap(8.)
                .children(bullet.map(|_| small("•", on.mute)))
                .child(
                    lines(parts::honest(bullet.unwrap_or(line)), on.ink)
                        .grow(1.)
                        .w(0.)
                        .wrap_anywhere()
                        .selectable(true),
                )
        });
        body = body
            .key("release-notes")
            .child(col().w_full().gap(8.).children(notes))
            .child(
                row()
                    .w_full()
                    .gap(8.)
                    .flex_wrap()
                    .child(
                        parts::button(on, Kind::Plain, t("Back", "กลับ"))
                            .small()
                            .on_press(|s: &mut Screen| s.updates.notes = false)
                            .build(),
                    )
                    .child(external(
                        on,
                        Kind::Plain,
                        t("View on GitHub", "ดูบน GitHub"),
                        release.page(),
                    )),
            );
    } else {
        let version = format!("{} {VERSION}", t("Version", "เวอร์ชัน"));
        let status = if let Some(install) = &u.install {
            match install {
                Install::Downloading => t("Downloading from GitHub…", "กำลังดาวน์โหลดจาก GitHub…"),
                Install::Verifying => t("Verifying the update…", "กำลังตรวจสอบไฟล์อัปเดต…"),
                Install::Ready(_) => t("Installing and restarting Waja…", "กำลังติดตั้งและเปิด Waja ใหม่…"),
                Install::Busy => t(
                    "Finish active tasks and send or clear drafts before updating.",
                    "รอให้งานจบ ปิดเทอร์มินัล และส่งหรือล้างข้อความร่างก่อนอัปเดต",
                ),
                Install::ReadOnly => t(
                    "Run Waja from a writable Applications folder.",
                    "เปิด Waja จากโฟลเดอร์ Applications ที่คุณมีสิทธิ์เขียน",
                ),
                Install::Failed => t(
                    "Update failed. Your current version is unchanged. Try again.",
                    "อัปเดตไม่สำเร็จ ยังใช้เวอร์ชันเดิมอยู่ ลองอีกครั้ง",
                ),
            }
            .into()
        } else if u.checking {
            t("Checking for updates…", "กำลังตรวจสอบอัปเดต…").into()
        } else if u.failed {
            t("Couldn’t check GitHub. Try again.", "ตรวจสอบ GitHub ไม่สำเร็จ ลองอีกครั้ง").into()
        } else if let Some(r) = u.available() {
            format!("{} {}", t("New version", "มีเวอร์ชันใหม่"), r.number())
        } else {
            t("Waja is up to date", "Waja เป็นเวอร์ชันล่าสุดแล้ว").into()
        };
        let mut actions = row().w_full().gap(8.).flex_wrap().items_center();
        if let Some(r) = u.offer() {
            actions = actions.child(
                parts::button(
                    on,
                    Kind::First,
                    format!("{} {}", t("Update to", "อัปเดตเป็น"), r.number()),
                )
                .small()
                .on_press(Screen::update)
                .build()
                .key("download-update"),
            );
        }
        if u.latest.as_ref().is_some_and(|r| !r.notes.is_empty()) {
            actions = actions.child(
                parts::button(on, Kind::Plain, t("What’s New", "มีอะไรใหม่"))
                    .small()
                    .on_press(|s: &mut Screen| s.updates.notes = true)
                    .build()
                    .key("whats-new"),
            );
        }
        actions = actions.child(
            parts::button(on, Kind::Plain, t("Check for Updates", "ตรวจสอบอัปเดต"))
                .small()
                .icon(&icons::AGAIN)
                .off(u.checking || u.installing())
                .on_press(Screen::enable_updates)
                .build()
                .key("check-for-updates"),
        );
        let mut card = col()
            .w_full()
            .gap(12.)
            .padding(16.)
            .radius(14.)
            .fill(on.field)
            .child(
                strong(
                    status,
                    if u.failed || matches!(u.install, Some(Install::Failed | Install::ReadOnly)) {
                        on.bad
                    } else {
                        on.ink
                    },
                )
                .wrap()
                .w_full(),
            )
            .child(actions);
        if let Some(r) = u.available() {
            let hint = if r.installer().is_some() {
                t(
                    "Waja will install the update and restart automatically.",
                    "Waja จะติดตั้งอัปเดตและเปิดแอปใหม่โดยอัตโนมัติ",
                )
            } else {
                t(
                    "A verified Mac update is not available yet.",
                    "ยังไม่มีไฟล์อัปเดตสำหรับ Mac ที่ตรวจสอบได้",
                )
            };
            card = card.child(lines(hint, on.mute).key("update-hint"));
        }
        let page = u
            .latest
            .as_ref()
            .map_or_else(|| format!("{RELEASES}/latest"), Release::page);
        body = body
            .key("version-overview")
            .child(
                col()
                    .w_full()
                    .items_center()
                    .gap(6.)
                    .pb(6.)
                    .child(parts::mark(on, 64.).a11y_hidden())
                    .child(text("Waja").font(look::TITLE).color(on.ink))
                    .child(small(version, on.mute)),
            )
            .child(card)
            .child(
                row()
                    .w_full()
                    .items_center()
                    .gap(8.)
                    .flex_wrap()
                    .child(small("waja-agent/waja", on.mute))
                    .child(el().grow(1.))
                    .child(external(on, Kind::Plain, t("GitHub Releases", "รีลีสบน GitHub"), page)),
            );
    }
    Dialog::new("waja-version", title)
        .open(true)
        .fit()
        .width(520.)
        .body_padded(true)
        .body_scrollable(true)
        .close_label(t("Close", "ปิด"))
        .on_close(|s: &mut Screen| s.updates.open = false)
        .child(body)
        .build(&on.kit, over);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_numbers_are_ordered_numerically_and_only_stable_tags_are_accepted() {
        assert!(version("v0.10.0") > version("0.9.99"));
        assert!(version("1.0.0") > version("v0.99.99"));
        assert!(!Release::new(VERSION, "", None).unwrap().newer);
        assert!(!Release::new("v0.0.0", "", None).unwrap().newer);
        for bad in ["v1", "v1.2", "1.2.3.4", "1.2.3-beta.1", "v1.02.3", "1.2.3/x", "1.2.+3"] {
            assert!(Release::new(bad, "", None).is_none());
        }
    }
}
