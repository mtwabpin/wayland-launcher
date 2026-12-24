//! Where log entries are kept.
use crate::{Entry, EntryId};
use std::sync::Mutex;

pub trait Store: Send + Sync + 'static {
    /// Save an entry, or replace the one with the same id.
    fn save(&self, entry: &Entry);
    /// Up to `limit` entries older than `before` (all when None), newest first.
    fn load(&self, before: Option<EntryId>, limit: usize) -> Vec<Entry>;
    fn remove(&self, id: EntryId);
    fn clear(&self);
    /// Lines the user typed, newest first, without repeats.
    fn history(&self, limit: usize) -> Vec<String>;
}

/// Forgets everything at the end. For tests, and until the database is there.
#[derive(Default)]
pub struct Memory(Mutex<Vec<Entry>>);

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
    fn history(&self, limit: usize) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for e in self.0.lock().unwrap().iter().rev() {
            if out.len() == limit {
                break;
            }
            if e.source == crate::Source::User && !out.contains(&e.input) {
                out.push(e.input.clone());
            }
        }
        out
    }
}
