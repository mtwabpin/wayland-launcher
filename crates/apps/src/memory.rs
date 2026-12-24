//! What the launcher remembers about apps: how often each was opened, and what the user changed. One small file in the state folder.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// After this many days an opening counts half.
const HALF_LIFE: f64 = 14.0;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    /// By app id.
    used: BTreeMap<String, Used>,
    /// In the order they are shown.
    pub pinned: Vec<String>,
    pub hidden: BTreeSet<String>,
    /// The user's own names.
    pub names: BTreeMap<String, String>,
    #[serde(skip)]
    file: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Used {
    /// The count as it was at `at`.
    count: f64,
    /// Seconds since 1970.
    at: u64,
}

pub fn now() -> u64 {
    SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_secs()
}

impl Memory {
    pub fn load(file: PathBuf) -> Memory {
        let read = match fs::read(&file) {
            Ok(text) => serde_json::from_slice(&text).unwrap_or_else(|e| {
                // Keep it for a look, and so that the next save doesn't destroy it.
                let aside = file.with_extension("broken");
                eprintln!("{}: {} can't be read ({e}). Moved to {}", launcher_core::NAME, file.display(), aside.display());
                let _ = fs::rename(&file, aside);
                Memory::default()
            }),
            Err(_) => Memory::default(),
        };
        Memory { file, ..read }
    }

    /// How much an app is used: 1 for each opening, less for older ones.
    pub fn use_of(&self, id: &str, now: u64) -> f64 {
        self.used.get(id).map_or(0.0, |u| {
            let days = now.saturating_sub(u.at) as f64 / 86_400.0;
            (u.count * 0.5_f64.powf(days / HALF_LIFE)).clamp(0.0, 1e6)
        })
    }

    pub fn opened(&mut self, id: &str, now: u64) -> io::Result<()> {
        let count = self.use_of(id, now) + 1.0;
        self.used.insert(id.into(), Used { count, at: now });
        let forgotten: Vec<_> = self.used.keys().filter(|id| self.use_of(id, now) < 0.01).cloned().collect();
        self.used.retain(|id, _| !forgotten.contains(id));
        self.save()
    }

    /// All or nothing: a crash or a full disk leaves the old file.
    pub fn save(&self) -> io::Result<()> {
        let dir = self.file.parent().unwrap_or(Path::new("/"));
        fs::create_dir_all(dir)?;
        let temporary = self.file.with_extension(format!("{}.tmp", std::process::id()));
        let written = (|| {
            let mut f = fs::File::create(&temporary)?;
            f.write_all(&serde_json::to_vec_pretty(self)?)?;
            f.sync_all()?;
            fs::rename(&temporary, &self.file)
        })();
        written.inspect_err(|_| drop(fs::remove_file(&temporary)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn counts_and_forgets() {
        let t = Folder::new("memory");
        let file = t.path("new folder/apps.json");
        let mut m = Memory::load(file.clone());
        let day = 86_400;
        (0..4).for_each(|_| m.opened("old", 100 * day).unwrap());
        (0..2).for_each(|_| m.opened("new", 128 * day).unwrap());
        let m = Memory::load(file.clone());
        assert!((m.use_of("old", 128 * day) - 1.0).abs() < 1e-9 && m.use_of("new", 128 * day) > 1.9);
        assert_eq!((m.use_of("never", 1), m.use_of("new", 0)), (0.0, 2.0)); // The clock went back.
        assert_eq!(fs::read_dir(file.parent().unwrap()).unwrap().count(), 1);
        let mut m = Memory::load(file);
        m.opened("new", 1000 * day).unwrap();
        assert_eq!(m.used.len(), 1); // What was used long ago doesn't stay in the file for ever.
    }

    #[test]
    fn a_broken_file_is_kept_aside() {
        let t = Folder::new("memory-broken");
        let file = t.file("apps.json", "{\"used\": 3");
        let mut m = Memory::load(file.clone());
        assert_eq!(m.use_of("a", 1), 0.0);
        m.opened("a", 1).unwrap();
        assert_eq!(fs::read_to_string(t.path("apps.broken")).unwrap(), "{\"used\": 3");
        assert_eq!(Memory::load(file).use_of("a", 1), 1.0);
    }
}
