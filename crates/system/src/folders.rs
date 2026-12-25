//! How much room folders take. Only reads names and sizes. Links aren't followed, and nothing of another file system is entered: it
//! could be a computer in the network that doesn't answer.
use rustix::fd::{AsFd, OwnedFd};
use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, Statx, StatxFlags, open, openat, statx};
use std::collections::HashSet;
use std::ffi::{CStr, OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// Each level keeps a folder open.
const DEEPEST: usize = 200;
/// Files with several names, whose room counts only once. Beyond this many they count each time.
const MOST_LINKED: usize = 500_000;
/// Ask whether to go on after this many files.
const ROUND: u64 = 256;

#[derive(Debug, Default, PartialEq)]
pub struct Room {
    pub bytes: u64,
    pub files: u64,
    /// The folders right below, the largest first. Where one takes nearly everything of the one it is in, that one is named instead.
    pub folders: Vec<(PathBuf, u64)>,
    /// What the files right in it take.
    pub direct: u64,
    /// Folders that couldn't be read.
    pub closed: usize,
    /// Folders below that are file systems of their own.
    pub apart: Vec<PathBuf>,
    /// False: somebody stopped it, and there is more than this.
    pub whole: bool,
}

struct Level {
    dir: Dir,
    name: OsString,
    bytes: u64,
    /// The largest folder in it, and its way from here.
    largest: (u64, PathBuf),
}

/// Which file system it is, and where that is mounted: the same one can be in two places.
type Place = (u32, u32, u64);

/// `go_on` hears the bytes and the files so far, from time to time.
pub fn room(folder: &Path, go_on: &mut dyn FnMut(u64, u64) -> bool) -> Result<Room, String> {
    let why = |e: rustix::io::Errno| std::io::Error::from(e).to_string();
    // The folder that somebody names may be a link.
    let top = open(folder, OPEN, Mode::empty()).map_err(why)?;
    let stat = look(&top, c"").map_err(why)?;
    let place = place(&stat);
    let mut room = Room::default();
    let mut linked = HashSet::new();
    let own = stat.stx_blocks * 512;
    let mut way = vec![Level { dir: Dir::new(top).map_err(why)?, name: OsString::new(), bytes: own, largest: Default::default() }];
    room.direct = own;
    room.bytes = own;
    while let Some(level) = way.last_mut() {
        let entry = match level.dir.read() {
            Some(Ok(entry)) => entry,
            end => {
                room.closed += end.is_some() as usize;
                let done = way.pop().expect("it was there a moment ago");
                close(done, &mut way, &mut room);
                continue;
            }
        };
        let name = entry.file_name();
        if matches!(name.to_bytes(), b"." | b"..") {
            continue;
        }
        let stat = match level.dir.fd().map_err(why).and_then(|fd| look(fd, name).map_err(why)) {
            Ok(stat) => stat,
            Err(_) => continue, // Gone in the meantime.
        };
        let is_folder = FileType::from_raw_mode(stat.stx_mode.into()) == FileType::Directory;
        if is_folder && self::place(&stat) != place {
            room.apart.push(path(&way, name));
            continue;
        }
        if !is_folder
            && stat.stx_nlink > 1
            && (linked.contains(&stat.stx_ino) || (linked.len() < MOST_LINKED && !linked.insert(stat.stx_ino)))
        {
            continue;
        }
        let bytes = stat.stx_blocks.saturating_mul(512);
        room.bytes = room.bytes.saturating_add(bytes);
        room.files += 1;
        if is_folder {
            match enter(level, name).filter(|_| way.len() < DEEPEST) {
                Some(dir) => way.push(Level { dir, name: OsStr::from_bytes(name.to_bytes()).into(), bytes, largest: Default::default() }),
                None => {
                    room.closed += 1;
                    let level = way.last_mut().expect("it was there a moment ago");
                    level.bytes += bytes;
                }
            }
        } else {
            level.bytes = level.bytes.saturating_add(bytes);
            if way.len() == 1 {
                room.direct = room.direct.saturating_add(bytes);
            }
        }
        if room.files.is_multiple_of(ROUND) && !go_on(room.bytes, room.files) {
            return Ok(room);
        }
    }
    room.folders.sort_by_key(|f| std::cmp::Reverse(f.1));
    room.whole = true;
    Ok(room)
}

/// The same on a thread that everything else goes before, on the processor and at the disk. A thread can't take that back, and the one
/// of a command may go on to start an app.
pub fn room_quietly(folder: &Path, go_on: &mut (dyn FnMut(u64, u64) -> bool + Send)) -> Result<Room, String> {
    std::thread::scope(|scope| {
        let work = || {
            let _ = rustix::process::setpriority_process(None, 19);
            room(folder, go_on)
        };
        let thread = std::thread::Builder::new().name("storage".into()).spawn_scoped(scope, work).map_err(|e| e.to_string())?;
        thread.join().unwrap_or_else(|_| Err("something went wrong".into()))
    })
}

/// A folder is finished: the one it is in gets its room.
fn close(done: Level, way: &mut [Level], room: &mut Room) {
    let Some(above) = way.last_mut() else { return };
    above.bytes = above.bytes.saturating_add(done.bytes);
    // "~/.local" says little when nearly everything in it is "~/.local/share/Games".
    let (bytes, path) = match done.largest {
        (most, below) if most > done.bytes / 5 * 4 => (most, Path::new(&done.name).join(below)),
        _ => (done.bytes, PathBuf::from(&done.name)),
    };
    if way.len() == 1 {
        room.folders.push((path, bytes));
    } else if let Some(above) = way.last_mut()
        && bytes > above.largest.0
    {
        above.largest = (bytes, path);
    }
}

const OPEN: OFlags = OFlags::DIRECTORY.union(OFlags::CLOEXEC).union(OFlags::NONBLOCK);

fn enter(level: &Level, name: &CStr) -> Option<Dir> {
    let fd: OwnedFd = openat(level.dir.fd().ok()?, name, OPEN | OFlags::NOFOLLOW, Mode::empty()).ok()?;
    Dir::new(fd).ok()
}

/// Mounts nothing, follows no link and asks no computer in the network.
fn look(at: impl AsFd, name: &CStr) -> rustix::io::Result<Statx> {
    let how = AtFlags::EMPTY_PATH | AtFlags::SYMLINK_NOFOLLOW | AtFlags::NO_AUTOMOUNT | AtFlags::STATX_DONT_SYNC;
    statx(at, name, how, StatxFlags::BASIC_STATS | StatxFlags::MNT_ID)
}

fn place(stat: &Statx) -> Place {
    (stat.stx_dev_major, stat.stx_dev_minor, stat.stx_mnt_id)
}

fn path(way: &[Level], name: &CStr) -> PathBuf {
    way.iter().map(|l| l.name.as_os_str()).filter(|n| !n.is_empty()).chain([OsStr::from_bytes(name.to_bytes())]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;
    use std::fs;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    fn all(folder: &Path) -> Room {
        room(folder, &mut |_, _| true).unwrap()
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
        assert!(room(&t.path("home/f"), &mut |_, _| true).is_err() && room(&t.path("none"), &mut |_, _| true).is_err());
    }

    #[test]
    fn closed_and_deep_ones_and_a_stop() {
        let t = Folder::new("deep");
        t.file("home/shut/x", &"x".repeat(1_000_000));
        t.file("home/open/x", "x");
        fs::set_permissions(t.path("home/shut"), fs::Permissions::from_mode(0o000)).unwrap();
        let mut deep = t.path("home/deep");
        for _ in 0..DEEPEST + 20 {
            deep.push("d");
        }
        fs::create_dir_all(&deep).unwrap();
        let root = fs::metadata("/proc/self").unwrap().uid() == 0; // Nothing is closed for root.
        let found = all(&t.path("home"));
        assert_eq!((found.closed, found.whole), (if root { 1 } else { 2 }, true));
        fs::set_permissions(t.path("home/shut"), fs::Permissions::from_mode(0o700)).unwrap();

        for n in 0..ROUND {
            t.file(&format!("home/many/{n}"), "x");
        }
        let mut asked = 0;
        let stopped = room(&t.path("home"), &mut |bytes, files| {
            asked += 1;
            assert!(bytes > 0 && files == ROUND);
            false
        });
        assert_eq!((stopped.unwrap().whole, asked), (false, 1));
    }

    #[test]
    fn other_file_systems_stay_out() {
        // The folders of the kernel are mounted in each other on every Linux.
        let apart = all(Path::new("/dev")).apart;
        assert!(apart.contains(&"shm".into()) || apart.contains(&"pts".into()), "{apart:?}");
    }

    /// Of the computer it runs on, in numbers only, with LOOK_AT=<folder>
    /// `cargo test --release -p launcher-system real_home -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_home() {
        let start = std::time::Instant::now();
        let found = all(Path::new(&std::env::var_os("LOOK_AT").unwrap()));
        println!(
            "{} files, {} MB, {} folders, {} closed, {} apart in {:?}",
            found.files,
            found.bytes / 1_000_000,
            found.folders.len(),
            found.closed,
            found.apart.len(),
            start.elapsed()
        );
    }
}
