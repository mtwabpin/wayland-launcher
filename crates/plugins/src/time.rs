//! Dates and times for plugins, in seconds since 1970. Without a zone they are in the user's own time.
use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ZonedDateTime};
use serde_json::{Value, json};

pub fn now() -> f64 {
    std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_secs_f64()
}

fn zone(name: Option<&str>) -> Result<TimeZone, String> {
    match name {
        None => Ok(TimeZone::system()),
        Some(n) => TimeZone::get(n).map_err(|_| format!("there is no time zone “{n}”. Write “Europe/Amsterdam”")),
    }
}

fn zoned(at: f64, name: Option<&str>) -> Result<ZonedDateTime, String> {
    let ms = (at * 1000.0).round();
    let at = Timestamp::from_millisecond(if ms.is_finite() { ms as i64 } else { i64::MAX }).map_err(|_| "this time is out of range")?;
    Ok(at.to_zoned_datetime(zone(name)?))
}

pub fn format(at: f64, how: &str, zone: Option<&str>) -> Result<String, String> {
    if how.len() > 200 {
        return Err("the format is too long".into());
    }
    jiff::fmt::strtime::format(how, &zoned(at, zone)?).map_err(|e| format!("“{how}”: {e}"))
}

/// The first time after `last` that the clock on the wall shows this many minutes after midnight.
pub fn daily(last: i64, minutes: u32) -> i64 {
    let next = || {
        let mut date = zoned(last as f64, None).ok()?.date();
        loop {
            let at = date.at((minutes / 60) as i8, (minutes % 60) as i8, 0, 0).to_zoned_datetime(TimeZone::system()).ok()?;
            if at.timestamp().as_second() > last {
                return Some(at.timestamp().as_second());
            }
            date = date.tomorrow().ok()?;
        }
    };
    next().unwrap_or(last + 86400)
}

pub fn parts(at: f64, zone: Option<&str>) -> Result<Value, String> {
    let t = zoned(at, zone)?;
    Ok(json!({
        "year": t.year(), "month": t.month(), "day": t.day(), "hour": t.hour(), "minute": t.minute(), "second": t.second(),
        "weekday": t.weekday().to_monday_one_offset(), "yearday": t.day_of_year(), "offset": t.offset().seconds(),
        "zone": t.time_zone().iana_name(),
    }))
}

/// The other way round. Parts that are missing count as the start: { year, month, day } is midnight. Months and days may be too large
/// or small: day 32 is in the next month.
pub fn from(parts: &Value, name: Option<&str>) -> Result<f64, String> {
    let part = |key: &str, default: i64| match parts.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v.as_f64().map(|n| n as i64).filter(|n| n.abs() < 1_000_000).ok_or_else(|| format!("{key} must be a number")),
    };
    let year = part("year", i64::MIN)?;
    if year == i64::MIN {
        return Err("a date needs at least { year = 2026 }".into());
    }
    let month = part("month", 1)? - 1;
    let far = |_| "this date is out of range".to_string();
    let first = Date::new((year + month.div_euclid(12)).try_into().map_err(|_| far(0))?, (month.rem_euclid(12) + 1) as i8, 1)
        .map_err(|_| far(0))?;
    let span = jiff::Span::new().try_days(part("day", 1)? - 1).and_then(|s| s.try_hours(part("hour", 0).unwrap_or(0)));
    let span = span.and_then(|s| s.try_minutes(part("minute", 0).unwrap_or(0))).and_then(|s| s.try_seconds(part("second", 0).unwrap_or(0)));
    let at = first.to_datetime(jiff::civil::Time::midnight()).checked_add(span.map_err(|_| far(0))?).map_err(|_| far(0))?;
    for key in ["hour", "minute", "second"] {
        part(key, 0)?;
    }
    seconds(at, name)
}

fn seconds(at: DateTime, name: Option<&str>) -> Result<f64, String> {
    let at = at.to_zoned_datetime(zone(name)?).map_err(|_| "this date is out of range")?;
    Ok(at.timestamp().as_millisecond() as f64 / 1000.0)
}

/// "2026-12-24", "2026-12-24 18:30", "2026-12-24T17:30:00Z", and the form of mail and feeds: "Thu, 24 Dec 2026 17:30:00 +0000".
pub fn parse(text: &str, name: Option<&str>) -> Result<f64, String> {
    let text = text.trim();
    if let Ok(t) = text.parse::<Timestamp>() {
        return Ok(t.as_millisecond() as f64 / 1000.0);
    }
    if let Ok(t) = jiff::fmt::rfc2822::parse(text) {
        return Ok(t.timestamp().as_millisecond() as f64 / 1000.0);
    }
    match text.parse::<DateTime>() {
        Ok(t) => seconds(t, name),
        Err(_) => Err(format!("“{}” isn't a date. Write “2026-12-24” or “2026-12-24 18:30”", launcher_core::entry::clean(text))),
    }
}

// ---------- days, for what has a date ----------

/// "2026-12-24", and written in no other way.
pub fn is_day(text: &str) -> bool {
    text.parse::<Date>().is_ok_and(|d| d.to_string() == text && text.len() == 10)
}
/// The day of this moment by the clock of the user. In milliseconds since 1970.
pub fn day_of(ms: i64) -> Option<String> {
    zoned(ms as f64 / 1000.0, None).ok().map(|t| t.date().to_string())
}
/// The first moment of a day, in milliseconds.
pub fn day_start(day: &str) -> Option<i64> {
    Some(day.parse::<Date>().ok()?.to_zoned_datetime(TimeZone::system()).ok()?.timestamp().as_millisecond())
}
/// "2026-12-24" and "18:30" in milliseconds.
pub fn moment(day: &str, at: &str) -> Option<i64> {
    let minutes = crate::manifest::time_of_day(at)?;
    let at = day.parse::<Date>().ok()?.at((minutes / 60) as i8, (minutes % 60) as i8, 0, 0);
    Some(at.to_zoned_datetime(TimeZone::system()).ok()?.timestamp().as_millisecond())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        let ams = Some("Europe/Amsterdam");
        let t = parse("2026-12-24 18:30", ams).unwrap();
        assert_eq!(t, 1798133400.0);
        assert_eq!(parse("Thu, 24 Dec 2026 17:30:00 +0000", None).unwrap(), t);
        assert_eq!(parse("2026-12-24T17:30:00Z", None).unwrap(), t);
        assert_eq!(format(t, "%Y-%m-%d %H:%M", Some("America/New_York")).unwrap(), "2026-12-24 12:30");
        assert_eq!(from(&parts(t, ams).unwrap(), ams).unwrap(), t);
        assert_eq!(parts(t, ams).unwrap()["weekday"], 4);
        // Too large and too small parts carry over.
        let day = |v| format(from(&v, ams).unwrap(), "%Y-%m-%d", ams).unwrap();
        assert_eq!(day(json!({"year": 2026, "month": 12, "day": 32})), "2027-01-01");
        assert_eq!(day(json!({"year": 2026, "month": 0, "day": 0})), "2025-11-30");
        for bad in [json!({}), json!({"year": "x"}), json!({"year": 99999}), json!({"year": 2026, "hour": "x"}), json!(3)] {
            assert!(from(&bad, None).is_err(), "{bad}");
        }
        assert!(parse("soon", None).is_err() && format(f64::NAN, "%Y", None).is_err() && format(t, "%Q%", None).is_err());
        assert!(parts(t, Some("Mars/Base")).unwrap_err().contains("Mars"));
    }
}
