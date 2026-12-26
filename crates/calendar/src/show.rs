//! What is due, sorted into days, and how that and a month look as text.
use crate::words::Days;
use jiff::civil::{Date, Weekday};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan, ZonedDateTime};
use launcher_core::{Action, Due, DueKind, Icon, Item, Kind, Line, Span, Tone};
use serde_json::json;
use std::collections::{BTreeSet, HashMap};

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
    /// How many are left out, because it would be too long.
    pub more: usize,
}

impl Day {
    pub fn title(&self, today: Date) -> String {
        let more = if self.more > 0 { format!(" · {} more", self.more) } else { String::new() };
        heading(self.date, today) + &more
    }
}

/// Rows of one day, and of all days together.
const MOST: usize = 200;
const ROWS: usize = 2000;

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

/// How something stands on one day.
#[derive(Clone, Copy, PartialEq)]
enum On {
    Overdue,
    AllDay,
    /// It has no end, or one on the same day.
    At,
    Begins,
    Ends,
    /// A todo for this day.
    AnyTime,
}

struct Dated<'a> {
    due: &'a Due,
    /// Its days.
    from: Date,
    last: Date,
    /// When it ends, if that isn't when it begins.
    to: Option<i64>,
}

impl Dated<'_> {
    /// None: it isn't on this day. Today leaves out what is over, and has what is overdue.
    fn on(&self, day: Date, now: &ZonedDateTime) -> Option<On> {
        let (due, today) = (self.due, now.date());
        let todo = due.kind == DueKind::Todo;
        if todo && self.from < today {
            return (day == today).then_some(On::Overdue);
        }
        let over = || self.to.unwrap_or(due.from) <= now.timestamp().as_millisecond();
        if !(self.from..=self.last).contains(&day) || (day == today && !due.whole_day && !todo && over()) {
            return None;
        }
        Some(match self.to {
            _ if due.whole_day && todo => On::AnyTime,
            _ if due.whole_day => On::AllDay,
            None => On::At,
            Some(_) if self.from == self.last => On::At,
            Some(_) if day == self.from => On::Begins,
            Some(to) if day == self.last && starts(day.saturating_add(1.day()), now.time_zone()) != to => On::Ends,
            _ => On::AllDay,
        })
    }

    /// Overdue, whole days, times of the day, todos without a time.
    fn place(&self, on: On) -> (u8, i64) {
        match on {
            On::Overdue => (0, self.due.from),
            On::AllDay => (1, self.due.from),
            On::At | On::Begins => (2, self.due.from),
            On::Ends => (2, self.to.unwrap_or_default()),
            On::AnyTime => (3, self.due.from),
        }
    }

    fn row(&self, on: On, day: Date, now: &ZonedDateTime) -> Row {
        let (from, moment) = (self.due.from, now.timestamp().as_millisecond());
        let time = |ms| clock(&zoned(ms, now.time_zone()));
        let when = match (on, self.to) {
            (On::Overdue, _) => "Overdue".into(),
            (On::AllDay, _) => "All day".into(),
            (On::AnyTime, _) => "Any time".into(),
            (On::Begins, _) => format!("From {}", time(from)),
            (On::Ends, to) => format!("Until {}", time(to.unwrap_or(from))),
            (On::At, Some(to)) => format!("{}–{}", time(from), time(to)),
            (On::At, None) => time(from),
        };
        let lasts = !self.due.whole_day && from <= moment && self.to.is_some_and(|to| moment < to);
        Row { when, now: lasts && on != On::Overdue && day == now.date(), due: self.due.clone() }
    }
}

/// Each day that has something. What lasts several days is on each of them.
pub fn days(all: &[Due], range: Days, now: &ZonedDateTime) -> Vec<Day> {
    let date = |ms| zoned(ms, now.time_zone()).date();
    let dated = all.iter().map(|due| {
        let to = due.to.filter(|to| *to > due.from);
        // The end isn't a part of it any more, so what ends at midnight isn't on the next day.
        Dated { due, from: date(due.from), last: date(to.map_or(due.from, |to| to - 1)), to }
    });
    let all: Vec<Dated> = dated.collect();
    let days = (0..range.count).filter_map(|n| range.first.checked_add(n.days()).ok());
    // Only counted at first: thousands of events that last for months would be millions of rows.
    let days: Vec<(Date, usize)> =
        days.map(|day| (day, all.iter().filter(|d| d.on(day, now).is_some()).count())).filter(|(_, n)| *n > 0).collect();
    let rows: usize = days.iter().map(|(_, n)| *n.min(&MOST)).sum();
    let most = if rows > ROWS { MOST.min(ROWS / days.len()) } else { MOST };
    let day = |(day, count): (Date, usize)| {
        let mut on: Vec<_> = all.iter().filter_map(|d| Some((d, d.on(day, now)?))).collect();
        on.sort_by(|(a, x), (b, y)| (a.place(*x), &a.due.title).cmp(&(b.place(*y), &b.due.title)));
        let on = fair(on, most, |(d, _)| owner_of(d.due));
        Day { date: day, more: count - on.len(), rows: on.into_iter().map(|(d, on)| d.row(on, day, now)).collect() }
    };
    days.into_iter().map(day).collect()
}

/// The first of them, but of each owner as many as of any other: whoever has hundreds must not push the others away. Their order stays.
pub fn fair<T>(all: Vec<T>, most: usize, whose: impl Fn(&T) -> u64) -> Vec<T> {
    if all.len() <= most {
        return all;
    }
    let mut had: HashMap<u64, usize> = HashMap::new();
    let turn = |(at, one): (usize, &T)| {
        let turn = had.entry(whose(one)).or_default();
        *turn += 1;
        (*turn, at)
    };
    let mut turns: Vec<(usize, usize)> = all.iter().enumerate().map(turn).collect();
    turns.sort();
    let keep: BTreeSet<usize> = turns.into_iter().take(most).map(|(_, at)| at).collect();
    all.into_iter().enumerate().filter(|(at, _)| keep.contains(at)).map(|(_, one)| one).collect()
}

/// Which calendar, or which other part of the launcher.
fn owner_of(due: &Due) -> u64 {
    // Two calendars can have the same name, so ours have a number in front of their ids.
    let calendar = if due.provider == crate::ID { due.id.split('-').next().unwrap_or_default() } else { &due.source };
    crate::ics::hash(&format!("{}\n{calendar}", due.provider))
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
