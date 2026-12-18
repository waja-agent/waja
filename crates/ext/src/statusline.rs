//! The status line: short items above the input box. In this phase only its items, which modules
//! add and nothing draws yet.

use waja_core::App;
use waja_core::hooks::{Extras, Plugin, Point};
use waja_util::Result;

/// One item of the status line.
#[derive(Clone, Default)]
pub struct Item {
    /// What is shown: one short line that starts with the item's mark; nothing while it is empty.
    pub text: String,
    /// What it is called where items are listed; its name when empty.
    pub title: String,
    /// Not shown until the user turns it on.
    pub off: bool,
    /// Free space for extensions.
    pub extras: Extras,
}

/// All status items by name, in order. Modules add theirs to the result.
pub const ITEMS: Point<(), Vec<(String, Item)>> = Point::new("extensions.statusline.items");

pub const PLUGIN: Plugin = Plugin {
    id: "statusline",
    setup: |_| Ok(()),
};

/// All status items by name: here none. Modules add theirs, each what it has to show.
pub fn items(app: &App) -> Result<Vec<(String, Item)>> {
    ITEMS.call(app, (), |_, ()| Ok(Vec::new()))
}
