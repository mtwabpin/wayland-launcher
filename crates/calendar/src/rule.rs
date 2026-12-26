//! How an event repeats (RRULE in RFC 5545), counted on the clock of the event's own time zone: 9:00 stays 9:00 when summer time ends.
//!
//! A rule cuts time into periods, its years, months, weeks or days, and takes some days and times of each. So the periods before the time that
//! somebody asks about are jumped over, and a rule that began in 1970 costs no more than a new one.
use jiff::Span;
use jiff::civil::{Date, DateTime, Time, Weekday, time};

/// What may still be done before we give up, so that no calendar can keep the computer busy. One is about a day looked at or a time found.
pub struct Fuel(pub u64);

impl Fuel {
    /// False when it is used up.
    pub fn burn(&mut self, amount: usize) -> bool {
        self.0 = self.0.saturating_sub(amount as u64);
        self.0 > 0
    }

    /// Something that may use up no more than `most` of it.
    pub fn part<T>(&mut self, most: u64, work: impl FnOnce(&mut Fuel) -> T) -> T {
        let before = self.0.min(most);
        let mut own = Fuel(before);
        let out = work(&mut own);
        self.0 -= before - own.0.min(before);
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
enum Every {
    Second,
    Minute,
    Hour,
    Day,
    Week,
    Month,
    Year,
}

/// Each list is sorted and has nothing twice. An empty one asks for nothing.
#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    every: Every,
    interval: i64,
    count: Option<u32>,
    /// The last time that may be one, on the clock of the event.
    pub until: Option<DateTime>,
    week_start: Weekday,
    months: Box<[i16]>,
    weeks: Box<[i16]>,
    year_days: Box<[i16]>,
    month_days: Box<[i16]>,
    /// The second Tuesday is (2, Tuesday), the last one (-1, Tuesday), and each one (0, Tuesday).
    days: Box<[(i16, Weekday)]>,
    hours: Box<[i16]>,
    minutes: Box<[i16]>,
    seconds: Box<[i16]>,
    /// Which of all that a period has: the first is 1, the last is -1.
    places: Box<[i16]>,
}

/// More times than this in one day is no calendar.
const TIMES: usize = 1440;

fn weekday(text: &str) -> Option<Weekday> {
    Some(match text {
        "MO" => Weekday::Monday,
        "TU" => Weekday::Tuesday,
        "WE" => Weekday::Wednesday,
        "TH" => Weekday::Thursday,
        "FR" => Weekday::Friday,
        "SA" => Weekday::Saturday,
        "SU" => Weekday::Sunday,
        _ => return None,
    })
}

/// "1,-1,15", each between 1 and `most`, or below zero when it is counted from the end.
fn numbers(text: &str, least: i16, most: i16, from_end: bool) -> Option<Box<[i16]>> {
    let one = |n: &str| {
        let n: i16 = n.trim().parse().ok()?;
        ((least..=most).contains(&n) || (from_end && (-most..=-1).contains(&n))).then_some(n)
    };
    let mut all: Vec<i16> = text.split(',').map(one).collect::<Option<_>>()?;
    all.sort();
    all.dedup();
    Some(all.into())
}

impl Rule {
    /// `until` reads the date behind UNTIL. None for a rule that isn't one, or that we don't know: leaving out a part would show the event on
    /// days where it isn't.
    pub fn parse(text: &str, start: DateTime, dated: bool, until: impl Fn(&str) -> Option<DateTime>) -> Option<Rule> {
        let text = text.trim().trim_end_matches(';').to_ascii_uppercase();
        let freq = text.split(';').find_map(|p| p.trim().strip_prefix("FREQ="))?;
        let every = match freq.trim() {
            "YEARLY" => Every::Year,
            "MONTHLY" => Every::Month,
            "WEEKLY" => Every::Week,
            "DAILY" => Every::Day,
            // A whole day can't repeat within the day.
            _ if dated => return None,
            "HOURLY" => Every::Hour,
            "MINUTELY" => Every::Minute,
            "SECONDLY" => Every::Second,
            _ => return None,
        };
        let none = || Box::<[i16]>::default();
        let mut rule = Rule {
            every,
            interval: 1,
            count: None,
            until: None,
            week_start: Weekday::Monday,
            months: none(),
            weeks: none(),
            year_days: none(),
            month_days: none(),
            days: Box::default(),
            hours: none(),
            minutes: none(),
            seconds: none(),
            places: none(),
        };
        for part in text.split(';') {
            let (name, value) = part.split_once('=')?;
            let value = value.trim();
            match name.trim() {
                "FREQ" => {}
                "INTERVAL" => rule.interval = value.parse().ok().filter(|n| (1..=1_000_000).contains(n))?,
                // Some write -1 for a rule that isn't counted.
                "COUNT" => rule.count = Some(value.parse::<i64>().ok()?).filter(|n| *n > 0).map(|n| n.try_into().unwrap_or(u32::MAX)),
                "UNTIL" => rule.until = Some(until(value)?),
                "WKST" => rule.week_start = weekday(value)?,
                "BYMONTH" => rule.months = numbers(value, 1, 12, false)?,
                "BYWEEKNO" => rule.weeks = numbers(value, 1, 53, true)?,
                "BYYEARDAY" => rule.year_days = numbers(value, 1, 366, true)?,
                "BYMONTHDAY" => rule.month_days = numbers(value, 1, 31, true)?,
                "BYDAY" => {
                    let one = |d: &str| {
                        let (n, day) = d.trim().split_at_checked(d.trim().len().checked_sub(2)?)?;
                        let n: i16 = if n.is_empty() { 0 } else { n.parse().ok().filter(|n| *n != 0 && (-53..=53).contains(n))? };
                        // Only months and years have a second Tuesday.
                        Some((if every < Every::Month { 0 } else { n }, weekday(day)?))
                    };
                    let mut days: Vec<_> = value.split(',').map(one).collect::<Option<_>>()?;
                    days.sort_by_key(|(n, day)| (*n, day.to_monday_zero_offset()));
                    days.dedup();
                    rule.days = days.into();
                }
                // Whole days have no times, but some programs write them.
                "BYHOUR" | "BYMINUTE" | "BYSECOND" if dated => {}
                "BYHOUR" => rule.hours = numbers(value, 0, 23, false)?,
                "BYMINUTE" => rule.minutes = numbers(value, 0, 59, false)?,
                "BYSECOND" => rule.seconds = numbers(value, 0, 59, false)?,
                "BYSETPOS" => rule.places = numbers(value, 1, 366, true)?,
                "RSCALE" if value == "GREGORIAN" => {}
                "SKIP" if value == "OMIT" => {}
                name if name.starts_with("X-") => {}
                _ => return None,
            }
        }
        // What the rule doesn't say is as in the first event.
        let one = |n: i8| Box::from([n as i16]);
        if rule.weeks.is_empty() && rule.year_days.is_empty() && rule.month_days.is_empty() && rule.days.is_empty() {
            match every {
                Every::Year => {
                    if rule.months.is_empty() {
                        rule.months = one(start.month());
                    }
                    rule.month_days = one(start.day());
                }
                Every::Month => rule.month_days = one(start.day()),
                Every::Week => rule.days = Box::from([(0, start.weekday())]),
                _ => {}
            }
        } else if !rule.weeks.is_empty() && rule.days.is_empty() && rule.year_days.is_empty() && rule.month_days.is_empty() {
            rule.days = Box::from([(0, start.weekday())]);
        }
        if rule.hours.is_empty() && every > Every::Hour {
            rule.hours = one(start.hour());
        }
        if rule.minutes.is_empty() && every > Every::Minute {
            rule.minutes = one(start.minute());
        }
        if rule.seconds.is_empty() && every > Every::Second {
            rule.seconds = one(start.second());
        }
        (rule.hours.len().max(1) * rule.minutes.len().max(1) * rule.seconds.len().max(1) <= TIMES).then_some(rule)
    }

    /// In bytes, about.
    pub fn size(&self) -> usize {
        let lists = [&self.months, &self.weeks, &self.year_days, &self.month_days, &self.hours, &self.minutes, &self.seconds, &self.places];
        size_of::<Rule>() + lists.iter().map(|l| l.len() * 2).sum::<usize>() + self.days.len() * 4
    }

    /// What it costs to look at one day: a list can have hundreds of numbers.
    fn weight(&self) -> usize {
        let lists = [&self.months, &self.weeks, &self.year_days, &self.month_days];
        1 + (lists.iter().map(|l| l.len()).sum::<usize>() + self.days.len()) / 16
    }

    /// Turn "ten times" into "until that day", so that later nobody has to count from the start again. False when that was too much: then it ends
    /// where the counting did.
    pub fn count_once(&mut self, start: DateTime, fuel: &mut Fuel) -> bool {
        let Some(count) = self.count else { return true };
        let (mut left, mut last) = (count - 1, start); // The first event counts too.
        if left > 0 {
            self.walk(start, start, DateTime::MAX, fuel, &mut |t| {
                (left, last) = (left - 1, t);
                left > 0
            });
        }
        self.count = None;
        self.until = Some(self.until.map_or(last, |u| u.min(last)));
        left == 0 || fuel.0 > 0
    }

    /// The times after `start` and from `from` on, but before `to`, in order, until `each` says false. `start` itself is always one, whatever the
    /// rule says, and isn't among them.
    pub fn walk(&self, start: DateTime, from: DateTime, to: DateTime, fuel: &mut Fuel, each: &mut dyn FnMut(DateTime) -> bool) {
        let first = self.unit(start);
        let to = self.until.map_or(to, |until| to.min(until.saturating_add(Span::new().seconds(1))));
        // The number of the period, counted in its own steps. One more in front, because a week can reach over the end of a year.
        let mut n = ((self.unit(from.max(start)) - first) / self.interval - 1).max(0);
        let mut days: Vec<Date> = vec![];
        let (every_day, weight) = (self.times(None), self.weight());
        while let Some(period) = n.checked_mul(self.interval).and_then(|n| n.checked_add(first))
            && self.begins(period).is_some_and(|b| b < to)
        {
            n += 1;
            days.clear();
            let cost = self.days_of(period, &mut days) * weight;
            if !fuel.burn(cost + self.places.len()) {
                return;
            }
            let within;
            let times = if self.every >= Every::Day {
                &every_day
            } else {
                match self.next(period, !days.is_empty()) {
                    None => {}
                    // Nothing before that one: go there at once, and not second by second.
                    Some(other) => {
                        n = n.max((other - first + self.interval - 1).div_euclid(self.interval));
                        continue;
                    }
                }
                within = self.times(Some(period));
                if !fuel.burn(within.len()) {
                    return;
                }
                &within
            };
            let all = days.len() * times.len();
            let at = |i: usize| days[i / times.len()].to_datetime(times[i % times.len()]);
            let mut give = |i: usize| {
                let t = at(i);
                if t <= start || t < from {
                    return fuel.burn(1);
                }
                t < to && fuel.burn(1) && each(t)
            };
            let goes_on = if self.places.is_empty() {
                (0..all).all(&mut give)
            } else {
                let place = |p: &i16| match *p {
                    p if p > 0 => (p as usize).checked_sub(1).filter(|i| *i < all),
                    p => all.checked_sub(p.unsigned_abs() as usize),
                };
                let mut places: Vec<usize> = self.places.iter().filter_map(place).collect();
                places.sort();
                places.dedup();
                places.into_iter().all(&mut give)
            };
            if !goes_on {
                return;
            }
        }
    }

    /// The number of the period that this time is in.
    fn unit(&self, t: DateTime) -> i64 {
        let days = number(t.date());
        let seconds = days * 86400 + t.hour() as i64 * 3600 + t.minute() as i64 * 60 + t.second() as i64;
        match self.every {
            Every::Year => t.year() as i64,
            Every::Month => t.year() as i64 * 12 + t.month() as i64 - 1,
            Every::Week => (days - self.week_has(t.date())).div_euclid(7),
            Every::Day => days,
            Every::Hour => seconds.div_euclid(3600),
            Every::Minute => seconds.div_euclid(60),
            Every::Second => seconds,
        }
    }

    /// How many days this week already has.
    fn week_has(&self, date: Date) -> i64 {
        date.weekday().since(self.week_start) as i64
    }

    /// The first day of a week by its number.
    fn week(&self, unit: i64) -> Option<Date> {
        // All first days of weeks are the same number of days after a multiple of seven.
        let shift = (self.week_start.to_monday_zero_offset() as i64 + 4).rem_euclid(7); // Day 0, 1 January 1970, was a Thursday.
        dated(unit * 7 + shift)
    }

    /// The start of a period. None after the year 9999.
    fn begins(&self, unit: i64) -> Option<DateTime> {
        let day = |d: Option<Date>| d.map(|d| d.to_datetime(Time::midnight()));
        let within = |seconds: i64| {
            let (day, rest) = (seconds.div_euclid(86400), seconds.rem_euclid(86400));
            Some(dated(day)?.to_datetime(time((rest / 3600) as i8, (rest / 60 % 60) as i8, (rest % 60) as i8, 0)))
        };
        match self.every {
            Every::Year => day(Date::new(unit.try_into().ok()?, 1, 1).ok()),
            Every::Month => day(Date::new(unit.div_euclid(12).try_into().ok()?, unit.rem_euclid(12) as i8 + 1, 1).ok()),
            Every::Week => day(self.week(unit)),
            Every::Day => day(dated(unit)),
            Every::Hour => within(unit.checked_mul(3600)?),
            Every::Minute => within(unit.checked_mul(60)?),
            Every::Second => within(unit),
        }
    }

    /// The days of a period that fit, and how many were looked at.
    fn days_of(&self, unit: i64, out: &mut Vec<Date>) -> usize {
        let Some(first) = self.begins(unit).map(|b| b.date()) else { return 1 };
        let mut looked = 1;
        let mut run = |first: Date, days: i8| {
            looked += days as usize;
            let mut day = Some(first);
            for _ in 0..days {
                let Some(d) = day else { return };
                if self.fits(d) {
                    out.push(d);
                }
                day = d.tomorrow().ok();
            }
        };
        match self.every {
            Every::Year => {
                for month in 1..=12 {
                    if (self.months.is_empty() || self.months.contains(&month))
                        && let Ok(first) = Date::new(first.year(), month as i8, 1)
                    {
                        run(first, first.days_in_month());
                    }
                }
            }
            Every::Month => {
                run(first, if self.months.is_empty() || self.months.contains(&(first.month() as i16)) { first.days_in_month() } else { 0 })
            }
            Every::Week => run(first, 7),
            _ => run(first, 1),
        }
        looked
    }

    fn fits(&self, day: Date) -> bool {
        let has = |list: &[i16], n: i16, all: i16| list.is_empty() || list.contains(&n) || list.contains(&(n - all - 1));
        if !(self.months.is_empty() || self.months.contains(&(day.month() as i16)))
            || !has(&self.month_days, day.day() as i16, day.days_in_month() as i16)
            || !has(&self.year_days, day.day_of_year(), day.days_in_year())
        {
            return false;
        }
        if !self.weeks.is_empty() {
            let Some((week, all)) = self.week_of_year(day) else { return false };
            if !has(&self.weeks, week, all) {
                return false;
            }
        }
        self.days.is_empty()
            || self.days.iter().any(|(n, weekday)| {
                if *weekday != day.weekday() || *n == 0 {
                    return *weekday == day.weekday();
                }
                // The second Tuesday of a month, or of a year when the rule names no month.
                let (at, all) = match self.every == Every::Year && self.months.is_empty() {
                    true => (day.day_of_year(), day.days_in_year()),
                    false => (day.day() as i16, day.days_in_month() as i16),
                };
                *n == (at - 1) / 7 + 1 || *n == -((all - at) / 7 + 1)
            })
    }

    /// The number of the week, and how many weeks that year has. A week belongs to the year that has most of its days.
    fn week_of_year(&self, day: Date) -> Option<(i16, i16)> {
        let week = |day: Date| {
            let middle = dated(number(day) - self.week_has(day) + 3)?;
            Some((middle.year(), (middle.day_of_year() - 1) / 7 + 1))
        };
        let (year, n) = week(day)?;
        Some((n, week(Date::new(year, 12, 28).ok()?)?.1))
    }

    /// The times of one day, or of a period that is shorter.
    fn times(&self, unit: Option<i64>) -> Vec<Time> {
        // The second of the day at which a shorter period begins.
        let day = unit.map(|unit| match self.every {
            Every::Hour => unit.rem_euclid(24) * 3600,
            Every::Minute => unit.rem_euclid(1440) * 60,
            _ => unit.rem_euclid(86400),
        });
        let of = |set: &[i16], fixed: Option<i64>| fixed.map_or_else(|| set.to_vec(), |n| vec![n as i16]);
        let hours = of(&self.hours, day.map(|s| s / 3600));
        let minutes = of(&self.minutes, day.filter(|_| self.every <= Every::Minute).map(|s| s / 60 % 60));
        let seconds = of(&self.seconds, day.filter(|_| self.every <= Every::Second).map(|s| s % 60));
        let mut out = Vec::with_capacity(hours.len() * minutes.len() * seconds.len());
        for h in &hours {
            for m in &minutes {
                out.extend(seconds.iter().map(|s| time(*h as i8, *m as i8, *s as i8, 0)));
            }
        }
        out
    }

    /// For rules by the hour or less: when nothing in this period fits, the first one that may fit again.
    fn next(&self, unit: i64, day_fits: bool) -> Option<i64> {
        let (day, hour) = match self.every {
            Every::Hour => (24, 1),
            Every::Minute => (1440, 60),
            _ => (86400, 3600),
        };
        let of_day = unit.rem_euclid(day);
        let after = |length: i64| Some(unit - unit.rem_euclid(length) + length);
        let lacks = |list: &[i16], n: i64| !list.is_empty() && !list.contains(&(n as i16));
        if !day_fits {
            after(day)
        } else if lacks(&self.hours, of_day / hour) {
            after(hour)
        } else if self.every < Every::Hour && lacks(&self.minutes, of_day / (hour / 60) % 60) {
            after(hour / 60)
        } else if self.every == Every::Second && lacks(&self.seconds, of_day % 60) {
            after(1)
        } else {
            None
        }
    }
}

/// Days since 1 January 1970.
fn number(date: Date) -> i64 {
    date.duration_since(EPOCH).as_secs() / 86400
}
fn dated(number: i64) -> Option<Date> {
    EPOCH.checked_add(Span::new().try_days(number).ok()?).ok()
}
const EPOCH: Date = Date::constant(1970, 1, 1);
