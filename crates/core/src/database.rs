//! The log on disk, in SQLite. One thread does the work. Others wait for it only to read old entries, and at the end until all is saved.
//! A damaged file is put aside under another name, and a new log begins empty: what was saved before is only in that other file.
//! What can't be written, because the disk is full for example, waits in memory and is tried again.
use crate::{Block, Entry, EntryId, State, Store};
use rusqlite::{Connection, ErrorCode, OptionalExtension, params};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

const FILE: &str = "log.db";
/// One step for each version of the file, never changed once released. `user_version` counts how many were done.
const STEPS: [&str; 1] = ["
    CREATE TABLE entry (
        id INTEGER PRIMARY KEY, at INTEGER NOT NULL, input TEXT NOT NULL, source TEXT NOT NULL, state TEXT NOT NULL,
        blocks TEXT NOT NULL, size INTEGER NOT NULL);
    CREATE INDEX entry_at ON entry (at);
    CREATE TABLE typed (n INTEGER PRIMARY KEY AUTOINCREMENT, line TEXT NOT NULL UNIQUE);
"];

/// What is kept: the entries of so many days, of these only the newest up to so many bytes, and the last so many lines that were typed.
#[derive(Clone, Copy)]
struct Limits {
    days: i64,
    bytes: i64,
    lines: i64,
}
const LIMITS: Limits = Limits { days: 180, bytes: 100 << 20, lines: 10_000 };
/// Of a single entry that is larger than this, only the end is kept.
const MAX_ENTRY: usize = 1 << 20;
/// Old entries are removed after this long without work, or while there is always work, after `LONGEST`.
const IDLE: Duration = Duration::from_secs(20);
const LONGEST: Duration = Duration::from_secs(3600);
/// When something couldn't be written, try again after this long. Not more than `WAITING` changes are kept until then.
const AGAIN: Duration = Duration::from_secs(10);
const WAITING: usize = 1000;

pub struct Database {
    ops: Mutex<Option<Sender<Op>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
    /// The highest number that an entry has, in the file or saved since.
    last: AtomicI64,
}

enum Op {
    Save(Entry),
    Typed(String),
    /// None: all of them.
    Forget(Option<String>),
    Remove(EntryId),
    Clear,
    Load(Option<EntryId>, usize, Sender<Vec<Entry>>),
    History(usize, Sender<Vec<String>>),
    Flush(Sender<()>),
    OnProblem(Box<dyn Fn(String) + Send>),
    #[cfg(test)]
    With(Box<dyn FnOnce(&Connection) + Send>),
}

impl Database {
    /// Open the log in this folder. It always works: when the file can't be used, the log is empty, and the text says why. A damaged file
    /// is kept under another name.
    pub fn open(folder: &Path) -> (Database, Option<String>) {
        Database::with(folder, LIMITS)
    }

    fn with(folder: &Path, limits: Limits) -> (Database, Option<String>) {
        let (work, last, problem) = Work::new(folder, limits);
        let (ops, inbox) = channel();
        let thread = std::thread::Builder::new().name("log".into()).spawn(move || work.run(&inbox)).expect("a thread");
        (Database { ops: Mutex::new(Some(ops)), thread: Mutex::new(Some(thread)), last: AtomicI64::new(last) }, problem)
    }

    fn send(&self, op: Op) {
        if let Some(ops) = &*self.ops.lock().unwrap() {
            let _ = ops.send(op);
        }
    }
    /// The answer, or nothing when the disk hangs.
    fn ask<T: Default>(&self, op: impl FnOnce(Sender<T>) -> Op, limit: Duration) -> T {
        let (answer, wait) = channel();
        self.send(op(answer));
        wait.recv_timeout(limit).unwrap_or_default()
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        self.ops.lock().unwrap().take();
        if let Some(t) = self.thread.lock().unwrap().take() {
            let _ = t.join();
        }
    }
}

impl Store for Database {
    fn save(&self, entry: &Entry) {
        self.last.fetch_max(entry.id, Ordering::Relaxed);
        self.send(Op::Save(entry.clone()));
    }
    fn load(&self, before: Option<EntryId>, limit: usize) -> Vec<Entry> {
        self.ask(|answer| Op::Load(before, limit, answer), Duration::from_secs(5))
    }
    fn last_id(&self) -> EntryId {
        self.last.load(Ordering::Relaxed)
    }
    fn remove(&self, id: EntryId) {
        self.send(Op::Remove(id));
    }
    fn clear(&self) {
        self.send(Op::Clear);
    }
    fn typed(&self, line: &str) {
        self.send(Op::Typed(line.into()));
    }
    fn forget(&self, line: Option<&str>) {
        self.send(Op::Forget(line.map(String::from)));
    }
    fn history(&self, limit: usize) -> Vec<String> {
        self.ask(|answer| Op::History(limit, answer), Duration::from_secs(5))
    }
    fn flush(&self) {
        self.ask(Op::Flush, Duration::from_secs(2))
    }
    fn on_problem(&self, tell: Box<dyn Fn(String) + Send>) {
        self.send(Op::OnProblem(tell));
    }
}

struct Work {
    folder: PathBuf,
    limits: Limits,
    /// None: only in memory.
    lock: Option<File>,
    db: Connection,
    replaced: usize,
    /// Changes that couldn't be written yet, oldest first, and when that was tried last.
    waiting: Vec<Op>,
    tried: Instant,
    tell: Option<Box<dyn Fn(String) + Send>>,
    /// When the user was last told that nothing can be saved.
    told: Option<Instant>,
}

#[derive(Debug)]
enum Problem {
    /// The file is no database, or a damaged one.
    Damaged(String),
    Other(String),
}
use Problem::*;

impl From<rusqlite::Error> for Problem {
    fn from(e: rusqlite::Error) -> Problem {
        match e.sqlite_error_code() {
            Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => Damaged(e.to_string()),
            _ => Other(e.to_string()),
        }
    }
}
impl From<io::Error> for Problem {
    fn from(e: io::Error) -> Problem {
        Other(e.to_string())
    }
}

impl Work {
    /// Also the highest number in the file. It is read here and not asked for later, because a disk that hangs gives no answer.
    fn new(folder: &Path, limits: Limits) -> (Work, EntryId, Option<String>) {
        let mut work = Work {
            folder: folder.into(),
            limits,
            lock: None,
            db: memory(),
            replaced: 0,
            waiting: vec![],
            tried: Instant::now(),
            tell: None,
            told: None,
        };
        let mut last = 0;
        let problem = match lock(folder) {
            Err(e) => Some(work.give_up(&e.to_string())),
            Ok(None) => Some("A launcher in another session is using the log. This one starts empty and is lost at the end.".into()),
            Ok(lock) => {
                work.lock = lock;
                match open(&work.folder.join(FILE)).and_then(|db| Ok((last_id(&db)?, db))) {
                    Ok(found) => {
                        (last, work.db) = found;
                        None
                    }
                    Err(Damaged(e)) => Some(work.replace(&e)),
                    Err(Other(e)) => Some(work.give_up(&e)),
                }
            }
        };
        (work, last, problem)
    }

    /// Go on without a file.
    fn give_up(&mut self, why: &str) -> String {
        self.db = memory();
        self.lock = None;
        format!("The log can't be kept in {} ({why}). This one is lost at the end.", self.folder.join(FILE).display())
    }

    /// Keep the damaged file under another name, and start a new one.
    fn replace(&mut self, why: &str) -> String {
        self.replaced += 1;
        if self.replaced > 3 {
            return self.give_up(&format!("it gets damaged again and again: {why}"));
        }
        self.db = memory(); // Closes the old one.
        let path = self.folder.join(FILE);
        let now = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_secs();
        let aside = self.folder.join(format!("log-damaged-{now}-{}.db", self.replaced));
        let side = |p: &Path, end: &str| PathBuf::from(format!("{}{end}", p.display()));
        for end in ["-wal", "-shm"] {
            let _ = fs::rename(side(&path, end), side(&aside, end));
        }
        match fs::rename(&path, &aside).map_err(Problem::from).and_then(|()| open(&path)) {
            Ok(db) => {
                self.db = db;
                format!("The log was damaged ({why}), so a new one was started. The old file is {}.", aside.display())
            }
            Err(Damaged(e) | Other(e)) => self.give_up(&e),
        }
    }

    fn run(mut self, inbox: &Receiver<Op>) {
        // Something may have to be tidied up.
        let mut dirty = true;
        let mut since = Instant::now();
        loop {
            // Without a time limit when there is nothing to do, so that an idle launcher doesn't wake up.
            let first = match (self.waiting.is_empty(), dirty) {
                (true, false) => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
                (empty, _) => inbox.recv_timeout(if empty { IDLE } else { AGAIN }),
            };
            let end = matches!(first, Err(RecvTimeoutError::Disconnected));
            let busy = first.is_ok();
            if busy || !self.waiting.is_empty() {
                if !dirty {
                    since = Instant::now();
                }
                let batch: Vec<Op> = first.into_iter().chain(inbox.try_iter().take(500)).collect();
                dirty |= self.batch(batch, end);
                // A command that runs for days is saved so often that there is never a quiet moment.
                if !end && since.elapsed() < LONGEST {
                    continue;
                }
            }
            if dirty {
                let result = tidy(&self.db, self.limits);
                self.check(result);
                dirty = false;
            }
            if end {
                return;
            }
        }
    }

    /// Do them all in one transaction, because each one costs a wait for the disk. True when something was written.
    fn batch(&mut self, ops: Vec<Op>, now: bool) -> bool {
        let (changes, others): (Vec<Op>, Vec<Op>) = ops.into_iter().partition(Op::changes);
        let now = now || others.iter().any(|o| matches!(o, Op::Flush(_)));
        let before = self.waiting.len();
        self.waiting.extend(changes);
        let mut written = false;
        if !self.waiting.is_empty() && (now || before == 0 || self.tried.elapsed() >= AGAIN) {
            let mut result = write(&self.db, &self.waiting);
            if let Err(Damaged(_)) = &result {
                self.check(result);
                // The new file doesn't have yet what this batch wanted to write.
                result = write(&self.db, &self.waiting);
            }
            written = result.is_ok();
            self.tried = Instant::now();
            // What was deleted would stay readable in the write-ahead log.
            if written && self.waiting.iter().any(|o| matches!(o, Op::Clear | Op::Remove(_) | Op::Forget(_))) {
                let _ = self.db.execute_batch(CHECKPOINT);
            }
            if written {
                self.waiting.clear();
            }
            self.check(result);
        }
        if !self.waiting.is_empty() {
            self.shorten();
        }
        for op in others {
            match op {
                Op::Load(before, limit, answer) => {
                    let result = load(&self.db, before, limit + self.waiting.len());
                    let _ = answer.send(with_entries(self.found(result), &self.waiting, before, limit));
                }
                Op::History(limit, answer) => {
                    let result = history(&self.db, limit + self.waiting.len());
                    let _ = answer.send(with_lines(self.found(result), &self.waiting, limit));
                }
                Op::Flush(answer) => {
                    let _ = self.db.execute_batch(CHECKPOINT);
                    let _ = answer.send(());
                }
                Op::OnProblem(tell) => self.tell = Some(tell),
                #[cfg(test)]
                Op::With(work) => work(&self.db),
                _ => {}
            }
        }
        written
    }

    /// Of an entry that waits several times, only the newest version counts.
    fn shorten(&mut self) {
        let mut seen = std::collections::HashSet::new();
        let mut kept: Vec<Op> = std::mem::take(&mut self.waiting);
        kept.reverse();
        kept.retain(|op| !matches!(op, Op::Save(e) if !seen.insert(e.id)));
        kept.truncate(WAITING);
        kept.reverse();
        self.waiting = kept;
    }

    fn found<T: Default>(&mut self, result: Result<T, Problem>) -> T {
        result.unwrap_or_else(|e| {
            self.check(Err(e));
            T::default()
        })
    }

    /// True when a damaged file was replaced.
    fn check(&mut self, result: Result<(), Problem>) -> bool {
        match result {
            Ok(()) => false,
            Err(Damaged(e)) if self.lock.is_some() => {
                let text = self.replace(&e);
                self.say(text);
                true
            }
            Err(Damaged(e) | Other(e)) => {
                crate::complain(format!("the log can't be used: {e}"));
                // Not for every attempt.
                if self.told.is_none_or(|t| t.elapsed() > LONGEST) {
                    self.told = Some(Instant::now());
                    self.say(format!(
                        "The log can't be saved ({e}). It is kept in memory and tried again, but ending the launcher now would lose it."
                    ));
                }
                false
            }
        }
    }

    fn say(&self, text: String) {
        match &self.tell {
            Some(tell) => tell(text),
            None => crate::complain(text),
        }
    }
}

impl Op {
    fn changes(&self) -> bool {
        matches!(self, Op::Save(_) | Op::Typed(_) | Op::Forget(_) | Op::Remove(_) | Op::Clear)
    }
}

/// Entries from the file, and the changes to them that wait to be written.
fn with_entries(mut all: Vec<Entry>, waiting: &[Op], before: Option<EntryId>, limit: usize) -> Vec<Entry> {
    for op in waiting {
        match op {
            Op::Save(e) => {
                all.retain(|o| o.id != e.id);
                all.push(e.clone());
            }
            Op::Remove(id) => all.retain(|e| e.id != *id),
            Op::Clear => all.clear(),
            _ => {}
        }
    }
    all.retain(|e| before.is_none_or(|b| e.id < b));
    all.sort_by_key(|e| std::cmp::Reverse(e.id));
    all.truncate(limit);
    all
}
fn with_lines(mut all: Vec<String>, waiting: &[Op], limit: usize) -> Vec<String> {
    for op in waiting {
        match op {
            Op::Typed(line) => {
                all.retain(|l| l != line);
                all.insert(0, line.clone());
            }
            Op::Forget(line) => all.retain(|l| line.as_ref().is_some_and(|line| l != line)),
            _ => {}
        }
    }
    all.truncate(limit);
    all
}

const CHECKPOINT: &str = "PRAGMA wal_checkpoint(TRUNCATE)";

/// None when another launcher has it.
fn lock(folder: &Path) -> io::Result<Option<File>> {
    crate::paths::private(folder)?;
    let file = OpenOptions::new().write(true).create(true).truncate(false).mode(0o600).open(folder.join("log.lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

fn memory() -> Connection {
    let db = Connection::open_in_memory().expect("memory");
    prepare(&db).expect("a new database");
    db
}

fn open(path: &Path) -> Result<Connection, Problem> {
    // SQLite would make it readable for others.
    OpenOptions::new().write(true).create(true).truncate(false).mode(0o600).open(path)?;
    let db = Connection::open(path)?;
    version(&db)?;
    db.execute_batch(
        "PRAGMA auto_vacuum = INCREMENTAL; PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA secure_delete = ON;",
    )?;
    prepare(&db)?;
    Ok(db)
}

fn version(db: &Connection) -> Result<usize, Problem> {
    let version: i32 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if (0..=STEPS.len() as i32).contains(&version) { Ok(version as usize) } else { Err(Other("it was written by a newer version".into())) }
}

/// Bring the file up to date. What was running when the last launcher ended without a word has stopped with it.
fn prepare(db: &Connection) -> Result<(), Problem> {
    for (i, step) in STEPS.iter().enumerate().skip(version(db)?) {
        let t = db.unchecked_transaction()?;
        t.execute_batch(step)?;
        t.pragma_update(None, "user_version", i as i64 + 1)?;
        t.commit()?;
    }
    let ours = db.prepare("SELECT id, at, input, source, state, blocks, size FROM entry").and(db.prepare("SELECT n, line FROM typed"));
    ours.map_err(|e| Damaged(e.to_string()))?;
    db.execute("UPDATE entry SET state = ?1 WHERE state = ?2", [json(&State::Stopped), json(&State::Running)])?;
    Ok(())
}

/// Our own types. All of them can be written: serde would refuse some paths, but they go through `item::lossy`.
fn json(value: &impl serde::Serialize) -> String {
    serde_json::to_string(value).expect("plain data")
}

fn write(db: &Connection, ops: &[Op]) -> Result<(), Problem> {
    let t = db.unchecked_transaction()?;
    for op in ops {
        match op {
            Op::Save(e) => {
                let blocks = blocks(e);
                t.prepare_cached(
                    "INSERT OR REPLACE INTO entry (id, at, input, source, state, blocks, size) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                )?
                .execute(params![
                    e.id,
                    e.at,
                    e.input,
                    json(&e.source),
                    json(&e.state),
                    blocks,
                    (blocks.len() + e.input.len()) as i64
                ])?;
            }
            Op::Typed(line) => {
                t.prepare_cached("INSERT OR REPLACE INTO typed (line) VALUES (?1)")?.execute([line])?;
            }
            Op::Forget(Some(line)) => drop(t.execute("DELETE FROM typed WHERE line = ?1", [line])?),
            Op::Forget(None) => drop(t.execute("DELETE FROM typed", [])?),
            Op::Remove(id) => drop(t.execute("DELETE FROM entry WHERE id = ?1", [id])?),
            Op::Clear => drop(t.execute("DELETE FROM entry", [])?),
            _ => {}
        }
    }
    Ok(t.commit()?)
}

/// The blocks as text. Of long output only the end is kept.
fn blocks(entry: &Entry) -> String {
    let mut text = json(&entry.blocks);
    let mut keep = crate::engine::MAX_LINES;
    while text.len() > MAX_ENTRY && keep > 0 {
        keep /= 2;
        let mut blocks = entry.blocks.clone();
        for b in &mut blocks {
            match b {
                Block::Text(l) | Block::Output(l) => drop(l.drain(..l.len().saturating_sub(keep))),
                Block::Table { rows, .. } => rows.truncate(keep),
                Block::List(items) => items.truncate(keep),
                Block::Big(_) | Block::Progress { .. } | Block::Image(_) => {}
            }
        }
        text = json(&blocks);
    }
    text
}

/// Of all entries, also of those that can't be read.
fn last_id(db: &Connection) -> Result<EntryId, Problem> {
    Ok(db.query_row("SELECT coalesce(max(id), 0) FROM entry", [], |r| r.get(0))?)
}

fn load(db: &Connection, before: Option<EntryId>, limit: usize) -> Result<Vec<Entry>, Problem> {
    // No LIMIT: it would count entries that can't be read too, and whoever gets fewer than `limit` takes that for the end of the log.
    let mut find = db.prepare_cached("SELECT id, at, input, source, state, blocks FROM entry WHERE id < ?1 ORDER BY id DESC")?;
    let mut rows = find.query([before.unwrap_or(EntryId::MAX)])?;
    let mut out = vec![];
    while out.len() < limit
        && let Some(r) = rows.next()?
    {
        fn part<T: serde::de::DeserializeOwned>(r: &rusqlite::Row, i: usize) -> Option<T> {
            serde_json::from_str(r.get_ref(i).ok()?.as_str().ok()?).ok()
        }
        let entry = || {
            let (id, at, input) = (r.get(0).ok()?, r.get(1).ok()?, r.get(2).ok()?);
            Some(Entry { id, at, input, source: part(r, 3)?, state: part(r, 4)?, blocks: part(r, 5)? })
        };
        // An entry that can't be read any more is left out, and the others are still there.
        out.extend(entry());
    }
    Ok(out)
}

fn history(db: &Connection, limit: usize) -> Result<Vec<String>, Problem> {
    let mut find = db.prepare_cached("SELECT line FROM typed ORDER BY n DESC LIMIT ?1")?;
    let lines = find.query_map([limit as i64], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(lines)
}

fn tidy(db: &Connection, limits: Limits) -> Result<(), Problem> {
    let now = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_millis() as i64;
    let old = now - limits.days * 24 * 3600 * 1000;
    db.execute("DELETE FROM entry WHERE at < ?1 AND state != ?2", params![old, json(&State::Running)])?;
    let sum = "SELECT id, sum(size) OVER (ORDER BY id DESC) AS total FROM entry";
    let first: Option<EntryId> =
        db.query_row(&format!("SELECT max(id) FROM ({sum}) WHERE total > ?1"), [limits.bytes], |r| r.get(0)).optional()?.flatten();
    if let Some(id) = first {
        db.execute("DELETE FROM entry WHERE id <= ?1 AND state != ?2", params![id, json(&State::Running)])?;
    }
    db.execute("DELETE FROM typed WHERE n <= (SELECT max(n) FROM typed) - ?1", [limits.lines])?;
    db.pragma(None, "incremental_vacuum", 1_000_000, |_| Ok(()))?;
    db.execute_batch(CHECKPOINT)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;
    use crate::{Line, Source};
    use std::os::unix::fs::PermissionsExt;

    fn entry(id: EntryId, state: State, lines: usize) -> Entry {
        let now = SystemTime::UNIX_EPOCH.elapsed().unwrap().as_millis() as i64;
        let blocks = vec![Block::Output((0..lines).map(|i| Line::plain(&format!("line {i} of {id}"))).collect())];
        Entry { id, at: now, input: format!("run {id}"), source: Source::User, state, blocks }
    }
    fn ids(all: &[Entry]) -> Vec<EntryId> {
        all.iter().map(|e| e.id).collect()
    }
    fn good(folder: &Path) -> Database {
        let (db, problem) = Database::open(folder);
        assert_eq!(problem, None);
        db
    }
    fn files(folder: &Path) -> Vec<String> {
        let mut all: Vec<_> = fs::read_dir(folder).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
        all.sort();
        all
    }

    #[test]
    fn kept_over_a_restart() {
        let dir = Folder::new();
        let state = dir.0.join("deep/state");
        let db = good(&state);
        let plugin =
            Entry { source: Source::Plugin { id: "w".into(), why: "every 30 min".into() }, ..entry(2, State::Failed("no".into()), 1) };
        db.save(&entry(1, State::Running, 0));
        db.save(&entry(1, State::Done, 3));
        db.save(&plugin);
        db.save(&entry(3, State::Running, 2));
        ["a", "b", "a", "c'\"; DROP TABLE typed"].iter().for_each(|l| db.typed(l));
        assert_eq!(db.load(None, 9)[2], Entry { at: db.load(None, 9)[2].at, ..entry(1, State::Done, 3) });
        drop(db);

        let mode = |p: &Path| p.metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&state), mode(&state.join(FILE))), (0o700, 0o600));
        let db = good(&state);
        let all = db.load(None, 9);
        assert_eq!(ids(&all), [3, 2, 1]);
        assert_eq!((&all[1], &all[0].state, all[0].text().as_str()), (&plugin, &State::Stopped, "line 0 of 3\nline 1 of 3"));
        assert_eq!((ids(&db.load(Some(3), 1)), ids(&db.load(Some(1), 9))), (vec![2], vec![]));
        assert_eq!(db.history(9), ["c'\"; DROP TABLE typed", "a", "b"]);
        db.forget(Some("a"));
        assert_eq!(db.history(1).len() + db.history(9).len(), 3);
        db.remove(2);
        assert_eq!(ids(&db.load(None, 9)), [3, 1]);
        db.clear();
        db.forget(None);
        db.flush();
        // Nothing of it is left in the files.
        for f in files(&state) {
            let bytes = fs::read(state.join(&f)).unwrap();
            assert!(!bytes.windows(7).any(|w| w == b"line 0 "), "{f}");
        }
        assert_eq!((db.load(None, 9).len(), db.history(9).len()), (0, 0));
    }

    /// As if a newer version had written this entry.
    fn spoil(folder: &Path, id: EntryId) {
        let db = Connection::open(folder.join(FILE)).unwrap();
        assert_eq!(db.execute("UPDATE entry SET blocks = '[{\"hologram\":1}]' WHERE id = ?1", [id]).unwrap(), 1);
    }

    #[test]
    fn an_unreadable_entry_is_not_overwritten() {
        let dir = Folder::new();
        let db = good(&dir.0);
        // The number of the last one is higher than the time in milliseconds, so the clock can't help to find a new one.
        let last = 1 << 50;
        [1, 2, 3, last].iter().for_each(|i| db.save(&entry(*i, State::Done, 1)));
        drop(db);
        spoil(&dir.0, last);
        for start in ["first", "second"] {
            let store = std::sync::Arc::new(good(&dir.0));
            let (engine, events) = crate::Engine::new(Default::default(), store.clone(), vec![]);
            engine.notice(start, vec![]);
            engine.notice(start, vec![]);
            engine.end();
            drop((engine, events));
            // The threads of the engine still have it for a moment.
            while std::sync::Arc::strong_count(&store) > 1 {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        let inputs: Vec<String> = good(&dir.0).load(None, 99).into_iter().map(|e| e.input).collect();
        assert_eq!(inputs, ["second", "second", "first", "first", "run 3", "run 2", "run 1"]);
        let db = Connection::open(dir.0.join(FILE)).unwrap();
        let kept: String = db.query_row("SELECT blocks FROM entry WHERE id = ?1", [last], |r| r.get(0)).unwrap();
        assert!(kept.contains("hologram"), "{kept}");
    }

    #[test]
    fn an_unreadable_entry_hides_no_others() {
        let dir = Folder::new();
        let db = good(&dir.0);
        (1..=130).for_each(|i| db.save(&entry(i, State::Done, 1)));
        db.flush();
        spoil(&dir.0, 100);
        // As the window does it: a page that isn't full is the last one.
        let mut seen: Vec<EntryId> = vec![];
        loop {
            let page = ids(&db.load(seen.last().copied(), 60));
            seen.extend(&page);
            if page.len() < 60 {
                break;
            }
        }
        assert_eq!(seen, (1..=130).rev().filter(|i| *i != 100).collect::<Vec<_>>());
    }

    #[test]
    fn a_path_in_another_encoding() {
        use std::os::unix::ffi::OsStrExt;
        let dir = Folder::new();
        let db = good(&dir.0);
        let path = PathBuf::from(std::ffi::OsStr::from_bytes(b"/pictures/caf\xe9.png"));
        let item = crate::Item {
            id: String::new(),
            title: "row".into(),
            subtitle: String::new(),
            icon: crate::Icon::File(path.clone()),
            kind: crate::Kind::App,
            matched: vec![],
            score: 0,
            action: crate::Action::Run("row".into()),
            more: vec![],
            choice: Default::default(),
            provider: String::new(),
        };
        db.save(&Entry { blocks: vec![Block::Image(path), Block::List(vec![item])], ..entry(1, State::Done, 0) });
        db.save(&entry(2, State::Done, 1));
        assert_eq!(ids(&db.load(None, 9)), [2, 1]);
        drop(db);
        assert_eq!(good(&dir.0).load(None, 9)[1].text(), "/pictures/caf\u{fffd}.png\nrow");
    }

    #[test]
    fn damaged_files() {
        let dir = Folder::new();
        fs::write(dir.0.join(FILE), "this was never a database, whatever its name says".repeat(100)).unwrap();
        let (db, problem) = Database::open(&dir.0);
        let problem = problem.unwrap();
        let old = files(&dir.0).into_iter().find(|f| f.starts_with("log-damaged")).unwrap();
        assert!(problem.contains("damaged") && problem.contains(&old), "{problem}");
        assert!(fs::read_to_string(dir.0.join(old)).unwrap().starts_with("this was never"));
        (1..200).for_each(|i| db.save(&entry(i, State::Done, 20)));
        drop(db);
        let whole = fs::read(dir.0.join(FILE)).unwrap();

        // Damaged in all kinds of places: it always opens, and takes new entries that are there after the next start.
        let mut seed = 3u64;
        let mut random = |below: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % below
        };
        for round in 0..60 {
            let mut bytes = whole.clone();
            match round % 3 {
                0 => bytes.truncate(random(whole.len())),
                1 => (0..200).for_each(|_| bytes[random(whole.len())] = random(256) as u8),
                _ => {
                    let page = random(whole.len() / 4096) * 4096;
                    bytes[page..page + 4096].fill(0x5a);
                }
            }
            files(&dir.0).iter().for_each(|f| fs::remove_file(dir.0.join(f)).unwrap());
            fs::write(dir.0.join(FILE), &bytes).unwrap();
            let (db, _) = Database::open(&dir.0);
            db.load(None, 1000);
            // Damage may be found at any step. What was saved before is then in the file that was put aside, but the next try works.
            let saved = (0..3).any(|_| {
                db.save(&entry(1000, State::Done, 1));
                db.typed("after");
                ids(&db.load(None, 1)) == [1000] && db.history(1) == ["after"]
            });
            assert!(saved, "round {round}");
            drop(db);
            let (db, _) = Database::open(&dir.0);
            let both = (ids(&db.load(None, 1)), db.history(1));
            // Some damage is found only later, when old entries are tidied up. Then that file is put aside too, with everything in it.
            let aside = files(&dir.0).iter().any(|f| f.starts_with("log-damaged"));
            assert!(both == (vec![1000], vec!["after".to_string()]) || (aside && both == (vec![], vec![])), "round {round}: {both:?}");
        }
    }

    #[test]
    fn when_the_file_cant_be_used() {
        let dir = Folder::new();
        let first = good(&dir.0);
        first.save(&entry(1, State::Running, 1));
        // A second launcher leaves the first one's log alone.
        let (second, problem) = Database::open(&dir.0);
        assert!(problem.unwrap().contains("another session"));
        second.save(&entry(7, State::Done, 1));
        assert_eq!((ids(&second.load(None, 9)), ids(&first.load(None, 9))), (vec![7], vec![1]));
        assert_eq!(first.load(None, 1)[0].state, State::Running);
        drop((first, second));

        Connection::open(dir.0.join(FILE)).unwrap().pragma_update(None, "user_version", 99).unwrap();
        let before = fs::read(dir.0.join(FILE)).unwrap();
        let (db, problem) = Database::open(&dir.0);
        assert!(problem.unwrap().contains("newer version"));
        db.save(&entry(8, State::Done, 1));
        assert_eq!(ids(&db.load(None, 9)), [8]);
        drop(db);
        assert!(before == fs::read(dir.0.join(FILE)).unwrap());

        let (db, problem) = Database::open(Path::new("/proc/nowhere"));
        assert!(problem.unwrap().contains("/proc/nowhere"));
        db.save(&entry(9, State::Done, 1));
        assert_eq!(ids(&db.load(None, 9)), [9]);
    }

    #[test]
    fn limits() {
        let dir = Folder::new();
        let few = Limits { days: 30, bytes: 20_000, lines: 5 };
        let (db, _) = Database::with(&dir.0, few);
        (1..=100).for_each(|i| db.save(&entry(i, State::Done, 10)));
        (1..=9).for_each(|i| db.typed(&i.to_string()));
        db.save(&Entry { at: 1, ..entry(101, State::Done, 1) });
        db.save(&entry(102, State::Done, 30_000));
        let big = db.load(None, 1)[0].text();
        assert!(big.len() < MAX_ENTRY && big.ends_with("line 29999 of 102"));
        db.remove(102);
        drop(db);
        let db = good(&dir.0);
        let left = ids(&db.load(None, 200));
        assert!(left[0] == 100 && (5..60).contains(&left.len()), "{left:?}");
        assert_eq!(db.history(99), ["9", "8", "7", "6", "5"]);
        drop(db);
        assert!(fs::metadata(dir.0.join(FILE)).unwrap().len() < 100_000);
    }

    #[test]
    fn nobody_waits_for_the_disk() {
        let dir = Folder::new();
        let db = good(&dir.0);
        db.save(&entry(1, State::Done, 1));
        db.flush();
        let other = Connection::open(dir.0.join(FILE)).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        let before = Instant::now();
        (2..=500).for_each(|i| db.save(&entry(i, State::Done, 5)));
        assert!(before.elapsed() < Duration::from_millis(500), "{:?}", before.elapsed());
        std::thread::sleep(Duration::from_millis(200));
        other.execute_batch("COMMIT").unwrap();
        drop(other);
        assert_eq!(db.load(None, 1000).len(), 500);
    }

    #[test]
    fn a_full_disk() {
        let dir = Folder::new();
        let db = good(&dir.0);
        let (tell, told) = channel();
        db.on_problem(Box::new(move |text| tell.send(text).unwrap()));
        let pages = |n: i64| {
            db.send(Op::With(Box::new(move |db| db.pragma_update(None, "max_page_count", n).unwrap())));
            db.flush();
        };
        db.save(&entry(1, State::Done, 1));
        db.save(&entry(2, State::Done, 1));
        db.typed("old");
        db.flush();
        pages(1); // SQLite takes the size it has now, and from here on it says that the disk is full.
        db.save(&entry(3, State::Running, 500));
        db.save(&entry(3, State::Done, 5000));
        db.typed("new");
        db.remove(1);
        assert!(told.recv_timeout(Duration::from_secs(5)).unwrap().contains("full"));
        let there = |db: &Database| {
            assert_eq!((ids(&db.load(None, 9)), ids(&db.load(Some(3), 9)), ids(&db.load(None, 1))), (vec![3, 2], vec![2], vec![3]));
            assert_eq!(
                (db.load(None, 1)[0].text().lines().count(), db.history(9), db.history(1)),
                (5000, vec!["new".into(), "old".into()], vec!["new".into()])
            );
        };
        there(&db);
        db.flush();
        there(&db);
        pages(1 << 30);
        db.save(&entry(4, State::Done, 1));
        db.flush();
        assert!(told.try_recv().is_err(), "said once");
        drop(db);
        let db = good(&dir.0);
        db.remove(4);
        there(&db);
    }

    /// Not a check, but numbers: `cargo test -p launcher-core -- --ignored --nocapture big_log`
    #[test]
    #[ignore]
    fn big_log() {
        let dir = Folder::new();
        let db = good(&dir.0);
        for i in 1..=50_000 {
            // Mostly short answers, and now and then a long output.
            db.save(&entry(i, State::Done, if i % 50 == 0 { 400 } else { 4 }));
            db.typed(&format!("line {i}"));
            if i % 5000 == 0 {
                db.flush();
            }
        }
        let time = |what: &str, work: &mut dyn FnMut()| {
            let start = Instant::now();
            work();
            println!("{what}: {:?}", start.elapsed());
        };
        time("end", &mut || db.flush());
        drop(db);
        println!("{} MB", fs::metadata(dir.0.join(FILE)).unwrap().len() >> 20);
        let mut db = None;
        time("open", &mut || db = Some(good(&dir.0)));
        let db = db.unwrap();
        time("newest id", &mut || assert_eq!(db.load(None, 1).len(), 1));
        time("50 entries", &mut || assert_eq!(db.load(None, 50).len(), 50));
        time("50 old entries", &mut || assert_eq!(db.load(Some(100), 50).len(), 50));
        time("500 typed lines", &mut || assert_eq!(db.history(500).len(), 500));
        let file = open(&dir.0.join(FILE)).unwrap();
        time("tidying up", &mut || tidy(&file, LIMITS).unwrap());
    }
}
