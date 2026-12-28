//! Shared foundations: errors, files, locks, ids, time, cancellation, POSIX glue, text.

pub mod cancel;
pub mod child;
pub mod diff;
pub mod error;
mod folder;
pub mod fs;
mod git;
pub mod hash;
pub mod html;
pub mod id;
pub mod lock;
pub mod posix;
pub mod remote;
pub mod temp;
pub mod text;
pub mod time;
pub mod workcopy;
pub mod worktree;

pub use cancel::Cancel;
pub use error::{Error, Result};
pub use lock::FileLock;
pub use temp::TempDir;
pub use text::Utf8Stream;
