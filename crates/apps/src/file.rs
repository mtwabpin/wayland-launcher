//! Reading files that others have put there. A pipe, a device or a file without end must not stop the launcher or fill its memory.
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Error, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// The largest real one is about 100 kB: a desktop entry with all its translations, or the index of an icon theme.
pub const LARGEST: u64 = 1024 * 1024;

/// The text of an ordinary file of a sensible size. Bytes that aren't UTF-8 are replaced.
pub fn read(path: &Path) -> io::Result<String> {
    let file = open(path, LARGEST)?;
    let mut bytes = vec![];
    if file.take(LARGEST + 1).read_to_end(&mut bytes)? as u64 > LARGEST {
        return Err(Error::other("too big")); // It grew, or it is one of those in /proc, which say they are empty.
    }
    Ok(String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

/// The first bytes of an ordinary file of any size.
pub fn start(path: &Path, bytes: u64) -> io::Result<Vec<u8>> {
    let mut out = vec![];
    open(path, u64::MAX)?.take(bytes).read_to_end(&mut out)?;
    Ok(out)
}

fn open(path: &Path, largest: u64) -> io::Result<File> {
    // Without O_NONBLOCK, opening a pipe waits until somebody writes to it. For ordinary files it changes nothing.
    let file = OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY).open(path)?;
    if !fits(&file.metadata()?, largest) {
        return Err(Error::other("not an ordinary file, or too big"));
    }
    Ok(file)
}

pub fn fits(m: &Metadata, largest: u64) -> bool {
    m.is_file() && m.len() <= largest
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn only_ordinary_files() {
        let t = Folder::new("file");
        t.pipe("pipe");
        std::fs::File::create(t.path("sparse")).unwrap().set_len(200 << 30).unwrap();
        std::os::unix::fs::symlink("/dev/zero", t.path("endless")).unwrap();
        std::os::unix::fs::symlink("endless", t.path("link")).unwrap();
        std::fs::write(t.path("latin"), b"caf\xe9").unwrap();
        for name in ["pipe", "sparse", "endless", "link", "", "nothing"] {
            assert!(read(&t.path(name)).is_err(), "{name}");
        }
        assert_eq!(read(&t.path("latin")).unwrap(), "caf\u{fffd}");
        assert_eq!(read(&t.file("full", &"x".repeat(LARGEST as usize))).unwrap().len() as u64, LARGEST);
        assert!(read(&t.file("more", &"x".repeat(LARGEST as usize + 1))).is_err());
        assert!(!read(Path::new("/proc/self/status")).unwrap().is_empty());
    }
}
