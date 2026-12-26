//! `backup undo`. Each part of the launcher writes down what it takes to go back before it changes something, exactly and with nothing left out
//! (`launcher_core::saved::undo`). Here is where that lies, how long, and what happens when the launcher is killed in the middle.
//!
//! `undo/now` belongs to the last restore, or the last undo: there is only one. `undo/new` is there while something changes. When all of that is on
//! the disk it is called `undo/done`, and with that one step it counts: then the older one goes, and it becomes `undo/now`. Whoever finds `undo/new`
//! without anybody who works on it takes back what was done by half. `undo/kept` has the folders that can't be copied. They stay there, whichever of
//! these needs them.
//!
//! What is in here is often the only copy of something. So nothing is deleted while one of these three refers to it. What nobody needs any more moves
//! to `undo/gone`, and only `tidy` deletes, at the end of everything. A part that an undo couldn't bring back is kept as “notes.again”, and `backup
//! undo` does that first.
use crate::make::{label, now, plain};
use crate::record::{care, note, noted};
use crate::{DAY, NOTHING};
use launcher_core::Engine;
use launcher_core::saved::undo::{self, Keep, inside, is_missing, is_ready, json, private, put, sweep, sync, write};
use launcher_core::{entry::clean, paths};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub const FOLDER: &str = "undo";
const NOW: &str = "now";
const NEW: &str = "new";
const DONE: &str = "done";
const KEPT: &str = "kept";
const GONE: &str = "gone";
/// The command, as `Last::what` has it.
pub const UNDO: &str = "backup undo";
/// `left-2026-12-26-094103`: what could never be taken back. Nobody deletes that but the user.
const LEFT: &str = "left-";
/// Behind the name of a part that the last undo couldn't bring back.
const AGAIN: &str = ".again";
/// No part has a name like these two.
const ABOUT: &str = ".about.json";
/// What was done, one line for each part.
const SAID: &str = ".said.json";
/// Another launcher was faster than the user in this one.
pub const OTHER: &str =
    "something else was restored or taken back in the meantime, so nothing was changed. The page shows what there is now";
/// So long there is a way back.
pub const STAYS: i64 = 7 * DAY;

/// What can be taken back.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Last {
    pub at: i64,
    /// The command: "backup restore ~/Backups/x.tar.gz", or "backup undo".
    pub what: String,
    /// It was in the future, so it has another date now.
    pub moved: bool,
    #[serde(skip)]
    pub said: Vec<String>,
    /// Parts that the last undo couldn't bring back. They are first.
    #[serde(skip)]
    pub again: Vec<String>,
}

/// What came of it, for the log.
#[derive(Debug, Default, PartialEq)]
pub struct Done {
    pub good: Vec<String>,
    pub bad: Vec<String>,
    /// There is something to take back.
    pub undo: bool,
    /// Parts that `backup undo` tries again.
    pub again: Vec<String>,
}

fn at(place: &Path, name: &str) -> PathBuf {
    place.join(FOLDER).join(name)
}

/// None: nothing was restored, or that is too long ago.
pub fn last(place: &Path) -> Option<Last> {
    let folder = at(place, NOW);
    let last: Last = json(&folder, ABOUT).ok()??;
    let said = json(&folder, SAID).ok().flatten().unwrap_or_default();
    // Far in the future: a clock is or was wrong, and that is no reason to lose it.
    (now() < last.at.saturating_add(STAYS)).then(|| Last { said, again: waiting(&parts(&folder)), ..last })
}

/// Is the time over? A clock can be wrong, and then this would be the end of the only copy. So this start only notes it (in `care`), and the next one
/// believes it. What can't be read says it with its own age: perhaps it can be read again later.
fn is_over(place: &Path, name: &str, start: u64) -> bool {
    let folder = at(place, name);
    let made = || Some(folder.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64);
    let about = json::<Last>(&folder, ABOUT).ok().flatten().map(|last| last.at).filter(|at| *at > 0);
    let Some(since) = about.or_else(made) else { return false };
    let (over, noted) = (now() >= since.saturating_add(STAYS), noted(place));
    match noted.strip_prefix(&format!("{since} ")) {
        Some(by) if over => return by != start.to_string(),
        None if !over => return false,
        _ => {}
    }
    note(place, &if over { format!("{since} {start}") } else { String::new() }).unwrap_or_else(|e| launcher_core::complain(e.to_string()));
    false
}

/// A clock was wrong then, or is wrong now. Nobody knows when it was, so from now on it stays as long as any other. This is done only once.
fn right_date(place: &Path, name: &str) -> Result<(), String> {
    let folder = at(place, name);
    let Some(last) = json::<Last>(&folder, ABOUT).ok().flatten().filter(|last| last.at > now() && !last.moved) else { return Ok(()) };
    let new = folder.join(format!(".about-{}", undo::number()));
    write(&new, &serde_json::to_vec(&Last { at: now(), moved: true, ..last }).map_err(|e| e.to_string())?)?;
    fs::rename(&new, folder.join(ABOUT)).map_err(|e| format!("{}: {e}", paths::short(&folder)))?;
    sync(&folder)
}

fn sentences(all: &[String]) -> String {
    all.iter().map(|text| launcher_core::sentence(text)).collect::<Vec<_>>().join(". ")
}

/// The way back of one part.
struct Way {
    folder: PathBuf,
    /// The last undo couldn't do that.
    again: bool,
}

/// The parts in one of the three folders.
fn parts(folder: &Path) -> BTreeMap<String, Way> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten().filter(|e| e.path().is_dir());
    let part = |e: fs::DirEntry| {
        let name = e.file_name().to_string_lossy().into_owned();
        let id = name.strip_suffix(AGAIN);
        (id.unwrap_or(&name).to_string(), Way { folder: e.path(), again: id.is_some() })
    };
    entries.map(part).filter(|p| plain(&p.0)).collect()
}
/// As the user knows them.
fn waiting(parts: &BTreeMap<String, Way>) -> Vec<String> {
    parts.iter().filter(|(_, way)| way.again && is_ready(&way.folder)).map(|(id, _)| label(id)).collect()
}

/// Something that changes these parts, with a way back that takes the place of the older one. `work` returns None for a part where nothing was
/// different. Only while holding `Turn`, and after `settle`.
pub fn change<'a>(
    engine: &Engine,
    place: &Path,
    what: &str,
    ids: impl Iterator<Item = &'a String>,
    work: impl FnOnce(&BTreeMap<String, Keep>) -> Vec<(String, Result<Option<String>, String>)>,
) -> Result<Done, String> {
    let done = changed(engine, place, what, ids, work);
    tidy(place);
    done
}

fn changed<'a>(
    engine: &Engine,
    place: &Path,
    what: &str,
    ids: impl Iterator<Item = &'a String>,
    work: impl FnOnce(&BTreeMap<String, Keep>) -> Vec<(String, Result<Option<String>, String>)>,
) -> Result<Done, String> {
    let new = at(place, NEW);
    let begin = || {
        care(place).map_err(|e| e.to_string())?;
        // Also those that are needed only at the end, when there may be no more room.
        [KEPT, GONE].iter().try_for_each(|name| private(&at(place, name)))?;
        let keep = Keep::new(new.clone())?.storing(at(place, KEPT), left(place));
        keep.json(ABOUT, &Last { at: now(), what: what.into(), ..Last::default() })?;
        let keeps = ids.map(|id| Ok((id.clone(), keep.part(id)?))).collect::<Result<BTreeMap<_, _>, String>>()?;
        [&new, &place.join(FOLDER), place].into_iter().try_for_each(sync)?;
        Ok(keeps)
    };
    let keeps = begin().map_err(|e: String| {
        let _ = retire(place, &new);
        format!("nothing was changed, because how it is now can't be written down: {e}")
    })?;
    let mut results = work(&keeps);
    // An older launcher can lack a part that a newer one had.
    let silent = keeps.keys().filter(|id| !results.iter().any(|(there, _)| there == *id)).cloned().collect::<Vec<_>>();
    results.extend(silent.into_iter().map(|id| (id, Err("this launcher doesn't know it".into()))));

    let (mut done, mut stuck) = (Done::default(), vec![]);
    for (id, result) in results {
        match result {
            Ok(text) => {
                done.undo |= text.is_some();
                done.good.extend(text);
            }
            // It should have taken back what it did. Look whether that is so: the user has to know.
            Err(why) => match back(engine, place, Some(&id)) {
                Ok(_) if what == UNDO => {
                    done.bad.push(format!("“{0}” stays as it was: {why}. “{UNDO}” tries that again", label(&id)));
                    done.again.push(label(&id));
                }
                Ok(_) => done.bad.push(format!("“{}” stays as it was: {why}", label(&id))),
                Err(worse) => stuck.push(format!("“{}”: {why}. {worse}", label(&id))),
            },
        }
    }
    done.again.sort();
    if !stuck.is_empty() {
        return Err(give_up(engine, place, &stuck.join(". ")));
    }
    if !done.undo {
        retire(place, &new)?; // Whatever was there before can still be taken back.
        return Ok(done);
    }
    if what != UNDO {
        let (older, newer) = (parts(&at(place, NOW)), parts(&new));
        done.again = waiting(&older.into_iter().filter(|(id, _)| !newer.contains_key(id)).collect());
        let still = |name: &String| format!("“{name}”, which the last undo couldn't bring back, still waits for “{UNDO}”");
        done.good.extend(done.again.iter().map(still));
    }
    // Only for the page.
    if let Err(e) = write(&new.join(SAID), &serde_json::to_vec(&done.good).unwrap_or_default()) {
        launcher_core::complain(e);
    }
    commit(place).map_err(|e| give_up(engine, place, &e))?;
    // Everything is done. What fails now is tried again with the next use, before anything else.
    if let Err(e) = finish(place) {
        launcher_core::complain(e);
    }
    Ok(done)
}

/// Now it counts. Each part has written its files to the disk, and here are the names in the launcher's own folder, where several of them have one.
fn commit(place: &Path) -> Result<(), String> {
    let [new, finished] = [NEW, DONE].map(|name| at(place, name));
    place.parent().map_or(Ok(()), sync)?;
    sync(&new)?;
    put(&new, &finished).map_err(|e| format!("{}: {e}", paths::short(&finished)))?;
    // If nobody knows whether that is on the disk, it isn't done.
    sync(&place.join(FOLDER)).inspect_err(|_| drop(put(&finished, &new)))
}

/// It can't be finished, so nothing of it stays. What can't be taken back now remains in `undo/new`, for `settle`.
fn give_up(engine: &Engine, place: &Path, why: &str) -> String {
    let new = at(place, NEW);
    let taken = if is_missing(&new) {
        Err("the disk doesn't answer".into())
    } else {
        back(engine, place, None).and_then(|_| retire(place, &new)).map(drop)
    };
    let now = taken.map_or_else(
        |worse| format!("It isn't as it was before: {worse}. That is tried again by itself, and with every use of “backup”"),
        |()| "Everything is as it was before".into(),
    );
    format!("this can't be finished: {why}. {now}")
}

/// The older one goes, and the new one takes its place, with what is still needed of the older one. This can be cut off and done again at any time.
fn finish(place: &Path) -> Result<(), String> {
    let [old, finished] = [NOW, DONE].map(|name| at(place, name));
    let (older, newer) = (parts(&old), parts(&finished));
    let about = json::<Last>(&finished, ABOUT).ok().flatten();
    let restored = about.is_some_and(|last| last.what != UNDO);
    let some = older.values().any(|way| way.again);
    // What has no newer way back wasn't changed.
    for (id, way) in older.iter().filter(|(id, way)| !newer.contains_key(*id) && is_ready(&way.folder)) {
        let again = match restored {
            // The next undo is for the restore, and brings that back as well.
            true if way.again => false,
            // The way back from the restore before that, which the user has given up with this one.
            true => continue,
            // An undo tried either only those, or all.
            false => way.again || !some,
        };
        let to = finished.join(format!("{id}{}", if again { AGAIN } else { "" }));
        put(&way.folder, &to).map_err(|e| format!("{}: {e}", paths::short(&to)))?;
    }
    if !is_missing(&old) {
        [&finished, &old].into_iter().try_for_each(|f| sync(f))?;
        retire(place, &old)?;
    }
    put(&finished, &old).map_err(|e| format!("{}: {e}", paths::short(&finished)))?;
    sync(&place.join(FOLDER))
}

/// Nobody goes back with this any more: a whole record, a part, or something in one. It is deleted later. Returns where it is until then.
fn retire(place: &Path, what: &Path) -> Result<PathBuf, String> {
    let gone = at(place, GONE);
    private(&gone)?;
    let to = gone.join(undo::number().to_string());
    put(what, &to).map_err(|e| format!("{}: {e}", paths::short(what)))?;
    [what.parent(), Some(&gone), gone.parent()].into_iter().flatten().try_for_each(sync)?;
    Ok(to)
}

/// What nobody needs any more is deleted. If that doesn't work it costs only room, and the next use tries it again. Only while holding `Turn`.
fn tidy(place: &Path) {
    let folder = place.join(FOLDER);
    if is_missing(&folder) {
        return;
    }
    let records: Vec<PathBuf> = [NOW, NEW, DONE].map(|name| at(place, name)).into_iter().filter(|p| !is_missing(p)).collect();
    let all = sync(&folder).and_then(|()| inside(&at(place, GONE))).and_then(|gone| sweep(&records, &gone, Some(&at(place, KEPT))));
    if let Err(e) = all {
        launcher_core::complain(format!("what “{UNDO}” doesn't need any more is still there: {e}"));
    }
    without_empty(place);
}

/// Take back what the parts in `undo/new` have done by half, or not at all: all of them, or only this one. Returns what was different. A part that is
/// as it was is out of this: what the user changes from then on is theirs, also when another part is tried again.
fn back(engine: &Engine, place: &Path, only: Option<&str>) -> Result<Vec<String>, String> {
    let new = at(place, NEW);
    let mut all = parts(&new);
    all.retain(|id, _| only.is_none_or(|only| only == id));
    // Without that mark nothing has changed yet.
    let ready = |id: &str| all.get(id).map(|way| way.folder.clone()).filter(|folder| is_ready(folder));
    let nothing = |folder: PathBuf| (folder.clone(), Keep::nothing(&folder).storing(at(place, KEPT), left(place)));
    let mut results = engine.undo(|id| ready(id).map(nothing));
    let silent = all.keys().filter(|id| !results.iter().any(|(there, _)| there == *id)).cloned().collect::<Vec<_>>();
    let nobody = |id: String| if ready(&id).is_some() { (id, Err("this launcher doesn't know it".into())) } else { (id, Ok(None)) };
    results.extend(silent.into_iter().map(nobody));

    let (mut different, mut failed) = (vec![], vec![]);
    for (id, result) in results {
        // What was taken back is on the disk before this is given up.
        let written = result.and_then(|text| place.parent().map_or(Ok(()), sync).map(|()| text));
        match written.and_then(|text| retire(place, &all[&id].folder).map(|_| text)) {
            Ok(text) => different.extend(text),
            Err(e) => failed.push(format!("“{}”: {e}", label(&id))),
        }
    }
    if failed.is_empty() { Ok(different) } else { Err(failed.join(". ")) }
}

/// The last restore or undo is taken back, if it is still the one that the user has `seen`. Only while holding `Turn`, and after `settle`.
pub fn undo(engine: &Engine, place: &Path, seen: &Last) -> Result<Done, String> {
    if last(place).ok_or(NOTHING)? != *seen {
        return Err(OTHER.into());
    }
    let mut there = parts(&at(place, NOW));
    there.retain(|_, way| is_ready(&way.folder));
    // What the last undo couldn't do, without the others: they are as the user wanted them, and would go forth again.
    if there.values().any(|way| way.again) {
        there.retain(|_, way| way.again);
    }
    change(engine, place, UNDO, there.keys(), |keeps| engine.undo(|id| Some((there.get(id)?.folder.clone(), keeps.get(id)?.clone()))))
}

/// For what could never be taken back.
fn left(place: &Path) -> PathBuf {
    place.join(format!("{LEFT}{}", crate::make::time(now(), "%Y-%m-%d-%H%M%S")))
}

/// It couldn't be taken back in all this time. Something may be there only by half, and the rest of it nowhere but in here, so this isn't deleted.
/// Folders that can't be moved to here stay where they are. Returns where all of it is.
fn leave(place: &Path) -> Result<String, String> {
    let to = left(place);
    // The whole folder: what is missing in one of the records can be in the other, and `kept` belongs to all.
    put(&place.join(FOLDER), &to).map_err(|e| format!("{}: {e}", paths::short(&to)))?;
    sync(place)?;
    let beside = [NOW, NEW, DONE].iter().map(|name| undo::elsewhere(&to.join(name))).collect::<Result<Vec<_>, _>>()?;
    let all: Vec<PathBuf> = [to].into_iter().chain(beside.into_iter().flatten().collect::<BTreeSet<_>>()).collect();
    let shown: Vec<String> = all.iter().take(5).map(|p| paths::short(p)).collect();
    Ok(shown.join(", ") + if all.len() > 5 { " and more beside that" } else { "" })
}

/// Is there something that can't wait until the user does something else? This is one look at the disk.
pub fn is_cut_off(place: &Path) -> bool {
    fs::read_dir(place.join(FOLDER)).is_ok_and(|all| all.flatten().any(|e| e.file_name() != NOW && e.file_name() != KEPT))
}

/// Finish or take back what a launcher that was killed has left, and delete what is too old. Only while holding `Turn`. The text is for the user.
/// `start`: another number for each start of a launcher.
pub fn settle(engine: &Engine, place: &Path, start: u64) -> Result<Option<String>, String> {
    let done = settled(engine, place, start);
    tidy(place);
    done
}

fn settled(engine: &Engine, place: &Path, start: u64) -> Result<Option<String>, String> {
    let [old, new, finished] = [NOW, NEW, DONE].map(|name| at(place, name));
    let mut say = None;
    if !is_missing(&finished) {
        finish(place)?;
    }
    if !is_missing(&new) {
        right_date(place, NEW).unwrap_or_else(|e| launcher_core::complain(e));
        let about = json::<Last>(&new, ABOUT).ok().flatten().unwrap_or_default();
        let what = if about.what.is_empty() { "A restore".into() } else { format!("“{}”", clean(&about.what)) };
        match back(engine, place, None) {
            Ok(different) if different.is_empty() => {}
            Ok(different) => say = Some(format!("{what} was cut off in the middle, so it was taken back. {}", sentences(&different))),
            // It is tried again as long as everything else here is kept. After that a backup has to be possible again.
            Err(e) if !is_over(place, NEW, start) => return Err(format!("{what} was cut off in the middle, and can't be taken back: {e}")),
            Err(e) => {
                return Ok(Some(format!(
                    "{what} was cut off in the middle, and couldn't be taken back for 7 days: {e}. So it stays as it is. What was there before is kept \
                     here: {}. Keys of plugins can be in it. Nobody deletes that but you",
                    leave(place)?
                )));
            }
        }
        retire(place, &new)?;
    }
    if !is_missing(&old) {
        right_date(place, NOW).unwrap_or_else(|e| launcher_core::complain(e));
        if is_over(place, NOW, start) {
            retire(place, &old)?;
        }
    }
    Ok(say)
}

/// The user has deleted this for good: a file or a folder of a part. It is out of all records first, also of those that somebody works on, and then it
/// goes at once.
pub fn forget(place: &Path, part: &str, what: &str) {
    let names = [what.to_string(), format!("{what}-journal")];
    let left =
        inside(place).unwrap_or_default().into_iter().filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(LEFT)));
    let mut gone = vec![];
    for around in left.chain([place.join(FOLDER)]) {
        let records = [NOW, NEW, DONE]
            .into_iter()
            .flat_map(|which| [part.to_string(), format!("{part}{AGAIN}")].map(|id| around.join(which).join(id)));
        for path in records.flat_map(|folder| names.each_ref().map(|name| folder.join(name))).filter(|p| !is_missing(p)) {
            let one = home(place, &around, &path).and_then(|()| retire(place, &path));
            one.map(|to| gone.push(to)).unwrap_or_else(|e| still_there(&e));
        }
    }
    if !gone.is_empty() {
        sweep(&[], &gone, None).unwrap_or_else(|e| still_there(&e));
        // Another launcher may be about to use them, and makes them again then.
        without_empty(place);
    }
}
fn without_empty(place: &Path) {
    for folder in [at(place, GONE), at(place, KEPT), place.join(FOLDER)] {
        if inside(&folder).is_ok_and(|all| all.is_empty()) {
            let _ = fs::remove_dir(folder); // It fails if there is something in it by now.
        }
    }
}
fn still_there(e: &str) {
    launcher_core::complain(format!("the copy for “{UNDO}” still has something that was deleted: {e}"));
}
/// The folders that belong to something in `left-…` go back to where its list says that they are.
fn home(place: &Path, around: &Path, what: &Path) -> Result<(), String> {
    if around == place.join(FOLDER) || !what.is_dir() {
        return Ok(());
    }
    for name in undo::beside(what)?.iter().filter(|p| p.parent() == Some(&at(place, KEPT))).filter_map(|p| p.file_name()) {
        let from = around.join(KEPT).join(name);
        if !is_missing(&from) {
            private(&at(place, KEPT))?;
            put(&from, &at(place, KEPT).join(name)).map_err(|e| format!("{}: {e}", paths::short(&from)))?;
        }
    }
    Ok(())
}
