//! `db`: the plugin's own database. SQLite runs here in the sandbox, because the SQL and the file come from strangers. The file is in memory;
//! the launcher keeps its pages and sends those that another run has changed. A statement that changes something, or a transaction, has a
//! turn: nobody else changes the database until it is done.
use crate::{check_time, io::ask as send};
use launcher_wire::pages::{self, News};
use rusqlite::hooks::{AuthAction, Authorization};
use rusqlite::types::{Value as Sql, ValueRef};
use rusqlite::{Connection, ErrorCode, MAIN_DB, Statement, ffi};
use serde_json::{Map, Value as Json};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};

/// What a query returns at most.
const ROWS: usize = 10_000;
const BYTES: usize = 8 << 20;
/// The lists of values in one batch.
const LISTS: usize = 100_000;
/// SQLite may use this much memory, with the file. Its file can be twice in memory while it grows.
const MEMORY: usize = 64 << 20;
/// How often a change begins again, because the launcher in another session was quicker.
const TRIES: usize = 10;

/// A list of values for one run of a statement.
pub struct Values {
    pub list: Vec<Json>,
    /// Lua can't tell a list that ends with nil from a shorter one. What is missing is NULL then.
    pub open: bool,
}

struct Base {
    db: Connection,
    /// The file as the launcher has it.
    saved: Vec<u8>,
    version: u64,
    /// The plugin is in a transaction.
    open: bool,
}

thread_local! {
    static BASE: RefCell<Option<Base>> = const { RefCell::new(None) };
}
/// BEGIN and the like are for us only.
static OURS: AtomicBool = AtomicBool::new(false);

/// `query`, `exec`, `batch`, `size`, `begin`, `commit` and `rollback`. `whole`: the highest whole number that the language can hold.
pub fn call(what: &str, sql: &str, lists: &[Values], whole: i64) -> Result<Json, String> {
    BASE.with_borrow_mut(|base| {
        if base.is_none() {
            *base = Some(Base::new()?);
        }
        let base = base.as_mut().expect("just made");
        match what {
            "query" => base.query(sql, one(lists), whole),
            "exec" => base.change(|db| db.exec(sql, one(lists))),
            "batch" => base.change(|db| db.batch(sql, lists)),
            "size" => {
                if !base.open {
                    base.read(false)?;
                }
                base.size().map(Json::from)
            }
            "begin" if base.open => Err("a transaction can't be inside another one".into()),
            "begin" => base.begin().map(|()| Json::Null),
            "commit" if base.open => match base.commit()? {
                true => Ok(Json::Null),
                // What the function did besides can't be done again.
                false => Err("a launcher in another session changed the database in this moment. Nothing was kept, so try again".into()),
            },
            "rollback" if base.open => base.rollback().map(|()| Json::Null),
            _ => Err("there is no transaction".into()),
        }
    })
    .inspect(|_| check_time())
}

/// A transaction that is still open when an event ends, because the plugin left it in the middle, keeps nothing.
pub fn settle() {
    BASE.with_borrow_mut(|base| {
        if let Some(base) = base.as_mut().filter(|b| b.open)
            && base.rollback().is_err()
        {
            base.version = 0; // Read all of it again.
        }
    });
}

fn one(lists: &[Values]) -> &Values {
    static NONE: Values = Values { list: vec![], open: true };
    lists.first().unwrap_or(&NONE)
}

fn ask(parts: &[&[u8]]) -> Result<Vec<u8>, String> {
    send(launcher_wire::PAGES, parts)
}

/// Random bytes from the kernel. SQLite's own function opens a file for them, and that ends this process.
unsafe extern "C" fn random(_: *mut ffi::sqlite3_vfs, length: std::ffi::c_int, out: *mut std::ffi::c_char) -> std::ffi::c_int {
    // Not `libc::getrandom`: that one uses more system calls than the sandbox allows.
    // SAFETY: SQLite gives a buffer of this length.
    let got = unsafe { libc::syscall(libc::SYS_getrandom, out, length as usize, 0) };
    got.max(0) as std::ffi::c_int
}

fn text(e: rusqlite::Error) -> String {
    match e {
        rusqlite::Error::MultipleStatement => "one statement at a time".into(),
        rusqlite::Error::SqliteFailure(e, _) if e.code == ErrorCode::DiskFull => {
            format!("the database is full: it may have {} MB", (pages::MOST as usize * pages::SIZE) >> 20)
        }
        rusqlite::Error::SqliteFailure(e, _) if e.code == ErrorCode::OutOfMemory => "this needs too much memory".into(),
        rusqlite::Error::SqliteFailure(e, _) if e.code == ErrorCode::AuthorizationForStatementDenied => NOT_HERE.into(),
        rusqlite::Error::SqliteFailure(_, Some(text)) => text,
        // Without the statement: it can be long.
        rusqlite::Error::SqlInputError { msg, .. } => msg,
        e => e.to_string(),
    }
}
const NOT_HERE: &str =
    "this statement can't be used here. For BEGIN and COMMIT there is db.transaction, and of the PRAGMAs there are only a few";

/// Nothing here protects the launcher: that is what the sandbox is for. It keeps the plugin from what can't work, or would be gone later.
fn may(action: &AuthAction) -> bool {
    match action {
        AuthAction::Transaction { .. } | AuthAction::Savepoint { .. } => OURS.load(Ordering::Relaxed),
        // Ours is how SQLite takes a new file.
        AuthAction::Attach { .. } | AuthAction::Detach { .. } => OURS.load(Ordering::Relaxed),
        // Full text search asks for these.
        AuthAction::Pragma { pragma_name: "page_size" | "data_version", pragma_value: None } => true,
        AuthAction::Pragma { pragma_name, .. } => {
            let known = [
                "user_version", "foreign_keys", "table_info", "table_xinfo", "table_list", "index_list", "index_info", "index_xinfo",
                "foreign_key_list", "foreign_key_check", "integrity_check", "quick_check",
            ];
            OURS.load(Ordering::Relaxed) || known.contains(&pragma_name.to_ascii_lowercase().as_str())
        }
        _ => true,
    }
}

/// Something that only we may do.
fn as_ours<T>(work: impl FnOnce() -> rusqlite::Result<T>) -> Result<T, String> {
    OURS.store(true, Ordering::Relaxed);
    let done = work().map_err(text);
    OURS.store(false, Ordering::Relaxed);
    done
}
fn ours(db: &Connection, sql: &str) -> Result<(), String> {
    as_ours(|| db.execute_batch(sql))
}

impl Base {
    fn new() -> Result<Base, String> {
        // SAFETY: no name means the default one, which is there from the first call on and stays. Nobody else uses SQLite now, because there is
        // only this thread. `random` has the type that the field wants.
        unsafe {
            let vfs = ffi::sqlite3_vfs_find(std::ptr::null());
            if vfs.is_null() {
                return Err("SQLite doesn't start".into());
            }
            (*vfs).xRandomness = Some(random);
        }
        let mut db = Connection::open_in_memory().map_err(text)?;
        db.execute_batch(&format!(
            "PRAGMA temp_store = MEMORY; PRAGMA hard_heap_limit = {MEMORY}; PRAGMA user_version = 1; PRAGMA user_version = 0"
        ))
        .map_err(text)?;
        // The first page of an empty file.
        let saved = db.serialize(MAIN_DB).map_err(text)?.to_vec();
        db.authorizer(Some(|c: rusqlite::hooks::AuthContext| if may(&c.action) { Authorization::Allow } else { Authorization::Deny }))
            .map_err(text)?;
        db.progress_handler(
            1000,
            Some(|| {
                check_time();
                false
            }),
        )
        .map_err(text)?;
        let mut base = Base { db, saved, version: 0, open: false };
        base.load()?;
        // As it is everywhere but in this build of SQLite.
        ours(&base.db, "PRAGMA foreign_keys = OFF")?;
        Ok(base)
    }

    /// In bytes, with what a transaction has added.
    fn size(&self) -> Result<usize, String> {
        let pages = as_ours(|| self.db.query_row("PRAGMA page_count", [], |r| r.get::<_, u32>(0)))?;
        Ok(if self.version == 0 && !self.open { 0 } else { pages as usize * pages::SIZE })
    }

    /// Take what the launcher has.
    fn load(&mut self) -> Result<(), String> {
        as_ours(|| self.db.deserialize_read_exact(MAIN_DB, &self.saved[..], self.saved.len(), false))?;
        // These belong to the file that is open.
        ours(&self.db, &format!("PRAGMA max_page_count = {}; PRAGMA journal_mode = MEMORY", pages::MOST))
    }

    /// What another run has changed since. `turn`: wait for ours, too.
    fn read(&mut self, turn: bool) -> Result<(), String> {
        let (mut last, mut found, mut what) = (0u32, None, if turn { pages::TURN } else { pages::READ });
        loop {
            let answer = ask(&[&[what], &self.version.to_le_bytes(), &last.to_le_bytes()])?;
            what = pages::READ;
            let news = News::read(&answer).ok_or("the launcher sent half a page")?;
            if news.version == self.version {
                return Ok(());
            }
            if news.count == 0 {
                return Err("the database isn't there any more".into());
            }
            if found.is_some_and(|v| v != news.version) {
                // Changed again in the middle, so from the beginning. All that is newer than our version comes once more.
                (last, found) = (0, None);
                continue;
            }
            found = Some(news.version);
            let rows = pages::split(news.pages).filter(|_| news.count <= pages::MOST).ok_or("the launcher sent half a page")?;
            let length = news.count as usize * pages::SIZE;
            self.saved.try_reserve_exact(length.saturating_sub(self.saved.len())).map_err(|_| "this needs too much memory")?;
            self.saved.resize(length, 0);
            for (n, page) in rows.iter().filter(|(n, _)| *n <= news.count) {
                let at = (*n as usize - 1) * pages::SIZE;
                self.saved[at..at + pages::SIZE].copy_from_slice(*page);
                last = *n;
            }
            if !news.more || rows.is_empty() {
                self.version = news.version;
                return self.load();
            }
        }
    }

    /// Give the launcher what has changed, and the turn back. False: it wasn't the newest version any more, and now it is.
    fn write(&mut self) -> Result<bool, String> {
        let new = as_ours(|| self.db.serialize(MAIN_DB))?;
        let same = |n: usize, page: &[u8; pages::SIZE]| self.saved.get(n * pages::SIZE..(n + 1) * pages::SIZE) == Some(&page[..]);
        let changed: Vec<usize> =
            new.as_chunks::<{ pages::SIZE }>().0.iter().enumerate().filter(|(n, page)| !same(*n, page)).map(|(n, _)| n).collect();
        if changed.is_empty() && new.len() == self.saved.len() {
            drop(new);
            return self.leave().map(|()| true);
        }
        let count = (new.len() / pages::SIZE) as u32;
        let rows = |all: &[usize]| {
            let mut out = Vec::with_capacity(all.len() * pages::ROW);
            for n in all {
                out.extend_from_slice(&(*n as u32 + 1).to_le_bytes());
                out.extend_from_slice(&new[n * pages::SIZE..(n + 1) * pages::SIZE]);
            }
            out
        };
        let send = || {
            if changed.len() > pages::CHANGED {
                return Err(format!("one change can write {} MB at most. Do it in several", (pages::CHANGED * pages::SIZE) >> 20));
            }
            let mut parts = changed.chunks(pages::TO_HOST).peekable();
            loop {
                let rows = rows(parts.next().unwrap_or_default());
                if parts.peek().is_none() {
                    return ask(&[&[pages::KEEP], &self.version.to_le_bytes(), &count.to_le_bytes(), &rows]);
                }
                ask(&[&[pages::WRITE], &rows])?;
            }
        };
        let kept = send().map(|a| a.first_chunk::<8>().map_or(0, |v| u64::from_le_bytes(*v)));
        match kept {
            Ok(version) if version > 0 => {
                self.saved.resize(new.len(), 0);
                for n in changed {
                    let at = n * pages::SIZE;
                    self.saved[at..at + pages::SIZE].copy_from_slice(&new[at..at + pages::SIZE]);
                }
                self.version = version;
                Ok(true)
            }
            other => {
                self.leave()?;
                self.load()?;
                other.map(|_| false)
            }
        }
    }

    fn leave(&self) -> Result<(), String> {
        ask(&[&[pages::LEAVE]]).map(drop)
    }

    fn begin(&mut self) -> Result<(), String> {
        self.read(true)?;
        ours(&self.db, "BEGIN").inspect(|()| self.open = true).or_else(|e| self.leave().and(Err(e)))
    }
    fn commit(&mut self) -> Result<bool, String> {
        self.open = false;
        match ours(&self.db, "COMMIT") {
            Ok(()) => self.write(),
            Err(e) => {
                ours(&self.db, "ROLLBACK").and_then(|()| self.leave())?;
                Err(e)
            }
        }
    }
    fn rollback(&mut self) -> Result<(), String> {
        self.open = false;
        // SQLite may have done it already, after an error that it couldn't undo otherwise.
        let done = if self.db.is_autocommit() { Ok(()) } else { ours(&self.db, "ROLLBACK") };
        done.and(self.leave())
    }

    /// Something that may change the database: all of it, or nothing. In a transaction of the plugin it is one step of that.
    fn change(&mut self, work: impl Fn(&Connection) -> Result<Json, String>) -> Result<Json, String> {
        if self.open {
            self.goes_on()?;
            return whole(&self.db, work);
        }
        for _ in 0..TRIES {
            self.read(true)?;
            // Without a transaction around it, because PRAGMA foreign_keys does nothing in one. `work` makes its own if it has many steps.
            let done = whole(&self.db, &work);
            match done {
                Err(e) => return self.leave().and(Err(e)),
                Ok(value) if self.write()? => return Ok(value),
                Ok(_) => {}
            }
        }
        Err("a launcher in another session is changing the database all the time. Try again".into())
    }

    /// After some errors SQLite has ended the transaction. What comes then would stay although the plugin thinks that it doesn't.
    fn goes_on(&self) -> Result<(), String> {
        if self.db.is_autocommit() { Err("the transaction has ended with an error".into()) } else { Ok(()) }
    }

    fn query(&mut self, sql: &str, values: &Values, highest: i64) -> Result<Json, String> {
        if !self.open {
            self.read(false)?;
            if !self.db.prepare(sql).map_err(text)?.readonly() {
                return self.change(|db| rows(db, sql, values, highest)); // “INSERT … RETURNING”
            }
        } else {
            self.goes_on()?;
        }
        rows(&self.db, sql, values, highest)
    }
}

/// All of it or nothing, whether or not there is a transaction around it.
fn whole(db: &Connection, work: impl Fn(&Connection) -> Result<Json, String>) -> Result<Json, String> {
    if db.is_autocommit() {
        return work(db);
    }
    ours(db, "SAVEPOINT step")?;
    match work(db) {
        Ok(value) => ours(db, "RELEASE step").map(|()| value),
        Err(e) if db.is_autocommit() => Err(e), // Everything is undone already.
        Err(e) => ours(db, "ROLLBACK TO step; RELEASE step").and(Err(e)),
    }
}

trait Statements {
    fn exec(&self, sql: &str, values: &Values) -> Result<Json, String>;
    fn batch(&self, sql: &str, lists: &[Values]) -> Result<Json, String>;
}

impl Statements for Connection {
    fn exec(&self, sql: &str, values: &Values) -> Result<Json, String> {
        let mut s = self.prepare(sql).map_err(text)?;
        bind(&mut s, values)?;
        let (all, last) = (self.total_changes(), self.last_insert_rowid());
        // Rows that it returns are for `query`.
        let mut rows = s.raw_query();
        while rows.next().map_err(text)?.is_some() {}
        drop(rows);
        let changes = if self.total_changes() == all { 0 } else { self.changes() };
        let id = Some(self.last_insert_rowid()).filter(|id| changes > 0 && (*id != last || starts(sql, &["insert", "replace", "with"])));
        Ok(serde_json::json!({ "changes": changes, "id": id }))
    }

    fn batch(&self, sql: &str, lists: &[Values]) -> Result<Json, String> {
        if lists.len() > LISTS {
            return Err(format!("the list can have {LISTS} rows at most"));
        }
        let own = self.is_autocommit();
        if own {
            ours(self, "BEGIN")?;
        }
        let work = || {
            let mut s = self.prepare(sql).map_err(text)?;
            if s.column_count() > 0 {
                return Err("this is for INSERT, UPDATE and DELETE".to_string());
            }
            let before = self.total_changes();
            for (i, values) in lists.iter().enumerate() {
                bind(&mut s, values).and_then(|()| s.raw_execute().map_err(text)).map_err(|e| format!("row {}: {e}", i + 1))?;
            }
            Ok(self.total_changes() - before)
        };
        let done = work().and_then(|n| if own { ours(self, "COMMIT").map(|()| n) } else { Ok(n) });
        if own && done.is_err() && !self.is_autocommit() {
            ours(self, "ROLLBACK")?;
        }
        done.map(Json::from)
    }
}

fn starts(sql: &str, words: &[&str]) -> bool {
    let word: String = sql.trim_start().chars().take_while(char::is_ascii_alphabetic).collect();
    words.contains(&word.to_ascii_lowercase().as_str())
}

fn bind(s: &mut Statement, values: &Values) -> Result<(), String> {
    let (wanted, there) = (s.parameter_count(), values.list.len());
    if there > wanted || (there < wanted && !values.open) {
        return Err(format!("there are {there} values for {wanted} places in the SQL"));
    }
    s.clear_bindings();
    for (i, v) in values.list.iter().enumerate() {
        let value = match v {
            Json::Null => Sql::Null,
            Json::Bool(b) => Sql::Integer(*b as i64),
            Json::Number(n) => n.as_i64().map_or_else(|| Sql::Real(n.as_f64().unwrap_or_default()), Sql::Integer),
            Json::String(s) => Sql::Text(s.clone()),
            _ => return Err(format!("value {} is a list or a table. Store it as text, with json.encode", i + 1)),
        };
        s.raw_bind_parameter(i + 1, value).map_err(text)?;
    }
    Ok(())
}

fn rows(db: &Connection, sql: &str, values: &Values, highest: i64) -> Result<Json, String> {
    let mut s = db.prepare(sql).map_err(text)?;
    bind(&mut s, values)?;
    let names: Vec<String> = s.column_names().map(String::from).collect();
    let mut seen = BTreeSet::new();
    if let Some(twice) = names.iter().find(|n| !seen.insert(*n)) {
        return Err(format!("two columns are called “{twice}”. Give one another name with AS"));
    }
    let (mut all, mut size, mut rows) = (vec![], 0, s.raw_query());
    while let Some(row) = rows.next().map_err(text)? {
        let mut one = Map::new();
        for (i, name) in names.iter().enumerate() {
            let value = match row.get_ref(i).map_err(text)? {
                ValueRef::Null => Json::Null,
                ValueRef::Integer(n) if n.unsigned_abs() > highest as u64 => {
                    return Err(format!("“{name}” has a number that is too long for JavaScript. Ask for CAST({name} AS TEXT)"));
                }
                ValueRef::Integer(n) => n.into(),
                ValueRef::Real(n) => n.into(),
                ValueRef::Text(t) => String::from_utf8_lossy(t).into(),
                ValueRef::Blob(_) => return Err(format!("“{name}” holds bytes and no text. Ask for hex({name})")),
            };
            size += name.len() + 16 + value.as_str().map_or(0, str::len);
            one.insert(name.clone(), value);
        }
        all.push(Json::Object(one));
        if all.len() > ROWS || size > BYTES {
            return Err(format!("this has more than {ROWS} rows or {} MB. Add a LIMIT, or ask for fewer columns", BYTES >> 20));
        }
    }
    Ok(all.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What needs no launcher.
    #[test]
    fn an_empty_one() {
        let base = Base::new().unwrap();
        assert_eq!((base.size(), base.saved.len()), (Ok(0), pages::SIZE));
        let one = |sql: &str| base.db.exec(sql, &Values { list: vec![], open: false });
        assert_eq!(one("CREATE TABLE t (a)"), Ok(serde_json::json!({ "changes": 0, "id": null })));
        assert!(one("PRAGMA journal_mode = WAL").is_err() && one("BEGIN").is_err() && one("PRAGMA user_version = 3").is_ok());
    }
}
