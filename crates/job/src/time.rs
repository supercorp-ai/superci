//! The time as GitHub's runner writes it, and waits.
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Now: `2026-12-23 14:05:09Z`.
pub fn now() -> String { said(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())) }

/// Now, as GitLab's runner writes it before a line of its own: `2026-12-23T14:05:09.120000Z 00O `.
pub fn stamp() -> String {
    let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    format!("{}.{:06}Z 00O ", said(d.as_secs()).trim_end_matches('Z').replace(' ', "T"), d.subsec_micros())
}

/// Waits until `is` so, this long at most, looking again after each `each`; whether it is.
pub fn until(most: Duration, each: Duration, mut is: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + most;
    loop {
        if is() { return true }
        if Instant::now() >= end { return false }
        std::thread::sleep(each);
    }
}

fn said(seconds: u64) -> String {
    let (days, s) = (seconds / 86_400, seconds % 86_400);
    // (The civil date of a day: Howard Hinnant's algorithm.)
    let z = days + 719_468;
    let (era, of) = (z / 146_097, z % 146_097);
    let year = (of - of / 1460 + of / 36_524 - of / 146_096) / 365;
    let day = of - (365 * year + year / 4 - year / 100);
    let m = (5 * day + 2) / 153;
    let (month, year) = (if m < 10 { m + 3 } else { m - 9 }, year + era * 400);
    format!("{:04}-{month:02}-{:02} {:02}:{:02}:{:02}Z", year + u64::from(month <= 2), day - (153 * m + 2) / 5 + 1, s / 3600, s / 60 % 60, s % 60)
}

#[test]
fn what_comes_is_waited_for_and_what_does_not_is_not_waited_on() {
    let (mut looked, moment) = (0, Duration::from_millis(1));
    assert!(until(Duration::from_secs(9), moment, || { looked += 1; looked > 2 }) && looked == 3);
    assert!(!until(moment, moment, || false));
}

#[test]
fn a_time_is_said_as_githubs_runner_says_it() {
    for (seconds, is) in [(0, "1970-01-01 00:00:00Z"), (951_782_400, "2000-02-29 00:00:00Z"), (1_078_012_800, "2004-02-29 00:00:00Z"), (920_246_400, "1999-03-01 00:00:00Z"), (1_797_998_709, "2026-12-23 04:05:09Z"), (1_798_761_599, "2026-12-31 23:59:59Z")] { assert_eq!(said(seconds), is) }
}
