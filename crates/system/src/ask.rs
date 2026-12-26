//! Asks another program something, such as `zfs list`. Whatever goes wrong, the answer is None: what isn't known isn't shown.
//!
//! Before a program goes in here, look up that the question changes nothing. `nix-store -q --roots` sounds harmless and tidies up links.
use launcher_core::Output;
use rustix::process::{Pid, Signal, kill_process_group};
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

/// More than the list of a large NixOS has.
const MOST: u64 = 64 << 20;

type Env = Vec<(OsString, OsString)>;

/// Gives the environment of the programs. PATH in it says where they are.
pub struct Ask(Box<dyn Fn() -> Env + Send + Sync>);

impl Ask {
    /// With the environment that apps get. It is put together only when somebody asks.
    pub fn ours(home: PathBuf) -> Ask {
        Ask(Box::new(move || launcher_apps::child_environment(&home)))
    }
    #[cfg(test)]
    pub fn only_in(folder: PathBuf) -> Ask {
        Ask(Box::new(move || vec![("PATH".into(), folder.clone().into())]))
    }

    /// Where a program is, or None when it isn't installed.
    fn find(env: &Env, program: &str) -> Option<PathBuf> {
        let path = &env.iter().find(|(name, _)| name == "PATH")?.1;
        std::env::split_paths(path).filter(|dir| dir.is_absolute()).map(|dir| dir.join(program)).find(|file| file.is_file())
    }

    /// What it writes, if it ends well and in time. The user can stop it.
    pub fn ask(&self, program: &str, args: &[&OsStr], patience: Duration, out: &Output) -> Option<String> {
        let env = (self.0)();
        let mut command = Command::new(Ask::find(&env, program)?);
        // In English: we read it, not the user.
        command.args(args).env_clear().envs(env).env("LC_ALL", "C");
        command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).process_group(0);
        let mut child = command.spawn().ok()?;
        let mut pipe = child.stdout.take()?.take(MOST + 1);
        let (send, receive) = channel();
        // Without room for another thread nobody sends anything, and that is no answer either.
        let _ = std::thread::Builder::new().spawn(move || {
            let mut text = vec![];
            let read = pipe.read_to_end(&mut text);
            let _ = send.send(read.ok().filter(|_| text.len() as u64 <= MOST).map(|_| text));
        });
        let start = Instant::now();
        let text = loop {
            match receive.recv_timeout(Duration::from_millis(50)) {
                Ok(text) => break text,
                Err(RecvTimeoutError::Disconnected) => break None,
                Err(RecvTimeoutError::Timeout) if out.stopped() || start.elapsed() > patience => break None,
                Err(RecvTimeoutError::Timeout) => {}
            }
        };
        // Whoever has said everything ends at once. All others are ended, with everything they have started.
        while text.is_some() && start.elapsed() < patience && matches!(child.try_wait(), Ok(None)) {
            std::thread::sleep(Duration::from_millis(1));
        }
        if matches!(child.try_wait(), Ok(None)) {
            let _ = kill_process_group(Pid::from_child(&child), Signal::KILL);
        }
        let ended = child.wait().ok()?;
        text.filter(|_| ended.success()).and_then(|t| String::from_utf8(t).ok())
    }
}

#[cfg(test)]
mod tests {
    use crate::testing::{Folder, output};
    use std::time::{Duration, Instant};

    #[test]
    fn no_answer_is_better_than_a_wrong_one() {
        let t = Folder::new("ask");
        t.script("bin/good", "echo \"$1 $LC_ALL\"");
        t.script("bin/bad", "echo half; exit 3");
        t.script("bin/slow", "echo half; while :; do :; done");
        t.script("bin/quiet", "echo all; exec >&-; while :; do :; done");
        let world = t.world();
        let ask = |program: &str| world.ask.ask(program, &["a b".as_ref()], Duration::from_millis(300), &output());
        let start = Instant::now();
        // The good one may need longer than the others get, on a busy machine.
        assert_eq!(world.ask.ask("good", &["a b".as_ref()], Duration::from_secs(20), &output()).as_deref(), Some("a b C\n"));
        assert_eq!([ask("bad"), ask("slow"), ask("quiet"), ask("none")], [None, None, None, None]);
        assert!(start.elapsed() < Duration::from_secs(25), "it never waits for ever");
    }
}
