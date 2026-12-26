//! How many workers may run at the same time, all plugins together. A worker gets a fixed amount of memory at most, so this limits the
//! memory too. The three kinds have places of their own: timers that hang can't keep the user from running a command.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

#[derive(Clone, Copy)]
pub enum For {
    /// Commands, and pages that are open.
    User,
    /// Searches, and the workers that wait for the next one.
    Search,
    /// Timers and events.
    Later,
}

impl For {
    pub const fn places(self) -> usize {
        match self {
            For::User => 6,
            For::Search | For::Later => 4,
        }
    }
}

#[derive(Default)]
pub struct Places {
    used: Mutex<[usize; 3]>,
    freed: Condvar,
    /// So many runs in the background could start, if one that only waits made room.
    wanted: AtomicUsize,
}

/// Belongs to one worker, and is free again when it is dropped.
pub struct Place(Arc<Places>, For);

impl Places {
    pub fn take(self: &Arc<Self>, what: For) -> Option<Place> {
        let mut used = self.used.lock().unwrap();
        let used = &mut used[what as usize];
        (*used < what.places()).then(|| {
            *used += 1;
            Place(self.clone(), what)
        })
    }
    #[cfg(feature = "testing")]
    pub fn used(&self, what: For) -> usize {
        self.used.lock().unwrap()[what as usize]
    }
    pub fn want(&self, runs: usize) {
        self.wanted.store(runs, Ordering::Relaxed);
    }
    /// Should one that waits make room for another? Each that is wanted asks one of them.
    pub fn give_way(&self) -> bool {
        self.wanted.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_ok()
    }
    /// Until one is free, or a few milliseconds.
    pub fn wait(&self) {
        let used = self.used.lock().unwrap();
        drop(self.freed.wait_timeout(used, Duration::from_millis(10)));
    }
}

impl Place {
    pub fn is_later(&self) -> bool {
        matches!(self.1, For::Later)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.0.used.lock().unwrap()[self.1 as usize] -= 1;
        self.0.freed.notify_all();
    }
}
