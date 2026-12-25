//! The log and the history in a backup: one line of JSON for each entry and each typed line, the oldest first. So everybody can read them without
//! the launcher, and coming back they are only text that is read with care, and no database of a stranger that SQLite would have to open.
//!
//! This uses a connection of its own. The launcher that writes the log goes on meanwhile, also when it is another one than this.
use crate::entry::{Block, Entry, Line, Source, Span, State, clean};
use crate::secrets::holds_key;
use crate::{Action, Icon, Item};
use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

pub const ENTRIES: &str = "log.jsonl";
pub const LINES: &str = "history.jsonl";
const DATABASE: &str = "log.db";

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

/// Everything as it is in one moment. What still runs isn't in it, and neither are notifications of other apps: those are the words of others,
/// and the user agreed to keep them here, not to take them along. What has a key for 2FA codes in it is only here because an older launcher
/// kept it.
pub fn save(state: &Path, folder: &Path) -> Result<(), String> {
    let Some(mut db) = open(state, OpenFlags::SQLITE_OPEN_READ_ONLY)? else { return Ok(()) };
    let db = db.transaction().map_err(text)?;
    let mut entries = db.prepare("SELECT id, at, input, source, state, blocks FROM entry ORDER BY id").map_err(text)?;
    let mut rows = entries.query([]).map_err(text)?;
    let mut put = lines(&folder.join(ENTRIES))?;
    while let Some(r) = rows.next().map_err(text)? {
        let part = |i| r.get_ref(i).ok().and_then(|v| v.as_str().ok());
        let entry = || {
            Some(Entry {
                id: r.get(0).ok()?,
                at: r.get(1).ok()?,
                input: r.get(2).ok()?,
                source: serde_json::from_str(part(3)?).ok()?,
                state: serde_json::from_str(part(4)?).ok()?,
                blocks: serde_json::from_str(part(5)?).ok()?,
            })
        };
        if let Some(e) = entry().filter(|e| e.state != State::Running && !matches!(e.source, Source::App { .. })) {
            let line = serde_json::to_string(&e).map_err(|e| e.to_string())?;
            if !holds_key(&line) && !holds_key(&e.text()) {
                put(&line)?;
            }
        }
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

/// How many there are in this folder, and here: entries and typed lines. None: there is no such file.
pub fn count(state: &Path, folder: &Path) -> Result<[(Option<usize>, usize); 2], String> {
    let mut here = [0; 2];
    if let Some(db) = open(state, OpenFlags::SQLITE_OPEN_READ_ONLY)? {
        let sql = ["SELECT count(*) FROM entry", "SELECT count(*) FROM typed"];
        for (n, sql) in here.iter_mut().zip(sql) {
            *n = db.query_row(sql, [], |r| r.get::<_, i64>(0)).map_err(text)?.max(0) as usize;
        }
    }
    let count = |name: &str, longest| -> Result<Option<usize>, String> {
        let (path, mut n) = (folder.join(name), 0);
        if !path.is_file() {
            return Ok(None);
        }
        let mut one = || {
            n += 1;
            Ok(())
        };
        match name {
            ENTRIES => read::<Entry>(&path, longest, |_| one())?,
            _ => read::<String>(&path, longest, |_| one())?,
        };
        Ok(Some(n))
    };
    Ok([(count(ENTRIES, MOST_ENTRIES)?, here[0]), (count(LINES, MOST_LINES)?, here[1])])
}

/// Take the place of what is there, in one step. What runs stays. `also` is done just before it counts, and if that fails nothing has changed.
/// Returns how many came, and how many couldn't be read or must not be kept.
pub fn restore(
    state: &Path,
    folder: &Path,
    entries: bool,
    typed: bool,
    also: impl FnOnce() -> Result<(), String>,
) -> Result<([usize; 2], usize), String> {
    let nowhere = || "there is no log here that can be written".to_string();
    let mut db = open(state, OpenFlags::SQLITE_OPEN_READ_WRITE)?.ok_or_else(nowhere)?;
    db.execute_batch("PRAGMA secure_delete = ON; PRAGMA synchronous = FULL").map_err(text)?;
    let step = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(text)?;
    let (mut came, mut bad, mut keys) = ([0; 2], 0, 0);
    let json = |value: serde_json::Result<String>| value.map_err(|e| e.to_string());
    if entries {
        // Below every number that was ever given here, or a launcher that is running would use one of them again, and the new entry would take
        // its place. So they count down: numbers below zero are as good as others.
        let lowest: i64 = step.query_row("SELECT min(coalesce(min(id), 1), 1) FROM entry", [], |r| r.get(0)).map_err(text)?;
        let all = {
            let mut n = 0;
            read::<Entry>(&folder.join(ENTRIES), MOST_ENTRIES, |_| {
                n += 1;
                Ok(())
            })?;
            n
        };
        let mut id = lowest.checked_sub(all).ok_or("the log has no numbers left")?;
        step.execute("DELETE FROM entry WHERE state != ?1", [json(serde_json::to_string(&State::Running))?]).map_err(text)?;
        let now = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_millis() as i64;
        let mut put = step
            .prepare("INSERT INTO entry (id, at, input, source, state, blocks, size) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)")
            .map_err(text)?;
        bad += read::<Entry>(&folder.join(ENTRIES), MOST_ENTRIES, |e| {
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
            came[0] += 1;
            Ok(())
        })?;
    }
    if typed {
        step.execute("DELETE FROM typed", []).map_err(text)?;
        let mut put = step.prepare("INSERT OR REPLACE INTO typed (line) VALUES (?1)").map_err(text)?;
        bad += read::<String>(&folder.join(LINES), MOST_LINES, |line| {
            let line = plain(&line);
            if holds_key(&line) {
                keys += 1;
            } else if !line.trim().is_empty() && line.len() <= LONGEST_LINE {
                put.execute([&line]).map_err(text)?;
                came[1] += 1;
            }
            Ok(())
        })?;
    }
    also()?;
    step.commit().map_err(text)?;
    // What was deleted would stay readable in the file beside it. If the other connection is just reading, it does this later.
    let _ = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    Ok((came, bad + keys))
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
