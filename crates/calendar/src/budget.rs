//! What reading and asking may cost, and how several calendars share that: a strange one must not take the others away.
use crate::rule::Fuel;
use std::time::{Duration, Instant};

pub struct Budget {
    pub events: usize,
    /// Bytes of memory, about.
    pub memory: usize,
    pub fuel: Fuel,
    pub end: Instant,
}

impl Budget {
    pub fn left(&self) -> bool {
        self.events > 0 && self.memory > 0 && self.fuel.0 > 0 && !self.late()
    }
    pub fn late(&self) -> bool {
        Instant::now() >= self.end
    }
    /// False when that was too much.
    pub fn take(&mut self, memory: usize) -> bool {
        self.memory = self.memory.saturating_sub(memory);
        self.memory > 0
    }
}

/// Divides a budget among several that take their turns. A small part is kept for each of those that come later, and all the rest is for whoever
/// needs it: so one large calendar isn't cut because there are small ones too.
pub struct Shares<'a> {
    all: &'a mut Budget,
    later: usize,
    /// What is kept for one.
    events: usize,
    memory: usize,
    fuel: u64,
    time: Duration,
}

impl<'a> Shares<'a> {
    pub fn new(all: &'a mut Budget, among: usize) -> Shares<'a> {
        // Half of everything, divided by all.
        let parts = among.clamp(1, 1 << 20) * 2;
        let time = all.end.saturating_duration_since(Instant::now()) / parts as u32;
        Shares { later: among, events: all.events / parts, memory: all.memory / parts, fuel: all.fuel.0 / parts as u64, time, all }
    }

    /// The turn of the next one.
    pub fn next<T>(&mut self, work: impl FnOnce(&mut Budget) -> T) -> T {
        self.later = self.later.saturating_sub(1);
        let (all, later) = (&mut *self.all, self.later);
        let mut own = Budget {
            events: all.events.saturating_sub(self.events * later),
            memory: all.memory.saturating_sub(self.memory * later),
            fuel: Fuel(all.fuel.0.saturating_sub(self.fuel * later as u64)),
            end: all.end.checked_sub(self.time * later as u32).unwrap_or(all.end),
        };
        let before = (own.events, own.memory, own.fuel.0);
        let out = work(&mut own);
        all.events -= before.0.saturating_sub(own.events);
        all.memory -= before.1.saturating_sub(own.memory);
        all.fuel.0 -= before.2.saturating_sub(own.fuel.0);
        out
    }
}
