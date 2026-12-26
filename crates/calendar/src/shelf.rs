//! All calendars in memory, only while somebody looks at them. Files that haven't changed aren't read again.
use crate::budget::{Budget, Shares};
use crate::event::{Event, When};
use crate::ics::{self, Found};
use crate::rule::Fuel;
use crate::sources::{Place, Source};
use crate::{DUES, safely, web};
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
/// For finding the files, and for reading them.
const LOOKING: Duration = Duration::from_secs(5);
const READING: Duration = Duration::from_secs(10);
/// Whoever was cut by time had no fair turn when it was shorter than this.
const FAIR: Duration = Duration::from_secs(1);
const ASKING: Duration = Duration::from_secs(5);
/// Of the fuel for one question, for each event.
const EACH: u64 = 300_000;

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
    /// Made of its path.
    number: u64,
    stamp: Stamp,
    name: Option<String>,
    pub events: Vec<Event>,
    size: usize,
    broken: usize,
    whole: bool,
    /// There was no room for all of it.
    full: bool,
    /// There was no time for all of it.
    late: bool,
    /// Because others had taken it, so the next question reads it again.
    again: bool,
    /// It has something in it that we stumble over, so nothing of it is here.
    strange: bool,
}

pub struct Calendar {
    /// The same as long as it lies at the same place. Two calendars can have the same event.
    pub id: u64,
    /// The id of its source. A folder can have several calendars.
    pub source: String,
    pub name: Arc<str>,
    pub files: Vec<Arc<File>>,
    /// Why it isn't there, or not in full.
    pub problems: Vec<String>,
}

pub struct Shelf {
    pub calendars: Vec<Calendar>,
    /// The clock of the user, by which days were reckoned.
    pub zone: TimeZone,
    /// The ids of those that shared the room.
    sources: Vec<String>,
}

/// One event of a calendar, for finding it again. Without a calendar it is from an old log.
pub struct Wanted {
    pub calendar: Option<u64>,
    pub event: u64,
    /// Second since 1970.
    pub at: i64,
    pub mark: Option<u64>,
}

/// Files of one calendar that are still to be read.
#[derive(Default)]
struct Folder {
    path: PathBuf,
    name: String,
    files: Vec<(PathBuf, Stamp)>,
}

/// How much may still be looked for.
struct Room {
    files: usize,
    end: Instant,
    /// There was more.
    full: bool,
}

impl Shelf {
    /// `folder` is where the copies from the web are.
    pub fn load(sources: &[Source], folder: &Path, zone: &TimeZone, old: Option<&Shelf>) -> Shelf {
        Shelf::within(LOOKING, READING, sources, folder, zone, old)
    }

    pub fn within(looking: Duration, reading: Duration, sources: &[Source], folder: &Path, zone: &TimeZone, old: Option<&Shelf>) -> Shelf {
        let ids: Vec<String> = sources.iter().map(|s| s.id.clone()).collect();
        // Whoever has moved to another time zone has other days.
        let old = old.filter(|o| o.zone == *zone);
        // What had no room may have some now, but only when other calendars share it.
        let same = old.is_some_and(|o| o.sources == ids);
        let old = old.into_iter().flat_map(|o| &o.calendars).flat_map(|c| &c.files).filter(|f| !f.again && (same || !(f.full || f.late)));
        let old: HashMap<&Path, &Arc<File>> = old.map(|f| (f.path.as_path(), f)).collect();
        // Here the events are files.
        let mut budget = Budget { events: FILES, memory: MEMORY, fuel: Fuel(FUEL), end: Instant::now() + looking };
        let mut shares = Shares::new(&mut budget, sources.len());
        let one = |source| {
            shares.next(|budget| {
                let mut room = Room { files: budget.events, end: budget.end, full: false };
                let found = folders(source, folder, &mut room);
                budget.events = room.files;
                found
            })
        };
        let found: Vec<_> = sources.iter().flat_map(one).collect();
        // Only from now on: a network that hangs may have taken all the time for looking.
        let mut budget = Budget { events: EVENTS, memory: MEMORY, fuel: Fuel(FUEL), end: Instant::now() + reading };
        let mut shares = Shares::new(&mut budget, found.len());
        let one = |(source, folder, problems)| shares.next(|budget| Calendar::read(source, folder, problems, &old, zone, budget));
        Shelf { calendars: found.into_iter().map(one).collect(), zone: zone.clone(), sources: ids }
    }

    /// Everything that is on between these two, in milliseconds since 1970. What comes back is for the user: which calendars have more than that.
    pub fn between(&self, from: i64, to: i64, mut each: impl FnMut(&Calendar, &File, &Event, When)) -> Vec<String> {
        let mut budget = Budget { events: DUES, memory: usize::MAX, fuel: Fuel(FUEL), end: Instant::now() + ASKING };
        let mut shares = Shares::new(&mut budget, self.calendars.len());
        // A part of a second counts for the second it is in.
        let (from, to) = (from.div_euclid(1000), to.saturating_add(999).div_euclid(1000));
        let mut whole = |c: &Calendar| shares.next(|budget| c.between(from, to, budget, &mut each));
        let missing: Vec<&Calendar> = self.calendars.iter().filter(|c| !whole(c)).collect();
        missing.iter().map(|c| format!("{} has more dates than can be worked out here, so some are missing", c.name)).collect()
    }

    /// The event that is on at this second, or the same one at another time. Two events of a calendar can say that they are the same, so then it is
    /// the one with this mark.
    pub fn find(&self, wanted: &Wanted) -> Option<(&Calendar, &File, &Event, Option<When>)> {
        let mut fuel = Fuel(FUEL);
        let mut found: Option<(&Calendar, &File, &Event, Option<When>)> = None;
        for calendar in self.calendars.iter().filter(|c| wanted.calendar.is_none_or(|id| c.id == id)) {
            for (file, event) in calendar.all().filter(|(_, e)| e.id == wanted.event) {
                let mut when = None;
                let mut see = |w: When| when = when.or(Some(w).filter(|w| w.from == wanted.at));
                fuel.part(EACH, |fuel| safely(|| event.between(wanted.at, wanted.at + 1, fuel, &mut see)));
                if when.is_some() && wanted.mark.is_none_or(|m| m == mark(file, event)) {
                    return Some((calendar, file, event, when));
                }
                if found.as_ref().is_none_or(|f| f.3.is_none() && when.is_some()) {
                    found = Some((calendar, file, event, when));
                }
            }
        }
        found
    }
}

/// What tells two events apart that have the same UID and the same time.
pub fn mark(file: &File, event: &Event) -> u64 {
    file.number ^ ics::hash(&event.title).rotate_left(1) ^ ics::hash(&event.place).rotate_left(2)
}

/// The calendars in a source, not read yet, and what went wrong with them.
fn folders<'a>(source: &'a Source, folder: &Path, room: &mut Room) -> Vec<(&'a Source, Folder, Vec<String>)> {
    let (path, web) = match &source.place {
        Place::Disk(path) => (path.clone(), false),
        Place::Web(_) => (web::file(folder, &source.id), true),
    };
    let mut problems = vec![];
    let mut found = look(&path, room).unwrap_or_else(|why| {
        // It wasn't there yet, or there was no internet. The web part has something to say about that.
        if !web {
            problems.push(format!("{}: {why}", source.shown()));
        }
        vec![Folder { path, name: source.shown(), files: vec![] }]
    });
    if room.full {
        problems.push(format!("{} has too many files or folders, so some are missing", source.shown()));
    }
    // Only once, however many calendars there are.
    let mut problems = Some(problems);
    found.drain(..).map(|f| (source, f, problems.take().unwrap_or_default())).collect()
}

impl Calendar {
    fn read(
        source: &Source,
        folder: Folder,
        mut problems: Vec<String>,
        old: &HashMap<&Path, &Arc<File>>,
        zone: &TimeZone,
        budget: &mut Budget,
    ) -> Calendar {
        let id = ics::hash(&format!("{}\n{}", source.id, folder.path.display()));
        let mut files: Vec<Arc<File>> = vec![];
        // By their names, if the user can do something with those.
        let mut unread = vec![];
        let mut skipped = false;
        let several = folder.files.len() > 1;
        let mut shares = Shares::new(budget, folder.files.len());
        for (path, stamp) in folder.files {
            let place = path.clone();
            let known = old.get(path.as_path()).filter(|f| f.stamp == stamp);
            // Opening thousands of files takes its time too. Those that are here already come at once, so the next time there are more of them.
            if known.is_none() && shares.late() {
                skipped = true;
                continue;
            }
            let file = shares.next(|budget| match known {
                Some(known) => {
                    budget.events = budget.events.saturating_sub(known.events.len());
                    budget.take(known.size);
                    Ok((*known).clone())
                }
                None => File::read(path, stamp, zone, budget).map(Arc::new),
            });
            if file.as_ref().map_or(true, |f| f.strange) {
                unread.push(ics::short(&place.file_name().unwrap_or_default().to_string_lossy()));
            }
            files.extend(file.ok());
        }
        let own = files.first().filter(|_| files.len() == 1 || source.host().is_some()).and_then(|f| f.name.clone());
        let name = own.or(source.host().map(str::to_string)).unwrap_or(folder.name);
        match &unread[..] {
            [] => {}
            [file] if several => problems.push(format!("{name}: the file {file} can't be read")),
            [_] => problems.push(format!("{name} can't be read")),
            [file, ..] => problems.push(format!("{name}: {} can't be read, such as {file}", count(unread.len(), "file"))),
        }
        let broken = files.iter().map(|f| f.broken).sum();
        if broken > 0 {
            problems.push(format!("{name}: {} can't be understood in full", count(broken, "event")));
        }
        if files.iter().any(|f| f.full) {
            problems.push(format!("{name} isn't there in full: there is too much in it"));
        } else if skipped || files.iter().any(|f| f.late) {
            problems.push(format!("{name} isn't there in full: reading it takes too long. Ask again, and more of it may be there"));
        } else if files.iter().any(|f| !f.whole) {
            problems.push(format!("{name} isn't there in full: a file ends too early"));
        }
        Calendar { id, source: source.id.clone(), name: name.into(), files, problems }
    }

    fn all(&self) -> impl Iterator<Item = (&File, &Event)> {
        self.files.iter().flat_map(|f| f.events.iter().map(move |e| (&**f, e)))
    }

    pub fn events(&self) -> usize {
        self.files.iter().map(|f| f.events.len()).sum()
    }

    /// False when there is more than the budget allows.
    fn between(&self, from: i64, to: i64, budget: &mut Budget, each: &mut dyn FnMut(&Calendar, &File, &Event, When)) -> bool {
        let mut whole = true;
        // How much fuel there was when somebody looked at the clock. Most events need none of it, and thousands of those are quick.
        let mut looked = budget.fuel.0;
        for (n, (file, event)) in self.all().enumerate() {
            let look = n % 256 == 255 || looked - budget.fuel.0 > EACH / 10;
            if look {
                looked = budget.fuel.0;
            }
            if budget.events == 0 || budget.fuel.0 == 0 || (look && budget.late()) {
                return false;
            }
            let (events, fuel) = (&mut budget.events, &mut budget.fuel);
            let mut give = |when| {
                whole &= *events > 0;
                if *events > 0 {
                    *events -= 1;
                    each(self, file, event, when);
                }
            };
            // One strange event must not take the time of all others, nor take them along when we stumble over it.
            let all = fuel.part(EACH, |fuel| safely(|| event.between(from, to, fuel, &mut give)));
            whole &= all == Some(true);
        }
        whole
    }
}

pub fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

impl File {
    fn read(path: PathBuf, stamp: Stamp, zone: &TimeZone, budget: &mut Budget) -> std::io::Result<File> {
        let input = BufReader::with_capacity(64 << 10, open(&path)?);
        let start = Instant::now();
        // We may have a mistake that only this file finds. Then the others are there all the same.
        let read = safely(|| ics::read(input, zone, budget));
        let strange = read.is_none();
        let found = read.unwrap_or(Ok(Found { whole: true, ..Found::default() }))?;
        let Found { name, events, broken, whole, full, late, shared } = found;
        let size = events.iter().map(Event::size).sum::<usize>() + shared;
        let (number, again) = (ics::hash(&path.to_string_lossy()), late && start.elapsed() < FAIR);
        Ok(File { number, path, stamp, name, events, size, broken, whole, full, late, again, strange })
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
fn look(path: &Path, room: &mut Room) -> Result<Vec<Folder>, String> {
    let meta = std::fs::metadata(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "there is no such file or folder".into(),
        _ => e.to_string(),
    })?;
    if !meta.is_dir() {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        room.files = room.files.saturating_sub(1);
        return Ok(vec![Folder { path: path.into(), name: ics::short(&name), files: vec![(path.into(), Stamp::of(&meta))] }]);
    }
    let mut out = vec![];
    std::fs::read_dir(path).map_err(|e| e.to_string())?;
    walk(path, DEPTH, room, &mut out);
    match out.is_empty() {
        true => Err("there are no .ics files in it".into()),
        false => Ok(out),
    }
}

fn walk(path: &Path, depth: usize, room: &mut Room, out: &mut Vec<Folder>) {
    if room.full {
        return;
    }
    let Ok(all) = std::fs::read_dir(path) else { return };
    let (mut files, mut folders) = (vec![], vec![]);
    for entry in all.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Ok(kind) = entry.file_type() else { continue };
        if Instant::now() >= room.end {
            room.full = true;
            break;
        }
        if name.starts_with('.') {
            continue;
        }
        if kind.is_dir() {
            folders.push(entry.path());
        } else if kind.is_file() && name.to_ascii_lowercase().ends_with(".ics") {
            if room.files == 0 {
                room.full = true;
                break;
            }
            room.files -= 1;
            files.extend(entry.metadata().ok().map(|m| (entry.path(), Stamp::of(&m))));
        }
    }
    if !files.is_empty() {
        files.sort_by(|a, b| a.0.cmp(&b.0));
        out.push(Folder { path: path.into(), name: name(path), files });
    }
    folders.sort();
    if depth > 0 {
        folders.iter().for_each(|f| walk(f, depth - 1, room, out));
    }
}

/// vdirsyncer keeps the name of a calendar in a file beside its events.
fn name(folder: &Path) -> String {
    let mut text = String::new();
    let given = open(&folder.join("displayname")).ok().and_then(|f| f.take(1000).read_to_string(&mut text).ok());
    let name = ics::short(given.map_or("", |_| text.as_str()));
    if name.is_empty() { ics::short(&folder.file_name().unwrap_or_default().to_string_lossy()) } else { name }
}
