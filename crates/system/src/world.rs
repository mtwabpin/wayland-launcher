//! Where everything is that this crate reads. Tests have a world of their own.
use std::path::{Path, PathBuf};

pub struct World {
    /// "/"
    root: PathBuf,
    /// How many files were read.
    #[cfg(test)]
    pub reads: std::sync::atomic::AtomicUsize,
}

impl World {
    pub fn current() -> World {
        World::of("/".into())
    }
    pub fn of(root: PathBuf) -> World {
        World {
            root,
            #[cfg(test)]
            reads: Default::default(),
        }
    }

    /// "proc/uptime"
    pub fn at(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }
    /// A small file of the kernel or the system, or nothing.
    pub fn read(&self, path: &str) -> String {
        #[cfg(test)]
        self.reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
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
