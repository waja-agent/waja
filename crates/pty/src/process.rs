//! What the system tells of the processes of a terminal: which of them are only copies of the shell that
//! started them, as those of a subshell are, and how those ended that nobody has asked about yet.

use rustix::process::{Pid, Signal};

/// A process, as it was when the system was asked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Process {
    pub pid: Pid,
    /// The process that started it.
    pub parent: i32,
    pub group: i32,
    /// It runs what the process ran that started it: nothing else was begun in it.
    pub copy: bool,
    /// It was told to stop, and does nothing any more.
    pub stopped: bool,
    /// How it ended, as `wait` tells it, when the process that started it has not asked yet.
    pub ended: Option<i32>,
}

impl Process {
    pub fn lives(&self) -> bool {
        self.ended.is_none()
    }

    pub fn child_of(&self, pid: Pid) -> bool {
        self.parent == pid.as_raw_nonzero().get()
    }

    /// Whether it ended, and in another way than by a Ctrl+C.
    pub fn ended_well(&self) -> bool {
        self.ended.is_some_and(|status| status & 0x7f != Signal::INT.as_raw())
    }
}

/// The processes that this one started, for as long as it has not asked how they ended.
#[cfg(target_os = "macos")]
pub(crate) fn children(of: Pid) -> Vec<Process> {
    system::children(of).into_iter().filter_map(process).collect()
}

/// The process with this number, if there is one.
#[cfg(target_os = "macos")]
pub(crate) fn process(pid: Pid) -> Option<Process> {
    /// `SSTOP` and `SZOMB` of `sys/proc.h`.
    const STOPPED: u32 = 4;
    const ENDED: u32 = 5;
    /// `PROC_FLAG_EXEC` of `sys/proc_info.h`: it has begun a program.
    const BEGUN: u32 = 0x4000;

    let about = system::about(pid)?;
    let [flags, status, end, _, parent] = [about[0], about[1], about[2], about[3], about[4]];
    Some(Process {
        pid,
        parent: parent.cast_signed(),
        group: about[25].cast_signed(),
        copy: flags & BEGUN == 0,
        // it counts as stopped from the signal on, and still starts a process or takes note of an end
        stopped: status == STOPPED && !system::runs(pid),
        ended: (status == ENDED).then_some(end.cast_signed()),
    })
}

/// The two calls of `libproc.h`, which is in the system library of macOS.
#[cfg(target_os = "macos")]
mod system {
    use rustix::process::Pid;
    use std::ffi::{c_int, c_void};

    // SAFETY: these are the declarations of `libproc.h`, unchanged since macOS 10.5.
    #[allow(unsafe_code)]
    unsafe extern "C" {
        fn proc_listpids(kind: u32, of: u32, buffer: *mut c_void, size: c_int) -> c_int;
        fn proc_pidinfo(pid: c_int, flavor: c_int, arg: u64, buffer: *mut c_void, size: c_int) -> c_int;
    }

    /// The numbers of the processes that this one started, of 1024 at most.
    #[allow(unsafe_code)]
    pub fn children(of: Pid) -> Vec<Pid> {
        /// `PROC_PPID_ONLY`
        const STARTED_BY: u32 = 6;
        let mut pids = [0 as c_int; 1024];
        // SAFETY: the system writes at most as many bytes as it is told, the size of `pids`, which
        // lives through the call and may hold any numbers. It keeps no pointer to it.
        let written = unsafe {
            proc_listpids(
                STARTED_BY,
                of.as_raw_nonzero().get().cast_unsigned(),
                pids.as_mut_ptr().cast(),
                size_of_val(&pids) as c_int,
            )
        };
        let count = usize::try_from(written).unwrap_or(0) / size_of::<c_int>();
        pids.iter().take(count).filter_map(|&pid| Pid::from_raw(pid)).collect()
    }

    /// `struct proc_bsdinfo`, 136 bytes: the flags, the state, the end as `wait` tells it, the number of the
    /// process and that of the one that started it come first, and the process group is the 26th number.
    pub fn about(pid: Pid) -> Option<[u32; 34]> {
        /// `PROC_PIDTBSDINFO`, and its argument for processes that have ended as well.
        const ABOUT: c_int = 3;
        const ENDED_TOO: u64 = 1;
        ask(pid, ABOUT, ENDED_TOO)
    }

    /// Whether it runs at this moment, by the number of its running threads in `struct proc_taskinfo`,
    /// 96 bytes.
    pub fn runs(pid: Pid) -> bool {
        /// `PROC_PIDTASKINFO`
        const TASK: c_int = 4;
        ask::<24>(pid, TASK, 0).is_some_and(|task| task[22] > 0)
    }

    /// An answer of `N` numbers.
    #[allow(unsafe_code)]
    fn ask<const N: usize>(pid: Pid, flavor: c_int, arg: u64) -> Option<[u32; N]> {
        let mut answer = [0u32; N];
        let size = size_of_val(&answer) as c_int;
        // SAFETY: the system writes at most as many bytes as it is told, the size of `answer`, which
        // lives through the call and may hold any numbers. It keeps no pointer to it.
        let written = unsafe {
            proc_pidinfo(
                pid.as_raw_nonzero().get(),
                flavor,
                arg,
                answer.as_mut_ptr().cast(),
                size,
            )
        };
        (written == size).then_some(answer)
    }
}

/// The processes that this one started, for as long as it has not asked how they ended.
#[cfg(target_os = "linux")]
pub(crate) fn children(of: Pid) -> Vec<Process> {
    proc::children(std::path::Path::new("/proc"), of)
}

/// The process with this number, if there is one.
#[cfg(target_os = "linux")]
pub(crate) fn process(pid: Pid) -> Option<Process> {
    proc::told(std::path::Path::new("/proc"), pid)
}

/// Linux tells it in `/proc/<number>/stat`. The tests read such files on every platform.
#[cfg(any(target_os = "linux", test))]
mod proc {
    use super::Process;
    use rustix::process::Pid;
    use std::path::Path;

    pub fn children(folder: &Path, of: Pid) -> Vec<Process> {
        let Ok(entries) = std::fs::read_dir(folder) else {
            return Vec::new();
        };
        entries
            .filter_map(|entry| Pid::from_raw(entry.ok()?.file_name().to_str()?.parse().ok()?))
            .filter_map(|pid| told(folder, pid))
            .filter(|one| one.child_of(of))
            .collect()
    }

    pub fn told(folder: &Path, pid: Pid) -> Option<Process> {
        let stat = std::fs::read_to_string(folder.join(pid.as_raw_nonzero().to_string()).join("stat")).ok()?;
        read(pid, &stat)
    }

    /// The process from its `stat`. The name of the program stands in brackets there and may hold any
    /// letter, so what is behind the last one counts.
    fn read(pid: Pid, stat: &str) -> Option<Process> {
        /// `PF_FORKNOEXEC`: it was forked and has begun no program.
        const COPY: u64 = 0x40;
        // from the third field of proc_pid_stat(5) on: the state, the parent, the process group
        let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
        let number = |field: usize| fields.get(field - 3)?.parse::<u64>().ok();
        let state = *fields.first()?;
        Some(Process {
            pid,
            parent: i32::try_from(number(4)?).ok()?,
            group: i32::try_from(number(5)?).ok()?,
            copy: number(9)? & COPY != 0,
            stopped: matches!(state, "T" | "t"),
            ended: if state == "Z" {
                Some(i32::try_from(number(52)?).ok()?)
            } else {
                None
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::proc::{children, told};
    use rustix::process::Pid;
    use waja_util::TempDir;

    /// As Linux 6 told it of a subshell that is held, and of what was started in it.
    #[test]
    fn what_linux_tells_of_the_processes_of_a_shell_is_read() {
        let proc = TempDir::new("waja-proc").unwrap();
        let rest = "10814962 7102464 0 18446744073709551615 0 0 0 0 0 0 0 0 0 0 0 0 17 1 0 0 0 0 0 0 0 0 0 0 0 0";
        for (pid, name, state, parent, group, flags, end) in [
            (2, "bash", "S", 1, 2, 4_194_560, 0),
            (3, "bash", "T", 2, 3, 4_194_368, 0),
            (4, "a) S 1 (b", "Z", 3, 3, 4_228_364, 2),
            (5, "sh", "Z", 3, 3, 4_227_084, 0),
            (6, "sh", "Z", 3, 3, 4_227_084, 1792),
            (7, "sleep", "S", 3, 3, 4_194_560, 0),
        ] {
            let stat = format!(
                "{pid} ({name}) {state} {parent} {group} 1 0 -1 {flags} 91 0 0 0 0 0 0 0 20 0 1 0 {rest} {end}\n"
            );
            std::fs::create_dir(proc.path().join(pid.to_string())).unwrap();
            std::fs::write(proc.path().join(format!("{pid}/stat")), stat).unwrap();
        }
        std::fs::create_dir(proc.path().join("8")).unwrap(); // it ended meanwhile
        std::fs::create_dir(proc.path().join("sys")).unwrap();
        let pid = |number| Pid::from_raw(number).unwrap();

        let mut there = children(proc.path(), pid(3));
        there.sort_by_key(|one| one.pid.as_raw_nonzero());
        let ended: Vec<_> = there.iter().map(|one| (one.ended, one.ended_well())).collect();
        assert_eq!(
            ended,
            [(Some(2), false), (Some(0), true), (Some(1792), true), (None, false)]
        );
        assert!(
            there
                .iter()
                .all(|one| (one.parent, one.group, one.copy, one.stopped) == (3, 3, false, false))
        );
        let shell = told(proc.path(), pid(3)).unwrap();
        assert_eq!(
            (shell.parent, shell.group, shell.copy, shell.stopped),
            (2, 3, true, true)
        );
        assert_eq!(children(proc.path(), pid(2)), [shell]);
        assert!(!told(proc.path(), pid(2)).unwrap().copy);
        assert!(told(proc.path(), pid(8)).is_none() && told(proc.path(), pid(9)).is_none());
    }
}
