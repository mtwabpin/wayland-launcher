//! Looking at what may never answer: a folder on another computer that is switched off, a disk that was pulled out, a program that hangs. The kernel can
//! hold a thread there for ever, and nothing ends it. So another thread looks, and whoever asked goes on after a while without the answer.
use crate::ask::{self, Question};
use crate::disks::{Mount, Mounts, Way};
use crate::world::World;
use launcher_core::{Output, lock};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// So long nothing may be heard from a folder on another computer, or of a kind that nobody knows.
const FAR: Duration = Duration::from_secs(5);
/// And from a disk of this computer. A large one that sleeps needs ten seconds to turn again.
const NEAR: Duration = Duration::from_secs(12);
/// For what a disk knows by heart, such as how full it is.
const QUICK: Duration = Duration::from_secs(3);
/// Threads for all commands together, and for one place.
const MOST: usize = 32;
const MOST_HERE: usize = 8;
/// The most folders of PATH that are looked through.
const FOLDERS: usize = 200;
const TICK: Duration = Duration::from_millis(50);

/// Why there is no answer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum No {
    Silent,
    /// The user doesn't want it any more.
    Stopped,
    /// Too many look at the same time.
    Busy,
}

/// What a thread that looks says about its way.
#[derive(Default)]
pub struct Pulse {
    beats: AtomicU64,
    left: AtomicBool,
    silent: AtomicBool,
    enough: AtomicBool,
    pub bytes: AtomicU64,
    pub files: AtomicU64,
}

impl Pulse {
    /// It goes on. False: it has to come to an end, because nobody waits for it any more, or because it took long enough.
    pub fn beat(&self) -> bool {
        self.beats.fetch_add(1, Relaxed);
        !self.left() && !self.enough.load(Relaxed)
    }
    /// Changes as long as it goes on.
    pub fn beats(&self) -> u64 {
        self.beats.load(Relaxed)
    }
    pub fn left(&self) -> bool {
        self.left.load(Relaxed)
    }
    #[cfg(test)]
    pub fn stop(&self) {
        self.enough.store(true, Relaxed);
    }
}

/// Every thread that looks at something now, also those that nobody waits for any more. There is one list for the whole launcher.
#[derive(Default)]
pub struct Looks(Mutex<Vec<(PathBuf, Arc<Pulse>)>>);

/// A thread in that list, until it ends in whatever way.
struct Place(Arc<Looks>, Arc<Pulse>);

impl Drop for Place {
    fn drop(&mut self) {
        lock(&self.0.0).retain(|(_, pulse)| !Arc::ptr_eq(pulse, &self.1));
    }
}

impl Looks {
    fn begin(self: &Arc<Self>, place: &Path) -> Result<Place, No> {
        let mut all = lock(&self.0);
        let here = || all.iter().filter(|(p, _)| p == place);
        // Somebody still waits for this one, so another thread would only wait beside it.
        if here().any(|(_, pulse)| pulse.silent.load(Relaxed)) {
            return Err(No::Silent);
        }
        if all.len() >= MOST || here().count() >= MOST_HERE {
            return Err(No::Busy);
        }
        let pulse = Arc::new(Pulse::default());
        all.push((place.into(), pulse.clone()));
        Ok(Place(self.clone(), pulse))
    }

    /// Does this on a thread of its own. `place` is what it could wait for, and `patience` how long nothing may be heard from it. `watch` is called
    /// about 20 times a second meanwhile.
    pub fn look<T: Send + 'static>(
        self: &Arc<Self>,
        place: &Path,
        patience: Duration,
        out: &Output,
        watch: &mut dyn FnMut(&Pulse),
        work: impl FnOnce(&Pulse) -> T + Send + 'static,
    ) -> Result<T, No> {
        let mine = self.begin(place)?;
        let pulse = mine.1.clone();
        let (send, receive) = sync_channel(1);
        let thread = move || {
            let answer = work(&mine.1);
            // First out of the list, so that whoever hears the answer can look again at once.
            drop(mine);
            let _ = send.send(answer);
        };
        // Without room for a thread the answer is the same as when it breaks: nobody sends anything.
        let _ = std::thread::Builder::new().name("look".into()).spawn(thread);
        let (mut heard, mut since) = (0, Instant::now());
        loop {
            match receive.recv_timeout(TICK) {
                Ok(answer) => return Ok(answer),
                Err(RecvTimeoutError::Disconnected) => return Err(No::Silent),
                Err(RecvTimeoutError::Timeout) => watch(&pulse),
            }
            let beats = pulse.beats();
            if beats != heard {
                (heard, since) = (beats, Instant::now());
            }
            let why = match () {
                () if out.stopped() => No::Stopped,
                () if since.elapsed() >= patience => No::Silent,
                () => continue,
            };
            pulse.silent.store(why == No::Silent, Relaxed);
            pulse.left.store(true, Relaxed);
            return Err(why);
        }
    }

    #[cfg(test)]
    pub fn at_work(&self) -> usize {
        lock(&self.0).len()
    }
}

/// How one command looks at things: what is mounted while it runs, and what didn't answer.
pub struct Look<'a> {
    pub world: &'a Arc<World>,
    pub mounts: Arc<Mounts>,
    pub out: &'a Output,
    silent: RefCell<Vec<String>>,
    /// What didn't answer is told without its place.
    kept: bool,
}

impl Look<'_> {
    /// For a command that is private, see `System::private`: it names the places that didn't answer.
    pub fn new<'a>(world: &'a Arc<World>, out: &'a Output) -> Look<'a> {
        Look { world, mounts: Arc::new(Mounts::read(world)), out, silent: RefCell::default(), kept: false }
    }
    /// For a command that stays in the log on the disk. Where something is mounted can have the name of a person or of a computer in it.
    pub fn kept<'a>(world: &'a Arc<World>, out: &'a Output) -> Look<'a> {
        Look { kept: true, ..Look::new(world, out) }
    }

    /// At something in the file system: `path` as it is written, without links in it that lead somewhere else, see `real`.
    pub fn watched<T: Send + 'static>(
        &self,
        path: &Path,
        watch: &mut dyn FnMut(&Pulse),
        work: impl FnOnce(&Pulse) -> T + Send + 'static,
    ) -> Result<T, No> {
        let patience = if self.mounts.of(path).is_some_and(Mount::slow) { FAR } else { NEAR };
        self.world.looks.look(self.mounts.place(path), self.world.patience.min(patience), self.out, watch, work)
    }

    /// The same without the reason. What didn't answer is told at the end.
    pub fn at<T: Send + 'static>(&self, path: &Path, work: impl FnOnce(&Pulse) -> T + Send + 'static) -> Option<T> {
        self.known(self.watched(path, &mut |_| {}, work), || self.name(path))
    }
    fn name(&self, path: &Path) -> String {
        if self.kept { "a folder".into() } else { self.world.short(self.mounts.place(path)) }
    }

    /// The same for a question to which a disk has the answer ready.
    pub fn quick<T: Send + 'static>(&self, path: &Path, work: impl FnOnce(&Pulse) -> T + Send + 'static) -> Option<T> {
        let answer = self.world.looks.look(self.mounts.place(path), self.world.patience.min(QUICK), self.out, &mut |_| {}, work);
        self.known(answer, || self.name(path))
    }

    /// The same, and after `most` it has to come to an end with what it has by then.
    pub fn briefly<T: Send + 'static>(&self, path: &Path, most: Duration, work: impl FnOnce(&Pulse) -> T + Send + 'static) -> Option<T> {
        let start = Instant::now();
        let mut watch = |pulse: &Pulse| pulse.enough.store(start.elapsed() > most, Relaxed);
        self.known(self.watched(path, &mut watch, work), || self.name(path))
    }

    /// Where a path leads through all its links. It isn't asked whether anything is there.
    pub fn real(&self, path: &Path) -> Option<PathBuf> {
        let mut way = Way::new(path);
        // Each mount on the way is asked for itself. If one of them hangs, it is that one, and nobody takes it for the one where the path began.
        while let Some(place) = self.mounts.follow(&mut way, &|_| false, &Pulse::default()) {
            let (mounts, here) = (self.mounts.clone(), place.clone());
            way = self.at(&place, move |pulse| {
                mounts.follow(&mut way, &|p| p == here, pulse);
                way
            })?;
        }
        Some(way.end())
    }

    /// The file that starts when an app runs this program. Err: it isn't found, but a folder where it could be doesn't answer. Each folder is asked for
    /// itself, so that one of them holds up nobody.
    pub fn program(&self, name: &str) -> Result<Option<PathBuf>, ()> {
        let places = match Path::new(name) {
            whole if whole.is_absolute() => vec![whole.into()],
            _ if name.is_empty() || name.contains('/') => vec![],
            _ => self.world.ask.folders().into_iter().take(FOLDERS).map(|folder| folder.join(name)).collect(),
        };
        let mut nobody_knows = false;
        for place in places {
            match self.real(&place).and_then(|real| self.at(&real.clone(), move |_| ask::runs(&real))) {
                Some(true) => return Ok(Some(place)),
                Some(false) => {}
                None => nobody_knows = true,
            }
        }
        if nobody_knows { Err(()) } else { Ok(None) }
    }

    /// Asks a program, see `ask.rs`.
    pub fn ask(&self, question: Question) -> Option<String> {
        let name = question.program;
        self.known(ask::ask(self.world, question, self.out), || name.into()).flatten()
    }

    fn known<T>(&self, answer: Result<T, No>, name: impl FnOnce() -> String) -> Option<T> {
        if matches!(answer, Err(No::Silent | No::Busy)) {
            let (name, mut silent) = (name(), self.silent.borrow_mut());
            if !silent.contains(&name) {
                silent.push(name);
            }
        }
        answer.ok()
    }

    /// Says what is missing. Without this line it would seem that there is nothing.
    pub fn end(&self) {
        let silent = self.silent.borrow();
        if !silent.is_empty() && !self.out.stopped() {
            self.out.dim(&format!("Didn’t answer in time, so something is missing here: {}", silent.join(", ")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::output;
    use std::sync::mpsc::{Sender, channel};

    const SHORT: Duration = Duration::from_millis(100);

    /// Looks that wait until the sender is gone, as at a computer that is switched off.
    fn hang(looks: &Arc<Looks>, place: &str, patience: Duration) -> (Result<(), No>, Sender<()>) {
        let (send, wait) = channel::<()>();
        (looks.look(Path::new(place), patience, &output(), &mut |_| {}, move |_| wait.recv().unwrap_or_default()), send)
    }

    fn until(done: impl Fn() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn what_never_answers_holds_up_nobody_and_is_asked_once() {
        let looks = Arc::new(Looks::default());
        let other = |place: &str| looks.look(Path::new(place), Duration::from_secs(20), &output(), &mut |_| {}, |_| 7);
        let (answer, away) = hang(&looks, "/nas", SHORT);
        assert_eq!((answer, looks.at_work()), (Err(No::Silent), 1));
        // Asked again, nobody waits and there is no new thread.
        for _ in 0..1000 {
            assert_eq!(other("/nas"), Err(No::Silent));
        }
        assert_eq!((other("/"), looks.at_work()), (Ok(7), 1));
        // The computer is there again.
        drop(away);
        until(|| looks.at_work() == 0);
        assert_eq!(other("/nas"), Ok(7));
    }

    #[test]
    fn there_is_an_end_to_threads() {
        let looks = Arc::new(Looks::default());
        let asked = |n: usize| -> Vec<_> {
            let ask = |i: usize| {
                let looks = looks.clone();
                std::thread::spawn(move || hang(&looks, if i < 20 { "/nas" } else { ["/a", "/b", "/c", "/d", "/e"][i % 5] }, SHORT))
            };
            let all: Vec<_> = (0..n).map(ask).collect();
            all.into_iter().map(|t| t.join().unwrap()).collect()
        };
        let all = asked(100);
        assert!(all.iter().all(|(answer, _)| answer.is_err()));
        let at_work = looks.at_work();
        assert!((MOST_HERE..=MOST).contains(&at_work), "{at_work}");
        drop(all);
        until(|| looks.at_work() == 0);
    }

    #[test]
    fn slow_isnt_silent_and_a_panic_is_the_end() {
        let looks = Arc::new(Looks::default());
        let mut seen = 0;
        let slow = |pulse: &Pulse| {
            for n in 1..=40 {
                std::thread::sleep(Duration::from_millis(10));
                pulse.files.store(n, Relaxed);
                assert!(pulse.beat());
            }
            "done"
        };
        let answer = looks.look(Path::new("/"), Duration::from_millis(300), &output(), &mut |p| seen = p.files.load(Relaxed), slow);
        assert!(answer == Ok("done") && seen > 0);
        let broken = looks.look(Path::new("/"), Duration::from_secs(20), &output(), &mut |_| {}, |_| panic!("on purpose"));
        assert_eq!(broken, Err::<(), _>(No::Silent));
        assert_eq!(looks.at_work(), 0);
    }

    #[test]
    fn whoever_is_left_hears_of_it() {
        let looks = Arc::new(Looks::default());
        let (send, ended) = channel();
        let work = move |pulse: &Pulse| {
            // Says nothing for a while, and then goes on.
            while !pulse.left() {
                std::thread::sleep(Duration::from_millis(1));
            }
            send.send(pulse.beat()).unwrap();
        };
        assert_eq!(looks.look(Path::new("/x"), SHORT, &output(), &mut |_| {}, work), Err(No::Silent));
        assert_eq!(ended.recv_timeout(Duration::from_secs(20)), Ok(false));
    }
}
