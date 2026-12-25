//! Starting a program so that it has nothing to do with the launcher any more: own session, own parent, no open files or signals of ours.
use crate::env::Env;
use std::ffi::{CString, OsStr, OsString, c_char, c_uint};
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::null;

/// What to run. `program` is a full path, `args` starts with the program's own name as it was written.
pub struct Start<'a> {
    pub program: &'a Path,
    pub args: &'a [String],
    pub dir: &'a Path,
    pub env: Env,
}

/// Set by the start of the launcher itself. A program that got them would use up a token of ours, report to our service, or join our socket.
const OURS: &[&str] = &[
    "XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID", "GIO_LAUNCHED_DESKTOP_FILE", "GIO_LAUNCHED_DESKTOP_FILE_PID", "WAYLAND_SOCKET",
    "INVOCATION_ID", "JOURNAL_STREAM", "SYSTEMD_EXEC_PID", "MANAGERPID", "MANAGERPIDFDID", "NOTIFY_SOCKET", "LISTEN_FDS", "LISTEN_FDNAMES",
    "LISTEN_PID", "LISTEN_PIDFDID", "WATCHDOG_PID", "WATCHDOG_USEC", "MEMORY_PRESSURE_WATCH", "MEMORY_PRESSURE_WRITE",
    "CREDENTIALS_DIRECTORY", "RUNTIME_DIRECTORY", "STATE_DIRECTORY", "CACHE_DIRECTORY", "LOGS_DIRECTORY", "CONFIGURATION_DIRECTORY",
    "RUST_LOG", "RUST_BACKTRACE", // These describe the terminal or the shell that the launcher was started from.
    "COLUMNS", "LINES", "OLDPWD", "SHLVL", "_",
];

/// The environment for a program: the launcher's, without what is only meant for the launcher.
///
/// A package that must change a variable for the launcher, such as LD_LIBRARY_PATH, keeps the old value in LAUNCHER_ORIG_LD_LIBRARY_PATH (empty: it
/// wasn't set). It is put back here. In a development shell nobody does that, so there the libraries of the shell are left out.
pub fn environment(ours: &Env, dir: &Path, token: Option<&str>) -> Env {
    let all = &ours.0;
    let prefix = format!("{}_ORIG_", launcher_core::NAME.to_uppercase());
    fn after<'a>(prefix: &str, name: &'a OsStr) -> Option<&'a OsStr> {
        name.as_bytes().strip_prefix(prefix.as_bytes()).map(OsStr::from_bytes)
    }
    let dev_shell = all.iter().any(|(n, _)| n == "IN_NIX_SHELL");
    let drop = |name: &OsStr| {
        OURS.iter().any(|o| name == *o)
            || name.as_bytes().ends_with(b"_LAUNCH_TOKEN")
            || (dev_shell && (name == "LD_LIBRARY_PATH" || name == "LD_PRELOAD"))
            || name == "PWD"
            || all.iter().any(|(n, _)| after(&prefix, n) == Some(name))
    };
    let mut out: Vec<(OsString, OsString)> = all.iter().filter(|(n, _)| !drop(n) && after(&prefix, n).is_none()).cloned().collect();
    out.extend(all.iter().filter(|(_, v)| !v.is_empty()).filter_map(|(n, v)| Some((after(&prefix, n)?.to_owned(), v.clone()))));
    out.push(("PWD".into(), dir.into()));
    // A token with odd characters isn't one from a compositor.
    if let Some(token) = token.filter(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_graphic())) {
        out.extend(["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"].map(|n| (n.into(), token.into())));
    }
    Env(out)
}

#[derive(Debug)]
pub enum Failed {
    /// The working folder can't be used.
    Folder(io::Error),
    /// The system refused to run the program.
    Program(io::Error),
}

/// Runs the program and returns when it is running. It isn't our child, so there is nothing to wait for later.
/// `before` gets the process id while the program is still held back.
pub fn detached(start: &Start, before: impl FnOnce(i32)) -> Result<(), Failed> {
    let other = |e| Failed::Program(e);
    let c = |s: &OsStr| CString::new(s.as_bytes()).map_err(|e| other(e.into()));
    // Everything that needs memory comes before the fork: another thread may hold the lock of the allocator at that moment.
    let program = c(start.program.as_os_str())?;
    let args = start.args.iter().map(|a| c(a.as_ref())).collect::<Result<Vec<_>, _>>()?;
    let env = start.env.0.iter().map(|(name, value)| c(&[name.as_os_str(), value].join(OsStr::new("=")))).collect::<Result<Vec<_>, _>>()?;
    let dir = c(start.dir.as_os_str())?;
    let list = |all: &[CString]| -> Vec<*const c_char> { all.iter().map(|a| a.as_ptr()).chain([null()]).collect() };
    let (argv, envp) = (list(&args), list(&env));
    // And everything that can fail for want of descriptors: the child couldn't say so any more.
    let null = File::options().read(true).write(true).open("/dev/null").and_then(|f| above_stdio(f.into())).map_err(other)?;
    let (answer, tell) = pipe().map_err(other)?;
    let (wait, go) = pipe().map_err(other)?;
    let mut answer = File::from(answer);

    // SAFETY: the child is a copy of this process with only one thread, this one. A lock that another thread holds at this moment stays
    // closed in it for ever, so it may only do what needs none (fork(2), signal-safety(7)). `child` keeps to that.
    let middle = unsafe { libc::fork() };
    if middle == 0 {
        // SAFETY: this is the forked process. What it gets was made above and is still there, and `list` has put a null pointer at the end
        // of both lists.
        unsafe { child(null.as_raw_fd(), tell.as_raw_fd(), wait.as_raw_fd(), &program, &argv, &envp, &dir) }
    }
    let error = io::Error::last_os_error();
    drop(tell);
    if middle < 0 {
        return Err(other(error));
    }
    let mut status = 0;
    // SAFETY: the call writes one number, and `status` is one. It waits for exactly the process forked above, which ends at once.
    while unsafe { libc::waitpid(middle, &mut status, 0) } < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {}
    // First comes the process id. Then nothing until the program takes over and the pipe closes by itself, or the step that failed and the error.
    let mut number = || {
        let mut bytes = [0; 4];
        answer.read_exact(&mut bytes).ok().map(|()| i32::from_ne_bytes(bytes))
    };
    let Some(pid) = number() else { return Err(other(io::Error::other("the system didn't start it"))) };
    if pid > 0 {
        before(pid);
    }
    drop(go);
    match (number(), number()) {
        (Some(FOLDER), Some(e)) => Err(Failed::Folder(io::Error::from_raw_os_error(e))),
        (Some(_), Some(e)) => Err(other(io::Error::from_raw_os_error(e))),
        _ => Ok(()),
    }
}

const FOLDER: i32 = 1;
const PROGRAM: i32 = 2;

/// The child forks once more and ends, so that the program belongs to the system and not to us.
///
/// # Safety
/// Only for a process that was just forked: it closes all files and never comes back. `argv` and `envp` must end with a null pointer, and
/// everything before it must point to a C string that is still there.
unsafe fn child(
    null: RawFd,
    tell: RawFd,
    wait: RawFd,
    program: &CString,
    argv: &[*const c_char],
    envp: &[*const c_char],
    dir: &CString,
) -> ! {
    // SAFETY: nothing here takes memory or needs a lock of the launcher. All but two of these functions are on the list in
    // signal-safety(7). `syscall` goes straight to the kernel. `fork` was on that list, but POSIX no longer promises it. With glibc it
    // holds: the first fork has opened glibc's own locks again in this process, so the second finds none closed. What libraries registered
    // with pthread_atfork(3) runs again, too.
    //
    // The addresses: `say` passes the length of its list in bytes, `read` has room for the one byte that it asks for, a `sigset_t` is made
    // of numbers, so all zeros is one, and the C strings and lists are as this function demands.
    unsafe {
        let say = |numbers: &[i32]| {
            libc::write(tell, numbers.as_ptr().cast(), size_of_val(numbers));
        };
        let errno = || *libc::__errno_location();
        match libc::fork() {
            0 => {}
            -1 => {
                say(&[0, PROGRAM, errno()]);
                libc::_exit(1)
            }
            _ => libc::_exit(0),
        }
        libc::setsid();
        for fd in 0..3 {
            libc::dup2(null, fd);
        }
        // Close everything else now, except the two that close when the program takes over. Two starts at the same moment have copies of each other's
        // pipes, and would wait for each other.
        let (low, high) = (tell.min(wait) as c_uint, tell.max(wait) as c_uint);
        for (first, last) in [(3, low.saturating_sub(1)), (low + 1, high.saturating_sub(1)), (high + 1, c_uint::MAX)] {
            libc::syscall(libc::SYS_close_range, first, last, 0);
        }
        // Wait until the other end closes: the launcher is ready, or gone.
        say(&[libc::getpid()]);
        let mut nothing = 0_u8;
        libc::read(wait, (&raw mut nothing).cast(), 1);
        // Signals: nothing blocked, nothing ignored. Rust ignores SIGPIPE, and that would be inherited.
        for signal in 1..=64 {
            libc::signal(signal, libc::SIG_DFL);
        }
        let mut none = std::mem::zeroed();
        libc::sigemptyset(&mut none);
        libc::sigprocmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
        if libc::chdir(dir.as_ptr()) != 0 {
            say(&[FOLDER, errno()]);
            libc::_exit(1);
        }
        libc::execve(program.as_ptr(), argv.as_ptr(), envp.as_ptr());
        say(&[PROGRAM, errno()]);
        libc::_exit(1)
    }
}

/// Its two ends: to read and to write.
fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    // SAFETY: room for two descriptors, which belong to nobody else afterwards.
    let (read, write) = unsafe {
        if libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) != 0 {
            return Err(io::Error::last_os_error());
        }
        (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1]))
    };
    Ok((above_stdio(read)?, above_stdio(write)?))
}

/// If somebody closed stdin, stdout or stderr of the launcher, the next descriptors get their numbers. The child puts /dev/null there.
fn above_stdio(fd: OwnedFd) -> io::Result<OwnedFd> {
    if fd.as_raw_fd() > 2 {
        return Ok(fd);
    }
    // SAFETY: only numbers go in, and a new descriptor or -1 comes out.
    match unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 3) } {
        -1 => Err(io::Error::last_os_error()),
        // SAFETY: the call has just made this descriptor, and nobody else knows it.
        copy => Ok(unsafe { OwnedFd::from_raw_fd(copy) }),
    }
}

/// Terminals and what they want before the command, in the order we look for them.
#[rustfmt::skip]
const TERMINALS: &[(&str, &[&str])] = &[
    ("xdg-terminal-exec", &[]), ("ghostty", &["-e"]), ("kitty", &[]), ("foot", &[]), ("alacritty", &["-e"]), ("wezterm", &["start", "--"]),
    ("konsole", &["-e"]), ("ptyxis", &["--"]), ("kgx", &["--"]), ("gnome-terminal", &["--"]), ("xfce4-terminal", &["-x"]), ("xterm", &["-e"]),
];

/// The terminal's program and the arguments before the command. `wanted` comes from the settings: a name we know is enough there.
pub fn terminal(wanted: &[String], path: &[PathBuf]) -> Result<(PathBuf, Vec<String>), String> {
    let known = |name: &str| TERMINALS.iter().find(|t| t.0 == name).map(|t| t.1).unwrap_or_default();
    let with = |program: &str, args: &[&str]| std::iter::once(program).chain(args.iter().copied()).map(String::from).collect();
    if let Some(name) = wanted.first() {
        let file = crate::exec::find(name, path).map_err(|_| format!("the terminal from the settings, {name}, isn't installed"))?;
        let base = Path::new(name).file_name().and_then(|n| n.to_str()).unwrap_or_default();
        return Ok((file, if wanted.len() == 1 { with(name, known(base)) } else { wanted.to_vec() }));
    }
    let found = TERMINALS.iter().find_map(|(name, args)| Some((crate::exec::find(name, path).ok()?, with(name, args))));
    found.ok_or_else(|| "no terminal was found. Set one with `terminal` in the settings".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(list: &[(&str, &str)]) -> Env {
        Env(list.iter().map(|(n, v)| (n.into(), v.into())).collect())
    }

    #[test]
    fn passes_on_only_what_is_not_ours() {
        let ours = env(&[
            ("HOME", "/h"),
            ("LANG", ""),
            ("XDG_ACTIVATION_TOKEN", "old"),
            ("DESKTOP_STARTUP_ID", "old"),
            ("NOTIFY_SOCKET", "/n"),
            ("X_LAUNCH_TOKEN", "t"),
            ("LD_LIBRARY_PATH", "/ours"),
            ("LAUNCHER_ORIG_LD_LIBRARY_PATH", "/theirs"),
            ("GDK_BACKEND", "ours"),
            ("LAUNCHER_ORIG_GDK_BACKEND", ""),
            ("LD_PRELOAD", "/theirs.so"),
            ("PWD", "/ours"),
            ("COLUMNS", "80"),
        ]);
        let mut got = environment(&ours, Path::new("/h"), Some("new")).0;
        got.sort();
        let mut want = env(&[
            ("HOME", "/h"),
            ("LANG", ""),
            ("LD_LIBRARY_PATH", "/theirs"),
            ("LD_PRELOAD", "/theirs.so"),
            ("PWD", "/h"),
            ("XDG_ACTIVATION_TOKEN", "new"),
            ("DESKTOP_STARTUP_ID", "new"),
        ])
        .0;
        want.sort();
        assert_eq!(got, want);
        for bad in [None, Some(""), Some("a b"), Some("a\nb"), Some("\u{e9}")] {
            assert_eq!(environment(&env(&[]), Path::new("/"), bad).0, env(&[("PWD", "/")]).0);
        }
        let shell = env(&[("IN_NIX_SHELL", "impure"), ("LD_LIBRARY_PATH", "/shell")]);
        assert_eq!(environment(&shell, Path::new("/"), None).0, env(&[("IN_NIX_SHELL", "impure"), ("PWD", "/")]).0);
    }

    #[test]
    fn chooses_a_terminal() {
        let t = crate::testing::Folder::new("terminal");
        let path = [t.path("a"), t.path("b")];
        assert!(terminal(&[], &path).is_err());
        let (kitty, foot) = (t.script("b/kitty", ""), t.script("a/foot", ""));
        t.file("a/xdg-terminal-exec", "not a program");
        let list = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(terminal(&[], &path).unwrap(), (kitty, list(&["kitty"])));
        assert_eq!(terminal(&list(&["foot", "-a", "x"]), &path).unwrap(), (foot, list(&["foot", "-a", "x"])));
        let alacritty = t.script("c/alacritty", "").display().to_string();
        assert_eq!(terminal(std::slice::from_ref(&alacritty), &path).unwrap().1, list(&[&alacritty, "-e"]));
        assert!(terminal(&list(&["alacritty"]), &path).unwrap_err().contains("alacritty"));
    }
}
