//! An image stays inside the application in a dialog, regardless of where it was attached.
use rune::{El, Tx, col, el};
use rune_kit::Dialog;

use super::{parts, window::Screen};
use crate::look::Ground;

pub(super) struct Preview {
    name: String,
    image: rune::Image,
}

impl Screen {
    pub(super) fn show_image(&mut self, path: &str, root: Option<&str>) {
        let Some(image) = self.host.as_ref().and_then(|host| host.image_preview(path, root)) else {
            self.note = Some(if self.shell.settings().language.english() {
                "This image is no longer available.".into()
            } else {
                "ไม่พบรูปภาพนี้แล้ว".into()
            });
            return;
        };
        self.image_preview = Some(Preview {
            name: parts::honest(path.rsplit('/').next().unwrap_or(path)),
            image,
        });
    }

    fn close_image(&mut self, tx: &mut Tx) {
        self.image_preview = None;
        self.back_to_field(tx);
    }
}

pub(super) fn dialog(s: &Screen, on: &Ground, size: (f32, f32), over: &mut Vec<El>) {
    let Some(preview) = &s.image_preview else { return };
    let image = &preview.image;
    let close = if on.lang.english() {
        "Close preview"
    } else {
        "ปิดตัวอย่างรูปภาพ"
    };
    let failed = if on.lang.english() {
        "Unable to load this image."
    } else {
        "ไม่สามารถโหลดรูปภาพนี้ได้"
    };
    let loading = if on.lang.english() {
        "Loading image…"
    } else {
        "กำลังโหลดรูปภาพ…"
    };
    let body = if image.error().is_some() {
        col().w_full().h_full().center().child(parts::lines(failed, on.mute))
    } else {
        col()
            .w_full()
            .h_full()
            .center()
            .child(
                el().key("preview-image")
                    .w_full()
                    .grow(1.)
                    .h(0.)
                    .min_h(0.)
                    .pixels_fit(image.pixels(), rune::SurfaceFit::Fit)
                    .role("image")
                    .label(preview.name.clone()),
            )
            .children((!image.is_ready()).then(|| parts::small(loading, on.mute)))
    };
    Dialog::new("image-preview", preview.name.clone())
        .open(true)
        .width((size.0 - 32.).min(1120.))
        .height((size.1 - 32.).min(860.))
        .body_padded(true)
        .close_label(close)
        .on_close_tx(Screen::close_image)
        .child(body)
        .build(&on.kit, over);
}
