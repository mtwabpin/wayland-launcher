//! The way back after a backup was restored. Each part of the launcher writes what it takes to go back before it changes anything (`Keep`): what it
//! replaces, exactly as it is, and what it adds. That is no backup: it never leaves this computer, only the user can read it, and so nothing is left
//! out of it or made harmless.
//!
//! The same serves after a crash in the middle: going back is only done where something is different, so it can be done at any time and also twice.
//!
//! What is replaced can be the only one of its kind: a small file is copied into the `Keep`, but a whole folder is not. So nothing here deletes but
//! `sweep`. What is replaced only changes its name, and each such name is written down before (`BESIDE`). Folders without which there is no way back
//! are written down once more (`NEEDS`), with the place where they are kept. They stay there: going back is the same exchange once more.
//!
//! The power can also fail, and then what was done last is on the disk and something before it isn't. So the order is, each step on the disk before the
//! next one begins:
//! 1. `Keep`: what is there now, and all names that something will have. `ready` says that this is complete.
//! 2. What is new, beside the old or in the store.
//! 3. `Swap::now`: the names change, and then the folders with these names are written to the disk. A database that belongs to it does the same.
//! 4. `launcher-backup` gives the whole record its new name. From here on it counts.
//! 5. `sweep`.
//!
//! If a step fails, the part fails, and what was changed until then is taken back.
pub use super::write;
use super::{amount, read, short};
use crate::paths;
use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags, Params, params_from_iter};
use rustix::fs::{Access, CWD, RenameFlags, renameat_with};
use rustix::io::Errno;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::io::{Error, ErrorKind, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Everything that it takes to go back is written. Without this nothing has been changed yet. No part has a name that starts with a dot.
const READY: &str = ".ready";
/// Our own files beside others: every name that something of ours can have.
const BESIDE: &str = ".beside";
/// Folders without which there is no way back. Always there when the part is ready: if it is missing, nobody knows what may be deleted.
const NEEDS: &str = ".needs";
const FILES: &str = "files.json";
/// What one of these lists can have.
const LARGEST: u64 = 64 << 20;
/// One of the files in `FILES`.
const FILE: u64 = 4 << 20;
const LINK: u32 = 0o120_777;

// ---------- the disk ----------

/// For tests: what happens on the disk, in its order, and a disk that isn't like others. If from some step on nothing works any more, that is a disk
/// that is dead, and for the files the same as a launcher that was killed there.
pub mod steps {
    use std::cell::RefCell;
    #[derive(Clone, Copy, Debug)]
    pub struct Disk {
        /// So many steps work.
        pub work: usize,
        /// Two can't change places at once.
        pub plain: bool,
        /// Everything in a folder with this name is on another disk.
        pub apart: Option<&'static str>,
    }
    pub const GOOD: Disk = Disk { work: usize::MAX, plain: false, apart: None };
    thread_local! {
        static SEEN: RefCell<Option<(Vec<String>, Disk)>> = const { RefCell::new(None) };
    }
    /// From now on in this thread.
    pub fn watch(disk: Disk) {
        SEEN.set(Some((vec![], disk)));
    }
    /// All steps since then. From now on everything works.
    pub fn end() -> Vec<String> {
        SEEN.take().map(|s| s.0).unwrap_or_default()
    }
    pub(super) fn next(step: impl FnOnce() -> String) -> bool {
        SEEN.with_borrow_mut(|seen| {
            let Some((all, disk)) = seen else { return true };
            all.push(step());
            all.len() <= disk.work
        })
    }
    pub(super) fn disk() -> Disk {
        if cfg!(debug_assertions) { SEEN.with_borrow(|seen| seen.as_ref().map_or(GOOD, |s| s.1)) } else { GOOD }
    }
}
/// Each change on the disk begins with this. It does nothing but in a test.
pub fn step(what: &str, path: &Path) -> Result<(), Error> {
    if cfg!(debug_assertions) && !steps::next(|| format!("{what} {}", path.display())) {
        return Err(Errno::IO.into());
    }
    Ok(())
}
fn moves(what: &str, from: &Path, to: &Path) -> Result<(), Error> {
    let there = |path: &Path| steps::disk().apart.is_some_and(|name| path.iter().any(|part| part == name));
    if there(from) != there(to) {
        return Err(Errno::XDEV.into());
    }
    step(what, to)
}

fn at(path: &Path) -> impl Fn(Error) -> String + '_ {
    move |e| format!("{}: {e}", paths::short(path))
}

/// After this it is there even if the power fails: what is in a file, or the names in a folder.
pub fn sync(path: &Path) -> Result<(), String> {
    let done = step("sync", path).and_then(|()| File::open(path)).and_then(|f| f.sync_all());
    done.map_err(at(path))
}
/// A folder with all folders in it. Who writes a file does that itself.
fn sync_folders(folder: &Path) -> Result<(), String> {
    let mut todo = vec![folder.to_path_buf()];
    while let Some(folder) = todo.pop() {
        sync(&folder)?;
        let entries = fs::read_dir(&folder).map_err(at(&folder))?.flatten();
        todo.extend(entries.filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()));
    }
    Ok(())
}
pub fn private(folder: &Path) -> Result<(), String> {
    if folder.is_dir() {
        return Ok(());
    }
    step("folder", folder).and_then(|()| DirBuilder::new().recursive(true).mode(0o700).create(folder)).map_err(at(folder))
}

/// Can this file system not do that? Those of a memory card or a server may know only the plain way.
fn unknown(e: Errno) -> bool {
    matches!(e, Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP)
}
/// Another name. Not if there is something with that name already.
pub fn put(from: &Path, to: &Path) -> Result<(), Error> {
    moves("rename", from, to)?;
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        Err(e) if unknown(e) && to.symlink_metadata().is_err() => fs::rename(from, to),
        done => Ok(done?),
    }
}
/// Two of them change places. At no moment there is nothing `there`, also when this is the last thing that the launcher ever does: only with folders
/// where the file system can't do that at once, one of them has the name `spare` in between.
fn change_places(new: &Path, there: &Path, spare: &Path) -> Result<(), Error> {
    let slowly = || if is_folder(new) || is_folder(there) { in_three_steps(new, there, spare) } else { with_a_copy(new, there, spare) };
    if steps::disk().plain {
        return slowly();
    }
    moves("exchange", new, there)?;
    match renameat_with(CWD, new, CWD, there, RenameFlags::EXCHANGE) {
        Err(e) if unknown(e) => slowly(),
        done => Ok(done?),
    }
}
/// A small file, or a link: somebody could look for it just then, and believe that there is none.
fn with_a_copy(new: &Path, there: &Path, spare: &Path) -> Result<(), Error> {
    let old = here(there).map_err(Error::other)?.ok_or(ErrorKind::NotFound)?;
    file(spare, &old.0, old.1).map_err(Error::other)?;
    step("replace", there)?;
    fs::rename(new, there)?;
    put(spare, new)
}
/// After each step both have a name that is written down.
fn in_three_steps(new: &Path, there: &Path, spare: &Path) -> Result<(), Error> {
    put(new, spare)?;
    let second = put(there, new);
    let done = second.and_then(|()| put(spare, there).or_else(|e| put(new, there).and(Err(e))));
    done.or_else(|e| put(spare, new).and(Err(e)))
}

/// A path as it is written down. What is in one of the launcher's own folders is found again when the whole home was copied to another place: there
/// the old paths would lead to the old home.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Place(pub PathBuf);

fn roots() -> [(&'static str, PathBuf); 3] {
    [("config:", paths::config()), ("data:", paths::data()), ("state:", paths::state())]
}
impl Place {
    fn bytes(path: &Path, roots: &[(&str, PathBuf)]) -> Vec<u8> {
        let below = roots.iter().find_map(|(name, root)| Some((*name, path.strip_prefix(root).ok()?)));
        below.map_or_else(|| path.as_os_str().as_bytes().into(), |(name, rest)| [name.as_bytes(), rest.as_os_str().as_bytes()].concat())
    }
    fn path(bytes: &[u8], roots: &[(&str, PathBuf)]) -> PathBuf {
        let below = roots.iter().find_map(|(name, root)| Some(root.join(OsStr::from_bytes(bytes.strip_prefix(name.as_bytes())?))));
        below.unwrap_or_else(|| OsStr::from_bytes(bytes).into())
    }
}
impl Serialize for Place {
    fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(std::str::from_utf8(&Place::bytes(&self.0, &roots())).map_err(serde::ser::Error::custom)?)
    }
}
impl<'de> Deserialize<'de> for Place {
    fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Place, D::Error> {
        String::deserialize(from).map(|text| Place(Place::path(text.as_bytes(), &roots())))
    }
}

/// Which folder this is, wherever it is moved to, and also after a restart. So nothing here says on which disk it is: some give that another number
/// each time. In a copy everything has another one, so where it matters that something isn't found, this isn't enough.
pub fn identity(path: &Path) -> Option<String> {
    let m = path.symlink_metadata().ok()?;
    let made = m.created().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).unwrap_or_default();
    Some(format!("{}-{}", m.ino(), made.as_nanos()))
}

/// The names of files in a folder, with their size and the time of the last change, as nanoseconds since 1970.
pub type Print = BTreeMap<String, (u64, i128)>;

/// Everything in it. Nothing, if that is more than anything of ours has: then it counts as changed.
pub fn print(folder: &Path) -> Print {
    const MOST: usize = 10_000;
    let (mut all, mut todo) = (Print::new(), vec![folder.to_path_buf()]);
    while let Some(at) = todo.pop() {
        for entry in fs::read_dir(&at).into_iter().flatten().flatten() {
            let Ok(m) = entry.metadata() else { continue };
            if m.is_dir() {
                todo.push(entry.path());
                continue;
            }
            let changed = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).unwrap_or_default();
            let name = entry.path().strip_prefix(folder).unwrap_or(&at).to_string_lossy().into_owned();
            all.insert(name, (m.len(), changed.as_nanos() as i128));
            if all.len() > MOST {
                return Print::new();
            }
        }
    }
    all
}

/// Never the same again, for names.
pub fn number() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_micros() as u64;
    let next = |last: u64| now.max(last + 1);
    next(LAST.update(Relaxed, Relaxed, next))
}

/// ".dark.toml.new-4711-0"
fn is_ours(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let numbers = |text: &str| {
        let mut parts = text.split('-');
        let mut number = || parts.next().is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        number() && number() && parts.next().is_none()
    };
    let end = [".new-", ".old-"].iter().find_map(|w| name.rsplit_once(w));
    end.is_some_and(|(before, end)| before.len() > 1 && before.starts_with('.') && numbers(end))
}

// ---------- what it takes to go back ----------

/// Where a part of the launcher writes what it takes to go back, in a folder of its own. The default is for tests: nobody will go back, and nobody
/// knows what is left over.
#[derive(Clone, Debug, Default)]
pub struct Keep {
    /// None: nobody will go back.
    folder: Option<PathBuf>,
    /// Where the list of our own files is.
    list: Option<PathBuf>,
    /// Where folders are kept, if they can get there. Otherwise they are beside the others.
    store: Option<PathBuf>,
    /// For what is the user's, but in the way.
    left: Option<PathBuf>,
}

/// A folder that has to stay.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Need {
    /// Its `identity`.
    pub which: String,
    /// Where it is kept: at one of these.
    pub paths: Vec<Place>,
}

impl Keep {
    pub fn new(folder: PathBuf) -> Result<Keep, String> {
        private(&folder)?;
        Ok(Keep { list: Some(folder.clone()), folder: Some(folder), ..Keep::default() })
    }
    /// Something is taken back that was done by half. Nobody will go back from that, but our own files beside others are written down in this folder.
    pub fn nothing(folder: &Path) -> Keep {
        Keep { list: Some(folder.into()), ..Keep::default() }
    }
    pub fn storing(self, store: PathBuf, left: PathBuf) -> Keep {
        Keep { store: Some(store), left: Some(left), ..self }
    }
    /// Was it made by `nothing`?
    pub fn is_after_a_crash(&self) -> bool {
        self.folder.is_none() && self.list.is_some()
    }
    /// A folder in this one, for something that can be deleted without the rest. It has to say what it `needs`.
    pub fn part(&self, name: &str) -> Result<Keep, String> {
        let Some(folder) = &self.folder else { return Ok(self.clone()) };
        Ok(Keep { store: self.store.clone(), left: self.left.clone(), ..Keep::new(folder.join(name))? })
    }
    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }
    pub fn store(&self) -> Option<&Path> {
        self.store.as_deref()
    }
    pub fn json(&self, name: &str, value: &impl Serialize) -> Result<(), String> {
        let Some(folder) = &self.folder else { return Ok(()) };
        write(&folder.join(name), &serde_json::to_vec(value).map_err(|e| e.to_string())?)
    }
    /// A new file for rows of a database.
    pub fn rows(&self, name: &str) -> Result<Option<Rows>, String> {
        self.folder.as_ref().map(|f| Rows::new(&f.join(name))).transpose()
    }
    /// The last step before something changes. After it everything until now is on the disk, and only then that it is ready.
    pub fn ready(&self) -> Result<(), String> {
        let Some(folder) = &self.folder else { return Ok(()) };
        for of in inside(folder)?.into_iter().filter(|p| is_folder(p)).chain([folder.clone()]) {
            if is_missing(&of.join(NEEDS)) {
                write(&of.join(NEEDS), b"[]")?;
            }
        }
        sync_folders(folder)?;
        write(&folder.join(READY), b"")?;
        sync(folder)
    }
    /// Once for each folder of a `Keep`: these are never deleted while it is there.
    pub fn needs(&self, all: &[Need]) -> Result<(), String> {
        self.json(NEEDS, &all)
    }
    /// Files of ours will have these names for a while. What a crash has cut off has no end, and nothing was done with it yet.
    fn beside(&self, all: &[&Path]) -> Result<(), String> {
        let Some(folder) = &self.list else { return Ok(()) };
        let (list, roots) = (folder.join(BESIDE), roots());
        let lines: Vec<u8> = all.iter().flat_map(|path| [Place::bytes(path, &roots), vec![0]].concat()).collect();
        let first = is_missing(&list);
        let file = step("write", &list).and_then(|()| OpenOptions::new().append(true).create(true).mode(0o600).open(&list));
        file.and_then(|mut f| f.write_all(&lines).and_then(|()| f.sync_data())).map_err(at(&list))?;
        if first { sync(folder) } else { Ok(()) }
    }
    /// Something is in the way that nobody but the user knows. It goes where the user finds it, or on another disk beside where it was, and nobody
    /// deletes it. Returns where that is.
    pub fn leave(&self, what: &Path) -> Result<PathBuf, String> {
        let name = what.file_name().unwrap_or_default().to_string_lossy();
        if let Some(left) = &self.left {
            private(left)?;
            let to = left.join(format!("{name}-{}", number()));
            if put(what, &to).is_ok() {
                return sync(left).map(|()| to);
            }
        }
        let to = what.with_file_name(format!(".{name}.left-{}", number()));
        put(what, &to).map(|()| to).map_err(at(what))
    }
}

/// Did this part come so far that it may have changed something?
pub fn is_ready(folder: &Path) -> bool {
    folder.join(READY).is_file()
}

pub fn is_missing(file: &Path) -> bool {
    file.symlink_metadata().is_err_and(|e| [ErrorKind::NotFound, ErrorKind::NotADirectory].contains(&e.kind()))
}
fn is_there(file: &Path) -> bool {
    file.symlink_metadata().is_ok()
}
fn is_folder(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_dir())
}
/// What `Keep::json` wrote. None: there is no such file.
pub fn json<T: DeserializeOwned>(folder: &Path, name: &str) -> Result<Option<T>, String> {
    let file = folder.join(name);
    if is_missing(&file) {
        return Ok(None);
    }
    serde_json::from_slice(&read(&file, LARGEST)?).map(Some).map_err(|e| format!("{name} can't be read: {}", short(&e)))
}

/// Paths that this part has written down.
pub fn beside(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let list = folder.join(BESIDE);
    let all = if is_missing(&list) { vec![] } else { read(&list, LARGEST)? };
    let whole = all.iter().rposition(|b| *b == 0).map_or(&[][..], |end| &all[..end]);
    let roots = roots();
    Ok(whole.split(|b| *b == 0).filter(|p| !p.is_empty()).map(|p| Place::path(p, &roots)).collect())
}

/// What is in it. Nothing, if there is no such folder.
pub fn inside(folder: &Path) -> Result<Vec<PathBuf>, String> {
    match fs::read_dir(folder) {
        Err(e) if [ErrorKind::NotFound, ErrorKind::NotADirectory].contains(&e.kind()) => Ok(vec![]),
        all => all.and_then(|all| all.map(|e| Ok(e?.path())).collect()).map_err(at(folder)),
    }
}
/// The lists of a record: of its parts, and of what those have in folders of their own.
#[derive(Default)]
struct Lists {
    beside: BTreeSet<PathBuf>,
    needs: Vec<Need>,
}
impl Lists {
    /// `strict`: somebody may still go back with this, so what it needs has to be known. Of others that doesn't matter, and a launcher that was killed
    /// may have written only half of it.
    fn add(&mut self, record: &Path, strict: bool) -> Result<(), String> {
        // The record, its parts, and what those have in folders of their own.
        let mut todo = vec![(record.to_path_buf(), false, 0)];
        while let Some((folder, above, depth)) = todo.pop() {
            let ready = is_ready(&folder);
            self.beside.extend(beside(&folder)?);
            if strict {
                match json::<Vec<Need>>(&folder, NEEDS)? {
                    Some(needs) => self.needs.extend(needs),
                    None if ready || above => return Err(format!("{} doesn't say what it needs", paths::short(&folder))),
                    None => {}
                }
            }
            if depth < 2 {
                todo.extend(inside(&folder)?.into_iter().filter(|p| is_folder(p)).map(|p| (p, ready, depth + 1)));
            }
        }
        Ok(())
    }
}

/// What is still there of a record outside of it, for the user to find it.
pub fn elsewhere(record: &Path) -> Result<BTreeSet<PathBuf>, String> {
    let mut lists = Lists::default();
    lists.add(record, false)?;
    Ok(lists.beside.into_iter().filter(|p| is_ours(p) && is_there(p)).collect())
}

/// The only place that deletes. `records`: what somebody may still go back with. `gone`: what was one until now, or a part of one. `store`: where
/// folders are kept. Deleted is what is `gone`, and what has a name of ours that was written down or is in the `store`, if no record needs it: neither
/// what is at that place, nor this folder at another place. When in doubt nothing goes: the next time will come, and what is left over costs only room.
/// This can be cut off at any time, but nothing else may be under way with the same records. All names have to be on the disk before.
pub fn sweep(records: &[PathBuf], gone: &[PathBuf], store: Option<&Path>) -> Result<(), String> {
    let mut kept = Lists::default();
    records.iter().try_for_each(|record| kept.add(record, true))?;
    let mut lists = Lists::default();
    for folder in gone.iter().filter(|p| is_folder(p)) {
        lists.add(folder, false)?;
    }
    lists.beside.extend(kept.beside);
    lists.beside.extend(store.map_or(Ok(vec![]), inside)?);
    let places: BTreeSet<&Path> = kept.needs.iter().flat_map(|n| &n.paths).map(|p| p.0.as_path()).collect();
    for path in lists.beside.iter().filter(|p| is_ours(p) && is_there(p)) {
        let this = identity(path).ok_or_else(|| format!("{} can't be read", paths::short(path)))?;
        if !places.contains(path.as_path()) && !kept.needs.iter().any(|n| n.which == this) {
            delete(path)?;
        }
    }
    gone.iter().try_for_each(|path| delete(path))
}

/// Folders in it may be read-only, as those that come out of a Nix store.
fn delete(path: &Path) -> Result<(), String> {
    fn folder(path: &Path) -> Result<(), Error> {
        let Err(e) = fs::remove_dir_all(path) else { return Ok(()) };
        if e.kind() != ErrorKind::PermissionDenied {
            return Err(e);
        }
        let mut todo = vec![path.to_path_buf()];
        while let Some(at) = todo.pop() {
            // Never through a link: that would change something of somebody else.
            let flags = (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::DIRECTORY).bits() as i32;
            let held = OpenOptions::new().read(true).custom_flags(flags).open(&at)?;
            held.set_permissions(Permissions::from_mode(0o700))?;
            todo.extend(fs::read_dir(&at)?.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()));
        }
        fs::remove_dir_all(path)
    }
    let gone = step("delete", path).and_then(|()| match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Ok(m) if m.is_dir() => folder(path),
        _ => fs::remove_file(path),
    });
    gone.map_err(|e| format!("{} can't be deleted: {e}", paths::short(path)))
}

/// For a step in a database after one that has failed at its very end. SQLite may have written that one completely, and only not to the disk for sure:
/// then it isn't valid for this launcher, but it would be for the next one. Whatever is written now takes its place in the file, even if it is nothing.
pub fn in_place_of_a_failed_one(step: &Connection) -> rusqlite::Result<()> {
    let version: i64 = step.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    step.pragma_update(None, "user_version", version)
}

// ---------- several files at once ----------

/// Files and folders that change together: all of them or, after an error, none. Everything new is written first, beside the old. What is replaced or
/// not needed after all stays there, for `sweep`.
pub struct Swap {
    keep: Keep,
    all: Vec<Change>,
}

struct Change {
    to: PathBuf,
    /// Is there something now? If that isn't so any more in the moment of the change, somebody else was here.
    there: bool,
    /// What will be there. None: nothing.
    new: Option<PathBuf>,
    /// Without `new` what was there goes to the first of these that it can get to. With it, it goes to where `new` was.
    old: Vec<PathBuf>,
    /// A name for a moment, where two can't change places at once.
    spare: PathBuf,
    done: Done,
}

#[derive(Clone, Copy, PartialEq)]
enum Done {
    Not,
    /// Nothing was there.
    Put,
    /// `new` is now where the old one is.
    Exchanged,
    /// The one of `old` with this number is.
    Moved(usize),
}

/// Can a folder not be moved to another one? On another disk, or by another way to the same one, or if it is read-only: it has `..` in it.
fn stays_near(e: &Error) -> bool {
    [ErrorKind::CrossesDevices, ErrorKind::PermissionDenied].contains(&e.kind())
}

impl Change {
    fn now(&mut self) -> Result<(), Error> {
        self.done = match &self.new {
            None if !self.there => Done::Not,
            None => {
                let mut n = 0;
                loop {
                    match put(&self.to, &self.old[n]) {
                        Err(e) if stays_near(&e) && n + 1 < self.old.len() => n += 1,
                        done => break done.map(|()| Done::Moved(n))?,
                    }
                }
            }
            Some(new) if !self.there => put(new, &self.to).map(|()| Done::Put)?,
            Some(new) => change_places(new, &self.to, &self.spare).map(|()| Done::Exchanged)?,
        };
        Ok(())
    }

    fn back(&mut self) -> Result<(), Error> {
        match (std::mem::replace(&mut self.done, Done::Not), &self.new) {
            (Done::Put, Some(new)) => put(&self.to, new),
            (Done::Exchanged, Some(new)) => change_places(new, &self.to, &self.spare),
            (Done::Moved(n), _) => put(&self.old[n], &self.to),
            _ => Ok(()),
        }
    }
    /// Where what was there is afterwards.
    fn kept(&self) -> &[PathBuf] {
        self.new.as_ref().map_or(&self.old, std::slice::from_ref)
    }
}

impl Swap {
    pub fn new(keep: &Keep) -> Swap {
        Swap { keep: keep.clone(), all: vec![] }
    }
    /// What is added from now on is written down there.
    pub fn note_in(&mut self, keep: &Keep) {
        self.keep = keep.clone();
    }
    fn add(&mut self, to: PathBuf, new: Option<PathBuf>, old: Vec<PathBuf>) -> Result<(), String> {
        let near = new.as_ref().or(old.last()).and_then(|p| p.parent()).unwrap_or(Path::new("/"));
        let spare = Swap::name(&to, "old", near);
        self.keep.beside(&new.iter().chain(&old).chain([&spare]).map(PathBuf::as_path).collect::<Vec<_>>())?;
        self.all.push(Change { there: !is_missing(&to), to, new, old, spare, done: Done::Not });
        Ok(())
    }
    /// A name of ours for `to` in this folder.
    fn name(to: &Path, what: &str, room: &Path) -> PathBuf {
        let name = to.file_name().unwrap_or_default().to_string_lossy();
        room.join(format!(".{name}.{what}-{}-{}", std::process::id(), number()))
    }

    pub fn file(&mut self, to: PathBuf, data: &[u8]) -> Result<(), String> {
        write(&self.beside(to)?, data)
    }
    /// The name for something that will be `to`.
    fn beside(&mut self, to: PathBuf) -> Result<PathBuf, String> {
        let room = to.parent().unwrap_or(Path::new("/")).to_path_buf();
        private(&room)?;
        let new = Swap::name(&to, "new", &room);
        self.add(to, Some(new.clone()), vec![])?;
        Ok(new)
    }
    /// An empty folder to fill, which becomes `to`. What is `to` now will be kept where this is. `room`: the folder around `to`, for what can't be moved
    /// anywhere else.
    pub fn folder(&mut self, to: PathBuf, room: &Path) -> Result<PathBuf, String> {
        private(room)?;
        let mut new = Swap::name(&to, "new", room);
        self.keep.beside(&[&new])?;
        private(&new)?;
        let read_only = is_folder(&to) && rustix::fs::access(&to, Access::WRITE_OK).is_err();
        if let Some(store) = self.keep.store.clone().filter(|_| !read_only) {
            private(&store)?;
            let far = Swap::name(&to, "new", &store);
            self.keep.beside(&[&far])?;
            // Only trying tells whether that works: two paths can lead to the same disk, and still nothing can be moved from one to the other.
            if put(&new, &far).is_ok() {
                new = far;
            }
        }
        self.add(to, Some(new.clone()), vec![])?;
        Ok(new)
    }
    /// `from`, on the same disk, becomes `to`. What is `to` now will be kept there.
    pub fn stored(&mut self, to: PathBuf, from: PathBuf) -> Result<(), String> {
        self.add(to, Some(from), vec![])
    }
    /// There will be nothing. What is there now is kept in the store, or in this `room` if it can't get there.
    pub fn gone(&mut self, to: PathBuf, room: &Path) -> Result<(), String> {
        let mut old = vec![];
        if let Some(store) = &self.keep.store {
            private(store)?;
            old.push(Swap::name(&to, "old", store));
        }
        old.push(Swap::name(&to, "old", room));
        self.add(to, None, old)
    }
    /// For the `Keep`, once everything new is in its folder.
    pub fn about(&self, to: &Path) -> Option<Folder> {
        let change = self.all.iter().find(|c| c.to == to)?;
        Some(Folder {
            to: Place(to.into()),
            was: change.there.then(|| Which::of(to)).flatten(),
            came: change.new.as_deref().and_then(Which::of),
            kept: change.kept().iter().cloned().map(Place).collect(),
            spare: Place(change.spare.clone()),
        })
    }

    /// Now it counts, until `Swapped::back`. What is new is on the disk before that, and all names are after it.
    pub fn now(self) -> Result<Swapped, String> {
        let around = |path: &Path| path.parent().map(Path::to_path_buf);
        let new: Vec<&PathBuf> = self.all.iter().filter_map(|c| c.new.as_ref()).collect();
        new.iter().filter(|n| is_folder(n)).try_for_each(|n| sync_folders(n))?;
        new.iter().filter_map(|n| around(n)).collect::<BTreeSet<_>>().iter().try_for_each(|f| sync(f))?;
        let mut done = Swapped(vec![]);
        for mut change in self.all {
            let result = change.now().map_err(|e| format!("{} can't change places with another one: {e}", paths::short(&change.to)));
            done.0.push(change);
            if let Err(e) = result {
                return Err(done.back_after(e));
            }
        }
        done.sync().map_err(|e| done.back_after(e))?;
        Ok(done)
    }
}

pub struct Swapped(Vec<Change>);

impl Swapped {
    fn sync(&self) -> Result<(), String> {
        let changed = self.0.iter().filter(|c| c.done != Done::Not);
        let all: BTreeSet<&Path> =
            changed.flat_map(|c| [&c.to].into_iter().chain(c.kept())).filter_map(|p| p.parent()).filter(|p| p.is_dir()).collect();
        all.into_iter().try_for_each(sync)
    }
    /// Everything as it was. This needs no room, since the disk may be full: only names change. The error says what couldn't be taken back.
    pub fn back(&mut self) -> Result<(), String> {
        let mut failed = vec![];
        for c in self.0.iter_mut().rev() {
            if let Err(e) = c.back() {
                failed.push(format!("{} isn't what it was before: {e}", paths::short(&c.to)));
            }
        }
        self.0.clear();
        if failed.is_empty() { Ok(()) } else { Err(failed.join(". ")) }
    }
    /// The same after an error, which is completed if this doesn't work either.
    pub fn back_after(&mut self, e: String) -> String {
        self.back().err().map_or(e.clone(), |worse| format!("{e}. {worse}"))
    }
}

// ---------- a whole folder, with its way back ----------

/// How a folder changes places with another one, or with nothing. It is too large to be copied, so there is only the one, and this tells where.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Folder {
    pub to: Place,
    /// What was there. None: nothing.
    was: Option<Which>,
    /// What came.
    came: Option<Which>,
    /// After the change what was there is at one of these. Before it, what came was at the first.
    kept: Vec<Place>,
    /// Where two can't change places at once, one of them is here in between.
    spare: Place,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Which {
    number: String,
    print: Print,
}
impl Which {
    fn of(path: &Path) -> Option<Which> {
        Some(Which { number: identity(path)?, print: print(path) })
    }
}

impl Folder {
    pub fn needs(&self) -> Option<Need> {
        self.was.as_ref().map(|was| Need { which: was.number.clone(), paths: self.kept.clone() })
    }
    /// Is it as it came, or has the user changed it since?
    pub fn is_as_it_came(&self) -> bool {
        self.came.as_ref().map_or(!is_there(&self.to.0), |came| print(&self.to.0) == came.print)
    }

    /// The change was finished some time ago, and the user wants it as it was. The way back from that is in the `Keep` of `swap`. `room`: see `gone`.
    /// Here only the path counts. Returns whether anything will be different.
    pub fn before(&self, swap: &mut Swap, room: &Path) -> Result<bool, String> {
        let to = &self.to.0;
        match (&self.was, self.kept.iter().find(|p| is_there(&p.0))) {
            (Some(_), Some(kept)) => swap.stored(to.clone(), kept.0.clone()).map(|()| true),
            (Some(was), None) if identity(to).as_ref() == Some(&was.number) => Ok(false),
            (Some(_), None) => Err(format!("what {} was before isn't there any more", paths::short(to))),
            (None, _) if is_there(to) => swap.gone(to.clone(), room).map(|()| true),
            (None, _) => Ok(false),
        }
    }

    /// The change was cut off, or something else has failed after it: as before, and what came is again where it was. This can be cut off as well, and
    /// done again. Returns whether anything was different, and where the user finds what else was there since.
    pub fn back(&self, keep: &Keep) -> Result<(bool, Option<PathBuf>), String> {
        let (to, spare) = (self.to.0.as_path(), self.spare.0.as_path());
        let Some(first) = self.kept.first().map(|p| p.0.as_path()) else { return Ok((false, None)) };
        let mut left = None;
        private(first.parent().unwrap_or(Path::new("/")))?;
        if is_there(spare) {
            // In the middle of three steps. This takes them back, whichever way they went.
            if is_there(first) {
                if is_there(to) {
                    left = Some(keep.leave(to)?);
                }
                put(first, to).map_err(at(to))?;
            }
            put(spare, first).map_err(at(first))?;
        }
        // Who it is says how far it came. In a copy of the whole home nobody has the old numbers, and there it is what is in it.
        let all: Vec<&Path> = [to].into_iter().chain(self.kept.iter().map(|p| p.0.as_path())).collect();
        let known = [&self.was, &self.came].into_iter().flatten().any(|w| all.iter().any(|p| identity(p).as_ref() == Some(&w.number)));
        let is = |path: &Path, which: &Option<Which>| {
            let Some(which) = which.as_ref().filter(|_| is_there(path)) else { return false };
            if known { identity(path).as_ref() == Some(&which.number) } else { !which.print.is_empty() && print(path) == which.print }
        };
        let old = all[1..].iter().find(|p| is(p, &self.was));
        match old {
            Some(old) if is_there(to) => {
                let ours = is(to, &self.came);
                change_places(old, to, spare).map_err(at(to))?;
                if !ours {
                    left = Some(keep.leave(old)?);
                }
            }
            Some(old) => put(old, to).map_err(at(to))?,
            None if self.was.is_none() && !is_there(first) && is(to, &self.came) => put(to, first).map_err(at(to))?,
            None if self.was.is_some() && !known && !is(to, &self.was) && all[1..].iter().any(|p| is_there(p)) => {
                return Err(format!("nobody can tell whether {} is the old folder or the new one", paths::short(to)));
            }
            None => {
                self.sync(&all)?;
                return Ok((left.is_some(), left));
            }
        }
        self.sync(&all)?;
        Ok((true, left))
    }
    fn sync(&self, all: &[&Path]) -> Result<(), String> {
        let folders: BTreeSet<&Path> = all.iter().filter_map(|p| p.parent()).filter(|p| p.is_dir()).collect();
        folders.into_iter().try_for_each(sync)
    }
}

// ---------- small files, with their way back ----------

/// What a file should have in it.
#[derive(Clone, Debug, PartialEq)]
pub enum Text {
    Here(Vec<u8>),
    /// It is read only when it is its turn: all of them together can be larger than the memory.
    In(PathBuf),
}

/// A file as it should be. `data`: with its rights, or None for no file. With `LINK` as its rights it is a link, and `data` is where to: some people
/// have their settings somewhere else.
#[derive(Clone, Debug, PartialEq)]
pub struct Wanted {
    pub to: PathBuf,
    pub data: Option<(Text, u32)>,
}

impl Wanted {
    /// A new file is only for the user.
    pub fn new(to: PathBuf, data: &[u8]) -> Wanted {
        Wanted { to, data: Some((Text::Here(data.into()), 0o600)) }
    }
    pub fn copy(to: PathBuf, from: PathBuf) -> Wanted {
        Wanted { to, data: Some((Text::In(from), 0o600)) }
    }
}

#[derive(Serialize, Deserialize)]
struct Kept {
    to: Place,
    /// The rights of the one before and of the new one. None: there was or is none.
    old: Option<u32>,
    new: Option<u32>,
}

fn here(path: &Path) -> Result<Option<(Vec<u8>, u32)>, String> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", paths::short(path))),
        Ok(m) if m.is_symlink() => {
            let to = fs::read_link(path).map_err(|e| format!("{}: {e}", paths::short(path)))?;
            Ok(Some((to.into_os_string().into_vec(), LINK)))
        }
        Ok(m) => Ok(Some((read(path, FILE)?, m.permissions().mode() & 0o777))),
    }
}

/// What `here` has read, as a new file.
fn file(to: &Path, text: &[u8], mode: u32) -> Result<(), String> {
    if mode == LINK {
        return step("link", to).and_then(|()| symlink(OsStr::from_bytes(text), to)).map_err(at(to));
    }
    write(to, text)?;
    fs::set_permissions(to, Permissions::from_mode(mode)).map_err(at(to))?;
    sync(to)
}

/// The change to these files, after it is written down how they are.
pub fn files(keep: &Keep, wanted: Vec<Wanted>) -> Result<Swap, String> {
    let (mut all, mut swap) = (vec![], Swap::new(keep));
    for (n, Wanted { to, data }) in wanted.into_iter().enumerate() {
        let store = |what: &str, side: &Option<(Vec<u8>, u32)>| match (keep.folder(), side) {
            (Some(folder), Some((text, _))) => write(&folder.join(format!("{what}-{n}")), text),
            _ => Ok(()),
        };
        let old = here(&to)?;
        store("old", &old)?;
        let old = old.map(|o| o.1);
        let data = match data {
            Some((Text::In(from), mode)) => Some((read(&from, FILE)?, mode)),
            Some((Text::Here(text), mode)) => Some((text, mode)),
            None => None,
        };
        store("new", &data)?;
        all.push(Kept { to: Place(to.clone()), old, new: data.as_ref().map(|d| d.1) });
        match data {
            Some((text, mode)) => {
                file(&swap.beside(to)?, &text, mode)?;
            }
            None => {
                let room = to.parent().unwrap_or(Path::new("/")).to_path_buf();
                let old = Swap::name(&to, "old", &room);
                swap.add(to, None, vec![old])?;
            }
        }
    }
    keep.json(FILES, &all)?;
    Ok(swap)
}

/// What it takes to have these files as they were, and the names of those that stay: they are new, and the user has changed them since. `keep`:
/// where the way back from that will be.
pub fn files_before(from: &Path, keep: &Keep) -> Result<(Vec<Wanted>, Vec<String>), String> {
    let (mut back, mut stay) = (vec![], vec![]);
    for (n, Kept { to: Place(to), old, new }) in json::<Vec<Kept>>(from, FILES)?.unwrap_or_default().into_iter().enumerate() {
        let side = |what: &str, mode: Option<u32>| -> Result<_, String> {
            mode.map(|m| Ok((read(&from.join(format!("{what}-{n}")), FILE)?, m))).transpose()
        };
        let mode = old;
        let (old, new): (Option<_>, Option<_>) = (side("old", old)?, side("new", new)?);
        // One that can't be read is another one.
        let now = here(&to).unwrap_or(Some((vec![], 0)));
        match next(keep, &now, &old, &new) {
            Next::Same => {}
            Next::Back => back.push(Wanted { to, data: mode.map(|m| (Text::In(from.join(format!("old-{n}"))), m)) }),
            Next::Stays => stay.push(crate::entry::clean(&to.file_name().unwrap_or_default().to_string_lossy())),
        }
    }
    Ok((back, stay))
}

/// What going back means for one thing.
#[derive(Debug, PartialEq)]
pub enum Next {
    /// It is as it was, or it was new and is gone.
    Same,
    Back,
    /// The user has changed it since, and it came with the backup, or there would be no way back to what it is now. So it is theirs.
    Stays,
}

/// `now`, before the backup came back, and right after it.
pub fn next<T: PartialEq>(keep: &Keep, now: &Option<T>, old: &Option<T>, new: &Option<T>) -> Next {
    match () {
        _ if now == old => Next::Same,
        _ if now != new && old.is_none() => Next::Stays,
        // Gone may also mean that the launcher was killed between two steps.
        _ if now != new && now.is_some() && keep.is_after_a_crash() => Next::Stays,
        _ => Next::Back,
    }
}

/// "“a” and “b” stay, because you have changed them since"
pub fn staying(names: &[String]) -> Option<String> {
    let shown: Vec<String> = names.iter().take(5).map(|n| format!("“{n}”")).collect();
    let more = names.len() - shown.len();
    let all = shown.join(", ") + &if more > 0 { format!(" and {}", amount(more, "more", "more")) } else { String::new() };
    match names.len() {
        0 => None,
        1 => Some(format!("{all} stays, because you have changed it since")),
        _ => Some(format!("{all} stay, because you have changed them since")),
    }
}

// ---------- rows of a database ----------

/// Rows as they are, in a database of their own.
pub struct Rows(Connection);

fn text(e: rusqlite::Error) -> String {
    format!("the copy for “backup undo”: {e}")
}

impl Rows {
    fn new(file: &Path) -> Result<Rows, String> {
        write(file, b"")?; // SQLite would let others read it.
        let db = Connection::open(file).map_err(text)?;
        db.execute_batch("PRAGMA synchronous = FULL; BEGIN").map_err(text)?;
        Ok(Rows(db))
    }
    /// None: it isn't there any more.
    pub fn open(file: &Path) -> Result<Option<Rows>, String> {
        if !file.is_file() {
            return Ok(None);
        }
        Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY).map(|db| Some(Rows(db))).map_err(text)
    }
    /// Everything that was added is on the disk after this.
    pub fn done(&self) -> Result<(), String> {
        self.0.execute_batch("COMMIT").map_err(text)
    }
    pub fn db(&self) -> &Connection {
        &self.0
    }

    /// The rows that this gives go into `table`.
    pub fn add(&self, table: &str, from: &Connection, sql: &str, with: impl Params) -> Result<(), String> {
        let mut find = from.prepare(sql).map_err(text)?;
        let names: Vec<String> = find.column_names().map(|n| format!("\"{n}\"")).collect();
        self.0.execute_batch(&format!("CREATE TABLE IF NOT EXISTS \"{table}\" ({})", names.join(", "))).map_err(text)?;
        let mut put = self.0.prepare(&insert("INSERT INTO", table, &names)).map_err(text)?;
        let mut rows = find.query(with).map_err(text)?;
        while let Some(row) = rows.next().map_err(text)? {
            let row = (0..names.len()).map(|i| row.get::<_, Value>(i)).collect::<rusqlite::Result<Vec<_>>>().map_err(text)?;
            put.execute(params_from_iter(row)).map_err(text)?;
        }
        Ok(())
    }

    /// Each row of `table`, in the order that they came, with the names of its columns.
    pub fn each(&self, table: &str, mut row: impl FnMut(&[String], Vec<Value>) -> Result<(), String>) -> Result<(), String> {
        let there = "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1";
        if self.0.query_row(there, [table], |r| r.get::<_, i64>(0)).map_err(text)? == 0 {
            return Ok(());
        }
        let mut find = self.0.prepare(&format!("SELECT * FROM \"{table}\" ORDER BY rowid")).map_err(text)?;
        let names: Vec<String> = find.column_names().map(|n| format!("\"{n}\"")).collect();
        let mut rows = find.query([]).map_err(text)?;
        while let Some(r) = rows.next().map_err(text)? {
            row(&names, (0..names.len()).map(|i| r.get::<_, Value>(i)).collect::<rusqlite::Result<_>>().map_err(text)?)?;
        }
        Ok(())
    }

    /// Put the rows of `table` into this one. What has the same key there stays.
    pub fn put(&self, table: &str, into: &Connection, name: &str) -> Result<(), String> {
        self.each(table, |names, row| {
            let mut put = into.prepare_cached(&insert("INSERT OR IGNORE INTO", name, names)).map_err(text)?;
            put.execute(params_from_iter(row)).map(drop).map_err(text)
        })
    }

    /// Is this exactly what `table` has, in the same order? `but`: a column that says nothing.
    pub fn same(&self, table: &str, there: &Connection, sql: &str, with: impl Params, but: &str) -> Result<bool, String> {
        let mut find = there.prepare(sql).map_err(text)?;
        let count = find.column_count();
        let mut rows = find.query(with).map_err(text)?;
        let mut same = true;
        self.each(table, |names, mut kept| {
            if same {
                let row = rows.next().map_err(text)?;
                let row = row.map(|r| (0..count).map(|i| r.get::<_, Value>(i)).collect::<rusqlite::Result<Vec<_>>>());
                let mut row = row.transpose().map_err(text)?.unwrap_or_default();
                if let Some(n) = names.iter().position(|name| name.trim_matches('"') == but).filter(|n| *n < row.len()) {
                    [row.remove(n), kept.remove(n)].into_iter().for_each(drop);
                }
                same = row == kept;
            }
            Ok(())
        })?;
        Ok(same && rows.next().map_err(text)?.is_none())
    }
}

pub fn insert(how: &str, table: &str, names: &[String]) -> String {
    let marks: Vec<String> = (1..=names.len()).map(|i| format!("?{i}")).collect();
    format!("{how} \"{table}\" ({}) VALUES ({})", names.join(", "), marks.join(", "))
}

#[cfg(test)]
mod tests {
    use super::steps::{Disk, GOOD};
    use super::*;

    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Dir {
            let path = std::env::temp_dir().join(format!("undo-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Dir(path)
        }
        fn names(&self, below: &str) -> Vec<String> {
            let mut all: Vec<String> =
                fs::read_dir(self.0.join(below)).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            all.sort();
            all
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn only_our_own_files_beside_others_go() {
        let p = Dir::new("ours");
        for name in [".a.toml.new-12-0", ".a.old-1-22"] {
            assert!(is_ours(&p.0.join(name)), "{name}");
        }
        for name in
            ["a.new-1-1", ".new-1-1", ".a.new-1", ".a.new-1-x", ".a.new-1-1-1", ".a.new--1", ".a.newer-1-1", "folder", ".a.new-1-1~"]
        {
            assert!(!is_ours(&p.0.join(name)), "{name}");
        }
        let keep = Keep::new(p.0.join("undo/core")).unwrap();
        let below = keep.part("notes").unwrap();
        for name in [".a.new-1-1", ".b.new-1-1", ".c.new-1-1", "mine"] {
            fs::write(p.0.join(name), "").unwrap();
        }
        // "mine" isn't one of ours, whatever the list says.
        keep.beside(&[&p.0.join(".a.new-1-1"), &p.0.join("mine")]).unwrap();
        below.beside(&[&p.0.join(".b.new-1-1")]).unwrap();
        sweep(&[], &[p.0.join("undo")], None).unwrap();
        assert_eq!(p.names(""), [".c.new-1-1", "mine"]); // `.c` has our name, but isn't written down.
    }

    /// Nothing goes that a record needs, whether it says so by its place or by its number, and nothing at all when a record can't be read.
    #[test]
    fn what_a_record_needs_stays() {
        let p = Dir::new("needs");
        let path = |name: &str| p.0.join(name);
        let names = [".place.new-1-1", ".number.new-1-2", ".left.new-1-3"];
        fs::create_dir_all(path("kept")).unwrap();
        names.iter().for_each(|n| fs::create_dir(path("kept").join(n)).unwrap());
        fs::create_dir(path(".beside.old-1-4")).unwrap();
        let keep = Keep::new(path("now/plugins")).unwrap();
        let part = keep.part("notes").unwrap();
        let need = |which: &str, at: &str| Need { which: which.into(), paths: vec![Place(path(at))] };
        let number = identity(&path("kept").join(names[1])).unwrap();
        part.needs(&[need("0-0", "kept/.place.new-1-1"), need(&number, "nowhere")]).unwrap();
        part.beside(&[&path(".beside.old-1-4")]).unwrap();
        keep.ready().unwrap();
        // Somebody else has the name of something of ours that is gone.
        let old = Keep::new(path("gone/1/plugins")).unwrap();
        old.beside(&[&path("kept").join(names[0]), &path(".beside.old-1-4")]).unwrap();
        old.ready().unwrap();
        fs::write(path("gone/1/plugins").join(NEEDS), "[{").unwrap(); // Killed in the middle of it.

        let (records, gone, kept) = ([path("now")], [path("gone/1")], path("kept"));
        let list = path("now/plugins/notes").join(NEEDS);
        for damage in ["{", ""] {
            fs::write(&list, damage).unwrap();
            assert!(sweep(&records, &gone, Some(&kept)).is_err());
        }
        fs::remove_file(path("now/plugins").join(NEEDS)).unwrap();
        fs::write(&list, "[]").unwrap();
        assert!(sweep(&records, &gone, Some(&kept)).unwrap_err().contains("doesn't say what it needs"));
        assert_eq!(
            (p.names("kept").len(), p.names(""), p.names("gone").len()),
            (3, [".beside.old-1-4", "gone", "kept", "now"].map(String::from).into(), 1)
        );

        fs::write(path("now/plugins").join(NEEDS), "[]").unwrap();
        fs::write(&list, serde_json::to_vec(&[need("0-0", "kept/.place.new-1-1"), need(&number, "nowhere")]).unwrap()).unwrap();
        sweep(&records, &gone, Some(&kept)).unwrap();
        assert_eq!(
            (p.names("kept"), p.names("")),
            ([names[1], names[0]].map(String::from).into(), ["gone", "kept", "now"].map(String::from).into())
        );
        sweep(&[], &[path("now")], Some(&kept)).unwrap();
        assert_eq!((p.names("kept").len(), p.names("gone").len()), (0, 0));
    }

    /// After a step that failed only at the end there has to be something new in the file, or the next launcher finds that step there.
    #[test]
    fn a_step_writes_even_without_a_difference() {
        let p = Dir::new("in place");
        let mut db = Connection::open(p.0.join("x")).unwrap();
        db.execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE t (a); PRAGMA user_version = 7").unwrap();
        let mut step = |write: bool| {
            let before = p.0.join("x-wal").metadata().unwrap().len();
            let step = db.transaction().unwrap();
            if write {
                in_place_of_a_failed_one(&step).unwrap();
            }
            step.commit().unwrap();
            p.0.join("x-wal").metadata().unwrap().len() - before
        };
        assert_eq!(step(false), 0);
        assert!(step(true) > 0);
        assert_eq!(db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), 7);
    }

    /// The old home may still be in use, so nothing may lead there.
    #[test]
    fn a_path_leads_to_the_home_that_is_here_now() {
        let roots = |home: &str| [("config:", PathBuf::from(home).join("c")), ("state:", PathBuf::from(home).join("s"))];
        for (path, moved) in
            [("/old/c/themes/x", "/new/c/themes/x"), ("/old/s", "/new/s/"), ("/old/other", "/old/other"), ("/x\u{fe}", "/x\u{fe}")]
        {
            let bytes = Place::bytes(Path::new(path), &roots("/old"));
            assert_eq!(Place::path(&bytes, &roots("/old")), Path::new(path));
            assert_eq!(Place::path(&bytes, &roots("/new")), Path::new(moved));
        }
    }

    // ---------- whole folders ----------

    /// A plugin's folder, a store, and what the next step of the user would find.
    struct Home(Dir);
    impl Home {
        fn at(&self, name: &str) -> PathBuf {
            self.0.0.join(name)
        }
        fn put(&self, name: &str, what: &str) {
            fs::create_dir_all(self.at(name)).unwrap();
            fs::write(self.at(name).join("what"), what).unwrap();
        }
        fn live(&self) -> Option<String> {
            fs::read_to_string(self.at("plugins/notes/what")).ok()
        }
        /// As a part of the launcher does it.
        fn change(&self, name: &str, prepare: impl FnOnce(&mut Swap) -> Result<bool, String>) -> Result<(), String> {
            let keep = Keep::new(self.at(name))?.storing(self.at("kept"), self.at("left"));
            let mut swap = Swap::new(&keep);
            if !prepare(&mut swap)? {
                return Ok(());
            }
            let about = swap.about(&self.at("plugins/notes")).unwrap();
            keep.json("about", &about)?;
            keep.needs(&about.needs().into_iter().collect::<Vec<_>>())?;
            keep.ready()?;
            swap.now().map(drop)
        }
        fn restore(&self, name: &str, what: &str) -> Result<(), String> {
            self.change(name, |swap| {
                let new = swap.folder(self.at("plugins/notes"), &self.at("plugins"))?;
                write(&new.join("what"), what.as_bytes()).map(|()| true)
            })
        }
        fn about(&self, name: &str) -> Folder {
            json(&self.at(name), "about").unwrap().unwrap()
        }
        fn undo(&self, from: &str, name: &str) -> Result<(), String> {
            self.change(name, |swap| self.about(from).before(swap, &self.at("plugins")))
        }
        /// What a launcher does that finds this.
        fn settle(&self, name: &str) -> Result<(bool, Option<PathBuf>), String> {
            if !is_ready(&self.at(name)) {
                return Ok((false, None));
            }
            self.about(name).back(&Keep::nothing(&self.at(name)).storing(self.at("kept"), self.at("left")))
        }
        fn sweep(&self, records: &[&str], gone: &[&str]) {
            let paths = |all: &[&str]| all.iter().filter(|n| !n.is_empty()).map(|n| self.at(n)).filter(|p| p.exists()).collect::<Vec<_>>();
            sweep(&paths(records), &paths(gone), Some(&self.at("kept"))).unwrap();
        }
        /// Everything of ours that is still somewhere.
        fn ours(&self) -> usize {
            ["kept", "plugins"]
                .iter()
                .flat_map(|f| fs::read_dir(self.at(f)).into_iter().flatten().flatten())
                .filter(|e| is_ours(&e.path()))
                .count()
        }
    }

    const DISKS: [Disk; 3] = [GOOD, Disk { plain: true, ..GOOD }, Disk { apart: Some("plugins"), ..GOOD }];

    /// Cut off after each step, in the change and also while that is taken back: after that it is as before, and so is the way back from the change
    /// before. Then everything works as if nothing had been.
    #[test]
    fn a_folder_that_is_cut_off_goes_back() {
        for (disk, there) in DISKS.into_iter().flat_map(|disk| [(disk, true), (disk, false)]) {
            for (first, cut) in (0..).flat_map(|first| [0, 1, 2, 3, 4, 5, 9].map(|cut| (first, cut))) {
                let home = Home(Dir::new("cut"));
                fs::create_dir_all(home.at("plugins")).unwrap();
                let old = there.then(|| "mine".to_string());
                if there {
                    home.put("plugins/notes", "mine");
                }
                let mut whole = 0;
                // A restore, its undo, and the undo of that.
                for (n, [from, to]) in [["", "1"], ["1", "2"], ["2", "3"]].into_iter().enumerate() {
                    let before = home.live();
                    let change = || if from.is_empty() { home.restore(to, "theirs") } else { home.undo(from, to) };
                    steps::watch(Disk { work: first, ..disk });
                    let done = change();
                    whole += usize::from(steps::end().len() <= first);
                    assert!(done.is_ok() || first < 100, "{disk:?} {n}: {done:?}");
                    let ready = is_ready(&home.at(to));
                    steps::watch(Disk { work: cut, ..disk });
                    let _ = home.settle(to);
                    steps::end();
                    steps::watch(disk);
                    let context = format!("{disk:?} {there} {n}, cut off after {first} and {cut}");
                    home.settle(to).unwrap_or_else(|e| panic!("{context}: {e}"));
                    assert_eq!(home.settle(to).unwrap(), (false, None), "{context}");
                    assert_eq!(home.live(), before, "{context}");
                    assert!(ready || done.is_err());
                    home.sweep(&[from], &[to]);
                    assert_eq!(home.live(), before, "{context}");
                    assert_eq!(home.ours(), usize::from(!from.is_empty() && (there || n == 2)), "{context}");
                    change().unwrap_or_else(|e| panic!("{context}: {e}"));
                    home.sweep(&[to], &[from]);
                    steps::end();
                    assert_eq!(home.live(), if n == 1 { old.clone() } else { Some("theirs".into()) }, "{context}");
                    assert!(!home.at("left").exists());
                }
                home.sweep(&[], &["3"]);
                assert_eq!(home.ours(), 0);
                if whole == 3 {
                    break;
                }
            }
        }
    }

    /// The number of a disk can be another one after each start of the computer, and then no folder would be found again.
    #[test]
    fn a_folder_is_known_wherever_it_is() {
        let home = Home(Dir::new("number"));
        ["a", "b"].iter().for_each(|name| home.put(name, ""));
        let a = identity(&home.at("a")).unwrap();
        assert_eq!(a.split('-').next(), Some(home.at("a").metadata().unwrap().ino().to_string().as_str()));
        assert_eq!(a.split('-').count(), 2, "nothing else is in it: {a}");
        fs::rename(home.at("a"), home.at("c")).unwrap();
        assert_eq!(identity(&home.at("c")), Some(a.clone()));
        assert!(identity(&home.at("b")) != Some(a) && identity(&home.at("a")).is_none());
    }

    /// Somebody could look for the reminders just then, and believe that there are none.
    #[test]
    fn a_file_is_never_missing_in_between() {
        for disk in DISKS {
            for work in 0.. {
                let p = Dir::new("between");
                let file = p.0.join("file");
                fs::write(&file, "old").unwrap();
                let keep = Keep::new(p.0.join("undo/1")).unwrap();
                let swap = files(&keep, vec![Wanted::new(file.clone(), b"new")]).unwrap();
                steps::watch(Disk { work, ..disk });
                let done = swap.now().is_ok();
                steps::end();
                let text = fs::read_to_string(&file).unwrap();
                assert!(text == "new" || !done && text == "old", "{disk:?} {work}: {text}");
                if done {
                    break;
                }
            }
        }
    }

    /// What the user has put there since is never ours to delete, and what is kept says how far it came, not that.
    #[test]
    fn what_the_user_has_put_there_since_is_left() {
        for there in [true, false] {
            for what in ["another", "nothing", "in the same folder"] {
                let home = Home(Dir::new("since"));
                if there {
                    home.put("plugins/notes", "mine");
                }
                home.restore("1", "theirs").unwrap();
                if what != "in the same folder" {
                    fs::remove_dir_all(home.at("plugins/notes")).unwrap();
                }
                if what == "another" {
                    home.put("plugins/notes", "newer");
                }
                let (different, left) = home.settle("1").unwrap();
                home.sweep(&[], &["1"]);
                let live = match (there, what) {
                    (true, _) => Some("mine"),
                    (false, "another") => Some("newer"),
                    _ => None,
                };
                assert_eq!(home.live().as_deref(), live, "{there} {what}");
                assert_eq!((different, left.is_some()), (there || what.starts_with("in"), there && what == "another"), "{there} {what}");
                if let Some(left) = left {
                    assert_eq!(fs::read_to_string(left.join("what")).unwrap(), "newer");
                }
                assert_eq!(home.ours(), 0);
            }
        }
    }

    /// In a copy each file has another number. The time when it was changed is the same.
    #[test]
    fn a_folder_is_known_in_a_copy_of_the_home() {
        let copy = |home: &Home| {
            let run = std::process::Command::new("cp").arg("-a").arg(&home.0.0).arg(home.0.0.with_extension("copy")).status().unwrap();
            assert!(run.success());
            fs::remove_dir_all(&home.0.0).unwrap();
            fs::rename(home.0.0.with_extension("copy"), &home.0.0).unwrap();
        };
        let home = Home(Dir::new("copy"));
        home.put("plugins/notes", "mine");
        home.restore("1", "theirs").unwrap();
        copy(&home);
        home.sweep(&["1"], &[]);
        home.undo("1", "2").unwrap();
        assert_eq!(home.live().as_deref(), Some("mine"));
        // Cut off, and only then copied.
        copy(&home);
        assert_eq!(home.settle("2").unwrap(), (true, None));
        assert_eq!((home.live().as_deref(), home.settle("2").unwrap()), (Some("theirs"), (false, None)));
        // Changed in the copy: nobody can tell, so nothing is done.
        fs::write(home.at("plugins/notes/what"), "changed").unwrap();
        copy(&home);
        fs::write(home.at("kept").join(&home.0.names("kept")[0]).join("what"), "changed too").unwrap();
        assert!(home.settle("2").unwrap_err().contains("nobody can tell"));
    }

    /// Each step that something else relies on is on the disk before that begins. A launcher that is killed doesn't show it, a power cut does.
    #[test]
    fn everything_is_on_the_disk_before_the_next_step() {
        let home = Home(Dir::new("order"));
        home.put("plugins/notes", "mine");
        let find = |all: &[String], what: &str| all.iter().position(|s| s.starts_with(what)).unwrap_or_else(|| panic!("{what}: {all:#?}"));
        let steps = |work: &dyn Fn()| {
            steps::watch(GOOD);
            work();
            let base = format!("{}/", home.0.0.display());
            steps::end().iter().map(|s| s.replace(&base, "")).collect::<Vec<_>>()
        };
        for (from, to) in [("", "1"), ("1", "2")] {
            let all = steps(&|| if from.is_empty() { home.restore(to, "theirs") } else { home.undo(from, to) }.unwrap());
            let (ready, exchange) = (find(&all, &format!("write {to}/{READY}")), find(&all, "exchange plugins/notes"));
            let folder = format!("sync {to}");
            assert!(
                all[..ready].iter().rposition(|s| *s == folder) > all[..ready].iter().rposition(|s| s.starts_with(&format!("write {to}/")))
            );
            assert!(all[ready..exchange].contains(&folder), "{all:#?}");
            if from.is_empty() {
                let written = all.iter().rposition(|s| s.starts_with("write kept/")).unwrap();
                assert!(
                    written < exchange && all[written..exchange].iter().filter(|s| s.starts_with("sync kept")).count() == 2,
                    "{all:#?}"
                );
            }
            let after = &all[exchange..];
            assert!(
                after.contains(&"sync kept".into())
                    && after.contains(&"sync plugins".into())
                    && !after.iter().any(|s| s.starts_with("write"))
            );
            assert!(!all.iter().any(|s| s.starts_with("delete")));
        }
    }

    #[test]
    fn all_files_or_none_and_the_way_back() {
        let p = Dir::new("files");
        let path = |name: &str| p.0.join(name);
        let mode = |name: &str| path(name).metadata().unwrap().permissions().mode() & 0o777;
        fs::write(path("a"), "old a").unwrap();
        fs::set_permissions(path("a"), Permissions::from_mode(0o640)).unwrap();
        fs::write(path("gone"), "old").unwrap();
        fs::create_dir(path("folder")).unwrap();
        fs::write(path("folder/full"), "").unwrap();
        let all = || vec![Wanted::new(path("a"), b"new a"), Wanted::new(path("b"), b"new b"), Wanted { to: path("gone"), data: None }];

        // The last one can't change: a folder isn't a file.
        let keep = Keep::new(path("undo/1")).unwrap();
        assert!(files(&keep, [all(), vec![Wanted::new(path("folder"), b"x")]].concat()).is_err());
        sweep(&[], &[path("undo")], None).unwrap();
        assert_eq!(
            (p.names(""), fs::read_to_string(path("a")).unwrap()),
            (["a", "folder", "gone"].map(String::from).into(), "old a".into())
        );

        let keep = Keep::new(path("undo/2")).unwrap();
        let swap = files(&keep, all()).unwrap();
        assert!(!is_ready(&path("undo/2")));
        keep.ready().unwrap();
        // Before anything has changed there is nothing to take back.
        let user = Keep::default();
        assert_eq!(files_before(&path("undo/2"), &user).unwrap(), (vec![], vec![]));
        drop(swap.now().unwrap());
        let sweep = |all: &[&str]| sweep(&all.iter().map(|n| path(n)).collect::<Vec<_>>(), &[], None).unwrap();
        sweep(&["undo/2"]);
        assert_eq!(
            (p.names(""), fs::read_to_string(path("a")).unwrap()),
            (["a", "b", "folder", "undo"].map(String::from).into(), "new a".into())
        );

        // What was replaced comes back, also when it has changed since. What is new and has changed since stays.
        let crash = Keep::nothing(&path("undo/2"));
        for keep in [&user, &crash] {
            let (back, stay) = files_before(&path("undo/2"), keep).unwrap();
            assert_eq!((back.len(), stay.len()), (3, 0));
        }
        fs::write(path("a"), "mine").unwrap();
        fs::write(path("b"), "mine").unwrap();
        // Nobody could go back from what is done after a crash, so there everything that has changed since stays.
        let (back, stay) = files_before(&path("undo/2"), &crash).unwrap();
        assert_eq!((back.len(), stay), (1, ["a", "b"].map(String::from).into()));
        let (back, stay) = files_before(&path("undo/2"), &user).unwrap();
        assert_eq!((back.len(), stay), (2, vec!["b".to_string()]));
        let again = Keep::new(path("undo/3")).unwrap();
        drop(files(&again, back).unwrap().now().unwrap());
        assert_eq!((fs::read_to_string(path("a")).unwrap(), mode("a")), ("old a".into(), 0o640));
        assert_eq!((fs::read_to_string(path("b")).unwrap(), fs::read_to_string(path("gone")).unwrap()), ("mine".into(), "old".into()));
        // And forward again.
        let forward = Keep::new(path("undo/5")).unwrap();
        drop(files(&forward, files_before(&path("undo/3"), &user).unwrap().0).unwrap().now().unwrap());
        sweep(&["undo/3", "undo/5"]);
        assert_eq!((fs::read_to_string(path("a")).unwrap(), path("gone").exists()), ("mine".into(), false));
        assert_eq!(p.names(""), ["a", "b", "folder", "undo"]);

        // Some people have links there, to where their settings really are. It stays a link, and what it leads to stays as it is.
        symlink(path("gone"), path("link")).unwrap();
        fs::write(path("gone"), "somewhere else").unwrap();
        let keep = Keep::new(path("undo/4")).unwrap();
        drop(files(&keep, vec![Wanted::new(path("link"), b"new")]).unwrap().now().unwrap());
        assert!(!path("link").is_symlink() && fs::read_to_string(path("link")).unwrap() == "new");
        drop(files(&Keep::default(), files_before(&path("undo/4"), &user).unwrap().0).unwrap().now().unwrap());
        assert_eq!(
            (fs::read_link(path("link")).unwrap(), fs::read_to_string(path("gone")).unwrap()),
            (path("gone"), "somewhere else".into())
        );
        assert_eq!(files_before(&path("undo/4"), &user).unwrap(), (vec![], vec![]));

        // An older copy that goes takes nothing with it that was put aside later, so no name comes twice.
        let names: Vec<PathBuf> = ["undo/2", "undo/3", "undo/4"].iter().flat_map(|k| beside(&path(k)).unwrap()).collect();
        assert_eq!(names.iter().collect::<std::collections::BTreeSet<_>>().len(), names.len());
    }

    #[test]
    fn rows_come_back_as_they_were() {
        let p = Dir::new("rows");
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE t (id INTEGER PRIMARY KEY, a TEXT, b BLOB); INSERT INTO t VALUES (3, 'x', x'00ff'), (-1, NULL, 5), (7, '', 1.5)",
        )
        .unwrap();
        let all = "SELECT * FROM t ORDER BY id";
        let rows = Rows::new(&p.0.join("t.db")).unwrap();
        rows.add("t", &db, all, []).unwrap();
        rows.done().unwrap();
        assert_eq!(p.0.join("t.db").metadata().unwrap().permissions().mode() & 0o777, 0o600);
        let rows = Rows::open(&p.0.join("t.db")).unwrap().unwrap();
        assert!(rows.same("t", &db, all, [], "").unwrap());
        db.execute_batch("UPDATE t SET b = 6 WHERE id = -1").unwrap();
        assert!(!rows.same("t", &db, all, [], "").unwrap() && rows.same("t", &db, all, [], "b").unwrap());
        db.execute_batch("DELETE FROM t").unwrap();
        assert!(!rows.same("t", &db, all, [], "").unwrap());
        rows.put("t", &db, "t").unwrap();
        assert!(rows.same("t", &db, all, [], "").unwrap() && rows.same("none", &db, "SELECT 1 WHERE 0", [], "").unwrap());
        assert!(Rows::open(&p.0.join("none")).unwrap().is_none());
    }
}
