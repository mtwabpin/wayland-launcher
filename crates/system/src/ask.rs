//! Asks another program something, such as `zfs list`. Whatever goes wrong, there is no answer: what isn't known isn't shown.
//!
//! Before a program goes in here, look up that the question changes nothing, and watch it once with `strace`. `nix-store -q --roots` sounds harmless and
//! tidies up links. `flatpak info` makes the user's folders for Flatpak when they aren't there, so nobody asks `flatpak` anything.
use crate::look::{No, Pulse};
use crate::world::World;
use launcher_core::{Output, lock};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::{Access, access};
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};
use std::ffi::OsString;
use std::io::{ErrorKind, Read};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Env = Vec<(OsString, OsString)>;

/// Gives the environment of the programs. PATH in it says where they are.
pub struct Ask(Box<dyn Fn() -> Env + Send + Sync>);

impl Ask {
    /// With the environment that apps get. It is put together only when somebody asks.
    pub fn ours(home: PathBuf) -> Ask {
        Ask(Box::new(move || launcher_apps::child_environment(&home)))
    }
    /// Where these programs are looked for, and those of apps.
    pub fn folders(&self) -> Vec<PathBuf> {
        folders(&(self.0)())
    }
    #[cfg(test)]
    pub fn only_in(folder: PathBuf) -> Ask {
        Ask::with_path(folder.into())
    }
    #[cfg(test)]
    pub fn with_path(path: OsString) -> Ask {
        Ask(Box::new(move || vec![("PATH".into(), path.clone())]))
    }
}

pub struct Question {
    pub program: &'static str,
    pub args: Vec<OsString>,
    /// Until it has said everything and ended.
    pub patience: Duration,
    /// More bytes than this are no answer.
    pub most: usize,
}

impl Question {
    pub fn new(program: &'static str, args: &[&str], patience: Duration, most: usize) -> Question {
        Question { program, args: args.iter().map(OsString::from).collect(), patience, most }
    }
}

/// What it writes, if it ends well and in time. None: it isn't installed, or it doesn't know. The user can stop it.
pub fn ask(world: &World, question: Question, out: &Output) -> Result<Option<String>, No> {
    let env = (world.ask.0)();
    let running = Arc::new(Mutex::new(None));
    let (place, patience, theirs) = (PathBuf::from(question.program), world.patience.min(question.patience), running.clone());
    let answer = world.looks.look(&place, patience, out, &mut |_| {}, move |pulse| run(question, env, &theirs, pulse));
    if answer.is_err() {
        end(&running);
    }
    answer
}

/// Ends the program with everything it has started. Its number belongs to it for as long as it is in here.
fn end(running: &Mutex<Option<Pid>>) {
    if let Some(pid) = *lock(running) {
        let _ = kill_process_group(pid, Signal::KILL);
    }
}

/// On a thread of its own, because each step can hang: the program may lie on another computer, and one that waits for a disk doesn't even end when it is
/// killed.
fn run(question: Question, env: Env, running: &Mutex<Option<Pid>>, pulse: &Pulse) -> Option<String> {
    let mut command = Command::new(find(&env, question.program)?);
    // In English: we read it, not the user. And in a folder that is always there.
    command.args(question.args).env_clear().envs(env).env("LC_ALL", "C").env("PWD", "/").current_dir("/");
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).process_group(0);
    let mut child = command.spawn().ok()?;
    let pid = Pid::from_child(&child);
    *lock(running) = Some(pid);
    let text = child.stdout.take().and_then(|pipe| read(pipe, question.most, pulse));
    if text.is_none() {
        end(running);
    }
    // Waits without freeing its number, so that nobody ever kills another program that has got the same one.
    while matches!(waitid(WaitId::Pid(pid), WaitIdOptions::EXITED | WaitIdOptions::NOWAIT), Err(rustix::io::Errno::INTR)) {}
    *lock(running) = None;
    let ended = child.wait().ok()?;
    text.filter(|_| ended.success()).and_then(|t| String::from_utf8(t).ok())
}

/// Where a program is, or None when it isn't installed.
fn find(env: &Env, program: &str) -> Option<PathBuf> {
    folders(env).into_iter().map(|dir| dir.join(program)).find(|file| runs(file))
}
fn folders(env: &Env) -> Vec<PathBuf> {
    let path = env.iter().find(|(name, _)| name == "PATH").map(|(_, path)| path.as_os_str()).unwrap_or_default();
    std::env::split_paths(path).filter(|dir| dir.is_absolute()).collect()
}
/// As in a shell, a file that nobody may run doesn't hide the program in a later folder.
pub fn runs(file: &Path) -> bool {
    file.is_file() && access(file, Access::EXEC_OK).is_ok()
}

/// Everything, or None when it is too much or nobody waits any more. A program that has ended can leave another one behind that keeps the pipe open.
fn read(mut pipe: ChildStdout, most: usize, pulse: &Pulse) -> Option<Vec<u8>> {
    const TICK: Timespec = Timespec { tv_sec: 0, tv_nsec: 100_000_000 };
    let (mut text, mut part) = (vec![], [0; 16 << 10]);
    while !pulse.left() {
        let ready = poll(&mut [PollFd::new(&pipe, PollFlags::IN)], Some(&TICK));
        if ready == Ok(0) || ready == Err(rustix::io::Errno::INTR) {
            continue;
        }
        match pipe.read(&mut part) {
            Ok(0) => return Some(text),
            Ok(n) if text.len() + n > most => return None,
            Ok(n) => text.extend_from_slice(&part[..n]),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    None
}

/// For `Question::args`.
pub fn paths<'a>(all: impl IntoIterator<Item = &'a Path>) -> impl Iterator<Item = OsString> {
    all.into_iter().map(|p| p.as_os_str().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, output};
    use std::time::Instant;

    fn asked(world: &World, program: &'static str, patience: Duration) -> Result<Option<String>, No> {
        ask(world, Question::new(program, &["a b"], patience, 1000), &output())
    }

    #[test]
    fn what_nobody_may_run_is_passed_over() {
        let t = Folder::new("ask-path");
        std::fs::create_dir_all(t.path("folder/tool")).unwrap();
        t.file("text/tool", "#!/bin/sh\necho wrong\n");
        t.script("real/tool", "echo right");
        let folders = [t.path("folder"), PathBuf::from("."), PathBuf::new(), t.path("text"), t.path("real")];
        let mut world = t.world();
        world.ask = Ask::with_path(std::env::join_paths(folders).unwrap());
        assert_eq!(asked(&world, "tool", Duration::from_secs(20)), Ok(Some("right\n".into())));
    }

    #[test]
    fn no_answer_is_better_than_a_wrong_one() {
        let t = Folder::new("ask");
        t.script("bin/good", "echo \"$1 $LC_ALL $PWD\"");
        t.script("bin/bad", "echo half; exit 3");
        t.script("bin/slow", "echo half; while :; do :; done");
        t.script("bin/quiet", "echo all; exec >&-; while :; do :; done");
        t.script("bin/loud", "while :; do echo and so on; done");
        t.script("bin/odd", "printf '\\377'");
        // It has ended, but what it started has the pipe.
        t.script("bin/parent", "echo all; (while :; do :; done) & exit 0");
        let world = t.world();
        let start = Instant::now();
        // Those that end may need longer than the others get, on a busy machine.
        let long = Duration::from_secs(20);
        assert_eq!(asked(&world, "good", long), Ok(Some("a b C /\n".into())));
        assert_eq!(["bad", "none", "loud", "odd"].map(|p| asked(&world, p, long)), [Ok(None), Ok(None), Ok(None), Ok(None)]);
        assert_eq!(["slow", "quiet", "parent"].map(|p| asked(&world, p, Duration::from_millis(300))), [const { Err(No::Silent) }; 3]);
        assert!(start.elapsed() < Duration::from_secs(60), "it never waits for ever");
        // All of them were ended, so no thread is left.
        while world.looks.at_work() > 0 {
            assert!(start.elapsed() < Duration::from_secs(80));
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
