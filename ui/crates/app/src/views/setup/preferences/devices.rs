use super::{Action, Draw, Ground, Kind, Screen, icons, look, parts, qr, tr};
use crate::views::window::{PairAction, Pairing};
use rune::{Color, Cx, El, Icon, Shape, Tx, canvas, col, el, icon, row, text};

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
    static WAJA: Icon = Icon {
        name: "bookmark-waja",
        view: 24.,
        body: r##"<rect x="1" y="1" width="22" height="22" rx="5" fill="#232325"/><path d="M4 6L8 18L12 10L16 18L20 6" stroke="#fff" stroke-width="2.3" fill="none" stroke-linejoin="round"/>"##,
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
            "waja" => &WAJA,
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

pub(super) fn modal(s: &Screen) -> bool {
    matches!(
        s.pairing,
        Pairing::Starting | Pairing::Invite { .. } | Pairing::Confirm(_)
    )
}

pub(super) fn cancel(s: &mut Screen) {
    pair(s, PairAction::Stop);
}

fn start(s: &mut Screen) {
    let nav = &mut s.set_up.nav;
    nav.revealed.set(None);
    nav.copied = false;
    let action = if nav.pair_remote {
        PairAction::Remote
    } else {
        PairAction::Start
    };
    pair(s, action);
}

// Animate the surrounding viewfinder, never the code or its quiet zone.
fn viewfinder(on: &Ground, link: &str, scale: f32, phase: f32) -> El {
    let Some(qr) = qr::code(link, scale) else {
        return parts::lines(
            tr(
                on,
                "This address is long. Copy the link to your device.",
                "ลิงก์ยาวเกินขนาด QR กรุณาคัดลอกไปเปิดบนมือถือ",
            ),
            on.mute,
        );
    };
    let side = scale * 45. + 44.;
    let tint = if on.kit.dark {
        Color::srgb(0x7bafff)
    } else {
        Color::srgb(0x3859e7)
    };
    let mut frame = Shape::new();
    let d = 12. + 3. * phase;
    for x in [d, side - d] {
        for y in [d, side - d] {
            let dx = if x == d { 1. } else { -1. };
            let dy = if y == d { 1. } else { -1. };
            frame = frame.stroke(
                vec![
                    [x + 22. * dx, y],
                    [x + 5. * dx, y],
                    [x + 2. * dx, y + dy],
                    [x + dx, y + 2. * dy],
                    [x, y + 5. * dy],
                    [x, y + 22. * dy],
                ],
                2.5,
                tint,
            );
        }
    }
    let field = look::toward(on.paper, tint, if on.kit.dark { 0.115 } else { 0.075 });
    el().w_full().center().radius(16.).fill(field).py(6.).child(
        el().size(side, side)
            .center()
            .child(canvas(frame).absolute(0., 0.).size(side, side).a11y_hidden())
            .child(qr.shadow(3., 14. + 8. * phase, tint.alpha(0.18 + phase * 0.1))),
    )
}

pub(super) fn dialog(s: &Screen, on: &Ground, cx: &Cx<Screen>, over: &mut Vec<El>) {
    let nav = &s.set_up.nav;
    let t = |en, th| tr(on, en, th);
    let mut body = col().w_full().gap(15.).key("pair-dialog");
    let title = match &s.pairing {
        Pairing::Invite { link, remaining } => {
            let now = cx.unix_ms();
            let start_time = nav.revealed.get().unwrap_or(now);
            nav.revealed.set(Some(start_time));
            let elapsed = (now - start_time) as f32 / 1000.;
            let phase = if !cx.is_reduced_motion() && (0.0..3.2).contains(&elapsed) {
                cx.wake_at_unix(now + 32);
                0.5 - 0.5 * (elapsed * std::f32::consts::TAU / 1.6).cos()
            } else {
                0.
            };
            let (width, height) = cx.window_size();
            let compact = width < 430. || height < 605.;
            if compact {
                body = body.gap(7.);
            }
            let scale = if height < 510. {
                3.
            } else if width < 380. || height < 555. {
                4.
            } else if compact {
                5.
            } else {
                6.
            };
            let help = if compact && !nav.pair_remote {
                t("Scan on the same trusted Wi-Fi.", "สแกนด้วยมือถือบน Wi-Fi วงเดียวกัน")
            } else if nav.pair_remote {
                t(
                    "Scan with your phone camera on the same Tailscale network.",
                    "ใช้กล้องมือถือสแกนขณะเชื่อมต่อเครือข่าย Tailscale เดียวกัน",
                )
            } else {
                t(
                    "Use the same trusted Wi-Fi. Scan with your phone camera, then open the link.",
                    "ต่อ Wi-Fi ที่ไว้ใจได้วงเดียวกัน ใช้กล้องมือถือสแกน แล้วแตะเปิดลิงก์",
                )
            };
            let copied = nav.copied;
            let countdown = if width < 480. {
                format!("{}:{:02}", remaining / 60, remaining % 60)
            } else {
                format!(
                    "{} {}:{:02}",
                    t("Expires in", "หมดอายุใน"),
                    remaining / 60,
                    remaining % 60
                )
            };
            let status = row()
                .items_center()
                .gap(7.)
                .child(el().size(7., 7.).radius(4.).fill(on.good).opacity(1. - phase * 0.45))
                .child(parts::small(countdown, if *remaining <= 30 { on.bad } else { on.mute }));
            let refresh = parts::button(on, Kind::Plain, t("Refresh", "สร้างใหม่"));
            let refresh = if width < 480. {
                refresh.round(&icons::AGAIN)
            } else {
                refresh.icon(&icons::AGAIN)
            };
            let actions = row()
                .items_center()
                .gap(8.)
                .child(refresh.small().on_press(start).build().key("pair-refresh"))
                .child(
                    parts::button(
                        on,
                        Kind::First,
                        if copied {
                            t("Copied", "คัดลอกแล้ว")
                        } else {
                            t("Copy link", "คัดลอกลิงก์")
                        },
                    )
                    .icon(&icons::COPY)
                    .small()
                    .on_press(|s: &mut Screen, tx: &mut Tx| {
                        if let Pairing::Invite { link, .. } = &s.pairing {
                            s.act(Action::CopyText(link.clone()), tx);
                            s.set_up.nav.copied = true;
                        }
                    })
                    .build()
                    .key("pair-copy"),
                );
            let bottom = row().items_center().child(status).child(el().grow(1.));
            body = body
                .child(parts::lines(help, on.mute))
                .child(viewfinder(on, link, scale, phase))
                .child(bottom.w_full().child(actions));
            t("Pair a device", "จับคู่อุปกรณ์")
        }
        Pairing::Confirm(number) => {
            body = body
                .child(parts::lines(
                    t(
                        "Only allow this device if both screens show the same number.",
                        "กดอนุญาตเมื่อหมายเลขบนมือถือและคอมพิวเตอร์ตรงกันเท่านั้น",
                    ),
                    on.mute,
                ))
                .child(
                    row()
                        .w_full()
                        .center()
                        .gap(8.)
                        .py(18.)
                        .radius(14.)
                        .fill(on.field)
                        .children(number.chars().map(|n| {
                            el().size(42., 52.)
                                .center()
                                .fill(on.paper)
                                .radius(9.)
                                .child(text(n.to_string()).font(look::TITLE).color(on.ink))
                        })),
                )
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .gap(10.)
                        .child(el().grow(1.))
                        .child(
                            parts::button(on, Kind::Plain, t("Reject", "ปฏิเสธ"))
                                .on_press(cancel)
                                .build()
                                .key("pair-deny"),
                        )
                        .child(
                            parts::button(on, Kind::First, t("Allow", "อนุญาต"))
                                .on_press(|s: &mut Screen| pair(s, PairAction::Accept))
                                .build()
                                .key("pair-allow"),
                        ),
                );
            t("Verify this device", "ยืนยันอุปกรณ์")
        }
        Pairing::Starting => {
            body = body.child(parts::lines(t("Connecting…", "กำลังเชื่อมต่อ…"), on.mute));
            t("Pair a device", "จับคู่อุปกรณ์")
        }
        _ => return,
    };
    rune_kit::Dialog::new("pair-session", title)
        .open(true)
        .fit()
        .width(462.)
        .body_padded(true)
        .body_scrollable(true)
        .close_label(t("Cancel pairing", "ยกเลิกการจับคู่"))
        .on_close(cancel)
        .child(body)
        .build(&on.kit, over);
}

impl Draw<'_> {
    pub(super) fn pairing(&self) -> El {
        let (s, on) = (self.s, self.on);
        let active = s.pairing.active();
        let remote = s.set_up.nav.pair_remote;
        let press = |s: &mut Screen| if s.pairing.active() { cancel(s) } else { start(s) };
        let label = if active {
            tr(on, "Disconnect", "ตัดการเชื่อมต่อ")
        } else {
            tr(on, "Pair device", "จับคู่อุปกรณ์")
        };
        let info = if remote {
            tr(
                on,
                "Scan the QR code on a device in your Tailscale network.",
                "สแกน QR ด้วยอุปกรณ์ที่อยู่ในเครือข่าย Tailscale เดียวกัน",
            )
        } else {
            tr(
                on,
                "Scan the QR code with your phone camera. Use only trusted Wi-Fi. Local HTTP traffic is not encrypted.",
                "ใช้กล้องมือถือสแกน QR บน Wi-Fi วงเดียวกัน ใช้เฉพาะเครือข่ายที่ไว้ใจได้ เพราะ HTTP ไม่เข้ารหัสข้อมูล",
            )
        };
        let mut rows = vec![
            self.setting(
                tr(on, "Pair a device", "จับคู่อุปกรณ์"),
                info,
                parts::button(on, Kind::Plain, label)
                    .small()
                    .on_press(press)
                    .build()
                    .key("pair-device")
                    .radius(6.),
            ),
        ];
        let status = match s.pairing {
            Pairing::Connected => Some(tr(
                on,
                "Connected · Chat is ready on your device.",
                "เชื่อมต่อแล้ว · เริ่มแชทบนอุปกรณ์ที่จับคู่ได้เลย",
            )),
            Pairing::Expired => Some(tr(
                on,
                "Session expired. Pair again for a new QR code.",
                "หมดเวลาแล้ว กดจับคู่อีกครั้งเพื่อสร้าง QR ใหม่",
            )),
            Pairing::Failed if remote => Some(tr(
                on,
                "Check Tailscale and HTTPS permissions or switch to Wi-Fi.",
                "ตรวจสอบ Tailscale และสิทธิ์ HTTPS หรือเปลี่ยนเป็น Wi-Fi",
            )),
            Pairing::Failed => Some(tr(
                on,
                "Connect to a private Wi-Fi network and allow local network access. Then try again.",
                "เชื่อมต่อ Wi-Fi ส่วนตัวและอนุญาตการเข้าถึงเครือข่ายภายใน แล้วลองอีกครั้ง",
            )),
            _ => None,
        };
        if let Some(line) = status {
            rows.push(el().w_full().py(14.).child(parts::lines(
                line,
                if matches!(s.pairing, Pairing::Connected) {
                    on.good
                } else {
                    on.bad
                },
            )));
        }
        if active {
            rows.push(self.toggle(
                tr(on, "Remote access", "การเข้าถึงระยะไกล"),
                tr(
                    on,
                    "Turn off to disconnect. Access expires after 30 minutes of inactivity.",
                    "ปิดเพื่อตัดการเชื่อมต่อ สิทธิ์หมดอายุเมื่อไม่ได้ส่งข้อความ 30 นาที",
                ),
                true,
                cancel,
            ));
        } else {
            rows.push(self.toggle(
                tr(on, "Use Tailscale for remote access", "เชื่อมต่อข้ามเครือข่ายด้วย Tailscale"),
                tr(
                    on,
                    "Optional HTTPS connection for devices on different networks.",
                    "ตัวเลือกเสริมสำหรับเชื่อมต่อผ่าน HTTPS เมื่ออยู่คนละเครือข่าย",
                ),
                remote,
                |s| {
                    s.set_up.nav.pair_remote = !s.set_up.nav.pair_remote;
                    s.pairing = Pairing::Off;
                },
            ));
        }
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
            ("waja", "Waja"),
            ("chrome", "Google Chrome"),
            ("file", tr(on, "Bookmarks file", "ไฟล์บุ๊กมาร์ก")),
        ];
        let sources = providers
            .into_iter()
            .map(|(source, title)| {
                let hint = match source {
                    "waja" => tr(on, "Choose an exported bookmarks file.", "เลือกไฟล์บุ๊กมาร์กที่ส่งออกไว้"),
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
