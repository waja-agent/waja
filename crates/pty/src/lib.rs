//! A bash that stays alive between commands inside a pseudo-terminal. Its prompt is a marker no
//! output can hold, so the end of a command and its exit code are known and not guessed.

mod clean;
mod folder;
mod follow;
mod process;
mod shell;

pub use clean::clean;
pub use follow::{Followed, LIMIT, POLL, RUN, TIMEOUT_HINT, Timers, WAIT, follow};
pub use shell::{Shell, Spawn, close_all, marker};
