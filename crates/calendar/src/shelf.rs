//! All calendars in memory, only while somebody looks at them. Files that haven't changed aren't read again.
use crate::event::{Event, When};
use crate::ics::{self, Budget};
use crate::rule::Fuel;
use crate::sources::{Place, Source};
use crate::web;
use jiff::tz::TimeZone;
use std::collections::HashMap;
use std::fs::{File as Disk, Metadata, OpenOptions};
use std::io::{BufReader, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Of all calendars together.
const EVENTS: usize = 100_000;
const MEMORY: usize = 64 << 20;
const FILES: usize = 50_000;
/// Of one file.
const SIZE: u64 = 64 << 20;
const DEPTH: usize = 4;
/// For reading, and for one question.
const FUEL: u64 = 30_000_000;
const PATIENCE: Duration = Duration::from_secs(15);

/// When it was changed, how large it is, and which one: any other means reading it again.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Stamp(i64, i64, u64, u64);

impl Stamp {
    fn of(m: &Metadata) -> Stamp {
        Stamp(m.mtime(), m.mtime_nsec(), m.size(), m.ino())
    }
}

pub struct File {
    pub path: PathBuf,
    stamp: Stamp,
    name: Option<String>,
    pub events: Vec<Event>,
    size: usize,
    broken: usize,
    whole: bool,
}

pub struct Calendar {
    /// The id of its source. A folder can have several calendars.
    pub source: String,
    pub name: Arc<str>,
    pub files: Vec<Arc<File>>,
    /// Why it isn't there, or not in full.
    pub problems: Vec<String>,
}

impl Calendar {
    pub fn events(&self) -> usize {
        self.files.iter().map(|f| f.events.len()).sum()
    }
}

pub struct Shelf {
    pub calendars: Vec<Calendar>,
    /// The clock of the user, by which days were reckoned.
    pub zone: TimeZone,
}

/// Files of one calendar that are still to be read.
struct Folder {
    name: String,
    files: Vec<(PathBuf, Stamp)>,
}

impl Shelf {
    /// `folder` is where the copies from the web are.
    pub fn load(sources: &[Source], folder: &Path, zone: &TimeZone, old: Option<&Shelf>) -> Shelf {
        let mut budget = Budget { events: EVENTS, memory: MEMORY, fuel: Fuel(FUEL), end: Instant::now() + PATIENCE };
        // Whoever has moved to another time zone has other days.
        let old = old.filter(|o| o.zone == *zone).into_iter().flat_map(|o| &o.calendars).flat_map(|c| &c.files);
        let old: HashMap<&Path, &Arc<File>> = old.map(|f| (f.path.as_path(), f)).collect();
        let mut calendars = vec![];
        let mut files = FILES;
        for source in sources {
            let (path, web) = match &source.place {
                Place::Disk(path) => (path.clone(), None),
                Place::Web(host) => (web::file(folder, &source.id), Some(host)),
            };
            let mut problems = vec![];
            let folders = match look(&path, &mut files) {
                Ok(folders) => folders,
                // It wasn't there yet, or there was no internet. The web part has something to say about that.
                Err(_) if web.is_some() => vec![Folder { name: String::new(), files: vec![] }],
                Err(why) => {
                    problems.push(format!("{}: {why}", source.shown()));
                    vec![Folder { name: source.shown(), files: vec![] }]
                }
            };
            if files == 0 {
                problems.push(format!("{} has more than {FILES} files, so some are missing", source.shown()));
            }
            for found in folders {
                let (mut read, mut unread) = (vec![], 0);
                for (path, stamp) in found.files {
                    if let Some(known) = old.get(path.as_path()).filter(|f| f.stamp == stamp && f.whole) {
                        budget.events = budget.events.saturating_sub(known.events.len());
                        budget.memory = budget.memory.saturating_sub(known.size);
                        read.push((*known).clone());
                        continue;
                    }
                    match File::read(path, stamp, zone, &mut budget) {
                        Ok(file) => read.push(Arc::new(file)),
                        Err(_) => unread += 1,
                    }
                }
                let single = read.len() == 1;
                let own = read.first().filter(|_| single || web.is_some()).and_then(|f| f.name.clone());
                let name = own.or(web.cloned()).unwrap_or(found.name);
                if unread > 0 {
                    problems.push(format!("{name}: {} can't be read", count(unread, "file")));
                }
                let broken = read.iter().map(|f| f.broken).sum();
                if broken > 0 {
                    problems.push(format!("{name}: {} can't be understood in full", count(broken, "event")));
                }
                if read.iter().any(|f| !f.whole) {
                    let why = if budget.memory == 0 || budget.events == 0 { "there are too many events" } else { "a file ends too early" };
                    problems.push(format!("{name} isn't there in full: {why}"));
                }
                let problems = std::mem::take(&mut problems);
                calendars.push(Calendar { source: source.id.clone(), name: name.into(), files: read, problems });
            }
        }
        Shelf { calendars, zone: zone.clone() }
    }

    /// Everything that is on between these two, in milliseconds since 1970. False when that was too much to reckon.
    pub fn between(&self, from: i64, to: i64, mut each: impl FnMut(&Calendar, &File, &Event, When)) -> bool {
        let mut fuel = Fuel(FUEL);
        // A part of a second counts for the second it is in.
        let (from, to) = (from.div_euclid(1000), to.saturating_add(999).div_euclid(1000));
        for calendar in &self.calendars {
            for file in &calendar.files {
                for event in &file.events {
                    // One strange event must not take the time of all others.
                    let mut own = Fuel(fuel.0.min(300_000));
                    let before = own.0;
                    event.between(from, to, &mut own, &mut |when| each(calendar, file, event, when));
                    if !fuel.burn((before - own.0) as usize) {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// The event with this id that is on at this second, or one with this id at all.
    pub fn find(&self, id: u64, at: i64) -> Option<(&Calendar, &File, &Event, Option<When>)> {
        let mut found = None;
        for calendar in &self.calendars {
            for file in &calendar.files {
                for event in file.events.iter().filter(|e| e.id == id) {
                    let mut when = None;
                    event.between(at, at + 1, &mut Fuel(300_000), &mut |w| when = when.or(Some(w).filter(|w| w.from == at)));
                    if when.is_some() {
                        return Some((calendar, &**file, event, when));
                    }
                    found = found.or(Some((calendar, &**file, event, None)));
                }
            }
        }
        found
    }
}

pub fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

impl File {
    fn read(path: PathBuf, stamp: Stamp, zone: &TimeZone, budget: &mut Budget) -> std::io::Result<File> {
        let found = ics::read(BufReader::with_capacity(64 << 10, open(&path)?), zone, budget)?;
        let size = found.events.iter().map(Event::size).sum();
        Ok(File { path, stamp, name: found.name, events: found.events, size, broken: found.broken, whole: found.whole })
    }
}

/// Never waits: something that only looks like a file, such as a pipe, isn't opened.
pub fn open(path: &Path) -> std::io::Result<std::io::Take<Disk>> {
    let file = OpenOptions::new().read(true).custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32).open(path)?;
    match file.metadata()?.is_file() {
        true => Ok(file.take(SIZE)),
        false => Err(std::io::ErrorKind::InvalidInput.into()),
    }
}

/// The calendars in a file or folder. Links in a folder aren't followed.
fn look(path: &Path, left: &mut usize) -> Result<Vec<Folder>, String> {
    let meta = std::fs::metadata(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "there is no such file or folder".into(),
        _ => e.to_string(),
    })?;
    if !meta.is_dir() {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        *left = left.saturating_sub(1);
        return Ok(vec![Folder { name: ics::short(&name), files: vec![(path.into(), Stamp::of(&meta))] }]);
    }
    let mut out = vec![];
    std::fs::read_dir(path).map_err(|e| e.to_string())?;
    walk(path, DEPTH, left, &mut out);
    match out.is_empty() {
        true => Err("there are no .ics files in it".into()),
        false => Ok(out),
    }
}

fn walk(path: &Path, depth: usize, left: &mut usize, out: &mut Vec<Folder>) {
    let Ok(all) = std::fs::read_dir(path) else { return };
    let (mut files, mut folders) = (vec![], vec![]);
    for entry in all.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Ok(kind) = entry.file_type() else { continue };
        if name.starts_with('.') || *left == 0 {
            continue;
        }
        if kind.is_dir() {
            folders.push(entry.path());
        } else if kind.is_file() && name.to_ascii_lowercase().ends_with(".ics") {
            *left -= 1;
            files.extend(entry.metadata().ok().map(|m| (entry.path(), Stamp::of(&m))));
        }
    }
    if !files.is_empty() {
        files.sort_by(|a, b| a.0.cmp(&b.0));
        out.push(Folder { name: name(path), files });
    }
    folders.sort();
    if depth > 0 {
        folders.iter().for_each(|f| walk(f, depth - 1, left, out));
    }
}

/// vdirsyncer keeps the name of a calendar in a file beside its events.
fn name(folder: &Path) -> String {
    let mut text = String::new();
    let given = open(&folder.join("displayname")).ok().and_then(|f| f.take(1000).read_to_string(&mut text).ok());
    let name = ics::short(given.map_or("", |_| text.as_str()));
    if name.is_empty() { ics::short(&folder.file_name().unwrap_or_default().to_string_lossy()) } else { name }
}
