//! The log and the history in a backup: one line of JSON for each entry and each typed line, the oldest first. So everybody can read them without
//! the launcher, and coming back they are only text that is read with care, and no database of a stranger that SQLite would have to open.
//!
//! This uses a connection of its own. The launcher that writes the log goes on meanwhile, also when it is another one than this.
use super::undo::{Keep, Rows, insert};
use crate::entry::{Block, Entry, Line, Source, Span, State, clean};
use crate::secrets::holds_key;
use crate::{Action, Icon, Item};
use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags, Row, TransactionBehavior, params, params_from_iter};
use std::collections::BTreeSet;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

pub const ENTRIES: &str = "log.jsonl";
pub const LINES: &str = "history.jsonl";
const DATABASE: &str = "log.db";
/// The same two for `backup undo`, as they are in the database. Each is a file of its own, because the user can empty the log or forget the lines.
pub const KEPT_ENTRIES: &str = "entries.db";
pub const KEPT_LINES: &str = "typed.db";

/// What comes back at most. A log is never larger than 100 MB, but that as JSON is a little more.
const MOST_BYTES: u64 = 400 << 20;
const MOST_ENTRIES: usize = 500_000;
const MOST_LINES: usize = 10_000;
/// One entry. The log itself keeps only the end of what is larger than 1 MB.
const LONGEST: u64 = 4 << 20;
const LONGEST_LINE: usize = 100_000;
/// Of an entry: its blocks, and the lines or rows in one.
const BLOCKS: usize = 1000;

fn text(e: rusqlite::Error) -> String {
    format!("the log: {e}")
}

fn open(state: &Path, flags: OpenFlags) -> Result<Option<Connection>, String> {
    let path = state.join(DATABASE);
    if !path.is_file() {
        return Ok(None);
    }
    Connection::open_with_flags(path, flags | OpenFlags::SQLITE_OPEN_NO_MUTEX).map(Some).map_err(text)
}

fn lines(path: &Path) -> Result<impl FnMut(&str) -> Result<(), String> + use<>, String> {
    let fail = |e: std::io::Error| e.to_string();
    let file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(path).map_err(fail)?;
    let mut out = BufWriter::new(file);
    Ok(move |line: &str| {
        // An empty one is the end.
        if line.is_empty() { out.flush() } else { out.write_all(line.as_bytes()).and_then(|()| out.write_all(b"\n")) }.map_err(fail)
    })
}

/// An entry as a line of a backup. None: no backup has it, and so none takes its place here either. What still runs isn't in one, and neither are
/// notifications of other apps: those are the words of others, and the user agreed to keep them here, not to take them along. What has a key or a
/// password in it is only here because an older launcher kept it, or because it was a line for the shell.
fn line(r: &Row) -> Option<String> {
    let part = |i| r.get_ref(i).ok().and_then(|v| v.as_str().ok());
    let e = Entry {
        id: r.get(0).ok()?,
        at: r.get(1).ok()?,
        input: r.get(2).ok()?,
        source: serde_json::from_str(part(3)?).ok()?,
        state: serde_json::from_str(part(4)?).ok()?,
        blocks: serde_json::from_str(part(5)?).ok()?,
    };
    let stays = e.state == State::Running || matches!(e.source, Source::App { .. });
    let line = Some(e).filter(|_| !stays).and_then(|e| Some((serde_json::to_string(&e).ok()?, e.text())));
    line.filter(|(line, text)| !holds_key(line) && !holds_key(text)).map(|l| l.0)
}
/// The columns that `line` needs.
const ALL: &str = "SELECT id, at, input, source, state, blocks FROM entry ORDER BY id";

/// Everything as it is in one moment.
pub fn save(state: &Path, folder: &Path) -> Result<(), String> {
    let Some(mut db) = open(state, OpenFlags::SQLITE_OPEN_READ_ONLY)? else { return Ok(()) };
    let db = db.transaction().map_err(text)?;
    let mut entries = db.prepare(ALL).map_err(text)?;
    let mut rows = entries.query([]).map_err(text)?;
    let mut put = lines(&folder.join(ENTRIES))?;
    while let Some(r) = rows.next().map_err(text)? {
        line(r).map_or(Ok(()), |line| put(&line))?;
    }
    put("")?;
    let mut typed = db.prepare("SELECT line FROM typed ORDER BY n").map_err(text)?;
    let mut rows = typed.query([]).map_err(text)?;
    let mut put = lines(&folder.join(LINES))?;
    while let Some(r) = rows.next().map_err(text)? {
        let line: String = r.get(0).map_err(text)?;
        if !holds_key(&line) {
            put(&serde_json::to_string(&line).map_err(|e| e.to_string())?)?;
        }
    }
    put("")
}

/// Each line that can be read, up to `most`. The number of those that can't be is the answer.
fn read<T: serde::de::DeserializeOwned>(path: &Path, most: usize, mut each: impl FnMut(T) -> Result<(), String>) -> Result<usize, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() > MOST_BYTES {
        return Err("it is larger than any log".into());
    }
    let (mut from, mut line, mut good, mut bad) = (BufReader::new(file), vec![], 0, 0);
    loop {
        line.clear();
        let n = from.by_ref().take(LONGEST).read_until(b'\n', &mut line).map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(bad);
        }
        if n as u64 == LONGEST && line.last() != Some(&b'\n') {
            return Err("a line in it is longer than any entry".into());
        }
        if line.trim_ascii().is_empty() {
            continue;
        }
        match serde_json::from_slice(&line) {
            Ok(value) => {
                good += 1;
                each(value)?;
            }
            Err(_) => bad += 1,
        }
        if good + bad > most {
            return Err(format!("it has more than {most} lines"));
        }
    }
}

/// What a backup has, and what of the same is here.
#[derive(Default)]
pub struct Counts {
    /// None: there is no such file.
    pub entries: Option<usize>,
    pub lines: Option<Vec<String>>,
    /// Those here that would go, and those that no backup may have, which stay.
    pub here: usize,
    pub stay: usize,
    pub typed_here: usize,
}

pub fn count(state: &Path, folder: &Path) -> Result<Counts, String> {
    let mut counts = Counts::default();
    if folder.join(ENTRIES).is_file() {
        let mut n = 0;
        read::<Entry>(&folder.join(ENTRIES), MOST_ENTRIES, |_| {
            n += 1;
            Ok(())
        })?;
        counts.entries = Some(n);
    }
    if folder.join(LINES).is_file() {
        let mut lines = vec![];
        read::<String>(&folder.join(LINES), MOST_LINES, |line| {
            lines.extend(usable(&line));
            Ok(())
        })?;
        counts.lines = Some(lines);
    }
    if let Some(db) = open(state, OpenFlags::SQLITE_OPEN_READ_ONLY)? {
        if counts.entries.is_some() {
            let mut all = db.prepare(ALL).map_err(text)?;
            let mut rows = all.query([]).map_err(text)?;
            while let Some(r) = rows.next().map_err(text)? {
                *(if line(r).is_some() { &mut counts.here } else { &mut counts.stay }) += 1;
            }
        }
        let typed = db.query_row("SELECT count(*) FROM typed", [], |r| r.get::<_, i64>(0)).map_err(text)?;
        counts.typed_here = typed.max(0) as usize;
    }
    Ok(counts)
}

/// Rows of the log that change places with others.
struct Change<'a> {
    step: &'a Connection,
    /// For the way back: `gone` has rows as they were, `came` the numbers and times of the new ones.
    entries: Option<Rows>,
    typed: Option<Rows>,
}

/// For the numbers of the rows that go, and of those that come back.
const GOING: &str = "CREATE TEMP TABLE IF NOT EXISTS going (n INTEGER PRIMARY KEY); DELETE FROM temp.going;
                     CREATE TEMP TABLE IF NOT EXISTS coming (n INTEGER PRIMARY KEY); DELETE FROM temp.coming;
                     CREATE TEMP TABLE IF NOT EXISTS there (n INTEGER PRIMARY KEY); DELETE FROM temp.there";

impl Change<'_> {
    fn goes(&self, n: i64) -> Result<(), String> {
        self.step.prepare_cached("INSERT OR IGNORE INTO temp.going VALUES (?1)").and_then(|mut q| q.execute([n])).map_err(text).map(drop)
    }
    fn comes(&self, n: &Value) -> Result<(), String> {
        self.step.prepare_cached("INSERT OR IGNORE INTO temp.coming VALUES (?1)").and_then(|mut q| q.execute([n])).map_err(text).map(drop)
    }
    /// Delete those in `going`, and keep them. Returns how many they were.
    fn delete(&self, table: &str, key: &str, keep: &Option<Rows>) -> Result<usize, String> {
        let which = format!("FROM {table} WHERE {key} IN (SELECT n FROM temp.going)");
        if let Some(rows) = keep {
            rows.add("gone", self.step, &format!("SELECT * {which} ORDER BY {key}"), [])?;
        }
        self.step.execute(&format!("DELETE {which}"), []).map_err(text)
    }
    fn done(&self) -> Result<(), String> {
        [&self.entries, &self.typed].into_iter().flatten().try_for_each(Rows::done)
    }

    /// All entries that a backup could have go, and those of this one come. Returns how many came, and how many can't be used.
    fn entries_of(&self, folder: &Path) -> Result<(usize, usize), String> {
        self.step.execute_batch(GOING).map_err(text)?;
        {
            let mut all = self.step.prepare(ALL).map_err(text)?;
            let mut rows = all.query([]).map_err(text)?;
            while let Some(r) = rows.next().map_err(text)? {
                if line(r).is_some() {
                    self.goes(r.get(0).map_err(text)?)?;
                }
            }
        }
        // Below every number that was ever given here, or a launcher that is running would use one of them again, and the new entry would take
        // its place. So they count down: numbers below zero are as good as others.
        let mut n = 0;
        read::<Entry>(&folder.join(ENTRIES), MOST_ENTRIES, |_| {
            n += 1;
            Ok(())
        })?;
        let first = self.below(n)?;
        self.delete("entry", "id", &self.entries)?;
        let now = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_millis() as i64;
        let json = |value: serde_json::Result<String>| value.map_err(|e| e.to_string());
        let (mut id, mut keys) = (first, 0);
        let sql = "INSERT INTO entry (id, at, input, source, state, blocks, size) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)";
        let mut put = self.step.prepare(sql).map_err(text)?;
        let bad = read::<Entry>(&folder.join(ENTRIES), MOST_ENTRIES, |e| {
            let e = tame(e, now);
            let blocks = json(serde_json::to_string(&e.blocks))?;
            let (source, state) = (json(serde_json::to_string(&e.source))?, json(serde_json::to_string(&e.state))?);
            if [&e.input, &e.text(), &blocks, &source, &state].into_iter().any(|t| holds_key(t)) {
                keys += 1;
                return Ok(());
            }
            let size = (blocks.len() + e.input.len()) as i64;
            put.execute(params![id, e.at, e.input, source, state, blocks, size]).map_err(text)?;
            id += 1;
            Ok(())
        })?;
        self.came(&format!("id >= {first} AND id < {id}"))?;
        Ok(((id - first) as usize, bad + keys))
    }
    /// The first of `n` numbers below all others.
    fn below(&self, n: i64) -> Result<i64, String> {
        let lowest: i64 = self.step.query_row("SELECT min(coalesce(min(id), 1), 1) FROM entry", [], |r| r.get(0)).map_err(text)?;
        lowest.checked_sub(n).ok_or("the log has no numbers left".into())
    }
    fn came(&self, which: &str) -> Result<(), String> {
        let sql = format!("SELECT id, at FROM entry WHERE {which} ORDER BY id");
        self.entries.as_ref().map_or(Ok(()), |rows| rows.add("came", self.step, &sql, []))
    }

    fn typed_of(&self, folder: &Path) -> Result<(usize, usize), String> {
        let before = self.last_line()?;
        self.step.execute_batch(GOING).map_err(text)?;
        {
            let mut all = self.step.prepare("SELECT n, line FROM typed").map_err(text)?;
            let mut rows = all.query([]).map_err(text)?;
            while let Some(r) = rows.next().map_err(text)? {
                // One with a key or a password: no backup has it.
                if r.get::<_, String>(1).is_ok_and(|line| !holds_key(&line)) {
                    self.goes(r.get(0).map_err(text)?)?;
                }
            }
        }
        self.delete("typed", "n", &self.typed)?;
        let mut keys = 0;
        let mut put = self.step.prepare("INSERT OR REPLACE INTO typed (line) VALUES (?1)").map_err(text)?;
        let bad = read::<String>(&folder.join(LINES), MOST_LINES, |line| {
            keys += holds_key(&line) as usize;
            usable(&line).map_or(Ok(()), |line| put.execute([&line]).map(drop).map_err(text))
        })?;
        self.came_typed(&format!("n > {before}"))?;
        let came: i64 = self.step.query_row("SELECT count(*) FROM typed WHERE n > ?1", [before], |r| r.get(0)).map_err(text)?;
        Ok((came.max(0) as usize, bad + keys))
    }
    fn last_line(&self) -> Result<i64, String> {
        self.step.query_row("SELECT coalesce(max(n), 0) FROM typed", [], |r| r.get(0)).map_err(text)
    }
    fn came_typed(&self, which: &str) -> Result<(), String> {
        let sql = format!("SELECT n, line FROM typed WHERE {which} ORDER BY n");
        self.typed.as_ref().map_or(Ok(()), |rows| rows.add("came", self.step, &sql, []))
    }

    /// What came goes, and what was gone comes back as it was, under its old number. Returns how many came back, if anything was different.
    /// `crash`: this is after one, and perhaps not the first try.
    fn entries_before(&self, kept: &Rows, crash: bool) -> Result<Option<usize>, String> {
        self.step.execute_batch(GOING).map_err(text)?;
        let has = |sql: &str, with: &[Value]| -> Result<bool, String> {
            self.step.prepare_cached(sql).and_then(|mut q| q.exists(params_from_iter(with))).map_err(text)
        };
        kept.each("came", |_, row| {
            // The time too: another entry can have got its number since.
            let ours = has("SELECT 1 FROM entry WHERE id = ?1 AND at = ?2", &row)?;
            if let (true, Some(Value::Integer(id))) = (ours, row.first()) { self.goes(*id) } else { Ok(()) }
        })?;
        // After a crash all of them may still be there.
        const SAME: &str =
            "SELECT 1 FROM entry WHERE id = ?1 AND at = ?2 AND input = ?3 AND blocks = ?4 AND id NOT IN (SELECT n FROM temp.going)";
        let place =
            |names: &[String], name: &str| names.iter().position(|n| n.trim_matches('"') == name).ok_or("the copy has no such column");
        let parts = |names: &[String], row: &[Value]| {
            let part = |name| place(names, name).map(|i| row[i].clone());
            Ok::<_, String>([part("id")?, part("at")?, part("input")?, part("blocks")?])
        };
        // An earlier try can have given them other numbers, because somebody had theirs. Two can also be the same, and then each needs one of its own.
        const ANYWHERE: &str = "INSERT INTO temp.there SELECT id FROM entry WHERE at = ?1 AND input = ?2 AND blocks = ?3
            AND id NOT IN (SELECT n FROM temp.going) AND id NOT IN (SELECT n FROM temp.there) LIMIT 1";
        let mut missing = BTreeSet::new();
        let mut at = 0;
        kept.each("gone", |names, row| {
            let all = parts(names, &row)?;
            if has(SAME, &all)? {
                self.step
                    .prepare_cached("INSERT OR IGNORE INTO temp.there VALUES (?1)")
                    .and_then(|mut q| q.execute([&all[0]]))
                    .map_err(text)?;
            } else {
                missing.insert(at);
            }
            at += 1;
            Ok(())
        })?;
        if crash && !missing.is_empty() {
            at = 0;
            kept.each("gone", |names, row| {
                if missing.contains(&at) {
                    let all = parts(names, &row)?;
                    let found =
                        self.step.prepare_cached(ANYWHERE).and_then(|mut q| q.execute(params_from_iter(&all[1..]))).map_err(text)?;
                    (found > 0).then(|| missing.remove(&at));
                }
                at += 1;
                Ok(())
            })?;
        }
        // Their numbers have to be free, and below one that is in use: a launcher that is running never gives such a one again. After a crash there may be
        // nothing left with such a number. This launcher gives only higher ones since `highest`.
        let last: i64 = self.step.query_row("SELECT max(coalesce(max(id), 0), 0) FROM entry", [], |r| r.get(0)).map_err(text)?;
        let (n, mut free) = (missing.len() as i64, true);
        at = 0;
        kept.each("gone", |names, row| {
            at += 1;
            if missing.contains(&(at - 1)) {
                let id = &row[place(names, "id")?];
                free &= matches!(id, Value::Integer(id) if *id <= last || crash)
                    && !has("SELECT 1 FROM entry WHERE id = ?1 AND id NOT IN (SELECT n FROM temp.going)", std::slice::from_ref(id))?;
            }
            Ok(())
        })?;
        let mut next = self.below(n)?;
        let gone = self.delete("entry", "id", &self.entries)?;
        at = 0;
        kept.each("gone", |names, mut row| {
            at += 1;
            if !missing.contains(&(at - 1)) {
                return Ok(());
            }
            let id = place(names, "id")?;
            if !free {
                row[id] = Value::Integer(next);
                next += 1;
            }
            let mut put = self.step.prepare_cached(&insert("INSERT INTO", "entry", names)).map_err(text)?;
            put.execute(params_from_iter(&row)).map_err(text)?;
            self.comes(&row[id])
        })?;
        self.came("id IN (SELECT n FROM temp.coming)")?;
        Ok((gone > 0 || n > 0).then_some(n as usize))
    }

    fn typed_before(&self, kept: &Rows) -> Result<Option<usize>, String> {
        self.step.execute_batch(GOING).map_err(text)?;
        kept.each("came", |_, row| {
            // One that was typed again since has another number.
            let mut find = self.step.prepare_cached("SELECT 1 FROM typed WHERE n = ?1 AND line = ?2").map_err(text)?;
            let ours = find.exists(params_from_iter(&row)).map_err(text)?;
            if let (true, Some(Value::Integer(n))) = (ours, row.first()) { self.goes(*n) } else { Ok(()) }
        })?;
        let gone = self.delete("typed", "n", &self.typed)?;
        let mut back = 0;
        kept.each("gone", |names, row| {
            // One that was typed since stays where it is now: no number is ever given twice here.
            let mut put = self.step.prepare_cached(&insert("INSERT OR IGNORE INTO", "typed", names)).map_err(text)?;
            let n = put.execute(params_from_iter(&row)).map_err(text)?;
            back += n;
            if n > 0 { self.comes(&row[0]) } else { Ok(()) }
        })?;
        self.came_typed("n IN (SELECT n FROM temp.coming)")?;
        Ok((gone > 0 || back > 0).then_some(back))
    }
}

/// One step in the database. `work` has written down everything that goes when `also` is called, just before it counts. If that fails, nothing has
/// changed.
fn change<T>(
    state: &Path,
    keep: &Keep,
    [entries, typed]: [bool; 2],
    work: impl FnOnce(&Change) -> Result<T, String>,
    also: impl FnOnce() -> Result<(), String>,
) -> Result<T, String> {
    let nowhere = || "there is no log here that can be written".to_string();
    let mut db = open(state, OpenFlags::SQLITE_OPEN_READ_WRITE)?.ok_or_else(nowhere)?;
    db.execute_batch("PRAGMA secure_delete = ON; PRAGMA synchronous = FULL; PRAGMA temp_store = MEMORY").map_err(text)?;
    let step = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(text)?;
    let rows = |wanted: bool, name: &str| if wanted { keep.rows(name) } else { Ok(None) };
    super::undo::in_place_of_a_failed_one(&step).map_err(text)?;
    let change = Change { step: &step, entries: rows(entries, KEPT_ENTRIES)?, typed: rows(typed, KEPT_LINES)? };
    let done = work(&change)?;
    change.done()?;
    also()?;
    drop(change);
    super::undo::step("commit", &state.join(DATABASE)).map_err(|e| e.to_string())?;
    step.commit().map_err(text)?;
    // What was deleted would stay readable in the file beside it. If the other connection is just reading, it does this later.
    let _ = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    Ok(done)
}

/// Take the place of what is there, in one step, but for what no backup may have: that stays. Returns how many came, and how many couldn't be read
/// or must not be kept.
pub fn restore(
    state: &Path,
    folder: &Path,
    [entries, typed]: [bool; 2],
    keep: &Keep,
    also: impl FnOnce() -> Result<(), String>,
) -> Result<([usize; 2], usize), String> {
    let work = |log: &Change| {
        let (came, bad) = if entries { log.entries_of(folder)? } else { (0, 0) };
        let (lines, worse) = if typed { log.typed_of(folder)? } else { (0, 0) };
        Ok(([came, lines], bad + worse))
    };
    change(state, keep, [entries, typed], work, also)
}

/// The highest number of an entry that `restore` has kept. Nothing new may get it, or it would take the place of that one when it is back.
pub fn highest(from: &Path) -> Result<Option<i64>, String> {
    let mut highest = None;
    if let Some(kept) = Rows::open(&from.join(KEPT_ENTRIES))? {
        kept.each("gone", |names, row| {
            let id = names.iter().zip(&row).find_map(|(name, value)| if name == "\"id\"" { Some(value) } else { None });
            highest = highest.max(if let Some(Value::Integer(id)) = id { Some(*id) } else { None });
            Ok(())
        })?;
    }
    Ok(highest)
}

/// What `restore` or this has kept comes back, exactly. What was written since stays. Returns how many entries and lines came back, or None where
/// nothing was different or nothing is kept any more.
pub fn undo(state: &Path, from: &Path, keep: &Keep, also: impl FnOnce() -> Result<(), String>) -> Result<[Option<usize>; 2], String> {
    let kept = [Rows::open(&from.join(KEPT_ENTRIES))?, Rows::open(&from.join(KEPT_LINES))?];
    let [entries, typed] = &kept;
    let work = |log: &Change| {
        let entries = entries.as_ref().map(|kept| log.entries_before(kept, keep.is_after_a_crash())).transpose()?.flatten();
        Ok([entries, typed.as_ref().map(|kept| log.typed_before(kept)).transpose()?.flatten()])
    };
    change(state, keep, [entries.is_some(), typed.is_some()], work, also)
}

/// A typed line that can come back.
fn usable(line: &str) -> Option<String> {
    let line = plain(line);
    (!holds_key(&line) && !line.trim().is_empty() && line.len() <= LONGEST_LINE).then_some(line)
}

/// A typed line as the prompt gives it: it can have several lines, but nothing that nobody sees.
fn plain(line: &str) -> String {
    line.split('\n').map(clean).collect::<Vec<_>>().join("\n")
}

/// An entry that only shows something. A row of a list could run any line or lead to any file, and it may say something else than it does.
fn tame(e: Entry, now: i64) -> Entry {
    let cut = |text: &str| plain(&text.chars().take(LONGEST_LINE).collect::<String>());
    let word = |text: &str| clean(&text.chars().take(200).collect::<String>());
    let source = match e.source {
        Source::Plugin { id, why } => Source::Plugin { id: word(&id), why: word(&why) },
        Source::App { id, name } => Source::App { id: word(&id), name: word(&name) },
        other => other,
    };
    let state = match e.state {
        State::Failed(why) => State::Failed(cut(&why)),
        State::Running => State::Stopped,
        other => other,
    };
    let blocks = e.blocks.into_iter().take(BLOCKS).map(tame_block).collect();
    Entry { id: 0, at: e.at.clamp(0, now), input: cut(&e.input), source, state, blocks }
}

fn tame_block(block: Block) -> Block {
    let most = crate::engine::MAX_LINES;
    let line = |l: Line| Line(l.0.into_iter().map(|s| Span { text: clean(&s.text), ..s }).collect());
    let row = |r: Vec<String>| r.iter().take(100).map(|t| clean(t)).collect::<Vec<_>>();
    match block {
        Block::Text(l) => Block::Text(l.into_iter().take(most).map(line).collect()),
        Block::Output(l) => Block::Output(l.into_iter().take(most).map(line).collect()),
        Block::Big(t) => Block::Big(clean(&t)),
        Block::Progress { value, label } => {
            Block::Progress { value: if value.is_finite() { value.clamp(0., 1.) } else { 0. }, label: clean(&label) }
        }
        Block::Table { head, rows } => Block::Table { head: row(head), rows: rows.into_iter().take(most).map(row).collect() },
        Block::List(items) => Block::List(items.into_iter().take(1000).map(tame_item).collect()),
        // The window would read the file.
        Block::Image(path) => Block::Text(vec![Line::plain(&path.display().to_string())]),
    }
}

fn tame_item(item: Item) -> Item {
    let title = clean(&item.title);
    Item {
        id: clean(&item.id),
        subtitle: clean(&item.subtitle),
        icon: Icon::Builtin("history".into()),
        kind: crate::Kind::History,
        matched: vec![],
        score: 0,
        action: Action::Copy(title.clone()),
        more: vec![],
        choice: Default::default(),
        provider: String::new(),
        title,
    }
}
