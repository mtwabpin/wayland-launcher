//! Where everything is that this crate reads. Tests have a world of their own.
use std::path::{Path, PathBuf};

pub struct World {
    /// "/"
    root: PathBuf,
    /// The address of the system bus.
    pub bus: Option<String>,
}

impl World {
    pub fn current() -> World {
        // Beside a session only: a launcher in a test, with a runtime folder of its own, must not find the bus of the computer.
        let text = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
        let session = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).is_some_and(|d| d.is_absolute() && d.join("bus").exists());
        let usual = || session.then(|| "unix:path=/run/dbus/system_bus_socket".to_string());
        World { root: "/".into(), bus: text("DBUS_SYSTEM_BUS_ADDRESS").or_else(usual) }
    }

    #[cfg(test)]
    pub fn of(root: PathBuf) -> World {
        World { root, bus: None }
    }

    /// "proc/uptime"
    pub fn at(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }
    /// A small file of the kernel or the system, or nothing.
    pub fn read(&self, path: &str) -> String {
        read(&self.at(path))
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
