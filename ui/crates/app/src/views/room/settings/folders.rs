//! The folders that a room works with: its own, which stays, and those that the user has added.

use std::path::Path;

use rune::{El, Tx, col, row as row_of};
use waja_protocol::{RoomItem, RoomRules};

use super::fields::{about, leads};
use super::{AROUND, Change, Place, Sub, part, wrong};
use crate::card::tilde;
use crate::look::Ground;
use crate::views::chat::folder_dialog;
use crate::views::parts::{self, Kind, icons, lines, small, strong};
use crate::views::window::Screen;
use crate::words;

/// The row that leads here.
pub(super) const ROW: &str = "room-settings-to-folders";

impl Screen {
    fn adds_folder(&mut self, room: String, folder: String, tx: &mut Tx) {
        let Some(item) = self.shell.room(&room).map(|room| room.item) else {
            return;
        };
        let will_be = self.room.settings.will_be(item);
        if will_be.folder == folder || will_be.rules.folders.contains(&folder) {
            self.not_kept(room, Place::Folders, "โฟลเดอร์นี้อยู่ในห้องแล้ว", tx);
        } else {
            self.changes_room(room, Change::FolderIn(folder), tx);
        }
    }
}

/// The name of a folder, without where it lies.
fn name(folder: &str) -> String {
    let name = Path::new(folder).file_name().and_then(|name| name.to_str());
    parts::honest(name.unwrap_or(folder))
}

pub(super) fn row(on: &Ground, room: &RoomItem) -> El {
    let says = match room.rules.folders.len() {
        0 => name(&room.folder),
        more => format!("{} +{more}", name(&room.folder)),
    };
    leads(on, ROW, words::FOLDER, says, Sub::Folders)
}

pub(super) fn page(s: &Screen, on: &Ground, room: &RoomItem) -> El {
    let lang = on.lang;
    let own = part()
        .px(AROUND)
        .child(strong(lang.text("โฟลเดอร์หลัก"), on.ink).role("heading"))
        .child(parts::folder_text(
            on,
            "room-settings-folder",
            &tilde(&room.folder, &s.home),
        ))
        .child(lines(lang.text("เปลี่ยนโฟลเดอร์ของห้องที่สร้างแล้วไม่ได้"), on.mute));
    let folders = &room.rules.folders;
    let full = folders.len() >= RoomRules::FOLDERS;
    let id = room.id.clone();
    let add = parts::button(on, Kind::Plain, lang.text("เพิ่มโฟลเดอร์"))
        .small()
        .icon(&icons::NEW)
        .off(full)
        .on_press(move |_: &mut Screen, tx: &mut Tx| {
            let id = id.clone();
            folder_dialog(lang, tx, move |s: &mut Screen, path, tx| s.adds_folder(id, path, tx));
        })
        .build();
    let one = |folder: &String| {
        let (of, own) = (room.id.clone(), folder.clone());
        let out = parts::button(on, Kind::Plain, lang.takes_folder_out(&name(folder)))
            .ghost()
            .round(&icons::CLOSE)
            .on_press(move |s: &mut Screen, tx: &mut Tx| {
                s.changes_room(of.clone(), Change::FolderOut(own.clone()), tx);
            })
            .build();
        row_of()
            .key(format!("room-folder-{folder}"))
            .w_full()
            .gap(4.)
            .items_center()
            .child(
                parts::folder_text(on, &format!("folder-{folder}"), &tilde(folder, &s.home))
                    .grow(1.)
                    .w(0.),
            )
            .child(out)
    };
    let more = part()
        .px(AROUND)
        .child(
            row_of()
                .w_full()
                .items_center()
                .child(strong(lang.text("โฟลเดอร์ที่เพิ่ม"), on.ink).role("heading").grow(1.))
                .child(small(format!("{}/{}", folders.len(), RoomRules::FOLDERS), on.mute)),
        )
        .children(folders.iter().map(one))
        .child(row_of().child(add))
        .children(wrong(on, s.room.settings.wrong(&room.id, Place::Folders)));
    col().w_full().gap(24.).child(own).child(more).child(about(
        on,
        "เอเจนต์รู้ว่ามีโฟลเดอร์เหล่านี้ให้ใช้ สิทธิ์ยังเหมือนเดิม สิ่งที่ต้องถามคุณก่อนก็ยังถาม",
    ))
}
