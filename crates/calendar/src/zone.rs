//! Which time zone a calendar means. Most write a name of the system's list, some put something in front of it, Outlook has names of its own,
//! and a few describe the zone in the file (VTIMEZONE).
use crate::rule::{Fuel, Rule};
use jiff::civil::{DateTime, date};
use jiff::tz::TimeZone;

/// Windows' names and the zones they stand for: "UTC-02=Etc/GMT+2". From windowsZones.xml of the Unicode CLDR, the rows for the whole world.
/// Copyright © 1991-2026 Unicode, Inc., under the Unicode License v3, https://www.unicode.org/license.txt.
const WINDOWS: &str = include_str!("windows.txt");
const LONGEST: usize = 200;

/// The zone of this name, if the system or Windows has one.
pub fn named(name: &str) -> Option<TimeZone> {
    // "tzone://Microsoft/Utc", or in quotation marks.
    let name = name.trim().trim_matches('"').trim();
    if name.is_empty() || name.len() > LONGEST {
        return None;
    }
    let windows = || WINDOWS.lines().filter_map(|l| l.split_once('=')).find(|(w, _)| w.eq_ignore_ascii_case(name)).map(|(_, zone)| zone);
    if let Some(zone) = windows() {
        return TimeZone::get(zone).ok();
    }
    // "/freeassociation.sourceforge.net/Europe/Berlin": the end of it is the name, which has up to three parts.
    let parts: Vec<&str> = name.split('/').collect();
    let ends = [parts.len(), 3, 2, 1].into_iter().filter(|n| *n <= parts.len()).map(|n| parts[parts.len() - n..].join("/"));
    // "Local" and "Factory" are no places.
    ends.filter(|n| !n.is_empty() && !["local", "factory", "localtime"].contains(&n.to_ascii_lowercase().as_str()))
        .find_map(|n| TimeZone::get(&n).ok())
}

/// One part of a zone that a file describes: from when on, and how often, its clocks are changed.
#[derive(Debug, Default)]
pub struct Change {
    pub start: Option<DateTime>,
    /// Seconds before or after UTC, before the change and after it.
    pub from: Option<i32>,
    pub to: Option<i32>,
    pub rule: Option<String>,
    pub dates: Vec<DateTime>,
    pub summer: bool,
}

impl Change {
    /// In bytes, about.
    pub fn size(&self) -> usize {
        size_of::<Change>() + self.dates.len() * size_of::<DateTime>() + self.rule.as_ref().map_or(0, |r| r.len())
    }
}

/// Between these the changes are worked out one by one.
const FIRST: DateTime = date(1970, 1, 1).at(0, 0, 0, 0);
const LAST: DateTime = date(2100, 1, 1).at(0, 0, 0, 0);
/// A zone with more is none.
const MOST: usize = 2000;

/// The zone that a file describes, in the format of the system's files, so that it works like all others. With it its size in bytes, about.
pub fn described(changes: &[Change], fuel: &mut Fuel) -> Option<(TimeZone, usize)> {
    let mut kinds: Vec<(i32, bool)> = vec![];
    let mut all: Vec<(i64, u8)> = vec![];
    let mut kind = |offset: i32, summer: bool| {
        let known = kinds.iter().position(|k| *k == (offset, summer)).unwrap_or_else(|| {
            kinds.push((offset, summer));
            kinds.len() - 1
        });
        u8::try_from(known).ok()
    };
    let earliest = changes.iter().filter(|c| c.start.is_some()).min_by_key(|c| c.start)?;
    // What counts before the first change.
    kind(earliest.from.or(earliest.to)?, false)?;
    for change in changes {
        let (Some(start), Some(to)) = (change.start, change.to) else { continue };
        let from = change.from.unwrap_or(to);
        let mark = kind(to, change.summer)?;
        let mut add = |t: DateTime| {
            let at = TimeZone::UTC.to_timestamp(t).ok().map(|t| t.as_second() - from as i64);
            all.extend(at.map(|at| (at, mark)));
            all.len() < MOST
        };
        add(start);
        change.dates.iter().take(MOST).all(|t| add(*t));
        if let Some(rule) = &change.rule {
            // UNTIL is mostly in UTC here.
            let until = |text: &str| {
                let end = crate::ics::Stamp::read(text)?;
                Some(if end.utc { end.time.saturating_add(jiff::Span::new().seconds(from)) } else { end.time })
            };
            let mut rule = Rule::parse(rule, start, false, until)?;
            if rule.count_once(start, fuel) {
                rule.walk(start, FIRST, LAST, fuel, &mut add);
            }
        }
        // With a part of its changes it would be another zone.
        if fuel.0 == 0 {
            return None;
        }
    }
    all.sort();
    all.dedup_by_key(|c| c.0);
    if all.len() >= MOST || kinds.len() > 100 {
        return None;
    }
    let zone = TimeZone::tzif("described in the calendar", &tzif(&kinds, &all)).ok()?;
    // For each change the moment, the clock before and after it, and the kind.
    Some((zone, all.len() * 40 + 500))
}

/// RFC 9636: a part of version 1 that is as good as empty, then the real one.
fn tzif(kinds: &[(i32, bool)], changes: &[(i64, u8)]) -> Vec<u8> {
    let mut out = vec![];
    let head = |out: &mut Vec<u8>, changes: usize, kinds: usize| {
        out.extend(b"TZif2");
        out.extend([0; 15]);
        // isutcnt, isstdcnt, leapcnt, timecnt, typecnt, charcnt
        [0, 0, 0, changes, kinds, 4].iter().for_each(|n| out.extend((*n as u32).to_be_bytes()));
    };
    head(&mut out, 0, 1);
    out.extend([0; 6]);
    out.extend(b"-00\0");
    head(&mut out, changes.len(), kinds.len());
    changes.iter().for_each(|c| out.extend(c.0.to_be_bytes()));
    out.extend(changes.iter().map(|c| c.1));
    for (offset, summer) in kinds {
        out.extend(offset.to_be_bytes());
        out.extend([*summer as u8, 0]);
    }
    out.extend(b"-00\0\n\n");
    out
}
