//! Reads calendar files (iCalendar, RFC 5545). They come from strangers and from programs with mistakes: so every line, text, list and number
//! has a limit, what can't be read is left out and counted, and nothing is kept but what the agenda shows.
pub use crate::budget::Budget;
use crate::event::{Event, Length, Replaced};
use crate::rule::Rule;
use crate::zone::{self, Change};
use jiff::Span;
use jiff::civil::{Date, DateTime, Time};
use jiff::tz::TimeZone;
use launcher_core::entry::clean;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Result};
use std::sync::Arc;

/// Of a line, with everything that is folded into it. The rest is dropped: attached files are megabytes long.
const LINE: usize = 64 << 10;
/// Bytes of a title, a place or a name that are kept.
const TEXT: usize = 256;
/// Names of time zones in one file.
const ZONES: usize = 500;
/// Dates that are added to one event, or taken from it.
const DATES: usize = 10_000;
/// How deep one part may lie in another.
const DEPTH: usize = 100;

/// What counting one rule, or working out one zone, may cost. One that needs more must not leave the others without anything.
const ONCE: u64 = 1_000_000;

#[derive(Default)]
pub struct Found {
    pub events: Vec<Event>,
    /// What the calendar calls itself.
    pub name: Option<String>,
    /// Events without a date that can be read, or that repeat in a way we don't know. Those of the second kind are there once.
    pub broken: usize,
    /// The file ends as it should, and nothing was left out because of the budget.
    pub whole: bool,
    /// Something was left out because there is too much in it.
    pub full: bool,
    /// Something was left out because the time was over.
    pub late: bool,
    /// Bytes of what several events have together.
    pub shared: usize,
}

impl Found {
    /// The budget is used up.
    fn cut(&mut self, budget: &Budget) {
        if budget.late() {
            self.late = true;
        } else {
            self.full = true;
        }
    }
}

/// Logical lines: a line that begins with a space goes on with the one before.
pub struct Lines<R> {
    input: R,
    line: Vec<u8>,
    /// Bytes that were read, and where `line` began.
    read: u64,
    pub begins: u64,
}

impl<R: BufRead> Lines<R> {
    pub fn new(input: R) -> Lines<R> {
        Lines { input, line: vec![], read: 0, begins: 0 }
    }

    /// The next one that isn't empty. None at the end.
    pub fn next(&mut self) -> Result<Option<String>> {
        loop {
            self.line.clear();
            self.begins = self.read;
            if !self.piece()? {
                return Ok(None);
            }
            while matches!(self.input.fill_buf()?.first(), Some(b' ' | b'\t')) {
                self.input.consume(1);
                self.read += 1;
                self.piece()?;
            }
            // Joined first: a fold may go through the middle of a letter.
            let line = String::from_utf8_lossy(&self.line);
            let line = line.trim_start_matches('\u{feff}').trim_end();
            if !line.is_empty() {
                return Ok(Some(line.into()));
            }
        }
    }

    /// Add one line of the file, without its end. False at the end of the file.
    fn piece(&mut self) -> Result<bool> {
        let mut any = false;
        loop {
            let buffer = self.input.fill_buf()?;
            if buffer.is_empty() {
                return Ok(any);
            }
            any = true;
            let end = buffer.iter().position(|b| *b == b'\n');
            let part = &buffer[..end.unwrap_or(buffer.len())];
            let room = LINE - self.line.len().min(LINE);
            self.line.extend(&part[..part.len().min(room)]);
            let used = end.map_or(buffer.len(), |e| e + 1);
            self.input.consume(used);
            self.read += used as u64;
            if end.is_some() {
                if self.line.last() == Some(&b'\r') {
                    self.line.pop();
                }
                return Ok(true);
            }
        }
    }
}

/// "DTSTART;TZID=Europe/Berlin:20261225T100000", taken apart.
pub struct Property<'a> {
    pub name: String,
    params: &'a str,
    pub value: &'a str,
}

impl<'a> Property<'a> {
    pub fn read(line: &'a str) -> Option<Property<'a>> {
        let end = line.find([':', ';'])?;
        let (name, rest) = line.split_at(end);
        if name.is_empty() || name.len() > 100 || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return None;
        }
        // The first colon that isn't between quotation marks.
        let mut quoted = false;
        let colon = rest.bytes().position(|b| {
            quoted ^= b == b'"';
            b == b':' && !quoted
        })?;
        let mut property = Property { name: name.to_ascii_uppercase(), params: &rest[..colon], value: &rest[colon + 1..] };
        // "TZID=(UTC+01:00) Amsterdam:2026…" without quotation marks, from old Exchange servers. A date has no colon.
        if matches!(property.name.as_str(), "DTSTART" | "DTEND" | "EXDATE" | "RDATE" | "RECURRENCE-ID")
            && let Some((params, value)) = rest.rsplit_once(':')
        {
            (property.params, property.value) = (params, value);
        }
        Some(property)
    }

    pub fn param(&self, name: &str) -> Option<&'a str> {
        // A name in quotation marks may have a semicolon in it.
        let mut quoted = false;
        let parts = self.params.split(move |c| {
            quoted ^= c == '"';
            c == ';' && !quoted
        });
        parts.filter_map(|p| p.split_once('=')).find(|(n, _)| n.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().trim_matches('"'))
    }

    /// A text with its line breaks.
    pub fn text(&self) -> String {
        let mut out = String::with_capacity(self.value.len());
        let mut rest = self.value.chars();
        while let Some(c) = rest.next() {
            match c {
                '\\' => match rest.next() {
                    Some('n' | 'N') => out.push('\n'),
                    Some(c) => out.push(c),
                    None => {}
                },
                c => out.push(c),
            }
        }
        out
    }
}

/// For one line of the window, and not too long for it.
pub fn short(text: &str) -> String {
    let text = clean(&text.replace(['\n', '\r'], " "));
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match text.len() > TEXT {
        true => format!("{}…", &text[..text.floor_char_boundary(TEXT)]),
        false => text,
    }
}

/// A date or a time as it is written, without its time zone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stamp {
    pub time: DateTime,
    /// A whole day: `time` is its first moment.
    pub dated: bool,
    pub utc: bool,
    /// The number of its time zone in the list of the file.
    zone: Option<u16>,
}

impl Stamp {
    /// "20261225", "20261225T100000", "20261225T100000Z".
    pub fn read(text: &str) -> Option<Stamp> {
        let text = text.trim();
        // Before it is cut anywhere: a letter of several bytes has no place for that.
        if !text.is_ascii() {
            return None;
        }
        let number = |part: &str| part.bytes().all(|b| b.is_ascii_digit()).then(|| part.parse::<i16>().ok())?;
        let (day, clock) = text.split_at_checked(8)?;
        let date = Date::new(number(&day[..4])?, number(&day[4..6])? as i8, number(&day[6..])? as i8).ok()?;
        // Whoever adds and subtracts a little must not fall off the end.
        if !(1..=9990).contains(&date.year()) {
            return None;
        }
        if clock.is_empty() {
            return Some(Stamp { time: date.to_datetime(Time::midnight()), dated: true, utc: false, zone: None });
        }
        let (clock, utc) = clock.strip_suffix(['Z', 'z']).map_or((clock, false), |c| (c, true));
        let clock = clock.strip_prefix(['T', 't'])?;
        if clock.len() != 6 && clock.len() != 4 {
            return None;
        }
        let part = |at: usize| clock.get(at..at + 2).map_or(Some(0), number);
        // Second 60 is a leap second.
        let time = Time::new(part(0)? as i8, part(2)? as i8, part(4)?.min(59) as i8, 0).ok()?;
        Some(Stamp { time: date.to_datetime(time), dated: false, utc, zone: None })
    }
}

/// "P1DT2H30M", "PT15M", "P2W". One that goes back is none.
fn length(text: &str) -> Option<Length> {
    let mut rest = text.trim().strip_prefix('+').unwrap_or(text.trim()).strip_prefix(['P', 'p'])?;
    let mut length = Length::default();
    while !rest.is_empty() {
        if let Some(clock) = rest.strip_prefix(['T', 't']) {
            rest = clock;
            continue;
        }
        let digits = rest.find(|c: char| !c.is_ascii_digit())?;
        let n: i64 = rest[..digits].parse().ok().filter(|n| *n <= 1_000_000_000)?;
        match rest.as_bytes()[digits].to_ascii_uppercase() {
            b'W' => length.days += n * 7,
            b'D' => length.days += n,
            b'H' => length.seconds += n * 3600,
            b'M' => length.seconds += n * 60,
            b'S' => length.seconds += n,
            _ => return None,
        }
        rest = &rest[digits + 1..];
    }
    // Longer than anybody plans, but short enough to reckon with.
    (length.days <= 100_000 && length.seconds <= 100_000 * 86400).then_some(length)
}

/// The same for the same event on every computer and in every version: for finding it again.
pub fn hash(text: &str) -> u64 {
    text.trim().bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

enum End {
    At(Stamp),
    After(Length),
}

/// An event as it stands in the file.
#[derive(Default)]
struct Raw {
    begins: u64,
    id: Option<u64>,
    title: String,
    place: String,
    start: Option<Stamp>,
    end: Option<Stamp>,
    length: Option<Length>,
    rule: Option<String>,
    also: Vec<Stamp>,
    /// Those of `also` that have a length of their own.
    periods: Vec<(Stamp, End)>,
    except: Vec<Stamp>,
    /// It stands in for this one of an event that repeats.
    instead: Option<Stamp>,
    cancelled: bool,
    /// Which version of the event this is.
    sequence: u32,
    /// It has something that we know and leave out, so not all of its times are right.
    odd: bool,
}

impl Raw {
    fn size(&self) -> usize {
        let rule = self.rule.as_ref().map_or(0, |r| r.len());
        let dates = (self.also.len() + self.except.len()) * size_of::<Stamp>() + self.periods.len() * size_of::<(Stamp, End)>();
        size_of::<Raw>() + self.title.len() + self.place.len() + rule + dates
    }
}

/// The time zones of one file.
#[derive(Default)]
struct Zones {
    names: Vec<String>,
    /// Those that the file describes, by their name.
    own: HashMap<String, (Option<String>, Vec<Change>)>,
}

impl Zones {
    fn number(&mut self, name: &str) -> Option<u16> {
        let known = self.names.iter().position(|n| n == name);
        let at = known.or_else(|| {
            (self.names.len() < ZONES && name.len() <= TEXT).then(|| {
                self.names.push(name.into());
                self.names.len() - 1
            })
        })?;
        u16::try_from(at).ok()
    }

    /// What the numbers stand for.
    fn all(&self, budget: &mut Budget) -> Vec<Known> {
        let mut described = |changes: &[Change]| {
            if !budget.left() {
                return Known::Strange;
            }
            let Some((zone, size)) = budget.fuel.part(ONCE, |fuel| zone::described(changes, fuel)) else { return Known::Strange };
            budget.take(size);
            Known::Zone(zone)
        };
        let mut one = |name: &String| {
            let own = self.own.get(name);
            let known = zone::named(name).or_else(|| zone::named(own?.0.as_ref()?));
            known.map(Known::Zone).or_else(|| Some(described(&own?.1))).unwrap_or(Known::Nobody)
        };
        self.names.iter().map(&mut one).collect()
    }
}

enum Known {
    Zone(TimeZone),
    /// The file describes it, but in a way that we can't work out.
    Strange,
    /// Nobody knows this name. Then it is the clock here that counts.
    Nobody,
}

/// Where the reader is.
#[derive(PartialEq)]
enum Part {
    /// In the calendar itself, or in something that we don't read.
    Outside,
    Event,
    Zone,
    Change,
}

/// Read a whole calendar. `here` is the time zone of the user, for times that don't name one.
pub fn read(input: impl BufRead, here: &TimeZone, budget: &mut Budget) -> Result<Found> {
    let mut lines = Lines::new(input);
    let (mut found, mut zones, mut raws) = (Found::default(), Zones::default(), Vec::<Raw>::new());
    let (mut raw, mut part) = (Raw::default(), Part::Outside);
    let (mut zone_name, mut zone, mut change) = (String::new(), (None, vec![]), Change::default());
    // How deep in something unknown we are, such as an alarm of an event.
    let mut unknown = 0;
    let mut ended = false;
    let mut looked = 0;
    while let Some(line) = lines.next()? {
        looked += 1;
        // Not only at the end of an event: one may have no end.
        if raw.size().max(change.size()) > budget.memory || (looked % 64 == 0 && budget.late()) {
            found.cut(budget);
            break;
        }
        let Some(p) = Property::read(&line) else { continue };
        let what = p.value.trim().to_ascii_uppercase();
        match p.name.as_str() {
            "BEGIN" => {
                ended = false;
                match (what.as_str(), &part) {
                    // Also inside of another event: then that one was never ended.
                    ("VEVENT", _) => {
                        (part, unknown) = (Part::Event, 0);
                        raw = Raw { begins: lines.begins, ..Raw::default() };
                    }
                    ("VTIMEZONE", Part::Outside) => (part, zone, zone_name) = (Part::Zone, (None, vec![]), String::new()),
                    ("STANDARD" | "DAYLIGHT", Part::Zone) if unknown == 0 => {
                        (part, change) = (Part::Change, Change { summer: what == "DAYLIGHT", ..Change::default() })
                    }
                    ("VCALENDAR", _) => (part, unknown) = (Part::Outside, 0),
                    _ => unknown = (unknown + 1).min(DEPTH),
                }
                continue;
            }
            "END" => {
                match what.as_str() {
                    "VCALENDAR" => (part, ended) = (Part::Outside, true),
                    "VEVENT" if part == Part::Event => {
                        (part, unknown) = (Part::Outside, 0);
                        let raw = std::mem::take(&mut raw);
                        budget.take(raw.size());
                        if !budget.left() {
                            found.cut(budget);
                            break;
                        }
                        budget.events -= 1;
                        match raw.start {
                            Some(_) => raws.push(raw),
                            None => found.broken += 1,
                        }
                    }
                    "VTIMEZONE" if part == Part::Zone => {
                        part = Part::Outside;
                        if zones.own.len() < ZONES {
                            zones.own.insert(std::mem::take(&mut zone_name), std::mem::take(&mut zone));
                        }
                    }
                    "STANDARD" | "DAYLIGHT" if part == Part::Change => {
                        part = Part::Zone;
                        let change = std::mem::take(&mut change);
                        if zone.1.len() < ZONES {
                            budget.take(change.size());
                            zone.1.push(change);
                        }
                    }
                    _ => unknown = unknown.saturating_sub(1),
                }
                continue;
            }
            _ if unknown > 0 => continue,
            _ => {}
        }
        match part {
            Part::Event => event(&mut raw, &p, &mut zones),
            Part::Outside if p.name == "X-WR-CALNAME" || (p.name == "NAME" && found.name.is_none()) => {
                found.name = Some(short(&p.text())).filter(|n| !n.is_empty());
            }
            Part::Outside => {}
            Part::Zone => match p.name.as_str() {
                "TZID" => zone_name = p.value.trim().chars().take(TEXT).collect(),
                "X-LIC-LOCATION" => zone.0 = Some(p.value.chars().take(TEXT).collect()),
                _ => {}
            },
            Part::Change => match p.name.as_str() {
                "DTSTART" => change.start = Stamp::read(p.value).map(|s| s.time),
                "TZOFFSETFROM" => change.from = offset(p.value),
                "TZOFFSETTO" => change.to = offset(p.value),
                "RRULE" => change.rule = Some(p.value.chars().take(1000).collect()),
                "RDATE" => {
                    let room = DATES - change.dates.len().min(DATES);
                    change.dates.extend(p.value.split(',').filter_map(|d| Some(Stamp::read(d)?.time)).take(room));
                }
                _ => {}
            },
        }
    }
    let all = zones.all(budget);
    settle(&mut found, raws, &all, here, budget);
    found.full |= !found.late && (budget.fuel.0 == 0 || budget.memory == 0);
    found.whole = ended && !found.full && !found.late;
    Ok(found)
}

/// "+0100", "-053000".
fn offset(text: &str) -> Option<i32> {
    let text = text.trim();
    let (sign, digits) = (if text.starts_with('-') { -1 } else { 1 }, text.trim_start_matches(['+', '-']));
    if !matches!(digits.len(), 4 | 6) || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let part = |at: usize| digits.get(at..at + 2).map_or(0, |d| d.parse::<i32>().unwrap_or(0));
    let seconds = part(0) * 3600 + part(2) * 60 + part(4);
    (seconds < 24 * 3600).then_some(sign * seconds)
}

/// One line of an event.
fn event(raw: &mut Raw, p: &Property, zones: &mut Zones) {
    // Looked for once, because one line can have thousands of dates.
    let mut zone = None;
    let mut stamp = |text: &str| {
        let mut stamp = Stamp::read(text)?;
        if !stamp.utc && !stamp.dated {
            stamp.zone = *zone.get_or_insert_with(|| p.param("TZID").and_then(|name| zones.number(name)));
        }
        Some(stamp)
    };
    match p.name.as_str() {
        #[cfg(test)]
        "X-CRASH" => panic!("on purpose"),
        "UID" => raw.id = Some(hash(p.value)),
        "SUMMARY" => raw.title = short(&p.text()),
        "LOCATION" => raw.place = short(&p.text()),
        "STATUS" => raw.cancelled = p.value.trim().eq_ignore_ascii_case("CANCELLED"),
        "DTSTART" => raw.start = stamp(p.value),
        "DTEND" => raw.end = stamp(p.value),
        "DURATION" => raw.length = length(p.value),
        // A second one shouldn't be there.
        "RRULE" if raw.rule.is_some() => raw.odd = true,
        "RRULE" if !p.value.trim().is_empty() => raw.rule = Some(p.value.chars().take(4000).collect()),
        "SEQUENCE" => raw.sequence = p.value.trim().parse().unwrap_or(0),
        "RECURRENCE-ID" => {
            raw.instead = stamp(p.value);
            // "This one and all that follow".
            raw.odd |= p.param("RANGE").is_some();
        }
        "RDATE" if p.value.contains('/') => {
            let mut period = |text: &str| {
                let (from, to) = text.split_once('/')?;
                Some((stamp(from)?, length(to).map(End::After).or_else(|| stamp(to).map(End::At))?))
            };
            let room = DATES - raw.periods.len().min(DATES);
            raw.periods.extend(p.value.split(',').filter_map(&mut period).take(room));
        }
        "RDATE" | "EXDATE" => {
            let list = if p.name == "RDATE" { &mut raw.also } else { &mut raw.except };
            let room = DATES - list.len().min(DATES);
            list.extend(p.value.split(',').filter_map(stamp).take(room));
        }
        _ => {}
    }
}

/// Without the older versions of an event that some files still have.
fn newest(mut raws: Vec<Raw>) -> Vec<Raw> {
    let key = |r: &Raw| Some((r.id?, r.instead.map(|s| (s.time, s.utc))));
    let mut last = HashMap::new();
    for raw in &raws {
        if let Some(key) = key(raw) {
            let sequence = last.entry(key).or_insert(raw.sequence);
            *sequence = raw.sequence.max(*sequence);
        }
    }
    // Some programs give the same UID to different events, so without a number only what is the same twice is left out.
    let mut seen = HashSet::new();
    raws.retain(|r| key(r).is_none_or(|k| last.get(&k) == Some(&r.sequence) && seen.insert((k, r.start.map(|s| s.time), hash(&r.title)))));
    // One that stood in for another, and was then deleted in a newer version of the event.
    let older = |r: &Raw| Some((r.id?, r.instead?.time)).filter(|(id, _)| last.get(&(*id, None)).is_some_and(|s| *s > r.sequence));
    let mut deleted: HashMap<(u64, DateTime), bool> = raws.iter().filter_map(older).map(|key| (key, false)).collect();
    if !deleted.is_empty() {
        for raw in raws.iter().filter(|r| r.instead.is_none()) {
            for date in &raw.except {
                if let Some(gone) = raw.id.and_then(|id| deleted.get_mut(&(id, date.time))) {
                    *gone = true;
                }
            }
        }
        raws.retain(|r| older(r).is_none_or(|key| deleted.get(&key) != Some(&true)));
    }
    raws
}

/// From what is written to what can be reckoned with.
fn settle(found: &mut Found, raws: Vec<Raw>, zones: &[Known], here: &TimeZone, budget: &mut Budget) {
    let known = |s: &Stamp| zones.get(s.zone? as usize);
    let zone = |s: &Stamp| match known(s) {
        _ if s.utc => TimeZone::UTC,
        Some(Known::Zone(zone)) => zone.clone(),
        _ => here.clone(),
    };
    let moment = |s: &Stamp| zone(s).to_timestamp(s.time).ok().map(|t| t.as_second());
    let raws = newest(raws);
    // Which of the repeating events lost one to an event that stands in for it.
    let mut stand_in: HashMap<u64, Vec<Stamp>> = HashMap::new();
    for raw in &raws {
        if let (Some(id), Some(instead)) = (raw.id, raw.instead) {
            stand_in.entry(id).or_default().push(instead);
        }
    }
    let list = |all: Vec<Stamp>| {
        let times = all.iter().filter(|s| !s.dated).filter_map(moment).collect();
        Arc::new(Replaced::new(times, all.iter().map(|s| (s.time.date(), s.dated)).collect()))
    };
    let replaced: HashMap<u64, Arc<Replaced>> = stand_in.into_iter().map(|(id, all)| (id, list(all))).collect();
    found.shared = replaced.values().map(|r| r.size()).sum();
    budget.take(found.shared);
    found.events.reserve_exact(raws.len());
    for raw in raws {
        // Nothing that was read is thrown away, but from now on no rule is counted any more.
        if budget.late() {
            found.late = true;
            budget.fuel.0 = 0;
        }
        let (Some(start), false) = (raw.start, raw.cancelled) else { continue };
        let own = zone(&start);
        let Some(begins) = moment(&start) else {
            found.broken += 1;
            continue;
        };
        let length = match (raw.end, raw.length) {
            // Some write the last day itself, or nothing.
            (Some(end), _) if start.dated => Length { days: (end.time.date() - start.time.date()).get_days().max(1) as i64, seconds: 0 },
            (_, Some(length)) if start.dated => Length { days: (length.days + length.seconds / 86400).max(1), seconds: 0 },
            (None, None) if start.dated => Length { days: 1, seconds: 0 },
            (Some(end), _) => Length { days: 0, seconds: (moment(&end).unwrap_or(begins) - begins).max(0) },
            (None, Some(length)) => length,
            (None, None) => Length::default(),
        };
        // An event that stands in for another repeats no more.
        let repeats = raw.instead.is_none();
        // The end of a rule is mostly in UTC. A day counts as a whole.
        let until = |text: &str| {
            let end = Stamp::read(text)?;
            Some(match (start.dated, end) {
                (true, _) => end.time.date().to_datetime(Time::midnight()),
                (false, Stamp { dated: true, .. }) => end.time.saturating_add(Span::new().seconds(86399)),
                (false, Stamp { utc: true, .. }) => TimeZone::UTC.to_timestamp(end.time).ok()?.to_zoned_datetime(own.clone()).datetime(),
                _ => end.time,
            })
        };
        let rule = raw.rule.as_ref().filter(|_| repeats).map(|r| Rule::parse(r, start.time, start.dated, until));
        let mut odd = rule == Some(None) || raw.odd || matches!(known(&start), Some(Known::Strange));
        let rule = rule.flatten().map(|mut rule| {
            odd |= !budget.fuel.part(ONCE, |fuel| rule.count_once(start.time, fuel));
            budget.take(rule.size());
            Box::new(rule)
        });
        found.broken += odd as usize;
        // Times of another zone are turned into those of the event.
        let local = |s: &Stamp| match s.dated || start.dated {
            true if start.dated => Some(s.time.date().to_datetime(Time::midnight())),
            true => Some(s.time.date().to_datetime(start.time.time())),
            false => Some(own.to_datetime(TimeZone::to_timestamp(&zone(s), s.time).ok()?)),
        };
        let mut also: Vec<DateTime> = raw.also.iter().filter(|_| repeats).filter_map(local).filter(|t| *t != start.time).collect();
        also.sort();
        also.dedup();
        let mut except: Vec<DateTime> = raw.except.iter().filter_map(local).collect();
        except.sort();
        except.dedup();
        let id = raw.id.unwrap_or_else(|| hash(&format!("{} {}", raw.title, start.time)));
        let one = |start: DateTime, whole_day: bool, length: Length| Event {
            id,
            title: raw.title.as_str().into(),
            place: raw.place.as_str().into(),
            begins: raw.begins,
            start,
            whole_day,
            zone: own.clone(),
            length,
            rule: None,
            also: Box::default(),
            except: Box::default(),
            replaced: None,
        };
        let replaced = raw.id.filter(|_| repeats).and_then(|id| replaced.get(&id)).cloned();
        let main = Event { rule, also: also.into(), except: except.into(), replaced, ..one(start.time, start.dated, length) };
        // Something longer or shorter than the others is an event of its own.
        for (from, end) in raw.periods.iter().filter(|_| repeats && !start.dated) {
            let (Some(time), Some(begins)) = (local(from), moment(from)) else { continue };
            let length = match end {
                End::After(length) => *length,
                End::At(end) => Length { days: 0, seconds: (moment(end).unwrap_or(begins) - begins).max(0) },
            };
            if time == start.time || main.lost(time) {
                continue;
            }
            if !budget.left() {
                found.cut(budget);
                break;
            }
            let period = one(time, false, length);
            budget.events -= 1;
            budget.take(period.size());
            found.events.push(period);
        }
        found.events.push(main);
    }
}
