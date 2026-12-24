//! Wakes the main loop from other threads and from signals.
use rustix::event::{EventfdFlags, eventfd};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

#[derive(Clone)]
pub struct Wake(Arc<OwnedFd>);

/// Someone asked the process to end.
static QUIT: AtomicBool = AtomicBool::new(false);
static SIGNAL_FD: AtomicI32 = AtomicI32::new(-1);

impl Wake {
    pub fn new() -> Result<Wake, String> {
        let fd = eventfd(0, EventfdFlags::NONBLOCK | EventfdFlags::CLOEXEC).map_err(|e| e.to_string())?;
        SIGNAL_FD.store(fd.as_raw_fd(), Ordering::Relaxed);
        // SAFETY: the handler only stores a flag and writes to a file descriptor, both allowed in one.
        unsafe {
            for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
                libc::signal(signal, on_signal as *const () as libc::sighandler_t);
            }
        }
        Ok(Wake(Arc::new(fd)))
    }
    pub fn wake(&self) {
        let _ = rustix::io::write(&*self.0, &1u64.to_ne_bytes());
    }
    pub fn clear(&self) {
        let _ = rustix::io::read(&*self.0, &mut [0u8; 8][..]);
    }
    pub fn fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
    pub fn quit(&self) {
        QUIT.store(true, Ordering::Relaxed);
        self.wake();
    }
    pub fn quitting() -> bool {
        QUIT.load(Ordering::Relaxed)
    }
}

extern "C" fn on_signal(_: libc::c_int) {
    QUIT.store(true, Ordering::Relaxed);
    // SAFETY: the descriptor lives as long as the process.
    unsafe { libc::write(SIGNAL_FD.load(Ordering::Relaxed), 1u64.to_ne_bytes().as_ptr().cast(), 8) };
}
