//! What comes next, for the search: whoever types the title of an event sees when it is. It is one short list, made when somebody types and kept
//! until it is old, so that no letter waits for a file.
use crate::shelf::mark;
use crate::show::{self, zoned};
use crate::{Inner, due, lock, now_ms, thread, web};
use jiff::tz::TimeZone;
use launcher_core::matching::{Search, Texts};
use launcher_core::{Due, Item, Query};
use std::collections::HashMap;
use std::sync::Arc;

const DAYS: i64 = 14;
/// Milliseconds.
const DAY: i64 = 86_400_000;
/// After this time the files are looked at again.
const OLD: i64 = 300_000;
const NEAR: i64 = 2 * web::HOUR;
const MOST: usize = 500;
/// More of them would only push the apps away.
const SHOWN: usize = 3;

pub struct Soon {
    made: i64,
    all: Vec<One>,
}

struct One {
    due: Due,
    texts: Texts,
    /// It comes from the web.
    web: bool,
}

impl Soon {
    /// Whether something that others may have moved begins soon.
    pub fn near(&self, now: i64) -> bool {
        self.all.iter().any(|o| o.web && (now..now + NEAR).contains(&o.due.from))
    }

    /// `text` against the titles. The next one of an event that repeats is enough.
    fn find(&self, text: &str, now: i64, zone: &TimeZone) -> Vec<Item> {
        let mut search = Search::new(text);
        let hits = self.all.iter().filter_map(|o| {
            // Letters that are only somewhere in the title find too much.
            let hit = search.hit(&o.texts).filter(|h| h.score >= 600 && o.due.to.unwrap_or(o.due.from).max(o.due.from) > now)?;
            Some((o, hit))
        });
        let mut found: Vec<_> = hits.collect();
        found.sort_by_key(|(o, hit)| (-(hit.score / 100), o.due.from));
        let item = |(n, (o, hit)): (usize, (&One, launcher_core::matching::Hit))| {
            let row = show::Row { when: String::new(), now: false, due: o.due.clone() };
            let when = moment(&o.due, now, zone);
            let about = [when, o.due.note.clone()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · ");
            let item = show::item(&row, o.due.title.clone(), about, format!("event:{}", o.due.id));
            // Below an app that fits as well, and the next one first.
            Item { matched: hit.matched, score: hit.score / 100 * 100 - 1 - n as i32, provider: String::new(), ..item }
        };
        found.into_iter().take(SHOWN).enumerate().map(item).collect()
    }
}

/// "Tomorrow 09:30–10:00", "Mon 28 Dec, all day", "Now, until 10:00".
pub fn moment(due: &Due, now: i64, zone: &TimeZone) -> String {
    let (from, today) = (zoned(due.from, zone), zoned(now, zone).date());
    let to = due.to.filter(|to| *to > due.from);
    let last = to.map(|to| zoned(to, zone));
    let name = |day: jiff::civil::Date| match (day - today).get_days() {
        0 => "Today".into(),
        1 => "Tomorrow".into(),
        _ => show::date(day, today),
    };
    let first = name(from.date());
    let clock = |t: &jiff::ZonedDateTime| t.strftime("%H:%M").to_string();
    if due.whole_day {
        let last = to.map_or(from.date(), |to| zoned(to - 1, zone).date());
        return if last > from.date() { format!("{first} to {}", name(last)) } else { format!("{first}, all day") };
    }
    match last {
        Some(last) if due.from <= now && now < due.to.unwrap_or(0) => match last.date() == today {
            true => format!("Now, until {}", clock(&last)),
            false => format!("Now, until {} {}", name(last.date()), clock(&last)),
        },
        // Midnight still belongs to the evening.
        Some(last) if zoned(due.to.unwrap_or(0) - 1, zone).date() == from.date() => format!("{first} {}–{}", clock(&from), clock(&last)),
        Some(last) => format!("{first} {} to {} {}", clock(&from), name(last.date()), clock(&last)),
        None => format!("{first} {}", clock(&from)),
    }
}

/// While the list is being made. Whatever a strange file does to it, the search looks again later, but not at each letter.
pub struct Looking(pub Arc<Inner>);

impl Drop for Looking {
    fn drop(&mut self) {
        let mut state = lock(&self.0.state);
        state.looking = false;
        if std::thread::panicking() {
            state.soon = Some(Arc::new(Soon { made: now_ms(), all: vec![] }));
        }
    }
}

impl Inner {
    pub fn search(self: &Arc<Self>, query: &Query) -> Vec<Item> {
        let text = query.text.trim();
        let word = text.split_whitespace().next().unwrap_or_default();
        // One or two letters fit too much, and a whole sentence is something else.
        let asks = (3..=100).contains(&text.chars().count()) && !matches!(word, "agenda" | "cal") && !text.contains("://");
        let mut state = lock(&self.state);
        state.asked = asks;
        if !asks {
            return vec![];
        }
        let now = now_ms();
        let (soon, looking) = (state.soon.clone(), state.looking);
        drop(state);
        if !looking && soon.as_ref().is_none_or(|s| now >= s.made + OLD || now < s.made) && self.sources.any() {
            self.look_soon();
        }
        soon.map_or(vec![], |s| s.find(text, now, &TimeZone::system()))
    }

    /// Make the list again, beside everything else.
    pub fn look_soon(self: &Arc<Self>) {
        if std::mem::replace(&mut lock(&self.state).looking, true) {
            return;
        }
        let me = self.clone();
        let look = move || {
            let looking = Looking(me.clone());
            let _hold = me.hold();
            let now = now_ms();
            let web: Vec<String> = me.sources.all().0.into_iter().filter(|s| s.host().is_some()).map(|s| s.id).collect();
            let mut next: HashMap<(u64, u64, u64), (Due, bool)> = HashMap::new();
            // Nobody has asked for a list here, so what is missing in it isn't told.
            me.shelf().between(now, now + DAYS * DAY, |calendar, file, event, when| {
                let key = (calendar.id, event.id, mark(file, event));
                if when.to * 1000 > now && next.get(&key).is_none_or(|n| when.from * 1000 < n.0.from) {
                    next.insert(key, (due(calendar, file, event, when), web.contains(&calendar.source)));
                }
            });
            let mut next: Vec<_> = next.into_iter().collect();
            next.sort_by(|a, b| (a.1.0.from, a.0).cmp(&(b.1.0.from, b.0)));
            let one = |(_, (due, web)): (_, (Due, bool))| One { texts: Texts::new(&due.title, [due.note.as_str()]), due, web };
            let soon = Soon { made: now, all: show::fair(next, MOST, |n| n.0.0).into_iter().map(one).collect() };
            let mut state = lock(&me.state);
            let changed = state.soon.as_ref().is_none_or(|old| !old.same(&soon));
            state.soon = Some(Arc::new(soon));
            let asked = state.asked && changed;
            drop(state);
            drop(looking);
            if let Some(engine) = me.engine().filter(|e| asked && e.visible()) {
                engine.search_again();
            }
        };
        if !thread(look) {
            lock(&self.state).looking = false;
        }
    }
}

impl Soon {
    fn same(&self, other: &Soon) -> bool {
        let key = |s: &Soon| {
            let mut all: Vec<_> = s.all.iter().map(|o| (o.due.id.clone(), o.due.title.clone(), o.due.note.clone(), o.due.to)).collect();
            all.sort();
            all
        };
        key(self) == key(other)
    }
}

/// For texts such as "from 3 hours ago".
pub fn ago(then: i64, now: i64) -> String {
    let minutes = ((now - then) / 60_000).max(0) as usize;
    let count = |n, what: &str| format!("{} ago", crate::shelf::count(n, what));
    match minutes {
        0 => "just now".into(),
        1..60 => count(minutes, "minute"),
        60..2880 => count(minutes / 60, "hour"),
        _ => count(minutes / 1440, "day"),
    }
}
