//! Runs a program for a plugin that may: a named one, with a list of arguments and never a shell line. It has all the user's rights.
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The longest output of each kind.
const LIMIT: usize = 1 << 20;

pub struct Job {
    pub program: String,
    pub args: Vec<String>,
    pub input: String,
    pub folder: Option<PathBuf>,
    pub timeout: Duration,
}

pub struct Done {
    /// None: a signal ended it.
    pub code: Option<i32>,
    pub out: String,
    pub err: String,
}

/// Programs that run whatever they are given. A plugin that may start one of these can do everything the user can.
pub fn runs_anything(program: &str) -> bool {
    let stem = program.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-');
    // Each of ours: “launcher run” takes any line.
    stem.starts_with(launcher_core::NAME)
        || [
            "sh", "bash", "zsh", "fish", "dash", "ksh", "nu", "env", "sudo", "doas", "su", "pkexec", "python", "node", "deno", "bun",
            "perl", "ruby", "lua", "php", "awk", "gawk", "find", "xargs", "make", "just", "nix", "nix-shell", "ssh", "systemd-run",
            "docker", "podman", "tmux", "screen", "vim", "nvim", "emacs", "gdb", "busybox", "nohup", "timeout", "setsid", "watch",
            "script", "git",
        ]
        .contains(&stem)
}

fn find(program: &str) -> Result<PathBuf, String> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    // An empty or relative entry means the current folder. Never start something from there.
    let folders = std::env::split_paths(&path).filter(|p| p.is_absolute());
    let runs = |p: &PathBuf| {
        use std::os::unix::fs::PermissionsExt;
        p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    folders.map(|f| f.join(program)).find(runs).ok_or_else(|| format!("{program} isn't installed"))
}

/// Has it ended? It stays a zombie, so that its number stays its own.
fn ended(process: i32) -> bool {
    // SAFETY: `siginfo_t` is made of numbers, so all zeros is one.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    // SAFETY: the call writes one `siginfo_t`, and `info` is one.
    let r = unsafe { libc::waitid(libc::P_PID, process as u32, &mut info, libc::WEXITED | libc::WNOHANG | libc::WNOWAIT) };
    // SAFETY: this field is set when the process has ended, and still 0 when it hasn't (wait(2)).
    r < 0 || unsafe { info.si_pid() } != 0
}

/// `stopped` is asked every few milliseconds.
pub fn run(job: &Job, stopped: impl Fn() -> bool) -> Result<Done, String> {
    let mut command = Command::new(find(&job.program)?);
    command.arg0(&job.program).args(&job.args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0);
    if let Some(f) = job.folder.clone().or_else(|| std::env::var_os("HOME").map(PathBuf::from)).filter(|f| f.is_dir()) {
        command.current_dir(f);
    }
    // It ends with the launcher, also when that crashes. The kernel looks at the thread that started it, and this one stays until the end.
    let launcher = std::process::id();
    // SAFETY: this runs in the new process, a copy with only one thread. A lock that another thread held at the fork stays closed there for
    // ever, also the one for memory. Nothing here needs one: `prctl` is a bare system call in glibc, `getppid` is on the list in
    // signal-safety(7), and neither error takes memory, because the first is only the number in `errno` and the second only a kind.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL as libc::c_ulong) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::getppid() as u32 != launcher { Err(std::io::ErrorKind::BrokenPipe.into()) } else { Ok(()) }
        });
    }
    let mut child = command.spawn().map_err(|e| format!("{}: {e}", job.program))?;
    let group = child.id() as i32;

    let (mut stdin, input) = (child.stdin.take().expect("piped"), job.input.clone());
    std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    fn collect(from: impl Read + Send + 'static) -> std::sync::mpsc::Receiver<(Vec<u8>, bool)> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut data = vec![];
            let _ = from.take(LIMIT as u64 + 1).read_to_end(&mut data);
            let full = data.len() > LIMIT;
            let _ = tx.send((data, full));
        });
        rx
    }
    let (out, err) = (collect(child.stdout.take().expect("piped")), collect(child.stderr.take().expect("piped")));

    let end = Instant::now() + job.timeout;
    let (mut o, mut e, mut done) = (None, None, false);
    let result = loop {
        o = o.or_else(|| out.try_recv().ok());
        e = e.or_else(|| err.try_recv().ok());
        if [&o, &e].into_iter().flatten().any(|(_, full)| *full) {
            break Err(format!("{} wrote more than {} MB and was stopped", job.program, LIMIT >> 20));
        }
        done = done || ended(group);
        if done && o.is_some() && e.is_some() {
            break Ok(());
        }
        if stopped() || Instant::now() > end {
            break Err(format!("{} took longer than {} s and was stopped", job.program, job.timeout.as_secs()));
        }
        std::thread::sleep(Duration::from_millis(3));
    };
    // The whole group, also when the program itself is done: nothing it started stays behind. Before `wait`, because after it the number
    // can belong to somebody else.
    // SAFETY: two numbers. That the first still means our group is said above.
    unsafe { libc::kill(-group, libc::SIGKILL) };
    let status = child.wait().ok();
    result?;
    let text = |d: Option<(Vec<u8>, bool)>| String::from_utf8_lossy(&d.unwrap_or_default().0).into_owned();
    Ok(Done { code: status.and_then(|s| s.code()), out: text(o), err: text(e) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(program: &str, args: &[&str]) -> Job {
        Job {
            program: program.into(),
            args: args.iter().map(|a| a.to_string()).collect(),
            input: String::new(),
            folder: None,
            timeout: Duration::from_millis(400),
        }
    }

    #[test]
    fn runs_and_stops() {
        let d = run(&job("echo", &["a b", "$HOME", ";", "id"]), || false).unwrap();
        assert_eq!((d.code, d.out.as_str()), (Some(0), "a b $HOME ; id\n"));
        let d = run(&Job { input: "through".into(), ..job("cat", &[]) }, || false).unwrap();
        assert_eq!(d.out, "through");
        assert_eq!(run(&job("false", &[]), || false).unwrap().code, Some(1));
        let start = Instant::now();
        assert!(run(&job("sleep", &["5"]), || false).err().unwrap().contains("longer"));
        // A child that keeps the pipe open doesn't hold us up, and is gone afterwards.
        assert!(run(&job("sh", &["-c", "sleep 5 & sleep 5"]), || false).is_err());
        assert!(run(&job("sleep", &["5"]), || true).is_err());
        // One that lets go of the pipe ends with the program that started it.
        let mark = std::env::temp_dir().join(format!("exec-{}", std::process::id()));
        let line = format!("(sleep 0.2; echo here > {}) >/dev/null 2>&1 &", mark.display());
        assert_eq!(run(&job("sh", &["-c", &line]), || false).unwrap().code, Some(0));
        std::thread::sleep(Duration::from_millis(400));
        assert!(!mark.exists());
        assert!(run(&job("yes", &[]), || false).err().unwrap().contains("more than"));
        assert!(start.elapsed() < Duration::from_secs(3));
        assert!(run(&job("no-such-program", &[]), || false).err().unwrap().contains("installed"));
        assert!(runs_anything("python3.12") && runs_anything("bash") && !runs_anything("ls"));
        let name = launcher_core::NAME;
        assert!(runs_anything(name) && runs_anything(&format!("{name}-ui")));
    }
}
