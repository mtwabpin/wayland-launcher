//! Everything the launcher remembers about plugins, in one SQLite file: what the user agreed to, settings, the plugins' own data,
//! saved answers from the web, when timers ran, and a short log for each plugin.
use crate::manifest::Permissions;
use launcher_core::EntryId;
use launcher_wire::pages;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How much a plugin may store, and how much of the web is kept for it.
pub const STORE_LIMIT: usize = 5 << 20;
const CACHE_LIMIT: usize = 5 << 20;
/// The part of it that is only in memory.
const BRIEF_LIMIT: usize = 1 << 20;
const LOG_LINES: usize = 500;
/// The dates that a plugin has in `agenda`, and their bytes.
pub const DATES: usize = 4000;
pub const DATES_SIZE: usize = 4 << 20;
/// Runs that a plugin has planned, and the seconds between two of them.
pub const PLANS: usize = 50;
/// The words of a command that a date can start.
pub const WORDS: usize = 100;
pub const APART: i64 = 60;
/// So long a planned run belongs to the launcher that has started it. After that it was killed, and somebody starts it again.
const LEASE: i64 = 300;
/// The name for the last planned run among the timers. No timer can have it.
const PLANNED: &str = "schedule!";

/// What the user decided about one plugin.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    /// Not switched off. Without `agreed` it means that the plugin was on until something ended that.
    pub on: bool,
    /// What the plugin asked for when the user agreed. None: the user hasn't been asked yet.
    pub agreed: Option<Permissions>,
    /// The permissions that are switched on, by name.
    pub allowed: BTreeSet<String>,
    /// Those that the user was asked for and left off, by name, also if the plugin doesn't ask for them any more. They allow nothing: they are only
    /// off when it asks again. A choice from before this was kept has none, so use `left_off`.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub off: BTreeSet<String>,
    /// Folders the user chose for the files permission.
    pub folders: Vec<PathBuf>,
    /// The keys that the user typed for it, by name, and the site that each goes to. The keys themselves are in the keyring.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub keys: BTreeMap<String, String>,
    /// Failed runs in a row.
    pub failures: u32,
    /// Too many of them: it stays off until the user switches it on again.
    pub paused: bool,
    /// Whose choice and data this is. A plugin from another folder gets nothing of it, whatever it calls itself.
    pub place: Option<PathBuf>,
    /// Which folder it was, because another one can lie at the same place later.
    pub folder: String,
}

/// A day that a plugin has put into `agenda`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Date {
    pub id: String,
    pub title: String,
    /// "2026-12-24"
    pub day: String,
    /// "18:30". Empty: the whole day.
    pub at: String,
    pub note: String,
    pub todo: bool,
    /// The command of the plugin that Enter starts. Empty: nothing.
    #[serde(deserialize_with = "crate::saved::few::<_, _, WORDS>")]
    pub run: Vec<String>,
}

/// A run that a plugin has planned.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub name: String,
    /// In seconds since 1970.
    pub at: i64,
    /// As JSON.
    pub data: String,
    /// Who has started it. Not 0.
    token: i64,
}

pub struct Db(Mutex<Connection>);
/// The same in the middle of a step. What a plugin has stored is only here, so that whoever wants it sees first whose it is: `Host::keep`.
pub struct Step<'a>(pub(crate) &'a Connection);

fn text(e: rusqlite::Error) -> String {
    match e.sqlite_error_code() {
        Some(rusqlite::ErrorCode::DatabaseBusy) => "the plugins of another session are storing something all the time. Try again".into(),
        _ => format!("the plugin database: {e}"),
    }
}

fn now() -> i64 {
    std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_secs() as i64
}

/// The same rights as the file of the log.
fn only_mine(path: &Path) -> std::io::Result<()> {
    OpenOptions::new().write(true).create(true).truncate(false).mode(0o600).open(path)?;
    for end in ["", "-wal", "-shm"] {
        let mut name = path.as_os_str().to_owned();
        name.push(end);
        match std::fs::metadata(&name) {
            Ok(m) if m.permissions().mode() & 0o077 != 0 => std::fs::set_permissions(&name, std::fs::Permissions::from_mode(0o600))?,
            _ => {}
        }
    }
    Ok(())
}

impl Choice {
    /// The user agreed and didn't switch it off.
    pub fn active(&self) -> bool {
        self.on && self.agreed.is_some()
    }
    /// Was the user asked for this permission when they agreed?
    pub fn asked(&self, id: &str) -> bool {
        self.agreed.iter().any(|a| a.wants().iter().any(|w| w.id == id))
    }
    /// Every permission that the user was asked for and left off, now or in an earlier version.
    pub fn left_off(&self) -> BTreeSet<String> {
        let now = self.agreed.iter().flat_map(|a| a.wants()).map(|w| w.id.to_string());
        self.off.iter().cloned().chain(now).filter(|id| !self.allowed.contains(id)).collect()
    }
    /// The user has decided about everything that the plugin `wants`.
    pub fn decide(&mut self, wants: &Permissions, allowed: BTreeSet<String>) {
        self.off = self.left_off();
        (self.agreed, self.allowed) = (Some(wants.clone()), allowed);
        self.off = self.left_off();
        (self.on, self.paused, self.failures) = (true, false, 0);
    }
    /// Nobody has agreed to anything any more, and the plugin has to ask again.
    pub fn ended(self) -> Choice {
        Choice { off: self.left_off(), on: self.on, place: self.place, ..Choice::default() }
    }
}

impl Db {
    /// `None` keeps everything in memory.
    pub fn open(path: Option<&Path>) -> Result<Db, String> {
        let db = match path {
            Some(p) => {
                if let Some(folder) = p.parent() {
                    crate::files::private_folder(folder)?;
                }
                only_mine(p).map_err(|e| format!("{}: {e}", p.display()))?;
                Connection::open(p)
            }
            None => Connection::open_in_memory(),
        };
        let mut db = db.map_err(text)?;
        // Nobody has a turn in SQLite: whoever looks at the right moment is next. Its own way of waiting looks a few times and then every 100 ms, so
        // next to a launcher that writes without a pause this one could wait in vain.
        let mut since = Instant::now();
        let wait = move |tries: i32| {
            if tries == 0 {
                since = Instant::now();
            }
            std::thread::sleep(Duration::from_micros(300 + tries as u64 * 397 % 1000)); // Not in step with the other one.
            since.elapsed() < Duration::from_secs(2)
        };
        db.busy_handler(Some(wait)).map_err(text)?;
        db.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA temp_store = MEMORY;
             CREATE TABLE IF NOT EXISTS choice (plugin TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS linked (folder TEXT PRIMARY KEY, id TEXT NOT NULL DEFAULT '') WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS setting (plugin TEXT, name TEXT, value TEXT NOT NULL, PRIMARY KEY (plugin, name)) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS store (plugin TEXT, key TEXT, value TEXT NOT NULL, PRIMARY KEY (plugin, key)) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS cache (plugin TEXT, key TEXT, at INTEGER NOT NULL, value TEXT NOT NULL, PRIMARY KEY (plugin, key));
             CREATE TABLE IF NOT EXISTS timer (plugin TEXT, name TEXT, last INTEGER NOT NULL, PRIMARY KEY (plugin, name)) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS log (n INTEGER PRIMARY KEY, plugin TEXT NOT NULL, at INTEGER NOT NULL, line TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS notice (n INTEGER PRIMARY KEY, plugin TEXT NOT NULL, entry INTEGER NOT NULL, UNIQUE (plugin, entry));
             CREATE TABLE IF NOT EXISTS base (plugin TEXT PRIMARY KEY, version INTEGER NOT NULL, pages INTEGER NOT NULL) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS page (plugin TEXT, n INTEGER, version INTEGER NOT NULL, data BLOB NOT NULL, PRIMARY KEY (plugin, n));
             CREATE TABLE IF NOT EXISTS turn (plugin TEXT PRIMARY KEY, who INTEGER NOT NULL, until INTEGER NOT NULL) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS agenda (plugin TEXT, id TEXT, day TEXT NOT NULL, todo INTEGER NOT NULL, value TEXT NOT NULL, PRIMARY KEY (plugin, id)) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS later (plugin TEXT, name TEXT, at INTEGER NOT NULL, data TEXT NOT NULL, due INTEGER NOT NULL, taken INTEGER NOT NULL, PRIMARY KEY (plugin, name)) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS keyring (plugin TEXT, name TEXT, PRIMARY KEY (plugin, name)) WITHOUT ROWID;
             CREATE INDEX IF NOT EXISTS log_plugin ON log (plugin, n);",
        )
        .map_err(text)?;
        if db.prepare("SELECT id FROM linked").is_err() {
            db.execute_batch("ALTER TABLE linked ADD COLUMN id TEXT NOT NULL DEFAULT ''").map_err(text)?;
        }
        // An older launcher had one for each plugin.
        let old = |db: &Connection| db.prepare("SELECT entry FROM told").is_ok();
        if old(&db) {
            let step = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(text)?;
            if old(&step) {
                let sql = "INSERT OR IGNORE INTO notice (plugin, entry) SELECT plugin, entry FROM told; DROP TABLE told";
                step.execute_batch(sql).map_err(text)?;
            }
            step.commit().map_err(text)?;
        }
        // For what must not reach the disk. It ends with the launcher.
        db.execute_batch("ATTACH DATABASE ':memory:' AS brief; CREATE TABLE brief.cache (plugin TEXT, key TEXT, at INTEGER NOT NULL, value TEXT NOT NULL, PRIMARY KEY (plugin, key))")
            .map_err(text)?;
        Ok(Db(Mutex::new(db)))
    }

    /// Permissions are in here too, but SQLite does each statement as a whole or not at all, so nothing is ever changed by half.
    fn lock(&self) -> MutexGuard<'_, Connection> {
        launcher_core::lock(&self.0)
    }

    /// All of this or, after an error, nothing. Nothing changes meanwhile: the same user can have a launcher in another session, and that one
    /// waits if this one `writes`.
    pub fn step<T>(&self, writes: bool, work: impl FnOnce(&Step) -> Result<T, String>) -> Result<T, String> {
        self.step_after(|_| Ok(()), writes, work)
    }
    /// The same after a first `look` at something that takes longer. The launcher in the other session doesn't wait for that, or a plugin that
    /// stores without a pause would leave it no turn. In this launcher nobody comes between the two.
    pub fn step_after<T>(
        &self,
        look: impl FnOnce(&Step) -> Result<(), String>,
        writes: bool,
        work: impl FnOnce(&Step) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut db = self.lock();
        look(&Step(&db))?;
        let kind = if writes { TransactionBehavior::Immediate } else { TransactionBehavior::Deferred };
        let step = db.transaction_with_behavior(kind).map_err(text)?;
        let done = work(&Step(&step))?;
        step.commit().map_err(text)?;
        Ok(done)
    }

    /// Everything that was saved until now is on the disk itself, and a power cut can't take it back. Without this it is for some seconds only in the
    /// memory of the computer, see `synchronous`. For the few things that something outside the database goes by.
    pub fn sync(&self) -> Result<(), String> {
        let path = self.lock().path().map(PathBuf::from).filter(|p| !p.as_os_str().is_empty());
        let Some(path) = path else { return Ok(()) }; // Only in memory.
        let mut log = path.clone().into_os_string();
        log.push("-wal");
        // It is the file that counts and not who has it open. SQLite puts no locks on this one, so closing it takes none away.
        let sync = |p: &Path| std::fs::File::open(p).and_then(|f| f.sync_all());
        match sync(Path::new(&log)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("the plugin database: {e}")),
            _ => sync(path.parent().unwrap_or(&path)).map_err(|e| format!("the plugin database: {e}")),
        }
    }

    /// All of this or, after an error, nothing. After it everything is on the disk: usually a power cut can take back what was just written.
    pub fn step_on_disk<T>(&self, work: impl FnOnce(&Step) -> Result<T, String>) -> Result<T, String> {
        let mut db = self.lock();
        db.execute_batch("PRAGMA synchronous = FULL").map_err(text)?;
        let done = (|| {
            let step = db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(text)?;
            let done = work(&Step(&step))?;
            launcher_core::saved::undo::step("commit", Path::new("plugins.sqlite")).map_err(|e| e.to_string())?;
            step.commit().map_err(text)?;
            Ok(done)
        })();
        let _ = db.execute_batch("PRAGMA synchronous = NORMAL");
        done
    }

    // ---------- the user's decisions ----------

    fn read_choice(db: &Connection, plugin: &str) -> Result<Choice, String> {
        let mut q = db.prepare_cached("SELECT value FROM choice WHERE plugin = ?1").map_err(text)?;
        let saved = q.query_row([plugin], |r| r.get::<_, String>(0)).optional().map_err(text)?;
        // Something that can't be understood means: ask again, and say so.
        Ok(saved.map(|s| serde_json::from_str(&s).unwrap_or(Choice { on: true, ..Choice::default() })).unwrap_or_default())
    }
    fn write_choice(db: &Connection, plugin: &str, choice: &Choice) -> Result<(), String> {
        let value = serde_json::to_string(choice).map_err(|e| e.to_string())?;
        db.execute("INSERT OR REPLACE INTO choice VALUES (?1, ?2)", [plugin, &value]).map_err(text).map(drop)
    }
    /// A plugin that nothing is saved about has the default. An error means that nobody knows.
    pub fn saved_choice(&self, plugin: &str) -> Result<Choice, String> {
        Self::read_choice(&self.lock(), plugin)
    }
    /// The same, with nothing allowed after an error.
    pub fn choice(&self, plugin: &str) -> Choice {
        self.saved_choice(plugin).unwrap_or_default()
    }
    pub fn choose(&self, plugin: &str, choice: &Choice) -> Result<(), String> {
        Self::write_choice(&self.lock(), plugin, choice)
    }
    /// `change` gets what is saved now and answers with what to save. None: leave it as it is. It must not use the database.
    pub fn change_choice(&self, plugin: &str, change: impl FnOnce(Choice) -> Option<Choice>) -> Result<(), String> {
        self.step(true, |db| change(db.choice(plugin)?).map_or(Ok(()), |new| Self::write_choice(db.0, plugin, &new)))
    }

    // ---------- what the log says about plugins with trouble ----------

    // By the number of the entry. A second session has a log of its own, where the number means something else or nothing, so each launcher takes
    // out only what it finds in its log.
    pub fn told(&self) -> Vec<(String, EntryId)> {
        let db = self.lock();
        let Ok(mut q) = db.prepare("SELECT plugin, entry FROM notice") else { return vec![] };
        let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)));
        rows.map(|r| r.flatten().collect()).unwrap_or_default()
    }
    /// Returns the others about this plugin: somebody may have written one since `told`. Of two that do this at the same time, the second one sees
    /// the first.
    pub fn tell(&self, plugin: &str, entry: EntryId) -> Vec<EntryId> {
        let tell = |db: &Step| {
            db.0.execute("INSERT OR IGNORE INTO notice (plugin, entry) VALUES (?1, ?2)", params![plugin, entry]).map_err(text)?;
            // Nobody comes back for those of a second session, or of a log that was cleared.
            let old = "DELETE FROM notice WHERE plugin = ?1 AND entry <> ?2 AND n NOT IN (SELECT n FROM notice WHERE plugin = ?1 ORDER BY n DESC LIMIT 8)";
            db.0.execute(old, params![plugin, entry]).map_err(text)?;
            let mut q = db.0.prepare("SELECT entry FROM notice WHERE plugin = ?1 AND entry <> ?2").map_err(text)?;
            let rows = q.query_map(params![plugin, entry], |r| r.get(0)).map_err(text)?;
            Ok(rows.flatten().collect())
        };
        self.step(true, tell).unwrap_or_default()
    }
    pub fn untell(&self, plugin: &str, entry: EntryId) {
        let _ = self.lock().execute("DELETE FROM notice WHERE plugin = ?1 AND entry = ?2", params![plugin, entry]);
    }

    /// The places of all plugins that the user agreed to, by id.
    pub fn places(&self) -> Vec<(String, PathBuf)> {
        let db = self.lock();
        let Ok(mut q) = db.prepare("SELECT plugin, value FROM choice") else { return vec![] };
        let rows = q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)));
        let read = |(id, value): (String, String)| {
            let choice: Choice = serde_json::from_str(&value).ok()?;
            Some((id, choice.agreed.and(choice.place)?))
        };
        rows.map(|r| r.flatten().filter_map(read).collect()).unwrap_or_default()
    }

    /// Folders of plugins outside the launcher's own, and the id that each had when the user added it.
    pub fn linked(&self) -> Vec<(PathBuf, String)> {
        let db = self.lock();
        let Ok(mut q) = db.prepare("SELECT folder, id FROM linked ORDER BY folder") else { return vec![] };
        let rows = q.query_map([], |r| Ok((r.get::<_, String>(0)?.into(), r.get::<_, String>(1)?)));
        rows.map(|r| r.flatten().collect()).unwrap_or_default()
    }
    pub fn link(&self, folder: &Path, id: &str) -> Result<(), String> {
        let folder = folder.to_str().ok_or("the folder's name isn't valid text")?;
        self.lock().execute("INSERT OR REPLACE INTO linked (folder, id) VALUES (?1, ?2)", [folder, id]).map_err(text).map(drop)
    }
    pub fn unlink(&self, folder: &Path) -> Result<(), String> {
        let folder = folder.to_str().ok_or("the folder's name isn't valid text")?;
        self.lock().execute("DELETE FROM linked WHERE folder = ?1", [folder]).map_err(text).map(drop)
    }

    pub fn settings(&self, plugin: &str) -> BTreeMap<String, Value> {
        let db = self.lock();
        let Ok(mut q) = db.prepare_cached("SELECT name, value FROM setting WHERE plugin = ?1") else { return BTreeMap::new() };
        let rows = q.query_map([plugin], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)));
        let read = |(name, value): (String, String)| Some((name, serde_json::from_str(&value).ok()?));
        rows.map(|r| r.flatten().filter_map(read).collect()).unwrap_or_default()
    }
    pub fn set_setting(&self, plugin: &str, name: &str, value: &Value) -> Result<(), String> {
        let sql = "INSERT OR REPLACE INTO setting VALUES (?1, ?2, ?3)";
        self.lock().execute(sql, [plugin, name, &value.to_string()]).map_err(text).map(drop)
    }
}

impl Step<'_> {
    pub fn choice(&self, plugin: &str) -> Result<Choice, String> {
        Db::read_choice(self.0, plugin)
    }

    // ---------- the plugin's own data ----------

    // Values stay JSON text here: read, a short one can take a hundred times as much memory, and only the plugin needs that.
    pub fn get(&self, plugin: &str, key: &str) -> Result<Option<String>, String> {
        let db = self.0;
        let mut q = db.prepare_cached("SELECT value FROM store WHERE plugin = ?1 AND key = ?2").map_err(text)?;
        q.query_row([plugin, key], |r| r.get(0)).optional().map_err(text)
    }

    /// Is there room for `bytes` more, without what is saved under the key that it `replaces`? With many entries that takes milliseconds.
    pub fn room(&self, plugin: &str, replaces: Option<&str>, bytes: usize) -> Result<(), String> {
        let sql = "SELECT COALESCE(SUM(LENGTH(CAST(key AS BLOB)) + LENGTH(CAST(value AS BLOB)) + 64), 0) FROM store WHERE plugin = ?1 AND key IS NOT ?2";
        let used: i64 = self.0.prepare_cached(sql).and_then(|mut q| q.query_row(params![plugin, replaces], |r| r.get(0))).map_err(text)?;
        if used as usize + bytes + 64 > STORE_LIMIT {
            return Err(format!("this plugin's storage is full: it may keep {} MB", STORE_LIMIT >> 20));
        }
        Ok(())
    }
    /// Ask first whether there is `room`.
    pub fn set(&self, plugin: &str, key: &str, value: &str) -> Result<(), String> {
        let mut q = self.0.prepare_cached("INSERT OR REPLACE INTO store VALUES (?1, ?2, ?3)").map_err(text)?;
        q.execute([plugin, key, value]).map_err(text).map(drop)
    }
    /// Add to a list: the value gets a new key, "todo/000000000042", higher than all before it. Ask first whether there is `room`.
    pub fn add(&self, plugin: &str, list: &str, value: &str) -> Result<String, String> {
        let db = self.0;
        let (from, to) = (format!("{list}/"), format!("{list}0")); // "0" comes right after "/".
        // Only keys like ours: after one that the plugin wrote itself the next could be there already.
        let digits = "[0-9]".repeat(12);
        let sql = "SELECT SUBSTR(key, LENGTH(?2) + 1) FROM store WHERE plugin = ?1 AND key > ?2 AND key < ?3 AND SUBSTR(key, LENGTH(?2) + 1) GLOB ?4 ORDER BY key DESC LIMIT 1";
        let last = db.query_row(sql, [plugin, &from, &to, &digits], |r| r.get::<_, String>(0)).optional().map_err(text)?;
        let next = last.and_then(|n| n.parse::<u64>().ok()).unwrap_or(0) + 1;
        if next >= 1_000_000_000_000 {
            return Err(format!("the list “{}” has no number left", launcher_core::entry::clean(list)));
        }
        let key = format!("{from}{next:012}");
        self.set(plugin, &key, value)?;
        Ok(key)
    }
    pub fn remove(&self, plugin: &str, key: &str) -> Result<bool, String> {
        let gone = self.0.execute("DELETE FROM store WHERE plugin = ?1 AND key = ?2", [plugin, key]);
        gone.map(|n| n > 0).map_err(text)
    }
    pub fn keys(&self, plugin: &str, prefix: &str) -> Result<Vec<String>, String> {
        let db = self.0;
        let sql = "SELECT key FROM store WHERE plugin = ?1 AND SUBSTR(key, 1, LENGTH(?2)) = ?2 ORDER BY key";
        let mut q = db.prepare_cached(sql).map_err(text)?;
        let rows = q.query_map([plugin, prefix], |r| r.get(0)).map_err(text)?;
        rows.collect::<rusqlite::Result<_>>().map_err(text)
    }
    /// Keys and values whose key starts with `prefix`, in order.
    pub fn all(&self, plugin: &str, prefix: &str) -> Result<Vec<(String, String)>, String> {
        let db = self.0;
        let sql = "SELECT key, value FROM store WHERE plugin = ?1 AND SUBSTR(key, 1, LENGTH(?2)) = ?2 ORDER BY key";
        let mut q = db.prepare_cached(sql).map_err(text)?;
        let rows = q.query_map([plugin, prefix], |r| Ok((r.get(0)?, r.get(1)?))).map_err(text)?;
        rows.collect::<rusqlite::Result<_>>().map_err(text)
    }

    // ---------- dates for `agenda` ----------

    pub fn set_dates(&self, plugin: &str, dates: &[Date]) -> Result<(), String> {
        let mut q = self.0.prepare_cached("INSERT OR REPLACE INTO agenda VALUES (?1, ?2, ?3, ?4, ?5)").map_err(text)?;
        for d in dates {
            let value = serde_json::to_string(d).map_err(|e| e.to_string())?;
            q.execute(params![plugin, d.id, d.day, d.todo, value]).map_err(text)?;
        }
        let sql = "SELECT COUNT(*), COALESCE(SUM(LENGTH(CAST(value AS BLOB))), 0) FROM agenda WHERE plugin = ?1";
        let (count, size): (usize, usize) =
            self.0.query_row(sql, [plugin], |r| Ok((r.get::<_, u32>(0)? as usize, r.get::<_, u32>(1)? as usize))).map_err(text)?;
        if count > DATES || size > DATES_SIZE {
            return Err(format!("a plugin can have {DATES} dates and {} MB of them at most", DATES_SIZE >> 20));
        }
        Ok(())
    }
    pub fn remove_date(&self, plugin: &str, id: &str) -> Result<bool, String> {
        self.0.execute("DELETE FROM agenda WHERE plugin = ?1 AND id = ?2", [plugin, id]).map(|n| n > 0).map_err(text)
    }
    /// Those of these days, and todos of all days before.
    pub fn dates(&self, plugin: &str, first: &str, last: &str) -> Result<Vec<Date>, String> {
        let sql = "SELECT value FROM agenda WHERE plugin = ?1 AND day <= ?3 AND (day >= ?2 OR todo)";
        let mut q = self.0.prepare_cached(sql).map_err(text)?;
        let rows = q.query_map([plugin, first, last], |r| r.get::<_, String>(0)).map_err(text)?;
        Ok(rows.flatten().filter_map(|v| serde_json::from_str(&v).ok()).collect())
    }

    // ---------- runs for later ----------

    /// Without a name it gets a number. The same name again replaces the run, also one that is under way.
    pub fn plan(&self, plugin: &str, name: Option<String>, at: i64, data: &str) -> Result<String, String> {
        let there: BTreeSet<String> = self.plans(plugin)?.into_iter().map(|p| p.name).collect();
        let free = || (1..).map(|n: u32| n.to_string()).find(|n| !there.contains(n)).expect("one of them is free");
        let name = name.unwrap_or_else(free);
        if there.len() >= PLANS && !there.contains(&name) {
            return Err(format!("a plugin can have {PLANS} planned runs at most"));
        }
        let sql = "INSERT OR REPLACE INTO later VALUES (?1, ?2, ?3, ?4, ?3, 0)";
        self.0.execute(sql, params![plugin, name, at, data]).map_err(text)?;
        Ok(name)
    }
    /// The next one first. One that is under way is over.
    pub fn plans(&self, plugin: &str) -> Result<Vec<Plan>, String> {
        let mut q =
            self.0.prepare_cached("SELECT name, at, data FROM later WHERE plugin = ?1 AND taken = 0 ORDER BY at, name").map_err(text)?;
        let rows = q.query_map([plugin], |r| Ok(Plan { name: r.get(0)?, at: r.get(1)?, data: r.get(2)?, token: 0 })).map_err(text)?;
        rows.collect::<rusqlite::Result<_>>().map_err(text)
    }
    pub fn unplan(&self, plugin: &str, name: &str) -> Result<bool, String> {
        self.0.execute("DELETE FROM later WHERE plugin = ?1 AND name = ?2", [plugin, name]).map(|n| n > 0).map_err(text)
    }
    /// Take the one that is due longest. Nobody else gets it, also not in another session.
    pub fn take_plan(&self, plugin: &str) -> Result<Option<Plan>, String> {
        let now = now();
        let last = "SELECT last FROM timer WHERE plugin = ?1 AND name = ?2";
        let last = self.0.query_row(last, [plugin, PLANNED], |r| r.get::<_, i64>(0)).optional().map_err(text)?;
        if last.is_some_and(|l| (l..l + APART).contains(&now)) {
            return Ok(None);
        }
        // `due` of one that was taken is the end of its lease. Further away it is from before the clock was set back.
        let sql = "SELECT name, at, data FROM later WHERE plugin = ?1 AND (due <= ?2 OR taken <> 0 AND due > ?3) ORDER BY at, name LIMIT 1";
        let token = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_micros() as i64;
        let plan = |r: &rusqlite::Row| Ok(Plan { name: r.get(0)?, at: r.get(1)?, data: r.get(2)?, token });
        let Some(plan) = self.0.query_row(sql, params![plugin, now, now + LEASE], plan).optional().map_err(text)? else { return Ok(None) };
        let sql = "UPDATE later SET taken = ?3, due = ?4 WHERE plugin = ?1 AND name = ?2";
        self.0.execute(sql, params![plugin, plan.name, token, now + LEASE]).map_err(text)?;
        self.0.execute("INSERT OR REPLACE INTO timer VALUES (?1, ?2, ?3)", params![plugin, PLANNED, now]).map_err(text)?;
        Ok(Some(plan))
    }
    /// It is over, or comes `again` at this time. Not when the plugin has planned another one with this name since.
    pub fn plan_ended(&self, plugin: &str, plan: &Plan, again: Option<i64>) -> Result<(), String> {
        let sql = match again {
            Some(_) => "UPDATE later SET taken = 0, due = ?4 WHERE plugin = ?1 AND name = ?2 AND taken = ?3",
            None => "DELETE FROM later WHERE plugin = ?1 AND name = ?2 AND taken = ?3 AND ?4 IS NULL",
        };
        self.0.execute(sql, params![plugin, plan.name, plan.token, again]).map_err(text).map(drop)
    }

    // ---------- the pages of its own database, see base.rs ----------

    /// The version, and the number of pages. A plugin without a database has version 0.
    pub fn base(&self, plugin: &str) -> Result<(u64, u32), String> {
        let mut q = self.0.prepare_cached("SELECT version, pages FROM base WHERE plugin = ?1").map_err(text)?;
        let row = q.query_row([plugin], |r| Ok((r.get::<_, i64>(0)? as u64, r.get(1)?))).optional().map_err(text)?;
        Ok(row.unwrap_or_default())
    }
    /// Pages after the page `after` that are newer than the version `since`, as `pages::ROW`, and whether there are more.
    pub fn pages(&self, plugin: &str, since: u64, after: u32) -> Result<(Vec<u8>, bool), String> {
        let sql = "SELECT n, data FROM page WHERE plugin = ?1 AND n > ?2 AND version > ?3 ORDER BY n LIMIT ?4";
        let mut q = self.0.prepare_cached(sql).map_err(text)?;
        let mut rows = q.query(params![plugin, after, since as i64, pages::TO_WORKER as i64 + 1]).map_err(text)?;
        let mut all = vec![];
        while let Some(row) = rows.next().map_err(text)? {
            if all.len() >= pages::TO_WORKER * pages::ROW {
                return Ok((all, true));
            }
            let data = row.get_ref(1).map_err(text)?;
            let data = data.as_blob().ok().filter(|d| d.len() == pages::SIZE).ok_or("the plugin database: a page is damaged")?;
            all.extend_from_slice(&row.get::<_, u32>(0).map_err(text)?.to_le_bytes());
            all.extend_from_slice(data);
        }
        Ok((all, false))
    }
    /// Is the next change ours? Not while a launcher in another session has asked for it. If we ask, it stays ours until `end_turn`, or for `most`
    /// milliseconds: a launcher that was killed meanwhile keeps nobody waiting, and neither does a clock that was set back.
    pub fn our_turn(&self, plugin: &str, me: u32, asks: bool, now: i64, most: i64) -> Result<bool, String> {
        let sql = "SELECT 1 FROM turn WHERE plugin = ?1 AND who <> ?2 AND until > ?3 AND until <= ?3 + ?4";
        if self.0.prepare_cached(sql).and_then(|mut q| q.exists(params![plugin, me, now, most])).map_err(text)? {
            return Ok(false);
        }
        if asks {
            self.0.execute("INSERT OR REPLACE INTO turn VALUES (?1, ?2, ?3)", params![plugin, me, now + most]).map_err(text)?;
        }
        Ok(true)
    }
    pub fn end_turn(&self, plugin: &str, me: u32) -> Result<(), String> {
        self.0.execute("DELETE FROM turn WHERE plugin = ?1 AND who = ?2", params![plugin, me]).map_err(text).map(drop)
    }
    /// The new version, or 0 if `version` isn't the newest any more. `count`: how many pages there are now.
    pub fn keep_pages(&self, plugin: &str, version: u64, count: u32, new: &BTreeMap<u32, Box<[u8]>>) -> Result<u64, String> {
        let db = self.0;
        if self.base(plugin)?.0 != version {
            return Ok(0);
        }
        // Higher than all before, also than those of a database that was deleted, which a worker in another session can still have.
        let time = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_micros() as u64;
        let next = time.max(version + 1).min(i64::MAX as u64);
        let mut q = db.prepare_cached("INSERT OR REPLACE INTO page VALUES (?1, ?2, ?3, ?4)").map_err(text)?;
        for (n, data) in new {
            q.execute(params![plugin, n, next as i64, data]).map_err(text)?;
        }
        db.execute("DELETE FROM page WHERE plugin = ?1 AND n > ?2", params![plugin, count]).map_err(text)?;
        db.execute("INSERT OR REPLACE INTO base VALUES (?1, ?2, ?3)", params![plugin, next as i64, count]).map_err(text)?;
        Ok(next)
    }

    // ---------- answers from the web ----------

    /// A saved answer that is at most `age` seconds old.
    pub fn cached(&self, plugin: &str, key: &str, age: u64) -> Option<String> {
        let since = now() - age.min(i64::MAX as u64) as i64;
        let sql = "SELECT value FROM (SELECT * FROM main.cache UNION ALL SELECT * FROM brief.cache)
             WHERE plugin = ?1 AND key = ?2 AND at > ?3 AND at <= ?4 ORDER BY at DESC LIMIT 1";
        self.0.query_row(sql, params![plugin, key, since, now()], |r| r.get(0)).ok()
    }
    /// Best effort: without it the plugin only asks the web again. `disk`: false keeps it in memory.
    pub fn cache(&self, plugin: &str, key: &str, value: &str, disk: bool) {
        let db = self.0;
        let (table, limit) = if disk { ("main.cache", CACHE_LIMIT) } else { ("brief.cache", BRIEF_LIMIT) };
        if key.len() + value.len() > limit {
            return;
        }
        let _ = db.execute(&format!("INSERT OR REPLACE INTO {table} VALUES (?1, ?2, ?3, ?4)"), params![plugin, key, now(), value]);
        // The newest ones that fit stay.
        let sql = format!(
            "DELETE FROM {table} WHERE plugin = ?1 AND rowid NOT IN (SELECT id FROM (SELECT rowid AS id,
             SUM(LENGTH(CAST(key AS BLOB)) + LENGTH(CAST(value AS BLOB)) + 200) OVER (ORDER BY at DESC, rowid DESC) AS total FROM {table} WHERE plugin = ?1) WHERE total <= ?2)"
        );
        let _ = db.execute(&sql, params![plugin, limit as i64]);
    }

    pub fn note(&self, plugin: &str, line: &str) {
        let line: String = launcher_core::entry::clean(line).chars().take(1000).collect();
        let db = self.0;
        let _ = db
            .prepare_cached("INSERT INTO log (plugin, at, line) VALUES (?1, ?2, ?3)")
            .and_then(|mut q| q.execute(params![plugin, now(), line]));
        let old = "DELETE FROM log WHERE plugin = ?1 AND n <= (SELECT n FROM log WHERE plugin = ?1 ORDER BY n DESC LIMIT 1 OFFSET ?2)";
        let _ = db.prepare_cached(old).and_then(|mut q| q.execute(params![plugin, LOG_LINES as i64]));
    }
}

impl Db {
    // ---------- timers and log ----------

    /// When the next planned run of each plugin is due.
    pub fn next_plans(&self) -> Vec<(String, i64)> {
        let db = self.lock();
        let sql = "SELECT plugin, MIN(CASE WHEN taken <> 0 AND due > ?1 + ?2 THEN ?1 ELSE due END),
             (SELECT last FROM timer WHERE timer.plugin = later.plugin AND timer.name = ?3) FROM later GROUP BY plugin";
        let now = now();
        let next = |r: &rusqlite::Row| {
            let last = r.get::<_, Option<i64>>(2)?.filter(|l| *l <= now);
            Ok((r.get(0)?, r.get::<_, i64>(1)?.max(last.map_or(0, |l| l + APART))))
        };
        let Ok(mut q) = db.prepare_cached(sql) else { return vec![] };
        let rows = q.query_map(params![now, LEASE, PLANNED], next);
        rows.map(|r| r.flatten().collect()).unwrap_or_default()
    }

    // ---------- what the keyring has of a plugin, by name ----------

    // Written down before it goes there, so that `forget` finds everything, whatever happened in between.
    pub fn in_keyring(&self, plugin: &str) -> Result<Vec<String>, String> {
        let db = self.lock();
        let mut q = db.prepare("SELECT name FROM keyring WHERE plugin = ?1").map_err(text)?;
        let rows = q.query_map([plugin], |r| r.get(0)).map_err(text)?;
        rows.collect::<rusqlite::Result<_>>().map_err(text)
    }
    pub fn to_keyring(&self, plugin: &str, name: &str) -> Result<(), String> {
        self.lock().execute("INSERT OR REPLACE INTO keyring VALUES (?1, ?2)", [plugin, name]).map_err(text).map(drop)
    }
    pub fn gone_from_keyring(&self, plugin: &str, name: &str) -> Result<(), String> {
        self.lock().execute("DELETE FROM keyring WHERE plugin = ?1 AND name = ?2", [plugin, name]).map_err(text).map(drop)
    }
    /// Answers that came with a key.
    pub fn empty_cache(&self, plugin: &str) {
        for table in ["main.cache", "brief.cache"] {
            let _ = self.lock().execute(&format!("DELETE FROM {table} WHERE plugin = ?1"), [plugin]);
        }
    }
    /// Bytes in the store and in the database.
    pub fn sizes(&self, plugin: &str) -> (usize, usize) {
        let db = self.lock();
        let one = |sql: &str| db.query_row(sql, [plugin], |r| r.get::<_, i64>(0)).unwrap_or(0) as usize;
        let store =
            one("SELECT COALESCE(SUM(LENGTH(CAST(key AS BLOB)) + LENGTH(CAST(value AS BLOB)) + 64), 0) FROM store WHERE plugin = ?1");
        (store, one("SELECT COALESCE(SUM(pages), 0) FROM base WHERE plugin = ?1") * pages::SIZE)
    }

    /// When this timer last ran, in seconds since 1970.
    pub fn last_run(&self, plugin: &str, timer: &str) -> Option<i64> {
        self.lock().query_row("SELECT last FROM timer WHERE plugin = ?1 AND name = ?2", [plugin, timer], |r| r.get(0)).ok()
    }
    pub fn ran(&self, plugin: &str, timer: &str, at: i64) {
        let _ = self.lock().execute("INSERT OR REPLACE INTO timer VALUES (?1, ?2, ?3)", params![plugin, timer, at]);
    }

    /// The newest lines, oldest first: seconds since 1970 and text.
    pub fn notes(&self, plugin: &str, limit: usize) -> Vec<(i64, String)> {
        let db = self.lock();
        let Ok(mut q) = db.prepare("SELECT at, line FROM log WHERE plugin = ?1 ORDER BY n DESC LIMIT ?2") else { return vec![] };
        let rows = q.query_map(params![plugin, limit as i64], |r| Ok((r.get(0)?, r.get(1)?)));
        let mut lines: Vec<_> = rows.map(|r| r.flatten().collect()).unwrap_or_default();
        lines.reverse();
        lines
    }

    /// Forget a plugin, its data included. Never by half: without its choice nobody would know any more whose data the rest is.
    pub fn forget(&self, plugin: &str) -> Result<(), String> {
        self.step(true, |db| {
            for table in
                ["choice", "setting", "store", "base", "page", "turn", "agenda", "later", "main.cache", "brief.cache", "timer", "log"]
            {
                db.0.execute(&format!("DELETE FROM {table} WHERE plugin = ?1"), [plugin]).map_err(text)?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The launcher of drop 8 wrote choices without `off`, and has to read those that have it.
    #[test]
    fn a_choice_of_an_older_launcher() {
        #[derive(Default, PartialEq, Debug, Deserialize)]
        #[serde(default)]
        struct Older {
            on: bool,
            agreed: Option<Permissions>,
            allowed: BTreeSet<String>,
            folders: Vec<PathBuf>,
            keys: BTreeMap<String, String>,
            failures: u32,
            paused: bool,
            place: Option<PathBuf>,
            folder: String,
        }
        let set = |ids: &[&str]| ids.iter().map(|i| i.to_string()).collect::<BTreeSet<_>>();
        let old = r#"{"on":true,"agreed":{"internet":{"hosts":["example.org"],"why":"x"},"copy":{"why":"y"}},"allowed":["copy"],"folders":[],"failures":0,"paused":false,"place":"","folder":"1-2"}"#;
        let mut c: Choice = serde_json::from_str(old).unwrap();
        assert_eq!((&c.off, c.left_off(), c.active()), (&set(&[]), set(&["internet"]), true));
        assert_eq!(serde_json::to_string(&c).unwrap(), old, "as long as nobody decides anything, nothing changes");
        c.decide(&Permissions { copy: c.agreed.clone().unwrap().copy, ..Permissions::default() }, set(&["copy"]));
        assert_eq!((&c.off, c.left_off()), (&set(&["internet"]), set(&["internet"])));
        let new = serde_json::to_string(&c).unwrap();
        let read: Older = serde_json::from_str(&new).unwrap();
        assert!(new.contains(r#""off":["internet"]"#) && read.on && read.allowed == c.allowed && read.agreed == c.agreed, "{new}");
    }

    #[test]
    fn plugins_are_apart_and_limited() {
        let whole = Db::open(None).unwrap();
        let locked = whole.lock();
        let db = Step(&locked);
        db.set("a", "x", "{\"n\":1}").unwrap();
        assert_eq!(db.get("a", "x").unwrap().as_deref(), Some("{\"n\":1}"));
        assert_eq!(db.get("b", "x").unwrap(), None);
        for i in 1..=12 {
            assert_eq!(db.add("a", "todo", &i.to_string()).unwrap(), format!("todo/{i:012}"));
        }
        db.set("a", "todos", "\"not in the list\"").unwrap();
        let all = db.all("a", "todo/").unwrap();
        assert_eq!(all.iter().map(|(_, v)| v.parse::<i64>().unwrap()).collect::<Vec<_>>(), (1..=12).collect::<Vec<_>>());
        for (key, next) in
            [("odd/9", "odd/000000000001"), ("odd/18446744073709551615", "odd/000000000002"), ("odd/abcdefghijkl", "odd/000000000003")]
        {
            db.set("a", key, "0").unwrap();
            assert_eq!(db.add("a", "odd", "1").unwrap(), next);
        }
        db.set("a", "odd/999999999999", "0").unwrap();
        assert!(db.add("a", "odd", "1").unwrap_err().contains("no number left"));
        assert!(db.remove("a", "todo/000000000012").unwrap() && !db.remove("b", "x").unwrap());

        // Full, but only for this plugin. Replacing a value doesn't count twice.
        let big = "x".repeat(STORE_LIMIT - 5000);
        assert!(db.room("a", Some("big"), big.len()).is_ok());
        db.set("a", "big", &big).unwrap();
        assert!(db.room("a", Some("big"), big.len()).is_ok() && db.room("a", None, big.len()).is_err());
        assert!(db.room("a", Some("more"), 5000).unwrap_err().contains("full"));
        assert!(db.room("b", Some("more"), 5000).is_ok());
        db.set("b", "more", "1").unwrap();
        drop(locked);
        whole.forget("a").unwrap();
        let left = |plugin: &str| whole.step(false, |db| db.all(plugin, "")).unwrap().len();
        assert_eq!((left("a"), left("b")), (0, 1));
    }

    #[test]
    fn planned_runs() {
        let whole = Db::open(None).unwrap();
        let locked = whole.lock();
        let (db, now) = (Step(&locked), now());
        assert_eq!(db.plan("a", None, now - 5, "1").unwrap(), "1");
        assert_eq!(db.plan("a", Some("x".into()), now - 9, "2").unwrap(), "x");
        assert_eq!(db.plan("a", None, now + 500, "3").unwrap(), "2");
        assert_eq!(db.plan("b", None, now + 500, "4").unwrap(), "1");
        let names = |plugin: &str| db.plans(plugin).unwrap().into_iter().map(|p| p.name).collect::<Vec<_>>().join(" ");
        assert_eq!(names("a"), "x 1 2");
        assert!(db.take_plan("b").unwrap().is_none());
        // The one that waits longest, and no other one for a minute.
        let x = db.take_plan("a").unwrap().unwrap();
        assert_eq!((x.name.as_str(), names("a").as_str()), ("x", "1 2"));
        assert!(db.take_plan("a").unwrap().is_none());
        let later = |seconds: i64| {
            db.0.execute("UPDATE timer SET last = last - ?1", [seconds]).unwrap();
            db.0.execute("UPDATE later SET due = due - ?1", [seconds]).unwrap();
        };
        later(APART);
        let one = db.take_plan("a").unwrap().unwrap();
        assert_eq!(one.name, "1");
        db.plan_ended("a", &one, None).unwrap();
        // Nobody said that x is over, so it comes again. Whoever had it before can't end it any more.
        later(LEASE);
        let again = db.take_plan("a").unwrap().unwrap();
        assert_eq!((again.name.as_str(), again.data.as_str()), ("x", "2"));
        db.plan_ended("a", &x, None).unwrap();
        // No internet: once more, soon.
        db.plan_ended("a", &again, Some(now + 100)).unwrap();
        assert_eq!(names("a"), "x 2");
        // It plans itself again while it runs, and the end of the old one doesn't take that away.
        later(200);
        let x = db.take_plan("a").unwrap().unwrap();
        db.plan("a", Some("x".into()), now + 900, "5").unwrap();
        db.plan_ended("a", &x, None).unwrap();
        assert_eq!(names("a"), "2 x");
        // The clock was set back by a day: what waits doesn't wait for a day more.
        later(-86_400);
        db.plan("a", Some("now".into()), now, "6").unwrap();
        assert_eq!(db.take_plan("a").unwrap().unwrap().name, "now");
        // 50 for each.
        for i in 0..48 {
            db.plan("a", Some(format!("n{i}")), now, "").unwrap();
        }
        assert!(db.plan("a", None, now, "").unwrap_err().contains("50"));
        assert!(db.plan("a", Some("x".into()), now, "").is_ok() && db.plan("b", None, now, "").is_ok());
        assert!(db.unplan("a", "x").unwrap() && !db.unplan("a", "x").unwrap());
        drop(locked);
        assert_eq!(whole.next_plans().len(), 2);
        whole.forget("a").unwrap();
        assert_eq!(whole.next_plans().into_iter().map(|p| p.0).collect::<Vec<_>>(), ["b"]);
    }

    #[test]
    fn dates() {
        let whole = Db::open(None).unwrap();
        let date = |id: &str, day: &str, todo| Date {
            id: id.into(),
            title: "x".into(),
            day: day.into(),
            at: String::new(),
            note: String::new(),
            todo,
            run: vec![],
        };
        let set = |all: &[Date]| whole.step(true, |db| db.set_dates("a", all));
        let ids = |first: &str, last: &str| {
            let all = whole.step(false, |db| db.dates("a", first, last)).unwrap();
            all.into_iter().map(|d| d.id).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>().join(" ")
        };
        set(&[
            date("1", "2026-01-01", false),
            date("2", "2026-01-01", true),
            date("3", "2026-01-05", false),
            date("4", "2026-02-01", true),
        ])
        .unwrap();
        assert_eq!(ids("2026-01-03", "2026-01-09"), "2 3");
        set(&[date("2", "2026-01-04", false)]).unwrap();
        assert_eq!((ids("2026-01-03", "2026-01-09").as_str(), ids("2026-01-05", "2026-01-09").as_str()), ("2 3", "3"));
        // Too many: none of them.
        let many: Vec<Date> = (0..DATES).map(|i| date(&format!("n{i}"), "2027-01-01", false)).collect();
        assert!(set(&many).unwrap_err().contains("4000"));
        assert_eq!(ids("2027-01-01", "2027-01-01"), "4"); // Still to do.
        assert!(whole.step(true, |db| db.remove_date("a", "2")).unwrap());
        whole.forget("a").unwrap();
        assert_eq!(ids("2026-01-01", "2027-01-09"), "");
    }

    /// Two sessions add to the same list at the same time. No entry takes the place of another one.
    #[test]
    fn a_list_of_two_sessions() {
        let dir = std::env::temp_dir().join(format!("one-list-{}", std::process::id()));
        let open = || Db::open(Some(&dir.join("plugins.sqlite"))).unwrap();
        let (one, two) = (open(), open());
        let add = |db: &Db| (0..200).for_each(|i| drop(db.step(true, |db| db.add("a", "todo", &i.to_string())).unwrap()));
        std::thread::scope(|s| {
            s.spawn(|| add(&one));
            s.spawn(|| add(&two));
        });
        assert_eq!(one.step(false, |db| db.all("a", "todo/")).unwrap().len(), 400);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_cache_forgets_the_oldest() {
        let whole = Db::open(None).unwrap();
        let locked = whole.lock();
        let db = Step(&locked);
        for i in 0..8 {
            db.cache("a", &i.to_string(), &"x".repeat(1 << 20), true);
        }
        assert!(db.cached("a", "0", 60).is_none() && db.cached("a", "7", 60).is_some() && db.cached("b", "7", 60).is_none());
        assert!(db.cached("a", "7", 0).is_none());
        // What was asked takes room too.
        for i in 0..8 {
            db.cache("a", &format!("{i}{}", "x".repeat(1 << 20)), "{}", true);
        }
        let size: i64 = db.0.query_row("SELECT SUM(LENGTH(key) + LENGTH(value)) FROM main.cache", [], |r| r.get(0)).unwrap();
        assert!(size <= CACHE_LIMIT as i64, "{size}");
        // In memory it holds less, and both go when the plugin goes.
        for i in 0..8 {
            db.cache("a", &format!("brief {i}"), &"x".repeat(300 << 10), false);
        }
        assert!(db.cached("a", "brief 4", 60).is_none() && db.cached("a", "brief 5", 60).is_some());
        drop(locked);
        whole.forget("a").unwrap();
        let left: i64 = whole
            .lock()
            .query_row("SELECT (SELECT COUNT(*) FROM main.cache) + (SELECT COUNT(*) FROM brief.cache)", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
        for i in 0..600 {
            Step(&whole.lock()).note("a", &format!("line {i}\x1b[31m"));
        }
        let lines = whole.notes("a", 1000);
        assert_eq!((lines.len(), lines[499].1.as_str()), (500, "line 599[31m"));
    }

    /// A launcher in another session writes without a pause, and has the file nearly all the time. This one gets its turn mostly at once, and if not,
    /// the user reads that within seconds. What it says is stored is there.
    #[test]
    fn beside_one_that_never_stops() {
        let dir = std::env::temp_dir().join(format!("never-stops-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("plugins.sqlite");
        let (db, other) = (Db::open(Some(&file)).unwrap(), Db::open(Some(&file)).unwrap());
        let over = std::sync::atomic::AtomicBool::new(false);
        let order = std::sync::atomic::Ordering::Relaxed;
        let done: Vec<_> = std::thread::scope(|s| {
            let over = &over;
            s.spawn(move || {
                while !over.load(order) {
                    let slow = |db: &Step| db.set("a", "x", "1").inspect(|()| std::thread::sleep(Duration::from_millis(2)));
                    let _ = other.step(true, slow);
                }
            });
            let store = |n: i32| {
                let start = Instant::now();
                (n, db.step(true, |db| db.set("b", &n.to_string(), "1")), start.elapsed())
            };
            let done = (0..20).map(store).collect();
            over.store(true, order);
            done
        });
        for (n, said, took) in &done {
            let there = db.step(false, |db| db.get("b", &n.to_string())).unwrap().is_some();
            let told = said.as_ref().is_err_and(|e| e.starts_with("the plugins of another session are storing something all the time"));
            assert!((there && said.is_ok() || !there && told) && *took < Duration::from_secs(4), "{n} {there} {said:?} {took:?}");
        }
        assert!(done.iter().any(|d| d.1.is_ok()), "{done:?}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Launchers in two sessions ask at the same moment, again and again. One goes after the other, and none is forgotten.
    #[test]
    fn two_ask_for_the_next_change() {
        let dir = std::env::temp_dir().join(format!("two-ask-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("plugins.sqlite");
        let inside = std::sync::atomic::AtomicUsize::new(0);
        let order = std::sync::atomic::Ordering::SeqCst;
        std::thread::scope(|s| {
            for me in [1, 2] {
                let (inside, db) = (&inside, Db::open(Some(&file)).unwrap());
                s.spawn(move || {
                    for _ in 0..50 {
                        let start = Instant::now();
                        while !db.step(true, |db| db.our_turn("a", me, true, 1000, 2000)).unwrap() {
                            assert!(start.elapsed().as_secs() < 5);
                            std::thread::sleep(Duration::from_micros(100));
                        }
                        assert_eq!(inside.fetch_add(1, order), 0);
                        std::thread::yield_now();
                        inside.fetch_sub(1, order);
                        db.step(true, |db| db.end_turn("a", me)).unwrap();
                    }
                });
            }
        });
        let db = Db::open(Some(&file)).unwrap();
        let turn = |me, asks, now| db.step(true, |db| db.our_turn("a", me, asks, now, 2000)).unwrap();
        assert!(turn(1, true, 1000));
        // Whoever doesn't ask waits too, but only for its own plugin, and not for ever. A clock that was set back ends it as well.
        assert!(!turn(2, false, 1000) && !turn(2, true, 2999) && turn(1, false, 1000));
        assert!(db.step(true, |db| db.our_turn("b", 2, false, 1000, 2000)).unwrap());
        assert!(turn(2, false, 3000) && turn(2, false, 999));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_the_user_can_read_it() {
        let dir = std::env::temp_dir().join(format!("only-mine-{}", std::process::id()));
        let file = dir.join("launcher/plugins.sqlite");
        let mode = |end: &str| {
            let name = format!("{}{end}", file.display());
            std::fs::metadata(name).unwrap().permissions().mode() & 0o777
        };
        let db = Db::open(Some(&file)).unwrap();
        db.tell("a", 1);
        assert_eq!((mode(""), mode("-wal"), mode("-shm")), (0o600, 0o600, 0o600));
        assert_eq!(std::fs::metadata(dir.join("launcher")).unwrap().permissions().mode() & 0o077, 0);
        // As an older launcher left it, or still has it open.
        for end in ["", "-wal", "-shm"] {
            std::fs::set_permissions(format!("{}{end}", file.display()), std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        let other = Db::open(Some(&file)).unwrap();
        assert_eq!((mode(""), mode("-wal"), mode("-shm")), (0o600, 0o600, 0o600));
        drop((db, other));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// It kept one entry of the log for each plugin.
    #[test]
    fn notices_of_an_older_launcher() {
        let dir = std::env::temp_dir().join(format!("old-notices-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("plugins.sqlite");
        let old = "CREATE TABLE told (plugin TEXT PRIMARY KEY, entry INTEGER NOT NULL) WITHOUT ROWID; INSERT INTO told VALUES ('a', 7)";
        Connection::open(&file).unwrap().execute_batch(old).unwrap();
        for _ in 0..2 {
            assert_eq!(Db::open(Some(&file)).unwrap().told(), [("a".to_string(), 7)]);
        }
        let db = Db::open(Some(&file)).unwrap();
        assert_eq!((db.tell("a", 9), db.tell("a", 9), db.tell("b", 9)), (vec![7], vec![7], vec![]));
        db.untell("a", 7);
        assert!(db.tell("a", 9).is_empty());
        // Those that nobody takes out don't become more and more.
        (10..40).for_each(|n| drop(db.tell("a", n)));
        assert_eq!(db.tell("a", 9).len(), 7);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
