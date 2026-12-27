use std::time::{Duration, Instant};
use waja_util::time::{local_time, now_unix, rfc3339, thread_time};

/// Days since 1970-01-01 for a civil date (proleptic Gregorian).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[test]
fn a_thread_that_waits_uses_no_time_of_its_own() {
    let begun = thread_time();
    std::thread::sleep(Duration::from_millis(300));
    assert!(thread_time() - begun < Duration::from_millis(100));
    // One that computes does: the loop ends by this clock alone, and never ahead of the real one.
    let (begun, real) = (thread_time(), Instant::now());
    while thread_time() - begun < Duration::from_millis(50) {}
    assert!(real.elapsed() >= Duration::from_millis(49));
}

#[test]
fn local_time_agrees_with_its_own_offset() {
    let t = local_time(1_800_000_000);
    let as_utc = days_from_civil(i64::from(t.year), i64::from(t.month), i64::from(t.day)) * 86_400
        + i64::from(t.hour) * 3600
        + i64::from(t.minute) * 60
        + i64::from(t.second);
    assert_eq!(as_utc - i64::from(t.offset_seconds), 1_800_000_000);
    assert!(t.offset_seconds.abs() <= 14 * 3600);
    assert!((1..=12).contains(&t.month));
    assert!(t.weekday <= 6);
}

#[test]
fn weekday_zero_is_monday() {
    let t = local_time(1_800_000_000);
    let days = days_from_civil(i64::from(t.year), i64::from(t.month), i64::from(t.day));
    // 1970-01-01 was a Thursday (weekday 3).
    assert_eq!(i64::from(t.weekday), (days + 3).rem_euclid(7));
}

#[test]
fn now_unix_is_after_2024() {
    assert!(now_unix() > 1_700_000_000);
}

#[test]
fn a_written_time_is_read_in_its_zone() {
    for (text, seconds) in [
        ("1970-01-01T00:00:00Z", 0),
        ("2027-01-15T09:00:00.000Z", 1_800_003_600),
        ("2027-01-15T16:00:00+07:00", 1_800_003_600),
        ("2027-01-15T05:30:00.5-03:30", 1_800_003_600),
        ("2024-02-29T23:59:59Z", 1_709_251_199),
        ("2024-03-01T00:00:00Z", 1_709_251_200),
        ("2000-12-31T00:00:00Z", 978_220_800),
        ("1969-12-31T23:59:59Z", -1),
    ] {
        assert_eq!(rfc3339(text), Some(seconds), "{text}");
    }
    for text in [
        "",
        "soon",
        "2027-01-15",
        "2027-01-15T09:00:00",
        "2027-13-15T09:00:00Z",
        "2027-01-15T24:00:00Z",
        "2027-01-15T09:00:00+0700",
        "2027-01-15T09:00:00.000Zx",
        "2027-01-1\u{e9}T09:00:00Z",
        "+027-01-15T09:00:00Z",
    ] {
        assert_eq!(rfc3339(text), None, "{text}");
    }
}
