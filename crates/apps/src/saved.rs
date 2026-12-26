//! The apps in a backup: how much each is used, and what the user pinned, hid and renamed.
use crate::memory::{self, Memory};
use crate::{Apps, Inner};
use launcher_core::entry::clean;
use launcher_core::saved::undo::{self, Keep};
use launcher_core::{Found, lock, saved};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const FILE: &str = "apps.json";
const LARGEST: u64 = 4 << 20;
/// Of each kind. Nobody has as many apps.
const MANY: usize = 10_000;
const LONGEST: usize = 300;
/// For `backup undo`: everything as it was, and as it is after the change.
const CHANGED: &str = "changed.json";

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// How much each app is used, by its id: 1 for an opening today, less for older ones.
    used: BTreeMap<String, f64>,
    pinned: Vec<String>,
    hidden: BTreeSet<String>,
    names: BTreeMap<String, String>,
}

impl Kept {
    fn of(memory: &Memory) -> Kept {
        Kept {
            used: memory.counts(memory::now()),
            pinned: memory.pinned.clone(),
            hidden: memory.hidden.clone(),
            names: memory.names.clone(),
        }
    }
    /// How much an app is used gets less from second to second, so a little doesn't count.
    fn same(&self, other: &Kept) -> bool {
        let near = |(a, b): ((&String, &f64), (&String, &f64))| a.0 == b.0 && (a.1 - b.1).abs() < 0.01;
        (&self.pinned, &self.hidden, &self.names) == (&other.pinned, &other.hidden, &other.names)
            && self.used.len() == other.used.len()
            && self.used.iter().zip(&other.used).all(near)
    }

    /// Believes nothing.
    fn read(folder: &Path) -> Result<Kept, String> {
        let text = saved::read(&folder.join(FILE), LARGEST)?;
        let mut kept: Kept = serde_json::from_slice(&text).map_err(|e| format!("{FILE} can't be read: {}", saved::short(&e)))?;
        if [kept.used.len(), kept.pinned.len(), kept.hidden.len(), kept.names.len()].into_iter().any(|n| n > MANY) {
            return Err(format!("{FILE} has more apps than there can be"));
        }
        let plain = |text: &str| !text.trim().is_empty() && text.len() <= LONGEST && clean(text) == text;
        kept.used.retain(|id, n| plain(id) && n.is_finite() && *n > 0.);
        let mut seen = BTreeSet::new();
        kept.pinned.retain(|id| plain(id) && seen.insert(id.clone()));
        kept.hidden.retain(|id| plain(id));
        kept.names.retain(|id, name| plain(id) && plain(name));
        Ok(kept)
    }

    fn text(&self) -> String {
        let [used, pinned, hidden, names] = [self.used.len(), self.pinned.len(), self.hidden.len(), self.names.len()];
        format!("{used} that you use, {pinned} pinned, {hidden} hidden, {names} with a name of yours")
    }
    /// Which ones they are, but for those that are only used.
    fn lines(&self) -> Vec<String> {
        let names = self.names.iter().map(|(id, name)| format!("{id} is called “{name}”"));
        let hidden = self.hidden.iter().map(|id| format!("{id} is hidden"));
        names.chain(hidden).chain(self.pinned.iter().map(|id| format!("{id} is pinned"))).collect()
    }
}

impl Apps {
    pub(crate) fn save_in(&self, folder: &Path) -> Result<(), String> {
        // From the file: another launcher of this user may have written it last.
        let kept = Kept::of(&Memory::read(&self.0.state).map_err(|e| format!("{}: {e}", self.0.state.display()))?);
        saved::write(&folder.join(FILE), &serde_json::to_vec_pretty(&kept).map_err(|e| e.to_string())?)
    }

    pub(crate) fn look_in(&self, folder: &Path) -> Result<Vec<Found>, String> {
        let kept = Kept::read(folder)?;
        // One that can't be read is different from every other.
        if Memory::read(&self.0.state).is_ok_and(|here| kept.same(&Kept::of(&here))) {
            return Err(saved::SAME.into());
        }
        let (lines, more) = saved::listing(kept.lines(), 20, "\n", FILE);
        let text = [kept.text(), lines].join("\n").trim_end().to_string();
        Ok(vec![Found { id: "apps".into(), title: "Apps: what you use, pinned, hid or renamed".into(), text, more, ..Found::default() }])
    }

    pub(crate) fn restore_from(&self, folder: &Path, keep: &Keep) -> Result<String, String> {
        let kept = Kept::read(folder)?;
        let text = format!("Apps: {}", kept.text());
        self.0.replace(keep, |m| {
            m.set_counts(&kept.used, memory::now());
            (m.pinned, m.hidden, m.names) = (kept.pinned, kept.hidden, kept.names);
        })?;
        Ok(text)
    }

    /// The way back from `restore_from`, or from this.
    pub(crate) fn undo_from(&self, from: &Path, keep: &Keep) -> Result<Option<String>, String> {
        let Some([old, _]) = undo::json::<[Memory; 2]>(from, CHANGED)? else { return Ok(None) };
        // After a crash it may be the old one still. Then nothing is written, for which there may be no room.
        if Memory::read(&self.0.state).is_ok_and(|now| now == old) {
            return Ok(None);
        }
        self.0.replace(keep, |m| *m = old)?;
        Ok(Some("Apps: what you use, pinned, hid or renamed is as before".into()))
    }
}

impl Inner {
    /// Unlike `change`, nothing is different after an error.
    fn replace(&self, keep: &Keep, with: impl FnOnce(&mut Memory)) -> Result<(), String> {
        let _no_loading = lock(&self.found);
        {
            let _one_at_a_time = lock(&self.saving);
            let new = Memory::update_if(&self.state, |m| {
                let old = m.clone();
                with(m);
                keep.json(CHANGED, &[&old, &*m]).and_then(|()| keep.ready()).map_err(std::io::Error::other)
            });
            *lock(&self.memory) = new.map_err(|e| format!("{}: {e}", self.state.display()))?;
        }
        self.show();
        Ok(())
    }
}
