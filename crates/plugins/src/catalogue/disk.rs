//! The files of a plugin in the launcher's folder. A plugin arrives there as a whole or not at all: its files are written beside the
//! others, in `.new`, and one rename puts the folder in its place. An update exchanges the two folders and keeps the old one in `.before`.
//! What a launcher was about to do lies beside its new files, so that the next one can end or undo it if the first one ended in the middle.
use super::list::{FILE, FILES, Files, TOTAL};
use crate::files::stamp_at;
use rustix::fs::{CWD, RenameFlags, renameat_with};
use rustix::io::Errno;
use std::cell::Cell;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Names with a dot can't be the id of a plugin.
const NEW: &str = ".new";
const BEFORE: &str = ".before";
/// Endings beside a draft: what shall become of it, and the old version for the moment that `by_hand` needs.
const NOTE: &str = "note";
const OLD: &str = "old";

fn fail(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", launcher_core::paths::short(path))
}

/// What is in the folder of a plugin now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tree {
    pub files: Files,
    /// What no plugin from the list has, and the user must have put there: pictures, links, hidden files, large ones.
    pub others: Vec<String>,
}

pub fn read(folder: &Path) -> Result<Tree, String> {
    let (mut tree, mut open, mut total) = (Tree::default(), vec![(PathBuf::new(), 0)], 0);
    let mut seen = 0;
    while let Some((below, depth)) = open.pop() {
        let at = folder.join(&below);
        for e in std::fs::read_dir(&at).map_err(fail(&at))? {
            let e = e.map_err(fail(&at))?;
            seen += 1;
            if seen > FILES * 4 {
                return Err(format!("{} holds too many files", launcher_core::paths::short(folder)));
            }
            let (name, kind) = (below.join(e.file_name()), e.file_type().map_err(fail(&at))?);
            let hidden = e.file_name().as_encoded_bytes().starts_with(b".");
            if kind.is_dir() && !hidden && depth < 2 {
                open.push((name, depth + 1));
                continue;
            }
            let text = if kind.is_file() && !hidden { text(&folder.join(&name)) } else { None };
            match (name.to_str(), text) {
                (Some(path), Some(text)) if total + text.len() <= TOTAL => {
                    total += text.len();
                    tree.files.insert(path.into(), text);
                }
                _ => tree.others.push(name.to_string_lossy().into_owned()),
            }
        }
    }
    tree.others.sort();
    Ok(tree)
}

/// None: no ordinary file, too large, or no text.
fn text(path: &Path) -> Option<String> {
    let file = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path).ok()?;
    let mut data = vec![];
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    file.take(FILE as u64 + 1).read_to_end(&mut data).ok()?;
    String::from_utf8(data).ok().filter(|t| t.len() <= FILE)
}

/// A folder with the files of a plugin that isn't one yet. Deleted when it is dropped before it got its place.
pub struct Draft<'a> {
    pub folder: PathBuf,
    plugins: PathBuf,
    /// Locked as long as this lives, so that nobody takes the draft for one that a dead launcher left.
    note: File,
    /// The folder is the old version now, with whatever the user did to it, or somebody still needs the note. Nobody deletes that by accident.
    swapped: Cell<bool>,
    /// What was checked and shown.
    files: &'a Files,
}

impl Drop for Draft<'_> {
    fn drop(&mut self) {
        if !self.swapped.get() {
            clear(&self.folder);
        }
    }
}

impl<'a> Draft<'a> {
    /// `plugins`: the folder with all plugins.
    pub fn write(plugins: &Path, files: &'a Files) -> Result<Draft<'a>, String> {
        let all = plugins.join(NEW);
        launcher_core::paths::private(&all).map_err(fail(&all))?;
        let (folder, note) = begin(&all)?;
        let draft = Draft { folder, plugins: plugins.into(), note, swapped: Cell::new(false), files };
        for (path, text) in files {
            draft.file(Path::new(path), text)?;
        }
        // On the disk before the rename is, or a power cut could leave a plugin of empty files.
        for folder in files.keys().filter_map(|p| Path::new(p).parent()).chain([Path::new("")]) {
            sync(&draft.folder.join(folder))?;
        }
        Ok(draft)
    }

    fn file(&self, path: &Path, text: &str) -> Result<(), String> {
        // The list was checked, but what is written here is worth a second look.
        let fine = |c: Component| matches!(c, Component::Normal(n) if !n.as_encoded_bytes().starts_with(b"."));
        if path.as_os_str().is_empty() || !path.components().all(fine) {
            return Err(format!("a plugin can't have a file “{}”", launcher_core::entry::clean(&path.to_string_lossy())));
        }
        let whole = self.folder.join(path);
        std::fs::create_dir_all(whole.parent().unwrap_or(&self.folder)).map_err(fail(&whole))?;
        let mut file = OpenOptions::new().write(true).create_new(true).open(&whole).map_err(fail(&whole))?;
        file.write_all(text.as_bytes()).and_then(|()| file.sync_all()).map_err(fail(&whole))
    }

    /// What shall become of it, for whoever finds it without its launcher. On the disk before anything is renamed.
    pub fn note(&self, text: &str) -> Result<(), String> {
        let path = self.folder.with_extension(NOTE);
        (&self.note).write_all(text.as_bytes()).and_then(|()| self.note.sync_all()).map_err(fail(&path))?;
        sync(&self.plugins.join(NEW))
    }

    /// Is it still what was written? Asked right before the rename, because other programs of the user can write here too.
    pub fn check(&self) -> Result<(), String> {
        let now = read(&self.folder)?;
        if now.others.is_empty() && now.files == *self.files { Ok(()) } else { Err("somebody else changed the new files".into()) }
    }

    /// The files have their place, but the launcher couldn't save that. The note stays for its next start.
    pub fn leave(self) {
        self.swapped.set(true);
    }

    /// Its place among the plugins, if that is free. False: something is there already, perhaps from a launcher in another session.
    pub fn install(&self, id: &str) -> Result<bool, String> {
        self.check()?;
        let to = self.plugins.join(id);
        match renameat_with(CWD, &self.folder, CWD, &to, RenameFlags::NOREPLACE) {
            Err(Errno::EXIST) => return Ok(false),
            // A file system that can't promise that. Without the flag only an empty folder would be replaced.
            Err(Errno::INVAL | Errno::NOSYS) if to.symlink_metadata().is_err() => std::fs::rename(&self.folder, &to).map_err(fail(&to))?,
            result => result.map_err(|e| fail(&to)(e.into()))?,
        }
        let _ = sync(&self.plugins); // It is there, so it isn't an error any more.
        Ok(true)
    }

    /// Exchange it with the plugin that is there, after a `check`. Doing it twice changes nothing.
    pub fn exchange(&self, id: &str) -> Result<(), String> {
        exchange(&self.plugins, &self.folder, id)?;
        self.swapped.set(!self.swapped.get());
        Ok(())
    }
    pub fn swapped(&self) -> bool {
        self.swapped.get()
    }

    /// After `exchange` this is the version before. It stays, until the next update.
    pub fn keep(&self, id: &str) -> Result<(), String> {
        keep(&self.plugins, &self.folder, id)
    }
    /// All is done, and nobody has to look at it again. Only after `keep`.
    pub fn done(self) {
        self.swapped.set(false);
    }
}

/// A new name for a draft, and its note.
fn begin(all: &Path) -> Result<(PathBuf, File), String> {
    static LAST: AtomicU64 = AtomicU64::new(0);
    for _ in 0..100 {
        let folder = all.join(format!("{}-{}", std::process::id(), LAST.fetch_add(1, Ordering::Relaxed)));
        let path = folder.with_extension(NOTE);
        let note = match OpenOptions::new().write(true).create_new(true).open(&path) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            note => note.map_err(fail(&path))?,
        };
        note.lock().map_err(fail(&path))?;
        // Between these two lines another launcher may have taken it for an old one, and deleted it.
        if !same(&note, &path) {
            continue;
        }
        match std::fs::create_dir(&folder) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => drop(std::fs::remove_file(&path)),
            made => return made.map(|()| (folder.clone(), note)).map_err(fail(&folder)),
        }
    }
    Err(format!("{} is full of old files", launcher_core::paths::short(all)))
}
fn same(file: &File, path: &Path) -> bool {
    let number = |m: std::io::Result<std::fs::Metadata>| m.ok().map(|m| (m.dev(), m.ino()));
    let here = number(file.metadata());
    here.is_some() && here == number(path.symlink_metadata())
}
/// The note goes last: without it nobody would look at the folder again.
fn clear(draft: &Path) {
    let _ = std::fs::remove_dir_all(draft);
    let _ = std::fs::remove_file(draft.with_extension(NOTE));
}

fn exchange(plugins: &Path, folder: &Path, id: &str) -> Result<(), String> {
    let to = plugins.join(id);
    match renameat_with(CWD, folder, CWD, &to, RenameFlags::EXCHANGE) {
        Err(Errno::INVAL | Errno::NOSYS) => by_hand(folder, &to)?,
        result => result.map_err(|e| fail(&to)(e.into()))?,
    }
    // What isn't on the disk yet after a power cut is put right by the note, whichever of the two is there then.
    let _ = sync(plugins);
    Ok(())
}
/// For a file system that can't exchange two folders. For a moment there is no plugin.
fn by_hand(folder: &Path, to: &Path) -> Result<(), String> {
    let aside = folder.with_extension(OLD);
    std::fs::rename(to, &aside).map_err(fail(to))?;
    let done = std::fs::rename(folder, to);
    // Either the old one becomes the draft, or it goes back.
    std::fs::rename(&aside, if done.is_ok() { folder } else { to }).map_err(fail(&aside))?;
    done.map_err(fail(to))
}
fn keep(plugins: &Path, folder: &Path, id: &str) -> Result<(), String> {
    let to = before(plugins, id);
    launcher_core::paths::private(&plugins.join(BEFORE)).map_err(fail(&to))?;
    forget(plugins, id)?;
    std::fs::rename(folder, &to).map_err(fail(&to))
}

/// A draft whose launcher ended before it was done. Locked too, so that only one launcher cares for it.
pub struct Left {
    folder: PathBuf,
    plugins: PathBuf,
    note: File,
}

/// What came of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fate {
    /// The new version is there and stays.
    New,
    /// The old one is there again, or there never was one.
    Old,
    /// Somebody has put something else there since then.
    Other,
}

pub fn left(plugins: &Path) -> Vec<Left> {
    let notes = std::fs::read_dir(plugins.join(NEW)).into_iter().flatten().flatten().map(|e| e.path());
    // Only names that `begin` makes: “...note” would lead to the folder with all plugins.
    let ours = |p: &Path| {
        let number = |c: &u8| c.is_ascii_digit() || *c == b'-';
        p.extension().is_some_and(|e| e == NOTE) && p.file_stem().is_some_and(|s| s.as_encoded_bytes().iter().all(number))
    };
    let one = |path: PathBuf| {
        let note = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(&path).ok()?;
        let file = note.metadata().is_ok_and(|m| m.is_file());
        (file && note.try_lock().is_ok() && same(&note, &path)).then(|| Left {
            folder: path.with_extension(""),
            plugins: plugins.into(),
            note,
        })
    };
    // More than a few are no accident, and the start of the launcher must not wait for them.
    notes.filter(|p| ours(p)).take(20).filter_map(one).collect()
}

impl Left {
    /// Empty or cut off: nothing had been renamed yet.
    pub fn note(&self) -> String {
        let mut text = vec![];
        let _ = (&self.note).take(1000).read_to_end(&mut text);
        String::from_utf8(text).unwrap_or_default()
    }
    /// Only while nobody else can decide anything about the plugin. `from`, `to`: the stamps of the old folder, if there was one, and of
    /// the new one. `decided`: the launcher knows the new one already.
    pub fn settle(&self, id: &str, from: &str, to: &str, decided: bool) -> Result<Fate, String> {
        let (place, aside) = (self.plugins.join(id), self.folder.with_extension(OLD));
        let free = |path: &Path| path.symlink_metadata().is_err();
        if is(&aside, from) {
            let back = if free(&place) { &place } else { &self.folder };
            if !free(back) {
                return Err(format!("{} is in the way", launcher_core::paths::short(back)));
            }
            std::fs::rename(&aside, back).map_err(fail(back))?;
        }
        match (is(&place, to), is(&self.folder, from)) {
            (true, _) if decided => Ok(Fate::New),
            (true, true) => exchange(&self.plugins, &self.folder, id).map(|()| Fate::Old),
            (false, true) => Ok(Fate::Other),
            (_, false) => Ok(Fate::Old),
        }
    }
    /// The old version isn't lost, whatever happened. It may have been kept already.
    pub fn keep(&self, id: &str, from: &str) -> Result<(), String> {
        if is(&self.folder, from) { keep(&self.plugins, &self.folder, id) } else { Ok(()) }
    }
    pub fn delete(self) {
        clear(&self.folder);
    }
    /// Nobody knows what this is. It stays, but nobody looks at it again.
    pub fn ignore(self) {
        let _ = std::fs::remove_file(self.folder.with_extension(NOTE));
    }
}

fn is(folder: &Path, stamp: &str) -> bool {
    !stamp.is_empty() && !folder.is_symlink() && stamp_at(folder) == stamp
}

/// Where the version before the last update lies.
pub fn before(plugins: &Path, id: &str) -> PathBuf {
    plugins.join(BEFORE).join(id)
}
pub fn forget(plugins: &Path, id: &str) -> Result<(), String> {
    if !crate::manifest::is_word(id) {
        return Ok(()); // The user typed it, and it could be a path.
    }
    let old = before(plugins, id);
    match std::fs::remove_dir_all(&old) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(fail(&old)(e)),
        _ => Ok(()),
    }
}

fn sync(folder: &Path) -> Result<(), String> {
    File::open(folder).and_then(|f| f.sync_all()).map_err(fail(folder))
}

/// Delete the folder of a plugin. It goes out of the way as a whole first: a launcher that ends in the middle would leave half a plugin, which
/// looks like one. The next start finds the empty note, and deletes the rest.
pub fn remove(plugins: &Path, folder: &Path) -> Result<(), String> {
    let all = plugins.join(NEW);
    if let Ok((aside, _note)) = launcher_core::paths::private(&all).map_err(fail(&all)).and_then(|()| begin(&all)) {
        if std::fs::rename(folder, &aside).is_ok() {
            crate::catalogue::ends("remove moved");
            std::fs::remove_dir_all(&aside).map_err(fail(&aside))?;
            clear(&aside);
            return Ok(());
        }
        clear(&aside);
    }
    std::fs::remove_dir_all(folder).map_err(fail(folder))
}

/// Delete the earlier versions of plugins whose folder somebody has deleted.
pub fn tidy(plugins: &Path) {
    let all = std::fs::read_dir(plugins.join(BEFORE)).into_iter().flatten().flatten();
    for id in all.map(|e| e.file_name().to_string_lossy().into_owned()).filter(|id| plugins.join(id).symlink_metadata().is_err()) {
        let _ = forget(plugins, &id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Limit, alone};
    use std::os::unix::fs::symlink;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("catalogue-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
    fn files(all: &[(&str, &str)]) -> Files {
        all.iter().map(|(p, t)| (p.to_string(), t.to_string())).collect()
    }
    /// Its launcher ends here.
    fn dies(draft: Draft) {
        draft.swapped.set(true);
    }
    /// What `left` finds after that. When another test starts a program at this moment, the new process has a copy of the lock until the
    /// program begins, so it can take a little longer.
    fn found(plugins: &Path) -> Vec<Left> {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let found = left(plugins);
            if !found.is_empty() || std::time::Instant::now() > end {
                return found;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
    fn drafts(plugins: &Path) -> usize {
        std::fs::read_dir(plugins.join(NEW)).map_or(0, Iterator::count)
    }

    #[test]
    fn as_a_whole() {
        let dir = folder("whole");
        let (one, two) = (files(&[("a.lua", "1"), ("web/x.js", "2")]), files(&[("a.lua", "new")]));
        let draft = Draft::write(&dir, &one).unwrap();
        assert!(!dir.join("a").exists() && draft.install("a").unwrap());
        drop(draft);
        assert_eq!(read(&dir.join("a")).unwrap(), Tree { files: one.clone(), others: vec![] });
        // Somebody else was faster.
        assert!(!Draft::write(&dir, &two).unwrap().install("a").unwrap());
        std::fs::create_dir(dir.join("empty")).unwrap();
        assert!(!Draft::write(&dir, &two).unwrap().install("empty").unwrap());
        symlink("nowhere", dir.join("link")).unwrap();
        assert!(!Draft::write(&dir, &two).unwrap().install("link").unwrap());
        assert_eq!((read(&dir.join("a")).unwrap().files, drafts(&dir)), (one.clone(), 0));

        for simple in [true, false] {
            let draft = Draft::write(&dir, &two).unwrap();
            if !simple {
                by_hand(&draft.folder, &dir.join("a")).unwrap()
            } else {
                exchange(&dir, &draft.folder, "a").unwrap()
            }
            assert_eq!(read(&dir.join("a")).unwrap().files, two);
            draft.keep("a").unwrap();
            draft.done();
            assert_eq!((read(&before(&dir, "a")).unwrap().files, drafts(&dir)), (one.clone(), 0));
            let back = Draft::write(&dir, &one).unwrap();
            exchange(&dir, &back.folder, "a").unwrap();
        }
        let gone = Draft::write(&dir, &two).unwrap();
        assert!(gone.exchange("nobody").is_err() && by_hand(&gone.folder, &dir.join("nobody")).is_err());
        assert!(gone.folder.is_dir() && !dir.join("nobody").exists());
        forget(&dir, "../a").unwrap();
        assert!(before(&dir, "a").is_dir() && dir.join("a").is_dir());
        forget(&dir, "a").unwrap();
        forget(&dir, "a").unwrap();
        assert!(!before(&dir, "a").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn names_that_lead_elsewhere() {
        let dir = folder("names");
        for bad in ["../x", "a/../../x", "/tmp/x", "", ".", "..", ".git/config", "a/.x"] {
            assert!(Draft::write(&dir, &files(&[("ok.lua", "1"), (bad, "x")])).is_err(), "{bad:?}");
        }
        assert_eq!((drafts(&dir), std::fs::read_dir(&dir).unwrap().count()), (0, 1));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Another program writes into the new files, between the press and the rename.
    #[test]
    fn somebody_else_writes() {
        let dir = folder("else");
        let shown = files(&[("a.lua", "shown")]);
        for (path, text) in [("a.lua", "other"), ("b.lua", "more"), (".b", "hidden")] {
            let draft = Draft::write(&dir, &shown).unwrap();
            draft.check().unwrap();
            std::fs::write(draft.folder.join(path), text).unwrap();
            assert!(draft.check().is_err(), "{path}");
            assert!(draft.install("a").is_err() && !dir.join("a").exists(), "{path}");
        }
        assert_eq!(drafts(&dir), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_the_user_put_there() {
        let dir = folder("others");
        std::fs::write(dir.join("a.lua"), "1").unwrap();
        std::fs::write(dir.join("picture"), [0xff, 0xd8]).unwrap();
        std::fs::write(dir.join("big"), vec![b'x'; FILE + 1]).unwrap();
        std::fs::write(dir.join(".hidden"), "x").unwrap();
        std::fs::create_dir_all(dir.join("b/c/d")).unwrap();
        symlink("/etc/hostname", dir.join("link")).unwrap();
        symlink("/", dir.join("b/all")).unwrap();
        rustix::fs::mkfifoat(CWD, dir.join("pipe"), rustix::fs::Mode::RUSR).unwrap();
        let tree = read(&dir).unwrap();
        assert_eq!(
            (tree.files, tree.others),
            (files(&[("a.lua", "1")]), [".hidden", "b/all", "b/c/d", "big", "link", "picture", "pipe"].map(String::from).into())
        );
        (0..FILES * 4).for_each(|i| std::fs::write(dir.join(format!("x{i}")), "").unwrap());
        assert!(read(&dir).unwrap_err().contains("too many"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_a_dead_launcher_left() {
        let dir = folder("dead");
        for id in ["here", ".before/here", ".before/gone", ".new/something"] {
            std::fs::create_dir_all(dir.join(id)).unwrap();
        }
        // Names that lead elsewhere, a link, and what isn't a file.
        for name in ["...note", "..note", ".note", "x.note", "1-1.note2"] {
            std::fs::write(dir.join(NEW).join(name), "x").unwrap();
        }
        symlink("x.note", dir.join(".new/7-1.note")).unwrap();
        rustix::fs::mkfifoat(CWD, dir.join(".new/7-2.note"), rustix::fs::Mode::RUSR).unwrap();
        assert!(left(&dir).is_empty());
        let others = drafts(&dir);
        let new = files(&[("a.lua", "1")]);
        let (first, second) = (Draft::write(&dir, &new).unwrap(), Draft::write(&dir, &new).unwrap());
        second.note("to do").unwrap();
        // Both live, and nobody else touches them.
        assert!(left(&dir).is_empty());
        dies(second);
        let found = found(&dir);
        assert_eq!((found.len(), found[0].note().as_str(), left(&dir).len()), (1, "to do", 0), "one launcher cares for it");
        found.into_iter().for_each(Left::delete);
        assert!(first.folder.is_dir());
        drop(first);
        assert_eq!(drafts(&dir), others, "only what isn't a draft");
        tidy(&dir);
        assert!(before(&dir, "here").is_dir() && !before(&dir, "gone").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Ended after each of its renames, on both kinds of file systems. `decided` or not, there is a whole plugin afterwards.
    #[test]
    fn ended_in_the_middle() {
        let (old, new) = (files(&[("a.lua", "old"), ("mine.lua", "x")]), files(&[("a.lua", "new")]));
        for (step, decided, fate) in [
            (0, false, Fate::Old),
            (1, false, Fate::Old),
            (2, false, Fate::Old),
            (3, false, Fate::Old),
            (3, true, Fate::New),
            (4, true, Fate::New),
            (5, false, Fate::Other),
            (6, false, Fate::Other),
        ] {
            let dir = folder("ended");
            let place = dir.join("a");
            Draft::write(&dir, &old).unwrap().install("a").unwrap();
            let draft = Draft::write(&dir, &new).unwrap();
            let (from, to, aside) = (stamp_at(&place), stamp_at(&draft.folder), draft.folder.with_extension(OLD));
            let rename = |a: &Path, b: &Path| std::fs::rename(a, b).unwrap();
            match step {
                0 => {}
                1 => rename(&place, &aside),
                2 => {
                    rename(&place, &aside);
                    rename(&draft.folder, &place);
                }
                _ => exchange(&dir, &draft.folder, "a").unwrap(),
            }
            match step {
                4 => keep(&dir, &draft.folder, "a").unwrap(),
                5 => std::fs::remove_dir_all(&place).unwrap(),
                6 => {
                    std::fs::remove_dir_all(&place).unwrap();
                    std::fs::create_dir(&place).unwrap();
                }
                _ => {}
            }
            dies(draft);
            let found = found(&dir).remove(0);
            assert_eq!(found.settle("a", &from, &to, decided), Ok(fate), "{step}");
            if fate != Fate::Old {
                found.keep("a", &from).unwrap();
                assert_eq!(read(&before(&dir, "a")).unwrap().files, old, "{step}");
            }
            found.delete();
            match fate {
                Fate::Old => assert_eq!((read(&place).unwrap().files, stamp_at(&place)), (old.clone(), from), "{step}"),
                Fate::New => assert_eq!((read(&place).unwrap().files, stamp_at(&place)), (new.clone(), to), "{step}"),
                Fate::Other => {}
            }
            assert_eq!(drafts(&dir), 0, "{step}");
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn a_full_disk() {
        if !alone("catalogue::disk::tests::a_full_disk") {
            return;
        }
        let dir = folder("full");
        Draft::write(&dir, &files(&[("a.lua", "old")])).unwrap().install("a").unwrap();
        let limit = Limit::full_disk();
        assert!(Draft::write(&dir, &files(&[("a.lua", "new"), ("b/c.lua", "x")])).is_err());
        drop(limit);
        assert_eq!((read(&dir.join("a")).unwrap().files, drafts(&dir)), (files(&[("a.lua", "old")]), 0));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
