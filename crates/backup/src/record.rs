//! What is known about the backups that were made here: a small file beside the launcher's own state, shared by all launchers of this user.
use launcher_core::{NAME, paths};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    /// When the last whole one was made, in milliseconds since 1970. This and the next two are for the schedule.
    pub last: i64,
    /// When one by the schedule failed, and why. Empty: the last one worked.
    pub tried: i64,
    pub problem: String,
    /// The log says so already.
    pub told: bool,
    /// The files, as they were written.
    pub made: Vec<Made>,
    /// How everything was before the last time that something was restored.
    pub before: Option<Made>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Made {
    pub folder: PathBuf,
    pub name: String,
    pub sum: String,
    pub at: i64,
    pub size: u64,
    pub log: bool,
    pub whole: bool,
}

impl Made {
    pub fn path(&self) -> PathBuf {
        self.folder.join(&self.name)
    }
}

/// More are only listed when they are in a folder that isn't used any more.
const MOST: usize = 500;

impl Record {
    /// Nothing, if it can't be read: then no old file is ever deleted.
    pub fn read(place: &Path) -> Record {
        fs::read(place.join("record.json")).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default()
    }

    /// Only while holding `Turn`.
    pub fn write(&mut self, place: &Path) -> Result<(), String> {
        self.made.sort_by_key(|m| std::cmp::Reverse(m.at));
        self.made.truncate(MOST);
        let (to, new) = (place.join("record.json"), place.join("record.json.new"));
        let save = || {
            let mut file = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&new)?;
            file.write_all(&serde_json::to_vec_pretty(self)?)?;
            file.sync_all()?;
            fs::rename(&new, &to)
        };
        save().map_err(|e: std::io::Error| format!("can't save this in {}: {e}", paths::short(&to)))
    }
}

/// Whoever makes or restores a backup is alone, also among several launchers. Until it is dropped.
pub struct Turn(#[allow(dead_code)] File);

impl Turn {
    pub fn take(place: &Path, patience: Duration, stop: &dyn Fn() -> bool) -> Result<Turn, String> {
        let open = || {
            paths::private(place)?;
            OpenOptions::new().write(true).create(true).truncate(false).mode(0o600).open(place.join("lock"))
        };
        let file = open().map_err(|e| format!("{}: {e}", paths::short(place)))?;
        let until = std::time::Instant::now() + patience;
        while file.try_lock().is_err() {
            if stop() || std::time::Instant::now() >= until {
                return Err(format!(
                    "another backup is being made or restored, perhaps by a {NAME} in another session. Try again in a moment"
                ));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(Turn(file))
    }
}
