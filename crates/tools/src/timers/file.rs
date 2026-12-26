//! The files that everything survives a restart in, and the part of a backup.
//!
//! `timers.json` is the one that drop 7 reads and writes. It throws away what it doesn't know, so there is only in it what it can keep: timers,
//! stopwatches and reminders that ring once. Everything else is in `reminders.json`, which drop 7 leaves alone.
use super::commands::line;
use super::list::{Clock, List, MOST, MOST_KEPT, Past, Saved, tidy};
use super::repeat::Repeat;
use super::text::several;
use launcher_core::saved::undo::{Keep, Swap};
use launcher_core::{complain, paths};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Of a file in a backup.
const LARGEST: u64 = 4 << 20;
pub const IN_BACKUP: &str = "reminders.json";

pub struct Files {
    timers: PathBuf,
    reminders: PathBuf,
    /// What is in both now, so that a change in one of them writes only that.
    written: Mutex<[Vec<u8>; 2]>,
}

/// What is in `reminders.json`. Entries are read one by one, so that one from a newer version doesn't cost the others.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// Rows in the log name reminders by their id, so none is used twice.
    last_id: u64,
    reminders: Vec<Value>,
    past: Vec<Value>,
}

#[derive(Serialize, Deserialize)]
struct Backup {
    reminders: Vec<Saved>,
    past: Vec<Past>,
}

impl Files {
    pub fn new(timers: PathBuf) -> Files {
        Files { reminders: timers.with_file_name("reminders.json"), timers, written: Mutex::default() }
    }

    pub fn load(&self, clock: Clock) -> List {
        let mut list = List::default();
        let kept: Kept = read(&self.reminders).unwrap_or_default();
        let old: Vec<Saved> = read(&self.timers).unwrap_or_default();
        let good = |s: &Saved| possible(s.start) && (possible(s.due) || s.repeat.is_some());
        for value in kept.past {
            match Past::deserialize(&value).ok().filter(|p| good(&p.saved)) {
                Some(past) => list.past.push(past),
                None => list.strange[1].push(value),
            }
        }
        let ids = list.past.iter().map(|p| p.saved.id).chain(old.iter().map(|s| s.id));
        list.last_id = ids.max().unwrap_or(0).max(kept.last_id).min(u64::MAX / 2);
        for value in kept.reminders {
            match Saved::deserialize(&value).ok().filter(good) {
                Some(saved) => drop(list.add(saved, clock)),
                None => list.strange[0].push(value),
            }
        }
        for mut saved in old.into_iter().filter(good).take(MOST) {
            // Drop 7 gives them new numbers each time, so one that went off may have the same.
            match list.past(saved.id).map(|p| &p.saved) {
                // It went off just before the computer was switched off.
                Some(past) if (past.due, &past.name) == (saved.due, &saved.name) => continue,
                Some(_) => saved.id = 0,
                None => {}
            }
            list.add(saved, clock);
        }
        list
    }

    /// Both files as they should be: for timers and simple reminders, and for the others.
    fn texts(&self, list: &List) -> [Option<serde_json::Result<Vec<u8>>>; 2] {
        let (old, new): (Vec<&Saved>, Vec<&Saved>) = list.pending.iter().map(|p| &p.saved).partition(|s| s.is_old());
        let reminders = new.iter().filter_map(|s| serde_json::to_value(s).ok());
        // Private ones have nothing to do on the disk once they went off.
        let past = list.past.iter().filter(|p| !p.saved.private).filter_map(|p| serde_json::to_value(p).ok());
        let kept = Kept {
            last_id: list.last_id,
            reminders: reminders.chain(list.strange[0].iter().cloned()).collect(),
            past: past.chain(list.strange[1].iter().cloned()).collect(),
        };
        let needed = !(kept.reminders.is_empty() && kept.past.is_empty()) || self.reminders.exists();
        [Some(serde_json::to_vec(&old)), needed.then(|| serde_json::to_vec(&kept))]
    }

    pub fn save(&self, list: &List) {
        let ([old, new], mut written) = (self.texts(list), launcher_core::lock(&self.written));
        // The new one first: what just went off is in both then, if the computer is switched off between the two, and not in none.
        for (file, before, text) in [(&self.reminders, 1, new), (&self.timers, 0, old)] {
            text.into_iter().for_each(|text| change(file, &mut written[before], text));
        }
    }

    /// Both or none.
    pub fn save_whole(&self, list: &List, keep: &Keep) -> Result<(), String> {
        let (texts, mut written) = (self.texts(list), launcher_core::lock(&self.written));
        let (mut swap, mut new) = (Swap::new(keep), vec![]);
        for (i, text) in texts.into_iter().enumerate() {
            let Some(text) = text.transpose().map_err(|e| e.to_string())?.filter(|text| *text != written[i]) else { continue };
            swap.file([&self.timers, &self.reminders][i].clone(), &text)?;
            new.push((i, text));
        }
        drop(swap.now()?);
        new.into_iter().for_each(|(i, text)| written[i] = text);
        Ok(())
    }
}

/// Between 1970 and the year 9999.
fn possible(ms: i64) -> bool {
    (0..253_402_214_400_000).contains(&ms)
}

/// `before`: what is in the file already.
fn change(file: &Path, before: &mut Vec<u8>, text: serde_json::Result<Vec<u8>>) {
    let result = text.map_err(std::io::Error::from).and_then(|text| {
        if *before != text {
            write(file, &text)?;
            *before = text;
        }
        Ok(())
    });
    if let Err(e) = result {
        complain(format!("The timers couldn't be saved, a restart would lose them: {}: {e}", file.display()));
    }
}

fn write(file: &Path, text: &[u8]) -> std::io::Result<()> {
    file.parent().map(paths::private).transpose()?;
    let new = file.with_extension("new");
    let mut out = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&new)?;
    out.write_all(text)?;
    out.sync_all()?;
    std::fs::rename(new, file)
}

/// None if there is none. One that can't be read is put aside, so that nothing writes over it.
fn read<T: DeserializeOwned>(file: &Path) -> Option<T> {
    let wrong = match std::fs::read(file) {
        Ok(text) => match serde_json::from_slice(&text) {
            Ok(all) => return Some(all),
            Err(e) => format!("a mistake at line {}, column {}", e.line(), e.column()),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => e.to_string(),
    };
    let aside = file.with_extension("broken");
    let _ = std::fs::rename(file, &aside);
    complain(format!("The list of timers can't be read, so it is empty now. The old one is in {}: {wrong}", aside.display()));
    None
}

// ---------- the backup ----------

/// For `backup undo`: what came, and what went.
pub const CHANGED: &str = "changed.json";

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Changed {
    pub came: Vec<Saved>,
    pub came_past: Vec<Past>,
    pub gone: Vec<Saved>,
    pub gone_past: Vec<Past>,
}

/// Do they say the same, at the same times?
pub fn same(a: &Saved, b: &Saved) -> bool {
    let rule = |s: &Saved| s.repeat.as_ref().map(Repeat::to_string);
    (a.what, &a.name, &a.by, rule(a)) == (b.what, &b.name, &b.by, rule(b)) && (a.repeat.is_some() || a.due == b.due)
}

/// Writes what the user would miss. Timers that count aren't among it, and what is private stays off every disk but this one.
pub fn back_up(list: &List, folder: &Path) -> Result<Option<String>, String> {
    let all = list.pending.iter().map(|p| &p.saved).filter(|s| s.what.is_reminder());
    let (private, open): (Vec<&Saved>, Vec<&Saved>) = all.partition(|s| s.private);
    let reminders: Vec<Saved> = open.into_iter().map(|s| Saved { rings: None, ..s.clone() }).collect();
    let past: Vec<Past> = list.past.iter().filter(|p| !p.saved.private).cloned().collect();
    if !(reminders.is_empty() && past.is_empty()) {
        let text = serde_json::to_vec_pretty(&Backup { reminders, past }).map_err(|e| e.to_string())?;
        write(&folder.join(IN_BACKUP), &text).map_err(|e| format!("the reminders couldn't be saved: {e}"))?;
    }
    Ok(match private.len() {
        0 => None,
        n => Some(format!("{} stay{} out", several(n, "private reminder"), if n == 1 { "s" } else { "" })),
    })
}

/// What a backup has that isn't here yet: reminders that still come, and past ones. Believes nothing in it.
pub fn find(list: &List, folder: &Path, now: i64) -> Result<(Vec<Saved>, Vec<Past>), String> {
    let file = folder.join(IN_BACKUP);
    let Ok(about) = std::fs::symlink_metadata(&file) else { return Ok((vec![], vec![])) };
    if !about.is_file() || about.len() > LARGEST {
        return Err("the reminders in this backup aren't an ordinary file".into());
    }
    let text = std::fs::read(&file).map_err(|e| format!("the reminders in this backup can't be read: {e}"))?;
    let wrong = |e: serde_json::Error| format!("the reminders in this backup can't be read: line {}, column {}", e.line(), e.column());
    let found: Backup = serde_json::from_slice(&text).map_err(wrong)?;
    if found.reminders.len() > MOST + MOST_KEPT || found.past.len() > MOST_KEPT {
        return Err("there are too many reminders in this backup".into());
    }
    let (mut reminders, mut past): (Vec<Saved>, Vec<Past>) = (vec![], vec![]);
    let all = found.reminders.into_iter().map(|saved| (Past { saved, done: false }, false));
    for (Past { saved, done }, over) in all.chain(found.past.into_iter().map(|p| (p, true))) {
        if !saved.what.is_reminder() || !possible(saved.start) || !(possible(saved.due) || saved.repeat.is_some()) {
            return Err("there is something in this backup that is no reminder".into());
        }
        let (name, by) = (tidy(&saved.name), saved.by.as_deref().map(tidy).filter(|by| !by.is_empty()));
        let mut saved = Saved { id: 0, name, by, private: false, rings: None, ..saved };
        match &saved.repeat {
            // From now on, not for the time since the backup.
            Some(rule) if !over => (saved.start, saved.due) = (now, rule.after(now)),
            _ => {}
        }
        // It will stand in the log, ready to be run again: so it is one of ours.
        saved.line = line(&saved);
        if !over && saved.due > now {
            if !list.pending.iter().map(|p| &p.saved).chain(&reminders).any(|s| same(s, &saved)) {
                reminders.push(saved);
            }
        } else if !list.past.iter().chain(&past).any(|p| same(&p.saved, &saved)) {
            past.push(Past { saved, done });
        }
    }
    past.sort_by_key(|p| p.saved.due);
    Ok((reminders, past))
}
