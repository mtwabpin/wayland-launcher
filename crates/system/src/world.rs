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
    /// The address of the system bus.
    pub bus: Option<String>,
}

impl World {
    pub fn current() -> World {
        let dir = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
        let home = dir("HOME").unwrap_or_else(|| "/".into());
        let below = |name: &str, usual: &str| dir(name).unwrap_or_else(|| home.join(usual));
        // Beside a session only: a launcher in a test, with a runtime folder of its own, must not find the bus of the computer.
        let text = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
        let session = dir("XDG_RUNTIME_DIR").is_some_and(|d| d.join("bus").exists());
        let usual = || session.then(|| "unix:path=/run/dbus/system_bus_socket".to_string());
        World {
            root: "/".into(),
            bus: text("DBUS_SYSTEM_BUS_ADDRESS").or_else(usual),
            config: below("XDG_CONFIG_HOME", ".config"),
            data: below("XDG_DATA_HOME", ".local/share"),
            state: below("XDG_STATE_HOME", ".local/state"),
            cache: below("XDG_CACHE_HOME", ".cache"),
            ask: Ask::new(launcher_apps::child_environment(&home)),
            home,
        }
    }

    #[cfg(test)]
    pub fn of(root: PathBuf) -> World {
        let home = root.join("home/me");
        let env = vec![("PATH".into(), std::env::join_paths([root.join("bin")]).unwrap())];
        World {
            config: home.join(".config"),
            data: home.join(".local/share"),
            state: home.join(".local/state"),
            cache: home.join(".cache"),
            ask: Ask::new(env),
            bus: None,
            root,
            home,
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
