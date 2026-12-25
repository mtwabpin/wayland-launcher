//! "$ command": runs it with the user's shell and streams its output into the log.
use crate::ansi::Parser;
use launcher_core::Output;
use launcher_core::engine::MAX_LINES;
use launcher_core::entry::{Block, Line};
use rustix::event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd, poll};
use rustix::fs::{MemfdFlags, OFlags, fcntl_getfl, fcntl_setfl, memfd_create};
use rustix::io::{Errno, ioctl_fionread};
use rustix::pipe::{PipeFlags, SpliceFlags, fcntl_setpipe_size, pipe_with, splice, tee};
use rustix::process::{Pid, PidfdFlags, Signal, kill_process, kill_process_group, pidfd_open, setsid};
use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{Seek, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// After a polite request to end, a command gets this long.
const PATIENCE: Duration = Duration::from_secs(2);
/// When the shell has ended but something it started still holds the output open: wait this long for more, and at most `LAST_WORDS`.
const SILENCE: Duration = Duration::from_millis(100);
const LAST_WORDS: Duration = Duration::from_millis(500);
/// Read at most this much before the lines are handed on.
const ROUND: usize = 1 << 20;

pub struct Shell {
    program: PathBuf,
    home: PathBuf,
    running: Mutex<Running>,
}

/// Each command by the process that leads its session. Nobody reaps that process while it is listed, so its number stays its own.
#[derive(Default)]
struct Running {
    leaders: Vec<Pid>,
    /// The launcher is ending: nothing may start any more.
    over: bool,
}

impl Default for Shell {
    fn default() -> Shell {
        let runs = |p: &PathBuf| p.is_absolute() && p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
        let refuses = |p: &PathBuf| p.file_name().is_some_and(|n| n == "nologin" || n == "false");
        let program = std::env::var_os("SHELL").map(PathBuf::from).filter(|p| runs(p) && !refuses(p));
        let home = std::env::home_dir().filter(|p| p.is_dir());
        Shell::new(program.unwrap_or_else(|| "/bin/sh".into()), home.unwrap_or_else(|| "/".into()))
    }
}

impl Shell {
    pub fn new(program: PathBuf, home: PathBuf) -> Shell {
        Shell { program, home, running: Mutex::default() }
    }

    /// The launcher ends now. Commands were already asked to stop, so what is still there gets killed.
    pub fn end(&self) {
        let mut running = self.running.lock().unwrap();
        running.over = true;
        for _ in 0..20 {
            running.leaders.retain(|leader| signal_all(*leader, Some(Signal::KILL)));
            if running.leaders.is_empty() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn run(&self, command: &str, input: Option<&str>, out: &Output) -> Result<(), String> {
        if command.is_empty() {
            return Err("Type a command after the $, for example: $ ls".into());
        }
        let broken = |e: std::io::Error| format!("The command couldn't be started: {e}");
        let stopped = Arc::new(eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).map_err(|e| broken(e.into()))?);
        let (mut pipe, stdout, stderr) = Pipe::new().map_err(broken)?;

        let mut cmd = apart(&self.program, &self.home);
        cmd.arg("-c").arg(command).stdin(stdin(input).map_err(broken)?).stdout(stdout).stderr(stderr);
        // There is no terminal: nothing may open a pager or ask a question there.
        cmd.env("TERM", "xterm-256color").env("GIT_TERMINAL_PROMPT", "0");
        cmd.envs(["PAGER", "GIT_PAGER", "MANPAGER", "SYSTEMD_PAGER"].map(|name| (name, "cat")));
        remember_children();
        let mut child = cmd.spawn().map_err(|e| format!("{} couldn't be started: {e}", self.program.display()))?;
        drop(cmd); // It holds the writing ends of the pipe.

        // The child stays unreaped until the end of this function, so that its number can't be given to another process.
        let leader = Pid::from_child(&child);
        {
            let mut running = self.running.lock().unwrap();
            running.leaders.push(leader);
            if running.over {
                signal_all(leader, Some(Signal::KILL));
            }
        }
        let ended = pidfd_open(leader, PidfdFlags::empty()).map_err(|e| broken(e.into()))?;
        let guard = Guard::new(leader);
        let signal = stopped.clone();
        out.on_stop(move || {
            let _ = rustix::io::write(&*signal, &1u64.to_ne_bytes());
        });

        let mut view = View::new(out);
        let mut exited: Option<Instant> = None;
        let mut heard = Instant::now();
        let mut stopping: Option<Instant> = None;
        loop {
            let mut wait = view.until_next();
            if exited.is_some() || stopping.is_some() {
                wait = Some(wait.unwrap_or(SILENCE).min(Duration::from_millis(20)));
            }
            pipe.wait(&[(&ended, exited.is_none()), (&stopped, stopping.is_none())], wait);
            let now = Instant::now();
            if exited.is_none() && readable(&ended) {
                exited = Some(now); // What it wrote before that is in the pipe by now.
            }
            let news = pipe.read(&mut view);
            if news {
                heard = now;
            }
            if news || view.waiting {
                view.show(now);
            }
            if stopping.is_none() && out.stopped() {
                stopping = Some(now);
                signal_all(leader, Some(Signal::TERM));
                signal_all(leader, Some(Signal::CONT)); // A paused program can't end.
            }
            match (stopping, exited) {
                (Some(since), _) => {
                    if !signal_all(leader, None) {
                        break;
                    }
                    if now - since > PATIENCE {
                        signal_all(leader, Some(Signal::KILL));
                    }
                    if now - since > PATIENCE * 2 {
                        break; // Stuck in the kernel, on a dead network drive for example.
                    }
                }
                (None, Some(since)) => {
                    if !pipe.open || now - heard.max(since) > SILENCE || now - since > LAST_WORDS {
                        break;
                    }
                }
                (None, None) => {}
            }
        }
        view.show(view.next);
        guard.dismiss();
        pipe.leave_open();
        self.running.lock().unwrap().leaders.retain(|l| *l != leader);
        if exited.is_none() && !readable(&ended) {
            std::thread::spawn(move || child.wait());
            return Err("The command doesn't react, not even to being killed".into());
        }
        ending(child.wait().map_err(|e| format!("Nobody knows how the command ended: {e}"))?)
    }
}

/// A program that gets nothing of the launcher by accident: not its terminal, open files, ignored signals, or the variables meant for it alone.
fn apart(program: &Path, folder: &Path) -> Command {
    let mut cmd = Command::new(program);
    cmd.current_dir(folder).env_clear().envs(launcher_apps::child_environment(folder));
    let before = || {
        // SAFETY: they get numbers and no addresses, and change only the process they are called in, which is the new one.
        unsafe {
            for signal in 1..=64 {
                libc::signal(signal, libc::SIG_DFL);
            }
            // They close when the program takes over. The standard library needs one of them until then, to hear if that failed.
            if libc::syscall(libc::SYS_close_range, 3, libc::c_uint::MAX, libc::CLOSE_RANGE_CLOEXEC) != 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(setsid().map(drop)?)
    };
    // SAFETY: `before` runs between fork and exec, in a copy of the launcher that has only this one thread. A lock that another thread held
    // there stays closed for ever, so `before` takes no memory and calls only what is allowed at this point: `signal` and `setsid` are in
    // the list of signal-safety(7), and `syscall` only calls the kernel. The errors hold a number.
    unsafe { cmd.pre_exec(before) };
    cmd
}

/// Whoever started the launcher may have left SIGCHLD ignored. Then the system doesn't tell how a child ended, and gives its number away at once.
fn remember_children() {
    // SAFETY: a `sigaction` of zeros is a valid one: no handler, and no signal held back. The first call gets null for a new setting, so it
    // only writes the old one to `now`. The second one puts no function of ours there, so nothing can run at a bad moment.
    unsafe {
        let mut now: libc::sigaction = std::mem::zeroed();
        if libc::sigaction(libc::SIGCHLD, std::ptr::null(), &mut now) == 0 && now.sa_sigaction == libc::SIG_IGN {
            libc::signal(libc::SIGCHLD, libc::SIG_DFL);
        }
    }
}

/// Ends the command when the launcher is gone without having done it, after a crash. A small process outside of the launcher waits for a line. It
/// never comes if the launcher ends first, because then the pipe closes.
struct Guard(Option<Child>);

/// The same as `signal_all`, first politely. $0 is the number of the session.
const GUARD: &str = r#"
read -r line && exit
every() {
    found=1
    for stat in /proc/[0-9]*/stat; do
        read -r line < "$stat" || continue
        set -- "$1" ${line##*") "}
        [ "$5" = "$0" ] && [ "$2" != Z ] || continue
        found=0
        pid=${stat#/proc/}
        kill -s "$1" "${pid%/stat}"
    done
    return $found
}
every TERM || exit
every CONT
for i in 1 2 3 4; do sleep 0.5; every 0 || exit; done
for i in 1 2 3 4; do kill -s KILL -- "-$0"; every KILL || exit; done
"#;

impl Guard {
    fn new(leader: Pid) -> Guard {
        let mut sh = apart(Path::new("/bin/sh"), Path::new("/"));
        sh.args(["-c", GUARD, &leader.as_raw_nonzero().to_string()]);
        Guard(sh.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok())
    }

    fn dismiss(self) {
        if let Some(mut child) = self.0 {
            let _ = child.stdin.take().map(|mut pipe| pipe.write_all(b"done\n"));
            let _ = child.wait();
        }
    }
}

/// A file in memory, so that nobody has to feed it to the command.
fn stdin(input: Option<&str>) -> std::io::Result<Stdio> {
    let Some(input) = input else { return Ok(Stdio::null()) };
    let mut file = File::from(memfd_create("input", MemfdFlags::CLOEXEC)?);
    file.write_all(input.as_bytes())?;
    if !input.is_empty() && !input.ends_with('\n') {
        file.write_all(b"\n")?;
    }
    file.rewind()?;
    Ok(file.into())
}

fn readable(fd: &OwnedFd) -> bool {
    poll(&mut [PollFd::new(fd, PollFlags::IN)], Some(&Timespec { tv_sec: 0, tv_nsec: 0 })).is_ok_and(|n| n > 0)
}

/// Send a signal to every process of the command, and tell if there are any. Some, such as `timeout`, leave its process group, but not its session.
fn signal_all(leader: Pid, signal: Option<Signal>) -> bool {
    if let Some(s) = signal {
        let _ = kill_process_group(leader, s);
    }
    let mut found = false;
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse().ok()).and_then(Pid::from_raw) else { continue };
        let Ok(stat) = std::fs::read(entry.path().join("stat")) else { continue };
        let stat = String::from_utf8_lossy(&stat);
        // "12 (any name) S parent group session …"
        let Some((_, rest)) = stat.rsplit_once(") ") else { continue };
        let fields: Vec<&str> = rest.split(' ').take(4).collect();
        let [state, _, group, session] = fields[..] else { continue };
        let number = leader.as_raw_nonzero().to_string();
        if session != number || matches!(state, "Z" | "X") {
            continue;
        }
        found = true;
        if let Some(s) = signal
            && group != number
        {
            let _ = kill_process(pid, s);
        }
    }
    found
}

fn ending(status: ExitStatus) -> Result<(), String> {
    let by_signal = |n: i32| {
        Some(match n {
            1 => "ended because its terminal closed (SIGHUP)",
            2 => "was interrupted (SIGINT)",
            3 => "was told to quit (SIGQUIT)",
            4 => "crashed (SIGILL)",
            5 => "crashed (SIGTRAP)",
            6 => "crashed (SIGABRT)",
            7 => "crashed (SIGBUS)",
            8 => "crashed (SIGFPE)",
            9 => "was killed (SIGKILL)",
            11 => "crashed (SIGSEGV)",
            13 => "wrote to a program that had already ended (SIGPIPE)",
            15 => "was told to end (SIGTERM)",
            24 => "used too much processor time (SIGXCPU)",
            _ => return None,
        })
    };
    if let Some(n) = status.signal() {
        return Err(by_signal(n).map_or(format!("The command ended by signal {n}"), |why| format!("The command {why}")));
    }
    match status.code().unwrap_or_default() {
        0 => Ok(()),
        126 => Err("The command was found but couldn't be run (exit code 126)".into()),
        127 => Err("Command not found (exit code 127)".into()),
        // A shell reports the signal that ended a program this way.
        n => Err(match by_signal(n - 128) {
            Some(why) => format!("The command {why}, exit code {n}"),
            None => format!("The command ended with exit code {n}"),
        }),
    }
}

/// The command's output and errors in the order they were written, as in a terminal. That takes one pipe for both: with two, nobody knows which was
/// written to first. To tell them apart, errors are written in packet mode (O_DIRECT): each write is a packet, and reading a part of it drops the
/// rest. One flaw is left: errors that arrive before the output in front of them was read join it, and lose their tone.
struct Pipe {
    shared: File,
    open: bool,
    /// Pipes with room for one piece each: the piece at hand, and a copy to try things on.
    piece: (OwnedFd, OwnedFd),
    copy: (OwnedFd, OwnedFd),
    parser: Parser,
}

impl Pipe {
    /// Also the ends for output and errors.
    fn new() -> std::io::Result<(Pipe, OwnedFd, OwnedFd)> {
        let single = || {
            let pipe = pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK)?;
            fcntl_setpipe_size(&pipe.0, 4096)?; // One page.
            Ok::<_, rustix::io::Errno>(pipe)
        };
        let (shared, output) = pipe_with(PipeFlags::CLOEXEC)?;
        // Opened again, not duplicated: the mode belongs to the opened file.
        let errors = OpenOptions::new().write(true).open(format!("/proc/self/fd/{}", output.as_raw_fd()))?;
        fcntl_setfl(&errors, fcntl_getfl(&errors)? | OFlags::DIRECT)?;
        Ok((
            Pipe { shared: shared.into(), open: true, piece: single()?, copy: single()?, parser: Parser::default() },
            output,
            errors.into(),
        ))
    }

    /// Until there is something to read, one of `others` is ready, or the time is up.
    fn wait(&self, others: &[(&OwnedFd, bool)], limit: Option<Duration>) {
        let mut fds: Vec<PollFd> = others.iter().filter(|o| o.1).map(|o| PollFd::new(o.0, PollFlags::IN)).collect();
        fds.extend(self.open.then(|| PollFd::new(&self.shared, PollFlags::IN)));
        let limit = limit.map(|d| Timespec { tv_sec: d.as_secs() as i64, tv_nsec: d.subsec_nanos().into() });
        let _ = poll(&mut fds, limit.as_ref());
    }

    /// Hand on what is there. False when there was nothing.
    fn read(&mut self, view: &mut View) -> bool {
        let (mut all, mut buffer) = (0, [0; 4096]);
        while self.open && all < ROUND {
            match splice(&self.shared, None, &self.piece.1, None, ROUND, SpliceFlags::NONBLOCK) {
                Ok(0) => self.open = false,
                Ok(size) => {
                    let errors = self.is_packet(size);
                    let got = rustix::io::read(&self.piece.0, &mut buffer).unwrap_or(0).min(size);
                    self.parser.feed(&buffer[..got], errors, |line| view.line(line));
                    all += size;
                }
                Err(Errno::INTR) => {}
                Err(Errno::AGAIN) => break,
                Err(_) => self.open = false,
            }
        }
        if all > 0 {
            view.unfinished = self.parser.unfinished();
        }
        all > 0
    }

    fn is_packet(&self, size: usize) -> bool {
        if size == 1 {
            // No part to read. But more can be added to ordinary data, and not to a packet.
            return rustix::io::write(&self.piece.1, b".").is_err();
        }
        if tee(&self.piece.0, &self.copy.1, size, SpliceFlags::NONBLOCK).is_err() {
            return false;
        }
        let _ = rustix::io::read(&self.copy.0, &mut [0]);
        let rest = ioctl_fionread(&self.copy.0).unwrap_or(0);
        if rest > 0 {
            let _ = rustix::io::read(&self.copy.0, &mut [0; 4096]);
        }
        rest == 0
    }

    /// Something in the background still writes here, `$ firefox &` for example. It would be killed by its next message if the pipe closed, so
    /// `cat` reads it from now on, also after the launcher has ended.
    fn leave_open(mut self) {
        if !self.open {
            return;
        }
        // sh ends at once and leaves `cat` behind. By itself it would give it an empty input, hence the detour over 3.
        let mut sh = apart(Path::new("/bin/sh"), Path::new("/"));
        sh.args(["-c", "command -v cat || exit 1; exec 3<&0; cat <&3 3<&- &"]).stdout(Stdio::null()).stderr(Stdio::null());
        let handed_over = self.shared.try_clone().is_ok_and(|pipe| sh.stdin(pipe).status().is_ok_and(|s| s.success()));
        if !handed_over {
            std::thread::spawn(move || std::io::copy(&mut self.shared, &mut std::io::sink()));
        }
    }
}

/// Hands lines to the log: the first ones at once, then in batches.
struct View<'a> {
    out: &'a Output,
    block: usize,
    lines: VecDeque<Line>,
    /// What was written after the last line end: a question, a progress bar.
    unfinished: Option<Line>,
    /// The log ends with an unfinished line. It gets replaced.
    shown: bool,
    waiting: bool,
    next: Instant,
}

impl View<'_> {
    fn new(out: &Output) -> View<'_> {
        let block = out.block(Block::Output(vec![]));
        View { out, block, lines: VecDeque::new(), unfinished: None, shown: false, waiting: false, next: Instant::now() }
    }

    fn line(&mut self, line: Line) {
        // The log keeps no more than this, so in a flood the oldest needn't go there at all.
        if self.lines.len() == MAX_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
    }

    /// How long until `show` has something to do.
    fn until_next(&self) -> Option<Duration> {
        self.waiting.then(|| self.next.saturating_duration_since(Instant::now()))
    }

    fn show(&mut self, now: Instant) {
        self.waiting = now < self.next;
        if self.waiting {
            return;
        }
        let mut lines = Vec::from(std::mem::take(&mut self.lines));
        self.next = now + Duration::from_millis(if lines.len() > 1000 { 100 } else { 30 });
        lines.extend(self.unfinished.clone());
        let replaced = std::mem::replace(&mut self.shown, self.unfinished.is_some());
        self.out.rewrite(self.block, replaced as usize, lines);
    }
}

#[cfg(test)]
mod tests;
