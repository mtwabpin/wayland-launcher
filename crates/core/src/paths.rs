//! Folders and sockets, all named after the launcher.
use crate::NAME;
use std::env::var_os;
use std::fs::{DirBuilder, File, OpenOptions, Permissions};
use std::io::{self, Read};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

fn base(var: &str, below_home: &str) -> PathBuf {
    let set = var_os(var).map(PathBuf::from).filter(|p| p.is_absolute());
    set.unwrap_or_else(|| PathBuf::from(var_os("HOME").unwrap_or_default()).join(below_home)).join(NAME)
}

pub fn config() -> PathBuf {
    base("XDG_CONFIG_HOME", ".config")
}
/// The same for the whole system, the most important one last. NixOS writes to /etc/xdg.
pub fn system_config() -> Vec<PathBuf> {
    let set = var_os("XDG_CONFIG_DIRS").filter(|d| !d.is_empty()).unwrap_or_else(|| "/etc/xdg".into());
    let mut all: Vec<_> = std::env::split_paths(&set).filter(|p| p.is_absolute()).map(|p| p.join(NAME)).collect();
    all.reverse();
    all
}
pub fn data() -> PathBuf {
    base("XDG_DATA_HOME", ".local/share")
}
pub fn state() -> PathBuf {
    base("XDG_STATE_HOME", ".local/state")
}
pub fn cache() -> PathBuf {
    base("XDG_CACHE_HOME", ".cache")
}
/// A socket for this Wayland session: "launcher-wayland-0.sock", and "launcher-wallpaper-wayland-0.sock" for `part` "wallpaper".
/// None without a runtime folder: a shared place such as /tmp would not be safe.
pub fn socket(part: &str) -> Option<PathBuf> {
    let dir = var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_absolute())?;
    let display = var_os("WAYLAND_DISPLAY").unwrap_or_else(|| "none".into());
    let display = PathBuf::from(display).file_name()?.to_string_lossy().into_owned();
    let part = if part.is_empty() { String::new() } else { format!("{part}-") };
    Some(dir.join(format!("{NAME}-{part}{display}.sock")))
}

/// Make a folder that only the user can look into, or make sure that this one is.
pub fn private(folder: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
    if folder.metadata()?.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(folder, Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Opens a file that the user has put somewhere, such as a theme: only an ordinary one, also behind a link. Opening it never waits.
pub fn open(path: &Path) -> io::Result<File> {
    let flags = rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOCTTY;
    let file = OpenOptions::new().read(true).custom_flags(flags.bits() as i32).open(path)?;
    if file.metadata()?.is_file() { Ok(file) } else { Err(io::Error::other("it isn't an ordinary file")) }
}

/// No file with settings that we write ourselves is ever as large as this.
pub const OURS: u64 = 16 << 20;

/// The text of such a file, if it isn't larger than `most`.
pub fn read(path: &Path, most: u64) -> io::Result<String> {
    let mut data = vec![];
    open(path)?.take(most + 1).read_to_end(&mut data)?;
    if data.len() as u64 > most {
        return Err(io::Error::other(format!("it is larger than {} kB", most >> 10)));
    }
    String::from_utf8(data).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// For the user to read: "~/.config/launcher".
pub fn short(path: &Path) -> String {
    match var_os("HOME").filter(|h| !h.is_empty()).and_then(|home| path.strip_prefix(home).ok().map(Path::to_path_buf)) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn only_ordinary_files_are_read() {
        let dir = Folder::new();
        let at = |name: &str| dir.0.join(name);
        std::fs::write(at("file"), "1234").unwrap();
        std::os::unix::fs::symlink(at("file"), at("link")).unwrap();
        std::fs::write(at("odd"), [0xff, 0xfe]).unwrap();
        crate::testing::pipe(&at("pipe"));
        std::os::unix::fs::symlink(at("pipe"), at("to the pipe")).unwrap();
        assert_eq!([read(&at("file"), 4).unwrap(), read(&at("link"), 9).unwrap()], ["1234", "1234"]);
        let why = |name: &str, most| read(&at(name), most).unwrap_err().to_string();
        assert_eq!(why("file", 3), "it is larger than 0 kB");
        assert_eq!([why("pipe", 9), why("to the pipe", 9), why(".", 9)], ["it isn't an ordinary file"; 3]);
        assert_eq!(read(Path::new("/dev/zero"), 9).unwrap_err().to_string(), "it isn't an ordinary file");
        assert_eq!(read(&at("odd"), 9).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(read(&at("nothing"), 9).unwrap_err().kind(), io::ErrorKind::NotFound);
    }
}
