//! Where everything is that this crate reads. Tests have a world of their own.
use crate::ask::Ask;
use std::path::{Path, PathBuf};

pub struct World {
    /// "/"
    root: PathBuf,
    pub home: PathBuf,
    pub config: PathBuf,
    pub data: PathBuf,
    pub state: PathBuf,
    pub cache: PathBuf,
    pub ask: Ask,
    /// How many files were read.
    #[cfg(test)]
    pub reads: std::sync::atomic::AtomicUsize,
}

impl World {
    pub fn current() -> World {
        let dir = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
        let home = dir("HOME").unwrap_or_else(|| "/".into());
        let below = |name: &str, usual: &str| dir(name).unwrap_or_else(|| home.join(usual));
        World {
            root: "/".into(),
            config: below("XDG_CONFIG_HOME", ".config"),
            data: below("XDG_DATA_HOME", ".local/share"),
            state: below("XDG_STATE_HOME", ".local/state"),
            cache: below("XDG_CACHE_HOME", ".cache"),
            ask: Ask::ours(home.clone()),
            home,
            #[cfg(test)]
            reads: Default::default(),
        }
    }

    #[cfg(test)]
    pub fn of(root: PathBuf) -> World {
        let home = root.join("home/me");
        World {
            config: home.join(".config"),
            data: home.join(".local/share"),
            state: home.join(".local/state"),
            cache: home.join(".cache"),
            ask: Ask::only_in(root.join("bin")),
            root,
            home,
            reads: Default::default(),
        }
    }

    /// "proc/uptime"
    pub fn at(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }
    pub fn store(&self) -> PathBuf {
        self.at("nix/store")
    }
    /// A small file of the kernel or the system, or nothing.
    pub fn read(&self, path: &str) -> String {
        #[cfg(test)]
        self.reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        read(&self.at(path))
    }
    /// For the user to read: "~/.config".
    pub fn short(&self, path: &Path) -> String {
        let text = match path.strip_prefix(&self.home) {
            Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => path.display().to_string(),
        };
        launcher_core::entry::clean(&text)
    }
}

/// The first part of a file. Those of the kernel have no size, and one that never ends mustn't fill the memory.
pub fn read(file: &Path) -> String {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let mut text = vec![];
    // Without waiting, in case it is a pipe.
    let flags = rustix::fs::OFlags::NONBLOCK.bits() as i32;
    if let Ok(file) = std::fs::OpenOptions::new().read(true).custom_flags(flags).open(file) {
        let _ = file.take(1 << 20).read_to_end(&mut text);
    }
    String::from_utf8_lossy(&text).into_owned()
}
