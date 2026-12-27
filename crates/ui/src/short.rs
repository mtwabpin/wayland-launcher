//! How much of the log is below an empty prompt: all of it, its last entry, or nothing. What the user runs shows its answer in any case, and the
//! Down key brings the whole log, until the window hides. After a window that hung, `folded.rs` comes first.
use crate::folded::ringing;
use crate::log::Log;
use crate::panel::Panel;
use gpui_kit::Context;
use launcher_core::{Entry, EntryId, Source, config::Shown};

#[derive(Default)]
pub enum Short {
    /// There is no window, so nobody has to keep anything up to date.
    #[default]
    Closed,
    /// All of it is there. Either the settings want that (`Shown::Whole`), or the user has asked for it in this window.
    Whole(Shown),
    Part(Box<Part>),
}

pub struct Part {
    shown: Shown,
    /// What is on the screen.
    own: Log,
    /// The newest entry when the window opened. None: the log hasn't been read yet.
    since: Option<EntryId>,
    /// What the user has run since.
    mine: Vec<EntryId>,
}

impl Short {
    /// For a window that opens. One that only moves goes on as before.
    pub fn begin(&mut self, shown: Shown, log: &Log) {
        if let Short::Closed = self {
            *self = Short::new(shown, log);
        }
    }

    fn new(shown: Shown, log: &Log) -> Short {
        if shown == Shown::Whole {
            return Short::Whole(shown);
        }
        let mut part = Part { shown, own: Log::new(vec![], false), since: newest(log, &[]), mine: vec![] };
        part.fill(log);
        Short::Part(Box::new(part))
    }

    /// The setting may be another one now. What the user is running while it changes is most likely the line that changes it, so that one is shown.
    pub fn change(&mut self, shown: Shown, log: &Log) -> bool {
        let before = match self {
            Short::Closed => return false,
            Short::Whole(before) => *before,
            Short::Part(part) => part.shown,
        };
        if before != shown {
            *self = Short::new(shown, log);
            let line = log.entries.first().filter(|e| e.source == Source::User && e.state == launcher_core::State::Running);
            if let (Short::Part(part), Some(line)) = (&mut *self, line) {
                part.since = Some(line.id - 1);
                part.entry(line);
            }
        }
        before != shown
    }

    /// False: all of it was there already.
    pub fn open(&mut self) -> bool {
        let Short::Part(part) = self else { return false };
        *self = Short::Whole(part.shown);
        true
    }

    pub fn log(&self) -> Option<&Log> {
        if let Short::Part(part) = self { Some(&part.own) } else { None }
    }
    pub fn log_mut(&mut self) -> Option<&mut Log> {
        if let Short::Part(part) = self { Some(&mut part.own) } else { None }
    }

    pub fn entry(&mut self, entry: &Entry) {
        if let Short::Part(part) = self {
            part.entry(entry);
        }
    }

    /// The first entries have been read from the disk, or one is gone. `log` knows that already.
    pub fn read(&mut self, log: &Log) {
        if let Short::Part(part) = self {
            part.since = part.since.or_else(|| newest(log, &part.mine));
            part.fill(log);
        }
    }
}

/// None: nobody knows yet.
fn newest(log: &Log, but: &[EntryId]) -> Option<EntryId> {
    let first = log.entries.iter().map(|e| e.id).find(|id| !but.contains(id));
    first.or((!log.more).then_some(0))
}

impl Part {
    /// Those of others that come meanwhile wait in the log.
    fn entry(&mut self, entry: &Entry) {
        let new = entry.id > self.since.unwrap_or(0) && entry.source == Source::User && !self.mine.contains(&entry.id);
        if new {
            self.mine.push(entry.id);
            if self.shown == Shown::Last {
                self.own.clear();
            }
        }
        // `clear` leaves what still runs, and that comes once more.
        let again = if self.shown == Shown::Last { self.mine.last() == Some(&entry.id) } else { self.mine.contains(&entry.id) };
        if new || again || self.own.find(entry.id).is_ok() {
            self.own.entry(entry.clone());
        }
    }

    /// The last entry, when there is none: `log only` and others leave none of their own, and then the one from before is the last again.
    fn fill(&mut self, log: &Log) {
        let fits = |e: &&Entry| self.since.is_some_and(|since| e.id <= since) || self.mine.contains(&e.id);
        if self.shown == Shown::Last
            && self.own.entries.is_empty()
            && let Some(last) = log.entries.iter().find(fits)
        {
            self.own.older(vec![last.clone()], false);
        }
    }
}

impl Panel {
    /// The whole log, as far as the user can have it. False: it was there already.
    pub fn show_all(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(own) = self.short.log().filter(|_| self.shortened()) {
            self.troubles.answered(&self.log, own);
        }
        let new = self.short.open();
        if new {
            self.log.fresh();
            self.watch_scrolling(&self.log.list, cx);
            cx.notify();
        }
        new
    }

    /// Whether the Down key brings the whole log.
    pub fn shortened(&self) -> bool {
        self.found().is_none() && !self.folded() && self.short.log().is_some()
    }

    /// What Ctrl+C stops: nothing that is out of sight, but for an alarm that rings.
    pub fn stops(&self) -> Option<EntryId> {
        match self.short.log() {
            Some(_) if !self.folded() => ringing(&self.log).or_else(|| self.listed().running()),
            _ => self.fold.running(&self.log),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, EntryId, Log, Short, Shown, Source}; // Not everything: the toolkit has a `test` of its own.
    use launcher_core::State;

    fn entry(id: EntryId, source: Source, state: State) -> Entry {
        Entry { id, at: 0, input: "x".into(), source, state, blocks: vec![] }
    }
    fn plugin(id: EntryId) -> Entry {
        entry(id, Source::Plugin { id: "rain".into(), why: String::new() }, State::Done)
    }
    fn ids(short: &Short) -> Vec<EntryId> {
        short.log().expect("only a part").entries.iter().map(|e| e.id).collect()
    }
    /// As the panel does it.
    fn comes(short: &mut Short, log: &mut Log, entry: Entry) -> Vec<EntryId> {
        short.entry(&entry);
        log.entry(entry);
        ids(short)
    }
    fn goes(short: &mut Short, log: &mut Log, id: EntryId) -> Vec<EntryId> {
        [&mut *log].into_iter().chain(short.log_mut()).for_each(|l| l.remove(id));
        short.read(log);
        ids(short)
    }

    #[test]
    fn the_last_entry_gives_way_only_to_the_user() {
        let mut log = Log::new(vec![plugin(5), entry(4, Source::User, State::Running)], false);
        let mut short = Short::default();
        short.entry(&entry(9, Source::User, State::Done)); // Without a window nothing is kept.
        short.begin(Shown::Last, &log);
        assert_eq!(ids(&short), [5], "whoever it is from");
        assert_eq!(comes(&mut short, &mut log, plugin(6)), [5]);
        assert_eq!(comes(&mut short, &mut log, entry(4, Source::User, State::Done)), [5], "one from before has ended");
        assert_eq!(comes(&mut short, &mut log, entry(7, Source::User, State::Running)), [7]);
        assert_eq!(comes(&mut short, &mut log, plugin(8)), [7]);
        assert_eq!(comes(&mut short, &mut log, entry(9, Source::User, State::Running)), [9]);
        assert_eq!(comes(&mut short, &mut log, entry(7, Source::User, State::Done)), [9]);
        short.begin(Shown::Last, &log); // The window has only moved.
        assert_eq!(ids(&short), [9]);
        // "log only plugins" and "clear" take their own entries away again.
        assert_eq!(goes(&mut short, &mut log, 9), [7], "6 and 8 have come meanwhile");
        assert_eq!(goes(&mut short, &mut log, 7), [5]);
        assert!(short.open() && !short.open() && short.log().is_none());
    }

    #[test]
    fn without_a_log_only_the_answers_are_there() {
        let mut log = Log::new(vec![entry(4, Source::User, State::Running)], false);
        let mut short = Short::default();
        short.begin(Shown::Off, &log);
        assert!(ids(&short).is_empty());
        assert_eq!(comes(&mut short, &mut log, entry(4, Source::User, State::Done)), [0; 0]);
        assert_eq!(comes(&mut short, &mut log, entry(5, Source::User, State::Running)), [5]);
        assert_eq!(comes(&mut short, &mut log, entry(6, Source::User, State::Running)), [6, 5]);
        // `clear` leaves what runs, and sends it once more.
        [&mut log].into_iter().chain(short.log_mut()).for_each(Log::clear);
        assert_eq!(comes(&mut short, &mut log, entry(6, Source::User, State::Running)), [6]);
        assert_eq!(comes(&mut short, &mut log, entry(5, Source::User, State::Running)), [6, 5]);
        assert_eq!(goes(&mut short, &mut log, 6), [5]);
    }

    #[test]
    fn the_log_may_come_from_the_disk_later() {
        let (mut log, mut short) = (Log::new(vec![], true), Short::default());
        short.begin(Shown::Last, &log);
        assert!(ids(&short).is_empty());
        log.older(vec![plugin(3), plugin(2)], false);
        short.read(&log);
        assert_eq!(ids(&short), [3]);
        assert_eq!(comes(&mut short, &mut log, plugin(4)), [3]);

        // The user was quicker.
        let (mut log, mut short) = (Log::new(vec![], true), Short::default());
        short.begin(Shown::Last, &log);
        assert_eq!(comes(&mut short, &mut log, entry(4, Source::User, State::Running)), [4]);
        log.older(vec![plugin(3)], false);
        short.read(&log);
        assert_eq!(ids(&short), [4]);
        assert_eq!(goes(&mut short, &mut log, 4), [3]);
    }

    #[test]
    fn a_change_of_the_setting_keeps_the_line_that_makes_it() {
        let log = Log::new(vec![entry(5, Source::User, State::Running), plugin(4)], false);
        let mut short = Short::default();
        assert!(!short.change(Shown::Off, &log), "no window");
        short.begin(Shown::Whole, &log);
        assert!(short.log().is_none() && short.change(Shown::Off, &log));
        assert_eq!(ids(&short), [5]);
        assert!(!short.change(Shown::Off, &log), "another setting");
        assert!(short.open() && !short.change(Shown::Off, &log) && short.log().is_none(), "the user has asked for all of it");
        let log = Log::new(vec![plugin(4)], false);
        assert!(short.change(Shown::Last, &log) && ids(&short) == [4]);
        assert!(short.change(Shown::Off, &log) && ids(&short).is_empty());
    }
}
