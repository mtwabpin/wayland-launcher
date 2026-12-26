//! Making one: every part of the launcher puts what it has into a folder of its own, and that becomes one file.
use crate::archive::{self, Limits};
use crate::record::{Made, Record, care, no_care};
use jiff::{Timestamp, tz::TimeZone};
use launcher_core::{Engine, NAME, paths, saved};
use rustix::fs::{CWD, RenameFlags, renameat_with};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const ENDING: &str = ".tar.gz";
const PART: &str = ".part";
pub const ABOUT: &str = "about.json";
/// Goes up when an older launcher can't read what a newer one writes.
pub const FORMAT: u32 = 1;

/// What stays out of every backup, whatever the parts say.
pub const LEFT_OUT: &str = "What this launcher recognises as a password or a key, 2FA codes, addresses of calendars, what plugins may do, notifications of other apps, screen time, \
                            and lines that began with a space";
pub const TYPED: &str = "It holds the log, and with it what you typed and what came out, also notes, todos and a password in a command. \
                         Keep it where nobody else reads it";

/// Nobody can see from a text whether there is a secret in it. Notes and todos belong to plugins, so they are in every backup, also without the log.
pub const WRITTEN: &str = "Aliases, notes, todos, dates and reminders are in it as you wrote them, and so is what plugins have stored, config.toml with \
                           its comments and with tables that nobody knows, and every file in the folder of a plugin. Also a password, the login of \
                           a plugin or a link with a key in one of them: only what is recognised by its name stays out";

/// `about.json`, the first file in a backup. For whoever reads it, all of this may be a lie.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct About {
    /// `FORMAT`
    pub format: u32,
    pub made_by: String,
    /// Milliseconds since 1970.
    pub at: i64,
    pub log: bool,
    /// What isn't in it.
    pub left_out: Vec<String>,
    /// Parts that couldn't be saved, and why.
    pub missing: BTreeMap<String, String>,
}

pub fn now() -> i64 {
    SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_millis() as i64
}

/// The time on the clock of the user, or "" for one that doesn't exist.
pub fn time(at: i64, format: &str) -> String {
    let time = Timestamp::from_millisecond(at).ok().map(|t| t.to_zoned_datetime(TimeZone::system()));
    time.and_then(|t| jiff::fmt::strtime::format(format, &t).ok()).unwrap_or_default()
}

/// How a part of the launcher is called when it has nothing to say about itself.
pub fn label(id: &str) -> String {
    let known = match id {
        "core" => "Settings, aliases and the log",
        "apps" => "Apps: what you use, pinned, renamed or hid",
        "tools" => "Reminders",
        "shaders" => "Wallpaper",
        "agenda" => "Calendars",
        "plugins" => "Plugins",
        other => return launcher_core::sentence(&launcher_core::entry::clean(other)),
    };
    known.into()
}

/// "1.2 MB"
pub fn size(bytes: u64) -> String {
    match bytes {
        0..1_000_000 => format!("{} KB", bytes.div_ceil(1000)),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

// ---------- a folder to work in ----------

/// A folder that only this user can look into, and that is gone at the end. What a program that was killed has left there goes when the next one
/// makes its own.
pub struct Work {
    pub path: PathBuf,
    place: PathBuf,
    /// As long as it is locked, somebody needs the folder.
    _lock: File,
}

impl Work {
    /// Folders that nobody needs any more, because a launcher was killed. The lock is only for the time that this takes.
    pub fn tidy(place: &Path) -> io::Result<File> {
        let one = OpenOptions::new().write(true).create(true).truncate(false).mode(0o600).open(place.join("work.lock"))?;
        one.lock()?;
        for old in fs::read_dir(place)?.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("work-")) {
            if File::open(old.path()).is_ok_and(|f| f.try_lock().is_ok()) {
                fs::remove_dir_all(old.path())?;
            }
        }
        Ok(one)
    }
    pub fn new(place: &Path) -> Result<Work, String> {
        let make = || {
            paths::private(place)?;
            let _one = Work::tidy(place)?;
            for n in 0.. {
                let path = place.join(format!("work-{}-{n}", std::process::id()));
                match DirBuilder::new().mode(0o700).create(&path) {
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                    made => made?,
                }
                let lock = File::open(&path)?;
                lock.try_lock().map_err(io::Error::from)?;
                care(place)?;
                return Ok(Work { path, place: place.into(), _lock: lock });
            }
            unreachable!("one of them is free")
        };
        make().map_err(|e: io::Error| format!("there is no place to work in {}: {e}", paths::short(place)))
    }
}
impl Drop for Work {
    fn drop(&mut self) {
        if let Err(e) = fs::remove_dir_all(&self.path) {
            launcher_core::complain(format!("{} can't be deleted: {e}", self.path.display()));
        }
        no_care(&self.place);
    }
}

// ---------- the file ----------

/// What came of it.
#[derive(Debug)]
pub struct Outcome {
    pub made: Made,
    /// What the parts said about what they left out.
    pub notes: Vec<String>,
    /// Parts that aren't in it, and why.
    pub missing: BTreeMap<String, String>,
}

impl Outcome {
    pub fn whole(&self) -> bool {
        self.missing.is_empty()
    }
}

/// A new file in `folder`, with the date in its name. It never takes the place of another one. `place`: the launcher's own folder for this. `log`: with
/// the log and the history. `begin` hears which file is there only until it is whole.
pub fn make(
    engine: &Engine,
    place: &Path,
    folder: &Path,
    log: bool,
    stop: &dyn Fn() -> bool,
    begin: &mut dyn FnMut(&Path),
) -> Result<Outcome, String> {
    if !folder.is_dir() {
        return Err(format!("the folder {} isn't there", paths::short(folder)));
    }
    let (work, at) = (Work::new(place)?, now());
    let top = format!("{NAME}-backup-{}{}", time(at, "%Y-%m-%d-%H%M"), if log { "" } else { "-no-log" });
    let root = work.path.join(&top);
    let fail = |e: io::Error| e.to_string();
    fs::create_dir(&root).map_err(fail)?;

    let (mut notes, mut missing) = (vec![], BTreeMap::new());
    let part_of = |id: &str| {
        let to = root.join(id);
        let one = Some(id).filter(|id| plain(id)).ok_or("this can't be the name of a folder")?;
        DirBuilder::new().mode(0o700).create(&to).map_err(|e| format!("{one}: {e}"))?;
        if stop() { Err("it was stopped".to_string()) } else { Ok(to) }
    };
    for (id, result) in engine.save(part_of) {
        match result {
            Ok(note) => notes.extend(note.map(|n| launcher_core::sentence(&n))),
            Err(e) => {
                // Half of a part is none. There may be no folder, if that was what didn't work.
                match plain(&id).then(|| fs::remove_dir_all(root.join(&id))) {
                    Some(Err(e)) if e.kind() != ErrorKind::NotFound => return Err(fail(e)),
                    _ => {}
                }
                missing.insert(id, e);
            }
        }
    }
    if stop() {
        return Err("it was stopped".into());
    }
    if !log {
        for name in saved::LOG {
            match fs::remove_file(root.join(saved::ID).join(name)) {
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(fail(e)),
                _ => {}
            }
        }
    }
    // Only what is there now: a file more would be one that nobody was asked about.
    let (files, unfit) = archive::files(&work.path)?;
    if files.is_empty() && !missing.is_empty() {
        return Err(missing.values().next().cloned().unwrap_or_default());
    }
    if !unfit.is_empty() {
        let first = unfit[0].strip_prefix(&top).unwrap_or(&unfit[0]).display().to_string();
        notes.push(format!(
            "{} files whose names are too long for an archive, such as {}",
            unfit.len(),
            launcher_core::entry::clean(&first)
        ));
    }
    let left_out = std::iter::once(LEFT_OUT.to_string()).chain(notes.iter().cloned()).collect();
    let about =
        About { format: FORMAT, made_by: format!("{NAME} {}", env!("CARGO_PKG_VERSION")), at, log, left_out, missing: missing.clone() };
    fs::write(root.join(ABOUT), serde_json::to_vec_pretty(&about).map_err(|e| e.to_string())?).map_err(fail)?;
    fs::write(root.join("README.txt"), readme(&about)).map_err(fail)?;
    let first = [ABOUT, "README.txt"].map(|name| PathBuf::from(&top).join(name));
    let files: Vec<PathBuf> = first.into_iter().chain(files).collect();
    let bytes = files.iter().map(|f| fs::metadata(work.path.join(f)).map_or(0, |m| m.len())).sum::<u64>();
    let folders = files.iter().flat_map(|f| f.ancestors().skip(1)).collect::<BTreeSet<_>>().len();
    let Limits { bytes: most, files: many, folders: places, .. } = archive::LIMITS;
    if bytes > most || files.len() > many || folders > places {
        return Err(format!("it would be too large: {} in {} files and {folders} folders", size(bytes), files.len()));
    }

    let part = folder.join(format!(".{top}-{}{PART}", std::process::id()));
    begin(&part);
    let written = write(&work.path, &files, &part, at, stop).and_then(|(sum, bytes)| {
        let end = if missing.is_empty() { "" } else { "-incomplete" };
        let name = free_name(&part, folder, &format!("{top}{end}")).map_err(|e| format!("{}: {e}", paths::short(folder)))?;
        let _ = File::open(folder).and_then(|f| f.sync_all()); // Some file systems can't.
        Ok(Made { folder: folder.into(), name, sum, at, size: bytes, log, whole: missing.is_empty() })
    });
    let made = written.inspect_err(|_| drop(fs::remove_file(&part)))?;
    Ok(Outcome { made, notes, missing })
}

/// One word that is a good name for a folder, as all ids of providers are.
pub fn plain(id: &str) -> bool {
    !id.is_empty() && id.len() <= 40 && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn write(from: &Path, files: &[PathBuf], to: &Path, at: i64, stop: &dyn Fn() -> bool) -> Result<(String, u64), String> {
    let fail = |e: io::Error| format!("{}: {e}", paths::short(to.parent().unwrap_or(to)));
    let file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(to).map_err(fail)?;
    let mut out = Summed { to: file, sum: Sha256::new(), bytes: 0 };
    archive::pack(from, files, &mut out, at as u64 / 1000, stop)?;
    out.to.sync_all().map_err(fail)?;
    Ok((hex(out.sum), out.bytes))
}

struct Summed {
    to: File,
    sum: Sha256,
    bytes: u64,
}
impl Write for Summed {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let n = self.to.write(data)?;
        self.sum.update(&data[..n]);
        self.bytes += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.to.flush()
    }
}

fn hex(sum: Sha256) -> String {
    sum.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Give it a name that nobody has, also when another launcher looks for one in this moment.
fn free_name(part: &Path, folder: &Path, name: &str) -> io::Result<String> {
    for n in 1..1000 {
        let name = if n == 1 { format!("{name}{ENDING}") } else { format!("{name}-{n}{ENDING}") };
        let to = folder.join(&name);
        match renameat_with(CWD, part, CWD, &to, RenameFlags::NOREPLACE) {
            Ok(()) => return Ok(name),
            Err(rustix::io::Errno::EXIST) => {}
            // Some file systems, such as those of a memory card or a server, don't know this.
            Err(rustix::io::Errno::INVAL | rustix::io::Errno::NOSYS | rustix::io::Errno::OPNOTSUPP) => {
                if to.symlink_metadata().is_err() {
                    return fs::rename(part, &to).map(|()| name);
                }
            }
            Err(e) => return Err(e.into()),
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

fn readme(about: &About) -> String {
    let mut text = format!(
        "A backup of {NAME}, made on {} by {}.\n\nTo bring it back, type in {NAME}: backup restore <this file>\nIt shows first what is in it \
         and what it would replace. “backup undo” takes that back, for 7 days or until you restore something again.\n\nWhat is in here are ordinary files: settings, and lists as JSON.\n",
        time(about.at, "%-d %B %Y, %H:%M"),
        about.made_by
    );
    text += &if about.log { format!("{TYPED}.\n") } else { "It was made without the log and the history.\n".into() };
    text += &format!("{WRITTEN}.\n\nNot in it:\n");
    text.extend(about.left_out.iter().map(|l| format!("- {l}\n")));
    text.extend(about.missing.iter().map(|(id, why)| format!("- {}: couldn't be saved ({why})\n", label(id))));
    text
}

// ---------- old ones ----------

/// ".launcher-backup-2026-12-25-1030-no-log-4711.part"
fn is_part(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let inside = name.strip_prefix(&format!(".{NAME}-backup-")).and_then(|n| n.strip_suffix(PART)).unwrap_or_default();
    let mut words: Vec<&str> = inside.split('-').collect();
    if words.len() == 7 && words[4..6] == ["no", "log"] {
        words.drain(4..6);
    }
    let lengths = [Some(4), Some(2), Some(2), Some(4), None];
    let fits = |(word, length): (&&str, &Option<usize>)| {
        !word.is_empty() && word.bytes().all(|b| b.is_ascii_digit()) && length.is_none_or(|n| word.len() == n)
    };
    words.len() == lengths.len() && words.iter().zip(&lengths).all(fits)
}

/// What a launcher that was killed has left in the folder for backups goes: only files that are written down as ours, and that have such a name.
/// If the folder isn't there, that has to wait.
pub fn tidy_parts(record: &mut Record) {
    record.parts.retain(|part| {
        if !part.parent().is_some_and(Path::is_dir) {
            return true;
        }
        if is_part(part) && part.symlink_metadata().is_ok_and(|m| m.is_file()) {
            let _ = fs::remove_file(part);
        }
        false
    });
    let many = record.parts.len().saturating_sub(100);
    record.parts.drain(..many);
}

/// Is the file still exactly what we wrote? Everybody can give a file such a name.
pub fn ours(made: &Made) -> bool {
    let read = || -> io::Result<bool> {
        let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
        let mut file = OpenOptions::new().read(true).custom_flags(flags.bits() as i32).open(made.path())?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.len() != made.size {
            return Ok(false);
        }
        let (mut sum, mut buffer) = (Sha256::new(), vec![0; 64 << 10]);
        loop {
            match file.read(&mut buffer)? {
                0 => return Ok(hex(sum) == made.sum),
                n => sum.update(&buffer[..n]),
            }
        }
    };
    read().unwrap_or(false)
}

/// After a new backup: delete those before it that are too many, and older ones that weren't whole. Only files that are written down as made here,
/// and that nobody has changed. One that isn't whole itself, or has no log, never takes the place of a better one.
pub fn tidy(record: &mut Record, new: &Made, keep: u32) {
    let mut same = 0;
    record.made.sort_by_key(|m| std::cmp::Reverse(m.at));
    record.made.retain(|old| {
        if old.folder != new.folder || old.at > new.at || old.name == new.name {
            same += (old.name == new.name) as u32;
            return true;
        }
        if old.path().symlink_metadata().is_err() {
            return false; // The user has deleted it, or taken it somewhere else.
        }
        let stays = match (old.whole, new.whole) {
            (false, _) => false,
            (true, false) => true,
            (true, true) if old.log != new.log => true,
            (true, true) => {
                same += 1;
                same <= keep.max(1)
            }
        };
        if !stays && ours(old) {
            let _ = fs::remove_file(old.path());
        }
        stays
    });
}
