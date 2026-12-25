//! How a reminder repeats: "every 2 weeks on Monday and Thursday at 18:00". It is kept as this text too, so there is only one way to write it.
use super::when::{Clock, Part, clock, part};
use crate::dates;
use jiff::civil::{Date, Time, Weekday, date};
use jiff::tz::TimeZone;
use jiff::{Span, ZonedDateTime};
use serde::{Deserialize, Serialize};
use std::fmt::{Display, Formatter};

/// "every 99 weeks", so that the search for the next one never takes long.
const MOST_APART: i32 = 99;
const MOST_TIMES: usize = 12;
const WEEK: [Weekday; 7] =
    [Weekday::Monday, Weekday::Tuesday, Weekday::Wednesday, Weekday::Thursday, Weekday::Friday, Weekday::Saturday, Weekday::Sunday];
const NTH: [&str; 4] = ["first", "second", "third", "fourth"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Repeat {
    /// 2 for every second day, week, month or year.
    every: i32,
    on: On,
    /// In their order, at least one.
    at: Vec<Time>,
    /// Not before this day, and the weeks of "every 2 weeks" count from here.
    from: Date,
}

#[derive(Clone, Debug, PartialEq)]
enum On {
    Day,
    /// From Monday on.
    Week(Vec<Weekday>),
    /// In a month without this day its last one.
    Month(i8),
    /// The first to the fourth of a month, or -1 for the last.
    Nth(i8, Weekday),
    Year(i8, i8),
}

impl Repeat {
    /// The first time after this one. A time that the clock skips in that night comes as much later, one that it has twice comes once.
    pub fn next(&self, after: &ZonedDateTime) -> Option<ZonedDateTime> {
        // From the day before, because a night with a skipped hour can push a time past midnight.
        let mut day = after.date().yesterday().ok()?;
        for _ in 0..4 {
            day = self.day(day)?;
            let times = self.at.iter().filter_map(|at| day.to_datetime(*at).to_zoned_datetime(after.time_zone().clone()).ok());
            if let Some(found) = times.filter(|t| t > after).min() {
                return Some(found);
            }
            day = day.tomorrow().ok()?;
        }
        None
    }

    /// The first of its days that isn't before this one.
    fn day(&self, first: Date) -> Option<Date> {
        let first = first.max(self.from);
        let later = |days: i32| first.checked_add(Span::new().try_days(days).ok()?).ok();
        // The first good day in the months from this one on, as far as it is their turn.
        let in_months = |day: &dyn Fn(Date) -> Option<Date>| {
            let gone = (first.year() as i32 - self.from.year() as i32) * 12 + first.month() as i32 - self.from.month() as i32;
            let turn = (0..=2 * self.every).filter(|i| (gone + i) % self.every == 0);
            let months = turn.map_while(|i| first.first_of_month().checked_add(Span::new().try_months(i).ok()?).ok());
            months.filter_map(day).find(|d| *d >= first)
        };
        match &self.on {
            On::Day => later((-days_between(self.from, first)).rem_euclid(self.every)),
            On::Week(days) => {
                let turn = |d: Date| days_between(monday(self.from), monday(d)) / 7 % self.every == 0;
                (0..7 * (self.every + 1)).map_while(later).find(|d| days.contains(&d.weekday()) && turn(*d))
            }
            On::Month(day) => in_months(&|month| Some(in_month(month, *day))),
            On::Nth(which, day) => in_months(&|month| month.nth_weekday_of_month(*which, *day).ok()),
            On::Year(month, day) => {
                let years =
                    (0..=2 * self.every).map(|i| first.year() as i32 + i).filter(|y| (y - self.from.year() as i32) % self.every == 0);
                let days = years.map_while(|y| Some(in_month(Date::new(y.try_into().ok()?, *month, 1).ok()?, *day)));
                days.into_iter().find(|d| *d >= first)
            }
        }
    }

    /// Whether some months don't have its day, so that it comes on their last one.
    pub fn moves(&self) -> bool {
        matches!(self.on, On::Month(29 | 30) | On::Year(2, 29))
    }

    /// As it could be typed: with its first day where that changes what it means.
    pub fn typed(&self) -> String {
        if self.every > 1 { self.clone().into() } else { self.to_string() }
    }
}

fn days_between(a: Date, b: Date) -> i32 {
    (b - a).get_days()
}
fn monday(day: Date) -> Date {
    day.checked_sub(Span::new().days(day.weekday().to_monday_zero_offset())).unwrap_or(day)
}
/// This day of a month, or its last one.
fn in_month(month: Date, day: i8) -> Date {
    Date::new(month.year(), month.month(), day.min(month.days_in_month())).unwrap_or(month)
}

// ---------- as text ----------

fn ordinal(n: i8) -> String {
    let end = match (n, n % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    };
    format!("{n}{end}")
}

/// "a, b and c"
fn listed(all: Vec<String>) -> String {
    match &all[..] {
        [rest @ .., last] if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => all.concat(),
    }
}

/// "every weekday at 09:30"
impl Display for Repeat {
    fn fmt(&self, f: &mut Formatter) -> std::fmt::Result {
        let unit = |name: &str| if self.every == 1 { format!("every {name}") } else { format!("every {} {name}s", self.every) };
        // The first week of 2001 began on a Monday.
        let name = |day: &Weekday| date(2001, 1, 1 + day.to_monday_zero_offset()).strftime("%A").to_string();
        let days = match &self.on {
            On::Day => unit("day"),
            On::Week(days) if self.every == 1 && days[..] == WEEK[..5] => "every weekday".into(),
            On::Week(days) if self.every == 1 && days[..] == WEEK[5..] => "every weekend".into(),
            On::Week(days) if self.every == 1 => format!("every {}", listed(days.iter().map(name).collect())),
            On::Week(days) => format!("{} on {}", unit("week"), listed(days.iter().map(name).collect())),
            On::Month(31) => format!("{} on the last day", unit("month")),
            On::Month(day) => format!("{} on the {}", unit("month"), ordinal(*day)),
            On::Nth(which, day) => {
                let which = if *which < 0 { "last" } else { NTH[*which as usize - 1] };
                format!("{} on the {which} {}", unit("month"), name(day))
            }
            // 2000 was a leap year.
            On::Year(month, day) => format!("{} on {}", unit("year"), date(2000, *month, *day).strftime("%-d %B")),
        };
        let times = self.at.iter().map(|t| t.strftime(if t.second() == 0 { "%H:%M" } else { "%H:%M:%S" }).to_string()).collect();
        write!(f, "{days} at {}", listed(times))
    }
}

/// As it is kept: with its first day, so that it means the same whenever it is read.
impl From<Repeat> for String {
    fn from(repeat: Repeat) -> String {
        format!("{repeat} from {}", repeat.from)
    }
}

impl TryFrom<String> for Repeat {
    type Error = &'static str;
    fn try_from(text: String) -> Result<Repeat, &'static str> {
        const WRONG: &str = "it isn't clear how it repeats";
        let text = if text.len() < 400 { text.to_lowercase() } else { return Err(WRONG) };
        let words: Vec<&str> = text.split_whitespace().collect();
        let any_day = date(2000, 1, 1).to_zoned_datetime(TimeZone::UTC).map_err(|_| WRONG)?;
        read(&words, &any_day).and_then(Result::ok).map(|(repeat, _)| repeat).ok_or(WRONG)
    }
}

// ---------- from words ----------

/// "every mon and thu 18:00", "the last friday of every month", "every 2 weeks on friday at 8:00 and 20:00 from 5 jan". With it comes whether a
/// time of day was said: without one it is nine in the morning. All words must belong to it. An error is a question for the user.
pub fn read(words: &[&str], now: &ZonedDateTime) -> Option<Result<(Repeat, bool), String>> {
    let mut plain = vec![];
    for word in words {
        for (i, piece) in word.split(',').enumerate() {
            let piece = if i > 0 && piece.is_empty() { "and" } else { piece };
            if i > 0 && piece != "and" {
                plain.push("and");
            }
            if !matches!(piece, "" | "on" | "the" | "of") && !(piece == "and" && plain.last() == Some(&"and")) {
                plain.push(piece);
            }
        }
    }
    let at = plain.iter().position(|w| matches!(*w, "every" | "each"))?;
    if at > 0 {
        // "last friday every month", "14 march every year"
        plain.get(at + 1).filter(|w| matches!(**w, "week" | "month" | "year"))?;
        plain[..at + 2].rotate_left(at);
    }
    Reader { words: &plain[1..], today: now.date(), ask: None }.rule(now)
}

/// The same for a text of a plugin, which gives the first time too. That is also the time of day if the rule has none of its own.
pub fn from(text: &str, first: &ZonedDateTime) -> Option<Repeat> {
    let text = if text.len() < 400 { text.to_lowercase() } else { return None };
    let words: Vec<&str> = text.split_whitespace().collect();
    let first = first.round(jiff::Unit::Second).ok()?;
    let (rule, said) = read(&words, &first.checked_sub(Span::new().seconds(1)).ok()?)?.ok()?;
    Some(if said { rule } else { Repeat { at: vec![first.time()], from: first.date(), ..rule } })
}

struct Reader<'a> {
    /// What is left to read.
    words: &'a [&'a str],
    today: Date,
    /// What has to be asked back, if all the rest is right.
    ask: Option<String>,
}

impl Reader<'_> {
    fn is(&self, any: &[&str]) -> bool {
        self.words.first().is_some_and(|w| any.contains(w))
    }
    fn take(&mut self, any: &[&str]) -> bool {
        let found = self.is(any);
        self.words = &self.words[found as usize..];
        found
    }
    fn take_if<T>(&mut self, read: impl Fn(&str) -> Option<T>) -> Option<T> {
        let found = self.words.first().and_then(|w| read(w))?;
        self.words = &self.words[1..];
        Some(found)
    }

    fn rule(mut self, now: &ZonedDateTime) -> Option<Result<(Repeat, bool), String>> {
        let every = self.count()?;
        let (on, named) = self.days(every)?;
        let part = match self.words {
            ["in", word, ..] if part(word).is_some() => {
                self.words = &self.words[2..];
                part(word)
            }
            _ => self.take_if(part),
        };
        let (at, said) = self.times(part)?;
        let from = self.from()?;
        if !self.words.is_empty() {
            return None;
        }
        if let Some(question) = self.ask {
            return Some(Err(question));
        }
        // "every 2 weeks" begins today, or in two weeks when the time is over. With days of its own, on the first one that comes.
        let mut repeat = Repeat { every: 1, on, at, from: from.unwrap_or(self.today) };
        if from.is_none() && named {
            repeat.from = repeat.next(now)?.date();
        }
        repeat.every = every;
        Some(Ok((repeat, said || part.is_some())))
    }

    /// "other", "2", "second week"
    fn count(&mut self) -> Option<i32> {
        const UNITS: [&str; 8] = ["day", "week", "month", "year", "days", "weeks", "months", "years"];
        if self.take(&["other"]) {
            return Some(2);
        }
        if !self.words.get(1).is_some_and(|w| UNITS.contains(w)) {
            return Some(1);
        }
        let count = self.take_if(|w| match w {
            "two" | "second" | "2nd" => Some(2),
            "three" | "third" | "3rd" => Some(3),
            "four" | "fourth" | "4th" => Some(4),
            w => w.parse().ok(),
        });
        // "every 1st month" isn't a number of months.
        count.map_or(Some(1), |n| (1..=MOST_APART).contains(&n).then_some(n))
    }

    /// Which days, and whether they were named or follow from today.
    fn days(&mut self, every: i32) -> Option<(On, bool)> {
        if self.take(&["day", "days"]) {
            return Some((On::Day, false));
        }
        if self.take(&["week", "weeks"]) {
            let days = self.weekdays();
            return Some(if days.is_empty() { (On::Week(vec![self.today.weekday()]), false) } else { (On::Week(days), true) });
        }
        if self.take(&["month", "months"]) {
            return Some(self.in_month().map_or((On::Month(self.today.day()), false), |on| (on, true)));
        }
        if self.take(&["year", "years"]) {
            return Some(self.in_year().map_or((On::Year(self.today.month(), self.today.day()), false), |on| (on, true)));
        }
        let days = self.weekdays();
        if !days.is_empty() {
            return Some((On::Week(days), true));
        }
        if every > 1 {
            return None;
        }
        // "every evening": the time of day comes next.
        if self.words.first().is_some_and(|w| part(w).is_some()) {
            return Some((On::Day, false));
        }
        // To many people "every second friday" is every other one, so there it needs "of the month".
        let clear = self.is(&["first", "1st", "last"]);
        if let Some(on) = self.in_month() {
            return (self.take(&["month"]) || clear || matches!(on, On::Month(_))).then_some((on, true));
        }
        let on = self.in_year()?;
        self.take(&["year"]);
        Some((on, true))
    }

    /// "mon and thu", "mon-fri", "monday to friday", "weekdays". Without any the list is empty.
    fn weekdays(&mut self) -> Vec<Weekday> {
        let day = |w: &str| dates::weekday(w).or_else(|| dates::weekday(w.strip_suffix('s')?));
        let range = |from: Weekday, to: Weekday| {
            let (from, to) = (from.to_monday_zero_offset() as usize, to.to_monday_zero_offset() as usize);
            WEEK.into_iter().cycle().skip(from).take((to + 7 - from) % 7 + 1)
        };
        let several = |w: &str| -> Option<Vec<Weekday>> {
            Some(match w {
                "weekday" | "weekdays" | "workday" | "workdays" => WEEK[..5].to_vec(),
                "weekend" | "weekends" => WEEK[5..].to_vec(),
                w => {
                    let (from, to) = w.split_once(['-', '–']).unwrap_or((w, w));
                    range(day(from)?, day(to)?).collect()
                }
            })
        };
        let mut found = vec![];
        loop {
            match self.words {
                [from, "to", to, ..] if day(from).is_some() && day(to).is_some() => {
                    found.extend(day(from).zip(day(to)).into_iter().flat_map(|(a, b)| range(a, b)));
                    self.words = &self.words[3..];
                }
                ["and", next, ..] if !found.is_empty() && several(next).is_some() => self.words = &self.words[1..],
                _ => match self.take_if(several) {
                    Some(days) => found.extend(days),
                    None => return WEEK.into_iter().filter(|d| found.contains(d)).collect(),
                },
            }
        }
    }

    /// "1st", "last day", "last friday"
    fn in_month(&mut self) -> Option<On> {
        let numbered = |w: &str| {
            let digits = ["st", "nd", "rd", "th"].iter().find_map(|s| w.strip_suffix(s))?;
            digits.parse().ok().filter(|d| (1..=31).contains(d))
        };
        if let [which, day, ..] = *self.words {
            let nth = NTH.iter().position(|n| *n == which).map(|i| i as i8 + 1).or((which == "last").then_some(-1));
            let on = match nth.or(numbered(which).filter(|n| *n <= 4)).zip(dates::weekday(day)) {
                Some((nth, day)) => Some(On::Nth(nth, day)),
                None => ((which, day) == ("last", "day")).then_some(On::Month(31)),
            };
            if on.is_some() {
                self.words = &self.words[2..];
                return on;
            }
            // "every 1st march" is a day of the year.
            if dates::month(day).is_some() {
                return None;
            }
        }
        self.take_if(numbered).map(On::Month)
    }

    /// "14 march", "mar 14th"
    fn in_year(&mut self) -> Option<On> {
        let [a, b, ..] = *self.words else { return None };
        let day = |w: &str| ["st", "nd", "rd", "th", "."].iter().find_map(|s| w.strip_suffix(s)).unwrap_or(w).parse::<i8>().ok();
        let (month, day) = dates::month(a).zip(day(b)).or_else(|| dates::month(b).zip(day(a)))?;
        Date::new(2000, month, day).ok()?;
        self.words = &self.words[2..];
        Some(On::Year(month, day))
    }

    /// "at 8:00 and 20:00". Nine o'clock, and false, when there is none.
    fn times(&mut self, part: Option<Part>) -> Option<(Vec<Time>, bool)> {
        let mut all: Vec<Clock> = vec![];
        loop {
            let start = (!all.is_empty() && self.is(&["and"])) as usize;
            // The longest first: "at 6 pm", "6 pm", "18:00".
            let found = (1..=3).rev().find_map(|n| Some((start + n, clock(self.words.get(start..start + n)?)?)));
            let Some((n, clock)) = found else { break };
            all.push(clock);
            self.words = &self.words[n..];
        }
        if all.is_empty() {
            return Some((vec![part.unwrap_or(Part::Morning).usual()], false));
        }
        let mut times = vec![];
        for clock in all {
            match clock.time(part)? {
                Ok(time) => times.push(time),
                Err(question) => self.ask = Some(question),
            }
        }
        times.sort();
        times.dedup();
        (times.len() <= MOST_TIMES).then_some((times, true))
    }

    /// "from 5 jan", up to the end.
    fn from(&mut self) -> Option<Option<Date>> {
        if !self.take(&["from", "starting", "beginning"]) {
            return Some(None);
        }
        let text = std::mem::take(&mut self.words).join(" ");
        dates::day(&text, self.today).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dates::test_now;
    use jiff::ToSpan;

    fn repeat(text: &str, now: &ZonedDateTime) -> Repeat {
        read(&text.split(' ').collect::<Vec<_>>(), now).expect(text).expect(text).0
    }

    fn moments(rule: &str, from: ZonedDateTime, count: usize) -> String {
        let (rule, mut now, mut found) = (repeat(rule, &from), from, vec![]);
        for _ in 0..count {
            let Some(next) = rule.next(&now) else { break };
            found.push(next.strftime("%a %-d.%-m.%y %H:%M").to_string());
            now = next;
        }
        found.join(", ")
    }

    /// It is Thursday 24 December 2026, 22:15.
    #[test]
    #[rustfmt::skip]
    fn rules() {
        for (rule, text, next) in [
            ("every day 8:00", "every day at 08:00", "Fri 25.12.26 08:00, Sat 26.12.26 08:00, Sun 27.12.26 08:00"),
            ("every day 23:00", "every day at 23:00", "Thu 24.12.26 23:00, Fri 25.12.26 23:00, Sat 26.12.26 23:00"),
            ("every day at 20:00 and 8:00", "every day at 08:00 and 20:00", "Fri 25.12.26 08:00, Fri 25.12.26 20:00, Sat 26.12.26 08:00"),
            ("every morning", "every day at 09:00", "Fri 25.12.26 09:00, Sat 26.12.26 09:00, Sun 27.12.26 09:00"),
            ("every evening at 7", "every day at 19:00", "Fri 25.12.26 19:00, Sat 26.12.26 19:00, Sun 27.12.26 19:00"),
            ("every day in the evening", "every day at 18:00", "Fri 25.12.26 18:00, Sat 26.12.26 18:00, Sun 27.12.26 18:00"),
            ("every 3 days", "every 3 days at 09:00", "Sun 27.12.26 09:00, Wed 30.12.26 09:00, Sat 2.1.27 09:00"),
            ("every weekday 9:30", "every weekday at 09:30", "Fri 25.12.26 09:30, Mon 28.12.26 09:30, Tue 29.12.26 09:30"),
            ("every mon-fri 9:30", "every weekday at 09:30", "Fri 25.12.26 09:30, Mon 28.12.26 09:30, Tue 29.12.26 09:30"),
            ("every monday to friday 9:30", "every weekday at 09:30", "Fri 25.12.26 09:30, Mon 28.12.26 09:30, Tue 29.12.26 09:30"),
            ("every weekend 10:00", "every weekend at 10:00", "Sat 26.12.26 10:00, Sun 27.12.26 10:00, Sat 2.1.27 10:00"),
            ("every mon and thu 18:00", "every Monday and Thursday at 18:00", "Mon 28.12.26 18:00, Thu 31.12.26 18:00, Mon 4.1.27 18:00"),
            ("every mon,thu 6 pm", "every Monday and Thursday at 18:00", "Mon 28.12.26 18:00, Thu 31.12.26 18:00, Mon 4.1.27 18:00"),
            ("every sun, tue and fri at noon", "every Tuesday, Friday and Sunday at 12:00", "Fri 25.12.26 12:00, Sun 27.12.26 12:00, Tue 29.12.26 12:00"),
            ("every 2 weeks", "every 2 weeks on Thursday at 09:00", "Thu 7.1.27 09:00, Thu 21.1.27 09:00, Thu 4.2.27 09:00"),
            ("every 2 weeks 23:00", "every 2 weeks on Thursday at 23:00", "Thu 24.12.26 23:00, Thu 7.1.27 23:00, Thu 21.1.27 23:00"),
            ("every other friday 7:00", "every 2 weeks on Friday at 07:00", "Fri 25.12.26 07:00, Fri 8.1.27 07:00, Fri 22.1.27 07:00"),
            ("every 2 weeks on mon and fri", "every 2 weeks on Monday and Friday at 09:00", "Fri 25.12.26 09:00, Mon 4.1.27 09:00, Fri 8.1.27 09:00"),
            ("every 2 weeks on friday from 1 jan", "every 2 weeks on Friday at 09:00", "Fri 1.1.27 09:00, Fri 15.1.27 09:00, Fri 29.1.27 09:00"),
            ("every month on the 1st", "every month on the 1st at 09:00", "Fri 1.1.27 09:00, Mon 1.2.27 09:00, Mon 1.3.27 09:00"),
            ("the 1st of every month 8:00", "every month on the 1st at 08:00", "Fri 1.1.27 08:00, Mon 1.2.27 08:00, Mon 1.3.27 08:00"),
            ("every month 31st", "every month on the last day at 09:00", "Thu 31.12.26 09:00, Sun 31.1.27 09:00, Sun 28.2.27 09:00"),
            ("every 30th", "every month on the 30th at 09:00", "Wed 30.12.26 09:00, Sat 30.1.27 09:00, Sun 28.2.27 09:00"),
            ("the last friday of every month 17:00", "every month on the last Friday at 17:00", "Fri 25.12.26 17:00, Fri 29.1.27 17:00, Fri 26.2.27 17:00"),
            ("every last friday", "every month on the last Friday at 09:00", "Fri 25.12.26 09:00, Fri 29.1.27 09:00, Fri 26.2.27 09:00"),
            ("every second monday of the month", "every month on the second Monday at 09:00", "Mon 11.1.27 09:00, Mon 8.2.27 09:00, Mon 8.3.27 09:00"),
            ("every 3 months on the 24th", "every 3 months on the 24th at 09:00", "Sun 24.1.27 09:00, Sat 24.4.27 09:00, Sat 24.7.27 09:00"),
            ("every year mar 14", "every year on 14 March at 09:00", "Sun 14.3.27 09:00, Tue 14.3.28 09:00, Wed 14.3.29 09:00"),
            ("every 29 feb", "every year on 29 February at 09:00", "Sun 28.2.27 09:00, Tue 29.2.28 09:00, Wed 28.2.29 09:00"),
            ("every 2 years on 1 may", "every 2 years on 1 May at 09:00", "Sat 1.5.27 09:00, Tue 1.5.29 09:00, Thu 1.5.31 09:00"),
        ] {
            let found = repeat(rule, &test_now());
            assert_eq!(found.to_string(), text, "{rule}");
            assert_eq!(moments(rule, test_now(), 3), next, "{rule}");
            // What is kept means the same, whenever it is read.
            assert_eq!(Repeat::try_from(String::from(found.clone())), Ok(found), "{rule}");
        }
    }

    #[test]
    #[rustfmt::skip]
    fn what_is_no_rule() {
        for rule in [
            "every", "every hour", "every 30 min", "every second friday", "every fifth friday", "every 0 days", "every 100 days", "every -1 days", "every 32nd", "every 31 feb",
            "every day pills", "every day 25:00", "every day 8:00 pills", "every day until friday", "every mon and", "every thing", "monday", "last friday every day",
            "every day from", "every day from nowhere", "every 99999999999999999999 days", "each and every", ",", "every ,", "every day 8:00 and", "every day in",
        ] {
            let words: Vec<&str> = rule.split(' ').collect();
            assert!(read(&words, &test_now()).is_none(), "{rule}");
        }
        assert!(read(&["every", "day", "at", "5"], &test_now()).unwrap().is_err());
        for text in ["", "every", "x", "every day at 5 from 2026-01-01"] {
            assert!(Repeat::try_from(text.to_string()).is_err(), "{text}");
        }
    }

    /// In 2027 the clocks go from 2:00 to 3:00 on 28 March, and from 3:00 back to 2:00 on 31 October.
    #[test]
    fn nights_when_the_clock_is_changed() {
        let berlin = |month, day| date(2027, month, day).at(12, 0, 0, 0).in_tz("Europe/Berlin").unwrap();
        assert_eq!(moments("every day 2:30", berlin(3, 26), 3), "Sat 27.3.27 02:30, Sun 28.3.27 03:30, Mon 29.3.27 02:30");
        assert_eq!(moments("every day 8:00", berlin(3, 27), 2), "Sun 28.3.27 08:00, Mon 29.3.27 08:00");
        // Both are there in that night, one after the other.
        assert_eq!(moments("every day 2:30 and 3:10", berlin(3, 27), 3), "Sun 28.3.27 03:10, Sun 28.3.27 03:30, Mon 29.3.27 02:30");
        // Half past two comes twice, and it rings at the first.
        let rule = repeat("every day 2:30", &berlin(10, 30));
        let first = rule.next(&berlin(10, 30)).unwrap();
        assert_eq!(first.strftime("%d %H:%M %:z").to_string(), "31 02:30 +02:00");
        assert_eq!(rule.next(&first).unwrap().strftime("%d %H:%M %:z").to_string(), "01 02:30 +01:00");
        // Midnight itself is skipped in some places.
        let cairo = date(2027, 4, 29).at(12, 0, 0, 0).in_tz("Africa/Cairo").unwrap();
        assert_eq!(moments("every day 0:15", cairo, 2), "Fri 30.4.27 01:15, Sat 1.5.27 00:15");
    }

    /// Whatever the rule, the next time is always later, and none is left out.
    #[test]
    fn never_stands_still() {
        for rule in [
            "every 99 years on 29 feb", "every 99 months on the 31st", "every 99 weeks on sun", "every 99 days",
            "every 7 weeks on mon-sun 0:00 and 23:59",
        ] {
            let (mut now, rule) = (test_now(), repeat(rule, &test_now()));
            for _ in 0..50 {
                let Some(next) = rule.next(&now) else { panic!("{rule}") };
                assert!(next > now, "{rule}");
                assert_eq!(rule.next(&next.checked_sub(1.second()).unwrap()).unwrap(), next, "{rule}");
                now = next;
            }
        }
        // At the end of the calendar there is none, and no panic.
        let end = Date::MAX.checked_sub(2.days()).unwrap().at(12, 0, 0, 0).to_zoned_datetime(TimeZone::UTC).unwrap();
        for rule in ["every 2 days 8:00", "every 5 weeks", "every 5 months", "every 5 years on 1 may", "every month on the first mon"] {
            assert_eq!(repeat(rule, &test_now()).next(&end).filter(|t| *t <= end), None, "{rule}");
        }
    }
}
