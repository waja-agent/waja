//! The folder a process is in, as the system tells it. A prompt could carry the folder as well, but
//! a program can print what a prompt looks like, and a command can give the shell another one.

use std::path::PathBuf;

use rustix::process::Pid;

/// The folder the process `pid` is in, with its links resolved; `None` when the system does not
/// tell, or the folder is gone.
pub(crate) fn folder(pid: Pid) -> Option<PathBuf> {
    told(pid).filter(|path| path.is_dir())
}

#[cfg(target_os = "linux")]
fn told(pid: Pid) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{}/cwd", pid.as_raw_nonzero())).ok()
}

/// macOS has no `/proc`. It tells by `proc_pidinfo` of `libproc.h`, which is in the system library.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
fn told(pid: Pid) -> Option<PathBuf> {
    use std::ffi::{CStr, OsStr, c_int, c_void};
    use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};

    /// `PROC_PIDVNODEPATHINFO`: the current folder and the root of a process.
    const FOLDERS: c_int = 9;
    /// The size of its answer, `struct proc_vnodepathinfo`: for the folder and for the root, 152
    /// bytes that describe it and 1024 (`MAXPATHLEN`) for its path, which ends in a zero.
    const SIZE: usize = 2 * (PATH + 1024);
    const PATH: usize = 152;
    /// Where the number of the folder in its file system is, `vst_ino` of `struct vinfo_stat`.
    const INODE: std::ops::Range<usize> = 8..16;

    // SAFETY: this is the declaration of `libproc.h`, unchanged since macOS 10.5.
    unsafe extern "C" {
        fn proc_pidinfo(pid: c_int, flavor: c_int, arg: u64, buffer: *mut c_void, size: c_int) -> c_int;
    }

    let mut answer = [0u8; SIZE];
    // SAFETY: the system writes at most `SIZE` bytes, the size it is given, into `answer`, which is
    // that long, lives through the call and may hold any bytes. It keeps no pointer to it.
    let written = unsafe {
        proc_pidinfo(
            pid.as_raw_nonzero().get(),
            FOLDERS,
            0,
            answer.as_mut_ptr().cast(),
            SIZE as c_int,
        )
    };
    if usize::try_from(written) != Ok(SIZE) {
        return None;
    }
    let path = CStr::from_bytes_until_nul(&answer[PATH..PATH + 1024]).ok()?;
    let path = PathBuf::from(OsStr::from_bytes(path.to_bytes()));
    // the path of a folder that is gone is told too, and another one may be there by now
    let inode = u64::from_ne_bytes(answer[INODE].try_into().ok()?);
    (std::fs::metadata(&path).ok()?.ino() == inode).then_some(path)
}
