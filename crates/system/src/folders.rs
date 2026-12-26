//! How much room folders take. Only reads names and sizes. Links aren't followed, and nothing of another file system is entered or even touched: it could be
//! a computer in the network that doesn't answer. Whatever changes meanwhile, it comes to an end with what it has found.
use crate::look::Pulse;
use rustix::fd::{AsFd, OwnedFd};
use rustix::fs::{AtFlags, CWD, FileType, Mode, OFlags, RawDir, ResolveFlags, Statx, StatxFlags, openat, openat2, statx};
use rustix::io::Errno;
use std::collections::HashSet;
use std::ffi::{CStr, CString, OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;

/// So many folders above the one that is read stay open. Of the others only the names are kept, so that a very deep tree doesn't use up the files that
/// the launcher may open.
const OPEN: usize = 32;
/// Files with several names that are remembered, so that each counts only once. These are the most that fit into 19 MB.
const MOST_LINKED: usize = 1_800_000;
/// Bytes for the names of folders in one folder that are still to be looked at.
const NAMES: usize = 32 << 20;
/// Folders right below that are told one by one. The others are only counted.
const TOLD: usize = 1000;
/// The longest way to a folder that is named instead of the one it is in.
const WAY: usize = 1000;

#[derive(Debug, Default, PartialEq)]
pub struct Room {
    pub bytes: u64,
    /// Without folders and links. One with several names is one file.
    pub files: u64,
    /// The folders right below, the largest first. Where one takes nearly everything of the one it is in, that one is named instead.
    pub folders: Vec<(PathBuf, u64)>,
    /// How many more there are, and what they take together.
    pub small: (usize, u64),
    /// What the files right in it take.
    pub direct: u64,
    /// Folders that couldn't be read.
    pub closed: usize,
    /// Folders below that are file systems of their own.
    pub apart: Vec<PathBuf>,
    /// False: somebody stopped it, and there is more than this.
    pub whole: bool,
    /// There were too many files with several names to remember all of them, so the sums are only about right.
    pub guessed: bool,
}

/// Which file system it is, and where that is mounted: the same one can be in two places.
type Place = (u32, u32, u64);

struct Level {
    name: OsString,
    /// Which folder it is, to know it again.
    id: (Place, u64),
    /// None: closed for now, because the way goes on far below.
    folder: Option<OwnedFd>,
    /// The folders in it that are still to be looked at, each with a zero at its end.
    left: Vec<u8>,
    bytes: u64,
    /// The largest folder in it, and its way from here.
    largest: (u64, PathBuf),
}

impl Level {
    fn next(&mut self) -> Option<CString> {
        self.left.pop()?;
        let start = self.left.iter().rposition(|b| *b == 0).map_or(0, |at| at + 1);
        CString::new(self.left.split_off(start)).ok()
    }
}

/// One walk through a folder.
struct Walk<'a> {
    /// Only what is on this one counts.
    place: Place,
    /// Where something else is mounted, by the way from the top.
    mounted: &'a [PathBuf],
    pulse: &'a Pulse,
    linked: HashSet<u64>,
    most_linked: usize,
    /// Parts of files with several names that aren't remembered.
    parts: f64,
    room: Room,
    way: Vec<Level>,
}

/// `mounted` is what `Mounts::below` says about this folder. The numbers so far are in `pulse`.
pub fn room(folder: &Path, mounted: &[PathBuf], pulse: &Pulse) -> std::io::Result<Room> {
    walk(folder, mounted, pulse, MOST_LINKED)
}

fn walk(folder: &Path, mounted: &[PathBuf], pulse: &Pulse, most_linked: usize) -> std::io::Result<Room> {
    // A thread that everything else goes before, on the processor and at the disk. It can't take that back, so it is one that is only for this.
    let _ = rustix::process::setpriority_process(None, 19);
    let top = openat(CWD, folder, READ, Mode::empty())?;
    let stat = look(&top, c"")?;
    Ok(Walk::new(&stat, mounted, pulse, most_linked).go(top, stat))
}

impl<'a> Walk<'a> {
    fn new(top: &Statx, mounted: &'a [PathBuf], pulse: &'a Pulse, most_linked: usize) -> Walk<'a> {
        Walk { place: place(top), mounted, pulse, linked: HashSet::new(), most_linked, parts: 0.0, room: Room::default(), way: vec![] }
    }
    fn go(mut self, top: OwnedFd, stat: Statx) -> Room {
        self.room.bytes = taken(&stat);
        let goes_on = self.enter(top, OsString::new(), &stat);
        self.finish(goes_on)
    }
    /// All that is left in the levels.
    fn finish(mut self, mut goes_on: bool) -> Room {
        while goes_on && let Some(level) = self.way.last_mut() {
            goes_on = match level.next() {
                Some(name) => self.down(&name),
                None => {
                    self.up();
                    true
                }
            };
        }
        // Stopped somewhere below: what was found on the way there counts for the folders above.
        while let Some(done) = self.way.pop() {
            self.add(done);
        }
        self.keep_largest();
        self.room.files += self.parts.round() as u64;
        self.room.whole = goes_on;
        self.room
    }

    /// Reads all names in a folder. False: nobody waits any more.
    fn enter(&mut self, folder: OwnedFd, name: OsString, stat: &Statx) -> bool {
        let mut level =
            Level { name, id: (place(stat), stat.stx_ino), folder: None, left: vec![], bytes: taken(stat), largest: Default::default() };
        let mounted = self.mounted_in(&level.name);
        let mut unread = false;
        let mut buffer = Vec::with_capacity(32 << 10);
        let mut all = RawDir::new(&folder, buffer.spare_capacity_mut());
        while let Some(entry) = all.next() {
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    unread |= e != Errno::NOENT; // The folder itself is gone.
                    break;
                }
            };
            let name = entry.file_name();
            if matches!(name.to_bytes(), b"." | b"..") {
                continue;
            }
            if mounted.iter().any(|m| m.as_bytes() == name.to_bytes()) {
                if entry.file_type() == FileType::Directory {
                    self.apart(&level.name, name);
                }
                continue;
            }
            let mut kind = entry.file_type();
            if kind != FileType::Directory {
                match look(&folder, name) {
                    // Some file systems don't say what it is.
                    Ok(stat) if FileType::from_raw_mode(stat.stx_mode.into()) == FileType::Directory => kind = FileType::Directory,
                    Ok(stat) => self.file(&stat, &mut level),
                    Err(e) => unread |= e == Errno::ACCESS, // All others are gone in the meantime.
                }
            }
            if kind == FileType::Directory {
                if level.left.len() < NAMES {
                    level.left.extend_from_slice(name.to_bytes_with_nul());
                } else {
                    self.room.closed += 1;
                }
            }
            if !self.told() {
                level.left.clear();
                if self.way.is_empty() {
                    self.room.direct = level.bytes;
                }
                self.way.push(level);
                return false;
            }
        }
        self.room.closed += unread as usize;
        if self.way.is_empty() {
            self.room.direct = level.bytes;
        }
        level.folder = Some(folder);
        self.way.push(level);
        if let Some(far) = self.way.len().checked_sub(OPEN + 1) {
            self.way[far].folder = None;
        }
        true
    }

    /// The names in the folder that is entered now where something else is mounted.
    fn mounted_in(&self, name: &OsStr) -> Vec<OsString> {
        if self.mounted.iter().all(|m| m.components().count() <= self.way.len()) {
            return vec![];
        }
        let here = path(&self.way, name);
        let below = self.mounted.iter().filter_map(|m| m.strip_prefix(&here).ok()).filter(|m| m.components().count() == 1);
        below.map(|m| m.as_os_str().to_owned()).collect()
    }

    fn file(&mut self, stat: &Statx, level: &mut Level) {
        let is_file = FileType::from_raw_mode(stat.stx_mode.into()) == FileType::RegularFile;
        let names = stat.stx_nlink.max(1);
        let mut bytes = taken(stat);
        if names > 1 && self.linked.contains(&stat.stx_ino) {
            return;
        }
        if names > 1 && self.linked.len() >= self.most_linked {
            // Nobody will know it again, so each of its names gets its part. With all of them in here the sum is right.
            bytes /= u64::from(names);
            self.parts += if is_file { 1.0 / f64::from(names) } else { 0.0 };
            self.room.guessed = true;
        } else {
            if names > 1 {
                self.linked.insert(stat.stx_ino);
            }
            self.room.files += u64::from(is_file);
        }
        self.count(bytes);
        level.bytes = level.bytes.saturating_add(bytes);
    }
    fn count(&mut self, bytes: u64) {
        self.room.bytes = self.room.bytes.saturating_add(bytes);
    }
    fn told(&self) -> bool {
        self.pulse.bytes.store(self.room.bytes, Relaxed);
        self.pulse.files.store(self.room.files, Relaxed);
        self.pulse.beat()
    }
    /// `inside` is a folder that isn't among the levels yet.
    fn apart(&mut self, inside: &OsStr, name: &CStr) {
        let path = path(&self.way, inside).join(OsStr::from_bytes(name.to_bytes()));
        if self.room.apart.len() < TOLD && path.as_os_str().len() <= WAY * 4 {
            self.room.apart.push(path);
        }
    }

    /// Into the next folder of the last level.
    fn down(&mut self, name: &CStr) -> bool {
        let Some(above) = self.way.last_mut().and_then(|l| l.folder.as_ref()) else { return true };
        // By its name alone nothing says whether something was mounted there a moment ago. Opened like this, that isn't even touched.
        let flags = READ | OFlags::NOFOLLOW;
        let folder = match openat2(above, name, flags, Mode::empty(), ResolveFlags::NO_XDEV) {
            Err(Errno::NOSYS | Errno::PERM | Errno::INVAL) => openat(above, name, flags, Mode::empty()),
            other => other,
        };
        let stat = match &folder {
            Ok(folder) => look(folder, c""),
            // Closed, but what it takes itself is known.
            Err(Errno::ACCESS) => look(above, name),
            Err(e) => Err(*e),
        };
        match (folder, stat) {
            (Err(Errno::XDEV), _) => self.apart(OsStr::new(""), name),
            (_, Ok(stat)) if place(&stat) != self.place => self.apart(OsStr::new(""), name),
            (Ok(folder), Ok(stat)) => {
                self.count(taken(&stat));
                return self.enter(folder, OsStr::from_bytes(name.to_bytes()).into(), &stat) && self.told();
            }
            (Err(_), Ok(stat)) => {
                self.room.closed += 1;
                self.count(taken(&stat));
                if let Some(above) = self.way.last_mut() {
                    above.bytes = above.bytes.saturating_add(taken(&stat));
                }
            }
            // Gone, or something else in the meantime.
            (_, Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP)) => {}
            (_, Err(_)) => self.room.closed += 1,
        }
        self.told()
    }

    /// A folder is finished: the one it is in gets its room.
    fn up(&mut self) {
        let Some(done) = self.way.pop() else { return };
        let Some(above) = self.way.last_mut() else { return };
        if above.folder.is_none() {
            // It was closed on the way down. If the folder was moved meanwhile, the way up leads to another one, and that isn't what was asked for.
            let back = done.folder.as_ref().and_then(|f| openat(f, c"..", UP, Mode::empty()).ok());
            above.folder = back.filter(|f| look(f, c"").is_ok_and(|s| (place(&s), s.stx_ino) == above.id));
            if above.folder.is_none() {
                self.room.closed += above.left.iter().filter(|b| **b == 0).count();
                above.left = vec![];
            }
        }
        self.add(done);
    }
    fn add(&mut self, done: Level) {
        let top = self.way.len() == 1;
        let Some(above) = self.way.last_mut() else { return };
        above.bytes = above.bytes.saturating_add(done.bytes);
        // "~/.local" says little when nearly everything in it is "~/.local/share/Games".
        let (bytes, path) = match done.largest {
            (most, below) if most > done.bytes / 5 * 4 && below.as_os_str().len() < WAY => (most, Path::new(&done.name).join(below)),
            _ => (done.bytes, PathBuf::from(&done.name)),
        };
        if top {
            self.room.folders.push((path, bytes));
            if self.room.folders.len() >= 2 * TOLD {
                self.keep_largest();
            }
        } else if bytes > above.largest.0 {
            above.largest = (bytes, path);
        }
    }

    fn keep_largest(&mut self) {
        let room = &mut self.room;
        room.folders.sort_by_key(|f| std::cmp::Reverse(f.1));
        for (_, bytes) in room.folders.drain(TOLD.min(room.folders.len())..) {
            room.small = (room.small.0 + 1, room.small.1.saturating_add(bytes));
        }
    }
}

const READ: OFlags = OFlags::DIRECTORY.union(OFlags::CLOEXEC).union(OFlags::NONBLOCK);
const UP: OFlags = OFlags::DIRECTORY.union(OFlags::CLOEXEC).union(OFlags::PATH);

/// Mounts nothing, follows no link and asks no computer in the network.
fn look(at: impl AsFd, name: &CStr) -> rustix::io::Result<Statx> {
    let how = AtFlags::EMPTY_PATH | AtFlags::SYMLINK_NOFOLLOW | AtFlags::NO_AUTOMOUNT | AtFlags::STATX_DONT_SYNC;
    statx(at, name, how, StatxFlags::BASIC_STATS | StatxFlags::MNT_ID)
}

fn place(stat: &Statx) -> Place {
    (stat.stx_dev_major, stat.stx_dev_minor, stat.stx_mnt_id)
}
fn taken(stat: &Statx) -> u64 {
    stat.stx_blocks.saturating_mul(512)
}

/// The way from the top to a folder in the last level.
fn path(way: &[Level], name: &OsStr) -> PathBuf {
    way.iter().map(|l| l.name.as_os_str()).chain([name]).filter(|n| !n.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;
    use std::ffi::OsString;
    use std::fs;
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::time::Duration;

    fn all(folder: &Path) -> Room {
        room(folder, &[], &Pulse::default()).unwrap()
    }
    fn begun<'a>(folder: &Path, pulse: &'a Pulse) -> (Walk<'a>, OwnedFd, Statx) {
        let top = openat(CWD, folder, READ, Mode::empty()).unwrap();
        let stat = look(&top, c"").unwrap();
        (Walk::new(&stat, &[], pulse, MOST_LINKED), top, stat)
    }

    #[test]
    fn the_largest_come_first() {
        let t = Folder::new("folders");
        for (name, kb) in [
            ("home/a/x", 100),
            ("home/b/c/d/big", 900),
            ("home/b/c/small", 8),
            ("home/b/tiny", 4),
            ("home/e/1/x", 300),
            ("home/e/2/x", 300),
            ("home/f", 40),
        ] {
            t.file(name, &"x".repeat(kb * 1000));
        }
        // None of these may count: a way out, a circle, and the same file under a second name.
        t.file("outside/huge", &"x".repeat(5_000_000));
        symlink(t.path("outside"), t.path("home/a/out")).unwrap();
        symlink(t.path("home"), t.path("home/a/circle")).unwrap();
        fs::hard_link(t.path("home/a/x"), t.path("home/a/again")).unwrap();
        let found = all(&t.path("home"));
        assert_eq!(found.folders.iter().map(|f| f.0.to_str().unwrap()).collect::<Vec<_>>(), ["b/c/d", "e", "a"]);
        assert!((900_000..930_000).contains(&found.folders[0].1) && (600_000..640_000).contains(&found.folders[1].1), "{found:?}");
        assert!((100_000..130_000).contains(&found.folders[2].1) && (40_000..60_000).contains(&found.direct), "{found:?}");
        assert!((1_650_000..1_800_000).contains(&found.bytes) && found.whole && found.closed == 0 && found.apart.is_empty(), "{found:?}");
        // A link that somebody names is meant.
        symlink(t.path("home"), t.path("way")).unwrap();
        assert_eq!(all(&t.path("way")), found);
        for wrong in ["home/f", "none", "home/a/out/huge"] {
            assert!(room(&t.path(wrong), &[], &Pulse::default()).is_err(), "{wrong}");
        }
    }

    #[test]
    fn closed_ones_and_a_stop() {
        let t = Folder::new("closed");
        t.file("home/shut/x", &"x".repeat(1_000_000));
        t.file("home/names/x", &"x".repeat(1_000_000));
        t.file("home/open/x", "x");
        let mode = |name: &str, mode: u32| fs::set_permissions(t.path(name), fs::Permissions::from_mode(mode)).unwrap();
        mode("home/shut", 0o000);
        mode("home/names", 0o400); // Its names can be read, and nothing else.
        let root = fs::metadata("/proc/self").unwrap().uid() == 0; // Nothing is closed for root.
        let found = all(&t.path("home"));
        assert_eq!((found.closed, found.whole), (if root { 0 } else { 2 }, true));
        assert!(root || found.bytes < 100_000);
        mode("home/shut", 0o700);
        mode("home/names", 0o700);

        // Nobody waits any more, or it has taken long enough: what is there by then is the answer.
        let pulse = Pulse::default();
        pulse.within(Duration::ZERO);
        let found = room(&t.path("home"), &[], &pulse).unwrap();
        assert!(!found.whole && found.files <= 1, "{found:?}");
    }

    /// What was found below counts for the folders above, wherever it ends.
    #[test]
    fn stopped_on_the_way() {
        let t = Folder::new("stopped");
        for n in 0..3 {
            t.file(&format!("home/a/{n}/b/c/x"), &"x".repeat(1_000_000));
            t.file(&format!("home/a/{n}/y"), &"x".repeat(500_000));
        }
        let pulse = Pulse::default();
        let (mut walk, top, stat) = begun(&t.path("home"), &pulse);
        walk.room.bytes = taken(&stat);
        assert!(walk.enter(top, OsString::new(), &stat));
        for name in [c"a", c"0", c"b", c"c"] {
            let level = walk.way.last_mut().unwrap();
            level.left = level.left.split_inclusive(|b| *b == 0).filter(|n| *n != name.to_bytes_with_nul()).flatten().copied().collect();
            assert!(walk.down(name));
        }
        pulse.within(Duration::ZERO);
        let found = walk.finish(true);
        assert!(!found.whole && found.bytes >= 1_500_000, "{found:?}");
        let sum = found.folders.iter().map(|f| f.1).sum::<u64>() + found.small.1 + found.direct;
        assert_eq!(sum, found.bytes, "{found:?}");
    }

    /// More files with several names than are remembered: the sum stays right when all names are in here, and somebody hears that it is a guess.
    #[test]
    fn many_files_with_several_names() {
        let t = Folder::new("linked");
        for file in 0..6 {
            t.file(&format!("home/{file}"), &"x".repeat(1_200_000));
            for name in 0..5 {
                fs::hard_link(t.path(&format!("home/{file}")), t.path(&format!("home/{file}-{name}"))).unwrap();
            }
        }
        let right = all(&t.path("home"));
        assert_eq!((right.files, right.guessed), (6, false));
        for most in [0, 3] {
            let guess = walk(&t.path("home"), &[], &Pulse::default(), most).unwrap();
            assert_eq!((guess.files, guess.guessed), (6, true));
            assert!(right.bytes - guess.bytes < 200, "{} instead of {}", guess.bytes, right.bytes);
        }
    }

    /// Deeper than a path can be long, and than a program may have files open.
    #[test]
    fn a_very_deep_tree() {
        let t = Folder::new("deep");
        const LEVELS: usize = 3000;
        let name = CString::new("d".repeat(100)).unwrap();
        fs::create_dir(t.path("home")).unwrap();
        let mut at = openat(CWD, t.path("home"), READ, Mode::empty()).unwrap();
        for level in 0..LEVELS {
            if level % 100 == 0 {
                drop(openat(&at, c"file", OFlags::CREATE | OFlags::WRONLY, Mode::RWXU).unwrap());
            }
            rustix::fs::mkdirat(&at, &name, Mode::RWXU).unwrap();
            at = openat(&at, &name, READ, Mode::empty()).unwrap();
        }
        drop(at);
        let found = all(&t.path("home"));
        assert_eq!((found.files as usize, found.closed, found.whole), (LEVELS / 100, 0, true));
        assert!(found.folders.len() == 1 && found.folders[0].0.as_os_str().len() < 2 * WAY, "{:?}", found.folders[0].0);
        // `remove_dir_all` keeps each level open and could need more than it may.
        assert!(std::process::Command::new("rm").arg("-r").arg(t.path("home")).status().unwrap().success());
    }

    #[test]
    fn a_folder_that_is_moved_away_meanwhile() {
        let t = Folder::new("moved");
        let deep: PathBuf = (0..60).map(|n| n.to_string()).collect();
        fs::create_dir_all(t.path("home").join(&deep)).unwrap();
        for n in [0, 5, 10] {
            let side: PathBuf = (0..n).map(|n| n.to_string()).collect();
            t.file(&format!("home/{}/side/x", side.display()), "x");
        }
        t.file("other/5/secret/x", &"x".repeat(1_000_000));
        let pulse = Pulse::default();
        let (mut walk, top, stat) = begun(&t.path("home"), &pulse);
        assert!(walk.enter(top, OsString::new(), &stat));
        for n in 0..60 {
            // The others wait in their level.
            let level = walk.way.last_mut().unwrap();
            let side = level.left.windows(5).any(|w| w == b"side\0");
            level.left = if side { b"side\0".to_vec() } else { vec![] };
            assert!(walk.down(&CString::new(n.to_string()).unwrap()));
        }
        assert_eq!(walk.way.iter().filter(|l| l.folder.is_some()).count(), OPEN);
        // The way back up now leads through another folder.
        fs::rename(t.path("home/0/1/2/3/4/5"), t.path("other/moved")).unwrap();
        let found = walk.finish(true);
        assert!(found.whole && found.bytes < 600_000, "nothing of another folder is in it: {found:?}");
        assert_eq!(found.closed, 2, "“side” in the two folders above can't be reached any more");
    }

    /// Whatever others do to it, it comes to an end and nothing breaks.
    #[test]
    fn a_tree_that_changes_all_the_time() {
        let t = Folder::new("changing");
        for n in 0..200 {
            t.file(&format!("home/{}/{n}/x", n % 10), "x");
        }
        t.file("outside/huge", &"x".repeat(20_000_000));
        let end = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for n in (0..200).cycle().take_while(|_| !end.load(Relaxed)) {
                    let (here, there) = (t.path(&format!("home/{}/{n}", n % 10)), t.path(&format!("home/{}/{n}", (n + 1) % 10)));
                    let _ = fs::rename(&here, &there);
                    // For a moment something else has its name.
                    let _ = if n % 2 == 0 { symlink(t.path("outside"), &here) } else { fs::write(&here, "x") };
                    let _ = fs::remove_file(&here);
                    let _ = fs::rename(&there, &here);
                }
            });
            for _ in 0..100 {
                let found = all(&t.path("home"));
                assert!(found.whole && found.bytes < 10_000_000, "{found:?}");
            }
            end.store(true, Relaxed);
        });
    }

    #[test]
    fn other_file_systems_stay_out() {
        let t = Folder::new("apart");
        t.file("home/a/b/x", &"x".repeat(1_000_000));
        t.file("home/c/y", "x");
        t.file("home/y", &"x".repeat(20_000));
        // Nobody can mount something for a test, so the folders below are said to be somewhere else than the one that is looked through.
        let pulse = Pulse::default();
        for other in [|p: Place| (p.0, p.1, p.2 + 1), |p: Place| (p.0, p.1 + 1, p.2)] {
            let (mut walk, top, stat) = begun(&t.path("home"), &pulse);
            walk.place = other(walk.place);
            let mut room = walk.go(top, stat);
            room.apart.sort();
            assert_eq!((room.apart, room.folders, room.files, room.whole), (vec!["a".into(), "c".into()], vec![], 1, true));
            assert!(room.bytes < 100_000 && room.bytes == room.direct);
        }
        // What the kernel says is mounted isn't even opened.
        let room = room(&t.path("home"), &["a/b".into(), "c".into(), "none/x".into()], &pulse).unwrap();
        let (mut apart, names) = (room.apart, room.folders.iter().map(|f| f.0.clone()).collect::<Vec<_>>());
        apart.sort();
        assert_eq!((apart, names, room.files), (vec!["a/b".into(), "c".into()], vec![PathBuf::from("a")], 1));
        // And a place is another one where something is mounted.
        let of = |path: &str| place(&look(openat(CWD, path, READ, Mode::empty()).unwrap(), c"").unwrap());
        assert!(of("/") != of("/proc") && of("/proc") == of("/proc/self"));
        let top = openat(CWD, "/", READ, Mode::empty()).unwrap();
        assert_eq!(openat2(top, "proc", READ, Mode::empty(), ResolveFlags::NO_XDEV).err(), Some(Errno::XDEV));
    }

    #[test]
    fn names_that_are_no_text_and_too_many_folders() {
        let t = Folder::new("odd");
        let odd = [&b"a\nb"[..], b"\xff\xfe", b"-rf", "\u{202e}cod".as_bytes(), &[b'l'; 255]];
        for (n, name) in odd.iter().enumerate() {
            let folder = t.path("home").join(OsString::from_vec(name.to_vec()));
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("x"), "x".repeat(100_000 * (n + 1))).unwrap();
        }
        let found = all(&t.path("home"));
        assert_eq!(found.folders.iter().rev().map(|f| f.0.as_os_str().as_bytes()).collect::<Vec<_>>(), odd);
        for n in 0..2 * TOLD + 10 {
            fs::create_dir(t.path(&format!("home/{n}"))).unwrap();
        }
        let many = all(&t.path("home"));
        assert_eq!((many.folders.len(), many.small.0), (TOLD, TOLD + 10 + odd.len()));
        assert_eq!(many.bytes, many.direct + many.small.1 + many.folders.iter().map(|f| f.1).sum::<u64>());
    }

    /// How long 100,000 files take, in a tree that it makes and deletes again, best on a real disk:
    /// `LARGE_IN=<folder> cargo test -p launcher-system a_large_folder -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn a_large_folder() {
        let t = Folder::within(&std::env::var_os("LARGE_IN").map_or_else(std::env::temp_dir, Into::into), "large");
        for n in 0..5000 {
            let folder = t.path(&format!("{}/{}/{n}", n % 10, n % 100));
            fs::create_dir_all(&folder).unwrap();
            (0..20).for_each(|file| fs::write(folder.join(file.to_string()), "").unwrap());
        }
        for round in 1..=3 {
            let start = std::time::Instant::now();
            let found = all(&t.path(""));
            println!("{round}: {} files in 5110 folders in {:?}", found.files, start.elapsed());
            assert_eq!(found.files, 100_000);
        }
    }
}
