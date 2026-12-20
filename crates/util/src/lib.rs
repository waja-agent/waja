//! Shared foundations: errors, files, locks, ids, time, cancellation, POSIX glue, text.

pub mod cancel;
pub mod child;
pub mod disk;
pub mod error;
pub mod fs;
pub mod hash;
pub mod id;
pub mod lock;
pub mod posix;
pub mod temp;
pub mod text;
pub mod time;
pub mod worktree;

pub use cancel::Cancel;
pub use error::{Error, Result};
pub use lock::FileLock;
pub use temp::TempDir;
pub use text::Utf8Stream;
