//! Explicit file references and the browser. Nothing is read just by opening this pane.
use super::{
    chat,
    parts::{self, Kind, icons, lines, small, strong},
    side,
    window::Screen,
};
use crate::{
    card, link,
    look::{Ground, Look},
};
use rune::{El, FileDialogOptions, ScrollSpec, TextEdit, Tx, col, el, row};
use rune_kit::{ScrollBar, TextInput};

#[derive(Copy, Clone, PartialEq)]
pub enum Tab {
    Files,
    Browser,
    Context,
}

pub fn layout(s: &Screen, look: &Look, size: (f32, f32), narrow: bool) -> El {
    let width = size.0
        - if narrow || s.studio.collapsed(s) {
            0.
        } else {
            side::WIDE
        };
    let tab = s.studio.panel.filter(|tab| {
        if *tab == Tab::Context {
            super::context::visible(s)
        } else {
            !narrow
        }
    });
    let split = if tab.is_none() {
        0.
    } else if tab == Some(Tab::Context) {
        if width < 800. {
            width
        } else {
            (width * 0.465).clamp(360., 640.)
        }
    } else if width < 740. {
        width
    } else {
        (width * 0.42).clamp(320., 530.)
    };
    let chat = (width > split).then(|| {
        col().grow(1.).w(0.).h_full().child(chat::page(
            s,
            look,
            look.window.kit.dark,
            (width - split, size.1),
            narrow,
        ))
    });
    row()
        .w_full()
        .h_full()
        .children(chat)
        .children(tab.map(|t| pane(s, &look.window, t, split)))
}

fn pane(s: &Screen, on: &Ground, tab: Tab, width: f32) -> El {
    if tab == Tab::Context {
        return super::context::pane(s, on, width);
    }
    let lang = on.lang;
    let select = |t, name, icon| {
        parts::button(on, if t == tab { Kind::First } else { Kind::Plain }, name)
            .small()
            .icon(icon)
            .on_press(move |s: &mut Screen| {
                if t == Tab::Browser && s.studio.embedded && s.studio.web.is_none() {
                    let view = rune::NativeView::new();
                    view.set_occupied(true);
                    s.studio.web = Some(view);
                }
                s.studio.panel = Some(t);
            })
            .build()
    };
    let tabs = row()
        .w_full()
        .gap(6.)
        .items_center()
        .child(select(Tab::Files, lang.text("ไฟล์"), &icons::FOLDER))
        .child(select(Tab::Browser, lang.text("เบราว์เซอร์"), &icons::WORLD))
        .child(el().grow(1.))
        .child(
            parts::button(on, Kind::Plain, lang.text("ปิดแผง"))
                .small()
                .round(&icons::CLOSE)
                .on_press(|s: &mut Screen| {
                    s.studio.panel = None;
                    s.studio.web = None;
                })
                .build(),
        );
    let body = match tab {
        Tab::Context => unreachable!(),
        Tab::Files => files(s, on),
        Tab::Browser => browser(s, on),
    };
    col()
        .w(width)
        .h_full()
        .px(12.)
        .pb(12.)
        .gap(10.)
        .child(row().h(48.).w_full().window_drag())
        .child(tabs)
        .child(
            col()
                .w_full()
                .grow(1.)
                .min_h(0.)
                .radius(16.)
                .fill(on.field)
                .border(1., on.line)
                .padding(14.)
                .child(body),
        )
}

fn files(s: &Screen, on: &Ground) -> El {
    let lang = on.lang;
    let folder = s
        .shell
        .shown()
        .and_then(|slot| s.shell.chat(slot))
        .map_or(&s.shell.settings().folder, |c| &c.cwd);
    let add = parts::button(on, Kind::Plain, lang.text("เลือกไฟล์"))
        .icon(&icons::NEW)
        .small()
        .on_press(|_: &mut Screen, tx: &mut Tx| {
            tx.open_files(FileDialogOptions::default(), |s: &mut Screen, result, _| match result {
                Ok(Some(files)) => {
                    for file in files {
                        let path = file.to_string_lossy().into_owned();
                        if !s.studio.files.contains(&path) {
                            s.studio.files.push(path);
                        }
                    }
                }
                Err(err) => s.note = Some(err.to_string()),
                _ => {}
            })
        })
        .build();
    let entries = s.studio.files.iter().enumerate().map(|(i, path)| {
        let name = parts::honest(path);
        let path = path.clone();
        row()
            .w_full()
            .gap(6.)
            .items_center()
            .child(
                row()
                    .grow(1.)
                    .w(0.)
                    .min_h(36.)
                    .items_center()
                    .role("button")
                    .focusable(true)
                    .hover_fill(on.touched(on.field))
                    .on_press(move |s: &mut Screen, tx: &mut Tx| {
                        s.studio.panel = None;
                        s.insert(&format!("{} ", parts::honest(&path)), tx);
                    })
                    .child(
                        small(&name, on.ink)
                            .truncate_head()
                            .w_full()
                            .help_when_truncated(parts::loose(&name)),
                    ),
            )
            .child(
                parts::button(on, Kind::Plain, lang.text("เอาออกจากรายการ"))
                    .small()
                    .round(&icons::CLOSE)
                    .on_press(move |s: &mut Screen| {
                        s.studio.files.remove(i);
                    })
                    .build(),
            )
    });
    col()
        .w_full()
        .h_full()
        .gap(12.)
        .scroll(ScrollSpec::default())
        .child(strong(lang.text("โฟลเดอร์ทำงาน"), on.ink))
        .child(
            lines(parts::honest(&card::tilde(folder, &s.home)), on.ink)
                .wrap_anywhere()
                .selectable(true),
        )
        .child(add)
        .child(lines(lang.text("เลือกชื่อไฟล์เพื่อใส่พาธในข้อความก่อนส่ง"), on.mute))
        .children(entries)
        .scroll_bar_styled(on.bar())
}

fn valid(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://")) && link::opens(url)
}
fn launch(s: &mut Screen, tx: &mut Tx) {
    let url = s.studio.address.text.trim().to_string();
    if valid(&url) {
        s.open_link(&url, tx);
    }
}

fn browser(s: &Screen, on: &Ground) -> El {
    let lang = on.lang;
    if let Some(view) = &s.studio.web {
        return el().key("web-content").w_full().h_full().native_view(view);
    }
    let url = s.studio.address.text.trim();
    let field = TextInput::new(&s.studio.address)
        .label(lang.text("ที่อยู่เว็บ"))
        .placeholder("https://")
        .width(None)
        .on_edit(|s: &mut Screen| -> &mut TextEdit { &mut s.studio.address })
        .on_submit(launch);
    let open = parts::button(on, Kind::Plain, lang.text("เปิดในเบราว์เซอร์"))
        .small()
        .round(&icons::GROW)
        .off(!valid(url))
        .on_press(launch)
        .build();
    let note = if url.is_empty() {
        lang.text("ใส่ URL แล้วกด Enter เพื่อเปิดในเบราว์เซอร์ของเครื่อง")
    } else if valid(url) {
        lang.text("เปิดด้วยเบราว์เซอร์ของเครื่อง")
    } else {
        lang.text("กรอกที่อยู่แบบ https:// หรือ http:// ให้ครบ")
    };
    col()
        .w_full()
        .h_full()
        .child(
            row()
                .w_full()
                .gap(8.)
                .items_center()
                .child(parts::field(on, field).key("address").grow(1.).w(0.))
                .child(open),
        )
        .child(
            col()
                .w_full()
                .grow(1.)
                .center()
                .gap(12.)
                .child(rune::icon(&icons::WORLD, 30.).color(on.mute))
                .child(lines(note, on.mute).align(rune::Align::Center)),
        )
}
