use rustix::time::{ClockId, clock_gettime};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Broken-down local time. `weekday`: 0 = Monday.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub weekday: u32,
    pub offset_seconds: i32,
    pub zone: String,
}

pub fn now_unix() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
        Err(e) => -i64::try_from(e.duration().as_secs()).unwrap_or(i64::MAX),
    }
}

/// How long the calling thread has computed since it began. Time in which it waits, or in which the
/// computer does other work, is not counted. Only times of one thread can be compared.
pub fn thread_time() -> Duration {
    let time = clock_gettime(ClockId::ThreadCPUTime);
    Duration::new(time.tv_sec.unsigned_abs(), time.tv_nsec.unsigned_abs() as u32)
}

/// `unix_seconds` in the machine's local zone.
#[allow(unsafe_code)]
pub fn local_time(unix_seconds: i64) -> LocalTime {
    let t: libc::time_t = unix_seconds as libc::time_t;
    // SAFETY: `libc::tm` is integers plus a nullable pointer, so all-zero is valid.
    // `t` and `tm` are valid for `localtime_r`, which only writes `tm`; `tm` is read
    // only after a non-null return, and then `tm_zone` is null or points to a
    // NUL-terminated string owned by libc, copied before the block ends.
    let (tm, zone) = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return LocalTime {
                year: 1970,
                month: 1,
                day: 1,
                hour: 0,
                minute: 0,
                second: 0,
                weekday: 3,
                offset_seconds: 0,
                zone: "UTC".to_string(),
            };
        }
        let zone = if tm.tm_zone.is_null() {
            String::new()
        } else {
            std::ffi::CStr::from_ptr(tm.tm_zone).to_string_lossy().into_owned()
        };
        (tm, zone)
    };
    LocalTime {
        year: tm.tm_year + 1900,
        month: (tm.tm_mon + 1) as u32,
        day: tm.tm_mday as u32,
        hour: tm.tm_hour as u32,
        minute: tm.tm_min as u32,
        second: tm.tm_sec as u32,
        weekday: ((tm.tm_wday + 6) % 7) as u32,
        offset_seconds: tm.tm_gmtoff as i32,
        zone,
    }
}
