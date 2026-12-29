//! Calendar days as a count since 1970-01-01, in the PC's local time.
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTimeAsFileTime};
use windows::Win32::System::Time::SystemTimeToFileTime;

pub fn from_ymd(y: i32, m: u32, d: u32) -> i32 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (m as i32 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i32 - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}

pub fn to_ymd(day: i32) -> (i32, u32, u32) {
    let z = day + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + (m <= 2) as i32, m, d)
}

pub fn iso(day: i32) -> String {
    let (y, m, d) = to_ymd(day);
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn parse_iso(s: &str) -> Option<i32> {
    let mut p = s.trim().split('-');
    let (y, m, d) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?);
    let day = from_ymd(y, m, d);
    (p.next().is_none() && to_ymd(day) == (y, m, d)).then_some(day)
}

const MONTHS: [&str; 12] =
    ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

pub fn short(day: i32) -> String {
    let (_, m, d) = to_ymd(day);
    format!("{d} {}", MONTHS[m as usize - 1])
}

pub fn month_name(day: i32) -> &'static str {
    MONTHS[to_ymd(day).1 as usize - 1]
}

pub fn weekday(day: i32) -> &'static str {
    ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][day.rem_euclid(7) as usize]
}

pub fn today() -> i32 {
    let t = unsafe { GetLocalTime() };
    from_ymd(t.wYear as i32, t.wMonth as u32, t.wDay as u32)
}

fn ticks(f: FILETIME) -> i64 {
    ((f.dwHighDateTime as i64) << 32) | f.dwLowDateTime as i64
}

/// (now, last local midnight) as UTC ticks of 100 ns since 1601.
pub fn now_and_midnight() -> (i64, i64) {
    unsafe {
        let now = ticks(GetSystemTimeAsFileTime());
        let local: SYSTEMTIME = GetLocalTime();
        let mut f = FILETIME::default();
        if SystemTimeToFileTime(&local, &mut f).is_err() {
            return (now, now);
        }
        const DAY: i64 = 864_000_000_000;
        (now, now - ticks(f).rem_euclid(DAY))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calendar_round_trips() {
        assert_eq!(from_ymd(1970, 1, 1), 0);
        assert_eq!(from_ymd(2026, 12, 29), 20816);
        assert_eq!(weekday(from_ymd(2026, 12, 29)), "Tue");
        for d in -1000..60000 {
            let (y, m, dd) = to_ymd(d);
            assert_eq!(from_ymd(y, m, dd), d);
        }
        assert_eq!(parse_iso("2028-02-29"), Some(from_ymd(2028, 2, 29)));
        assert_eq!(parse_iso("2027-02-29"), None);
    }
}
