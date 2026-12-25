//! Where log entries are kept.
use crate::{Entry, EntryId};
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
    fn remove(&self, id: EntryId);
    fn clear(&self);
    /// Remember a line the user ran, for `history`.
    fn typed(&self, line: &str);
    /// Lines the user typed, newest first, without repeats.
    fn history(&self, limit: usize) -> Vec<String>;
    /// Take a line out of the history, or all of them.
    fn forget(&self, line: Option<&str>);
    /// Wait until everything is saved.
    fn flush(&self) {}
    /// Called by the engine: `tell` puts a message into the log when something can't be saved.
    fn on_problem(&self, _tell: Box<dyn Fn(String) + Send>) {}
}

/// Forgets everything at the end. For tests, examples, and the window with `--sample`.
#[derive(Default)]
pub struct Memory(Mutex<Vec<Entry>>, Mutex<Vec<String>>);

impl Store for Memory {
    fn save(&self, entry: &Entry) {
        let mut all = self.0.lock().unwrap();
        match all.iter_mut().rev().find(|e| e.id == entry.id) {
            Some(old) => *old = entry.clone(),
            None => all.push(entry.clone()),
        }
    }
    fn load(&self, before: Option<EntryId>, limit: usize) -> Vec<Entry> {
        let all = self.0.lock().unwrap();
        all.iter().rev().filter(|e| before.is_none_or(|b| e.id < b)).take(limit).cloned().collect()
    }
    fn remove(&self, id: EntryId) {
        self.0.lock().unwrap().retain(|e| e.id != id);
    }
    fn clear(&self) {
        self.0.lock().unwrap().clear();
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
