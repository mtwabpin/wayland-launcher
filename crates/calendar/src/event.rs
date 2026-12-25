//! An event of a calendar, as small as possible, and when it takes place. Its notes stay in the file until somebody opens it.
use crate::rule::{Fuel, Rule};
use jiff::Span;
use jiff::civil::DateTime;
use jiff::tz::TimeZone;

/// Days are days on the clock, which can have 23 or 25 hours.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Length {
    pub days: i64,
    pub seconds: i64,
}

#[derive(Debug)]
pub struct Event {
    /// Made of its UID. One that stands in for another has the same.
    pub id: u64,
    pub title: Box<str>,
    pub place: Box<str>,
    /// Where it begins in its file, in bytes.
    pub begins: u64,
    /// By the clock of `zone`. For a whole day its first moment.
    pub start: DateTime,
    pub whole_day: bool,
    pub zone: TimeZone,
    pub length: Length,
    pub rule: Option<Box<Rule>>,
    /// More starts, and those that don't count. Both sorted, on the same clock.
    pub also: Box<[DateTime]>,
    pub except: Box<[DateTime]>,
}

/// Seconds since 1970.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct When {
    pub from: i64,
    pub to: i64,
}

/// One event isn't on more often than this, however long the time is that somebody asks about.
const MOST: usize = 2000;

impl Event {
    /// When this one is on, if it starts at this time.
    fn at(&self, start: DateTime) -> Option<When> {
        let from = self.zone.to_timestamp(start).ok()?.as_second();
        let to = match self.length {
            Length { days: 0, seconds } => from + seconds,
            Length { days, seconds } => {
                let end = start.checked_add(Span::new().try_days(days).ok()?).ok()?;
                self.zone.to_timestamp(end).ok()?.as_second() + seconds
            }
        };
        Some(When { from, to: to.max(from) })
    }

    /// The times that touch what lies between these two, in seconds since 1970.
    pub fn between(&self, from: i64, to: i64, fuel: &mut Fuel, each: &mut dyn FnMut(When)) {
        // Most events are over or far away, and one look says so.
        let Some(first) = self.at(self.start) else { return };
        if first.from >= to || (first.to < from && self.rule.is_none() && self.also.is_empty()) {
            return;
        }
        let clock = |second: i64| jiff::Timestamp::from_second(second).ok().map(|t| self.zone.to_datetime(t));
        let day = Span::new().days(1);
        // A day more on both sides, for all that clocks can do.
        let (Some(after), Some(before)) = (clock(from), clock(to)) else { return };
        let length = Span::new().try_days(self.length.days + self.length.seconds / 86400 + 1);
        let (Ok(after), before) = (after.checked_sub(length.unwrap_or(day)), before.saturating_add(day)) else { return };
        if self.rule.as_ref().and_then(|r| r.until).is_some_and(|until| until < after) && self.also.last().is_none_or(|t| *t < after) {
            return;
        }
        let mut left = MOST;
        let mut last = None;
        let mut give = |start: DateTime| {
            let Some(when) = self.at(start) else { return true };
            let touches = when.from < to && (when.to > from || when.from >= from);
            // Where the clock jumps, two times of a rule can be one.
            if touches && last != Some(when) && !self.lost(start) {
                each(when);
                (left, last) = (left - 1, Some(when));
            }
            left > 0
        };
        // `also` goes in between, so that the order stays.
        let mut also = self.also.iter().copied().filter(|t| (after..before).contains(t)).peekable();
        if (after..before).contains(&self.start) && !give(self.start) {
            return;
        }
        if let Some(rule) = &self.rule {
            rule.walk(self.start, after, before, fuel, &mut |t| {
                while let Some(other) = also.next_if(|other| *other <= t) {
                    if other < t && !give(other) {
                        return false;
                    }
                }
                give(t)
            });
        }
        also.all(give);
    }

    fn lost(&self, start: DateTime) -> bool {
        if self.except.is_empty() {
            return false;
        }
        // A time that the clock leaves out stands for a later one.
        let real = self.zone.to_timestamp(start).map(|t| self.zone.to_datetime(t)).unwrap_or(start);
        self.except.binary_search(&real).is_ok()
    }

    /// In bytes, about.
    pub fn size(&self) -> usize {
        let rule = self.rule.as_ref().map_or(0, |r| r.size());
        size_of::<Event>() + self.title.len() + self.place.len() + rule + (self.also.len() + self.except.len()) * size_of::<DateTime>()
    }
}
