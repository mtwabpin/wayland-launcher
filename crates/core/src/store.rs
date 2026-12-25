//! Where log entries are kept.
use crate::find::{Filter, Hits, Search};
use crate::{Entry, EntryId, Source};
use std::collections::BTreeMap;
use std::sync::Mutex;

pub trait Store: Send + Sync + 'static {
    /// Save an entry, or replace the one with the same id.
    fn save(&self, entry: &Entry);
    /// Up to `limit` entries older than `before` (all when None), newest first.
    fn load(&self, before: Option<EntryId>, limit: usize) -> Vec<Entry>;
    /// The highest number of all entries, or 0. It counts those that `load` leaves out because they can't be read, or a new entry would get
    /// the number of one of them and take its place.
    fn last_id(&self) -> EntryId {
        self.load(None, 1).first().map_or(0, |e| e.id)
    }
    /// Entries that fit, newest first, of those older than `before`, with those from `hold`. Only one step of a search, so that nobody else has
    /// to wait for long: it may find nothing yet, and `Hits::next` says where to go on. `limit` is at least 1.
    fn find(&self, filter: &Filter, before: Option<EntryId>, limit: usize) -> Hits {
        let (mut entries, mut search) = (self.load(before, limit), Search::new(filter));
        let next = entries.last().filter(|_| entries.len() >= limit).map(|e| e.id);
        entries.retain(|e| search.fits(e));
        Hits { entries, next }
    }
    /// Remember an entry that must never reach the disk, or replace the one with the same id. Only `find` returns it. `remove` and `clear` count
    /// for it too, and when there are many, the oldest ones go.
    fn hold(&self, _entry: &Entry) {}
    /// The plugins and apps that have written entries, each once and without `why`. Some of the entries may be gone by now.
    fn sources(&self) -> Vec<Source> {
        vec![]
    }
    fn remove(&self, id: EntryId);
    fn clear(&self);
    /// Remember a line the user ran, for `history`.
    fn typed(&self, line: &str);
    /// Lines the user typed, newest first, without repeats.
    fn history(&self, limit: usize) -> Vec<String>;
    /// Take a line out of the history, or all of them.
    fn forget(&self, line: Option<&str>);
    /// A backup has taken the place of all entries, so nothing counts any more that was remembered about them.
    fn restored(&self) {}
    /// Wait until everything is saved.
    fn flush(&self) {}
    /// Called by the engine: `tell` puts a message into the log when something can't be saved.
    fn on_problem(&self, _tell: Box<dyn Fn(String) + Send>) {}
}

/// Private entries, see `Store::hold`.
#[derive(Default)]
pub(crate) struct Held {
    all: BTreeMap<EntryId, Kept>,
    size: usize,
}

/// The blocks as they would be saved: `Search::maybe` looks at them like this, and long output needs a fifth of the memory or less. A notification
/// needs as much as before.
struct Kept {
    /// Without its blocks.
    entry: Entry,
    blocks: Box<str>,
}

impl Kept {
    fn size(&self) -> usize {
        size_of::<Kept>() + self.entry.input.len() + self.blocks.len()
    }
}

/// The most that is held, in entries and in bytes. 1000 usual notifications take 0.7 MB.
const HELD: (usize, usize) = (1000, 2 << 20);

impl Held {
    pub fn put(&mut self, entry: &Entry) {
        self.remove(entry.id);
        let kept = Kept {
            entry: Entry { source: entry.source.clone(), input: entry.input.clone(), blocks: vec![], state: entry.state.clone(), ..*entry },
            blocks: crate::database::blocks(entry).into(),
        };
        if [&kept.entry.input, &*kept.blocks].into_iter().any(crate::secrets::holds_key) {
            return; // It is on the screen until the window forgets it, and nobody finds it again.
        }
        self.size += kept.size();
        self.all.insert(entry.id, kept);
        while self.all.len() > HELD.0 || self.size > HELD.1 {
            let Some((_, oldest)) = self.all.pop_first() else { return };
            self.size -= oldest.size();
        }
    }
    pub fn remove(&mut self, id: EntryId) {
        self.size -= self.all.remove(&id).map_or(0, |kept| kept.size());
    }
    pub fn clear(&mut self) {
        *self = Held::default();
    }
    pub fn sources(&self) -> impl Iterator<Item = &Source> {
        self.all.values().map(|kept| &kept.entry.source)
    }
    /// Add what fits to what a search has found elsewhere.
    pub fn find(&self, found: &mut Hits, filter: &Filter, before: Option<EntryId>) {
        let mut search = Search::new(filter);
        for Kept { entry, blocks } in self.all.values() {
            if search.day(entry.at)
                && search.by(&entry.source, &entry.input)
                && search.maybe(&entry.source, &entry.input, blocks)
                && let Ok(blocks) = serde_json::from_str(blocks)
            {
                found.put(&mut search, before, &Entry { blocks, ..entry.clone() });
            }
        }
    }
}

/// A plugin or an app as `Store::sources` returns it. The user and timers have no name.
pub(crate) fn named(source: &Source) -> Option<Source> {
    match source {
        Source::User | Source::Timer => None,
        Source::Plugin { id, .. } => Some(Source::Plugin { id: id.clone(), why: String::new() }),
        Source::App { .. } => Some(source.clone()),
    }
}

/// Forgets everything at the end. For tests, examples, and the window with `--sample`.
#[derive(Default)]
pub struct Memory(Mutex<Vec<Entry>>, Mutex<Vec<String>>, Mutex<Held>);

impl Store for Memory {
    fn save(&self, entry: &Entry) {
        let mut all = self.0.lock().unwrap();
        match all.iter_mut().rev().find(|e| e.id == entry.id) {
            Some(old) => *old = entry.clone(),
            None => {
                // Two threads can begin an entry at the same moment, and the later one comes first.
                let at = all.partition_point(|e| e.id < entry.id);
                all.insert(at, entry.clone());
            }
        }
    }
    fn load(&self, before: Option<EntryId>, limit: usize) -> Vec<Entry> {
        let all = self.0.lock().unwrap();
        all.iter().rev().filter(|e| before.is_none_or(|b| e.id < b)).take(limit).cloned().collect()
    }
    fn find(&self, filter: &Filter, before: Option<EntryId>, limit: usize) -> Hits {
        let (mut found, mut search) = (Hits::default(), Search::new(filter));
        self.0.lock().unwrap().iter().for_each(|entry| found.put(&mut search, before, entry));
        self.2.lock().unwrap().find(&mut found, filter, before);
        found.cut(limit);
        found
    }
    fn hold(&self, entry: &Entry) {
        self.2.lock().unwrap().put(entry);
    }
    fn sources(&self) -> Vec<Source> {
        let (all, held, mut out) = (self.0.lock().unwrap(), self.2.lock().unwrap(), vec![]);
        for source in all.iter().map(|e| &e.source).chain(held.sources()).filter_map(named) {
            if !out.contains(&source) {
                out.push(source);
            }
        }
        out
    }
    fn remove(&self, id: EntryId) {
        self.0.lock().unwrap().retain(|e| e.id != id);
        self.2.lock().unwrap().remove(id);
    }
    fn clear(&self) {
        self.0.lock().unwrap().clear();
        self.2.lock().unwrap().clear();
    }
    fn typed(&self, line: &str) {
        let mut lines = self.1.lock().unwrap();
        lines.retain(|l| l != line);
        lines.push(line.into());
    }
    fn forget(&self, line: Option<&str>) {
        self.1.lock().unwrap().retain(|l| line.is_some_and(|line| l != line));
    }
    fn history(&self, limit: usize) -> Vec<String> {
        self.1.lock().unwrap().iter().rev().take(limit).cloned().collect()
    }
}
