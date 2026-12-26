//! What the launcher remembers about apps: how often each was opened, and what the user changed. One small file in the state folder.
use crate::file;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Error, ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, SystemTime};

const DAY: u64 = 86_400;
/// After this many days an opening counts half.
const HALF_LIFE: f64 = 14.0;
/// Longer breaks between two openings count as this many days. So a clock that is wrong by years once can't wipe the counts, and a long holiday
/// doesn't either.
const LONGEST_BREAK: u64 = 7 * DAY;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    /// By app id.
    used: BTreeMap<String, Used>,
    /// Our own clock, in seconds: it goes on with the real one, but never back and never far in one step.
    clock: u64,
    /// What the real one showed when `clock` was set, in seconds since 1970.
    seen: u64,
    /// In the order they are shown.
    pub pinned: Vec<String>,
    pub hidden: BTreeSet<String>,
    /// The user's own names.
    pub names: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Used {
    /// The count as it was at `at`, by our own clock.
    count: f64,
    at: u64,
}

pub fn now() -> u64 {
    SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_secs()
}

impl Memory {
    /// Empty when there is no file yet. Anything else that goes wrong is an error, so that nobody saves over what couldn't be read.
    pub fn read(file: &Path) -> io::Result<Memory> {
        let text = match file::read(file) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Memory::default()),
            text => text?,
        };
        let mut memory: Memory = serde_json::from_str(&text).map_err(|e| Error::new(ErrorKind::InvalidData, e))?;
        if memory.clock == 0 {
            // The first version had no clock of its own.
            memory.clock = memory.used.values().map(|u| u.at).max().unwrap_or_default();
            memory.seen = memory.clock;
        }
        Ok(memory)
    }

    /// Changes the file, and gives what is in it now. A launcher in another session has the same file, so it is read again each time.
    pub fn update(file: &Path, change: impl FnOnce(&mut Memory)) -> io::Result<Memory> {
        Memory::update_if(file, |m| {
            change(m);
            Ok(())
        })
    }
    /// After an error, also one of `change`, the file is as it was.
    pub fn update_if(file: &Path, change: impl FnOnce(&mut Memory) -> io::Result<()>) -> io::Result<Memory> {
        fs::create_dir_all(file.parent().unwrap_or(Path::new("/")))?;
        let _others_wait = lock(&file.with_extension("lock"))?;
        let mut memory = match Memory::read(file) {
            Err(e) if e.kind() == ErrorKind::InvalidData => {
                let aside = file.with_extension("broken");
                fs::rename(file, &aside)?;
                launcher_core::complain(format!("{} was broken ({e}). It is {} now", file.display(), aside.display()));
                Memory::default()
            }
            read => read?,
        };
        change(&mut memory)?;
        memory.save(file)?;
        Ok(memory)
    }

    fn clock(&self, now: u64) -> u64 {
        self.clock + now.saturating_sub(self.seen).min(LONGEST_BREAK)
    }

    /// How much an app is used: 1 for each opening, less for older ones.
    pub fn use_of(&self, id: &str, now: u64) -> f64 {
        self.used.get(id).map_or(0.0, |u| {
            let days = self.clock(now).saturating_sub(u.at) as f64 / DAY as f64;
            (u.count * 0.5_f64.powf(days / HALF_LIFE)).clamp(0.0, 1e6)
        })
    }

    pub fn opened(&mut self, id: &str, now: u64) {
        let count = self.use_of(id, now) + 1.0;
        (self.clock, self.seen) = (self.clock(now), now);
        self.used.insert(id.into(), Used { count, at: self.clock });
        let forgotten: Vec<_> = self.used.keys().filter(|id| self.use_of(id, now) < 0.01).cloned().collect();
        self.used.retain(|id, _| !forgotten.contains(id));
    }

    /// How much every app is used now, for a backup.
    pub fn counts(&self, now: u64) -> BTreeMap<String, f64> {
        self.used.keys().map(|id| (id.clone(), self.use_of(id, now))).collect()
    }

    /// As if it were used that much now.
    pub fn set_counts(&mut self, counts: &BTreeMap<String, f64>, now: u64) {
        (self.clock, self.seen) = (self.clock(now), now);
        let at = self.clock;
        self.used = counts.iter().map(|(id, n)| (id.clone(), Used { count: n.clamp(0., 1e6), at })).collect();
    }

    /// All or nothing: a crash or a full disk leaves the old file.
    fn save(&self, file: &Path) -> io::Result<()> {
        let temporary = file.with_extension("tmp"); // Ours alone, because of the lock.
        let written = (|| {
            let mut f = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&temporary)?;
            f.write_all(&serde_json::to_vec_pretty(self)?)?;
            f.sync_all()?;
            fs::rename(&temporary, file)
        })();
        written.inspect_err(|_| drop(fs::remove_file(&temporary)))
    }
}

/// Until the file is closed. Whoever has it needs a few milliseconds, so waiting longer means that something is wrong.
fn lock(file: &Path) -> io::Result<File> {
    let file = OpenOptions::new().write(true).create(true).truncate(false).mode(0o600).custom_flags(libc::O_NONBLOCK).open(file)?;
    for _ in 0..200 {
        if file.try_lock().is_ok() {
            return Ok(file);
        }
        sleep(Duration::from_millis(10));
    }
    Err(Error::new(ErrorKind::TimedOut, "another launcher is using the file and doesn't let go"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    fn open(file: &Path, id: &str, now: u64) {
        Memory::update(file, |m| m.opened(id, now)).unwrap();
    }

    #[test]
    fn counts_and_forgets() {
        let t = Folder::new("memory");
        let file = t.path("new folder/apps.json");
        (0..4).for_each(|_| open(&file, "old", 100 * DAY));
        (101..=128).for_each(|day| open(&file, "daily", day * DAY));
        let m = Memory::read(&file).unwrap();
        assert!((m.use_of("old", 128 * DAY) - 1.0).abs() < 1e-9); // Two half-lives.
        assert!(m.use_of("daily", 128 * DAY) > 10.0);
        assert_eq!((m.use_of("never", 1), m.use_of("daily", 0)), (0.0, m.use_of("daily", 128 * DAY)));
        (129..=300).for_each(|day| open(&file, "daily", day * DAY));
        assert_eq!(Memory::read(&file).unwrap().used.len(), 1); // What was used long ago doesn't stay in the file for ever.
        let mut names: Vec<_> =
            fs::read_dir(file.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names, ["apps.json", "apps.lock"]);
    }

    #[test]
    fn a_wrong_clock_does_not_wipe_the_counts() {
        let now = 20_000 * DAY;
        for wrong in [now + 365 * DAY, 0, u64::MAX] {
            let mut m = Memory::default();
            (0..50).for_each(|_| m.opened("firefox", now));
            (0..30).for_each(|_| m.opened("mail", now));
            m.opened("clock", wrong);
            for at in [now, now + DAY, wrong] {
                let of = |id: &str| m.use_of(id, at);
                assert!(
                    of("firefox") > 20.0 && of("mail") > 10.0 && of("clock") <= 1.0,
                    "{wrong} {at}: {} {} {}",
                    of("firefox"),
                    of("mail"),
                    of("clock")
                );
            }
            (1..=100).for_each(|day| m.opened("other", now + day * DAY));
            assert!(m.use_of("clock", now + 100 * DAY) < 0.1);
        }
    }

    #[test]
    fn two_launchers_share_the_file() {
        let t = Folder::new("memory-shared");
        let file = t.path("apps.json");
        std::thread::scope(|s| {
            for id in 0..8 {
                let file = &file;
                s.spawn(move || (0..5).for_each(|n| drop(Memory::update(file, |m| m.pinned.push(format!("{id}-{n}"))).unwrap())));
            }
        });
        assert_eq!(Memory::read(&file).unwrap().pinned.len(), 40);
    }

    #[test]
    fn nothing_that_could_not_be_read_is_lost() {
        let t = Folder::new("memory-broken");
        let file = t.file("apps.json", "{\"used\": 3");
        assert_eq!(Memory::read(&file).unwrap_err().kind(), ErrorKind::InvalidData);
        open(&file, "a", 1);
        assert_eq!(fs::read_to_string(t.path("apps.broken")).unwrap(), "{\"used\": 3");
        assert_eq!(Memory::read(&file).unwrap().use_of("a", 1), 1.0);
        // A file that can't be read for another reason stays, and so does what is in it.
        t.file("other/apps.json", &format!("{{\"pinned\":[\"{}\"]}}", "x".repeat(file::LARGEST as usize)));
        let big = t.path("other/apps.json");
        assert!(Memory::update(&big, |m| m.pinned.clear()).is_err());
        assert!(fs::metadata(&big).unwrap().len() > file::LARGEST);
        fs::remove_file(&big).unwrap();
        t.pipe("other/apps.json");
        assert!(Memory::update(&big, |m| m.pinned.clear()).is_err() && big.exists());
    }

    #[test]
    fn reads_the_file_of_the_first_version() {
        let t = Folder::new("memory-old");
        let file = t.file(
            "apps.json",
            &format!(r#"{{"used":{{"a":{{"count":4.0,"at":{0}}},"b":{{"count":4.0,"at":{1}}}}},"pinned":["a"]}}"#, 1000 * DAY, 986 * DAY),
        );
        let m = Memory::read(&file).unwrap();
        assert_eq!((m.use_of("a", 1000 * DAY), m.use_of("b", 1000 * DAY), m.pinned.len()), (4.0, 2.0, 1));
    }
}
