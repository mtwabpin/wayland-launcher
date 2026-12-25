//! What is due, sorted into days, and how that and a month look as text.
use crate::words::Days;
use jiff::civil::{Date, Weekday};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan, ZonedDateTime};
use launcher_core::{Action, Due, DueKind, Icon, Item, Kind, Line, Span, Tone};
use serde_json::json;
use std::collections::BTreeSet;

/// One thing on one day.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// "09:30–10:00", "All day", "Overdue".
    pub when: String,
    /// It is on at this moment.
    pub now: bool,
    pub due: Due,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Day {
    pub date: Date,
    pub rows: Vec<Row>,
}

pub fn zoned(ms: i64, zone: &TimeZone) -> ZonedDateTime {
    Timestamp::from_millisecond(ms).unwrap_or_default().to_zoned_datetime(zone.clone())
}

/// The first moment of a day.
pub fn starts(day: Date, zone: &TimeZone) -> i64 {
    day.to_zoned_datetime(zone.clone()).map(|z| z.timestamp().as_millisecond()).unwrap_or_default()
}

fn clock(time: &ZonedDateTime) -> String {
    time.strftime("%H:%M").to_string()
}

/// "Fri 25 Dec", with the year when it is another one.
pub fn date(day: Date, today: Date) -> String {
    day.strftime(if day.year() == today.year() { "%a %-d %b" } else { "%a %-d %b %Y" }).to_string()
}

/// "Today · Fri 25 Dec"
pub fn heading(day: Date, today: Date) -> String {
    let name = match (day - today).get_days() {
        0 => "Today · ",
        1 => "Tomorrow · ",
        -1 => "Yesterday · ",
        _ => "",
    };
    format!("{name}{}", date(day, today))
}

/// Each day that has something. What lasts several days is on each of them. Today leaves out what is over, and begins with what is overdue.
pub fn days(all: &[Due], range: Days, now: &ZonedDateTime) -> Vec<Day> {
    let (zone, today, moment) = (now.time_zone(), now.date(), now.timestamp().as_millisecond());
    let mut out: Vec<Day> =
        (0..range.count).filter_map(|n| range.first.checked_add(n.days()).ok()).map(|date| Day { date, rows: vec![] }).collect();
    for due in all {
        let from = zoned(due.from, zone).date();
        if due.kind == DueKind::Todo && from < today {
            if let Some(day) = out.iter_mut().find(|d| d.date == today) {
                day.rows.push(Row { when: "Overdue".into(), now: false, due: due.clone() });
            }
            continue;
        }
        // The end isn't a part of it any more, so what ends at midnight isn't on the next day.
        let last = due.to.filter(|to| *to > due.from).map_or(from, |to| zoned(to - 1, zone).date());
        for day in out.iter_mut().filter(|d| (from..=last).contains(&d.date)) {
            let over = due.to.unwrap_or(due.from).max(due.from) <= moment;
            if day.date == today && over && !due.whole_day && due.kind != DueKind::Todo {
                continue;
            }
            let time = |ms| clock(&zoned(ms, zone));
            let when = match (due.whole_day, due.to.filter(|to| *to > due.from)) {
                (true, _) if due.kind == DueKind::Todo => "Any time".into(),
                (true, _) => "All day".into(),
                (_, None) => time(due.from),
                (_, Some(to)) if from == last => format!("{}–{}", time(due.from), time(to)),
                (..) if day.date == from => format!("From {}", time(due.from)),
                (_, Some(to)) if day.date == last && starts(last.saturating_add(1.day()), zone) != to => format!("Until {}", time(to)),
                _ => "All day".into(),
            };
            let on = !due.whole_day && due.from <= moment && due.to.is_some_and(|to| moment < to) && day.date == today;
            day.rows.push(Row { when, now: on, due: due.clone() });
        }
    }
    for day in &mut out {
        // Overdue, whole days, times of the day, todos without a time.
        let place = |r: &Row| match r.when.as_str() {
            "Overdue" => (0, r.due.from),
            "All day" => (1, r.due.from),
            "Any time" => (3, r.due.from),
            when if when.starts_with("Until") => (2, r.due.to.unwrap_or_default()),
            _ => (2, r.due.from),
        };
        day.rows.sort_by_cached_key(|r| (place(r), r.due.title.clone()));
    }
    out.retain(|d| !d.rows.is_empty());
    out
}

/// What stands behind the title: what it is, where, and when it was due.
pub fn about(row: &Row, now: &ZonedDateTime, calendars: usize) -> String {
    let due = &row.due;
    // A plugin may have events and todos too, and says whose they are.
    let kind = match due.kind {
        DueKind::Event if due.provider != crate::ID => due.source.as_str(),
        DueKind::Event => "",
        DueKind::Reminder => "Reminder",
        DueKind::Todo if due.source.eq_ignore_ascii_case("todo") || due.source.is_empty() => "Todo",
        DueKind::Todo => &due.source,
    };
    let late = if row.when == "Overdue" { date(zoned(due.from, now.time_zone()).date(), now.date()) } else { String::new() };
    // With one calendar its name says nothing.
    let calendar = if due.provider == crate::ID && calendars > 1 { due.source.as_str() } else { "" };
    [kind, &late, &due.note, calendar].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// What Enter does: open it where it comes from, or show here what we know.
pub fn action(due: &Due) -> Action {
    due.action.clone().unwrap_or_else(|| {
        let known = json!({ "title": due.title, "from": due.from, "to": due.to, "whole_day": due.whole_day, "note": due.note, "source": due.source });
        Action::Activate(json!({ "about": known }))
    })
}

/// Who gets it. What only we can show comes to us.
pub fn owner(due: &Due) -> String {
    if due.action.is_some() { due.provider.clone() } else { crate::ID.into() }
}

pub fn item(row: &Row, title: String, subtitle: String, id: String) -> Item {
    let icon = match row.due.kind {
        DueKind::Event => "calendar",
        DueKind::Reminder => "bell",
        DueKind::Todo => "check",
    };
    Item {
        id,
        title,
        subtitle,
        icon: Icon::Builtin(icon.into()),
        kind: Kind::Event,
        matched: vec![],
        score: 0,
        action: action(&row.due),
        more: vec![],
        choice: Default::default(),
        provider: owner(&row.due),
    }
}

// ---------- a month ----------

/// Where the week doesn't begin with Monday, by the Unicode CLDR.
const SUNDAY: &str = "AG AS BD BR BS BT BW BZ CA CO DM DO ET GT GU HK HN ID IL IN JM JP KE KH KR LA MH MM MO MT MX MZ NI NP PA PE PH PK PR PT PY SA \
                      SG SV TH TT TW UM US VE VI WS YE ZA ZW";
const SATURDAY: &str = "AE AF BH DJ DZ EG IQ IR JO KW LY OM QA SD SY";

/// `locale` is such as "en_US.UTF-8".
pub fn week_start(locale: &str) -> Weekday {
    let country = locale.split(['.', '@']).next().and_then(|l| l.split_once('_')).map_or("", |(_, country)| country);
    let has = |list: &str| list.split_whitespace().any(|c| c == country);
    match () {
        _ if has(SUNDAY) => Weekday::Sunday,
        _ if has(SATURDAY) => Weekday::Saturday,
        _ => Weekday::Monday,
    }
}

pub fn locale() -> String {
    ["LC_ALL", "LC_TIME", "LANG"].iter().find_map(|v| std::env::var(v).ok().filter(|v| !v.is_empty())).unwrap_or_default()
}

/// A month in a fixed grid. Days with events have a dot and today stands in brackets, so that it can be read without colours too.
pub fn month(first: Date, today: Date, busy: &BTreeSet<Date>, week_start: Weekday) -> Vec<Line> {
    let span = |text: String, tone, bold| Span { text, tone, bold };
    let title = first.strftime("%B %Y").to_string();
    let mut out = vec![Line(vec![span(format!("{title:^35}").trim_end().into(), Tone::Normal, true)])];
    let names = (0..7).map(|n| week_start.wrapping_add(n as i64));
    let names = names.map(|d| {
        let name = match d {
            Weekday::Monday => "Mo",
            Weekday::Tuesday => "Tu",
            Weekday::Wednesday => "We",
            Weekday::Thursday => "Th",
            Weekday::Friday => "Fr",
            Weekday::Saturday => "Sa",
            Weekday::Sunday => "Su",
        };
        format!(" {name}  ")
    });
    out.push(Line(vec![span(names.collect::<String>().trim_end().into(), Tone::Dim, false)]));
    let before = first.weekday().since(week_start) as usize;
    let mut line = vec![span("     ".repeat(before), Tone::Normal, false)];
    for n in 1..=first.days_in_month() {
        let Ok(day) = Date::new(first.year(), first.month(), n) else { continue };
        let (is_today, dot) = (day == today, if busy.contains(&day) { "•" } else { " " });
        let (open, close) = if is_today { ("[", "]") } else { (" ", " ") };
        let tone = if is_today || busy.contains(&day) { Tone::Accent } else { Tone::Normal };
        line.push(span(format!("{open}{n:>2}{dot}{close}"), tone, is_today));
        if (before + n as usize).is_multiple_of(7) {
            out.push(Line(std::mem::take(&mut line)));
        }
    }
    if !line.is_empty() {
        out.push(Line(line));
    }
    out
}

/// The days that have one of these events.
pub fn busy(all: &[Due], zone: &TimeZone, first: Date, last: Date) -> BTreeSet<Date> {
    let mut out = BTreeSet::new();
    for due in all.iter().filter(|d| d.kind == DueKind::Event) {
        let from = zoned(due.from, zone).date();
        let to = due.to.filter(|to| *to > due.from).map_or(from, |to| zoned(to - 1, zone).date());
        out.extend(from.max(first).series(1.day()).take_while(|d| *d <= to.min(last)));
    }
    out
}
