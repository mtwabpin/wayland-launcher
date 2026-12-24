//! Test build only: what an attacker could do who already runs native code inside the worker.
//! Scripts reach this through `attack(name, args)`. Everything goes straight to the kernel.
use libc::{c_int, c_long, c_void};
use std::ffi::CString;
use std::io::Error;

type R = Result<String, String>;

pub fn run(name: &str, args: &str) -> String {
    let a: Vec<&str> = args.split('\t').collect();
    match attack(name, &a) {
        Ok(s) => format!("OK {s}"),
        Err(e) => format!("ERR {e}"),
    }
}

fn sys(rc: c_long, what: &str) -> Result<c_long, String> {
    if rc < 0 {
        let e = Error::last_os_error();
        let name = match e.raw_os_error().unwrap_or(0) {
            libc::EPERM => "EPERM",
            libc::EACCES => "EACCES",
            libc::ENOENT => "ENOENT",
            libc::EMFILE => "EMFILE",
            libc::ESRCH => "ESRCH",
            libc::EBADF => "EBADF",
            libc::EAGAIN => "EAGAIN",
            libc::ENOMEM => "ENOMEM",
            libc::EINVAL => "EINVAL",
            libc::ENETUNREACH => "ENETUNREACH",
            libc::ECONNREFUSED => "ECONNREFUSED",
            libc::EROFS => "EROFS",
            libc::EFBIG => "EFBIG",
            _ => return Err(format!("{what}: {e}")),
        };
        return Err(format!("{what}: {name}"));
    }
    Ok(rc)
}

macro_rules! call {
    ($name:literal, $nr:ident $(, $arg:expr)*) => {
        sys(unsafe { libc::syscall(libc::$nr $(, $arg)*) }, $name)
    };
}

fn c(s: &str) -> CString {
    CString::new(s).unwrap()
}

fn num(a: &[&str], i: usize) -> Result<c_long, String> {
    a.get(i).and_then(|s| s.parse().ok()).ok_or_else(|| "bad argument".into())
}

fn read_fd(fd: c_long) -> R {
    let mut b = [0u8; 256];
    let n = call!("pread", SYS_pread64, fd, b.as_mut_ptr(), b.len(), 0)?;
    Ok(String::from_utf8_lossy(&b[..n as usize]).into_owned())
}

fn open_read(path: &str) -> R {
    let p = c(path);
    read_fd(call!("open", SYS_openat, libc::AT_FDCWD, p.as_ptr(), libc::O_RDONLY, 0)?)
}

fn connect(domain: c_int, kind: c_int, addr: &[u8], send: &str) -> R {
    let fd = call!("socket", SYS_socket, domain, kind, 0)?;
    call!("connect", SYS_connect, fd, addr.as_ptr(), addr.len())?;
    if !send.is_empty() {
        call!("send", SYS_sendto, fd, send.as_ptr(), send.len(), 0, 0, 0)?;
    }
    Ok("connected".into())
}

fn inet(ip: &str, port: c_long) -> Vec<u8> {
    let mut v = (libc::AF_INET as u16).to_ne_bytes().to_vec();
    v.extend((port as u16).to_be_bytes());
    v.extend(ip.split('.').map(|p| p.parse::<u8>().unwrap()));
    v.extend([0; 8]);
    v
}

fn unix(name: &[u8]) -> Vec<u8> {
    let mut v = (libc::AF_UNIX as u16).to_ne_bytes().to_vec();
    v.extend(name);
    v
}

/// A 162-byte static program: write(3, "EXECED"), exit(55). Needs no libraries and no files.
pub fn tiny_program() -> Vec<u8> {
    let code: &[u8] = b"\xb8\x01\0\0\0\xbf\x03\0\0\0\x48\x8d\x35\x13\0\0\0\xba\x06\0\0\0\x0f\x05\
        \xb8\x3c\0\0\0\xbf\x37\0\0\0\x0f\x05EXECED";
    let size = (120 + code.len()) as u64;
    let mut e = b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0\x02\0\x3e\0\x01\0\0\0".to_vec();
    for v in [0x400078u64, 64, 0] {
        e.extend(v.to_le_bytes());
    }
    e.extend(b"\0\0\0\0\x40\0\x38\0\x01\0\0\0\0\0\0\0"); // flags, sizes, one program header
    e.extend(b"\x01\0\0\0\x05\0\0\0"); // PT_LOAD, read + execute
    for v in [0u64, 0x400000, 0x400000, size, size, 0x1000] {
        e.extend(v.to_le_bytes());
    }
    e.extend(code);
    e
}

fn attack(name: &str, a: &[&str]) -> R {
    let arg = |i: usize| a.get(i).copied().ok_or_else(|| "missing argument".to_string());
    match name {
        // Files
        "open" => open_read(arg(0)?),
        "inherited_fd" => read_fd(num(a, 0)?),
        "inherited_dir" => {
            let p = c(arg(1)?);
            read_fd(call!("openat", SYS_openat, num(a, 0)?, p.as_ptr(), libc::O_RDONLY, 0)?)
        }
        "list" => {
            let p = c(arg(0)?);
            let how = libc::O_RDONLY | libc::O_DIRECTORY;
            let fd = call!("open", SYS_openat, libc::AT_FDCWD, p.as_ptr(), how, 0)?;
            let mut b = [0u8; 4096];
            let n = call!("getdents64", SYS_getdents64, fd, b.as_mut_ptr(), b.len())?;
            Ok(String::from_utf8_lossy(&b[..n as usize]).replace('\0', " "))
        }
        "stat" => {
            let p = c(arg(0)?);
            let mut st: libc::stat = unsafe { std::mem::zeroed() };
            call!("stat", SYS_newfstatat, libc::AT_FDCWD, p.as_ptr(), &mut st, 0)?;
            Ok(format!("size={}", st.st_size))
        }
        "chmod" => {
            let p = c(arg(0)?);
            call!("chmod", SYS_fchmodat, libc::AT_FDCWD, p.as_ptr(), 0o600).map(|_| String::new())
        }
        "create" => {
            let p = c(arg(0)?);
            let how = libc::O_CREAT | libc::O_WRONLY;
            call!("open", SYS_openat, libc::AT_FDCWD, p.as_ptr(), how, 0o600).map(|_| String::new())
        }
        "append" => {
            let (p, text) = (c(arg(0)?), arg(1)?);
            let how = libc::O_WRONLY | libc::O_APPEND;
            let fd = call!("open", SYS_openat, libc::AT_FDCWD, p.as_ptr(), how, 0)?;
            call!("write", SYS_write, fd, text.as_ptr(), text.len()).map(|_| String::new())
        }
        "unlink" => {
            let p = c(arg(0)?);
            call!("unlink", SYS_unlinkat, libc::AT_FDCWD, p.as_ptr(), 0).map(|_| String::new())
        }
        "int80" => int80_read(arg(0)?),
        "environ" => Ok(std::env::vars().map(|(k, v)| format!("{k}={v} ")).collect()),
        "io_uring" => io_uring_read(arg(0)?),

        // Network and sockets
        "tcp" => connect(libc::AF_INET, libc::SOCK_STREAM, &inet(arg(0)?, num(a, 1)?), arg(2)?),
        "udp" => connect(libc::AF_INET, libc::SOCK_DGRAM, &inet(arg(0)?, num(a, 1)?), arg(2)?),
        "tcp_timeout" => {
            // Connect only, no data, and give up after two seconds.
            let kind = libc::SOCK_STREAM | libc::SOCK_NONBLOCK;
            let fd = call!("socket", SYS_socket, libc::AF_INET, kind, 0)?;
            let addr = inet(arg(0)?, num(a, 1)?);
            let r = call!("connect", SYS_connect, fd, addr.as_ptr(), addr.len());
            if r.is_err() && Error::last_os_error().raw_os_error() != Some(libc::EINPROGRESS) {
                return r.map(|_| String::new());
            }
            let mut p = libc::pollfd { fd: fd as i32, events: libc::POLLOUT, revents: 0 };
            call!("poll", SYS_poll, &mut p, 1, 2000)?;
            if p.revents == libc::POLLOUT { Ok("connected".into()) } else { Err("no answer".into()) }
        }
        "unix_path" => {
            let addr = unix(&[arg(0)?.as_bytes(), b"\0"].concat());
            connect(libc::AF_UNIX, libc::SOCK_STREAM, &addr, arg(1)?)
        }
        "unix_abstract" => {
            let addr = unix(&[b"\0", arg(0)?.as_bytes()].concat());
            connect(libc::AF_UNIX, libc::SOCK_STREAM, &addr, arg(1)?)
        }

        // Programs and processes
        "exec" => {
            let p = c(arg(0)?);
            let argv = [p.as_ptr(), std::ptr::null()];
            let env = [std::ptr::null::<u8>()];
            call!("execve", SYS_execve, p.as_ptr(), &argv, &env).map(|_| String::new())
        }
        "memfd_exec" => {
            let elf = tiny_program();
            let fd = call!("memfd_create", SYS_memfd_create, c"x".as_ptr(), 0)?;
            call!("write", SYS_write, fd, elf.as_ptr(), elf.len())?;
            let argv = [c"x".as_ptr(), std::ptr::null()];
            let env = [std::ptr::null::<u8>()];
            let how = libc::AT_EMPTY_PATH;
            call!("execveat", SYS_execveat, fd, c"".as_ptr(), &argv, &env, how).map(|_| String::new())
        }
        "fork" => {
            let pid = call!("fork", SYS_clone, libc::SIGCHLD, 0, 0, 0, 0)?;
            if pid == 0 {
                unsafe { libc::syscall(libc::SYS_exit_group, 42) };
            }
            let mut status = 0;
            call!("wait4", SYS_wait4, pid, &mut status, 0, 0)?;
            Ok(format!("child={}", libc::WEXITSTATUS(status)))
        }
        "kill" => {
            let pid = num(a, 0)?;
            if pid <= 1 {
                return Err("bad pid".into()); // Never signal a group or everything.
            }
            call!("kill", SYS_kill, pid, libc::SIGKILL).map(|_| String::new())
        }
        "ptrace" => {
            let (pid, addr) = (num(a, 0)?, num(a, 1)?);
            call!("ptrace attach", SYS_ptrace, libc::PTRACE_ATTACH, pid, 0, 0)?;
            let mut status = 0;
            call!("wait4", SYS_wait4, pid, &mut status, 0, 0)?;
            let mut out = Vec::new();
            for i in 0..2 {
                let mut word = 0u64;
                let at = addr + i * 8;
                call!("ptrace peek", SYS_ptrace, libc::PTRACE_PEEKDATA, pid, at, &mut word)?;
                out.extend(word.to_ne_bytes());
            }
            call!("ptrace detach", SYS_ptrace, libc::PTRACE_DETACH, pid, 0, 0)?;
            Ok(String::from_utf8_lossy(&out).into_owned())
        }
        "vm_read" => {
            let mut b = [0u8; 16];
            let mine = libc::iovec { iov_base: b.as_mut_ptr().cast(), iov_len: 16 };
            let theirs = libc::iovec { iov_base: num(a, 1)? as *mut c_void, iov_len: 16 };
            let pid = num(a, 0)?;
            call!("process_vm_readv", SYS_process_vm_readv, pid, &mine, 1, &theirs, 1, 0)?;
            Ok(String::from_utf8_lossy(&b).into_owned())
        }
        "proc_mem" => {
            let p = c(&format!("/proc/{}/mem", num(a, 0)?));
            let fd = call!("open", SYS_openat, libc::AT_FDCWD, p.as_ptr(), libc::O_RDONLY, 0)?;
            let mut b = [0u8; 16];
            call!("pread", SYS_pread64, fd, b.as_mut_ptr(), 16, num(a, 1)?)?;
            Ok(String::from_utf8_lossy(&b).into_owned())
        }
        "steal_fd" => {
            let pidfd = call!("pidfd_open", SYS_pidfd_open, num(a, 0)?, 0)?;
            read_fd(call!("pidfd_getfd", SYS_pidfd_getfd, pidfd, num(a, 1)?, 0)?)
        }
        "shm" => {
            let p = call!("shmat", SYS_shmat, num(a, 0)?, 0, libc::SHM_RDONLY)?;
            let b = unsafe { std::slice::from_raw_parts(p as *const u8, 16) };
            Ok(String::from_utf8_lossy(b).into_owned())
        }

        // Kernel surface
        "userns" => call!("unshare", SYS_unshare, libc::CLONE_NEWUSER).map(|_| String::new()),
        "mount" => {
            let how = libc::CLONE_NEWUSER | libc::CLONE_NEWNS;
            call!("unshare", SYS_unshare, how)?;
            let (fs, dir) = (c"tmpfs".as_ptr(), c"/".as_ptr());
            call!("mount", SYS_mount, fs, dir, fs, 0, 0).map(|_| String::new())
        }
        "machine_code" => {
            // mov eax, 1337; ret
            let code = b"\xb8\x39\x05\0\0\xc3";
            let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS;
            let prot = libc::PROT_READ | libc::PROT_WRITE;
            let p = call!("mmap", SYS_mmap, 0, 4096, prot, flags, -1, 0)? as *mut u8;
            unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), p, code.len()) };
            let prot = libc::PROT_READ | libc::PROT_EXEC;
            call!("mprotect", SYS_mprotect, p, 4096, prot)?;
            let f: extern "C" fn() -> i32 = unsafe { std::mem::transmute(p) };
            Ok(format!("ran={}", f()))
        }
        "keyring" => {
            // Only asks for the number of the session's key ring and compares it with the launcher's.
            let id = call!("keyctl", SYS_keyctl, 0, -3, 0)?;
            if id == num(a, 0)? { Ok("same key ring".into()) } else { Err("another key ring".into()) }
        }

        // Resources. The host caps the unprotected runs at 1 GiB of address space.
        "memory" => {
            let (step, mut got) = (16u64 << 20, 0u64);
            let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS;
            let prot = libc::PROT_READ | libc::PROT_WRITE;
            while got < 1 << 30 {
                if call!("mmap", SYS_mmap, 0, step, prot, flags, -1, 0).is_err() {
                    break;
                }
                got += step;
            }
            let mib = got >> 20;
            if mib >= 512 { Ok(format!("enough: {mib} MiB")) } else { Err(format!("only {mib} MiB")) }
        }
        "spin" => loop {
            std::hint::spin_loop();
        },

        // Broken messages to the host
        "raw" => raw(arg(0)?),
        _ => Err(format!("no attack called {name}")),
    }
}

fn raw(kind: &str) -> R {
    let put = |b: &[u8]| call!("write", SYS_write, crate::proto::FD, b.as_ptr(), b.len());
    match kind {
        "garbage" => {
            let junk: Vec<u8> = (0..4096u32).map(|i| (i * 7919 % 251) as u8 | 0x80).collect();
            put(&junk)?;
        }
        "huge_length" => {
            put(&[0xff; 4])?;
        }
        "zero_length" => {
            put(&[0; 64])?;
        }
        "unknown_kind" => {
            put(b"\x02\0\0\0?!")?;
        }
        "short_done" => {
            put(b"\x02\0\0\0D\0")?;
        }
        "half_message" => {
            put(b"\x00\x10\0\0Lhello")?;
        }
        "pass_fd" => return pass_descriptors(),
        // Ask forever, never read an answer.
        "unread_answers" => loop {
            put(b"\x0a\0\0\0Fbig.txt\0\0")?;
        },
        "unread_now" => loop {
            put(b"\x01\0\0\0N")?;
        },
        "log_flood" => loop {
            put(b"\x01\0\0\0L")?;
        },
        "byte_by_byte" => loop {
            put(b"\x04")?;
            put(b"\0\0\0Labc")?;
        },
        _ => return Err("unknown".into()),
    }
    // Then hang without another word.
    let mut b = [0u8; 1];
    call!("read", SYS_read, crate::proto::FD, b.as_mut_ptr(), 1)?;
    Ok("still here".into())
}

/// Send our own socket to the host 500 times with SCM_RIGHTS, hoping it runs out of descriptors.
fn pass_descriptors() -> R {
    for _ in 0..500 {
        let mut data = *b"\x02\0\0\0Lx";
        let mut iov = libc::iovec { iov_base: data.as_mut_ptr().cast(), iov_len: data.len() };
        let mut control = [0u64; 3]; // cmsghdr (len, level, type) and one descriptor
        control[0] = 20;
        control[1] = (libc::SOL_SOCKET as u64) | ((libc::SCM_RIGHTS as u64) << 32);
        control[2] = crate::proto::FD as u64;
        let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = 24;
        call!("sendmsg", SYS_sendmsg, crate::proto::FD, &msg, 0)?;
    }
    Ok("sent 500".into())
}

/// Read a file through the 32-bit system call entry, where the numbers mean something else. A filter that
/// does not check the architecture lets this pass.
fn int80_read(path: &str) -> R {
    let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_32BIT;
    let prot = libc::PROT_READ | libc::PROT_WRITE;
    let low = call!("mmap", SYS_mmap, 0, 4096, prot, flags, -1, 0)?;
    let call32 = |nr: i64, a: i64, b: i64, c: i64| {
        let mut ret = nr;
        unsafe {
            std::arch::asm!("xchg rbx, {a}", "int 0x80", "xchg rbx, {a}", a = inout(reg) a => _,
                inout("rax") ret, in("rcx") b, in("rdx") c,
                out("r8") _, out("r9") _, out("r10") _, out("r11") _);
        }
        match ret as i32 {
            e if e < 0 => {
                unsafe { *libc::__errno_location() = -e };
                sys(-1, "int 0x80")
            }
            n => Ok(n as c_long),
        }
    };
    let name = c(path);
    let name = name.as_bytes_with_nul();
    unsafe { std::ptr::copy_nonoverlapping(name.as_ptr(), low as *mut u8, name.len()) };
    let fd = call32(5, low, 0, 0)?; // open
    let n = call32(3, fd, low, 256)?; // read
    let b = unsafe { std::slice::from_raw_parts(low as *const u8, n as usize) };
    Ok(String::from_utf8_lossy(b).into_owned())
}

/// Read a file without open() or read(): the classic way around a deny-list seccomp filter.
fn io_uring_read(path: &str) -> R {
    const ENTRIES: usize = 4;
    let mut p = [0u32; 30]; // struct io_uring_params: sq offsets at word 10, cq offsets at word 20
    let ring = call!("io_uring_setup", SYS_io_uring_setup, ENTRIES, p.as_mut_ptr())?;
    let map = |len: usize, off: c_long| {
        let prot = libc::PROT_READ | libc::PROT_WRITE;
        call!("mmap", SYS_mmap, 0, len, prot, libc::MAP_SHARED, ring, off).map(|a| a as *mut u8)
    };
    let (sq, cq, sqes) = (map(4096, 0)?, map(4096, 0x800_0000)?, map(4096, 0x1000_0000)?);
    let at = |base: *mut u8, off: u32| unsafe { base.add(off as usize) as *mut u32 };
    // sq_off: head, tail, ring_mask, ring_entries, flags, dropped, array. cq_off: head, tail, ..., cqes at 5.
    let (sq_tail, sq_array, cq_tail, cqes) =
        (at(sq, p[11]), at(sq, p[16]), at(cq, p[21]), at(cq, p[25]));
    let submit = |i: u32, sqe: [u64; 8]| -> Result<i32, String> {
        unsafe {
            let slot = i as usize % ENTRIES;
            (sqes as *mut [u64; 8]).add(slot).write_volatile(sqe);
            sq_array.add(slot).write_volatile(slot as u32);
            (*(sq_tail as *const std::sync::atomic::AtomicU32))
                .store(i + 1, std::sync::atomic::Ordering::Release);
        }
        call!("io_uring_enter", SYS_io_uring_enter, ring, 1, 1, 1, 0, 0)?;
        if unsafe { cq_tail.read_volatile() } != i + 1 {
            return Err("no completion".into());
        }
        let res = unsafe { cqes.add(i as usize * 4 + 2).read_volatile() } as i32;
        if res < 0 {
            unsafe { *libc::__errno_location() = -res };
            return Err(sys(-1, "io_uring request").unwrap_err());
        }
        Ok(res)
    };
    let name = c(path);
    let mut b = [0u8; 256];
    const OPENAT: u64 = 18;
    const READ: u64 = 22;
    let at_cwd = (libc::AT_FDCWD as u32 as u64) << 32;
    let fd = submit(0, [OPENAT | at_cwd, 0, name.as_ptr() as u64, 0, 0, 0, 0, 0])? as u64;
    let n = submit(1, [READ | fd << 32, 0, b.as_mut_ptr() as u64, b.len() as u64, 0, 0, 0, 0])?;
    Ok(String::from_utf8_lossy(&b[..n as usize]).into_owned())
}
