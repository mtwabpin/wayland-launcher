//! What all parts of the launcher need to save and restore what they have (`Provider::save`): reading a file that anybody may have made, and
//! showing what is in it. The way back is in `undo.rs`, and what the launcher itself has in a backup in `log.rs` and `own.rs`.
pub mod log;
pub mod own;
pub mod undo;

use crate::paths;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// The provider that the log and the settings belong to, and so the name of their folder.
pub const ID: &str = "core";
/// The files there that a backup without the log doesn't have.
pub const LOG: [&str; 2] = [log::ENTRIES, log::LINES];
/// Letters of a piece (`Found::text`) that the page shows. `listing` puts the rest into `Found::more`.
pub const SHOWN: usize = 6000;
/// What of the rest the page can hold: lines, and letters in all of them.
const MORE: (usize, usize) = (20_000, 4 << 20);
/// What `Provider::look` says as an error when there is nothing to bring back.
pub const SAME: &str = "it is the same here already";

/// "1 theme", "2 themes"
pub fn amount(n: usize, one: &str, more: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { more })
}

/// Lines for the page: as many as fit, or the first `most`, with a word about the others, and those. Nothing is left out without saying so.
/// `file`: where in the backup the user finds what even there is no room for.
pub fn listing(lines: Vec<String>, most: usize, between: &str, file: &str) -> (String, Vec<String>) {
    let mut room = SHOWN - 200;
    let fits = |line: &&String| {
        let size = line.chars().count() + between.len();
        room = room.saturating_sub(size);
        room > 0
    };
    let first = lines.iter().take(most).take_while(fits).count();
    let (mut text, all) = (lines[..first].join(between), lines.len());
    if first == all {
        return (text, vec![]);
    }
    if first > 0 {
        text += between;
    }
    text += &format!("and {} more, below", all - first);
    let (mut more, mut letters) = (vec![], MORE.1);
    for line in lines.into_iter().skip(first).take(MORE.0) {
        let Some(left) = letters.checked_sub(line.len()) else { break };
        letters = left;
        more.push(line);
    }
    let lost = all - first - more.len();
    if lost > 0 {
        more.push(format!("There are {lost} more, in {file} in the backup"));
    }
    (text, more)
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
        "auth", "authorization", "bearer", "cookie", "session", "sessionid", "sig", "signature", "jwt", "otp", "totp", "hotp", "seed",
        "mnemonic", "credential", "cred", "webhook", "pat", "passcode", "passwort",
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
    let file = undo::step("write", path).and_then(|()| OpenOptions::new().write(true).create_new(true).mode(0o600).open(path));
    file.and_then(|mut f| f.write_all(data).and_then(|()| f.sync_all())).map_err(|e| format!("{}: {e}", paths::short(path)))
}

#[cfg(test)]
mod tests;
