//! Files for a plugin, only inside the folders the user chose. The kernel resolves each path below such a folder, so `..`, links and
//! changes in between cannot leave it.
use std::ffi::{CString, OsStr, OsString};
use std::fs::File;
use std::io::{Error, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};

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
    // SAFETY: it holds only numbers, so all zeros is a valid one. `libc` lets nobody write it with its fields, because it may get more.
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    // O_NONBLOCK: a named pipe in the folder must not hang the launcher. O_PATH opens nothing, and doesn't take it.
    let more = if flags & libc::O_PATH == 0 { libc::O_NONBLOCK | libc::O_NOCTTY } else { 0 };
    how.flags = (flags | libc::O_CLOEXEC | more) as u64;
    how.mode = mode as u64;
    how.resolve = resolve;
    let size = std::mem::size_of_val(&how);
    // SAFETY: the kernel only reads: `name`, which ends with a zero, and as many bytes of `how` as it has. Both live until it is done. A
    // `folder` that isn't open would only be an error.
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
    // SAFETY: not below 0, so it is an open descriptor. It is new, and nobody else knows it.
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// The chosen folder this path is in: opened, its own path, and the rest of the path. A path that doesn't start with / is in the first
/// folder.
fn place<'a>(folders: &'a [PathBuf], path: &'a str) -> Result<(File, &'a Path, &'a Path), String> {
    let path = Path::new(path);
    let first = folders.first().ok_or("no folder was chosen for this plugin yet")?;
    let (folder, rest) = if path.is_absolute() {
        folders.iter().find_map(|f| Some((f, path.strip_prefix(f).ok()?))).ok_or_else(outside)?
    } else {
        (first, path)
    };
    let rest = if rest.as_os_str().is_empty() { Path::new(".") } else { rest };
    // The path had no links when the user chose the folder. With one it could lead to the code of another plugin now.
    Ok((open(libc::AT_FDCWD, folder, libc::O_RDONLY | libc::O_DIRECTORY, 0, libc::RESOLVE_NO_SYMLINKS)?, folder, rest))
}

/// Names that begin with a dot aren't there for a plugin, whatever links lead to them: settings, keys and what git runs. Every error about
/// one is the same, or a plugin could find out which there are.
fn open_seen(open: &File, folder: &Path, rest: &Path, flags: i32, path: &str) -> Result<File, String> {
    let seen = |file: &File| real(file).is_some_and(|p| p.strip_prefix(folder).is_ok_and(|p| hidden(p).is_none()));
    let result = open_beneath(open, rest, flags, 0);
    let shown = match &result {
        Ok(file) => seen(file),
        // As far as there is something.
        Err(_) => rest.ancestors().find_map(|p| open_beneath(open, p, libc::O_PATH, 0).ok()).is_none_or(|f| seen(&f)),
    };
    let dots = rest.components().any(|c| matches!(c, Component::Normal(n) if n.as_bytes().starts_with(b".")));
    if dots || !shown { Err(format!("{path}: there is no such file or folder")) } else { result }
}
fn hidden(path: &Path) -> Option<&OsStr> {
    path.iter().find(|part| part.as_bytes().starts_with(b"."))
}

pub fn read(folders: &[PathBuf], path: &str) -> Result<String, String> {
    let (open, folder, rest) = place(folders, path)?;
    let file = open_seen(&open, folder, rest, libc::O_RDONLY, path)?;
    whole(file, path, LIMIT).map(text)
}

/// A file that the user has chosen for a plugin just now: its name and its text. That is all the plugin gets, once, wherever the file is.
pub fn chosen(path: &Path) -> Result<serde_json::Value, String> {
    let name = path.file_name().map(|n| launcher_core::entry::clean(&n.to_string_lossy())).unwrap_or_default();
    let (tx, rx) = std::sync::mpsc::channel();
    let own = path.to_path_buf();
    // On a thread of its own: a disk that doesn't answer must not hold the page for ever.
    std::thread::spawn(move || {
        let read = || {
            // Opening a named pipe would wait for its other end.
            let file = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY).open(&own);
            let data = whole(file.map_err(|e| format!("{}: {e}", own.display()))?, &own.display().to_string(), LIMIT)?;
            String::from_utf8(data).map_err(|_| format!("{} isn't a text", own.display()))
        };
        tx.send(read())
    });
    let text = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .map_err(|_| format!("{} can't be read: it takes too long", path.display()))??;
    Ok(serde_json::json!({ "name": name, "text": text }))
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
    /// Also one that can't be read, or a link to nothing.
    pub fn has_manifest(&self) -> bool {
        let found = rustix::fs::statat(&self.0, "plugin.toml", rustix::fs::AtFlags::SYMLINK_NOFOLLOW);
        !matches!(found, Err(rustix::io::Errno::NOENT))
    }
    /// Like any file of a plugin it can be a link, a pipe, or without end.
    pub fn manifest(&self) -> Result<String, String> {
        let name = "plugin.toml";
        String::from_utf8(read_all(&self.0, name, 100 << 10)?).map_err(|_| format!("{name} isn't UTF-8 text"))
    }
    pub fn code(&self, name: &str) -> Result<String, String> {
        read_all(&self.0, name, 1 << 20).map(text)
    }
    /// The window finds out what is really in it.
    pub fn picture(&self, name: &str) -> Result<Vec<u8>, String> {
        let ending = Path::new(name).extension().and_then(OsStr::to_str).unwrap_or_default().to_ascii_lowercase();
        if !["png", "jpg", "jpeg", "webp", "gif"].contains(&ending.as_str()) {
            return Err(format!("{name}: a picture is a png, jpg, webp or gif file"));
        }
        read_all(&self.0, name, LIMIT)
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

fn read_all(folder: &File, name: &str, limit: usize) -> Result<Vec<u8>, String> {
    whole(open_beneath(folder, Path::new(name), libc::O_RDONLY, 0)?, name, limit)
}
fn whole(file: File, path: &str, limit: usize) -> Result<Vec<u8>, String> {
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
    let (open, folder, rest) = place(folders, path)?;
    let dir = open_seen(&open, folder, rest, libc::O_RDONLY | libc::O_DIRECTORY, path)?;
    // Through the descriptor, so that nobody can put another folder in its place.
    let entries = std::fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd())).map_err(|e| e.to_string())?;
    let mut all: Vec<Found> = entries
        .flatten()
        .filter(|e| hidden(Path::new(&e.file_name())).is_none())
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

/// Write a whole file: first beside it, then in its place, so that a crash never leaves half of it, and another name of the old file keeps
/// the old text. Never a program, or something that starts one.
pub fn write(folders: &[PathBuf], path: &str, text: &str) -> Result<(), String> {
    let (open, folder, rest) = place(folders, path)?;
    let name = match rest.components().next_back() {
        Some(Component::Normal(n)) if !path.ends_with('/') => n,
        _ => return Err(format!("{path}: this isn't the name of a file")),
    };
    let parent = rest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let dir = open_seen(&open, folder, parent, libc::O_RDONLY | libc::O_DIRECTORY, path)?;
    let ending = Path::new(name).extension().and_then(OsStr::to_str).unwrap_or_default();
    if hidden(Path::new(name)).is_some() || ending.eq_ignore_ascii_case("desktop") {
        return Err(format!("not allowed: {path}: files that begin with a dot or end in .desktop can start programs"));
    }
    let c = |s: &OsStr| CString::new(s.as_bytes()).map_err(|_| outside());
    let to = c(name)?;
    // What is there already keeps its rights. Links, pipes and folders are left alone.
    // SAFETY: it holds only numbers, so all zeros is a valid one.
    let mut old: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `dir` is open, `to` ends with a zero, and `old` has room for all that is written there. It is read only after a success.
    let mode = if unsafe { libc::fstatat(dir.as_raw_fd(), to.as_ptr(), &mut old, libc::AT_SYMLINK_NOFOLLOW) } == 0 {
        if old.st_mode & libc::S_IFMT != libc::S_IFREG {
            return Err(format!("{path}: not a regular file"));
        }
        old.st_mode & 0o777
    } else {
        0o644
    };
    let draft = format!(".{}.{}-{}", name.to_string_lossy(), std::process::id(), text.len());
    let draft = Path::new(&draft);
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW;
    let mut file = open_beneath(&dir, draft, flags, mode & !0o111)?;
    let from = c(draft.as_os_str())?;
    // FAT knows no difference between programs and other files.
    let marked = file.metadata().is_ok_and(|m| m.mode() & 0o111 != 0);
    let mut result = if marked {
        Err("not allowed: this disk marks every file as a program".into())
    } else if mode & 0o111 != 0 {
        Err("not allowed: it is a program".into())
    } else {
        file.write_all(text.as_bytes()).map_err(|e| e.to_string())
    };
    // SAFETY: here and below, `dir` is open, and both names end with a zero and live until the call is done.
    if result.is_ok() && unsafe { libc::renameat(dir.as_raw_fd(), from.as_ptr(), dir.as_raw_fd(), to.as_ptr()) } < 0 {
        result = Err(Error::last_os_error().to_string());
    }
    if result.is_err() {
        // SAFETY: see above.
        unsafe { libc::unlinkat(dir.as_raw_fd(), from.as_ptr(), 0) };
    }
    result.map_err(|e| format!("{path}: {e}"))
}

/// Can the user give this folder to a plugin? Not one that holds the launcher's own files or lies in them: with those a plugin could
/// give itself more rights. That rules out the whole home folder too.
pub fn check_choice(user: &User, folder: &Path, own: &[PathBuf], write: bool) -> Result<PathBuf, String> {
    let real = apart(folder, own)?;
    user.fit(&real, write)?;
    Ok(real)
}

/// The real path of a folder that has nothing to do with these and the system's.
pub fn apart(folder: &Path, own: &[PathBuf]) -> Result<PathBuf, String> {
    let real = folder.canonicalize().map_err(|e| format!("{}: {e}", folder.display()))?;
    if !real.is_dir() {
        return Err(format!("{} isn't a folder", folder.display()));
    }
    if ["/proc", "/sys", "/dev", "/etc"].iter().any(|p| real.starts_with(p)) {
        return Err(format!("{} belongs to the system", folder.display()));
    }
    if own.iter().any(|o| near(&existing(o), &real)) {
        let name = launcher_core::NAME;
        return Err(format!(
            "{} can't be given to a plugin, because it holds files of {name} itself. Choose a folder inside it",
            folder.display()
        ));
    }
    Ok(real)
}

/// Where the user keeps programs, settings and data.
#[derive(Default)]
pub struct User {
    home: Option<PathBuf>,
    path: Vec<PathBuf>,
    config: Option<PathBuf>,
    /// For settings, data, state and caches, and the one for the session.
    bases: Vec<PathBuf>,
    /// The settings of the whole computer, which are often a link into the home.
    system: PathBuf,
}

impl User {
    pub fn now() -> User {
        User::new(|name| std::env::var_os(name), "/etc/nixos".into())
    }
    /// `var`: the environment.
    pub fn new(var: impl Fn(&str) -> Option<OsString>, system: PathBuf) -> User {
        let set = |name: &str| var(name).map(PathBuf::from).filter(|p| p.is_absolute());
        let home = set("HOME");
        let base = |name: &str, usual: &str| set(name).or_else(|| Some(home.as_ref()?.join(usual)));
        let config = base("XDG_CONFIG_HOME", ".config");
        let bases = [
            config.clone(),
            base("XDG_DATA_HOME", ".local/share"),
            base("XDG_STATE_HOME", ".local/state"),
            base("XDG_CACHE_HOME", ".cache"),
            set("XDG_RUNTIME_DIR"),
        ];
        let path = std::env::split_paths(&var("PATH").unwrap_or_default()).filter(|p| p.is_absolute()).collect();
        User { path, config, bases: bases.into_iter().flatten().collect(), system, home }
    }

    /// Can a plugin have this folder at all? Nothing that it writes may start by itself, or instead of a program. Asked again before each
    /// run, because the user's links can change, and a yes can be older than this rule. `real`: without links.
    pub fn fit(&self, real: &Path, write: bool) -> Result<(), String> {
        let no = |why: String| {
            Err(format!("{} can't be given to a plugin{}: {why}", real.display(), if write { " that changes files" } else { "" }))
        };
        if let Some(part) = hidden(real) {
            return no(format!("“{}” begins with a dot, and such folders hold settings and keys", part.display()));
        }
        if !write {
            return Ok(());
        }
        let near = |p: &Path| near(&existing(p), real);
        if self.home.as_ref().is_some_and(|h| existing(h).starts_with(real)) {
            return no("it holds your whole home folder".into());
        }
        if let Some(p) = self.path.iter().find(|p| near(p)) {
            return no(format!("the programs that you start by name are in {}", p.display()));
        }
        if let Some(p) = self.bases.iter().find(|p| near(p)) {
            return no(format!("all programs keep their settings and data in {}", p.display()));
        }
        // Settings that somebody keeps in a folder of their own, with links to them where the programs look. In the home only links that
        // begin with a dot: ~/Documents may well lead to another disk.
        let links = |folder: Option<&Path>, all: bool| {
            let entries = folder.and_then(|f| std::fs::read_dir(f).ok()).into_iter().flatten().flatten();
            entries
                .filter(move |e| e.file_type().is_ok_and(|t| t.is_symlink()) && (all || hidden(Path::new(&e.file_name())).is_some()))
                .map(|e| e.path())
        };
        let services = self.config.as_ref().map(|c| c.join("systemd/user"));
        // What the computer is built from runs as root, so one link more is followed there.
        let system = links(Some(&self.system), true).chain([self.system.clone()]);
        let linked = links(self.home.as_deref(), false).chain(links(self.config.as_deref(), true)).chain(links(services.as_deref(), true));
        match linked.chain(system).find(|l| near(l)) {
            Some(l) => no(format!("{} leads there", l.display())),
            None => Ok(()),
        }
    }
}

/// Is one of them in the other? Both without links.
pub fn near(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

/// Its real path, as far as it exists. A link that leads nowhere yet counts as the place that it leads to.
pub fn existing(path: &Path) -> PathBuf {
    fn follow(path: &Path, links: u32) -> PathBuf {
        path.canonicalize().unwrap_or_else(|_| match (path.read_link(), path.parent(), path.file_name()) {
            (Ok(to), Some(p), _) if links > 0 => follow(&p.join(to), links - 1),
            (_, Some(p), Some(n)) => follow(p, links).join(n),
            _ => path.into(),
        })
    }
    follow(path, 40)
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
        // SAFETY: the path ends with a zero and lives until the call is done.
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
        assert!(check_choice(&User::default(), &a, &own, false).unwrap_err().contains("itself"));
        assert!(
            check_choice(&User::default(), &dir, &own, false).is_err()
                && check_choice(&User::default(), Path::new("/"), &own, false).is_err()
        );
        assert!(
            check_choice(&User::default(), Path::new("/proc/self"), &own, false).is_err()
                && check_choice(&User::default(), &a.join("ok"), &own, false).is_err()
        );
        assert_eq!(check_choice(&User::default(), &a.join("../b"), &own, false).unwrap(), b.canonicalize().unwrap());
        assert_eq!(std::fs::read_to_string(dir.join("secret")).unwrap(), "planted");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
