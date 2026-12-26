//! A folder for one test, gone at its end.
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

pub struct Folder(PathBuf);

/// Tests run beside each other, and two of them may have the same name.
static NUMBER: AtomicU32 = AtomicU32::new(0);

impl Folder {
    pub fn new(name: &str) -> Folder {
        Folder::within(&std::env::temp_dir(), name)
    }
    /// In another place than usual.
    pub fn within(place: &Path, name: &str) -> Folder {
        let dir = place.join(format!("system-{}-{}-{name}", std::process::id(), NUMBER.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir_all(&dir).unwrap();
        Folder(dir)
    }
    pub fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    pub fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }
    /// A program that stands in for another one.
    pub fn script(&self, name: &str, text: &str) -> PathBuf {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Another process writes it: nobody can run a file while a process has it open for writing, and a test that starts a program
        // at this moment would hand it over.
        let mut write =
            Command::new("sh").args(["-c", "cat > \"$0\" && chmod 755 \"$0\""]).arg(&path).stdin(Stdio::piped()).spawn().unwrap();
        let sh = fs::canonicalize("/bin/sh").unwrap();
        write.stdin.take().unwrap().write_all(format!("#!{}\n{text}\n", sh.display()).as_bytes()).unwrap();
        assert!(write.wait().unwrap().success());
        path
    }
    /// A program that isn't a script. Nobody starts it.
    pub fn program(&self, name: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = self.file(name, "\x7fELF and so on");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }
    /// Both are paths in here.
    pub fn link(&self, to: &str, at: &str) {
        let at = self.path(at);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(self.path(to), at).unwrap();
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Folder {
    pub fn world(&self) -> crate::world::World {
        crate::world::World::of(self.0.clone())
    }
}

/// An entry of a log that is only in memory.
pub fn output() -> launcher_core::Output {
    use launcher_core::{Engine, Source, config::Config, store::Memory};
    let (engine, _events) = Engine::new(Config::default(), std::sync::Arc::new(Memory::default()), vec![]);
    engine.entry("test", Source::User)
}
