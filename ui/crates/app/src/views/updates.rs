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
    dmg: bool,
}

impl Release {
    pub fn new(tag: &str, body: &str, dmg: bool) -> Option<Self> {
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
            dmg,
        })
    }

    fn number(&self) -> &str {
        self.tag.trim_start_matches('v')
    }

    pub fn download_url(&self) -> Option<String> {
        self.dmg.then(|| {
            format!(
                "{RELEASES}/download/{}/Waja-v{}-macos-arm64.dmg",
                self.tag,
                self.number()
            )
        })
    }

    fn page(&self) -> String {
        format!("{RELEASES}/tag/{}", self.tag)
    }
}

#[derive(Default)]
pub(super) struct Updates {
    next: Option<f64>,
    checking: bool,
    failed: bool,
    latest: Option<Release>,
    open: bool,
    notes: bool,
}

impl Updates {
    fn available(&self) -> Option<&Release> {
        self.latest.as_ref().filter(|r| r.newer)
    }
}

impl Screen {
    /// Only enabled by the desktop entry point, never by the web demo or snapshots.
    pub fn enable_updates(&mut self, tx: &mut Tx) {
        if !self.updates.checking {
            let next = tx.clock() + INTERVAL;
            self.updates.next = Some(next);
            tx.wake_at(next);
            self.updates.checking = self.host.as_mut().is_some_and(|host| host.check_release());
            self.updates.failed = !self.updates.checking;
        }
    }

    pub(super) fn poll_updates(&mut self, tx: &mut Tx) -> bool {
        if self.updates.next.is_some_and(|due| tx.clock() >= due) && !self.updates.checking && !self.shell.ends() {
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

    fn about(&mut self) {
        self.updates.open = true;
        self.updates.notes = false;
    }
}

fn update_label(on: &Ground) -> &'static str {
    if on.lang.english() {
        "Update"
    } else {
        "อัปเดต"
    }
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
        .children(s.updates.available().map(|_| {
            parts::button(on, Kind::First, update_label(on))
                .small()
                .on_press(Screen::about)
                .build()
        }))
}

pub(super) fn settings(s: &Screen, on: &Ground) -> El {
    if s.updates.next.is_none() {
        return small(format!("Waja {VERSION}"), on.mute);
    }
    let available = s.updates.available().is_some();
    let label = if available {
        format!("Waja {VERSION} · {}", update_label(on))
    } else {
        format!("Waja {VERSION}")
    };
    parts::button(on, if available { Kind::First } else { Kind::Plain }, label)
        .small()
        .icon(&parts::MARK)
        .on_press(Screen::about)
        .build()
        .key("settings-version")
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
        let status = if u.checking {
            t("Checking for updates…", "กำลังตรวจสอบอัปเดต…").into()
        } else if u.failed {
            t("Couldn’t check GitHub. Try again.", "ตรวจสอบ GitHub ไม่สำเร็จ ลองอีกครั้ง").into()
        } else if let Some(r) = u.available() {
            format!("{} {}", t("New version", "มีเวอร์ชันใหม่"), r.number())
        } else {
            t("Waja is up to date", "Waja เป็นเวอร์ชันล่าสุดแล้ว").into()
        };
        let mut actions = row().w_full().gap(8.).flex_wrap().items_center();
        if let Some(r) = u.available() {
            let url = r.download_url().unwrap_or_else(|| r.page());
            actions = actions.child(
                external(
                    on,
                    Kind::First,
                    &format!("{} {}", t("Update to", "อัปเดตเป็น"), r.number()),
                    url,
                )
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
                .off(u.checking)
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
            .child(strong(status, if u.failed { on.bad } else { on.ink }).wrap().w_full())
            .child(actions);
        if let Some(r) = u.available() {
            let hint = if r.dmg {
                t(
                    "Download the DMG from GitHub, then open it to install.",
                    "ดาวน์โหลดไฟล์ DMG จาก GitHub แล้วเปิดไฟล์เพื่อติดตั้ง",
                )
            } else {
                t(
                    "Open the release on GitHub for installation options.",
                    "เปิดหน้ารีลีสบน GitHub เพื่อดูวิธีติดตั้ง",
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
        assert!(!Release::new(VERSION, "", true).unwrap().newer);
        assert!(!Release::new("v0.0.0", "", true).unwrap().newer);
        for bad in ["v1", "v1.2", "1.2.3.4", "1.2.3-beta.1", "v1.02.3", "1.2.3/x", "1.2.+3"] {
            assert!(Release::new(bad, "", true).is_none());
        }
    }
}
