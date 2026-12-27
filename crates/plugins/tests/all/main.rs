#[allow(dead_code)] // each test binary uses a part of the shared helpers
#[path = "../../../ext/tests/all/support.rs"]
mod support;

#[path = "../../../protocol/tests/all/schema.rs"]
mod schema;

mod anthropic;
mod app;
mod chatgpt;
mod claude;
mod front;
mod gemini;
mod keeper;
mod keeper_clock;
mod keeper_kept;
mod keeper_log;
mod keeper_meter;
mod pipe;
mod quota;
mod rooms;
mod rooms_places;
mod rooms_talk;
