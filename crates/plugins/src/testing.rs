//! For tests only: something happens at a moment that they couldn't hit otherwise, or the system has nothing left to give.
use std::process::Command;
use std::sync::Mutex;

type Action = Box<dyn Fn(&str) + Send>;
/// A search has taken a parked worker of this plugin, and nobody can stop it yet.
pub static TAKEN: Mutex<Option<Action>> = Mutex::new(None);

/// Instead of the ten seconds in which a plugin may `run` something after the user did something.
pub static SOON: Mutex<Option<std::time::Duration>> = Mutex::new(None);

pub(crate) fn taken(plugin: &str) {
    if let Some(action) = &*TAKEN.lock().unwrap() {
        action(plugin);
    }
}

/// Changes the database of the plugins behind the launcher's back.
pub fn sql(file: &std::path::Path, what: &str) {
    rusqlite::Connection::open(file).unwrap().execute_batch(what).unwrap();
}

/// As long as this lives, nobody else can write to the database, as if a launcher in another session did so all the time.
pub fn locked(file: &std::path::Path) -> impl Drop + use<> {
    let db = rusqlite::Connection::open(file).unwrap();
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    db
}

/// Runs the test with this name again as a process of its own, because it changes the limits of its whole process. True in that process.
pub fn alone(name: &str) -> bool {
    if std::env::var_os("ALONE").is_some() {
        return true;
    }
    let out = Command::new(std::env::current_exe().unwrap()).args([name, "--exact", "--nocapture"]).env("ALONE", "1").output().unwrap();
    let said = [out.stdout, out.stderr].map(|s| String::from_utf8_lossy(&s).into_owned()).concat();
    assert!(out.status.success() && said.contains("1 passed"), "{said}");
    false
}

/// This process gets no more than so much of something, until this is dropped.
pub struct Limit(libc::__rlimit_resource_t, libc::rlimit);

impl Limit {
    /// Nothing can be written to a file, as on a full disk.
    pub fn full_disk() -> Limit {
        // SAFETY: always sound. Without it such a write would end the process instead of giving an error.
        unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) };
        Limit::new(libc::RLIMIT_FSIZE, 0)
    }
    /// The system has no room for another thread.
    pub fn no_threads() -> Limit {
        let limit = Limit::new(libc::RLIMIT_NPROC, 1);
        assert!(std::thread::Builder::new().spawn(|| ()).is_err(), "the test itself doesn't work here");
        limit
    }
    /// No file can be opened, and nothing else that needs a number like one.
    pub fn no_files() -> Limit {
        Limit::new(libc::RLIMIT_NOFILE, 0)
    }
    fn new(what: libc::__rlimit_resource_t, most: u64) -> Limit {
        let mut before = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        // SAFETY: it only writes to the struct that it is given.
        assert_eq!(unsafe { libc::getrlimit(what, &mut before) }, 0);
        // SAFETY: it only reads the struct.
        assert_eq!(unsafe { libc::setrlimit(what, &libc::rlimit { rlim_cur: most, ..before }) }, 0);
        Limit(what, before)
    }
}

impl Drop for Limit {
    fn drop(&mut self) {
        // SAFETY: it only reads the struct.
        unsafe { libc::setrlimit(self.0, &self.1) };
    }
}
