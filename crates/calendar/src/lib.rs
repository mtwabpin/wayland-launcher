//! Events from calendar files (.ics), only for reading: `agenda` with what is due in all parts of the launcher, and `cal` for a month.
//!
//! Nothing is read before somebody asks for it, and only a short list of what comes next stays in memory when the window is closed.
#![deny(clippy::print_stderr)] // Use `launcher_core::complain`.
mod budget;
mod commands;
mod details;
mod event;
mod ics;
mod page;
mod rule;
mod shelf;
mod show;
mod soon;
mod sources;
#[cfg(test)]
mod tests;
mod web;
mod words;
mod zone;

use jiff::tz::TimeZone;
use launcher_core::config::Config;
use launcher_core::{
    Action, Activation, After, Alarm, Call, CommandInfo, Due, DueKind, Engine, Event, Item, Output, PageEvent, Provider, Query, Secrets,
    complain, lock, paths,
};
use launcher_http::Http;
use serde_json::{Value, json};
use shelf::Shelf;
use soon::Soon;
use sources::{Source, Sources};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use web::Copy;

const ID: &str = "agenda";
/// More than this at once is no list any more.
const DUES: usize = 20_000;

pub struct Agenda(Arc<Inner>);

struct Inner {
    sources: Sources,
    http: Http,
    engine: OnceLock<Weak<Engine>>,
    days: AtomicU32,
    /// One reads, the others wait and get the same.
    shelf: Mutex<Option<Arc<Shelf>>>,
    /// How many work with it at the moment.
    holds: AtomicUsize,
    state: Mutex<State>,
    /// Changes an open page when an event is over.
    alarm: OnceLock<Alarm>,
}

#[derive(Default)]
struct State {
    soon: Option<Arc<Soon>>,
    /// The list is being made.
    looking: bool,
    /// The prompt has a word in it that an event could have.
    asked: bool,
    copies: BTreeMap<String, Copy>,
    /// Those who wait for calendars from the web. None: nobody is asking there.
    waiting: Option<Vec<Sender<()>>>,
    page: Option<page::Open>,
    /// Of the event that has a page of its own.
    links: Vec<String>,
    /// An address that waits for the user, because there is no keyring, and the number of the question. Gone when the window closes.
    pending: Option<(i64, url::Url)>,
    /// What the last answer to “what is due” had to leave out, for the user.
    missing: Vec<String>,
}

/// Which calendars from the web are asked for.
#[derive(PartialEq)]
enum Refresh {
    /// Those that are due, without a question to the user.
    Old,
    /// All, because the user says so.
    Now,
    /// This one, which is new.
    One(String),
}

impl Agenda {
    /// There is no `Default`: whoever forgets the keyring would send the addresses into a file.
    pub fn new(secrets: Arc<dyn Secrets>) -> Agenda {
        Agenda::with(paths::state().join("calendar"), secrets, Http::default())
    }

    fn with(folder: PathBuf, secrets: Arc<dyn Secrets>, http: Http) -> Agenda {
        Agenda(Arc::new(Inner {
            sources: Sources::new(folder, secrets),
            http,
            engine: OnceLock::new(),
            days: AtomicU32::new(3),
            shelf: Mutex::default(),
            holds: AtomicUsize::new(0),
            state: Mutex::default(),
            alarm: OnceLock::new(),
        }))
    }
}

/// A thread for something short. Without room for one there is nothing to be done.
fn thread(work: impl FnOnce() + Send + 'static) -> bool {
    let started = std::thread::Builder::new().name("calendar".into()).spawn(work);
    started.map_err(|e| complain(format!("there is no room for another thread: {e}"))).is_ok()
}

/// None after a crash: then only this one part is missing. The log of the launcher has the details.
fn safely<T>(work: impl FnOnce() -> T) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).ok()
}

/// The window is hidden then, and the log with it.
fn refused(engine: &Engine) {
    let text = "The keyring is still locked, or the answer was no. So nothing has changed".into();
    engine.send(Event::Notify { title: "Calendars".into(), text, buttons: vec![] });
}

fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// While there is one, the calendars stay in memory. After the last one they go, if the window is hidden: others ask for what is due too.
struct Hold<'a>(&'a Inner);

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        self.0.holds.fetch_sub(1, Ordering::Relaxed);
        self.0.tidy();
    }
}

/// While somebody asks the web. At the end, whatever has happened, those who wait go on.
struct Asking(Arc<Inner>);

impl Drop for Asking {
    fn drop(&mut self) {
        let _hold = self.0.hold();
        let waiting = lock(&self.0.state).waiting.take();
        self.0.changed();
        for waiting in waiting.into_iter().flatten() {
            let _ = waiting.send(());
        }
    }
}

impl Inner {
    fn hold(&self) -> Hold<'_> {
        self.holds.fetch_add(1, Ordering::Relaxed);
        Hold(self)
    }

    fn tidy(&self) {
        if self.holds.load(Ordering::Relaxed) == 0 && !self.engine().is_some_and(|e| e.visible()) {
            *lock(&self.shelf) = None;
        }
    }

    fn engine(&self) -> Option<Arc<Engine>> {
        self.engine.get()?.upgrade()
    }

    /// All calendars as they are on the disk now. What hasn't changed isn't read again.
    fn shelf(&self) -> Arc<Shelf> {
        let mut shelf = lock(&self.shelf);
        let (sources, _) = self.sources.all();
        let new = Arc::new(Shelf::load(&sources, &self.sources.folder, &TimeZone::system(), shelf.as_deref()));
        *shelf = Some(new.clone());
        new
    }

    /// Ask the web for newer calendars. `done` hears when it is over. False: there is nothing to wait for.
    fn refresh(self: &Arc<Self>, what: Refresh, done: Option<Sender<()>>) -> bool {
        let now = now_ms();
        let due = |s: &Source| match &what {
            Refresh::Now => true,
            Refresh::One(id) => s.id == *id,
            Refresh::Old => self.copy(&mut lock(&self.state), &s.id).old(now),
        };
        let all = self.sources.all().0.into_iter();
        let mut wanted: Vec<Source> = all.filter(|s| s.host().is_some() && due(s)).collect();
        // Nobody is asked for a password by something that runs by itself: whoever acts for the user calls `unlock` first.
        if wanted.iter().any(|s| self.sources.needs(s)) && !self.sources.look() {
            wanted.retain(|s| !self.sources.needs(s));
        }
        let mut state = lock(&self.state);
        if let Some(waiting) = &mut state.waiting {
            waiting.extend(done);
            return true;
        }
        if wanted.is_empty() {
            return false;
        }
        state.waiting = Some(done.into_iter().collect());
        drop(state);
        let me = self.clone();
        let started = thread(move || {
            let _asking = Asking(me.clone());
            if wanted.iter().any(|s| me.sources.needs(s)) {
                let _ = me.sources.unlock(); // `address` says what went wrong.
            }
            let ready: Vec<_> = wanted.into_iter().map(|s| (me.sources.address(&s), s)).collect();
            for few in ready.chunks(4) {
                let one = |(address, source): &(Result<launcher_core::Secret, String>, Source)| {
                    let host = source.host().unwrap_or_default();
                    let copy = match address {
                        Ok(address) => web::fetch(&me.http, &me.sources.folder, &source.id, host, address, now_ms()),
                        // Only shown, never kept: next time the user may let us in.
                        Err(why) => {
                            let mut copy = Copy::read(&me.sources.folder, &source.id);
                            copy.problem = format!("{host}: {why}");
                            copy
                        }
                    };
                    // It was taken away while the server was thinking about it.
                    let (all, problems) = me.sources.all();
                    // With a problem we may just not see it in the list.
                    if problems.is_empty() && !all.iter().any(|s| s.id == source.id) {
                        return web::forget(&me.sources.folder, &source.id);
                    }
                    lock(&me.state).copies.insert(source.id.clone(), copy);
                };
                let one = &one;
                std::thread::scope(|scope| {
                    for each in few {
                        // Without room for another thread one after the other.
                        if std::thread::Builder::new().spawn_scoped(scope, move || one(each)).is_err() {
                            one(each);
                        }
                    }
                });
            }
        });
        if !started {
            lock(&self.state).waiting = None;
        }
        started
    }

    /// Whether the keyring keeps us from asking for a calendar that is old.
    fn shut(&self) -> bool {
        let now = now_ms();
        let old = |s: &Source| self.copy(&mut lock(&self.state), &s.id).old(now);
        self.sources.closed().is_some() && self.sources.all().0.iter().any(|s| self.sources.needs(s) && old(s))
    }

    /// Get the addresses out of the keyring, with our window out of the way if it asks the user. The press is for what is shown then. None: they
    /// didn't unlock it, and have been told. Other problems stand beside the calendars afterwards.
    fn unlock(&self, engine: &Engine, press: u64) -> Option<u64> {
        if !self.sources.all().0.iter().any(|s| self.sources.needs(s)) {
            return Some(press);
        }
        let (_, press) = engine.with_keyring(&*self.sources.secrets, sources::OWNER, press, || self.sources.unlock());
        if press.is_none() {
            refused(engine);
        }
        press
    }

    fn copy(&self, state: &mut State, id: &str) -> Copy {
        state.copies.entry(id.into()).or_insert_with(|| Copy::read(&self.sources.folder, id)).clone()
    }

    /// There may be other events now: what shows them has to look again.
    fn changed(self: &Arc<Self>) {
        let mut state = lock(&self.state);
        let had = state.soon.take().is_some();
        let page = state.page.is_some();
        drop(state);
        if had {
            self.look_soon();
        }
        if page {
            self.update_page();
        }
    }

    /// The events between these two times, in milliseconds since 1970.
    fn events(&self, from: i64, to: i64) -> Vec<Due> {
        let mut out = vec![];
        let missing = self.shelf().between(from, to, |calendar, file, event, when| out.push(due(calendar, file, event, when)));
        lock(&self.state).missing = missing;
        out
    }
}

/// The same event is in many lists, so each says which one it is and when.
fn due(calendar: &shelf::Calendar, file: &shelf::File, event: &event::Event, when: event::When) -> Due {
    let [calendar_id, id, mark] = [calendar.id, event.id, shelf::mark(file, event)].map(|n| format!("{n:016x}"));
    Due {
        id: format!("{calendar_id}-{id}-{mark}@{}", when.from),
        title: if event.title.is_empty() { "Event without a title".into() } else { event.title.to_string() },
        kind: DueKind::Event,
        from: when.from * 1000,
        to: (when.to > when.from).then_some(when.to * 1000),
        whole_day: event.whole_day,
        note: event.place.to_string(),
        source: calendar.name.to_string(),
        provider: String::new(),
        action: Some(Action::Activate(json!({ "calendar": calendar_id, "event": id, "mark": mark, "at": when.from }))),
    }
}

impl Provider for Agenda {
    fn id(&self) -> &str {
        ID
    }

    fn start(&self, engine: Weak<Engine>) {
        let _ = self.0.engine.set(engine);
    }

    fn configure(&self, config: &Arc<Config>) {
        self.0.days.store(config.calendar.days, Ordering::Relaxed);
        if self.0.sources.configure(&config.calendar.sources) {
            lock(&self.0.state).soon = None;
        }
    }

    fn commands(&self) -> Vec<CommandInfo> {
        commands::infos()
    }

    fn search(&self, query: &Query) -> Vec<Item> {
        self.0.search(query)
    }

    /// What may have an address in it, which is as good as a key.
    fn private(&self, command: &str) -> bool {
        commands::private(command)
    }

    fn run(&self, call: &Call, out: &Output) -> Result<(), String> {
        let _hold = self.0.hold();
        self.0.run(call, out)
    }

    fn activate(&self, data: &Value, activation: &Activation) -> Result<After, String> {
        let _hold = self.0.hold();
        if let Some(number) = data["keep"].as_i64() {
            return self.0.keep(number, activation.press);
        }
        self.0.open_event(data, activation)
    }

    fn opened(&self) {
        self.0.opened();
    }

    fn closed(&self) {
        // The next time they are read again. Only what comes next stays.
        self.0.tidy();
        lock(&self.0.state).pending = None;
        if let Some(alarm) = self.0.alarm.get() {
            sources::told(alarm.set(None));
        }
    }

    fn due(&self, from: i64, to: i64) -> Vec<Due> {
        // Without a calendar not even a file is looked for.
        if !self.0.sources.any() {
            return vec![];
        }
        let _hold = self.0.hold();
        self.0.events(from, to)
    }

    /// Files and folders are in the settings, and those have their own part in the backup.
    fn save(&self, _: &Path) -> Result<Option<String>, String> {
        let hidden = self.0.sources.all().0.iter().filter(|s| s.host().is_some() && !s.settings).count();
        Ok((hidden > 0).then(|| {
            let what = shelf::count(hidden, "calendar");
            format!("The addresses of {what} from the web stay out, because whoever has them can read the calendar. Add them again with “agenda add”")
        }))
    }

    fn page_event(&self, page: u64, event: PageEvent, activation: &Activation) {
        self.0.page_event(page, event, activation);
    }
}

impl Inner {
    /// The window is about to show. Costs nothing but a look at the list in memory, unless an event is near.
    fn opened(self: &Arc<Self>) {
        let state = lock(&self.state);
        let (near, page) = (state.soon.as_ref().is_some_and(|s| s.near(now_ms())), state.page.is_some());
        drop(state);
        if near {
            self.refresh(Refresh::Old, None);
        }
        if page {
            self.update_page();
        }
    }
}
