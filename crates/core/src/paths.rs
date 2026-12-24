//! Folders and sockets, all named after the launcher.
use crate::NAME;
use std::env::var_os;
use std::fs::{DirBuilder, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};

fn base(var: &str, below_home: &str) -> PathBuf {
    let set = var_os(var).map(PathBuf::from).filter(|p| p.is_absolute());
    set.unwrap_or_else(|| PathBuf::from(var_os("HOME").unwrap_or_default()).join(below_home)).join(NAME)
}

pub fn config() -> PathBuf {
    base("XDG_CONFIG_HOME", ".config")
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
