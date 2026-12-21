//! In-window viewer shared by drafts, sent attachments and generated images.
use std::rc::Rc;

use rune::{Color, El, FileDialogOptions, Icon, Key, KeyEvent, Tx, col, el, row};

use super::{
    parts::{self, icons},
    window::Screen,
};
use crate::look::Ground;

pub(super) struct Preview {
    paths: Rc<[String]>,
    index: usize,
    root: Option<String>,
    image: rune::Image,
    save_failed: bool,
}

pub(super) fn picture(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| super::composer::PICTURES.contains(&ext.to_ascii_lowercase().as_str()))
}

pub(super) fn pictures(files: &[String]) -> Rc<[String]> {
    files.iter().filter(|path| picture(path)).cloned().collect()
}

impl Screen {
    pub(super) fn show_image(&mut self, path: &str, root: Option<&str>, paths: Rc<[String]>) {
        let Some(index) = paths.iter().position(|p| p == path) else {
            return;
        };
        let Some(image) = self.host.as_ref().and_then(|host| host.image_preview(path, root)) else {
            self.note = Some(if self.shell.settings().language.english() {
                "This image is no longer available.".into()
            } else {
                "ไม่พบรูปภาพนี้แล้ว".into()
            });
            return;
        };
        self.image_zoom.reset();
        self.image_preview = Some(Preview {
            paths,
            index,
            root: root.map(str::to_owned),
            image,
            save_failed: false,
        });
    }

    fn change_image(&mut self, delta: isize) {
        let Some(p) = &mut self.image_preview else { return };
        let mut index = p.index;
        while let Some(i) = index.checked_add_signed(delta).filter(|&i| i < p.paths.len()) {
            if let Some(image) = self
                .host
                .as_ref()
                .and_then(|h| h.image_preview(&p.paths[i], p.root.as_deref()))
            {
                p.index = i;
                p.image = image;
                p.save_failed = false;
                self.image_zoom.reset();
                return;
            }
            index = i;
        }
    }

    fn save_picture(&mut self, tx: &mut Tx) {
        let Some(p) = &mut self.image_preview else { return };
        let path = p.paths[p.index].clone();
        let root = p.root.clone();
        p.save_failed = false;
        let dialog = FileDialogOptions {
            file_name: Some(path.rsplit('/').next().unwrap_or(&path).to_owned()),
            ..Default::default()
        };
        tx.save_file(dialog, move |s: &mut Screen, answer, _| {
            let saved = match answer {
                Ok(None) => return,
                Ok(Some(dest)) => s
                    .host
                    .as_ref()
                    .is_some_and(|h| h.save_image(&path, root.as_deref(), &dest)),
                Err(_) => false,
            };
            if let Some(p) = &mut s.image_preview
                && p.paths[p.index] == path
                && p.root == root
            {
                p.save_failed = !saved;
            }
        });
    }

    fn close_image(&mut self, tx: &mut Tx) {
        self.image_preview = None;
        self.back_to_field(tx);
    }
}

fn button(icon: &'static Icon, label: &str, size: f32) -> El {
    el().size(size, size)
        .radius(size / 2.)
        .center()
        .role("button")
        .label(label.to_owned())
        .focusable(true)
        .tab_always(true)
        .fill(if size < 40. {
            Color::BLACK.alpha(0.08)
        } else {
            Color::WHITE
        })
        .hover_fill(Color::srgb(0xdedee1))
        .press_fill(Color::srgb(0xc9c9cd))
        .child(rune::icon(icon, 17.).color(Color::BLACK).a11y_hidden())
}

pub(super) fn dialog(s: &Screen, on: &Ground, (w, h): (f32, f32), reduced: bool, over: &mut Vec<El>) {
    let Some(p) = &s.image_preview else { return };
    let tr = |en: &'static str, th: &'static str| if on.lang.english() { en } else { th };
    let name = parts::honest(p.paths[p.index].rsplit('/').next().unwrap_or_default());
    let mut layer = col()
        .key("image-preview")
        .absolute(0., 0.)
        .size(w, h)
        .role("dialog")
        .label(name.clone())
        .modal_tx(false, Screen::close_image)
        .fill(Color::BLACK.alpha(0.90))
        .on_key_preview(|s: &mut Screen, event: &KeyEvent, tx: &mut Tx| {
            match event.key {
                Key::Left => s.change_image(-1),
                Key::Right => s.change_image(1),
                Key::Escape => s.close_image(tx),
                _ => return s.image_zoom.pane_key(event, tx),
            }
            true
        });
    if let Some([iw, ih]) = p.image.size() {
        let image = el()
            .key("preview-image")
            .role("image")
            .label(name)
            .pixels_fit(p.image.pixels(), rune::SurfaceFit::Fit);
        let side = if p.paths.len() > 1 { 58. } else { 20. };
        let z = &s.image_zoom;
        let pane = rune_kit::Preview::pane(|s: &mut Screen| &mut s.image_zoom, [iw as f32, ih as f32], image)
            .radius(14.)
            .inset([56., side, 74., side])
            .build(z, &on.kit, [w, h], reduced);
        let zoom = row()
            .absolute((w - 152.) / 2., h - 64.)
            .size(152., 44.)
            .radius(22.)
            .padding(4.)
            .fill(Color::WHITE)
            .items_center()
            .child(
                button(&icons::MINUS, tr("Zoom out", "ย่อรูป"), 36.)
                    .opacity(if z.can_zoom_out() { 1. } else { 0.45 })
                    .on_press(|s: &mut Screen, tx: &mut Tx| s.image_zoom.zoom_out(tx)),
            )
            .child(
                el().grow(1.)
                    .h(36.)
                    .center()
                    .role("button")
                    .label(tr("Fit to window", "พอดีหน้าต่าง"))
                    .focusable(true)
                    .tab_always(true)
                    .on_press(|s: &mut Screen, tx: &mut Tx| s.image_zoom.fit(tx))
                    .child(parts::small(format!("{}%", z.level()), Color::BLACK)),
            )
            .child(
                button(&icons::NEW, tr("Zoom in", "ขยายรูป"), 36.)
                    .opacity(if z.can_zoom_in() { 1. } else { 0.45 })
                    .on_press(|s: &mut Screen, tx: &mut Tx| s.image_zoom.zoom_in(tx)),
            );
        layer = layer.child(pane).child(zoom).child(
            button(&icons::DOWNLOAD, tr("Save image", "บันทึกรูปภาพ"), 40.)
                .absolute(w - 100., 14.)
                .on_press(Screen::save_picture),
        );
    } else {
        let message = if p.image.error().is_some() {
            tr("Unable to load this image.", "ไม่สามารถโหลดรูปภาพนี้ได้")
        } else {
            tr("Loading image…", "กำลังโหลดรูปภาพ…")
        };
        layer = layer.child(
            el().w_full()
                .h_full()
                .center()
                .child(parts::small(message, Color::WHITE)),
        );
    }
    if p.save_failed {
        layer = layer.child(
            el().absolute(0., h - 110.).w_full().center().child(
                el().padding(8.)
                    .radius(8.)
                    .fill(Color::BLACK.alpha(0.85))
                    .child(parts::small(
                        tr("Could not save. Try a new file name.", "บันทึกไม่ได้ ลองใช้ชื่อไฟล์ใหม่"),
                        Color::WHITE,
                    )),
            ),
        );
    }
    if p.index > 0 {
        layer = layer.child(
            button(&icons::BACK, tr("Previous image", "รูปก่อนหน้า"), 40.)
                .absolute(12., h / 2. - 20.)
                .on_press(|s: &mut Screen| s.change_image(-1)),
        );
    }
    if p.index + 1 < p.paths.len() {
        layer = layer.child(
            button(&icons::NEXT, tr("Next image", "รูปถัดไป"), 40.)
                .absolute(w - 52., h / 2. - 20.)
                .on_press(|s: &mut Screen| s.change_image(1)),
        );
    }
    over.push(
        layer.child(
            button(&icons::CLOSE, tr("Close preview", "ปิดตัวอย่างรูปภาพ"), 40.)
                .absolute(w - 52., 14.)
                .on_press(Screen::close_image),
        ),
    );
}
