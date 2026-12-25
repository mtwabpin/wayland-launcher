//! The plugins' own databases, as the launcher sees them: numbered pages. What is in them, and all SQL, is only ever read in the sandbox.
use crate::host::Host;
use crate::run::{Run, Stop};
use launcher_wire::pages::{self, News};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// So long a run waits until another one of the same plugin has stored what it changes.
const PATIENCE: Duration = Duration::from_secs(5);
/// Bytes that one event may write.
const WRITTEN: usize = 64 << 20;

/// The plugins of which a run is changing the database. Only in this launcher: the one in another session is noticed by the version.
#[derive(Default)]
pub struct Turns(Mutex<BTreeSet<String>>, Condvar);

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
                    Some(turn) => run.base.turn = Some(turn),
                    None => return Ok(Err("another run of this plugin is changing the database. Try again".into())),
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
            Ok(kept.map(|v| v.to_le_bytes().into()))
        }
        pages::LEAVE => {
            run.base.pages.clear();
            run.base.turn = None;
            Ok(Ok(vec![]))
        }
        _ => Err(short()),
    }
}

/// Wait until no other run changes this plugin's database.
fn turn(run: &Run) -> Result<Option<Turn>, Stop> {
    let (turns, id, end) = (&run.host.turns, &run.plugin.id, Instant::now() + PATIENCE.min(run.left()));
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
