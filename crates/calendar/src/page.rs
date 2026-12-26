//! The page `agenda` with the next two weeks, and the page of one event.
use crate::shelf::Wanted;
use crate::show::{self, Day, Row as Entry};
use crate::soon::moment;
use crate::words::Days;
use crate::{ID, Inner, Refresh, details, lock, now_ms, sources};
use jiff::{ToSpan, ZonedDateTime};
use launcher_core::page::{Body, Button, Card, Row};
use launcher_core::{Activation, After, Alarm, Due, Event, Line, Page, PageEvent, Tone};
use serde_json::Value;
use std::sync::Arc;

/// The numbers of the pages.
const AGENDA: u64 = 1;
const EVENT: u64 = 2;
const DAYS: i64 = 14;
const UNLOCK: &str = "unlock";

/// The agenda while it is open.
#[derive(Default)]
pub struct Open {
    days: Vec<Day>,
    /// The event whose notes are shown: its card and row.
    chosen: Option<(String, String)>,
    links: Vec<String>,
}

fn card(id: &str, column: u8, title: &str, body: Body) -> Card {
    Card { id: id.into(), title: title.into(), column, body }
}

fn list(rows: Vec<Row>) -> Body {
    Body::List { rows, search: false, empty: String::new() }
}

/// What is known about one event, for a page.
struct About {
    lines: Vec<Line>,
    links: Vec<details::Link>,
}

impl About {
    fn rows(&self) -> Vec<Row> {
        let row = |(n, l): (usize, &details::Link)| Row {
            id: n.to_string(),
            title: if l.call { format!("Join the call at {}", l.host) } else { format!("Open {}", l.host) },
            subtitle: l.url.clone(),
            ..Row::default()
        };
        self.links.iter().enumerate().map(row).collect()
    }
    fn urls(&self) -> Vec<String> {
        self.links.iter().map(|l| l.url.clone()).collect()
    }
}

impl Inner {
    /// Enter on an event in the log or in the search, or on something that only we can show.
    pub fn open_event(self: &Arc<Self>, data: &Value, activation: &Activation) -> Result<After, String> {
        let engine = self.engine().ok_or("the launcher is about to end")?;
        let (title, about) = self.about_event(data);
        let mut state = lock(&self.state);
        state.links = about.urls();
        drop(state);
        let mut cards = vec![card("about", 0, "", Body::Text(about.lines.clone()))];
        if !about.links.is_empty() {
            cards.push(card("links", 0, "", list(about.rows())));
        }
        engine.page(ID, Page { id: EVENT, by: "Agenda".into(), title, columns: 1, cards, press: activation.press, ..Page::default() });
        Ok(After::Stay)
    }

    /// Its title and all that is known about it. `data` may come from an old log.
    fn about_event(&self, data: &Value) -> (String, About) {
        let zone = ZonedDateTime::now().time_zone().clone();
        let mut lines = vec![];
        let mut links = vec![];
        if let Some(known) = data.get("about") {
            let text = |name: &str| known[name].as_str().map(launcher_core::entry::clean).unwrap_or_default();
            let due = Due {
                id: String::new(),
                title: text("title"),
                kind: launcher_core::DueKind::Event,
                from: known["from"].as_i64().unwrap_or_default(),
                to: known["to"].as_i64(),
                whole_day: known["whole_day"].as_bool().unwrap_or_default(),
                note: text("note"),
                source: String::new(),
                provider: String::new(),
                action: None,
            };
            lines.push(Line::plain(&moment(&due, now_ms(), &zone)));
            if !due.note.is_empty() {
                lines.push(Line::plain(&due.note));
            }
            lines.push(Line::toned(&text("source"), Tone::Dim));
            return (due.title, About { lines, links });
        }
        let number = |name: &str| data[name].as_str().and_then(|n| u64::from_str_radix(n, 16).ok());
        let at = data["at"].as_i64().unwrap_or_default();
        let wanted = number("event").map(|event| Wanted { calendar: number("calendar"), event, at, mark: number("mark") });
        let shelf = self.shelf();
        let Some((calendar, file, event, when)) = wanted.and_then(|w| shelf.find(&w)) else {
            return ("Event".into(), About { lines: vec![Line::plain("This event isn't in your calendars any more")], links });
        };
        match when {
            Some(when) => lines.push(Line::plain(&moment(&crate::due(calendar, file, event, when), now_ms(), &zone))),
            None => lines.push(Line::toned("It isn't at this time any more", Tone::Warn)),
        }
        if !event.place.is_empty() {
            lines.push(Line::plain(&event.place));
        }
        lines.push(Line::toned(&calendar.name, Tone::Dim));
        if let Some(more) = details::read(&file.path, event.begins, event.id) {
            if !more.notes.is_empty() {
                lines.push(Line::plain(""));
                lines.extend(more.notes.lines().map(Line::plain));
            }
            links = more.links;
        }
        let title = if event.title.is_empty() { "Event without a title".into() } else { event.title.to_string() };
        (title, About { lines, links })
    }

    pub fn open_page(self: &Arc<Self>, activation: &Activation) -> Result<(), String> {
        lock(&self.state).page = Some(Open::default());
        self.show_page(activation.press)?;
        // What is newer comes into the open page.
        let closed = self.sources.closed();
        if !self.refresh(Refresh::Old, None) && self.sources.closed() != closed {
            self.update_page();
        }
        Ok(())
    }

    /// The page with what is true now. It keeps its focus and what was chosen.
    pub fn update_page(self: &Arc<Self>) {
        sources::told(self.show_page(0));
    }

    fn show_page(self: &Arc<Self>, press: u64) -> Result<(), String> {
        let _hold = self.hold();
        let engine = self.engine().ok_or("the launcher is about to end")?;
        let now = ZonedDateTime::now();
        let (zone, today) = (now.time_zone(), now.date());
        let range = Days { first: today, count: DAYS };
        // From the first of the month on, because the calendar beside the list shows all of it.
        let (from, last) = (today.first_of_month(), range.end().last_of_month());
        let all = engine.due(show::starts(from, zone), show::starts(last.saturating_add(1.day()), zone));
        let days = show::days(&all, range, &now);
        let calendars = self.calendars();

        let mut cards: Vec<Card> = days.iter().map(|d| day_card(d, &now, calendars)).collect();
        if days.is_empty() {
            cards.push(card("empty", 0, "", Body::Text(vec![Line::plain("Nothing in the next 14 days")])));
        }
        let notes = self.notes();
        if !notes.is_empty() {
            cards.push(card("notes", 0, "", Body::Text(notes)));
        }
        let start = show::week_start(&show::locale());
        let mut months = vec![from];
        if range.end().yesterday().is_ok_and(|end| end.month() != today.month()) {
            months.push(from.saturating_add(1.month()));
        }
        for first in months {
            let busy = show::busy(&all, zone, first, first.last_of_month());
            cards.push(card(&format!("month {first}"), 1, "", Body::Grid(show::month(first, today, &busy, start))));
        }

        let mut state = lock(&self.state);
        let Some(open) = &mut state.page else { return Ok(()) };
        // What was chosen may be over.
        let chosen = open.chosen.take().filter(|(day, id)| find(&days, day, id).is_some());
        (open.days, open.chosen) = (days, chosen.clone());
        let entry = chosen.and_then(|(day, id)| find(&open.days, &day, &id).cloned());
        drop(state);
        cards.extend(self.chosen_cards(entry.as_ref()));
        let unlock = Button { id: UNLOCK.into(), label: "Unlock the calendars".into(), tone: Tone::Accent };
        let buttons = self.shut().then_some(unlock).into_iter().collect();
        let title = "The next 14 days".into();
        let page = Page { id: AGENDA, by: "Agenda".into(), title, columns: 2, cards, buttons, press, ..Page::default() };
        engine.page(ID, page);
        self.wake_at(&all, &now);
        Ok(())
    }

    /// The two cards about the chosen event. They are always there, so that each can be replaced alone.
    fn chosen_cards(&self, entry: Option<&Entry>) -> [Card; 2] {
        let (title, about) = match entry {
            Some(entry) => match show::action(&entry.due) {
                launcher_core::Action::Activate(data) => self.about_event(&data),
                _ => (String::new(), About { lines: vec![], links: vec![] }),
            },
            None => {
                let hint = vec![Line::toned("Enter on an event shows its place and notes here", Tone::Dim)];
                (String::new(), About { lines: hint, links: vec![] })
            }
        };
        if let Some(open) = &mut lock(&self.state).page {
            open.links = about.urls();
        }
        [card("about", 1, &title, Body::Text(about.lines.clone())), card("links", 1, "", list(about.rows()))]
    }

    /// The next time that something ends, begins, or a day is over: then the page is another one. Only while it is on the screen.
    fn wake_at(self: &Arc<Self>, all: &[Due], now: &ZonedDateTime) {
        let moment = now.timestamp().as_millisecond();
        let midnight = show::starts(now.date().saturating_add(1.day()), now.time_zone());
        let next = all.iter().flat_map(|d| [Some(d.from), d.to]).flatten().filter(|t| *t > moment).min().unwrap_or(midnight).min(midnight);
        let engine = self.engine();
        let alarm = self.alarm.get_or_init(|| {
            let me = Arc::downgrade(self);
            Alarm::new("agenda", move || {
                if let Some(me) = me.upgrade() {
                    me.woken();
                }
            })
        });
        let seen = engine.is_some_and(|e| e.visible());
        sources::told(alarm.set(seen.then_some(next)));
    }

    fn woken(self: &Arc<Self>) {
        if self.engine().is_some_and(|e| e.visible()) && lock(&self.state).page.is_some() {
            self.update_page();
        }
    }

    pub fn page_event(self: &Arc<Self>, page: u64, event: PageEvent, activation: &Activation) {
        let Some(engine) = self.engine() else { return };
        let _hold = self.hold();
        let mut state = lock(&self.state);
        match event {
            PageEvent::Closed if page == AGENDA => {
                state.page = None;
                drop(state);
                if let Some(alarm) = self.alarm.get() {
                    sources::told(alarm.set(None));
                }
            }
            PageEvent::Closed => state.links = vec![],
            PageEvent::Button(id) if page == AGENDA && id == UNLOCK => {
                drop(state);
                if let Some(press) = self.unlock(&engine, activation.press) {
                    lock(&self.state).page.get_or_insert_default();
                    sources::told(self.show_page(press));
                    self.refresh(Refresh::Old, None);
                }
            }
            PageEvent::Row { card, row, .. } if card == "links" => {
                let links = if page == AGENDA { state.page.as_ref().map(|p| &p.links) } else { Some(&state.links) };
                let url = row.parse::<usize>().ok().and_then(|n| links?.get(n)).cloned();
                drop(state);
                if let Some(url) = url {
                    engine.send(Event::Open { url, activation: activation.clone() });
                }
            }
            PageEvent::Row { card, row, .. } if page == AGENDA => {
                let Some(open) = &mut state.page else { return };
                let Some(entry) = find(&open.days, &card, &row).cloned() else { return };
                if show::owner(&entry.due) == ID {
                    open.chosen = Some((card, row));
                    drop(state);
                    self.chosen_cards(Some(&entry)).into_iter().for_each(|c| engine.card(ID, AGENDA, c));
                } else {
                    // A reminder or a todo: whoever has it knows what to do.
                    drop(state);
                    let item = show::item(&entry, entry.due.title.clone(), String::new(), entry.due.id.clone());
                    engine.activate(&item, 0, activation.clone());
                }
            }
            _ => {}
        }
    }
}

fn find<'a>(days: &'a [Day], card: &str, row: &str) -> Option<&'a Entry> {
    days.iter().find(|d| d.date.to_string() == card)?.rows.iter().find(|r| key(r) == row)
}

/// Two parts may use the same id.
fn key(entry: &Entry) -> String {
    format!("{}/{}", entry.due.provider, entry.due.id)
}

fn day_card(day: &Day, now: &ZonedDateTime, calendars: usize) -> Card {
    let row = |entry: &Entry| Row {
        id: key(entry),
        title: entry.due.title.clone(),
        subtitle: show::about(entry, now, calendars),
        note: if entry.now { format!("Now {}", entry.when) } else { entry.when.clone() },
        ..Row::default()
    };
    card(&day.date.to_string(), 0, &day.title(now.date()), list(day.rows.iter().map(row).collect()))
}
