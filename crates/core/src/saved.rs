//! What all parts of the launcher need to save and restore what they have (`Provider::save`): reading a file that anybody may have made, and
//! changing several files at once. And what the launcher itself has in a backup: `log.rs` and `own.rs`.
pub mod log;
pub mod own;

use crate::paths;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

/// The provider that the log and the settings belong to, and so the name of their folder.
pub const ID: &str = "core";
/// The files there that a backup without the log doesn't have.
pub const LOG: [&str; 2] = [log::ENTRIES, log::LINES];
/// Letters of a piece (`Found::text`) that the page shows. Whoever has a longer text says how much is missing.
pub const SHOWN: usize = 6000;
/// What `Provider::look` says as an error when there is nothing to bring back.
pub const SAME: &str = "it is the same here already";

/// "1 theme", "2 themes"
pub fn amount(n: usize, one: &str, more: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { more })
}

/// Does this name say that it is a secret? "apiKey", "access_token", but not "keyboard" or "author".
pub fn is_secret(name: &str) -> bool {
    let (mut words, mut small) = (vec![String::new()], false);
    for c in name.chars() {
        if !c.is_alphanumeric() || (small && c.is_uppercase()) {
            words.push(String::new());
        }
        small = c.is_lowercase();
        if c.is_alphanumeric() {
            words.last_mut().expect("never empty").extend(c.to_lowercase());
        }
    }
    let secrets = [
        "key", "apikey", "authkey", "privatekey", "secretkey", "token", "secret", "password", "passwd", "pass", "passphrase", "pwd", "pin",
        "auth", "bearer", "cookie", "session", "sessionid", "sig", "signature", "jwt",
    ];
    // "accesstoken", all in small letters.
    let inside = |w: &str| ["token", "secret", "password"].iter().any(|end| w.ends_with(end));
    words.iter().flat_map(|w| [w.as_str(), w.strip_suffix('s').unwrap_or(w)]).any(|w| secrets.contains(&w) || inside(w))
}

/// Is there a web address in this text that surely has a key in it: a name in front of the site, as in "https://name:password@example.org", or a
/// word such as "token" with a value?
pub fn has_key(text: &str) -> bool {
    text.split("://").skip(1).any(|rest| {
        let address = rest.split(|c: char| c.is_whitespace() || c.is_control() || "\"<>".contains(c)).next().unwrap_or_default();
        let site = address.split(['/', '?', '#']).next().unwrap_or_default();
        let mut words = address.split(['?', '&', '#', ';']).skip(1).filter_map(|word| word.split_once('='));
        // Where the words of a search go, there is no key.
        site.contains('@') || words.any(|(name, value)| !value.is_empty() && !value.contains("%s") && is_secret(name))
    })
}

/// A plain file and not more than `most` of it. For what comes out of a backup.
pub fn read(path: &Path, most: u64) -> Result<Vec<u8>, String> {
    let name = || crate::entry::clean(&path.file_name().unwrap_or_default().to_string_lossy());
    let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
    let file = OpenOptions::new().read(true).custom_flags(flags.bits() as i32).open(path).map_err(|e| format!("{}: {e}", name()))?;
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err(format!("{} isn't a file", name()));
    }
    let mut data = vec![];
    file.take(most + 1).read_to_end(&mut data).map_err(|e| format!("{}: {e}", name()))?;
    if data.len() as u64 > most { Err(format!("{} is too large", name())) } else { Ok(data) }
}

/// The beginning of an error, for the user to read. What serde says can have a text of the whole file in it.
pub fn short(e: &dyn std::fmt::Display) -> String {
    struct Room(String, usize);
    impl std::fmt::Write for Room {
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            for c in text.chars() {
                self.1 = self.1.checked_sub(1).ok_or(std::fmt::Error)?;
                self.0.push(c);
            }
            Ok(())
        }
    }
    let mut out = Room(String::new(), 300);
    let whole = std::fmt::write(&mut out, format_args!("{e}")).is_ok();
    crate::entry::clean(&out.0) + if whole { "" } else { "…" }
}

/// Write a new file that only the user can read.
pub fn write(path: &Path, data: &[u8]) -> Result<(), String> {
    let file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(path);
    file.and_then(|mut f| f.write_all(data).and_then(|()| f.sync_all())).map_err(|e| format!("{}: {e}", paths::short(path)))
}

// ---------- several files at once ----------

/// Files and folders that change together: all of them or, after an error, none. Everything new is written first, beside the old.
#[derive(Default)]
pub struct Swap(Vec<Change>);

struct Change {
    to: PathBuf,
    new: PathBuf,
    old: PathBuf,
}

impl Swap {
    fn add(&mut self, to: PathBuf, room: &Path) -> PathBuf {
        let name = to.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let beside = |what: &str| room.join(format!(".{name}.{what}-{}-{}", std::process::id(), self.0.len()));
        let (new, old) = (beside("new"), beside("old"));
        self.0.push(Change { to, new: new.clone(), old });
        new
    }
    pub fn file(&mut self, to: PathBuf, data: &[u8]) -> Result<(), String> {
        let room = to.parent().unwrap_or(Path::new("/")).to_path_buf();
        DirBuilder::new().recursive(true).mode(0o700).create(&room).map_err(|e| format!("{}: {e}", paths::short(&room)))?;
        write(&self.add(to, &room), data)
    }
    /// An empty folder to fill, which becomes `to`. `room`: where it lies until then, on the same disk.
    pub fn folder(&mut self, to: PathBuf, room: &Path) -> Result<PathBuf, String> {
        let new = self.add(to, room);
        DirBuilder::new().recursive(true).mode(0o700).create(&new).map_err(|e| format!("{}: {e}", paths::short(&new)))?;
        Ok(new)
    }
    /// Now it counts. What was there is kept until `Swapped` is dropped.
    pub fn now(mut self) -> Result<Swapped, String> {
        let mut done = Swapped(vec![]);
        for change in std::mem::take(&mut self.0) {
            let moved = match fs::rename(&change.to, &change.old) {
                Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
                moved => moved,
            };
            let result = moved.and_then(|()| fs::rename(&change.new, &change.to));
            let failed = result.map_err(|e| format!("{}: {e}", paths::short(&change.to)));
            // Also one that failed in the middle has something to take back.
            let broken = failed.is_err();
            done.0.push(change);
            if broken {
                done.back();
                return Err(failed.unwrap_err());
            }
        }
        Ok(done)
    }
}
impl Drop for Swap {
    fn drop(&mut self) {
        self.0.iter().for_each(|c| delete(&c.new));
    }
}

pub struct Swapped(Vec<Change>);

impl Swapped {
    /// Everything as it was.
    pub fn back(&mut self) {
        for c in std::mem::take(&mut self.0).into_iter().rev() {
            // Not there any more: it is in its place.
            if c.new.symlink_metadata().is_err() {
                let _ = fs::rename(&c.to, &c.new);
            }
            if c.old.symlink_metadata().is_ok()
                && let Err(e) = fs::rename(&c.old, &c.to)
            {
                crate::complain(format!("{} is {} now: {e}", c.to.display(), c.old.display()));
            }
            delete(&c.new);
        }
    }
}
impl Drop for Swapped {
    fn drop(&mut self) {
        self.0.iter().for_each(|c| delete(&c.old));
    }
}

fn delete(path: &Path) {
    let gone = match path.symlink_metadata() {
        Ok(m) if m.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(_) => Ok(()),
    };
    if let Err(e) = gone {
        crate::complain(format!("{} can't be deleted: {e}", path.display()));
    }
}

#[cfg(test)]
mod tests;
