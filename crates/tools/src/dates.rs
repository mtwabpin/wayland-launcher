//! "days until 24 dec", "today + 3 weeks", "monday next week". English words, and dates in the usual ways of writing them.
use crate::Answer;
use jiff::civil::{Date, Time, Weekday, time};
use jiff::{Span, Unit, ZonedDateTime};

const LONGEST: usize = 100;

/// A length of time. Months and days keep the time of day, so they aren't seconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Length {
    pub months: i64,
    pub days: i64,
    pub seconds: i64,
}

impl Length {
    /// "3 weeks 2 days", "1h30m", "1.5 hours", "a week".
    pub fn parse(text: &str) -> Option<Length> {
        let mut rest = text.trim();
        let mut all = Length::default();
        let mut found = false;
        while !rest.is_empty() {
            if found {
                rest = rest.strip_prefix("and ").or_else(|| rest.strip_prefix(',')).unwrap_or(rest).trim_start();
            }
            // Written like this, it is the only one without a number.
            if let Some(after) = rest.strip_prefix("half an hour").or_else(|| rest.strip_prefix("half hour")) {
                all.seconds += 1800;
                (rest, found) = (after.trim_start(), true);
                continue;
            }
            let digits = rest.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(rest.len());
            let (amount, after) = match rest.split_once(' ') {
                Some(("a" | "an" | "one", after)) => (1.0, after),
                Some(("two", after)) => (2.0, after),
                Some(("three", after)) => (3.0, after),
                _ => (rest[..digits].parse::<f64>().ok()?, &rest[digits..]),
            };
            let after = after.trim_start();
            let letters = after.find(|c: char| !c.is_alphabetic()).unwrap_or(after.len());
            let scale = |n: i64| {
                let value = amount * n as f64;
                (value.fract().abs() < 1e-9 && value < 1e10).then_some(value as i64)
            };
            match &after[..letters] {
                "y" | "yr" | "yrs" | "year" | "years" => all.months += scale(12)?,
                "mo" | "month" | "months" => all.months += scale(1)?,
                "w" | "wk" | "wks" | "week" | "weeks" => all.days += scale(7)?,
                "d" | "day" | "days" => all.days += scale(1)?,
                "h" | "hr" | "hrs" | "hour" | "hours" => all.seconds += scale(3600)?,
                "m" | "min" | "mins" | "minute" | "minutes" => all.seconds += scale(60)?,
                "s" | "sec" | "secs" | "second" | "seconds" => all.seconds += scale(1)?,
                _ => return None,
            }
            found = true;
            rest = after[letters..].trim_start();
        }
        found.then_some(all)
    }

    pub fn span(self) -> Option<Span> {
        self.times(1)
    }
    fn times(self, sign: i64) -> Option<Span> {
        Span::new().try_months(self.months * sign).ok()?.try_days(self.days * sign).ok()?.try_seconds(self.seconds * sign).ok()
    }
}

/// "15:00", "3pm", "3:30 pm", "noon".
pub fn clock(text: &str) -> Option<Time> {
    match text {
        "noon" => return Some(time(12, 0, 0, 0)),
        "midnight" => return Some(time(0, 0, 0, 0)),
        _ => {}
    }
    let (digits, half) = match text.strip_suffix("am").or(text.strip_suffix("a.m.")) {
        Some(t) => (t.trim_end(), Some(0)),
        None => text.strip_suffix("pm").or(text.strip_suffix("p.m.")).map_or((text, None), |t| (t.trim_end(), Some(12))),
    };
    let parts: Vec<i8> = digits
        .split(':')
        .map(|p| ((1..=2).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit())).then(|| p.parse().ok())?)
        .collect::<Option<_>>()?;
    let (hour, minute, second) = match parts[..] {
        [h] if half.is_some() => (h, 0, 0),
        [h, m] => (h, m, 0),
        [h, m, s] => (h, m, s),
        _ => return None,
    };
    let hour = match half {
        Some(_) if !(1..=12).contains(&hour) => return None,
        Some(half) => hour % 12 + half,
        None => hour,
    };
    Time::new(hour, minute, second, 0).ok()
}

#[derive(Clone, Debug)]
enum Point {
    Day(Date),
    Moment(ZonedDateTime),
}

impl Point {
    fn day(&self) -> Date {
        match self {
            Point::Day(d) => *d,
            Point::Moment(m) => m.date(),
        }
    }
    fn moment(&self, now: &ZonedDateTime) -> Option<ZonedDateTime> {
        match self {
            Point::Day(d) => d.to_zoned_datetime(now.time_zone().clone()).ok(),
            Point::Moment(m) => Some(m.clone()),
        }
    }
    fn add(&self, length: Length, sign: i64) -> Option<Point> {
        let span = length.times(sign)?;
        Some(match self {
            Point::Day(d) if length.seconds == 0 => Point::Day(d.checked_add(span).ok()?),
            Point::Day(_) => return None, // "today + 3 hours" has no start.
            Point::Moment(m) => Point::Moment(m.checked_add(span).ok()?),
        })
    }
}

/// Which one is meant when the year or the week is missing.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    Coming,
    Past,
}

struct Reader<'a> {
    now: &'a ZonedDateTime,
    /// Dates without a year count from here.
    today: Date,
    side: Side,
}

pub fn weekday(word: &str) -> Option<Weekday> {
    Some(match word {
        "mon" | "monday" => Weekday::Monday,
        "tue" | "tues" | "tuesday" => Weekday::Tuesday,
        "wed" | "wednesday" => Weekday::Wednesday,
        "thu" | "thur" | "thurs" | "thursday" => Weekday::Thursday,
        "fri" | "friday" => Weekday::Friday,
        "sat" | "saturday" => Weekday::Saturday,
        "sun" | "sunday" => Weekday::Sunday,
        _ => return None,
    })
}

pub fn month(word: &str) -> Option<i8> {
    const NAMES: [&str; 12] =
        ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
    let i = NAMES.iter().position(|n| *n == word || (word.len() == 3 && n.starts_with(word)) || (word == "sept" && *n == "september"))?;
    Some(i as i8 + 1)
}

/// Without the words that change nothing: "24th of december", "on friday".
fn words(text: &str) -> Vec<&str> {
    text.split([' ', ',']).filter(|w| !w.is_empty() && !matches!(*w, "the" | "of" | "on" | "at")).collect()
}

impl Reader<'_> {
    fn point(&self, text: &str) -> Option<Point> {
        let words = words(text);
        match words[..] {
            [] => return None,
            ["now"] => return Some(Point::Moment(self.now.clone())),
            _ => {}
        }
        if let Some(day) = self.day(&words) {
            return Some(Point::Day(day));
        }
        // A time, maybe with a day before or after it: "tomorrow 15:00", "6 pm".
        for count in [1, 2] {
            let split = words.len().checked_sub(count);
            let ends = split
                .map(|i| (&words[..i], &words[i..]))
                .into_iter()
                .chain((words.len() > count).then(|| (&words[count..], &words[..count])));
            for (day, at) in ends {
                let Some(at) = clock(&at.join(" ")) else { continue };
                let moment = |d: Date| d.to_datetime(at).to_zoned_datetime(self.now.time_zone().clone()).ok();
                if !day.is_empty() {
                    return moment(self.day(day)?).map(Point::Moment);
                }
                let today = moment(self.today)?;
                return Some(Point::Moment(match self.side {
                    Side::Coming if today <= *self.now => moment(self.today.tomorrow().ok()?)?,
                    Side::Past if today > *self.now => moment(self.today.yesterday().ok()?)?,
                    _ => today,
                }));
            }
        }
        None
    }

    fn day(&self, words: &[&str]) -> Option<Date> {
        let today = self.today;
        let days = |n: i64| today.checked_add(Span::new().try_days(n).ok()?).ok();
        let monday = |weeks: i64| days(weeks * 7 - today.weekday().to_monday_zero_offset() as i64);
        let in_week = |weeks: i64, w: Weekday| monday(weeks)?.checked_add(Span::new().days(w.to_monday_zero_offset())).ok();
        match *words {
            ["today"] => return Some(today),
            ["tomorrow"] => return days(1),
            ["yesterday"] => return days(-1),
            ["day", "after", "tomorrow"] => return days(2),
            ["day", "before", "yesterday"] => return days(-2),
            ["christmas"] | ["christmas", "day"] => return self.yearly(12, 25),
            ["christmas", "eve"] => return self.yearly(12, 24),
            ["new", "year" | "years" | "year's"] | ["new", "year" | "years" | "year's", "day"] => return self.yearly(1, 1),
            ["new", "year" | "years" | "year's", "eve"] => return self.yearly(12, 31),
            ["halloween"] => return self.yearly(10, 31),
            _ => {}
        }
        if let Some(day) = words.first().and_then(|w| weekday(w)) {
            let nearest = match self.side {
                Side::Coming => today.nth_weekday(1, day).ok()?,
                Side::Past => today.nth_weekday(-1, day).ok()?,
            };
            return match words[1..] {
                [] => Some(nearest),
                ["this", "week"] => in_week(0, day),
                ["next", "week"] => in_week(1, day),
                ["last", "week"] => in_week(-1, day),
                ["in", n, "week" | "weeks"] => in_week(n.parse().ok().filter(|n| (0..=5000).contains(n))?, day),
                // "thu 24 dec": the day of the week is only decoration.
                ref rest => self.day(rest).filter(|d| d.weekday() == day),
            };
        }
        if let [which, day] = words
            && let Some(day) = weekday(day)
        {
            return match *which {
                "this" => in_week(0, day),
                "next" => in_week(1, day),
                "last" => today.nth_weekday(-1, day).ok(),
                _ => None,
            };
        }
        self.written(words)
    }

    /// The nearest one on the right side.
    fn yearly(&self, month: i8, day: i8) -> Option<Date> {
        let year = self.today.year();
        let years: Vec<i16> = match self.side {
            Side::Coming => (year..=year + 8).collect(),
            Side::Past => (year - 8..=year).rev().collect(),
        };
        years
            .into_iter()
            .filter_map(|y| Date::new(y, month, day).ok())
            .find(|d| if self.side == Side::Coming { *d >= self.today } else { *d <= self.today })
    }

    fn written(&self, words: &[&str]) -> Option<Date> {
        let day = |w: &str| {
            let w = ["st", "nd", "rd", "th", "."].iter().find_map(|s| w.strip_suffix(s)).unwrap_or(w);
            (w.len() <= 2).then(|| w.parse::<i8>().ok())?.filter(|d| (1..=31).contains(d))
        };
        let year = |w: &str| match w.len() {
            4 => w.parse::<i16>().ok(),
            2 => w.parse::<i16>().ok().map(|y| 2000 + y),
            _ => None,
        };
        let with = |y: Option<&str>, m: i8, d: i8| match y {
            Some(y) => Date::new(year(y)?, m, d).ok(),
            None => self.yearly(m, d),
        };
        match *words {
            [d, m] | [d, m, _] if day(d).is_some() && month(m).is_some() => with(words.get(2).copied(), month(m)?, day(d)?),
            [m, d] | [m, d, _] if day(d).is_some() && month(m).is_some() => with(words.get(2).copied(), month(m)?, day(d)?),
            [one] => {
                let parts = |mark| one.split(mark).collect::<Vec<_>>();
                if let [y, m, d] = parts('-')[..] {
                    return (y.len() == 4).then(|| date_of(y.parse().ok()?, m, d))?;
                }
                match parts('.')[..] {
                    [d, m, ""] => return with(None, m.parse().ok()?, day(d)?),
                    [d, m, y] => return with(Some(y), m.parse().ok()?, day(d)?),
                    _ => {}
                }
                let (a, b, y) = match parts('/')[..] {
                    [a, b] => (a, b, None),
                    [a, b, y] => (a, b, Some(y)),
                    _ => return None,
                };
                let (a, b) = (day(a)?, day(b)?);
                // 3/4 is 3 April everywhere but in the United States.
                let month_first = b > 12 || (a <= 12 && american());
                if month_first { with(y, a, b) } else { with(y, b, a) }
            }
            _ => None,
        }
    }
}

fn date_of(year: i16, month: &str, day: &str) -> Option<Date> {
    Date::new(year, month.parse().ok()?, day.parse().ok()?).ok()
}

fn american() -> bool {
    let set = ["LC_ALL", "LC_TIME", "LANG"].iter().find_map(|v| std::env::var(v).ok().filter(|v| !v.is_empty()));
    set.is_some_and(|v| v.starts_with("en_US"))
}

pub fn long_date(d: Date) -> String {
    d.strftime("%A %-d %B %Y").to_string()
}

fn count(n: i64, one: &str) -> String {
    let digits = crate::number::grouped(&n.abs().to_string());
    format!("{digits} {one}{}", if n.abs() == 1 { "" } else { "s" })
}

/// "in 5 days"
pub fn distance(from: Date, to: Date) -> String {
    match (to - from).get_days() {
        0 => "today".into(),
        1 => "tomorrow".into(),
        -1 => "yesterday".into(),
        n if n > 0 => format!("in {}", count(n.into(), "day")),
        n => format!("{} ago", count(n.into(), "day")),
    }
}

fn when(point: &Point, now: &ZonedDateTime) -> Answer {
    let day = point.day();
    let about = format!("{}, week {}", distance(now.date(), day), day.iso_week_date().week());
    let (shown, plain) = match point {
        Point::Day(d) => (long_date(*d), d.to_string()),
        Point::Moment(m) => {
            let year = if m.year() == now.year() { "" } else { " %Y" };
            (m.strftime(&format!("%A %-d %B{year}, %H:%M")).to_string(), m.strftime("%Y-%m-%d %H:%M").to_string())
        }
    };
    Answer { copied: shown.clone(), shown, about, explain: true, more: vec![(format!("Copy {plain}"), plain)] }
}

/// The time between two points, in the unit that was asked for.
fn between(from: &Point, to: &Point, unit: &str, now: &ZonedDateTime, about: String) -> Option<Answer> {
    let exact = matches!((from, to), (Point::Moment(_), _) | (_, Point::Moment(_)));
    let seconds = to.moment(now)?.timestamp().as_second() - from.moment(now)?.timestamp().as_second();
    let (from, to) = (from.day().min(to.day()), from.day().max(to.day()));
    let parts = |largest| {
        let span = from.until((largest, to)).ok()?;
        let parts = [
            (span.get_years().into(), "year"),
            (span.get_months().into(), "month"),
            (span.get_weeks().into(), "week"),
            (span.get_days().into(), "day"),
        ];
        let parts: Vec<String> = parts.into_iter().filter(|p: &(i64, _)| p.0 != 0).map(|(n, name)| count(n, name)).collect();
        Some(if parts.is_empty() { "0 days".into() } else { parts.join(", ") })
    };
    let shown = match unit {
        "seconds" => count(seconds, "second"),
        "minutes" => count(seconds / 60, "minute"),
        "hours" | "" if exact || unit == "hours" => short_length(seconds.abs()),
        "weeks" => parts(Unit::Week)?,
        "months" => parts(Unit::Month)?,
        "years" => parts(Unit::Year)?,
        _ => count((to - from).get_days().into(), "day"),
    };
    Some(Answer { copied: shown.clone(), shown, about, explain: true, more: vec![] })
}

/// "1 h 30 min", "2 min 5 s".
pub fn short_length(seconds: i64) -> String {
    let (d, h, m, s) = (seconds / 86400, seconds / 3600 % 24, seconds / 60 % 60, seconds % 60);
    let parts = [(d, "d"), (h, "h"), (m, "min"), (if seconds < 3600 { s } else { 0 }, "s")];
    let parts: Vec<String> = parts.into_iter().filter(|p| p.0 > 0).map(|(n, name)| format!("{n} {name}")).collect();
    if parts.is_empty() { "0 s".into() } else { parts.join(" ") }
}

/// `asked` for "date tomorrow": there a single word is enough.
pub fn answer(line: &str, now: &ZonedDateTime, asked: bool) -> Option<Answer> {
    if line.len() > LONGEST {
        return None;
    }
    let line = line.trim().trim_end_matches('?').to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    let line = match line.strip_prefix("how far away is ").or(line.strip_prefix("how far is ")) {
        Some(day) => format!("days until {day}"),
        None => line,
    };
    let line = line.strip_prefix("how many ").or(line.strip_prefix("how ")).unwrap_or(&line);
    let today = now.date();
    let coming = Reader { now, today, side: Side::Coming };
    let past = Reader { now, today, side: Side::Past };

    const WHICH_DAY: [&str; 6] =
        ["what day is ", "which day is ", "what weekday is ", "which weekday is ", "the weekday of ", "weekday of "];
    if let Some(day) = WHICH_DAY.iter().find_map(|words| line.strip_prefix(words)) {
        return Some(when(&Point::Day(coming.point(day)?.day()), now));
    }

    // "days until 24 dec", "how long since 1 may", "weeks between 1 may and 3 june".
    let (first, rest) = line.split_once(' ').unwrap_or((line, ""));
    let unit = match first {
        "until" | "till" | "since" => Some(("", line)),
        "long" | "time" => Some(("", rest)),
        "seconds" | "minutes" | "hours" | "days" | "weeks" | "months" | "years" => Some((first, rest)),
        _ => None,
    };
    if let Some((unit, rest)) = unit
        && let Some((word, rest)) = rest.split_once(' ')
    {
        let by_the_clock = matches!(unit, "seconds" | "minutes" | "hours");
        let start = |to: &Point| match to {
            Point::Day(_) if !by_the_clock => Point::Day(today),
            _ => Point::Moment(now.clone()),
        };
        match word {
            "until" | "till" | "to" | "before" => {
                let to = coming.point(rest)?;
                return between(&start(&to), &to, unit, now, when(&to, now).shown);
            }
            "between" | "from" if rest.contains(" and ") || rest.contains(" to ") => {
                let (a, b) = rest.split_once(" and ").or(rest.split_once(" to "))?;
                let a = coming.point(a)?;
                // The second one follows the first: "1 nov and 5 jan".
                let b = Reader { now, today: a.day(), side: Side::Coming }.point(b)?;
                let about = format!("{} to {}", long_date(a.day()), long_date(b.day()));
                return between(&a, &b, unit, now, about);
            }
            "since" | "from" | "after" => {
                let from = past.point(rest)?;
                return between(&from, &start(&from), unit, now, when(&from, now).shown);
            }
            _ => {}
        }
    }

    // "in 3 weeks", "3 weeks ago", "2 days before 24 dec".
    let from_now = |length: Length, sign| {
        let from = if length.seconds == 0 { Point::Day(today) } else { Point::Moment(now.clone()) };
        Some(when(&from.add(length, sign)?, now))
    };
    if let Some(length) = line.strip_prefix("in ").and_then(Length::parse) {
        return from_now(length, 1);
    }
    if let Some(length) = line.strip_suffix(" ago").and_then(Length::parse) {
        return from_now(length, -1);
    }
    for (word, sign) in [(" from ", 1), (" after ", 1), (" before ", -1)] {
        if let Some((length, point)) = line.split_once(word)
            && let Some(length) = Length::parse(length)
        {
            return match point {
                "now" | "today" => from_now(length, sign),
                _ => Some(when(&coming.point(point)?.add(length, sign)?, now)),
            };
        }
    }

    // "today + 3 weeks - 1 day", "24 dec - 1 nov". Signs stand alone, because 2026-12-24 has some too.
    let mut parts = vec![(1, String::new())];
    for word in line.split(' ') {
        match word {
            "+" | "plus" => parts.push((1, String::new())),
            "-" | "−" | "–" | "minus" => parts.push((-1, String::new())),
            _ => {
                let part = &mut parts.last_mut()?.1;
                if !part.is_empty() {
                    part.push(' ');
                }
                part.push_str(word);
            }
        }
    }
    if let [(_, start), rest @ ..] = &parts[..]
        && !rest.is_empty()
    {
        let mut point = coming.point(start)?;
        if let [(-1, other)] = rest
            && Length::parse(other).is_none()
        {
            let other = Reader { now, today: point.day(), side: Side::Past }.point(other)?;
            let about = format!("{} to {}", long_date(other.day()), long_date(point.day()));
            return between(&other, &point, "", now, about);
        }
        for (sign, length) in rest {
            point = point.add(Length::parse(length)?, *sign)?;
        }
        return Some(when(&point, now));
    }

    if line == "now" && !asked || !line.contains(|c: char| c == ' ' || c.is_ascii_digit()) && !asked {
        return None;
    }
    // A time alone is no question, and a number isn't a day.
    match coming.point(line)? {
        Point::Moment(_) if !asked && clock(line).is_some() => None,
        point => Some(when(&point, now)),
    }
}

/// The day meant by "tomorrow", "fri", "next fri", "14 march", "2027-01-05": the coming one, when the week or the year isn't said. On a Friday
/// "fri" is the one in a week. Only what says so itself is in the past: "yesterday", "last fri", "2020-01-05".
pub fn day(text: &str, today: Date) -> Option<Date> {
    if text.len() > LONGEST {
        return None;
    }
    let now = today.to_zoned_datetime(jiff::tz::TimeZone::UTC).ok()?;
    let text = text.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    Reader { now: &now, today, side: Side::Coming }.day(&words(&text))
}

/// For tests here and in other modules: Thursday 24 December 2026, 22:15 in Berlin.
#[cfg(test)]
pub fn test_now() -> ZonedDateTime {
    Date::constant(2026, 12, 24).at(22, 15, 0, 0).in_tz("Europe/Berlin").unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(line: &str) -> String {
        answer(line, &test_now(), false).map_or("-".into(), |a| a.shown)
    }

    #[test]
    #[rustfmt::skip]
    fn dates() {
        for (line, want) in [
            ("days until 31 dec", "7 days"), ("days until 24 dec", "0 days"), ("how many days until christmas?", "1 day"), ("days until 23 dec", "364 days"),
            ("weeks until 1 march", "9 weeks, 4 days"), ("months until 1 march 2027", "2 months, 5 days"), ("how long until 1 jan", "8 days"),
            ("days until friday", "1 day"), ("days until thursday", "7 days"), ("days until 2020-01-01", "2,549 days"), ("until 23:00", "45 min"),
            ("hours until 18:00", "19 h 45 min"), ("minutes until 22:30", "15 minutes"), ("time until tomorrow 6 pm", "19 h 45 min"), ("hours until new year", "7 d 1 h 45 min"),
            ("days since 1 dec", "23 days"), ("days since 25 dec", "364 days"), ("days between 1 nov and 5 jan", "65 days"), ("weeks from 1 march to 1 april", "4 weeks, 3 days"),
            ("today + 3 weeks", "Thursday 14 January 2027"), ("today + 1 month - 1 day", "Saturday 23 January 2027"), ("31 jan + 1 month", "Sunday 28 February 2027"),
            ("24 dec - 10 days", "Monday 14 December 2026"), ("24 dec - 1 nov", "53 days"), ("now + 90 min", "Thursday 24 December, 23:45"), ("now + 2 h", "Friday 25 December, 00:15"),
            ("tomorrow plus 2 weeks", "Friday 8 January 2027"), ("2026-12-24 + 1 year", "Friday 24 December 2027"), ("in 3 weeks", "Thursday 14 January 2027"),
            ("in 1.5 hours", "Thursday 24 December, 23:45"), ("3 weeks ago", "Thursday 3 December 2026"), ("a week from now", "Thursday 31 December 2026"),
            ("2 weeks from tomorrow", "Friday 8 January 2027"), ("3 days before new year's eve", "Monday 28 December 2026"), ("2 days after 1 jan", "Sunday 3 January 2027"),
            ("monday next week", "Monday 28 December 2026"), ("next friday", "Friday 1 January 2027"), ("this friday", "Friday 25 December 2026"), ("last monday", "Monday 21 December 2026"),
            ("friday in 2 weeks", "Friday 8 January 2027"), ("monday last week", "Monday 14 December 2026"), ("day after tomorrow", "Saturday 26 December 2026"),
            ("24 december 2027", "Friday 24 December 2027"), ("dec 24, 2027", "Friday 24 December 2027"), ("24th of december", "Thursday 24 December 2026"), ("24. dec", "Thursday 24 December 2026"),
            ("2026-12-24", "Thursday 24 December 2026"), ("24.12.2027", "Friday 24 December 2027"), ("1.2.", "Monday 1 February 2027"), ("31/12/2026", "Thursday 31 December 2026"),
            ("12/31/2026", "Thursday 31 December 2026"), ("29 feb", "Tuesday 29 February 2028"), ("thu 24 dec", "Thursday 24 December 2026"), ("tomorrow 15:00", "Friday 25 December, 15:00"),
            ("the weekday of 14 march", "Sunday 14 March 2027"), ("what day is christmas?", "Friday 25 December 2026"), ("What weekday is 24.12.2027", "Friday 24 December 2027"),
            ("how far away is 14 march", "80 days"), ("how far is tomorrow", "1 day"),
            ("tomorrow at noon", "Friday 25 December, 12:00"), ("9am 1 march 2027", "Monday 1 March 2027, 09:00"),
        ] {
            assert_eq!(shown(line), want, "{line}");
        }
        let a = answer("today + 3 weeks", &test_now(), false).unwrap();
        assert_eq!((a.about.as_str(), a.more[0].1.as_str()), ("in 21 days, week 2", "2027-01-14"));
        assert_eq!(answer("days until 2020-01-01", &test_now(), false).unwrap().about, "Wednesday 1 January 2020");
        assert_eq!(answer("tomorrow", &test_now(), true).unwrap().shown, "Friday 25 December 2026");
    }

    #[test]
    #[rustfmt::skip]
    fn days() {
        let today = test_now().date();
        for (text, want) in [
            ("today", "2026-12-24"), ("Tomorrow", "2026-12-25"), ("fri", "2026-12-25"), ("on  friday", "2026-12-25"), ("thu", "2026-12-31"), ("next fri", "2027-01-01"),
            ("14 march", "2027-03-14"), ("14th of March", "2027-03-14"), ("24 dec", "2026-12-24"), ("23 dec", "2027-12-23"), ("2027-01-05", "2027-01-05"), ("2020-01-05", "2020-01-05"),
            ("yesterday", "2026-12-23"), ("", "-"), ("on", "-"), ("15:00", "-"), ("tomorrow 15:00", "-"), ("31 feb", "-"), ("nothing", "-"), ("é", "-"),
        ] {
            assert_eq!(day(text, today).map_or("-".into(), |d| d.to_string()), want, "{text}");
        }
        assert_eq!(day(&"1".repeat(1000), today), None);
        assert_eq!((day("tomorrow", Date::MAX), day("fri", Date::MAX), day("last fri", Date::MIN)), (None, None, None));
    }

    #[test]
    fn other_lines_are_no_dates() {
        for line in [
            "", "today", "tomorrow", "monday", "may", "march", "now", "15:00", "3pm", "sun", "42", "24.12", "24", "5 to 6", "days",
            "days until", "days until x", "31 feb", "30.2.2027", "2026-13-01", "in", "in a", "in 3", "3 weeks", "5 mi to km", "next",
            "next week", "fri 24 dec", "time tokyo", "march 2027 plan", "today + firefox", "today + 3 hours", "how to", "until",
            "in 99999999999 years", "today + 9999999 years", "monday in 999999999 weeks", "since when", "32 dec", "é 24 dec",
        ] {
            assert_eq!(shown(line), "-", "{line}");
        }
    }

    #[test]
    fn lengths_and_clocks() {
        let seconds = |t| Length::parse(t).filter(|l| l.months == 0 && l.days == 0).map(|l| l.seconds);
        for (text, want) in [
            ("10m", Some(600)),
            ("1h30m", Some(5400)),
            ("1 h 30 min", Some(5400)),
            ("1.5h", Some(5400)),
            ("90s", Some(90)),
            ("an hour and 5 minutes", Some(3900)),
            ("10", None),
            ("m", None),
            ("10x", None),
            ("1h x", None),
            ("1..5h", None),
        ] {
            assert_eq!(seconds(text), want, "{text}");
        }
        for (text, want) in [
            ("12am", Some((0, 0))),
            ("12pm", Some((12, 0))),
            ("1:05 pm", Some((13, 5))),
            ("7:30", Some((7, 30))),
            ("24:00", None),
            ("13pm", None),
            ("0am", None),
            ("7", None),
            ("7:5:3:1", None),
            ("7:ab", None),
            ("+7:00", None),
        ] {
            assert_eq!(clock(text).map(|t| (t.hour(), t.minute())), want, "{text}");
        }
        assert_eq!([0, 5, 65, 3600, 5400, 90061].map(short_length), ["0 s", "5 s", "1 min 5 s", "1 h", "1 h 30 min", "1 d 1 h 1 min"]);
    }

    #[test]
    fn random_lines() {
        const PIECES: &[&str] = &[
            "24", "dec", "days", "until", "since", "today", "now", "+", "-", "3", "weeks", "9999", "years", "monday", "next", "in", "ago",
            "from", "between", "and", "to", "15:00", "pm", "2026-12-24", "1.2.", "31/12", "é", "feb", "29", "month",
            "999999999999999999999", "0.5",
        ];
        let (mut seed, now) = (5u64, test_now());
        for _ in 0..100_000 {
            let mut next = |n: usize| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (seed >> 33) as usize % n
            };
            let line: Vec<&str> = (0..1 + next(7)).map(|_| PIECES[next(PIECES.len())]).collect();
            let _ = answer(&line.join(" "), &now, true);
        }
    }
}
