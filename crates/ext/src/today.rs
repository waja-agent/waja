//! Today's date in the system prompt: a model does not know it.

use waja_core::config;
use waja_core::hooks::{Plugin, Setup};
use waja_util::Result;
use waja_util::time::local_time;

use crate::agent;

pub const PLUGIN: Plugin = Plugin { id: "today", setup };

fn setup(setup: &mut Setup) -> Result<()> {
    setup.after(&agent::SECTIONS, 0, |app, call| {
        let day = local_time(app.now());
        let date = format!("{:04}-{:02}-{:02}", day.year, day.month, day.day);
        if let Some(sections) = call.result.as_mut() {
            agent::put(sections, "date", &config::prompt(app, "date")?.replace("{date}", &date));
        }
        Ok(())
    });
    Ok(())
}
