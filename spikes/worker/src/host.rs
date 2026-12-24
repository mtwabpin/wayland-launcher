//! The launcher's side: start a worker, answer its requests within the user's permissions, enforce limits,
//! and always clean up. It trusts nothing that comes over the socket.
use crate::{layer, now_ns, proto, sandbox};
use std::ffi::{CString, c_char, c_int, c_void};
use std::io::Error;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::null;

/// What the user allowed this plugin, and how much it may use.
pub struct Policy {
    pub folder: Option<PathBuf>,
    pub time_ms: u64,
    /// Extra time before the host ends the worker itself.
    pub grace_ms: u64,
    pub mem_mib: u64,
    pub max_output: usize,
    pub max_messages: usize,
    /// File bytes read for one run. Without it a plugin keeps the launcher busy until the time limit.
    pub max_read: usize,
}

impl Default for Policy {
    fn default() -> Self {
        Policy {
            folder: None,
            time_ms: 1000,
            grace_ms: 50,
            mem_mib: 64,
            max_output: 1024 * 1024,
            max_messages: 10_000,
            max_read: 16 * 1024 * 1024,
        }
    }
}

/// How to start a worker. Everything but `exe` and `lang` exists for the tests.
#[derive(Clone)]
pub struct Launch {
    pub exe: CString,
    pub lang: &'static str,
    /// The test build of the worker takes the layer list as an extra argument.
    pub hostile: bool,
    pub layers: u32,
    /// Descriptors to leak into the worker on purpose: (ours, number in the worker).
    pub leak: Vec<(c_int, c_int)>,
    /// Extra environment variables, passed only when the `clean` layer is off.
    pub env: Vec<CString>,
    /// Namespace flags to forget on purpose.
    pub forget: c_int,
    /// A seccomp filter installed before the worker starts, to imitate a kernel without some feature.
    pub filter: Vec<seccompiler::sock_filter>,
    pub extra_arg: Option<CString>,
}

impl Launch {
    pub fn new(exe: &Path, lang: &'static str) -> Launch {
        Launch {
            exe: CString::new(exe.as_os_str().as_bytes()).unwrap(),
            lang,
            hostile: false,
            layers: layer::ALL,
            leak: vec![],
            env: vec![],
            forget: 0,
            filter: vec![],
            extra_arg: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum End {
    /// The script finished.
    Done,
    /// The script stopped with an error.
    Failed,
    /// The worker noticed its own time limit.
    TimeLimit,
    /// The host's own clock ran out and it killed the worker.
    Killed,
    /// Too much output or too many messages.
    Flood,
    /// Something that is not a valid message.
    Protocol(&'static str),
    /// The worker would not start without its full sandbox.
    Refused,
    /// The worker died: exit code or signal.
    Exit(i32),
    Signal(i32),
}

/// Times in ns on the monotonic clock.
#[derive(Default, Clone)]
pub struct Times {
    pub spawn: u64,
    /// First instruction of the new process, after the kernel made the namespaces.
    pub child: u64,
    /// The new program is loaded.
    pub execed: u64,
    /// Worker: main, checks, root, limits, landlock, seccomp, engine.
    pub steps: [u64; 7],
    pub ready: u64,
    pub sent: u64,
    pub script_start: u64,
    pub script_end: u64,
    pub result: u64,
    pub reaped: u64,
}

pub struct Report {
    pub end: End,
    pub text: String,
    pub logs: Vec<String>,
    pub times: Times,
    /// Peak memory in KiB and processor time in ns, as counted by the kernel.
    pub peak_kib: u64,
    pub cpu: u64,
}

pub struct Worker {
    pub pid: libc::pid_t,
    pidfd: OwnedFd,
    sock: OwnedFd,
    buf: Vec<u8>,
    reaped: Option<End>,
    usage: (u64, u64),
    pub times: Times,
}

/// Shared with the child between clone() and execve(), so it holds only prepared pointers.
struct Child {
    exe: *const c_char,
    argv: *const *const c_char,
    envp: *const *const c_char,
    sock: c_int,
    leak: *const (c_int, c_int),
    leaks: usize,
    layers: u32,
    filter: libc::sock_fprog,
    started: u64,
    errno: c_int,
}

/// Runs in the new process on our memory while we wait (like vfork): raw system calls only.
extern "C" fn child_main(arg: *mut c_void) -> c_int {
    unsafe {
        let c = &mut *(arg as *mut Child);
        c.started = now_ns();
        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
        if c.layers & layer::ROOT != 0 {
            // Keep one capability across execve, inside our own user namespace, to build the empty root.
            const ADMIN: u32 = 1 << 21;
            let head: [u32; 2] = [0x2008_0522, 0];
            let caps = [ADMIN, ADMIN, ADMIN, 0, 0, 0];
            libc::syscall(libc::SYS_capset, &head, &caps);
            libc::prctl(libc::PR_CAP_AMBIENT, libc::PR_CAP_AMBIENT_RAISE, 21, 0, 0);
        }
        if c.layers & layer::RLIMIT == 0 {
            // Test runs without limits still may not hurt this machine.
            let cap = |w, n| libc::setrlimit(w, &libc::rlimit { rlim_cur: n, rlim_max: n });
            cap(libc::RLIMIT_AS, 1 << 30);
            cap(libc::RLIMIT_CPU, 20);
        }
        for i in 0..c.leaks {
            let (from, to) = *c.leak.add(i);
            libc::dup2(from, to);
        }
        if c.sock == proto::FD {
            libc::fcntl(c.sock, libc::F_SETFD, 0);
        } else {
            libc::dup2(c.sock, proto::FD);
        }
        let mut none: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut none);
        libc::sigprocmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
        if c.filter.len != 0 {
            libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0);
            libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &c.filter);
        }
        libc::execve(c.exe, c.argv, c.envp);
        c.errno = *libc::__errno_location();
        libc::_exit(127)
    }
}

impl Worker {
    pub fn spawn(l: &Launch, p: &Policy) -> Result<Worker, String> {
        let mut pair = [0; 2];
        let kind = libc::SOCK_STREAM | libc::SOCK_CLOEXEC;
        check(unsafe { libc::socketpair(libc::AF_UNIX, kind, 0, pair.as_mut_ptr()) }, "socketpair")?;
        let [ours, theirs] = pair.map(|fd| unsafe { OwnedFd::from_raw_fd(fd) });

        let ids: Vec<String> = sandbox::namespace_ids()?.iter().map(u64::to_string).collect();
        let mut args = vec![
            l.exe.clone(),
            CString::new(l.lang).unwrap(),
            CString::new(p.mem_mib.to_string()).unwrap(),
            CString::new(p.time_ms.to_string()).unwrap(),
            CString::new(ids.join(",")).unwrap(),
        ];
        if l.hostile {
            args.push(CString::new(l.layers.to_string()).unwrap());
        }
        args.extend(l.extra_arg.clone());
        let pointers = |v: &[CString]| -> Vec<*const c_char> {
            v.iter().map(|s| s.as_ptr()).chain([null()]).collect()
        };
        let argv = pointers(&args);
        let envp = pointers(if l.layers & layer::CLEAN == 0 { &l.env } else { &[] });

        let mut flags = libc::CLONE_VM | libc::CLONE_VFORK | libc::CLONE_PIDFD | libc::SIGCHLD;
        let namespaces = [
            (layer::USER, libc::CLONE_NEWUSER),
            (layer::NET, libc::CLONE_NEWNET),
            (layer::ROOT, libc::CLONE_NEWNS),
            (
                layer::PID,
                libc::CLONE_NEWPID | libc::CLONE_NEWIPC | libc::CLONE_NEWUTS | libc::CLONE_NEWCGROUP,
            ),
        ];
        for (l2, f) in namespaces {
            if l.layers & l2 != 0 {
                flags |= f;
            }
        }
        flags &= !l.forget;

        let mut child = Child {
            exe: l.exe.as_ptr(),
            argv: argv.as_ptr(),
            envp: envp.as_ptr(),
            sock: theirs.as_raw_fd(),
            leak: l.leak.as_ptr(),
            leaks: l.leak.len(),
            layers: l.layers,
            filter: libc::sock_fprog {
                len: l.filter.len() as u16,
                filter: l.filter.as_ptr() as *mut libc::sock_filter,
            },
            started: 0,
            errno: 0,
        };
        let mut stack = Vec::<u128>::with_capacity(4096);
        let mut pidfd: c_int = -1;
        let mut times = Times::default();
        let pid = unsafe {
            // No signal handler may run in the child while it shares our memory.
            let (mut all, mut old): (libc::sigset_t, libc::sigset_t) = std::mem::zeroed();
            libc::sigfillset(&mut all);
            libc::pthread_sigmask(libc::SIG_SETMASK, &all, &mut old);
            times.spawn = now_ns();
            let top = stack.as_mut_ptr().add(4096).cast();
            let arg = (&raw mut child).cast();
            let pid = libc::clone(child_main, top, flags, arg, &mut pidfd as *mut c_int);
            times.execed = now_ns();
            let err = Error::last_os_error();
            libc::pthread_sigmask(libc::SIG_SETMASK, &old, std::ptr::null_mut());
            if pid < 0 {
                return Err(format!("no new process with its own namespaces: {err}"));
            }
            pid
        };
        times.child = child.started;
        let worker = Worker {
            pid,
            pidfd: unsafe { OwnedFd::from_raw_fd(pidfd) },
            sock: ours,
            buf: Vec::new(),
            reaped: None,
            usage: (0, 0),
            times,
        };
        if child.errno != 0 {
            return Err(format!("execve: {}", Error::from_raw_os_error(child.errno)));
        }
        Ok(worker)
    }

    /// Wait until the sandbox is closed and the engine exists. The worker has seen no script yet.
    #[allow(clippy::result_large_err)]
    pub fn wait_ready(&mut self) -> Result<(), Report> {
        let deadline = now_ns() + 5_000_000_000;
        match self.next(deadline) {
            Ok((proto::READY, b)) if b.len() == 56 => {
                self.times.ready = now_ns();
                let mut last = self.times.spawn;
                for (i, c) in b.chunks(8).enumerate() {
                    last = reported(u64::from_le_bytes(c.try_into().unwrap()), last);
                    self.times.steps[i] = last;
                }
                Ok(())
            }
            Ok((proto::REFUSED, b)) => {
                Err(self.stop(End::Refused, String::from_utf8_lossy(&b).into(), vec![]))
            }
            Ok(_) => Err(self.stop(End::Protocol("unexpected message"), String::new(), vec![])),
            Err(end) => Err(self.stop(end, String::new(), vec![])),
        }
    }

    /// Run one script and end the worker, whatever happens.
    pub fn run(mut self, script: &[u8], p: &Policy) -> Report {
        if self.times.ready == 0
            && let Err(report) = self.wait_ready()
        {
            return report;
        }
        let mut logs: Vec<String> = Vec::new();
        let (mut bytes, mut messages, mut read) = (0, 0, 0);
        self.times.sent = now_ns();
        let deadline = self.times.sent + (p.time_ms + p.grace_ms) * 1_000_000;
        let first = proto::frame(proto::START, &[script])
            .map_err(|_| End::Failed)
            .and_then(|f| self.write(&f, deadline));
        if let Err(end) = first {
            return self.stop(end, "script not sent".into(), logs);
        }
        loop {
            let (kind, body) = match self.next(deadline) {
                Ok(m) => m,
                Err(end) => return self.stop(end, String::new(), logs),
            };
            messages += 1;
            bytes += body.len();
            if bytes > p.max_output || messages > p.max_messages {
                return self.stop(End::Flood, String::new(), logs);
            }
            let answer = match kind {
                proto::LOG => {
                    logs.push(String::from_utf8_lossy(&body).into());
                    continue;
                }
                proto::NOW => {
                    let since = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default();
                    Ok(since.as_secs_f64().to_le_bytes().to_vec())
                }
                proto::READ_FILE => {
                    let data = read_allowed(p.folder.as_deref(), &body);
                    read += data.as_ref().map_or(0, Vec::len);
                    if read > p.max_read {
                        return self.stop(End::Flood, String::new(), logs);
                    }
                    data
                }
                proto::DONE if body.len() >= 17 => {
                    let time = |i: usize| u64::from_le_bytes(body[i..i + 8].try_into().unwrap());
                    self.times.script_start = reported(time(1), self.times.sent);
                    self.times.script_end = reported(time(9), self.times.script_start);
                    let end = match body[0] {
                        proto::DONE_OK => End::Done,
                        proto::DONE_TIMEOUT => End::TimeLimit,
                        _ => End::Failed,
                    };
                    return self.stop(end, String::from_utf8_lossy(&body[17..]).into(), logs);
                }
                _ => return self.stop(End::Protocol("unknown message"), String::new(), logs),
            };
            let (flag, data) = match &answer {
                Ok(d) => (0, d.as_slice()),
                Err(e) => (1, e.as_bytes()),
            };
            let sent = proto::frame(proto::REPLY, &[&[flag], data])
                .map_err(|_| End::Protocol("answer too long"))
                .and_then(|f| self.write(&f, deadline));
            if let Err(end) = sent {
                return self.stop(end, String::new(), logs);
            }
        }
    }

    /// True once the worker is dead, waiting at most `ms`.
    pub fn is_dead(&self, ms: i32) -> bool {
        let mut fd = libc::pollfd { fd: self.pidfd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        unsafe { libc::poll(&mut fd, 1, ms) == 1 }
    }

    /// Which of the first 1024 descriptors are open in the worker, asked of the kernel.
    pub fn open_descriptors(&self) -> Vec<c_int> {
        let copy = |n: &c_int| unsafe {
            let fd = libc::syscall(libc::SYS_pidfd_getfd, self.pidfd.as_raw_fd(), *n, 0) as c_int;
            if fd < 0 && Error::last_os_error().raw_os_error() != Some(libc::EBADF) {
                panic!("pidfd_getfd: {}", Error::last_os_error());
            }
            (fd >= 0).then(|| OwnedFd::from_raw_fd(fd)).is_some()
        };
        (0..1024).filter(copy).collect()
    }

    fn poll(&self, events: i16, deadline: u64) -> Result<(), End> {
        loop {
            let left = deadline.saturating_sub(now_ns());
            if left == 0 {
                return Err(End::Killed);
            }
            let mut fd = libc::pollfd { fd: self.sock.as_raw_fd(), events, revents: 0 };
            if unsafe { libc::poll(&mut fd, 1, left.div_ceil(1_000_000) as c_int) } > 0 {
                return Ok(());
            }
        }
    }

    /// Never blocks past the deadline, so a worker that stops reading cannot hang the launcher.
    fn write(&self, mut data: &[u8], deadline: u64) -> Result<(), End> {
        while !data.is_empty() {
            self.poll(libc::POLLOUT, deadline)?;
            let flags = libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL;
            let n = unsafe {
                libc::send(self.sock.as_raw_fd(), data.as_ptr().cast(), data.len(), flags)
            };
            if n > 0 {
                data = &data[n as usize..];
            } else if Error::last_os_error().raw_os_error() != Some(libc::EAGAIN) {
                return Err(End::Exit(-1)); // It is gone. `stop` finds out why.
            }
        }
        Ok(())
    }

    fn next(&mut self, deadline: u64) -> Result<(u8, Vec<u8>), End> {
        loop {
            if self.buf.len() >= 4 {
                let len = u32::from_le_bytes(self.buf[..4].try_into().unwrap()) as usize;
                if len == 0 || len > proto::MAX {
                    return Err(End::Protocol("bad length"));
                }
                if self.buf.len() >= 4 + len {
                    let rest = self.buf.split_off(4 + len);
                    let message = std::mem::replace(&mut self.buf, rest);
                    return Ok((message[4], message[5..].to_vec()));
                }
            }
            self.poll(libc::POLLIN, deadline)?;
            let mut chunk = [0u8; 16 * 1024];
            // Plain recv: descriptors a worker tries to pass along are dropped by the kernel.
            let n = unsafe {
                let (p, len) = (chunk.as_mut_ptr().cast(), chunk.len());
                libc::recv(self.sock.as_raw_fd(), p, len, libc::MSG_DONTWAIT)
            };
            match n {
                n if n > 0 => self.buf.extend_from_slice(&chunk[..n as usize]),
                n if n < 0 && Error::last_os_error().raw_os_error() == Some(libc::EAGAIN) => {}
                _ => return Err(End::Exit(-1)),
            }
        }
    }

    /// Kill and wait. The worker is process 1 of its namespace, so nothing can outlive it.
    fn reap(&mut self) -> End {
        if let Some(end) = &self.reaped {
            return end.clone();
        }
        let end = unsafe {
            let fd = self.pidfd.as_raw_fd();
            let mut info: libc::siginfo_t = std::mem::zeroed();
            libc::syscall(libc::SYS_pidfd_send_signal, fd, libc::SIGKILL, null::<c_void>(), 0);
            // The system call also returns the usage, which the C function leaves out.
            let mut used: libc::rusage = std::mem::zeroed();
            let (kind, what) = (libc::P_PIDFD, libc::WEXITED);
            while libc::syscall(libc::SYS_waitid, kind, fd, &mut info, what, &mut used) < 0
                && Error::last_os_error().raw_os_error() == Some(libc::EINTR)
            {}
            let ns = |t: libc::timeval| (t.tv_sec * 1_000_000_000 + t.tv_usec * 1000) as u64;
            self.usage = (used.ru_maxrss as u64, ns(used.ru_utime) + ns(used.ru_stime));
            let status = info.si_status();
            if info.si_code == libc::CLD_EXITED { End::Exit(status) } else { End::Signal(status) }
        };
        self.times.reaped = now_ns();
        self.reaped = Some(end.clone());
        end
    }

    fn stop(&mut self, end: End, text: String, logs: Vec<String>) -> Report {
        self.times.result = now_ns();
        // The socket closed: the worker is already dead or dying, so its own exit status counts.
        let end = if end == End::Exit(-1) {
            self.is_dead(1000);
            self.reap()
        } else {
            self.reap();
            end
        };
        let (peak_kib, cpu) = self.usage;
        Report { end, text, logs, times: self.times.clone(), peak_kib, cpu }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.reap();
    }
}

/// A time the worker reports about itself, forced into the range from an earlier moment to now. A hostile
/// worker can still lie within it, but subtracting two of them can't go wrong.
fn reported(time: u64, earlier: u64) -> u64 {
    time.clamp(earlier, now_ns().max(earlier))
}

fn check(rc: c_int, what: &str) -> Result<(), String> {
    if rc < 0 { Err(format!("{what}: {}", Error::last_os_error())) } else { Ok(()) }
}

/// Read a file for a plugin, only from inside the folder the user granted. The kernel resolves the path
/// below that folder, so `..`, links and races cannot leave it.
fn read_allowed(folder: Option<&Path>, path: &[u8]) -> Result<Vec<u8>, String> {
    const LIMIT: usize = proto::MAX - 2;
    let denied = || "not allowed: outside the granted folder".to_string();
    let folder = folder.ok_or_else(|| "not allowed: no folder granted".to_string())?;
    let path = Path::new(std::ffi::OsStr::from_bytes(path));
    let relative = if path.is_absolute() {
        path.strip_prefix(folder).map_err(|_| denied())?
    } else {
        path
    };
    let folder = std::fs::File::open(folder).map_err(|e| e.to_string())?;
    let name = CString::new(relative.as_os_str().as_bytes()).map_err(|_| denied())?;
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    // O_NONBLOCK: a named pipe in the folder must not hang the launcher.
    how.flags = (libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NONBLOCK | libc::O_NOCTTY) as u64;
    how.resolve = libc::RESOLVE_BENEATH | libc::RESOLVE_NO_MAGICLINKS;
    let size = std::mem::size_of_val(&how);
    let dir = folder.as_raw_fd();
    let fd = unsafe { libc::syscall(libc::SYS_openat2, dir, name.as_ptr(), &how, size) } as c_int;
    if fd < 0 {
        let e = Error::last_os_error();
        return Err(if e.raw_os_error() == Some(libc::EXDEV) { denied() } else { e.to_string() });
    }
    let file = unsafe { std::fs::File::from_raw_fd(fd) };
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("not a regular file".into());
    }
    let mut data = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(file, LIMIT as u64 + 1), &mut data)
        .map_err(|e| e.to_string())?;
    if data.len() > LIMIT { Err("file too large".into()) } else { Ok(data) }
}
