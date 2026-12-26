//! The launcher's side of a worker process: start it, exchange messages, and always clean up. It trusts nothing that comes over
//! the socket.
use launcher_wire as wire;
use std::ffi::{CString, c_char, c_int, c_ulong, c_void};
use std::io::Error;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr::null;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// Memory for one worker, in MiB.
pub const MEMORY: u64 = 64;

/// Why a worker ended before it answered.
#[derive(Debug, Clone, PartialEq)]
pub enum End {
    /// The time was over, and the host killed it.
    TimeLimit,
    /// The user stopped it, or nobody wants the answer any more.
    Stopped,
    /// Something that is not a valid message.
    Protocol(&'static str),
    /// It would not start without its full sandbox.
    Refused(String),
    /// It died: exit code or signal.
    Exit(i32),
    Signal(i32),
}

/// Wakes up whoever waits for a worker.
pub struct Wake {
    stopped: AtomicBool,
    /// The page of this run is gone.
    closed: AtomicBool,
    fd: OwnedFd,
}

impl Wake {
    pub fn new() -> Result<Arc<Wake>, String> {
        // SAFETY: two numbers go in, and a new descriptor or -1 comes out.
        let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        check(fd, "eventfd")?;
        // SAFETY: `check` has let it through, so it is an open descriptor. It is new, and nobody else knows it.
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        Ok(Arc::new(Wake { stopped: AtomicBool::new(false), closed: AtomicBool::new(false), fd }))
    }
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Relaxed);
        self.ring();
    }
    pub fn ring(&self) {
        let one = 1u64;
        // SAFETY: the call reads 8 bytes, and that is the size of `one`.
        unsafe { libc::write(self.fd.as_raw_fd(), (&raw const one).cast(), 8) };
    }
    pub fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Relaxed)
    }
    /// The user has closed the page. The run may still finish what it is doing, see `Run::rest`.
    pub fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
        self.ring();
    }
    pub fn closed(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }
    /// Until then, or until somebody rings.
    pub fn sleep(&self, until: Instant) {
        let ms = until.saturating_duration_since(Instant::now()).as_micros().div_ceil(1000) as c_int;
        let mut fd = libc::pollfd { fd: self.fd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: `fd` is the one entry that the call is told of. It writes to its `revents`.
        if unsafe { libc::poll(&mut fd, 1, ms) } > 0 {
            self.calm();
        }
    }
    /// Readable after a ring, until `calm`.
    pub fn fd(&self) -> RawFd {
        self.fd.as_raw_fd()
    }
    pub fn calm(&self) {
        let mut n = 0u64;
        // SAFETY: the call writes at most 8 bytes, and that is the size of `n`.
        unsafe { libc::read(self.fd.as_raw_fd(), (&raw mut n).cast(), 8) };
    }
}

/// Starts workers from one thread that never ends. The kernel kills a worker when the thread that started it ends, so that none
/// outlives the launcher; a thread per run would take the workers that wait for their turn with it.
#[derive(Clone)]
pub struct Spawner(mpsc::Sender<Order>);

type Order = (&'static str, Option<Test>, mpsc::Sender<Result<Worker, String>>);

pub const GONE: &str = "the part that starts plugins has stopped";

/// Start a worker wrongly on purpose.
#[derive(Clone, Default)]
pub struct Test {
    /// Namespace flags to forget.
    pub forget: c_int,
    /// A seccomp filter that is there before the worker starts, to imitate a kernel without some feature.
    pub filter: Vec<libc::sock_filter>,
    /// The launcher was started with a hard limit of 0 for core dumps.
    pub no_core: bool,
}

impl Spawner {
    pub fn new(exe: &Path) -> Spawner {
        let (tx, rx) = mpsc::channel::<Order>();
        let exe = CString::new(exe.as_os_str().as_bytes()).unwrap_or_default();
        let run = move || {
            for (lang, test, answer) in rx {
                let _ = answer.send(Worker::start(&exe, lang, &test.unwrap_or_default()));
            }
        };
        std::thread::Builder::new().name("plugin-starter".into()).spawn(run).expect("a thread");
        Spawner(tx)
    }
    /// The kernel may take long, so don't wait for the answer without an end. A worker that comes when nobody waits any more is killed.
    pub fn order(&self, lang: &'static str) -> Result<mpsc::Receiver<Result<Worker, String>>, String> {
        self.with(lang, None)
    }
    #[cfg(feature = "testing")]
    pub fn spawn(&self, lang: &'static str) -> Result<Worker, String> {
        self.order(lang)?.recv().map_err(|e| e.to_string())?
    }
    #[cfg(feature = "testing")]
    pub fn spawn_wrongly(&self, lang: &'static str, test: Test) -> Result<Worker, String> {
        self.with(lang, Some(test))?.recv().map_err(|e| e.to_string())?
    }
    fn with(&self, lang: &'static str, test: Option<Test>) -> Result<mpsc::Receiver<Result<Worker, String>>, String> {
        let (tx, rx) = mpsc::channel();
        self.0.send((lang, test, tx)).map_err(|_| GONE)?;
        Ok(rx)
    }
}

pub struct Worker {
    pub pid: libc::pid_t,
    pidfd: OwnedFd,
    sock: OwnedFd,
    buf: Vec<u8>,
    dead: Option<End>,
    ready: bool,
}

/// Shared with the child between clone() and execve(), so it holds only prepared pointers.
struct Child {
    exe: *const c_char,
    argv: *const *const c_char,
    envp: *const *const c_char,
    sock: c_int,
    filter: libc::sock_fprog,
    no_core: bool,
    /// What went wrong, and at which step.
    errno: c_int,
    step: &'static str,
}

/// Runs in the new process on our memory while we wait (like vfork): raw system calls only.
extern "C" fn child_main(arg: *mut c_void) -> c_int {
    // SAFETY: `arg` is the `Child` in `Worker::start`. The thread there stands still until this process ends or its own program takes over,
    // so everything in `Child` is still there, and nobody else uses it.
    //
    // The other threads of the launcher go on, in the same memory. So nothing here takes memory or a lock: each function is a bare system
    // call in glibc, or like `sigemptyset` only writes to a variable of this function. `errno` is that of the waiting thread, which only
    // needs it when there is no child. Descriptors, signals and limits are copies that belong to this process, because `clone` got none of
    // the flags that share them.
    //
    // The addresses: `head` and `caps` are laid out as capget(2) says for this version, the other structs are those of the crate `libc`.
    // `sigset_t` is made of numbers, so all zeros is one. `argv` and `envp` end with a null pointer.
    unsafe {
        let c = &mut *(arg as *mut Child);
        let zero: c_ulong = 0; // prctl reads its numbers in this width.
        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as c_ulong);
        // Not zero: a crash handler that gets dumps through a pipe, as systemd's does, ignores the limit, except for the value 1. Where
        // the launcher itself was started with zero, this can't raise it, and what the worker does first has to be enough.
        let mut core = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        if c.no_core {
            libc::setrlimit(libc::RLIMIT_CORE, &core);
        }
        c.step = "read the limit for core dumps";
        if libc::getrlimit(libc::RLIMIT_CORE, &mut core) < 0 {
            c.errno = *libc::__errno_location();
            libc::_exit(127);
        }
        core.rlim_max = core.rlim_max.min(1);
        core.rlim_cur = core.rlim_max;
        c.step = "limit core dumps";
        if libc::setrlimit(libc::RLIMIT_CORE, &core) < 0 {
            c.errno = *libc::__errno_location();
            libc::_exit(127);
        }
        // Keep one capability across execve, inside our own user namespace, to build the empty root.
        const ADMIN: u32 = 1 << 21;
        let head: [u32; 2] = [0x2008_0522, 0];
        let caps = [ADMIN, ADMIN, ADMIN, 0, 0, 0];
        libc::syscall(libc::SYS_capset, &head, &caps);
        libc::prctl(libc::PR_CAP_AMBIENT, libc::PR_CAP_AMBIENT_RAISE as c_ulong, 21 as c_ulong, zero, zero);
        // Without this the worker would talk to whatever file of the launcher has that number.
        c.step = "hand over the socket";
        let there = if c.sock == wire::FD { libc::fcntl(c.sock, libc::F_SETFD, 0) } else { libc::dup2(c.sock, wire::FD) };
        if there < 0 {
            c.errno = *libc::__errno_location();
            libc::_exit(127);
        }
        // Signals come in again. A handler of the launcher would run here, in the wrong process and on the launcher's memory, so first there is
        // none any more; and what the launcher ignores, the worker shall not. The kernel refuses it for SIGKILL and SIGSTOP, which have none.
        // `libc::signal` would take a lock for SIGABRT, and that lock would be the launcher's.
        let default = [0u64; 4]; // The kernel's `struct sigaction`: SIG_DFL is 0, and no flags.
        for signal in 1..=64 {
            libc::syscall(libc::SYS_rt_sigaction, signal, &default, null::<c_void>(), size_of::<u64>());
        }
        let mut none: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut none);
        libc::sigprocmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
        if c.filter.len != 0 {
            libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1 as c_ulong, zero, zero, zero);
            libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER as c_ulong, &c.filter);
        }
        c.step = "start";
        libc::execve(c.exe, c.argv, c.envp);
        c.errno = *libc::__errno_location();
        libc::_exit(127)
    }
}

impl Worker {
    fn start(exe: &CString, lang: &str, test: &Test) -> Result<Worker, String> {
        let mut pair = [0; 2];
        let kind = libc::SOCK_STREAM | libc::SOCK_CLOEXEC;
        // SAFETY: the call writes two numbers, and `pair` has room for two.
        check(unsafe { libc::socketpair(libc::AF_UNIX, kind, 0, pair.as_mut_ptr()) }, "socketpair")?;
        // SAFETY: the call above has just opened both, and nobody else knows them.
        let [ours, theirs] = pair.map(|fd| unsafe { OwnedFd::from_raw_fd(fd) });

        let ids: Vec<String> = wire::namespace_ids()?.iter().map(u64::to_string).collect();
        let args = [lang.to_string(), MEMORY.to_string(), ids.join(",")].map(|s| CString::new(s).expect("no zero bytes"));
        let argv: Vec<*const c_char> = [exe].into_iter().chain(&args).map(|s| s.as_ptr()).chain([null()]).collect();
        let envp = [null()];

        let namespaces = libc::CLONE_NEWUSER
            | libc::CLONE_NEWNET
            | libc::CLONE_NEWNS
            | libc::CLONE_NEWPID
            | libc::CLONE_NEWIPC
            | libc::CLONE_NEWUTS
            | libc::CLONE_NEWCGROUP;
        let flags = libc::CLONE_VM | libc::CLONE_VFORK | libc::CLONE_PIDFD | libc::SIGCHLD | (namespaces & !test.forget);

        let mut child = Child {
            exe: exe.as_ptr(),
            argv: argv.as_ptr(),
            envp: envp.as_ptr(),
            sock: theirs.as_raw_fd(),
            filter: libc::sock_fprog { len: test.filter.len() as u16, filter: test.filter.as_ptr() as *mut libc::sock_filter },
            no_core: test.no_core,
            errno: 0,
            step: "",
        };
        let mut stack = Vec::<u128>::with_capacity(4096);
        let mut pidfd: c_int = -1;
        // SAFETY: `sigset_t` is made of numbers, so all zeros is one. `clone` wants the address behind the stack, which grows down: `stack`
        // has reserved 4096 times 16 bytes, and `child_main` needs little of that. With CLONE_VFORK this thread stands still until the
        // child no longer uses our memory (clone(2)). So `stack`, `child` and all that it points to stay where they are for as long, and
        // nobody else changes them. The kernel writes the new descriptor to `pidfd`. What the child may do: see `child_main`.
        let pid = unsafe {
            // No signal handler may run in the child while it shares our memory.
            let (mut all, mut old): (libc::sigset_t, libc::sigset_t) = std::mem::zeroed();
            libc::sigfillset(&mut all);
            libc::pthread_sigmask(libc::SIG_SETMASK, &all, &mut old);
            let top = stack.as_mut_ptr().add(4096).cast();
            let pid = libc::clone(child_main, top, flags, (&raw mut child).cast(), &mut pidfd as *mut c_int);
            let err = Error::last_os_error();
            libc::pthread_sigmask(libc::SIG_SETMASK, &old, std::ptr::null_mut());
            if pid < 0 {
                return Err(format!("no new process with its own namespaces: {err}"));
            }
            pid
        };
        // SAFETY: there is a child, so CLONE_PIDFD has written a new descriptor here, and nobody else knows it.
        let pidfd = unsafe { OwnedFd::from_raw_fd(pidfd) };
        let worker = Worker { pid, pidfd, sock: ours, buf: vec![], dead: None, ready: false };
        if child.errno != 0 {
            return Err(format!("{}: can't {}: {}", exe.to_string_lossy(), child.step, Error::from_raw_os_error(child.errno)));
        }
        Ok(worker)
    }

    /// Wait until the sandbox is closed and the language is there. The worker has seen no script yet. After `TimeLimit` it can be asked again.
    pub fn wait_ready(&mut self, until: Instant, wake: &Wake) -> Result<(), End> {
        if self.ready {
            return Ok(());
        }
        match self.next(Some(until), wake)? {
            Some((wire::READY, _)) => {
                self.ready = true;
                Ok(())
            }
            None => Err(End::TimeLimit), // Somebody rang.
            Some((wire::REFUSED, b)) => Err(End::Refused(String::from_utf8_lossy(&b).into())),
            _ => Err(End::Protocol("unexpected message")),
        }
    }

    /// The processor time it has used so far.
    pub fn used(&self) -> Duration {
        let (mut clock, mut t) = (0, libc::timespec { tv_sec: 0, tv_nsec: 0 });
        // The number of a process that ended stays taken until `kill` has waited for it.
        // SAFETY: the first call writes the number of a clock to `clock`, the second a `timespec` to `t`. The second only runs when there
        // is a number.
        let good = unsafe { libc::clock_getcpuclockid(self.pid, &mut clock) == 0 && libc::clock_gettime(clock, &mut t) == 0 };
        if good { Duration::new(t.tv_sec as u64, t.tv_nsec as u32) } else { Duration::ZERO }
    }

    /// The next message. None when someone rang `wake` without stopping it. Without a deadline it waits as long as the worker lives.
    pub fn next(&mut self, deadline: Option<Instant>, wake: &Wake) -> Result<Option<(u8, Vec<u8>)>, End> {
        loop {
            if self.buf.len() >= 4 {
                let len = u32::from_le_bytes(self.buf[..4].try_into().unwrap()) as usize;
                if len == 0 || len > wire::MAX_TO_HOST {
                    return Err(End::Protocol("bad length"));
                }
                if self.buf.len() >= 4 + len {
                    let rest = self.buf.split_off(4 + len);
                    let message = std::mem::replace(&mut self.buf, rest);
                    return Ok(Some((message[4], message[5..].to_vec())));
                }
            }
            if self.poll(libc::POLLIN, deadline, wake)? {
                return Ok(None);
            }
            let mut chunk = [0u8; 16 * 1024];
            // Plain recv: descriptors a worker tries to pass along are dropped by the kernel.
            // SAFETY: the call writes at most as many bytes as `chunk` has.
            let n = unsafe { libc::recv(self.sock.as_raw_fd(), chunk.as_mut_ptr().cast(), chunk.len(), libc::MSG_DONTWAIT) };
            match n {
                n if n > 0 => self.buf.extend_from_slice(&chunk[..n as usize]),
                n if n < 0 && Error::last_os_error().raw_os_error() == Some(libc::EAGAIN) => {}
                _ => return Err(self.how_it_died()),
            }
        }
    }

    /// Never blocks past the deadline, so a worker that stops reading cannot hang the launcher.
    pub fn write(&mut self, kind: u8, parts: &[&[u8]], deadline: Instant, wake: &Wake) -> Result<(), End> {
        let frame = wire::frame(kind, parts, wire::MAX_TO_WORKER).map_err(|_| End::Protocol("message too long"))?;
        let mut data = frame.as_slice();
        while !data.is_empty() {
            if self.poll(libc::POLLOUT, Some(deadline), wake)? {
                continue;
            }
            let flags = libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL;
            // SAFETY: the call reads as many bytes as `data` has.
            let n = unsafe { libc::send(self.sock.as_raw_fd(), data.as_ptr().cast(), data.len(), flags) };
            if n > 0 {
                data = &data[n as usize..];
            } else if Error::last_os_error().raw_os_error() != Some(libc::EAGAIN) {
                return Err(self.how_it_died());
            }
        }
        Ok(())
    }

    /// True when `wake` rang before the socket was ready.
    fn poll(&self, events: i16, deadline: Option<Instant>, wake: &Wake) -> Result<bool, End> {
        loop {
            if wake.stopped() {
                return Err(End::Stopped);
            }
            let left = deadline.map(|d| d.saturating_duration_since(Instant::now()));
            if left == Some(Duration::ZERO) {
                return Err(End::TimeLimit);
            }
            let ms = left.map_or(-1, |l| l.as_micros().div_ceil(1000) as c_int);
            let mut fds = [(self.sock.as_raw_fd(), events), (wake.fd.as_raw_fd(), libc::POLLIN)].map(|(fd, events)| libc::pollfd {
                fd,
                events,
                revents: 0,
            });
            // SAFETY: `fds` has the two entries that the call is told of. It writes to their `revents`.
            if unsafe { libc::poll(fds.as_mut_ptr(), 2, ms) } > 0 {
                if fds[1].revents != 0 {
                    wake.calm();
                    return if wake.stopped() { Err(End::Stopped) } else { Ok(true) };
                }
                return Ok(false);
            }
        }
    }

    /// The socket closed, so the worker is dead or dying: its own exit status counts.
    fn how_it_died(&mut self) -> End {
        let mut fd = libc::pollfd { fd: self.pidfd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: `fd` is the one entry that the call is told of. It writes to its `revents`.
        unsafe { libc::poll(&mut fd, 1, 1000) };
        self.kill()
    }

    /// Kill and wait. The worker is process 1 of its namespace, so nothing can outlive it.
    pub fn kill(&mut self) -> End {
        if let Some(end) = &self.dead {
            return end.clone();
        }
        let end = kill(&self.pidfd);
        self.dead = Some(end.clone());
        end
    }

    /// Which of the first 1024 descriptors are open in the worker, asked of the kernel.
    #[cfg(feature = "testing")]
    pub fn open_descriptors(&self) -> Vec<c_int> {
        // SAFETY: numbers go in, and out comes -1 or a descriptor that is new in this process, so that nobody else knows it.
        let copy = |n: &c_int| unsafe {
            let fd = libc::syscall(libc::SYS_pidfd_getfd, self.pidfd.as_raw_fd(), *n, 0) as c_int;
            assert!(fd >= 0 || Error::last_os_error().raw_os_error() == Some(libc::EBADF), "{}", Error::last_os_error());
            (fd >= 0).then(|| OwnedFd::from_raw_fd(fd)).is_some()
        };
        (0..1024).filter(copy).collect()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // One that is still starting may stand in the kernel, and dies only when it comes out. Whoever pressed Stop doesn't wait for that.
        if !self.ready
            && self.dead.is_none()
            && let Ok(fd) = self.pidfd.try_clone()
            && std::thread::Builder::new().spawn(move || kill(&fd)).is_ok()
        {
            return;
        }
        self.kill();
    }
}

fn kill(process: &OwnedFd) -> End {
    let fd = process.as_raw_fd();
    // SAFETY: `siginfo_t` is made of numbers, so all zeros is one. With null, the signal comes as if sent by kill(2). `waitid` writes one `siginfo_t`, and with WEXITED only about a process that ended, for which `si_status` is the right field (wait(2)). After an error it is still 0.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        libc::syscall(libc::SYS_pidfd_send_signal, fd, libc::SIGKILL, null::<c_void>(), 0);
        while libc::waitid(libc::P_PIDFD, fd as libc::id_t, &mut info, libc::WEXITED) < 0
            && Error::last_os_error().raw_os_error() == Some(libc::EINTR)
        {}
        let status = info.si_status();
        if info.si_code == libc::CLD_EXITED { End::Exit(status) } else { End::Signal(status) }
    }
}

fn check(rc: c_int, what: &str) -> Result<(), String> {
    if rc < 0 { Err(format!("{what}: {}", Error::last_os_error())) } else { Ok(()) }
}
