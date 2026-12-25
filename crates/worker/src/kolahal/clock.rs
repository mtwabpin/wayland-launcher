//! Dates and times as Lua's `os` library and Kolahal's `fmt.day` give them, in the zone of the computer. The worker has read the zone
//! before it closed its sandbox, so nothing here asks the launcher.
use serde_json::{Value, json};

const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

pub fn now() -> f64 {
    std::time::UNIX_EPOCH.elapsed().map_or(0.0, |d| d.as_secs_f64())
}

fn empty() -> libc::tm {
    // SAFETY: `tm` is numbers and one pointer that may be null, so all zeros is one.
    unsafe { std::mem::zeroed() }
}

/// None for a time that has no date.
pub fn local(at: i64, utc: bool) -> Option<libc::tm> {
    let mut tm = empty();
    // SAFETY: both read one number and write one `tm`, and both are ours. They return null when the year is too large.
    let done = unsafe { if utc { libc::gmtime_r(&at, &mut tm) } else { libc::localtime_r(&at, &mut tm) } };
    (!done.is_null()).then_some(tm)
}

/// The second of a date. Too large and too small parts carry over, so day 32 is in the next month. This isn't `mktime`, which looks at the
/// file of the zone each time, and that ends the worker: its sandbox has no files. `summer` decides for the hour that a clock shows twice.
fn second(year: i64, month: i64, day: i64, seconds: i64, summer: Option<bool>) -> i64 {
    // How far ahead of UTC a clock here is at that second, and whether it is summer time.
    let zone = |at: i64| local(at, false).map_or((0, false), |t| (t.tm_gmtoff, t.tm_isdst > 0));
    second_in(zone, [year, month, day, seconds], summer)
}
fn second_in(zone: impl Fn(i64) -> (i64, bool), [year, month, day, seconds]: [i64; 4], summer: Option<bool>) -> i64 {
    let (year, month) = (year + (month - 1).div_euclid(12), (month - 1).rem_euclid(12));
    // Days since 1970, by years that begin in March: then the odd day is the last one.
    let (y, m) = if month < 2 { (year - 1, month + 10) } else { (year, month - 2) };
    let days = y * 365 + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + (153 * m + 2) / 5 + day - 1 - 719_468;
    let wall = days * 86400 + seconds;
    let [early, late] = [-86400, 86400].map(|near| wall - zone(wall + near).0);
    let fits = |at: i64| at + zone(at).0 == wall;
    match (fits(early), fits(late)) {
        (true, true) if summer.is_some_and(|s| zone(early).1 != s) => late,
        // In spring an hour is missing. A time in it is the same time after the change.
        (false, true) => late,
        _ => early,
    }
}
pub fn day(year: i32, month: i32, day: i32) -> i64 {
    second(year.into(), month.into(), day.into(), 0, None)
}
/// "2026-12-24": its first second.
pub fn parse_day(text: &str) -> Option<i64> {
    let mut parts = text.trim().split('-');
    let mut next = |digits: usize| parts.next().filter(|p| p.len() == digits && p.bytes().all(|b| b.is_ascii_digit()))?.parse::<i32>().ok();
    let (y, m, d) = (next(4)?, next(2)?, next(2)?);
    let at = day(y, m, d);
    let tm = local(at, false)?;
    (parts.next().is_none() && (tm.tm_mon + 1, tm.tm_mday) == (m, d)).then_some(at)
}
/// The start of that day, here.
pub fn midnight(at: i64) -> i64 {
    parse_day(&iso(at)).unwrap_or(at)
}
pub fn iso(at: i64) -> String {
    local(at, false).map_or_else(String::new, |t| format!("{:04}-{:02}-{:02}", t.tm_year as i64 + 1900, t.tm_mon + 1, t.tm_mday))
}
/// How many midnights lie between two times.
pub fn days_between(from: i64, to: i64) -> i64 {
    let start = |at| local(at, false).map_or(0, |t| day(t.tm_year.saturating_add(1900), t.tm_mon + 1, t.tm_mday));
    (start(to).saturating_sub(start(from)).saturating_add(43200)).div_euclid(86400)
}

/// `os.time{ year = …, month = …, day = … }`
pub fn time(parts: &Value) -> Result<i64, String> {
    let part = |name: &str, or: Option<i64>| -> Result<i32, String> {
        let v = &parts[name];
        // “12” is a number too, as everywhere in Lua.
        let n =
            v.as_i64().or_else(|| v.as_f64().filter(|n| n.fract() == 0.0).map(|n| n as i64)).or_else(|| v.as_str()?.trim().parse().ok());
        match n.or(if v.is_null() { or } else { None }) {
            Some(n) => i32::try_from(n).map_err(|_| format!("field '{name}' is out-of-bound")),
            None if v.is_null() => Err(format!("field '{name}' missing in date table")),
            None => Err(format!("field '{name}' is not an integer")),
        }
    };
    let (year, month, day) = (part("year", None)?, part("month", None)?, part("day", None)?);
    let seconds = i64::from(part("hour", Some(12))?) * 3600 + i64::from(part("min", Some(0))?) * 60 + i64::from(part("sec", Some(0))?);
    Ok(second(year.into(), month.into(), day.into(), seconds, parts["isdst"].as_bool()))
}

/// `os.date(format, time)`
pub fn date(format: &str, at: i64) -> Result<Value, String> {
    let (utc, format) = format.strip_prefix('!').map_or((false, format), |f| (true, f));
    let tm = local(at, utc).ok_or("date result cannot be represented in this installation")?;
    if format.starts_with("*t") {
        return Ok(json!({
            "year": tm.tm_year as i64 + 1900, "month": tm.tm_mon + 1, "day": tm.tm_mday,
            "hour": tm.tm_hour, "min": tm.tm_min, "sec": tm.tm_sec,
            "wday": tm.tm_wday + 1, "yday": tm.tm_yday + 1, "isdst": tm.tm_isdst > 0,
        }));
    }
    let mut signs = format.chars();
    while let Some(c) = signs.next() {
        let known = |c: char| "aAbBcCdDeFgGhHIjmMnprRStTuUVwWxXyYzZ%".contains(c);
        if c == '%' && !signs.next().is_some_and(|c| if "EO".contains(c) { signs.next().is_some_and(known) } else { known(c) }) {
            return Err(format!("invalid conversion specifier in '{}'", format.chars().take(40).collect::<String>()));
        }
    }
    if format.is_empty() {
        return Ok("".into());
    }
    // One more character tells an empty result from one that had no room.
    let wanted = std::ffi::CString::new(format!("{format}.")).map_err(|_| "a format can't have a zero byte")?;
    let mut out = vec![0u8; 200 + format.len() * 40];
    // SAFETY: it writes at most `out.len()` bytes into `out`, and reads a text that ends with a zero byte, and one `tm`.
    let n = unsafe { libc::strftime(out.as_mut_ptr().cast(), out.len(), wanted.as_ptr(), &tm) };
    out.truncate(n.saturating_sub(1));
    Ok(String::from_utf8_lossy(&out).into())
}

/// "15:00"
pub fn clock(at: i64) -> String {
    local(at, false).map_or_else(String::new, |t| format!("{:02}:{:02}", t.tm_hour, t.tm_min))
}
fn short(t: &libc::tm, now: &libc::tm) -> String {
    let month = MONTHS.get(t.tm_mon as usize).copied().unwrap_or_default();
    let year = if t.tm_year == now.tm_year { String::new() } else { format!(" {}", t.tm_year as i64 + 1900) };
    format!("{} {month}{year}", t.tm_mday)
}
/// "Today", "Tomorrow", "Yesterday", "Tue 20 Oct"
pub fn day_name(at: i64, now: i64) -> String {
    let (Some(t), Some(n)) = (local(at, false), local(now, false)) else { return String::new() };
    match days_between(now, at) {
        0 => "Today".into(),
        1 => "Tomorrow".into(),
        -1 => "Yesterday".into(),
        _ => format!("{} {}", DAYS.get(t.tm_wday as usize).copied().unwrap_or_default(), short(&t, &n)),
    }
}
/// "now", "12 min", "2 h", "3 d", "3 Dec"
pub fn ago(at: i64, now: i64) -> String {
    match now.saturating_sub(at) / 60 {
        ..1 => "now".into(),
        m @ 1..60 => format!("{m} min"),
        m @ 60..1440 => format!("{} h", m / 60),
        m @ 1440..10080 => format!("{} d", m / 1440),
        _ => match (local(at, false), local(now, false)) {
            (Some(t), Some(n)) => short(&t, &n),
            _ => String::new(),
        },
    }
}
/// "4h 12m", "3h", "38m"
pub fn duration(seconds: i64) -> String {
    let minutes = seconds.unsigned_abs() / 60;
    let text = match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    };
    if seconds < 0 && text != "0m" { format!("-{text}") } else { text }
}
/// "1:04:12", "4:12"
pub fn running(seconds: i64) -> String {
    let s = seconds.max(0);
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

#[cfg(test)]
mod tests {
    use super::*;

    // In whatever zone the tests run.
    #[test]
    fn dates_there_and_back() {
        let noon = time(&json!({ "year": 2026, "month": 12, "day": 24 })).unwrap();
        let t = date("*t", noon).unwrap();
        let parts: Vec<i64> = ["year", "month", "day", "hour", "wday", "yday"].iter().map(|n| t[n].as_i64().unwrap()).collect();
        assert_eq!(parts, [2026, 12, 24, 12, 5, 358]);
        assert_eq!(date("%Y-%m-%d %H:%M %a %b %%", noon).unwrap(), "2026-12-24 12:00 Thu Dec %");
        assert_eq!(date("!%Y-%m-%dT%H:%M:%SZ", 0).unwrap(), "1970-01-01T00:00:00Z");
        assert_eq!(time(&json!({ "year": 2026, "month": 12, "day": 32, "hour": 12.0 })).map(iso).unwrap(), "2027-01-01");
        assert_eq!(time(&json!({ "year": "2026", "month": "12", "day": "24" })).unwrap(), noon);
        assert_eq!(time(&json!({ "year": 2026 })).unwrap_err(), "field 'month' missing in date table");
        assert!(
            time(&json!({ "year": 2026, "month": 1.5, "day": 1 })).is_err()
                && time(&json!({ "year": 1i64 << 40, "month": 1, "day": 1 })).is_err()
        );
        assert_eq!((iso(noon).as_str(), clock(noon).as_str()), ("2026-12-24", "12:00"));
        assert_eq!(parse_day("2026-12-24").map(iso).as_deref(), Some("2026-12-24"));
        for bad in ["2026-02-31", "2026-1-1", "26-01-01", "2026-12-24-", "", "today", "+026-01-01"] {
            assert_eq!(parse_day(bad), None, "{bad}");
        }
        assert!(date("%Q", 0).is_err() && date("%", 0).is_err() && date("%E", 0).is_err() && date("a\0b", 0).is_err());
        assert!(date("%Y", i64::MAX).is_err());
        assert!(date("", 0).unwrap() == "" && date("%Ey %Od", 0).unwrap().is_string());
    }

    /// A zone with summer time from the second 1000 hours to 5000 hours after 1 January 2026.
    #[test]
    fn the_hour_that_is_missing_and_the_one_that_comes_twice() {
        let start = 20_454 * 86400;
        let zone = |at: i64| if (1000 * 3600..5000 * 3600).contains(&(at - start)) { (7200, true) } else { (3600, false) };
        let at = |hours: i64, summer| (second_in(zone, [2026, 1, 1, hours * 3600], summer) - start) / 3600;
        assert_eq!(second_in(zone, [2026, 1, 1, 3600], None), start);
        // One hour ahead, then the clock goes from 1001 to 1002, and later from 5002 back to 5001.
        assert_eq!([1000, 1001, 1002, 1003].map(|h| at(h, None)), [999, 1000, 1000, 1001]);
        assert_eq!([5000, 5001, 5002].map(|h| at(h, None)), [4998, 4999, 5001]);
        assert_eq!((at(5001, Some(true)), at(5001, Some(false))), (4999, 5000));
        // Parts that are too large or too small.
        let day = |y, m, d| second_in(|_| (0, false), [y, m, d, 0], None) / 86400;
        assert_eq!(
            (day(1970, 1, 1), day(2026, 14, 1), day(2027, 0, 32), day(2028, 3, 0)),
            (0, day(2027, 2, 1), day(2027, 1, 1), day(2028, 2, 29))
        );
    }

    #[test]
    fn times_in_words() {
        let at = |day, hour| time(&json!({ "year": 2026, "month": 12, "day": day, "hour": hour })).unwrap();
        let now = at(24, 23);
        assert_eq!([24, 25, 23, 28].map(|d| day_name(at(d, 1), now)), ["Today", "Tomorrow", "Yesterday", "Mon 28 Dec"]);
        assert_eq!(day_name(day(2027, 1, 1), now), "Fri 1 Jan 2027");
        assert_eq!([0, 59, 60, 3600 * 5, 86400 * 3, -99].map(|s| ago(now - s, now)), ["now", "now", "1 min", "5 h", "3 d", "now"]);
        assert_eq!(ago(at(3, 1), now), "3 Dec");
        assert_eq!([0, 59, 2280, 10800, 15120, -15120].map(duration), ["0m", "0m", "38m", "3h", "4h 12m", "-4h 12m"]);
        assert_eq!([5, 252, 3852].map(running), ["0:05", "4:12", "1:04:12"]);
        assert_eq!((ago(i64::MIN, i64::MAX), day_name(i64::MAX, 0)), (String::new(), String::new()));
    }
}
