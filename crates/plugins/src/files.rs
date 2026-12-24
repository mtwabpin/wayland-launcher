//! Files for a plugin, only inside the folders the user chose. The kernel resolves each path below such a folder, so `..`, links and
//! changes in between cannot leave it.
use std::ffi::{CString, OsStr};
use std::fs::File;
use std::io::{Error, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

/// The longest file a plugin can read.
pub const LIMIT: usize = 4 << 20;

fn outside() -> String {
    "not allowed: this is outside the folders you chose for the plugin".into()
}

fn open_beneath(folder: &File, path: &Path, flags: i32, mode: u32) -> Result<File, String> {
    open(folder.as_raw_fd(), path, flags, mode, libc::RESOLVE_BENEATH | libc::RESOLVE_NO_MAGICLINKS)
}

fn open(folder: i32, path: &Path, flags: i32, mode: u32, resolve: u64) -> Result<File, String> {
    let name = CString::new(path.as_os_str().as_bytes()).map_err(|_| outside())?;
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    // O_NONBLOCK: a named pipe in the folder must not hang the launcher.
    how.flags = (flags | libc::O_CLOEXEC | libc::O_NONBLOCK | libc::O_NOCTTY) as u64;
    how.mode = mode as u64;
    how.resolve = resolve;
    let size = std::mem::size_of_val(&how);
    let fd = unsafe { libc::syscall(libc::SYS_openat2, folder, name.as_ptr(), &how, size) } as i32;
    if fd < 0 {
        let e = Error::last_os_error();
        let what = match e.raw_os_error() {
            Some(libc::EXDEV) => return Err(outside()),
            Some(libc::ENOENT) => "there is no such file or folder".into(),
            Some(libc::ELOOP) => "this path has a link in it, and may lead somewhere else than before".into(),
            _ => e.to_string(),
        };
        return Err(format!("{}: {what}", path.display()));
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// The chosen folder this path is in, and the rest of the path. A path that doesn't start with / is in the first folder.
fn place<'a>(folders: &[PathBuf], path: &'a str) -> Result<(File, &'a Path), String> {
    let path = Path::new(path);
    let first = folders.first().ok_or("no folder was chosen for this plugin yet")?;
    let (folder, rest) = if path.is_absolute() {
        folders.iter().find_map(|f| Some((f, path.strip_prefix(f).ok()?))).ok_or_else(outside)?
    } else {
        (first, path)
    };
    let rest = if rest.as_os_str().is_empty() { Path::new(".") } else { rest };
    // The path had no links when the user chose the folder. With one it could lead to the code of another plugin now.
    Ok((open(libc::AT_FDCWD, folder, libc::O_RDONLY | libc::O_DIRECTORY, 0, libc::RESOLVE_NO_SYMLINKS)?, rest))
}

pub fn read(folders: &[PathBuf], path: &str) -> Result<String, String> {
    let (folder, rest) = place(folders, path)?;
    read_all(&folder, rest, LIMIT).map(text)
}

fn text(data: Vec<u8>) -> String {
    String::from_utf8(data).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// Where an open folder is now, without links.
fn real(folder: &File) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/self/fd/{}", folder.as_raw_fd())).ok()
}

/// The folder of a plugin. Held open, it stays the same one whatever lies at its path later, and no other one gets its number.
pub struct Held(File);

impl Held {
    pub fn open(path: &Path) -> Result<Held, String> {
        // Only a folder: opening a named pipe would wait for its other end.
        let file = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY).open(path);
        file.map(Held).map_err(|e| format!("{}: {e}", path.display()))
    }
    /// Is this what lies at the path?
    pub fn lies_at(&self, path: &Path) -> bool {
        let number = |m: std::fs::Metadata| (m.dev(), m.ino());
        path.metadata().ok().map(number).is_some_and(|n| self.0.metadata().is_ok_and(|m| number(m) == n))
    }
    pub fn real(&self) -> Option<PathBuf> {
        real(&self.0)
    }
    pub fn stamp(&self) -> String {
        self.0.metadata().map(stamp).unwrap_or_default()
    }
    /// Like any file of a plugin it can be a link, a pipe, or without end.
    pub fn manifest(&self) -> Result<String, String> {
        let name = "plugin.toml";
        String::from_utf8(read_all(&self.0, Path::new(name), 100 << 10)?).map_err(|_| format!("{name} isn't UTF-8 text"))
    }
    pub fn code(&self, name: &str) -> Result<String, String> {
        read_all(&self.0, Path::new(name), 1 << 20).map(text)
    }
    /// The window finds out what is really in it.
    pub fn picture(&self, name: &str) -> Result<Vec<u8>, String> {
        let ending = Path::new(name).extension().and_then(OsStr::to_str).unwrap_or_default().to_ascii_lowercase();
        if !["png", "jpg", "jpeg", "webp", "gif"].contains(&ending.as_str()) {
            return Err(format!("{name}: a picture is a png, jpg, webp or gif file"));
        }
        read_all(&self.0, Path::new(name), LIMIT)
    }
}

/// Which folder this is, for the time after a restart: another one has another number, or was made at another time.
fn stamp(m: std::fs::Metadata) -> String {
    let made = m.created().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).unwrap_or_default();
    format!("{}-{}", m.ino(), made.as_nanos())
}
pub fn stamp_at(path: &Path) -> String {
    path.metadata().map(stamp).unwrap_or_default()
}

fn read_all(folder: &File, name: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let (file, path) = (open_beneath(folder, name, libc::O_RDONLY, 0)?, name.display());
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err(format!("{path}: not a regular file"));
    }
    let mut data = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut data).map_err(|e| e.to_string())?;
    if data.len() > limit {
        let size = if limit < 1 << 20 { format!("{} KB", limit >> 10) } else { format!("{} MB", limit >> 20) };
        return Err(format!("{path}: larger than {size}"));
    }
    Ok(data)
}

pub struct Found {
    pub name: String,
    pub folder: bool,
    pub size: u64,
    /// Seconds since 1970.
    pub changed: u64,
}

pub fn list(folders: &[PathBuf], path: &str) -> Result<Vec<Found>, String> {
    let (folder, rest) = place(folders, path)?;
    let dir = open_beneath(&folder, rest, libc::O_RDONLY | libc::O_DIRECTORY, 0)?;
    // Through the descriptor, so that nobody can put another folder in its place.
    let entries = std::fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd())).map_err(|e| e.to_string())?;
    let mut all: Vec<Found> = entries
        .flatten()
        .take(10_000)
        .filter_map(|e| {
            let meta = e.metadata().ok()?; // Of a link itself, not of what it points to.
            let changed = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
            Some(Found { name: e.file_name().into_string().ok()?, folder: meta.is_dir(), size: meta.len(), changed })
        })
        .collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(all)
}

/// Write a whole file: first beside it, then in its place, so that a crash never leaves half of it.
pub fn write(folders: &[PathBuf], path: &str, text: &str) -> Result<(), String> {
    let (folder, rest) = place(folders, path)?;
    let name = match rest.components().next_back() {
        Some(std::path::Component::Normal(n)) if !path.ends_with('/') => n,
        _ => return Err(format!("{path}: this isn't the name of a file")),
    };
    let parent = rest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let dir = open_beneath(&folder, parent, libc::O_RDONLY | libc::O_DIRECTORY, 0)?;
    let c = |s: &OsStr| CString::new(s.as_bytes()).map_err(|_| outside());
    let to = c(name)?;
    // What is there already keeps its rights. Links, pipes and folders are left alone.
    let mut old: libc::stat = unsafe { std::mem::zeroed() };
    let mode = if unsafe { libc::fstatat(dir.as_raw_fd(), to.as_ptr(), &mut old, libc::AT_SYMLINK_NOFOLLOW) } == 0 {
        if old.st_mode & libc::S_IFMT != libc::S_IFREG {
            return Err(format!("{path}: not a regular file"));
        }
        old.st_mode & 0o777
    } else {
        0o666
    };
    let draft = format!(".{}.{}-{}", name.to_string_lossy(), std::process::id(), text.len());
    let draft = Path::new(&draft);
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW;
    let mut file = open_beneath(&dir, draft, flags, mode)?;
    let from = c(draft.as_os_str())?;
    let mut result = file.write_all(text.as_bytes()).map_err(|e| e.to_string());
    if result.is_ok() && unsafe { libc::renameat(dir.as_raw_fd(), from.as_ptr(), dir.as_raw_fd(), to.as_ptr()) } < 0 {
        result = Err(Error::last_os_error().to_string());
    }
    if result.is_err() {
        unsafe { libc::unlinkat(dir.as_raw_fd(), from.as_ptr(), 0) };
    }
    result.map_err(|e| format!("{path}: {e}"))
}

/// Can the user give this folder to a plugin? Not one that holds the launcher's own files or lies in them: with those a plugin could
/// give itself more rights. That rules out the whole home folder too.
pub fn check_choice(folder: &Path, own: &[PathBuf]) -> Result<PathBuf, String> {
    let real = folder.canonicalize().map_err(|e| format!("{}: {e}", folder.display()))?;
    if !real.is_dir() {
        return Err(format!("{} isn't a folder", folder.display()));
    }
    if ["/proc", "/sys", "/dev", "/etc"].iter().any(|p| real.starts_with(p)) {
        return Err(format!("{} belongs to the system", folder.display()));
    }
    let own = own.iter().map(|o| existing(o));
    if own.into_iter().any(|o| o.starts_with(&real) || real.starts_with(&o)) {
        let name = launcher_core::NAME;
        return Err(format!("{} can't be given to a plugin, because it holds files of {name} itself. Choose a folder inside it", folder.display()));
    }
    Ok(real)
}

/// Its real path, as far as it exists.
pub fn existing(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| match (path.parent(), path.file_name()) {
        (Some(p), Some(n)) => existing(p).join(n),
        _ => path.into(),
    })
}

/// Make a folder that only the user can look into.
pub fn private_folder(path: &Path) -> Result<(), String> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(path).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn stays_inside() {
        let dir = std::env::temp_dir().join(format!("files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (a, b) = (dir.join("a"), dir.join("b"));
        std::fs::create_dir_all(a.join("sub")).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(dir.join("secret"), "planted").unwrap();
        std::fs::write(a.join("ok"), "fine").unwrap();
        std::fs::write(b.join("other"), "also fine").unwrap();
        std::fs::write(a.join("big"), vec![b'x'; LIMIT + 1]).unwrap();
        symlink("../secret", a.join("link")).unwrap();
        symlink(&dir, a.join("up")).unwrap();
        symlink("ok", a.join("inner")).unwrap();
        let pipe = CString::new(a.join("pipe").to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
        let chosen = [a.clone(), b.clone()];
        let full = |p: &str| dir.join(p).to_str().unwrap().to_string();

        assert_eq!(read(&chosen, "ok").unwrap(), "fine");
        assert_eq!(read(&chosen, "inner").unwrap(), "fine");
        assert_eq!(read(&chosen, "sub/../ok").unwrap(), "fine");
        assert_eq!(read(&chosen, &full("b/other")).unwrap(), "also fine");
        for bad in ["../secret", "link", "up/secret", "/etc/hostname", &full("secret"), &full("a/../secret"), "sub/../../secret"] {
            assert!(read(&chosen, bad).unwrap_err().contains("not allowed"), "{bad}");
            assert!(write(&chosen, bad, "x").is_err(), "{bad}");
        }
        for (path, words) in [("pipe", "regular"), ("sub", "regular"), ("big", "larger"), ("nothing", "no such")] {
            assert!(read(&chosen, path).unwrap_err().contains(words), "{path}");
        }
        assert!(read(&[], "ok").is_err());

        write(&chosen, "ok", "new").unwrap();
        write(&chosen, "sub/more", "more").unwrap();
        for bad in ["sub", "pipe", "nothing/x", "sub/", "..", "."] {
            assert!(write(&chosen, bad, "x").is_err(), "{bad}");
        }
        let names: Vec<String> = list(&chosen, "").unwrap().into_iter().map(|f| f.name).collect();
        assert_eq!((names.len(), read(&chosen, "ok").unwrap().as_str()), (7, "new"), "{names:?}");
        assert!(list(&chosen, "up").is_err() && list(&chosen, "sub").unwrap().len() == 1);

        let own = [dir.join("a/sub/launcher"), dir.join("not/there")];
        assert!(check_choice(&a, &own).unwrap_err().contains("itself"));
        assert!(check_choice(&dir, &own).is_err() && check_choice(Path::new("/"), &own).is_err());
        assert!(check_choice(Path::new("/proc/self"), &own).is_err() && check_choice(&a.join("ok"), &own).is_err());
        assert_eq!(check_choice(&a.join("../b"), &own).unwrap(), b.canonicalize().unwrap());
        assert_eq!(std::fs::read_to_string(dir.join("secret")).unwrap(), "planted");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
