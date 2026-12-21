use super::{Action, Draw, Kind, Screen, parts, tr};
use crate::views::window::{PairAction, Pairing};
use rune::{El, Icon, Tx, col, icon, row, text};

fn source_icon(source: &str) -> El {
    static CHROME: Icon = Icon {
        name: "bookmark-chrome",
        view: 24.,
        body: r##"<circle cx="12" cy="12" r="11" fill="#e94335"/><path d="M2.48 6.5 12 23A11 11 0 0 1 2.48 6.5" fill="#34a853"/><path d="M12 23 6.6 13.8 12 7h9.8A11 11 0 0 1 12 23" fill="#fbbc04"/><path d="M2.48 6.5 12 23 17 14 8 13Z" fill="#34a853"/><circle cx="12" cy="12" r="5" stroke="white" stroke-width="1.4" fill="#4285f4"/>"##,
    };
    static EDGE: Icon = Icon {
        name: "bookmark-edge",
        view: 24.,
        body: r##"<circle cx="12" cy="12" r="11" fill="#1173c8"/><path fill="#11b9ac" d="M1 12A11 11 0 0 1 23 12C22 17 14 16 15 13C17 9 8 4 1 12Z"/><path fill="#084d96" d="M4 15C3 10 9 7 12 9Q8 10 11 14Q15 19 22 16Q19 24 11 23Q5 22 4 15Z"/>"##,
    };
    static SAFARI: Icon = Icon {
        name: "bookmark-safari",
        view: 24.,
        body: r##"<circle cx="12" cy="12" r="11" fill="#1198ed"/><circle cx="12" cy="12" r="9" fill="none" stroke="white" stroke-width="1.5" stroke-dasharray="0.6 1.75"/><path d="M4 20 10 10 14 14Z" fill="white"/><path d="M20 4 10 10 14 14Z" fill="#ff383e"/>"##,
    };
    static CODE: Icon = Icon {
        name: "bookmark-opencode",
        view: 24.,
        body: r##"<rect x="1" y="1" width="22" height="22" rx="5" fill="#232325"/><path d="M7 5h10v14H7Z" fill="#fafafa"/><path d="M9 8h6v8H9Z" fill="#444"/>"##,
    };
    static FILE: Icon = Icon {
        name: "bookmark-file",
        view: 24.,
        body: r##"<path d="M5 2h14v20l-7-5-7 5Z" fill="#6479d1"/>"##,
    };
    icon(
        match source {
            "chrome" => &CHROME,
            "safari" => &SAFARI,
            "opencode" => &CODE,
            "edge" => &EDGE,
            _ => &FILE,
        },
        19.,
    )
    .a11y_hidden()
}

fn pair(s: &mut Screen, action: PairAction) {
    if !matches!(action, PairAction::Accept) {
        s.pair_generation += 1;
    }
    let ok = s
        .host
        .as_mut()
        .is_some_and(|host| host.pair(action, s.pair_generation, &s.shell.settings().folder));
    s.pairing = match action {
        PairAction::Stop => Pairing::Off,
        _ if !ok => Pairing::Failed,
        _ => Pairing::Starting,
    };
}

impl Draw<'_> {
    pub(super) fn pairing(&self) -> El {
        let (s, on) = (self.s, self.on);
        let active = s.pairing.active();
        let press = |s: &mut Screen| {
            pair(
                s,
                if s.pairing.active() {
                    PairAction::Stop
                } else {
                    PairAction::Start
                },
            )
        };
        let action = if active {
            tr(on, "Disconnect", "ยกเลิกการเชื่อมต่อ")
        } else {
            tr(on, "Pair device", "จับคู่อุปกรณ์")
        };
        let mut rows=vec![self.setting(
            tr(on,"Pair a device","จับคู่อุปกรณ์"),
            tr(on,"Sign in to the same Tailscale network on both devices. Open the private link and enter the code within 5 minutes.","ลงชื่อเข้าใช้เครือข่าย Tailscale เดียวกันบนทั้งสองเครื่อง เปิดลิงก์ส่วนตัวแล้วใส่รหัสภายใน 5 นาที"),
            parts::button(on,Kind::Plain,action).small().on_press(press).build().key("pair-device").radius(6.))];
        let status = match &s.pairing {
            Pairing::Off => None,
            Pairing::Starting => Some(tr(on, "Connecting…", "กำลังเชื่อมต่อ…")),
            Pairing::Invite { url, code } => {
                let link = url.clone();
                rows.push(
                    self.setting(
                        url,
                        &format!("{}  {code}", tr(on, "One-time code", "รหัสใช้ครั้งเดียว")),
                        parts::button(on, Kind::Plain, tr(on, "Copy link", "คัดลอกลิงก์"))
                            .small()
                            .on_press(move |s: &mut Screen, tx: &mut Tx| s.act(Action::CopyText(link.clone()), tx))
                            .build()
                            .key("pair-copy")
                            .radius(6.),
                    ),
                );
                None
            }
            Pairing::Confirm(number) => {
                rows.push(
                    self.setting(
                        &format!("{}  {number}", tr(on, "Verify number", "ตรวจสอบหมายเลข")),
                        tr(
                            on,
                            "Allow only if the number matches on your device. Disconnect to reject.",
                            "อนุญาตเมื่อหมายเลขบนอุปกรณ์ของคุณตรงกันเท่านั้น กดยกเลิกการเชื่อมต่อเพื่อปฏิเสธ",
                        ),
                        parts::button(on, Kind::First, tr(on, "Allow", "อนุญาต"))
                            .small()
                            .on_press(|s: &mut Screen| pair(s, PairAction::Accept))
                            .build()
                            .key("pair-allow")
                            .radius(6.),
                    ),
                );
                None
            }
            Pairing::Connected => Some(tr(
                on,
                "Connected · Private chat is ready.",
                "เชื่อมต่อแล้ว · เริ่มแชทบนอุปกรณ์ที่จับคู่ได้เลย",
            )),
            Pairing::Expired => Some(tr(
                on,
                "Session expired. Pair again to reconnect.",
                "หมดเวลาแล้ว กรุณาจับคู่ใหม่",
            )),
            Pairing::Failed => Some(tr(
                on,
                "Could not connect. Check Tailscale, HTTPS certificates and Serve permissions, then try again.",
                "เชื่อมต่อไม่ได้ ตรวจสอบ Tailscale ใบรับรอง HTTPS และสิทธิ์ใช้งาน Serve แล้วลองอีกครั้ง",
            )),
        };
        if let Some(label) = status {
            rows.push(rune::el().w_full().py(14.).child(parts::lines(label, on.ink)));
        }
        rows.push(self.toggle(
            tr(on,"Remote access","การเข้าถึงระยะไกล"),
            tr(on,"One device can use a separate chat. Turn off to revoke access. Pair again after restarting Waja or 30 minutes of inactivity.","ใช้งานแชทแยกได้หนึ่งอุปกรณ์ ปิดเพื่อตัดการเชื่อมต่อ จับคู่ใหม่เมื่อเปิด Waja ใหม่หรือไม่ได้ใช้งาน 30 นาที"), active,press));
        if s.native_title {
            rows.push(self.toggle(
                tr(on, "Keep screen active", "เปิดหน้าจอค้างไว้"),
                if s.awake_failed {
                    tr(on, "Unable to keep the display awake.", "ไม่สามารถเปิดหน้าจอค้างไว้ได้")
                } else {
                    tr(
                        on,
                        "Prevent display sleep while Waja is running.",
                        "ป้องกันหน้าจอพักขณะเปิด Waja",
                    )
                },
                s.awake,
                |s| {
                    let next = !s.awake;
                    s.awake_failed = !s.host.as_mut().is_some_and(|h| h.keep_awake(next));
                    if !s.awake_failed {
                        s.awake = next;
                    }
                },
            ));
        }
        let hint = tr(
            on,
            "Paired messages use your configured model. The device cannot approve tool requests or browse existing chats.",
            "ข้อความจะส่งไปยังโมเดลที่ตั้งไว้ อุปกรณ์ที่จับคู่ไม่สามารถอนุมัติคำขอใช้เครื่องมือหรือเปิดแชทเดิมได้",
        );
        col()
            .w_full()
            .gap(14.)
            .child(self.group("", rows))
            .child(parts::lines(hint, on.mute))
    }

    pub(super) fn browser(&self) -> El {
        let (s, on) = (self.s, self.on);
        let button = |source: &'static str, title: &str, action: &str| {
            let thai = !on.lang.english();
            parts::button(on, Kind::Plain, action)
                .small()
                .on_press(move |s: &mut Screen| {
                    if let Some(host) = s.host.as_mut() {
                        host.bookmarks(source, thai);
                    }
                })
                .build()
                .radius(6.)
                .key(format!("bookmarks-{source}"))
                .label(format!("{action} · {title}"))
        };
        let providers = [
            ("edge", "Microsoft Edge"),
            ("safari", "Safari"),
            ("opencode", "OpenCode"),
            ("chrome", "Google Chrome"),
            ("file", tr(on, "Bookmarks file", "ไฟล์บุ๊กมาร์ก")),
        ];
        let sources = providers
            .into_iter()
            .map(|(source, title)| {
                let hint = match source {
                    "opencode" => tr(on, "Choose an exported bookmarks file.", "เลือกไฟล์บุ๊กมาร์กที่ส่งออกไว้"),
                    "file" => "HTML · JSON · plist",
                    _ => "",
                };
                let copy = col()
                    .w(0.)
                    .grow(1.)
                    .gap(3.)
                    .child(
                        text(title)
                            .font(crate::look::strong(crate::look::TEXT))
                            .color(on.ink)
                            .w_full()
                            .wrap(),
                    )
                    .children((!hint.is_empty()).then(|| parts::lines(hint, on.mute)));
                row()
                    .w_full()
                    .items_center()
                    .py(14.)
                    .gap(11.)
                    .child(source_icon(source))
                    .child(copy)
                    .child(button(source, title, tr(on, "Import", "นำเข้า")))
            })
            .collect();
        let saved = tr(on, "Imported bookmarks", "บุ๊กมาร์กที่นำเข้า");
        col()
            .w_full()
            .gap(28.)
            .child(self.group(tr(on, "Import from another browser", "นำเข้าจากเบราว์เซอร์อื่น"), sources))
            .child(self.group(
                "",
                vec![
                    self.setting(
                        saved,
                        tr(
                            on,
                            "View or remove saved links. Passwords, cookies and history stay in the original browser.",
                            "เปิดหรือลบลิงก์ที่บันทึกไว้ รหัสผ่าน คุกกี้ และประวัติจะอยู่ในเบราว์เซอร์เดิม",
                        ),
                        button("manage", saved, tr(on, "Manage", "จัดการ")),
                    ),
                    self.toggle(
                        tr(on, "Open links in Waja", "เปิดลิงก์ใน Waja"),
                        tr(
                            on,
                            "Turn this off to use your default browser.",
                            "ปิดเพื่อใช้เบราว์เซอร์เริ่มต้นของระบบ",
                        ),
                        !s.studio.external_links,
                        |s| s.studio.external_links = !s.studio.external_links,
                    ),
                ],
            ))
    }
}
