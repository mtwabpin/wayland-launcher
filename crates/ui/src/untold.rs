//! Lines of the user that failed out of sight are told below the prompt (`trouble.rs`), also after a restart: every login is one. A small file among
//! our own has the numbers of their entries, never a text. It is there only while there are such lines.
use crate::panel::Panel;
use gpui_kit::Context;
use launcher_core::{Engine, Entry, EntryId, config::Shown, paths};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex};

const FILE: &str = "untold";
/// Ours never has more bytes.
const LARGE: u64 = 4096;

#[derive(Default)]
pub struct Untold {
    /// What the file has, or will have as soon as the disk has taken it. None: it couldn't be read, or hasn't been.
    has: Option<Vec<EntryId>>,
    /// Before that nothing is written, or what is in it would be lost.
    looked: bool,
    next: Arc<Mutex<Next>>,
}

/// The disk may be slow. One thread at most waits for it, and writes what is newest by then.
#[derive(Default)]
struct Next {
    ids: Option<Vec<EntryId>>,
    writes: bool,
}

impl Untold {
    /// Whether somebody has to write now.
    fn change(&mut self, ids: Vec<EntryId>) -> bool {
        if !self.looked || self.has.as_ref() == Some(&ids) {
            return false;
        }
        self.has = Some(ids.clone());
        let mut next = self.next.lock().unwrap();
        next.ids = Some(ids);
        !std::mem::replace(&mut next.writes, true)
    }
}

fn write(next: &Mutex<Next>, folder: &Path) {
    let newest = || {
        let mut next = next.lock().unwrap();
        next.writes = next.ids.is_some();
        next.ids.take()
    };
    while let Some(ids) = newest() {
        if let Err(e) = put(folder, &ids) {
            launcher_core::complain(format!("the next start can't know which lines have failed: {e}"));
        }
    }
}

/// Another session may do the same: the last one wins, and nobody finds half a file.
fn put(folder: &Path, ids: &[EntryId]) -> io::Result<()> {
    let (file, new) = (folder.join(FILE), folder.join(format!("{FILE}.new")));
    if ids.is_empty() {
        return std::fs::remove_file(file).or_else(|e| if e.kind() == ErrorKind::NotFound { Ok(()) } else { Err(e) });
    }
    paths::private(folder)?;
    let text: String = ids.iter().map(|id| format!("{id}\n")).collect();
    let _ = std::fs::remove_file(&new); // Whatever lies there, nothing is written into it.
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&new)?.write_all(text.as_bytes())?;
    std::fs::rename(new, file)
}

/// None: something is there that isn't ours, or is damaged.
fn get(folder: &Path) -> Option<Vec<EntryId>> {
    match paths::read(&folder.join(FILE), LARGE) {
        Ok(text) => text.lines().map(|line| line.parse().ok()).collect(),
        Err(e) => (e.kind() == ErrorKind::NotFound).then(Vec::new),
    }
}

/// What is kept off the disk isn't in the log after a restart, nor is what was removed.
fn entries(engine: &Engine, ids: &[EntryId]) -> Vec<Entry> {
    let entry = |id: &EntryId| engine.log(Some(id.checked_add(1)?), 1).pop().filter(|e| e.id == *id);
    ids.iter().filter_map(entry).collect()
}

impl Panel {
    /// At the start.
    pub fn untold_read(&mut self, cx: &mut Context<Self>) {
        let engine = self.engine.clone();
        let read = cx.background_executor().spawn(async move {
            let ids = get(&paths::state());
            let entries = entries(&engine, ids.as_deref().unwrap_or_default());
            (ids, entries)
        });
        cx.spawn(async move |this, cx| {
            let (ids, entries) = read.await;
            let _ = this.update(cx, |this, cx| {
                (this.untold.has, this.untold.looked) = (ids, true);
                if this.engine.config().window.log != Shown::Whole {
                    this.troubles.again(entries);
                }
                this.untold_keep(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// After every change of the lines that failed.
    pub fn untold_keep(&mut self, cx: &mut Context<Self>) {
        if self.untold.change(self.troubles.untold()) {
            let next = self.untold.next.clone();
            cx.background_executor().spawn(async move { write(&next, &paths::state()) }).detach();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{FILE, Next, Untold, get, put, write}; // Not everything: the toolkit has a `test` of its own.
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::Mutex;

    struct Folder(PathBuf);
    impl Folder {
        fn new(name: &str) -> Folder {
            let folder = std::env::temp_dir().join(format!("untold-{name}-{}", std::process::id()));
            std::fs::create_dir(&folder).unwrap();
            Folder(folder)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_file_is_there_only_while_there_are_such_lines() {
        let dir = Folder::new("file");
        let (state, file) = (dir.0.join("state"), dir.0.join("state").join(FILE));
        assert_eq!(get(&state), Some(vec![]));
        put(&state, &[]).unwrap();
        assert!(!state.exists(), "nothing is made for nothing");
        std::fs::create_dir(&state).unwrap();
        let other = dir.0.join("other");
        std::fs::write(&other, "text").unwrap();
        std::os::unix::fs::symlink(&other, state.join("untold.new")).unwrap();
        put(&state, &[7, 5]).unwrap();
        assert_eq!((get(&state), std::fs::read_to_string(&other).unwrap()), (Some(vec![7, 5]), "text".into()));
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_dir(&state).unwrap().count(), 1);
        put(&state, &[]).unwrap();
        assert_eq!((get(&state), file.exists()), (Some(vec![]), false));
        for damaged in ["7\nx\n", "\0\0\0", "99999999999999999999\n", &"1\n".repeat(9000)] {
            std::fs::write(&file, damaged).unwrap();
            assert_eq!(get(&state), None);
        }
    }

    #[test]
    fn one_thread_writes_what_is_newest() {
        let dir = Folder::new("thread");
        let mut untold = Untold::default();
        assert!(!untold.change(vec![1]), "nobody has looked yet");
        (untold.looked, untold.has) = (true, Some(vec![]));
        assert!(!untold.change(vec![]));
        assert!(untold.change(vec![1]));
        assert!(!untold.change(vec![2, 1]), "the one that writes takes it along");
        write(&untold.next, &dir.0);
        assert_eq!(get(&dir.0), Some(vec![2, 1]));
        assert!(untold.change(vec![]), "it has ended");
        write(&untold.next, &dir.0);
        assert!(!dir.0.join(FILE).exists());
        untold.has = None;
        assert!(untold.change(vec![]), "a damaged one goes away");
        write(&Mutex::new(Next::default()), &dir.0);
    }
}
