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

    /// The time of all together is over. Those who are quick needn't care.
    pub fn late(&self) -> bool {
        self.all.late()
    }

    /// The turn of the next one.
    pub fn next<T>(&mut self, work: impl FnOnce(&mut Budget) -> T) -> T {
        self.later = self.later.saturating_sub(1);
        let (all, later) = (&mut *self.all, self.later);
        let end = all.end.checked_sub(self.time * later as u32).unwrap_or(all.end);
        let mut own = Budget {
            events: all.events.saturating_sub(self.events * later),
            memory: all.memory.saturating_sub(self.memory * later),
            fuel: Fuel(all.fuel.0.saturating_sub(self.fuel * later as u64)),
            // Also when those before have taken longer than they should: time can't be given back.
            end: end.max(Instant::now() + self.time),
        };
        let before = (own.events, own.memory, own.fuel.0);
        let out = work(&mut own);
        all.events -= before.0.saturating_sub(own.events);
        all.memory -= before.1.saturating_sub(own.memory);
        all.fuel.0 -= before.2.saturating_sub(own.fuel.0);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn something_is_left_for_each() {
        let end = Instant::now() + Duration::from_secs(100);
        let mut all = Budget { events: 1000, memory: 1000, fuel: Fuel(1000), end };
        let mut shares = Shares::new(&mut all, 5);
        let mut given = vec![];
        for _ in 0..5 {
            shares.next(|own| {
                given.push((own.events, own.memory, own.fuel.0));
                (own.events, own.memory, own.fuel.0) = (0, 0, 0);
            });
        }
        // Whoever takes everything leaves a tenth for each of the others.
        assert_eq!(given.iter().map(|g| g.0).collect::<Vec<_>>(), [600, 100, 100, 100, 100]);
        assert!(given.iter().all(|g| g.0 == g.1 && g.0 as u64 == g.2));
        // The time is over because of the first one, and the second has its part all the same.
        let mut all = Budget { events: 1, memory: 1, fuel: Fuel(1), end: Instant::now() + Duration::from_millis(400) };
        let mut shares = Shares::new(&mut all, 2);
        shares.next(|_| std::thread::sleep(Duration::from_millis(450)));
        assert!(!shares.next(|own| own.late()));
        // One alone has all of it.
        let mut all = Budget { events: 1000, memory: 1000, fuel: Fuel(1000), end };
        Shares::new(&mut all, 1).next(|own| assert_eq!((own.events, own.end), (1000, end)));
    }
}
