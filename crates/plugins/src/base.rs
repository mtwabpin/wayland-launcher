//! The plugins' own databases, as the launcher sees them: numbered pages. What is in them, and all SQL, is only ever read in the sandbox.
use crate::db::Step;
use crate::host::Host;
use crate::run::{Run, Stop};
use launcher_wire::pages::{self, News};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{BuildHasher, Hasher};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// So long a run waits until another one of the same plugin has stored what it changes.
const PATIENCE: Duration = Duration::from_secs(5);
/// After so many changes that came too late, because a launcher in another session was quicker each time, the other one has to wait for us.
const LOST: u32 = 3;
/// For so long at most, if we were killed meanwhile. Less than PATIENCE, so that the other one gets its change in and no error.
const ASKED: Duration = Duration::from_secs(2);
/// Bytes that one event may write.
const WRITTEN: usize = 64 << 20;

/// The plugins of which a run is changing the database. Only in this launcher. One in another session is noticed by the version, which costs nothing
/// as long as there is none. Only if it is always quicker, we ask for a turn in the database, see `Part::asked`.
pub struct Turns(Mutex<BTreeSet<String>>, Condvar, u32);
impl Default for Turns {
    fn default() -> Turns {
        Turns(Mutex::default(), Condvar::new(), std::hash::RandomState::new().build_hasher().finish() as u32)
    }
}
impl Turns {
    /// Which launcher this is, among those of all sessions.
    fn me(&self) -> u32 {
        self.2
    }
}

struct Turn(Arc<Host>, String);
impl Drop for Turn {
    fn drop(&mut self) {
        launcher_core::lock(&self.0.turns.0).remove(&self.1);
        self.0.turns.1.notify_all();
    }
}

/// What one event does with its database.
#[derive(Default)]
pub struct Part {
    turn: Option<Turn>,
    /// Parts of a change that isn't complete yet.
    pages: BTreeMap<u32, Box<[u8]>>,
    written: usize,
    /// Changes that came too late, one after the other.
    lost: u32,
    /// The launchers in other sessions wait for our next change.
    asked: Option<Asked>,
}

struct Asked(Arc<Host>, String);
impl Drop for Asked {
    fn drop(&mut self) {
        let _ = self.0.db.step(true, |db| db.end_turn(&self.1, self.0.turns.me())); // If this fails, they go on after some seconds.
    }
}

type Answer = Result<Vec<u8>, String>;

/// The outer error ends the run; the inner one goes to the plugin.
pub fn answer(run: &mut Run, body: &[u8]) -> Result<Answer, Stop> {
    let short = || Stop::Worker(crate::process::End::Protocol("a wrong message about the database"));
    let (what, rest) = body.split_first().ok_or_else(short)?;
    let number = |at: usize| rest.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().expect("four")));
    let version = || Some(number(0)? as u64 | (number(4)? as u64) << 32);
    match *what {
        pages::READ | pages::TURN => {
            let (version, after) = (version().ok_or_else(short)?, number(8).ok_or_else(short)?);
            if *what == pages::TURN && run.base.turn.is_none() {
                match turn(run)? {
                    Ok(turn) => run.base.turn = Some(turn),
                    Err(e) => return Ok(Err(e)),
                }
            }
            Ok(news(run, version, after))
        }
        pages::WRITE => Ok(take(run, rest).ok_or_else(short)?.map(|()| vec![])),
        pages::KEEP => {
            let (version, count) = (version().ok_or_else(short)?, number(8).filter(|n| *n <= pages::MOST).ok_or_else(short)?);
            if let Err(e) = take(run, &rest[12..]).ok_or_else(short)? {
                return Ok(Err(e));
            }
            let (pages, turn) = (std::mem::take(&mut run.base.pages), run.base.turn.take());
            if turn.is_none() || pages.keys().any(|n| *n > count) {
                return Err(short());
            }
            let kept = run.host.keep(&run.plugin, true, |db| db.keep_pages(&run.plugin.id, version, count, &pages));
            match kept {
                Ok(0) => run.base.lost += 1,
                _ => (run.base.lost, run.base.asked) = (0, None),
            }
            Ok(kept.map(|v| v.to_le_bytes().into()))
        }
        pages::LEAVE => {
            run.base.pages.clear();
            // After a change that came too late there is no turn any more, and the worker tries again.
            if run.base.turn.take().is_some() {
                (run.base.lost, run.base.asked) = (0, None);
            }
            Ok(Ok(vec![]))
        }
        _ => Err(short()),
    }
}

/// Wait until no other run changes this plugin's database. The inner error goes to the plugin, and comes before the run is out of time: that would
/// only say that the plugin is slow. (A search ends before that, without a word, as each one that is late.)
fn turn(run: &mut Run) -> Result<Result<Turn, String>, Stop> {
    let end = Instant::now() + PATIENCE.min(run.left().saturating_sub(Duration::from_millis(100)));
    let Some(turn) = turn_here(run, end)? else {
        return Ok(Err("another run of this plugin is changing the database. Try again".into()));
    };
    let (me, asks) = (run.host.turns.me(), run.base.lost >= LOST);
    let ours = |db: &Step| {
        let now = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_millis() as i64;
        db.our_turn(&run.plugin.id, me, asks, now, ASKED.as_millis() as i64)
    };
    // An error comes again with the change itself.
    while run.host.keep(&run.plugin, asks, ours) == Ok(false) {
        if run.wake.stopped() {
            return Err(Stop::Worker(crate::process::End::Stopped));
        }
        if Instant::now() >= end {
            return Ok(Err("this plugin is changing the database in another session. Try again".into()));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    if asks && run.base.asked.is_none() {
        run.base.asked = Some(Asked(run.host.clone(), run.plugin.id.clone()));
    }
    Ok(Ok(turn))
}
/// The same among the runs of this launcher.
fn turn_here(run: &Run, end: Instant) -> Result<Option<Turn>, Stop> {
    let (turns, id) = (&run.host.turns, &run.plugin.id);
    let mut taken = launcher_core::lock(&turns.0);
    while taken.contains(id) {
        if run.wake.stopped() {
            return Err(Stop::Worker(crate::process::End::Stopped));
        }
        if Instant::now() >= end {
            return Ok(None);
        }
        // Not longer, or stopping the run would wait.
        taken = turns.1.wait_timeout(taken, Duration::from_millis(20)).unwrap_or_else(|e| e.into_inner()).0;
    }
    taken.insert(id.clone());
    Ok(Some(Turn(run.host.clone(), id.clone())))
}

fn news(run: &Run, version: u64, after: u32) -> Answer {
    run.host.keep(&run.plugin, false, |db| {
        let (now, count) = db.base(&run.plugin.id)?;
        if now == version {
            return Ok(News::head(now, count, false));
        }
        let (rows, more) = db.pages(&run.plugin.id, version, after)?;
        let mut all = News::head(now, count, more);
        all.extend(rows);
        Ok(all)
    })
}

/// Keep these pages until the change is complete. None: they aren't pages.
fn take(run: &mut Run, rows: &[u8]) -> Option<Result<(), String>> {
    let (rows, base) = (pages::split(rows)?, &mut run.base);
    base.written += rows.len() * pages::SIZE;
    if base.written > WRITTEN {
        return Some(Err(format!("not allowed: more than {} MB written at a time", WRITTEN >> 20)));
    }
    base.pages.extend(rows.into_iter().map(|(n, page)| (n, page[..].into())));
    (base.pages.len() <= pages::CHANGED).then_some(Ok(()))
}
