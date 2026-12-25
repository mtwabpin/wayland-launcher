//! Notices changes in folders.
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::inotify::{CreateFlags, Reader, WatchFlags, add_watch, init, remove_watch};
use rustix::io::Errno;
use std::collections::BTreeSet;
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Editors write in several steps. Wait until this long nothing happened, but not for ever.
const QUIET: Duration = Duration::from_millis(100);
const LONGEST: Duration = Duration::from_secs(2);

/// Call `changed` once at the start and then after changes directly in these folders, not in folders below them. A folder that doesn't
/// exist yet is waited for. Asks `folders` again after each change, and ends when `changed` returns false. Whoever wants to know about a
/// file watches its folder, because most programs replace a file instead of changing it.
pub fn folders(
    name: &str,
    folders: impl Fn() -> Vec<PathBuf> + Send + 'static,
    mut changed: impl FnMut() -> bool + Send + 'static,
) -> io::Result<()> {
    let fd = init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?;
    let run = move || {
        let mut watched = BTreeSet::new();
        loop {
            // First watch and then look, so that no change falls in between.
            watched = watch(&fd, &folders(), &watched);
            if !changed() || events(&fd, None).is_err() {
                return;
            }
            let start = Instant::now();
            while start.elapsed() < LONGEST && events(&fd, Some(QUIET)).is_ok_and(|some| some) {}
        }
    };
    std::thread::Builder::new().name(name.into()).spawn(run).map(drop)
}

fn watch(fd: &OwnedFd, folders: &[PathBuf], before: &BTreeSet<i32>) -> BTreeSet<i32> {
    let flags = WatchFlags::CREATE
        | WatchFlags::CLOSE_WRITE
        | WatchFlags::MOVED_TO
        | WatchFlags::MOVED_FROM
        | WatchFlags::DELETE
        | WatchFlags::DELETE_SELF
        | WatchFlags::MOVE_SELF
        | WatchFlags::ONLYDIR;
    // The same folder gets the same number again.
    let now =
        folders.iter().filter_map(|f| f.ancestors().find(|f| f.is_dir())).filter_map(|f: &Path| add_watch(fd, f, flags).ok()).collect();
    for old in before.difference(&now) {
        let _ = remove_watch(fd, *old);
    }
    now
}

/// Wait for events and take them all out. False when the time is over.
fn events(fd: &OwnedFd, limit: Option<Duration>) -> Result<bool, Errno> {
    let limit = limit.map(|l| Timespec { tv_sec: l.as_secs() as i64, tv_nsec: l.subsec_nanos() as _ });
    loop {
        match poll(&mut [PollFd::new(fd, PollFlags::IN)], limit.as_ref()) {
            Ok(0) => return Ok(false),
            Ok(_) => break,
            Err(Errno::INTR) => {}
            Err(e) => return Err(e),
        }
    }
    let mut space = [MaybeUninit::uninit(); 4096];
    let mut reader = Reader::new(fd, &mut space);
    loop {
        match reader.next() {
            Ok(_) | Err(Errno::INTR) => {}
            Err(Errno::AGAIN) => return Ok(true),
            Err(e) => return Err(e),
        }
    }
}
